import { describe, expect, it } from "vitest";
import {
  APP_THEMES,
  DEFAULT_CUSTOM_ACCENT,
  applyAppTheme,
  contrastOnAccent,
  hoverShade,
  normalizeHex,
} from "./appThemes";

describe("appThemes", () => {
  it("exposes 5 one-click presets without Ocean", () => {
    expect(APP_THEMES.map((t) => t.id)).toEqual([
      "orange",
      "iris",
      "reef",
      "rose",
      "meadow",
    ]);
  });

  it("normalizes 3-digit, 6-digit, and invalid hex values safely", () => {
    expect(normalizeHex("#38BDF8")).toBe("#38bdf8");
    expect(normalizeHex("abc")).toBe("#aabbcc");
    expect(normalizeHex("not-a-color")).toBe(DEFAULT_CUSTOM_ACCENT);
    expect(normalizeHex(undefined)).toBe(DEFAULT_CUSTOM_ACCENT);
  });

  it("picks WCAG-readable foreground text for light vs dark custom accents", () => {
    expect(contrastOnAccent("#facc15")).toBe("#111111"); // bright yellow -> dark text
    expect(contrastOnAccent("#38bdf8")).toBe("#111111"); // sky -> dark text
    expect(contrastOnAccent("#1d4ed8")).toBe("#ffffff"); // deep blue -> white text
    expect(contrastOnAccent("#9333ea")).toBe("#ffffff"); // purple -> white text
  });

  it("applies and clears CSS custom properties on documentElement", () => {
    const props = new Map<string, string>();
    const fakeDoc = {
      documentElement: {
        style: {
          setProperty: (k: string, v: string) => props.set(k, v),
          removeProperty: (k: string) => props.delete(k),
        },
      },
    };
    const orig = (globalThis as any).document;
    (globalThis as any).document = fakeDoc;
    try {
      applyAppTheme("custom", "#38bdf8");
      expect(props.get("--color-sv-accent")).toBe("#38bdf8");
      expect(props.get("--color-sv-accent-hover")).toBe(hoverShade("#38bdf8"));
      expect(props.get("--color-sv-on-accent")).toBe("#111111");

      applyAppTheme("iris");
      expect(props.get("--color-sv-accent")).toBe("#8b5cf6");
      expect(props.get("--color-sv-on-accent")).toBe("#ffffff");

      applyAppTheme("orange");
      expect(props.has("--color-sv-accent")).toBe(false);
    } finally {
      (globalThis as any).document = orig;
    }
  });
});
