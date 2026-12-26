import { create } from "zustand";
import { persist, createJSONStorage } from "zustand/middleware";
import type {
  Settings,
  ApiProvider,
  Mode,
  TextReplacement,
  AppProfileRule,
  NotetakerSettings,
} from "../types";
import { BUILTIN_MODES } from "../services/modes";
import { applyAppTheme } from "../services/appThemes";
import { createTauriStorage } from "./tauriStorage";

// Proofread-as-you-type puts underlines in OTHER apps' text fields, which is
// too invasive to switch on for someone who never asked for it — dictation is
// what they installed this for. It also drives platform accessibility APIs
// whose macOS/Linux paths have never run against real accessibility data, and
// a fault in that FFI is a segfault rather than a catchable panic. Opt-in on
// every platform keeps both problems the user's choice.
const INLINE_PROOFREAD_DEFAULT = false;

// Mirrors the Tauri global-shortcut parser's accepted main keys (see
// HotkeyRecorder.tsx's isSupportedMain). Used to sanitize hotkeys loaded
// from localStorage that predate that validation — without this, a
// previously-saved unsupported key (e.g. "ContextMenu") would be re-sent to
// Rust on every launch and fail forever with no way to self-heal.
const SUPPORTED_NAMED_MAIN = new Set([
  "Space", "Up", "Down", "Left", "Right", "Escape", "Tab", "Return",
  "Backspace", "Delete", "Home", "End", "PageUp", "PageDown", "Insert",
  "Pause", "ScrollLock", "PrintScreen", "NumLock", "CapsLock",
  "Alt", "Ctrl", "Shift", "Super",
]);

function isValidAccelerator(accel: string | undefined | null): boolean {
  if (!accel) return false;
  const parts = accel.split("+");
  const main = parts[parts.length - 1];
  return (
    /^[A-Z0-9]$/.test(main) ||
    /^F([1-9]|1[0-9]|2[0-4])$/.test(main) ||
    SUPPORTED_NAMED_MAIN.has(main)
  );
}

/** The Notetaker kept its choices in localStorage before: the first load brings them over. */
function legacyNotetaker(): NotetakerSettings {
  const get = (k: string) => {
    try {
      return localStorage.getItem(k);
    } catch {
      return null;
    }
  };
  const obj = (k: string) => {
    try {
      return JSON.parse(get(k) || "{}");
    } catch {
      return {};
    }
  };
  return {
    stt: get("sv-notetaker-stt") ?? "local",
    stt_models: obj("sv-notetaker-stt-models"),
    language: get("sv-notetaker-language") ?? "",
    summary_with: get("sv-notetaker-summary-with") ?? "",
    summary_models: obj("sv-notetaker-summary-models"),
    consent_seen: get("sv-notetaker-consent-seen") === "1",
    speakers: true,
  };
}

/** The Notetaker's saved choices and a setter that merges a change into them. */
export function useNotetakerSettings() {
  const n = useSettingsStore((s) => s.settings.notetaker);
  const set = (patch: Partial<NotetakerSettings>) => {
    const { settings, setSettings } = useSettingsStore.getState();
    setSettings({ notetaker: { ...settings.notetaker, ...patch } });
  };
  return [n, set] as const;
}

