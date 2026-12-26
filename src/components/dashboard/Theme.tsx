import { useMemo, useState } from "react";
import Page from "../shared/Page";
import { Info, Toggle } from "./settings/parts";
import ThemeSwitch from "../shared/ThemeSwitch";
import PetalQuickMenu from "../overlay/PetalQuickMenu";
import ColorWheelPicker from "./ColorWheelPicker";
import { DEFAULT_SETTINGS, useSettingsStore } from "../../stores/settingsStore";
import { APP_THEMES, applyAppTheme, contrastOnAccent, normalizeHex } from "../../services/appThemes";
import { emitEvent } from "../../services/tauriBridge";
import {
  QUICK_WHEEL_CATALOG,
  QUICK_WHEEL_MAX_ITEMS,
  QUICK_WHEEL_MAX_SIZE,
  QUICK_WHEEL_MIN_ITEMS,
  QUICK_WHEEL_MIN_SIZE,
  buildQuickMenuSnapshot,
} from "../../services/quickMenuSync";
import type { PopupTheme, PopupSurface, QuickWheelItemId } from "../../types";

// Accent palettes for the grammar-suggestion popup. Order + ids match
// squiggle.rs PALETTES exactly.
const PALETTES: {
  id: PopupTheme;
  label: string;
  dot: string;
  bg: string;
  pill: string;
  deep: string;
  deepHover: string;
  blurb: string;
}[] = [
  { id: "violet", label: "Violet", dot: "#a78bfa", bg: "rgba(167,139,250,.14)", pill: "rgba(167,139,250,.30)", deep: "#2f2746", deepHover: "#5f4f8e", blurb: "Calm, creative. Reads as “improve”, not “wrong”." },
  { id: "teal", label: "Teal", dot: "#2dd4bf", bg: "rgba(45,212,191,.13)", pill: "rgba(45,212,191,.28)", deep: "#0d3b35", deepHover: "#1a786c", blurb: "Fresh and quiet. Easy on the eyes for long edits." },
  { id: "amber-blue", label: "Amber → Blue", dot: "#388bfd", bg: "rgba(56,139,253,.15)", pill: "rgba(56,139,253,.30)", deep: "#102747", deepHover: "#204f90", blurb: "Diff-style: warm original, cool fix. Colorblind-safe." },
  { id: "orange", label: "Orange", dot: "#f97316", bg: "rgba(249,115,22,.13)", pill: "rgba(249,115,22,.28)", deep: "#462006", deepHover: "#8e410c", blurb: "Matches Silent Voice’s own accent." },
  { id: "brightness", label: "Brightness", dot: "#8b93a7", bg: "rgba(255,255,255,.10)", pill: "rgba(255,255,255,.16)", deep: "#27292f", deepHover: "#4f535f", blurb: "No hue at all — pure light/dark contrast." },
];

type Accent = (typeof PALETTES)[number];
type SurfaceTokens = (typeof SURFACES)[PopupSurface];

function PrimaryPill({ accent, text }: { accent: Accent; text: string }) {
  const [hover, setHover] = useState(false);
  return (
    <span
      onMouseEnter={() => setHover(true)}
      onMouseLeave={() => setHover(false)}
      className="inline-flex cursor-pointer items-center gap-2 rounded-lg py-[5px] pl-3.5 pr-[5px] transition-colors"
      style={{ background: hover ? accent.deepHover : accent.deep }}
    >
      <span className="text-[15px] font-semibold" style={{ color: accent.dot }}>
        {text}
      </span>
      <span
        className="grid h-6 w-6 place-items-center rounded-md text-[13px] leading-none"
        style={{ background: "rgba(255,255,255,0.08)", color: accent.dot }}
      >
        ↵
      </span>
    </span>
  );
}

const SURFACES: Record<
  PopupSurface,
  {
    bg: string;
    fg: string;
    muted: string;
    alt: string;
    line: string;
    footer: string;
    chip: string;
  }
> = {
  dark: {
    bg: "#151a26",
    fg: "#e8ebf2",
    muted: "#8b93a7",
    alt: "#aab2c4",
    line: "rgba(255,255,255,.10)",
    footer: "rgba(255,255,255,.045)",
    chip: "rgba(255,255,255,.05)",
  },
  light: {
    bg: "#ffffff",
    fg: "#1a1e28",
    muted: "#5c6473",
    alt: "#4a5162",
    line: "rgba(0,0,0,.09)",
    footer: "rgba(0,0,0,.028)",
    chip: "rgba(0,0,0,.045)",
  },
};

