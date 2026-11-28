import type { HistoryEntry, Settings } from "../types";

const HOUR_MS = 3_600_000;
const DAY_MS = 86_400_000;
const RETENTION_MS: Record<string, number> = {
  "3d": 3 * DAY_MS,
  "2w": 14 * DAY_MS,
  "3m": 90 * DAY_MS,
};
const UNIT_MS: Record<string, number> = {
  hours: HOUR_MS,
  days: DAY_MS,
  weeks: 7 * DAY_MS,
  months: 30 * DAY_MS,
};

export type PruneSettings = Pick<
  Settings,
  | "history_limit"
  | "history_retention"
  | "history_retention_custom_value"
  | "history_retention_custom_unit"
>;

/** Apply the history limit (count cap) and retention window (age cap). */
export function pruneWith(
  entries: HistoryEntry[],
  s: PruneSettings,
  now = Date.now()
): HistoryEntry[] {
  let out = entries;
  const window =
    s.history_retention === "custom"
      ? (Number(s.history_retention_custom_value) || 0) *
        (UNIT_MS[s.history_retention_custom_unit] ?? DAY_MS)
      : RETENTION_MS[s.history_retention];
  if (window > 0) out = out.filter((e) => now - e.timestamp <= window);
  const limit = s.history_limit > 0 ? s.history_limit : 1000;
  return out.length > limit ? out.slice(0, limit) : out;
}

/** How many entries a settings change would delete for good. */
export function entriesRemovedBy(
  entries: HistoryEntry[],
  next: PruneSettings,
  now = Date.now()
): number {
  return entries.length - pruneWith(entries, next, now).length;
}

/**
 * Starting value when the user switches Auto-delete to "Custom", matched to
 * the window they had, so switching alone never shortens it.
 */
export function customFromRetention(
  r: Settings["history_retention"]
): Pick<Settings, "history_retention_custom_value" | "history_retention_custom_unit"> | null {
  switch (r) {
    case "3d":
      return { history_retention_custom_value: 3, history_retention_custom_unit: "days" };
    case "2w":
      return { history_retention_custom_value: 2, history_retention_custom_unit: "weeks" };
    case "3m":
      return { history_retention_custom_value: 3, history_retention_custom_unit: "months" };
    case "never":
      // The picker's max (999 months): "never" must not start deleting either.
      return { history_retention_custom_value: 999, history_retention_custom_unit: "months" };
    default:
      return null;
  }
}
