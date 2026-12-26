import type { AppTheme } from "../types";

export interface AppAccent {
  id: Exclude<AppTheme, "custom">;
  label: string;
  swatch: string;
  accent: string;
  hover: string;
  onAccent: string;
  blurb: string;
}

export interface AppThemePayload {
  id: AppTheme;
  customHex?: string;
}

// 5 one-click preset accents (the 6th slot in Appearance is the Color Wheel).
export const APP_THEMES: AppAccent[] = [
  { id: "orange", label: "Ember", swatch: "#f97316", accent: "#f97316", hover: "#ea580c", onAccent: "#1a1200", blurb: "The original Silent Voice warmth." },
  { id: "iris", label: "Iris", swatch: "#8b5cf6", accent: "#8b5cf6", hover: "#7c3aed", onAccent: "#ffffff", blurb: "Soft creative violet." },
  { id: "reef", label: "Reef", swatch: "#14b8a6", accent: "#14b8a6", hover: "#0d9488", onAccent: "#052620", blurb: "Fresh, easy teal." },
  { id: "rose", label: "Rose", swatch: "#f43f5e", accent: "#f43f5e", hover: "#e11d48", onAccent: "#ffffff", blurb: "Warm, bold pink-red." },
  { id: "meadow", label: "Meadow", swatch: "#22c55e", accent: "#22c55e", hover: "#16a34a", onAccent: "#04240f", blurb: "Vivid natural green." },
];

export const DEFAULT_CUSTOM_ACCENT = "#3b82f6";

export function normalizeHex(hex: string | undefined | null): string {
  if (!hex) return DEFAULT_CUSTOM_ACCENT;
  const clean = hex.trim().replace(/^#/, "");
  if (/^[0-9a-fA-F]{6}$/.test(clean)) return `#${clean.toLowerCase()}`;
  if (/^[0-9a-fA-F]{3}$/.test(clean)) {
    const [r, g, b] = clean.toLowerCase();
    return `#${r}${r}${g}${g}${b}${b}`;
  }
  return DEFAULT_CUSTOM_ACCENT;
}

export function hexToRgb(hex: string): [number, number, number] {
  const n = normalizeHex(hex).slice(1);
  return [
    parseInt(n.slice(0, 2), 16),
    parseInt(n.slice(2, 4), 16),
    parseInt(n.slice(4, 6), 16),
  ];
}

export function rgbToHex(r: number, g: number, b: number): string {
  const c = (v: number) => Math.max(0, Math.min(255, Math.round(v))).toString(16).padStart(2, "0");
  return `#${c(r)}${c(g)}${c(b)}`;
}

/** Pick dark or white text on top of any custom accent using WCAG luminance. */
export function contrastOnAccent(hex: string): string {
  const [r, g, b] = hexToRgb(hex).map((v) => {
    const s = v / 255;
    return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
  });
  const lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
  return lum > 0.34 ? "#111111" : "#ffffff";
}

/** Slightly deeper shade for hover states on custom accents. */
export function hoverShade(hex: string): string {
  const [r, g, b] = hexToRgb(hex);
  return rgbToHex(r * 0.86, g * 0.86, b * 0.86);
}

// "orange" is the built-in default in styles.css (and it alone adapts to
// light/dark), so for it we REMOVE the overrides and let the stylesheet win.
export function applyAppTheme(id: AppTheme, customHex?: string) {
  const s = document.documentElement.style;
  if (id === "custom") {
    const accent = normalizeHex(customHex);
    s.setProperty("--color-sv-accent", accent);
    s.setProperty("--color-sv-accent-hover", hoverShade(accent));
    s.setProperty("--color-sv-on-accent", contrastOnAccent(accent));
    return;
  }
  const t = APP_THEMES.find((x) => x.id === id);
  if (!t || t.id === "orange") {
    s.removeProperty("--color-sv-accent");
    s.removeProperty("--color-sv-accent-hover");
    s.removeProperty("--color-sv-on-accent");
    return;
  }
  s.setProperty("--color-sv-accent", t.accent);
  s.setProperty("--color-sv-accent-hover", t.hover);
  s.setProperty("--color-sv-on-accent", t.onAccent);
}
