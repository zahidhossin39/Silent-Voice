import { beforeEach, describe, expect, it, vi } from "vitest";

// The desktop build: settings live in the plugin-store file (faked as a Map).
vi.mock("../services/tauriBridge", () => ({ isTauri: () => true }));
const file = new Map<string, unknown>();
vi.mock("@tauri-apps/plugin-store", () => ({
  Store: {
    load: async () => ({
      get: async (k: string) => file.get(k),
      set: async (k: string, v: unknown) => void file.set(k, v),
      delete: async (k: string) => void file.delete(k),
      save: async () => {},
    }),
  },
}));

const web = new Map<string, string>();
(globalThis as any).window = {
  localStorage: {
    getItem: (k: string) => web.get(k) ?? null,
    setItem: (k: string, v: string) => void web.set(k, v),
    removeItem: (k: string) => void web.delete(k),
  },
};

const { createTauriStorage } = await import("./tauriStorage");
const KEY = "silent-voice-settings";
const OLD = JSON.stringify({ state: { providers: [{ api_key: "sk-old" }] } });

// Review #41: the pre-migration webview copy (with API keys) was never deleted.
describe("createTauriStorage", () => {
  beforeEach(() => { file.clear(); web.clear(); });

  it("moves the old webview copy into the file and deletes it", async () => {
    web.set(KEY, OLD);
    expect(await createTauriStorage().getItem(KEY)).toBe(OLD);
    expect(file.get(KEY)).toBe(OLD);
    expect(web.has(KEY)).toBe(false);
  });

  it("deletes a stale webview copy when the file already has the settings", async () => {
    file.set(KEY, "current");
    web.set(KEY, OLD);
    expect(await createTauriStorage().getItem(KEY)).toBe("current");
    expect(web.has(KEY)).toBe(false);
  });
});
