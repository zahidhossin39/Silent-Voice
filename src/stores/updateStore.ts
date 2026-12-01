import { create } from "zustand";
import { check } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";
import { checkForUpdates } from "../services/updater";

interface UpdateState {
  available: boolean;
  version: string | null;
  installing: boolean;
  // 0..1 while downloading, or -1 when the total size isn't known yet
  // (indeterminate). Lets the sidebar show a real progress bar.
  progress: number;
  // User hid the "Update available" prompt for this run (resets next launch).
  dismissed: boolean;
  error: string | null;
  checkSilently: () => Promise<void>;
  installNow: () => Promise<void>;
  cancel: () => void;
  dismiss: () => void;
}

// Module-level so cancel() can flip it without a re-render. The native download
// can't be aborted mid-chunk, so we cancel at the install boundary: finish the
// current download, then skip install + relaunch so nothing is applied.
// ponytail: true mid-download abort would need a Rust-side cancel token in the
// updater plugin; the install-boundary cancel is the honest ceiling here.
// Each Update click is a numbered run; Cancel ends the current run at once
// (the UI stops showing "Updating…"), and only the current run may install,
// so a cancelled download still finishing can never install after a new click.
let currentRun = 0;

export const useUpdateStore = create<UpdateState>((set) => ({
  available: false,
  version: null,
  installing: false,
  progress: -1,
  dismissed: false,
  error: null,
  checkSilently: async () => {
    const { available, version } = await checkForUpdates();
    // A freshly-found update clears any earlier dismissal.
    set({ available, version, dismissed: false });
  },
  installNow: async () => {
    const run = ++currentRun;
    const live = () => run === currentRun;
    set({ installing: true, error: null, progress: -1 });
    try {
      const update = await check();
      if (!update) {
        if (live()) set({ installing: false, available: false, version: null });
        return;
      }

      let total = 0;
      let got = 0;
      await update.download((e) => {
        if (!live()) return;
        if (e.event === "Started") {
          total = e.data.contentLength ?? 0;
          set({ progress: total > 0 ? 0 : -1 });
        } else if (e.event === "Progress") {
          got += e.data.chunkLength;
          if (total > 0) set({ progress: Math.min(got / total, 1) });
        } else if (e.event === "Finished") {
          set({ progress: 1 });
        }
      });

      if (!live()) {
        // Cancelled: the downloaded bytes are discarded by never installing them.
        try {
          await update.close();
        } catch {
          /* close is best-effort */
        }
        return;
      }

      await update.install();
      await relaunch();
    } catch (error) {
      if (live()) set({ installing: false, progress: -1, error: String(error) });
    }
  },
  cancel: () => {
    currentRun++;
    set({ installing: false, progress: -1 });
  },
  dismiss: () => set({ dismissed: true }),
}));