const SURFACE_OPTS: { id: PopupSurface; label: string; blurb: string }[] = [
  { id: "dark", label: "Dark", blurb: "Reads well over editors and dark apps." },
  { id: "light", label: "Light", blurb: "Classic white card, like most spellcheckers." },
];

function sizeDescriptor(px: number): string {
  if (px <= 350) return "Compact";
  if (px <= 440) return "Balanced";
  if (px <= 500) return "Roomy";
  return "Large";
}

export default function Theme() {
  const popupTheme = useSettingsStore((s) => s.settings.popup_theme);
  const popupSurface = useSettingsStore((s) => s.settings.popup_surface);
  const appTheme = useSettingsStore((s) => s.settings.app_theme);
  const customAccent = useSettingsStore((s) => s.settings.custom_accent_color);
  const theme = useSettingsStore((s) => s.settings.theme);
  const wheelEnabled = useSettingsStore((s) => s.settings.quick_wheel_enabled);
  const wheelSize = useSettingsStore((s) => s.settings.quick_wheel_size);
  const wheelItems = useSettingsStore((s) => s.settings.quick_wheel_items);
  const activeSttModel = useSettingsStore((s) => s.settings.active_stt_model);
  const activeModeId = useSettingsStore((s) => s.settings.active_mode_id);
  const language = useSettingsStore((s) => s.settings.language);
  const inlineProofread = useSettingsStore((s) => s.settings.inline_proofread);
  const setSettings = useSettingsStore((s) => s.setSettings);

  const accent = PALETTES.find((p) => p.id === popupTheme) ?? PALETTES[0];
  const surfaceTokens = SURFACES[popupSurface] ?? SURFACES.dark;

  const catalogById = useMemo(
    () => new Map(QUICK_WHEEL_CATALOG.map((item) => [item.id, item])),
    []
  );

  const activeItems = useMemo<QuickWheelItemId[]>(
    () =>
      Array.isArray(wheelItems) && wheelItems.length >= QUICK_WHEEL_MIN_ITEMS
        ? wheelItems
        : DEFAULT_SETTINGS.quick_wheel_items,
    [wheelItems]
  );

  const availableToAdd = useMemo(
    () => QUICK_WHEEL_CATALOG.filter((entry) => !activeItems.includes(entry.id)),
    [activeItems]
  );

  const previewSnapshot = useMemo(
    () => buildQuickMenuSnapshot(false),
    // Rebuild live preview whenever any relevant wheel/app state changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [wheelEnabled, wheelSize, activeItems, activeSttModel, activeModeId, language, inlineProofread]
  );

  const canAddMore = activeItems.length < QUICK_WHEEL_MAX_ITEMS;
  const canRemove = activeItems.length > QUICK_WHEEL_MIN_ITEMS;

  const addWheelItem = (id: QuickWheelItemId) => {
    if (!canAddMore || activeItems.includes(id)) return;
    setSettings({ quick_wheel_items: [...activeItems, id] });
  };

  const removeWheelItem = (id: QuickWheelItemId) => {
    if (!canRemove) return;
    setSettings({ quick_wheel_items: activeItems.filter((x) => x !== id) });
  };

  const moveWheelItem = (idx: number, delta: -1 | 1) => {
    const nextIdx = idx + delta;
    if (nextIdx < 0 || nextIdx >= activeItems.length) return;
    const copy = [...activeItems];
    const [moved] = copy.splice(idx, 1);
    copy.splice(nextIdx, 0, moved);
    setSettings({ quick_wheel_items: copy });
  };

  const resetWheelDefaults = () => {
    setSettings({
      quick_wheel_enabled: DEFAULT_SETTINGS.quick_wheel_enabled,
      quick_wheel_size: DEFAULT_SETTINGS.quick_wheel_size,
      quick_wheel_items: [...DEFAULT_SETTINGS.quick_wheel_items],
    });
  };

  // Scale preview proportionally to the user's size slider (210px..330px box).
  const previewPx = Math.round(
    210 +
      ((wheelSize - QUICK_WHEEL_MIN_SIZE) /
        (QUICK_WHEEL_MAX_SIZE - QUICK_WHEEL_MIN_SIZE)) *
        120
  );

  const selectAccent = (id: typeof appTheme, hex?: string) => {
    const resolvedHex = hex ? normalizeHex(hex) : normalizeHex(customAccent);
    applyAppTheme(id, resolvedHex);
    void emitEvent("app-theme://changed", { id, customHex: resolvedHex });
    setSettings(
      id === "custom"
        ? { app_theme: "custom", custom_accent_color: resolvedHex }
        : { app_theme: id }
    );
  };

  return (
    <Page
      title="Appearance"
      subtitle={
        <span className="inline-flex items-center gap-1.5">
          Colors, floating quick wheel, and grammar popup styling.
          <Info
            label="appearance"
            text="Customize light or dark mode, the app accent color, what appears on your circular quick wheel and how big it opens, plus the inline grammar card."
          />
        </span>
      }
    >
      {/* Color mode */}
      <section className="mb-10">
        <h2 className="mb-1 text-sm font-medium text-sv-text">Color mode</h2>
        <p className="mb-4 text-xs text-sv-muted">
          Light, dark, or matching Windows for the whole window. Also available
          any time from the bottom of the sidebar.
        </p>
        <div className="flex items-center gap-4 rounded-xl border border-sv-border bg-sv-surface px-4 py-3.5">
          <ThemeSwitch />
          <div className="min-w-0">
            <div className="text-sm font-medium text-sv-text">
              {theme === "system" ? "Match Windows" : theme === "light" ? "Light" : "Dark"}
            </div>
            <div className="text-xs text-sv-muted">
              {theme === "system"
                ? "Switches between light and dark when Windows does."
                : theme === "light"
                ? "Bright surfaces — best in a well-lit room."
                : "Dim surfaces — easier at night and on long sessions."}
            </div>
          </div>
        </div>
      </section>

      {/* App accent */}
      <section className="mb-10">
        <div className="mb-1 flex items-center gap-2">
          <h2 className="text-sm font-medium text-sv-text">App accent</h2>
          <span className="rounded-full border border-sv-accent/40 px-2 py-0.5 text-[10px] font-medium uppercase tracking-wide text-sv-accent">
            Whole app
          </span>
        </div>
        <p className="mb-4 text-xs text-sv-muted">
          Colors the sidebar, buttons, links, focus rings, and the recording
          pill. Applies the moment you pick it.
        </p>
        <div className="grid grid-cols-2 gap-3 sm:grid-cols-3">
          {APP_THEMES.map((t) => {
            const selected = t.id === appTheme;
            return (
              <button
                key={t.id}
                onClick={() => selectAccent(t.id)}
                aria-pressed={selected}
                className={`group flex items-center gap-3 rounded-xl border px-3.5 py-3 text-left transition ${
                  selected
                    ? "border-sv-accent bg-sv-surface-2"
                    : "border-sv-border bg-sv-surface hover:border-sv-muted/50 hover:bg-sv-surface-2"
                }`}
              >
                <span
                  className="grid h-9 w-9 shrink-0 place-items-center rounded-lg ring-1 ring-white/10"
                  style={{ background: t.accent }}
                >
                  {selected && <Check style={{ color: t.onAccent }} />}
                </span>
                <span className="min-w-0 flex-1">
                  <span className="block text-sm font-medium text-sv-text">
                    {t.label}
                  </span>
                  <span className="block truncate text-xs text-sv-muted">
                    {t.blurb}
                  </span>
                </span>
              </button>
            );
          })}

          {/* 6th slot: Custom Color Wheel */}
          {(() => {
            const selected = appTheme === "custom";
            const hex = normalizeHex(customAccent);
            return (
              <button
                type="button"
                onClick={() => selectAccent("custom", hex)}
                aria-pressed={selected}
                className={`group flex items-center gap-3 rounded-xl border px-3.5 py-3 text-left transition ${
                  selected
                    ? "border-sv-accent bg-sv-surface-2"
                    : "border-sv-border bg-sv-surface hover:border-sv-muted/50 hover:bg-sv-surface-2"
                }`}
              >
                <span
                  className="grid h-9 w-9 shrink-0 place-items-center rounded-full ring-1 ring-white/15"
                  style={{
                    background:
                      "conic-gradient(#ef4444, #f59e0b, #22c55e, #06b6d4, #3b82f6, #a855f7, #ec4899, #ef4444)",
                  }}
                >
                  <span
                    className="grid h-5 w-5 place-items-center rounded-full ring-2 ring-sv-surface"
                    style={{ background: hex }}
                  >
                    {selected && <Check style={{ color: contrastOnAccent(hex) }} />}
                  </span>
                </span>
                <span className="min-w-0 flex-1">
                  <span className="block text-sm font-medium text-sv-text">
                    Color wheel
                  </span>
                  <span className="block truncate font-mono text-xs text-sv-muted">
                    {selected ? hex : "Pick any color"}
                  </span>
                </span>
              </button>
            );
          })()}
        </div>

        {appTheme === "custom" && (
          <ColorWheelPicker
            value={customAccent}
            onChange={(hex) => selectAccent("custom", hex)}
          />
        )}
      </section>

      {/* Floating quick wheel (Petal Iris) */}
      <section className="mb-10 border-t border-sv-border pt-8">
        <div className="mb-4 flex flex-wrap items-start justify-between gap-3">
          <div>
            <div className="flex items-center gap-2">
              <h2 className="text-sm font-medium text-sv-text">Floating quick wheel</h2>
              <span className="rounded-full border border-sv-accent/40 px-2 py-0.5 text-[10px] font-medium uppercase tracking-wide text-sv-accent">
                Pill
              </span>
            </div>
            <p className="mt-1 text-xs text-sv-muted">
              Left-click the floating pill to bloom a circular petal wheel. Pick
              which controls appear around the circle and set its size to your liking.
            </p>
          </div>
          <div className="flex items-center gap-3">
            <button
              type="button"
              onClick={resetWheelDefaults}
              className="rounded-lg border border-sv-border px-2.5 py-1 text-xs text-sv-muted transition hover:border-sv-muted/60 hover:text-sv-text"
            >
              Reset defaults
            </button>
            <Toggle
              checked={wheelEnabled}
              onChange={(checked) => setSettings({ quick_wheel_enabled: checked })}
              label="Enable floating quick wheel"
            />
          </div>
        </div>

        <div
          className={`grid gap-8 lg:grid-cols-[minmax(0,1.05fr)_minmax(0,0.95fr)] transition-opacity ${
            wheelEnabled ? "opacity-100" : "opacity-55"
          }`}
        >
          {/* Left: size slider + petal slot customization */}
          <div className="space-y-6">
            {/* Wheel size slider */}
            <div className="rounded-xl border border-sv-border bg-sv-surface p-4">
              <div className="mb-2 flex items-center justify-between gap-2">
                <label
                  htmlFor="quick-wheel-size"
                  className="text-sm font-medium text-sv-text"
                >
                  Wheel size
                </label>
                <span className="inline-flex items-center gap-1.5 rounded-md border border-sv-border bg-sv-surface-2 px-2 py-0.5 font-mono text-xs text-sv-text">
                  <span>{wheelSize}px</span>
                  <span className="text-sv-muted">· {sizeDescriptor(wheelSize)}</span>
                </span>
              </div>
              <input
                id="quick-wheel-size"
                type="range"
                min={QUICK_WHEEL_MIN_SIZE}
                max={QUICK_WHEEL_MAX_SIZE}
                step={10}
                value={wheelSize}
                disabled={!wheelEnabled}
                onChange={(e) =>
                  setSettings({ quick_wheel_size: Number(e.target.value) })
                }
                className="w-full cursor-pointer accent-sv-accent disabled:cursor-not-allowed"
              />
              <div className="mt-1.5 flex justify-between text-[11px] text-sv-muted">
                <span>Compact ({QUICK_WHEEL_MIN_SIZE}px)</span>
                <span>Default ({DEFAULT_SETTINGS.quick_wheel_size}px)</span>
                <span>Large ({QUICK_WHEEL_MAX_SIZE}px)</span>
              </div>
            </div>

            {/* Active petals in clockwise order */}
            <div className="rounded-xl border border-sv-border bg-sv-surface p-4">
              <div className="mb-3 flex items-center justify-between">
                <div>
                  <h3 className="text-sm font-medium text-sv-text">
                    Petals on your wheel
                  </h3>
                  <p className="text-xs text-sv-muted">
                    Ordered clockwise starting at 12 o’clock ({QUICK_WHEEL_MIN_ITEMS}–
                    {QUICK_WHEEL_MAX_ITEMS} petals).
                  </p>
                </div>
                <span className="rounded-full border border-sv-border bg-sv-surface-2 px-2.5 py-0.5 font-mono text-[11px] text-sv-muted">
                  {activeItems.length} / {QUICK_WHEEL_MAX_ITEMS}
                </span>
              </div>

              <div className="space-y-1.5">
                {activeItems.map((id, idx) => {
                  const meta = catalogById.get(id);
                  if (!meta) return null;
                  return (
                    <div
                      key={id}
                      className="flex items-center gap-2.5 rounded-lg border border-sv-border bg-sv-surface-2/60 px-3 py-2"
                    >
                      <span className="w-5 shrink-0 font-mono text-[11px] text-sv-muted">
                        {idx + 1}.
                      </span>
                      <div className="min-w-0 flex-1">
                        <div className="flex items-center gap-1.5 text-xs font-medium text-sv-text">
                          <span>{meta.label}</span>
                          {meta.hasSubmenu && (
                            <span className="rounded bg-sv-surface px-1.5 py-0.5 text-[10px] text-sv-muted">
                              sub-wheel
                            </span>
                          )}
                        </div>
                        <div className="truncate text-[11px] text-sv-muted">
                          {meta.description}
                        </div>
                      </div>
                      <div className="flex shrink-0 items-center gap-1">
                        <button
                          type="button"
                          disabled={!wheelEnabled || idx === 0}
                          onClick={() => moveWheelItem(idx, -1)}
                          title="Move earlier clockwise"
                          aria-label={`Move ${meta.label} up`}
                          className="grid h-6 w-6 place-items-center rounded border border-sv-border text-xs text-sv-muted transition hover:border-sv-muted/60 hover:text-sv-text disabled:opacity-35"
                        >
                          ↑
                        </button>
                        <button
                          type="button"
                          disabled={!wheelEnabled || idx === activeItems.length - 1}
                          onClick={() => moveWheelItem(idx, 1)}
                          title="Move later clockwise"
                          aria-label={`Move ${meta.label} down`}
                          className="grid h-6 w-6 place-items-center rounded border border-sv-border text-xs text-sv-muted transition hover:border-sv-muted/60 hover:text-sv-text disabled:opacity-35"
                        >
                          ↓
                        </button>
                        <button
                          type="button"
                          disabled={!wheelEnabled || !canRemove}
                          onClick={() => removeWheelItem(id)}
                          title={
                            canRemove
                              ? `Remove ${meta.label}`
                              : `Keep at least ${QUICK_WHEEL_MIN_ITEMS} petals`
                          }
                          aria-label={`Remove ${meta.label}`}
                          className="grid h-6 w-6 place-items-center rounded border border-sv-border text-xs text-sv-muted transition hover:border-sv-bad/60 hover:text-sv-bad disabled:opacity-35"
                        >
                          ×
                        </button>
                      </div>
                    </div>
                  );
                })}
              </div>
            </div>

            {/* Add more controls */}
            <div className="rounded-xl border border-sv-border bg-sv-surface p-4">
              <div className="mb-2.5 flex items-center justify-between">
                <h3 className="text-sm font-medium text-sv-text">Add to wheel</h3>
                {!canAddMore && (
                  <span className="text-[11px] text-sv-muted">
                    Remove a petal above to swap in another
                  </span>
                )}
              </div>
              {availableToAdd.length === 0 ? (
                <p className="text-xs text-sv-muted">
                  All available quick controls are already on your wheel.
                </p>
              ) : (
                <div className="flex flex-wrap gap-2">
                  {availableToAdd.map((entry) => (
                    <button
                      key={entry.id}
                      type="button"
                      disabled={!wheelEnabled || !canAddMore}
                      onClick={() => addWheelItem(entry.id)}
                      title={entry.description}
                      className="inline-flex items-center gap-1.5 rounded-lg border border-sv-border bg-sv-surface-2/70 px-2.5 py-1.5 text-xs text-sv-text transition hover:border-sv-accent hover:bg-sv-surface-2 disabled:cursor-not-allowed disabled:opacity-40"
                    >
                      <span className="text-sv-accent">+</span>
                      <span>{entry.label}</span>
                    </button>
                  ))}
                </div>
              )}
            </div>
          </div>

          {/* Right: live interactive Petal Iris preview */}
          <div className="lg:sticky lg:top-7 lg:self-start">
            <h3 className="mb-3 text-sm font-medium text-sv-muted">
              Live wheel preview
            </h3>
            <div className="grid min-h-[370px] place-items-center rounded-xl border border-sv-border bg-[repeating-linear-gradient(135deg,#0d1017,#0d1017_12px,#0f131b_12px,#0f131b_24px)] p-5">
              <div
                className="transition-[width,height] duration-150 ease-out"
                style={{ width: previewPx, height: previewPx }}
              >
                <PetalQuickMenu
                  snapshot={previewSnapshot}
                  tts="idle"
                  onAction={() => {}}
                  onReadAloud={() => {}}
                  onOpenRoute={() => {}}
                  onClose={() => {}}
                  previewMode
                />
              </div>
            </div>
            <p className="mt-3 text-center text-xs text-sv-muted">
              Hover or click slices to test your layout. Changes apply to the
              floating pill immediately.
            </p>
          </div>
        </div>
      </section>

      {/* Grammar popup */}
      <div className="mb-4 border-t border-sv-border pt-8">
        <div className="flex items-center gap-2">
          <h2 className="text-sm font-medium text-sv-text">Grammar popup</h2>
          <span className="rounded-full border border-sv-border px-2 py-0.5 text-[10px] font-medium uppercase tracking-wide text-sv-muted">
            Popup only
          </span>
        </div>
        <p className="mt-1 text-xs text-sv-muted">
          The suggestion card that appears over your text as you write. Its
          accent is independent of the app accent — the card stays dark so it
          looks right in any app.
        </p>
      </div>

      <div className="grid gap-8 lg:grid-cols-[minmax(0,1fr)_minmax(0,1fr)]">
        <div className="space-y-8">
          <section>
            <h2 className="mb-3 text-sm font-medium text-sv-muted">Surface</h2>
            <div className="grid grid-cols-2 gap-3">
              {SURFACE_OPTS.map((o) => {
                const selected = o.id === popupSurface;
                const tokens = SURFACES[o.id];
                return (
                  <button
                    key={o.id}
                    onClick={() => setSettings({ popup_surface: o.id })}
                    aria-pressed={selected}
                    className={`flex items-center gap-3 rounded-xl border px-3.5 py-3 text-left transition ${
                      selected
                        ? "border-sv-accent bg-sv-surface-2"
                        : "border-sv-border bg-sv-surface hover:border-sv-muted/50 hover:bg-sv-surface-2"
                    }`}
                  >
                    <span
                      className="grid h-9 w-9 shrink-0 place-items-center rounded-lg ring-1 ring-white/10"
                      style={{ background: tokens.bg }}
                    >
                      <span className="text-xs font-semibold" style={{ color: tokens.fg }}>
                        Aa
                      </span>
                    </span>
                    <span className="min-w-0 flex-1">
                      <span className="flex items-center gap-1.5 text-sm font-medium text-sv-text">
                        {o.label}
                        {selected && <Check className="text-sv-accent" />}
                      </span>
                      <span className="block truncate text-xs text-sv-muted">
                        {o.blurb}
                      </span>
                    </span>
                  </button>
                );
              })}
            </div>
          </section>

          <section>
            <h2 className="mb-3 text-sm font-medium text-sv-muted">Accent</h2>
            <div className="space-y-2.5">
              {PALETTES.map((p) => {
                const selected = p.id === popupTheme;
                return (
                  <button
                    key={p.id}
                    onClick={() => setSettings({ popup_theme: p.id })}
                    aria-pressed={selected}
                    className={`flex w-full items-center gap-3.5 rounded-xl border px-4 py-3 text-left transition ${
                      selected
                        ? "border-sv-accent bg-sv-surface-2"
                        : "border-sv-border bg-sv-surface hover:border-sv-muted/50 hover:bg-sv-surface-2"
                    }`}
                  >
                    <span
                      className="h-6 w-6 shrink-0 rounded-full ring-2 ring-white/10"
                      style={{ background: p.dot }}
                    />
                    <span className="min-w-0 flex-1">
                      <span className="block text-sm font-medium text-sv-text">
                        {p.label}
                      </span>
                      <span className="block truncate text-xs text-sv-muted">
                        {p.blurb}
                      </span>
                    </span>
                    <span
                      className={`grid h-5 w-5 shrink-0 place-items-center rounded-full border transition ${
                        selected
                          ? "border-sv-accent bg-sv-accent text-sv-on-accent"
                          : "border-sv-border"
                      }`}
                    >
                      {selected && <Check />}
                    </span>
                  </button>
                );
              })}
            </div>
          </section>
        </div>

        <section className="lg:sticky lg:top-7 lg:self-start">
          <h2 className="mb-3 text-sm font-medium text-sv-muted">Preview</h2>
          <div className="grid min-h-[340px] place-items-center rounded-xl border border-sv-border bg-[repeating-linear-gradient(135deg,#0d1017,#0d1017_12px,#0f131b_12px,#0f131b_24px)] p-6">
            <InsightsPreview accent={accent} surface={surfaceTokens} />
          </div>
          <p className="mt-3 text-center text-xs text-sv-muted">
            Hover a flagged word in your real text to see this. Click the fix to
            apply it — no extra button.
          </p>
        </section>
      </div>
    </Page>
  );
}