export const DEFAULT_SETTINGS: Settings = {
  notetaker: legacyNotetaker(),
  hotkey: "Ctrl+Shift+Space",
  active_stt_model: "",
  active_mode_id: "raw",
  stt_preset: "balanced",
  language: "auto",
  use_gpu: false,
  high_performance: false,
  performance_threads: 0,
  audio_device: null,
  auto_start: false,
  theme: "dark",
  custom_vocabulary: "",
  use_custom_vocabulary: true,
  vocabulary_strength: 1.5,
  stt_cloud_provider_id: null,
  toggle_mode: true,
  input_sensitivity: 50,
  inline_proofread: INLINE_PROOFREAD_DEFAULT,
  coedit_enabled: false,
  inline_rewrites: false,
  chunk_on_silence: true,
  proofread_disabled_rules: [],
  gector_sensitivity: "balanced",
  proofread_ignore_apps: "",
  pill_auto_hide: false,
  append_trailing_space: false,
  dictation_sound: "chorus",
  active_tts_voice: null,
  paste_last_hotkey: "Alt+Shift+Z",
  jump_hotkey: "Alt+Shift+G",
  jump_enabled: true,
  tts_hotkey: "Ctrl+Alt+S",
  tts_enabled: true,
  onboarded: false,
  pinned_stt: [],
  pinned_llm: [],
  pinned_tts: [],
  hf_show_incompatible: false,
  history_limit: 100,
  blur_history: false,
  history_retention: "never",
  history_retention_custom_value: 7,
  history_retention_custom_unit: "days",
  save_audio: true,
  audio_clip_limit: 20,
  model_unload_minutes: 0,
  popup_theme: "violet",

  popup_surface: "dark",
  app_theme: "orange",
  custom_accent_color: "#3b82f6",
  quick_wheel_enabled: true,
  quick_wheel_hotkey: "Alt+Shift+Q",
  quick_wheel_size: 420,
  quick_wheel_items: [
    "model",
    "mode",
    "lang",
    "meeting",
    "tts",
    "grammar",
    "history",
    "dashboard",
  ],
};

interface SettingsState {
  settings: Settings;
  modes: Mode[];
  providers: ApiProvider[];
  snippets: TextReplacement[];
  appProfiles: AppProfileRule[];
  setSettings: (patch: Partial<Settings>) => void;
  togglePinnedStt: (id: string) => void;
  togglePinnedLlm: (id: string) => void;
  togglePinnedTts: (id: string) => void;
  setActiveMode: (id: string) => void;
  addMode: (mode: Mode) => void;
  updateMode: (id: string, patch: Partial<Mode>) => void;
  deleteMode: (id: string) => void;
  togglePinMode: (id: string) => void;
  resetMode: (id: string) => void;
  addProvider: (p: ApiProvider) => void;
  updateProvider: (id: string, patch: Partial<ApiProvider>) => void;
  deleteProvider: (id: string) => void;
  addSnippet: () => void;
  updateSnippet: (id: string, patch: Partial<TextReplacement>) => void;
  deleteSnippet: (id: string) => void;
  addAppProfile: () => void;
  updateAppProfile: (id: string, patch: Partial<AppProfileRule>) => void;
  deleteAppProfile: (id: string) => void;
}

const customStorage = createTauriStorage("settings.json");

