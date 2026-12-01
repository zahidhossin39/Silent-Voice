import { beforeEach, describe, expect, it, vi } from "vitest";

// A download that finishes only when the test says so.
let finishDownload: () => void = () => {};
const install = vi.fn(async () => {});
const close = vi.fn(async () => {});
vi.mock("@tauri-apps/plugin-updater", () => ({
  check: async () => ({
    download: () => new Promise<void>((res) => { finishDownload = res; }),
    install,
    close,
  }),
}));
vi.mock("@tauri-apps/plugin-process", () => ({ relaunch: vi.fn(async () => {}) }));
vi.mock("../services/tauriBridge", () => ({ checkForUpdates: async () => ({ available: true, version: "9.9.9" }) }));

const { useUpdateStore } = await import("./updateStore");
const tick = () => new Promise((r) => setTimeout(r, 0));

// Review #55: Cancel left "Updating…" until the download ended, and a cancelled
// download could still install after a second Update click.
describe("update cancel", () => {
  beforeEach(() => { install.mockClear(); close.mockClear(); });

  it("stops showing Updating at once and never installs the cancelled download", async () => {
    const run = useUpdateStore.getState().installNow();
    await tick();
    expect(useUpdateStore.getState().installing).toBe(true);
    useUpdateStore.getState().cancel();
    expect(useUpdateStore.getState().installing).toBe(false);
    finishDownload();
    await run;
    expect(install).not.toHaveBeenCalled();
  });

  it("a cancelled first download does not install when a second Update is running", async () => {
    const first = useUpdateStore.getState().installNow();
    await tick();
    const finishFirst = finishDownload;
    useUpdateStore.getState().cancel();
    const second = useUpdateStore.getState().installNow();
    await tick();
    finishFirst();
    await first;
    expect(install).not.toHaveBeenCalled();
    finishDownload();
    await second;
    expect(install).toHaveBeenCalledTimes(1);
  });
});