function Check({ className = "", style }: { className?: string; style?: React.CSSProperties }) {
  return (
    <svg viewBox="0 0 24 24" className={`h-3 w-3 ${className}`} style={style} fill="none" stroke="currentColor" strokeWidth={3} strokeLinecap="round" strokeLinejoin="round">
      <path d="M5 12l5 5 9-10" />
    </svg>
  );
}

function InsightsPreview({ accent, surface }: { accent: Accent; surface: SurfaceTokens }) {
  return (
    <div
      className="w-[300px] overflow-hidden rounded-[20px] shadow-2xl"
      style={{ background: surface.bg, border: `1.5px solid ${accent.dot}` }}
    >
      <div className="px-4 pb-3 pt-3.5">
        <div className="text-[15px] font-semibold" style={{ color: surface.fg }}>
          Grammar Insights
        </div>
        <div className="mt-0.5 text-[12px]" style={{ color: surface.muted }}>
          This sentence needs a small fix
        </div>
      </div>
      <div className="px-2.5">
        <PrimaryPill accent={accent} text="their meeting" />
      </div>
      <div className="mt-0.5 px-2.5 pb-1">
        <div className="px-3.5 py-2 text-[14px]" style={{ color: surface.alt }}>
          there meeting
        </div>
        <div
          className="border-t px-3.5 py-2 text-[14px]"
          style={{ borderColor: surface.line, color: surface.alt }}
        >
          they’re meeting
        </div>
      </div>
      <Footer accent={accent} surface={surface} />
    </div>
  );
}

function Footer({ accent, surface }: { accent: Accent; surface: SurfaceTokens }) {
  return (
    <div
      className="flex items-center gap-6 px-4 py-3 text-[13px]"
      style={{ background: surface.footer, color: surface.fg }}
    >
      <span className="flex items-center gap-1.5">
        <svg viewBox="0 0 24 24" className="h-4 w-4" fill="none" stroke={accent.dot} strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round">
          <path d="M4 5.5A1.5 1.5 0 0 1 5.5 4H18a1 1 0 0 1 1 1v13.5a1 1 0 0 1-1 1H6a2 2 0 0 0-2 2z" />
          <path d="M4 17.5A1.5 1.5 0 0 1 5.5 16H19" />
        </svg>
        Add to dictionary
      </span>
      <span className="flex items-center gap-1.5" style={{ color: surface.muted }}>
        <svg viewBox="0 0 24 24" className="h-3.5 w-3.5" fill="none" stroke="currentColor" strokeWidth={2} strokeLinecap="round" strokeLinejoin="round">
          <path d="M6 6l12 12M18 6L6 18" />
        </svg>
        Dismiss
      </span>
    </div>
  );
}