export const useSettingsStore = create<SettingsState>()(
  persist(
    (set) => ({
      settings: DEFAULT_SETTINGS,
      modes: BUILTIN_MODES,
      providers: [],
      snippets: [],
      appProfiles: [],
      setSettings: (patch) =>
        set((s) => {
          const next = { ...s.settings, ...patch };
          if (
            typeof document !== "undefined" &&
            ("app_theme" in patch || "custom_accent_color" in patch)
          ) {
            applyAppTheme(next.app_theme, next.custom_accent_color);
          }
          return { settings: next };
        }),
      togglePinnedStt: (id) =>
        set((s) => {
          const current = s.settings.pinned_stt || [];
          return {
            settings: {
              ...s.settings,
              pinned_stt: current.includes(id)
                ? current.filter((x) => x !== id)
                : [...current, id],
            },
          };
        }),
      togglePinnedLlm: (id) =>
        set((s) => {
          const current = s.settings.pinned_llm || [];
          return {
            settings: {
              ...s.settings,
              pinned_llm: current.includes(id)
                ? current.filter((x) => x !== id)
                : [...current, id],
            },
          };
        }),
      togglePinnedTts: (id) =>
        set((s) => {
          const current = s.settings.pinned_tts || [];
          return {
            settings: {
              ...s.settings,
              pinned_tts: current.includes(id)
                ? current.filter((x) => x !== id)
                : [...current, id],
            },
          };
        }),
      setActiveMode: (id) =>
        set((s) => ({ settings: { ...s.settings, active_mode_id: id } })),
      addMode: (mode) => set((s) => ({ modes: [...s.modes, mode] })),
      updateMode: (id, patch) =>
        set((s) => ({
          modes: s.modes.map((m) => (m.id === id ? { ...m, ...patch } : m)),
        })),
      deleteMode: (id) =>
        set((s) => {
          if (s.modes.find((m) => m.id === id)?.builtin) return s;
          const nextActive = s.settings.active_mode_id === id ? "raw" : s.settings.active_mode_id;
          return {
            modes: s.modes.filter((m) => m.id !== id),
            settings: { ...s.settings, active_mode_id: nextActive },
          };
        }),
      togglePinMode: (id) =>
        set((s) => ({
          modes: s.modes.map((m) => (m.id === id ? { ...m, pinned: !m.pinned } : m)),
        })),
      resetMode: (id) =>
        set((s) => {
          const def = BUILTIN_MODES.find((m) => m.id === id);
          if (!def) return s;
          return {
            modes: s.modes.map((m) =>
              m.id === id ? { ...def, pinned: m.pinned } : m
            ),
          };
        }),
      addProvider: (p) => set((s) => ({ providers: [...s.providers, p] })),
      updateProvider: (id, patch) =>
        set((s) => ({
          providers: s.providers.map((p) =>
            p.id === id ? { ...p, ...patch } : p
          ),
        })),
      // Dictation set to transcribe with this provider goes back to this PC:
      // a dangling id must never keep sending audio to a deleted provider.
      deleteProvider: (id) =>
        set((s) => ({
          providers: s.providers.filter((p) => p.id !== id),
          settings:
            s.settings.stt_cloud_provider_id === id ? { ...s.settings, stt_cloud_provider_id: null } : s.settings,
        })),
      addSnippet: () =>
        set((s) => ({
          snippets: [
            ...s.snippets,
            { id: `snip_${Date.now()}`, trigger: "", replacement: "" },
          ],
        })),
      updateSnippet: (id, patch) =>
        set((s) => ({
          snippets: s.snippets.map((sn) =>
            sn.id === id ? { ...sn, ...patch } : sn
          ),
        })),
      deleteSnippet: (id) =>
        set((s) => ({ snippets: s.snippets.filter((sn) => sn.id !== id) })),
      addAppProfile: () =>
        set((s) => ({
          appProfiles: [
            ...s.appProfiles,
            { id: `prof_${Date.now()}`, app_match: "", mode_id: "raw" },
          ],
        })),
      updateAppProfile: (id, patch) =>
        set((s) => ({
          appProfiles: s.appProfiles.map((p) =>
            p.id === id ? { ...p, ...patch } : p
          ),
        })),
      deleteAppProfile: (id) =>
        set((s) => ({
          appProfiles: s.appProfiles.filter((p) => p.id !== id),
        })),
    }),
    {
      name: "silent-voice-settings",
      version: 2,
      migrate: (persistedState: any, fromVersion: number) => {
        // Chunked transcription shipped enabled and regressed quality on
        // 4-core laptops; force it off once for anyone who stored `true`.
        if (fromVersion < 1 && persistedState?.settings) {
          persistedState.settings.chunk_on_silence = false;
        }
        // Back on once: a punctuation model now repairs the pause-broken
        // sentences that made it worse (23 vs 35 errors for a full pass).
        if (fromVersion < 2 && persistedState?.settings) {
          persistedState.settings.chunk_on_silence = true;
        }
        return persistedState;
      },
      storage: createJSONStorage(() => customStorage),
      merge: (persistedState: any, currentState) => {
        // Deep merge the settings object so new keys added to DEFAULT_SETTINGS
        // aren't lost when loading an older persisted state.
        const mergedSettings = {
          ...currentState.settings,
          ...(persistedState?.settings || {}),
        };
        // Also ensure new keys are strictly populated if undefined in persisted state
        for (const key in currentState.settings) {
          if (mergedSettings[key] === undefined) {
            mergedSettings[key] = currentState.settings[key as keyof Settings];
          }
        }
        // Self-heal hotkeys saved before Tauri-accelerator validation
        // existed — an unsupported key would otherwise fail on the Rust
        // side forever with the same error banner on every launch.
        if (!isValidAccelerator(mergedSettings.hotkey)) {
          mergedSettings.hotkey = DEFAULT_SETTINGS.hotkey;
        }
        if (!isValidAccelerator(mergedSettings.paste_last_hotkey)) {
          mergedSettings.paste_last_hotkey = DEFAULT_SETTINGS.paste_last_hotkey;
        }
        if (!isValidAccelerator(mergedSettings.jump_hotkey)) {
          mergedSettings.jump_hotkey = DEFAULT_SETTINGS.jump_hotkey;
        }
        if (!isValidAccelerator(mergedSettings.tts_hotkey)) {
          mergedSettings.tts_hotkey = DEFAULT_SETTINGS.tts_hotkey;
        }
        if (!isValidAccelerator(mergedSettings.quick_wheel_hotkey)) {
          mergedSettings.quick_wheel_hotkey = DEFAULT_SETTINGS.quick_wheel_hotkey;
        }
        // Migrate legacy "ocean" preset cleanly into the new custom Color Wheel.
        if ((mergedSettings.app_theme as string) === "ocean") {
          mergedSettings.app_theme = "custom";
          mergedSettings.custom_accent_color = "#3b82f6";
        }
        if (
          typeof mergedSettings.custom_accent_color !== "string" ||
          !/^#[0-9a-fA-F]{6}$/.test(mergedSettings.custom_accent_color)
        ) {
          mergedSettings.custom_accent_color = DEFAULT_SETTINGS.custom_accent_color;
        }
        if (
          typeof mergedSettings.quick_wheel_size !== "number" ||
          Number.isNaN(mergedSettings.quick_wheel_size)
        ) {
          mergedSettings.quick_wheel_size = DEFAULT_SETTINGS.quick_wheel_size;
        } else {
          mergedSettings.quick_wheel_size = Math.max(
            300,
            Math.min(560, Math.round(mergedSettings.quick_wheel_size))
          );
        }
        if (
          !Array.isArray(mergedSettings.quick_wheel_items) ||
          mergedSettings.quick_wheel_items.length < 3
        ) {
          mergedSettings.quick_wheel_items = [...DEFAULT_SETTINGS.quick_wheel_items];
        } else {
          mergedSettings.quick_wheel_items = mergedSettings.quick_wheel_items.slice(0, 8);
        }
        // Reconcile modes with the shipped built-ins. A persisted built-in the
        // user hasn't touched is refreshed from BUILTIN_MODES so prompt fixes
        // reach existing users (its own `pinned` choice is kept). One the
        // user edited (`customized: true`) is left exactly as they saved it —
        // editing a built-in is allowed, so their edit must win over ours.
        // Custom modes are untouched, and built-ins added in a newer version
        // are appended. Without this, `...persistedState` below would pin
        // every user to whatever prompts they first launched with.
        const builtinById = new Map(BUILTIN_MODES.map((m) => [m.id, m]));
        const persistedModes: Mode[] = persistedState?.modes ?? currentState.modes;
        const seen = new Set<string>();
        const mergedModes: Mode[] = persistedModes.map((m) => {
          seen.add(m.id);
          const def = builtinById.get(m.id);
          if (!def || m.customized) return m;
          return { ...def, pinned: m.pinned };
        });
        for (const b of BUILTIN_MODES) {
          if (!seen.has(b.id)) mergedModes.push(b);
        }
        return {
          ...currentState,
          ...persistedState,
          settings: mergedSettings,
          modes: mergedModes,
        };
      },
    }
  )
);
