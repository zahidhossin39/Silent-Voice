import { create } from "zustand";
import { setHotkey } from "../services/tauriBridge";
import { useSettingsStore } from "./settingsStore";

// The last push-to-talk registration error, shown wherever the key is edited
// (and on Home), so a taken key is never a silent failure.
export const useHotkeyStore = create<{ error: string | null }>(() => ({ error: null }));

/**
 * Try `accelerator` as the push-to-talk key and save it only if Windows
 * accepted it. On failure the backend keeps the old key working, and the
 * saved setting stays on that old key. Returns the error message, or null.
 */
export async function applyHotkey(accelerator: string): Promise<string | null> {
  try {
    await setHotkey(accelerator);
  } catch (e) {
    const msg = String(e);
    useHotkeyStore.setState({ error: msg });
    return msg;
  }
  useHotkeyStore.setState({ error: null });
  useSettingsStore.getState().setSettings({ hotkey: accelerator });
  return null;
}

/** Startup / settings sync: register the saved key, surfacing a failure. */
export async function syncHotkey(accelerator: string): Promise<void> {
  try {
    await setHotkey(accelerator);
    useHotkeyStore.setState({ error: null });
  } catch (e) {
    useHotkeyStore.setState({ error: String(e) });
  }
}
