import { create } from "zustand";
import { persist } from "zustand/middleware";
import type { HistoryEntry } from "../types";
import {
  isTauri,
  loadHistory,
  saveHistory,
  clearHistoryFile,
} from "../services/tauriBridge";
import { useSettingsStore } from "./settingsStore";
import { pruneWith } from "../services/historyPrune";

// Apply the user's history-limit (count cap) and retention window (age cap).
// Read non-reactively from the settings store so the two stores stay decoupled.
function prune(entries: HistoryEntry[]): HistoryEntry[] {
  return pruneWith(entries, useSettingsStore.getState().settings);
}

interface HistoryState {
  entries: HistoryEntry[];
  hydrated: boolean;
  hydrate: () => Promise<void>;
  add: (entry: Omit<HistoryEntry, "id">) => void;
  addFull: (entry: HistoryEntry) => void;
  update: (id: number, processedText: string) => void;
  retranscribe: (id: number, text: string, modelId: string) => void;
  remove: (id: number) => void;
  restore: (entry: HistoryEntry) => void;
  clear: () => void;
  reprune: () => void;
}

// History is stored as a local JSON file (%APPDATA%/SilentVoice/history.json) in
// the desktop build via Rust commands, and in localStorage in the browser
// preview. No database — just local files. (Per project decision.)
export const useHistoryStore = create<HistoryState>()(
  persist(
    (set, get) => ({
      entries: [],
      hydrated: false,

      hydrate: async () => {
        const fromFile = await loadHistory();
        if (fromFile !== null) {
          // Running in Tauri: the JSON file is the source of truth. Prune on
          // load so a retention window applies even to already-saved entries.
          const pruned = prune(fromFile);
          set({ entries: pruned, hydrated: true });
          if (isTauri() && pruned.length !== fromFile.length) saveHistory(pruned);
        } else {
          set({ hydrated: true });
        }
      },

      add: (entry) => {
        const full: HistoryEntry = { ...entry, id: Date.now() };
        get().addFull(full);
      },

      addFull: (entry) => {
        const existing = get().entries.filter((e) => e.id !== entry.id);
        const entries = prune([entry, ...existing]);
        set({ entries });
        if (isTauri()) saveHistory(entries);
      },

      update: (id, processedText) => {
        const entries = get().entries.map((e) =>
          e.id === id ? { ...e, processed_text: processedText } : e
        );
        set({ entries });
        if (isTauri()) saveHistory(entries);
      },

      // Replace an entry's text with a fresh transcription and record which
      // model produced it. Both raw and processed are set (no LLM was applied)
      // so the displayed text and any future edit-learning stay consistent.
      retranscribe: (id, text, modelId) => {
        const entries = get().entries.map((e) =>
          e.id === id
            ? { ...e, raw_text: text, processed_text: text, model_id: modelId }
            : e
        );
        set({ entries });
        if (isTauri()) saveHistory(entries);
      },

      remove: (id) => {
        const entries = get().entries.filter((e) => e.id !== id);
        set({ entries });
        if (isTauri()) saveHistory(entries);
      },

      // Undo a single delete: re-insert the entry and keep the list newest-first
      // (adding it back at its original chronological spot, not the top).
      restore: (entry) => {
        const entries = prune(
          [entry, ...get().entries].sort((a, b) => b.timestamp - a.timestamp)
        );
        set({ entries });
        if (isTauri()) saveHistory(entries);
      },

      clear: () => {
        set({ entries: [] });
        if (isTauri()) clearHistoryFile();
      },

      // Re-apply limit/retention to what's already stored — call when the
      // user changes either history setting.
      reprune: () => {
        const pruned = prune(get().entries);
        if (pruned.length !== get().entries.length) {
          set({ entries: pruned });
          if (isTauri()) saveHistory(pruned);
        }
      },
    }),
    {
      name: "silent-voice-history",
      // In Tauri the file is authoritative; skip rehydrating stale localStorage.
      skipHydration: false,
    }
  )
);
