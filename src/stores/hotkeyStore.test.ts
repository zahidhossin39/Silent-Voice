import { describe, expect, it, vi } from "vitest";

const setJumpHotkey = vi.fn(async (_a: string, _on?: boolean) => {});
vi.mock("../services/tauriBridge", () => ({
  setHotkey: vi.fn(async () => {}),
  setPasteLastHotkey: vi.fn(async () => {}),
  setTts: vi.fn(async () => {}),
  setJumpHotkey: (a: string, on?: boolean) => setJumpHotkey(a, on),
}));

const { applyShortcut } = await import("./hotkeyStore");
const { useSettingsStore } = await import("./settingsStore");

// Review #32: Alt+Shift+G stayed registered system-wide with proofreading off.
describe("jump key", () => {
  it("is let go while inline proofreading is off", async () => {
    const s = useSettingsStore.getState().settings;
    useSettingsStore.setState({ settings: { ...s, jump_enabled: true, inline_proofread: false } });
    await applyShortcut("jump", "Alt+Shift+G");
    expect(setJumpHotkey).toHaveBeenLastCalledWith("Alt+Shift+G", false);
    useSettingsStore.setState({ settings: { ...s, jump_enabled: true, inline_proofread: true } });
    await applyShortcut("jump", "Alt+Shift+G");
    expect(setJumpHotkey).toHaveBeenLastCalledWith("Alt+Shift+G", true);
  });
});
