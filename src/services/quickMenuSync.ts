// ============================================================
// Cross-window sync for the Petal Iris floating quick-menu.
//
// `main` owns the authoritative settings/model/history stores
// (and runs useRuntimeSync). `overlay` is a separate WebView2
// window, so it receives live snapshots over Tauri events and
// sends user actions back to `main` to mutate & persist once.
// ============================================================
import { useEffect } from "react";
import { useSettingsStore } from "../stores/settingsStore";
import { useModelStore } from "../stores/modelStore";
import { useHistoryStore } from "../stores/historyStore";
import { STT_MODELS, LANGUAGES } from "./catalog";
import {
  emitEvent,
  listenEvent,
  meetingStart,
  meetingStop,
  transcriptsList,
  type Transcript,
} from "./tauriBridge";

export const QUICKMENU_STATE_EVENT = "quickmenu://state";
export const QUICKMENU_REQUEST_EVENT = "quickmenu://request-sync";
export const QUICKMENU_ACTION_EVENT = "quickmenu://action";

export interface QuickModelItem {
  id: string;
  cloudProviderId: string | null;
  label: string;
  shortCode: string;
}

export interface QuickModeItem {
  id: string;
  name: string;
  shortCode: string;
}

export interface QuickLangItem {
  code: string;
  label: string;
  shortCode: string;
}

export interface QuickMenuSnapshot {
  activeSttModel: string;
  sttCloudProviderId: string | null;
  models: QuickModelItem[];
  activeModeId: string;
  modes: QuickModeItem[];
  language: string;
  languages: QuickLangItem[];
  inlineProofread: boolean;
  historyCount: number;
  meetingRecording: boolean;
}

export type QuickMenuAction =
  | { type: "set-model"; modelId: string; cloudProviderId: string | null }
  | { type: "set-mode"; modeId: string }
  | { type: "set-language"; language: string }
  | { type: "toggle-grammar" }
  | { type: "start-meeting"; recordOnly: boolean }
  | { type: "stop-meeting" };

export function shortModelCode(id: string, name: string): string {
  const lower = `${id} ${name}`.toLowerCase();
  if (lower.includes("parakeet")) return "PK";
  if (lower.includes("moonshine")) return "MS";
  if (lower.includes("qwen")) return "QW";
  if (lower.includes("turbo")) return "V3T";
  if (lower.includes("large-v3")) return "V3";
  if (lower.includes("large")) return "LG";
  if (lower.includes("medium")) return "MD";
  if (lower.includes("small")) return "SM";
  if (lower.includes("base")) return "BS";
  if (lower.includes("tiny")) return "TN";
  if (lower.includes("groq")) return "GQ";
  if (lower.includes("openai")) return "OA";
  if (lower.includes("deepgram")) return "DG";
  const words = name.replace(/[^a-zA-Z0-9 ]/g, " ").trim().split(/\s+/).filter(Boolean);
  if (words.length >= 2) return (words[0][0] + words[1][0]).toUpperCase();
  return name.slice(0, 3).toUpperCase() || "AI";
}

export function shortModeCode(id: string, name: string): string {
  switch (id) {
    case "raw":
      return "Aa";
    case "clean_up":
      return "✦";
    case "flow":
      return "≈";
    case "formal":
      return "Pro";
    case "casual":
      return "Hi";
    case "email":
      return "@";
    case "summary":
      return "Σ";
    case "code":
      return "</>";
    default: {
      const words = name.trim().split(/\s+/).filter(Boolean);
      if (words.length >= 2) return (words[0][0] + words[1][0]).toUpperCase();
      return name.slice(0, 3) || "AI";
    }
  }
}

function shortLangCode(code: string): string {
  if (code === "auto") return "∗";
  if (code === "bn") return "বা";
  if (code === "hi") return "हि";
  if (code === "ar") return "ع";
  if (code === "zh") return "中";
  if (code === "ja") return "日";
  if (code === "ko") return "한";
  return code.toUpperCase().slice(0, 2);
}

const DEFAULT_QUICK_LANGS = ["auto", "en", "bn", "hi", "es", "fr"];

