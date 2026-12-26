import { create } from "zustand";
import { setHotkey, setJumpHotkey, setPasteLastHotkey, setQuickWheelHotkey, setTts } from "../services/tauriBridge";
import { useSettingsStore } from "./settingsStore";

/** The global keys a user can change. */
export type ShortcutKind = "hotkey" | "paste_last" | "tts" | "jump" | "quick_wheel";

// The last registration error per key, shown wherever that key is edited (and
// the push-to-talk one on Home), so a taken key is never a silent failure.
export const useHotkeyStore = create<Record<ShortcutKind, string | null>>(() => ({
  hotkey: null,
  paste_last: null,
  tts: null,
  jump: null,
  quick_wheel: null,
}));

/** The jump key is held only while underlines are on (review #32): with
 *  proofreading off, Alt+Shift+G stays free for other apps. */
export function jumpKeyOn(s: { jump_enabled: boolean; inline_proofread: boolean }): boolean {
  return s.jump_enabled && s.inline_proofread;
}

function register(kind: ShortcutKind, accelerator: string): Promise<void> {
  const s = useSettingsStore.getState().settings;
  if (kind === "hotkey") return setHotkey(accelerator);
  if (kind === "paste_last") return setPasteLastHotkey(accelerator);
  if (kind === "jump") return setJumpHotkey(accelerator, jumpKeyOn(s));
  if (kind === "quick_wheel") return setQuickWheelHotkey(accelerator, s.quick_wheel_enabled, s.quick_wheel_size);
  return setTts(s.active_tts_voice ?? "", accelerator, s.tts_enabled);
}

const SETTING_KEY = {
  hotkey: "hotkey",
  paste_last: "paste_last_hotkey",
  tts: "tts_hotkey",
  jump: "jump_hotkey",
  quick_wheel: "quick_wheel_hotkey",
} as const;

/**
 * Try `accelerator` for this key and save it only if it registered. On
 * failure the backend keeps the old key working and the setting stays on it.
 * Returns the error message, or null.
 */
export async function applyShortcut(kind: ShortcutKind, accelerator: string): Promise<string | null> {
  try {
    await register(kind, accelerator);
  } catch (e) {
    // The old key is still registered and working, so the row stays
    // "Active"; the caller shows why the new key was refused.
    return String(e);
  }
  useHotkeyStore.setState({ [kind]: null });
  useSettingsStore.getState().setSettings({ [SETTING_KEY[kind]]: accelerator });
  return null;
}

export const applyHotkey = (accelerator: string) => applyShortcut("hotkey", accelerator);

/** Startup / settings sync: register what is saved, surfacing a failure. */
export async function syncShortcut(kind: ShortcutKind, run: () => Promise<void>): Promise<void> {
  try {
    await run();
    useHotkeyStore.setState({ [kind]: null });
  } catch (e) {
    useHotkeyStore.setState({ [kind]: String(e) });
  }
}
