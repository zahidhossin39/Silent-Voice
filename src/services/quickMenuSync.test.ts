import { describe, expect, it, beforeEach } from "vitest";
import { DEFAULT_SETTINGS, useSettingsStore } from "../stores/settingsStore";
import {
  QUICK_WHEEL_MAX_ITEMS,
  QUICK_WHEEL_MAX_SIZE,
  QUICK_WHEEL_MIN_SIZE,
  buildQuickMenuSnapshot,
} from "./quickMenuSync";

describe("quickMenuSync", () => {
  beforeEach(() => {
    useSettingsStore.getState().setSettings({
      quick_wheel_enabled: DEFAULT_SETTINGS.quick_wheel_enabled,
      quick_wheel_size: DEFAULT_SETTINGS.quick_wheel_size,
      quick_wheel_items: [...DEFAULT_SETTINGS.quick_wheel_items],
    });
  });

  it("clamps quick_wheel_size to supported bounds", () => {
    useSettingsStore.getState().setSettings({ quick_wheel_size: 120 });
    expect(buildQuickMenuSnapshot(false).wheelSize).toBe(QUICK_WHEEL_MIN_SIZE);

    useSettingsStore.getState().setSettings({ quick_wheel_size: 999 });
    expect(buildQuickMenuSnapshot(false).wheelSize).toBe(QUICK_WHEEL_MAX_SIZE);

    useSettingsStore.getState().setSettings({ quick_wheel_size: 480 });
    expect(buildQuickMenuSnapshot(false).wheelSize).toBe(480);
  });

  it("preserves custom wheel item order and caps at 8 petals", () => {
    useSettingsStore.getState().setSettings({
      quick_wheel_items: [
        "settings",
        "model",
        "lang",
        "tts",
        "grammar",
        "history",
        "notetaker",
        "transcribe",
        "dashboard",
      ],
    });
    const snap = buildQuickMenuSnapshot(false);
    expect(snap.wheelItems.length).toBe(QUICK_WHEEL_MAX_ITEMS);
    expect(snap.wheelItems[0]).toBe("settings");
    expect(snap.wheelItems[1]).toBe("model");
  });

  it("falls back to default petals if fewer than 3 valid items remain", () => {
    useSettingsStore.getState().setSettings({
      quick_wheel_items: ["model", "lang"],
    });
    const snap = buildQuickMenuSnapshot(false);
    expect(snap.wheelItems).toEqual(DEFAULT_SETTINGS.quick_wheel_items);
  });
});
