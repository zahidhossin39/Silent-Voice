import { describe, it, expect } from "vitest";
import { pruneWith, entriesRemovedBy, customFromRetention, type PruneSettings } from "./historyPrune";
import type { HistoryEntry } from "../types";

const DAY = 86_400_000;
const NOW = new Date(2026, 10, 28, 12).getTime();

// Newest first, like the store keeps them: entry i is i days old.
function entries(n: number): HistoryEntry[] {
  return Array.from({ length: n }, (_, i) => ({
    id: i,
    timestamp: NOW - i * DAY,
    raw_text: "",
    processed_text: "",
    mode_id: "",
    model_id: "x",
    duration_ms: 0,
  }));
}

const keepAll: PruneSettings = {
  history_limit: 1000,
  history_retention: "never",
  history_retention_custom_value: 7,
  history_retention_custom_unit: "days",
};

describe("pruneWith", () => {
  it("keeps the newest entries up to the limit", () => {
    const out = pruneWith(entries(100), { ...keepAll, history_limit: 40 }, NOW);
    expect(out.map((e) => e.id)).toEqual(Array.from({ length: 40 }, (_, i) => i));
  });

  it("drops entries older than a custom window", () => {
    const s = { ...keepAll, history_retention: "custom" as const, history_retention_custom_value: 2, history_retention_custom_unit: "weeks" as const };
    expect(pruneWith(entries(30), s, NOW)).toHaveLength(15); // 0..14 days old
  });
});

describe("entriesRemovedBy", () => {
  it("counts what a lower limit would delete", () => {
    expect(entriesRemovedBy(entries(100), { ...keepAll, history_limit: 40 }, NOW)).toBe(60);
  });

  it("is zero when the new settings keep everything", () => {
    expect(entriesRemovedBy(entries(100), { ...keepAll, history_limit: 100 }, NOW)).toBe(0);
  });
});

describe("customFromRetention", () => {
  // Bug: switching Auto-delete to "Custom" started at 7 days and deleted
  // everything older than a week before the user could type a value.
  it("never shortens the window just by switching to Custom", () => {
    const list = entries(400);
    for (const r of ["never", "3d", "2w", "3m"] as const) {
      const before = { ...keepAll, history_retention: r };
      const after = { ...keepAll, history_retention: "custom" as const, ...customFromRetention(r)! };
      expect(entriesRemovedBy(pruneWith(list, before, NOW), after, NOW), r).toBe(0);
    }
  });
});
