import { describe, expect, it } from "vitest";
import { useSettingsStore } from "./settingsStore";

// Review #5: a deleted cloud provider kept getting your audio.
describe("deleteProvider", () => {
  const add = (id: string) =>
    useSettingsStore.getState().addProvider({ id, name: id, api_key: "k", base_url: "https://x/v1", model: "", stt_model: "whisper-1", uses: ["stt"] });

  it("switches dictation back to this PC when its cloud provider is deleted", () => {
    add("a");
    useSettingsStore.getState().setSettings({ stt_cloud_provider_id: "a" });
    useSettingsStore.getState().deleteProvider("a");
    expect(useSettingsStore.getState().settings.stt_cloud_provider_id).toBeNull();
  });

  it("leaves the choice alone when another provider is deleted", () => {
    add("a");
    add("b");
    useSettingsStore.getState().setSettings({ stt_cloud_provider_id: "a" });
    useSettingsStore.getState().deleteProvider("b");
    expect(useSettingsStore.getState().settings.stt_cloud_provider_id).toBe("a");
  });
});