export function buildQuickMenuSnapshot(meetingRecording: boolean): QuickMenuSnapshot {
  const { settings, modes, providers } = useSettingsStore.getState();
  const { downloaded } = useModelStore.getState();
  const historyCount = useHistoryStore.getState().entries.length;

  // Build list of available models: downloaded local STT models first, plus
  // configured cloud STT providers. Fall back to the active model if none are
  // marked downloaded yet (e.g. browser preview).
  const models: QuickModelItem[] = [];
  for (const m of STT_MODELS) {
    if (downloaded.has(m.id) || m.id === settings.active_stt_model) {
      models.push({
        id: m.id,
        cloudProviderId: null,
        label: m.label,
        shortCode: shortModelCode(m.id, m.label),
      });
    }
  }
  for (const p of providers) {
    if (p.uses.includes("stt") && p.api_key.trim().length > 0) {
      models.push({
        id: `cloud:${p.id}`,
        cloudProviderId: p.id,
        label: p.name,
        shortCode: shortModelCode(p.id, p.name),
      });
    }
  }
  if (models.length === 0) {
    const fallback = STT_MODELS[0];
    if (fallback) {
      models.push({
        id: fallback.id,
        cloudProviderId: null,
        label: fallback.label,
        shortCode: shortModelCode(fallback.id, fallback.label),
      });
    }
  }

  // Keep up to 7 styles so the sub-wheel stays spacious (plus Back petal = 8 max).
  const pinnedFirst = [
    ...modes.filter((m) => m.id === settings.active_mode_id || m.pinned),
    ...modes.filter((m) => m.id !== settings.active_mode_id && !m.pinned),
  ];
  const uniqueModes: QuickModeItem[] = [];
  const seenMode = new Set<string>();
  for (const m of pinnedFirst) {
    if (seenMode.has(m.id)) continue;
    seenMode.add(m.id);
    uniqueModes.push({
      id: m.id,
      name: m.name,
      shortCode: shortModeCode(m.id, m.name),
    });
    if (uniqueModes.length >= 6) break;
  }

  // Build quick languages, always ensuring the user's current language is included.
  const langCodes = [...DEFAULT_QUICK_LANGS];
  if (settings.language && !langCodes.includes(settings.language)) {
    langCodes.splice(1, 0, settings.language);
    if (langCodes.length > 6) langCodes.pop();
  }
  const languages: QuickLangItem[] = langCodes.map((code) => {
    const match = LANGUAGES.find((l) => l.code === code);
    const full = match ? match.name : code.toUpperCase();
    const label = code === "auto" ? "Auto" : full.split(" ")[0];
    return { code, label, shortCode: shortLangCode(code) };
  });

  return {
    activeSttModel: settings.active_stt_model,
    sttCloudProviderId: settings.stt_cloud_provider_id,
    models: models.slice(0, 6),
    activeModeId: settings.active_mode_id,
    modes: uniqueModes,
    language: settings.language || "auto",
    languages,
    inlineProofread: settings.inline_proofread,
    historyCount,
    meetingRecording,
  };
}

/** Mounted in the main dashboard window: keeps the overlay quick-menu in sync
 *  with real app state and executes any action clicked in the radial wheel. */
export function useQuickMenuBridge(): void {
  const activeSttModel = useSettingsStore((s) => s.settings.active_stt_model);
  const sttCloudProviderId = useSettingsStore((s) => s.settings.stt_cloud_provider_id);
  const activeModeId = useSettingsStore((s) => s.settings.active_mode_id);
  const language = useSettingsStore((s) => s.settings.language);
  const inlineProofread = useSettingsStore((s) => s.settings.inline_proofread);
  const modes = useSettingsStore((s) => s.modes);
  const providers = useSettingsStore((s) => s.providers);
  const downloaded = useModelStore((s) => s.downloaded);
  const historyCount = useHistoryStore((s) => s.entries.length);

  useEffect(() => {
    let meetingRec = false;

    const broadcast = () => {
      void emitEvent(QUICKMENU_STATE_EVENT, buildQuickMenuSnapshot(meetingRec));
    };

    transcriptsList()
      .then((list) => {
        meetingRec = list.some((t) => t.kind === "meeting" && t.status === "running" && !t.redo);
        broadcast();
      })
      .catch(() => broadcast());

    const unReq = listenEvent<void>(QUICKMENU_REQUEST_EVENT, () => broadcast());
    const unTx = listenEvent<Transcript>("transcript://update", (t) => {
      if (t.kind === "meeting") {
        meetingRec = t.status === "running" && !t.redo;
        broadcast();
      }
    });

    const unAct = listenEvent<QuickMenuAction>(QUICKMENU_ACTION_EVENT, async (action) => {
      const store = useSettingsStore.getState();
      switch (action.type) {
        case "set-model":
          if (action.cloudProviderId) {
            store.setSettings({ stt_cloud_provider_id: action.cloudProviderId });
          } else {
            store.setSettings({
              active_stt_model: action.modelId,
              stt_cloud_provider_id: null,
            });
          }
          break;
        case "set-mode":
          store.setActiveMode(action.modeId);
          break;
        case "set-language":
          store.setSettings({ language: action.language });
          break;
        case "toggle-grammar":
          store.setSettings({ inline_proofread: !store.settings.inline_proofread });
          break;
        case "start-meeting": {
          const nt = store.settings.notetaker;
          let cloud: { base_url: string; api_key: string; model: string } | undefined;
          if (!action.recordOnly && nt.stt && nt.stt !== "local") {
            const p = store.providers.find((x) => x.id === nt.stt);
            if (p && p.api_key.trim()) {
              cloud = {
                base_url: p.base_url,
                api_key: p.api_key,
                model: nt.stt_models[p.id] || p.stt_model || "",
              };
            }
          }
          try {
            await meetingStart(
              cloud,
              nt.language || store.settings.language || undefined,
              Boolean(nt.speakers),
              action.recordOnly
            );
          } catch (e) {
            console.warn("Quick menu meetingStart failed:", e);
          }
          break;
        }
        case "stop-meeting":
          try {
            await meetingStop();
          } catch (e) {
            console.warn("Quick menu meetingStop failed:", e);
          }
          break;
      }
      broadcast();
    });

    return () => {
      unReq.then((f) => f());
      unTx.then((f) => f());
      unAct.then((f) => f());
    };
  }, [
    activeSttModel,
    sttCloudProviderId,
    activeModeId,
    language,
    inlineProofread,
    modes,
    providers,
    downloaded,
    historyCount,
  ]);
}
