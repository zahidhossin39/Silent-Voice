import { useEffect, useRef, useState } from "react";
import { applyAppTheme, hexToRgb, normalizeHex, rgbToHex } from "../../services/appThemes";

function rgbToHsv(r: number, g: number, b: number): [number, number, number] {
  const rn = r / 255;
  const gn = g / 255;
  const bn = b / 255;
  const max = Math.max(rn, gn, bn);
  const min = Math.min(rn, gn, bn);
  const d = max - min;
  let h = 0;
  if (d !== 0) {
    if (max === rn) h = ((gn - bn) / d + (gn < bn ? 6 : 0)) * 60;
    else if (max === gn) h = ((bn - rn) / d + 2) * 60;
    else h = ((rn - gn) / d + 4) * 60;
  }
  const s = max === 0 ? 0 : d / max;
  return [h, s, max];
}

function hsvToRgb(h: number, s: number, v: number): [number, number, number] {
  const c = v * s;
  const x = c * (1 - Math.abs(((h / 60) % 2) - 1));
  const m = v - c;
  let r = 0;
  let g = 0;
  let b = 0;
  if (h < 60) [r, g, b] = [c, x, 0];
  else if (h < 120) [r, g, b] = [x, c, 0];
  else if (h < 180) [r, g, b] = [0, c, x];
  else if (h < 240) [r, g, b] = [0, x, c];
  else if (h < 300) [r, g, b] = [x, 0, c];
  else [r, g, b] = [c, 0, x];
  return [
    Math.round((r + m) * 255),
    Math.round((g + m) * 255),
    Math.round((b + m) * 255),
  ];
}

const WHEEL_PX = 168;
const QUICK_SWATCHES = [
  { label: "Cobalt", hex: "#3b82f6" },
  { label: "Sky", hex: "#38bdf8" },
  { label: "Gold", hex: "#f59e0b" },
  { label: "Coral", hex: "#fb7185" },
  { label: "Mint", hex: "#34d399" },
  { label: "Orchid", hex: "#d946ef" },
];

interface ColorWheelPickerProps {
  value: string;
  onChange: (hex: string) => void;
}

export default function ColorWheelPicker({ value, onChange }: ColorWheelPickerProps) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const draggingRef = useRef(false);
  const saveTimerRef = useRef<number | null>(null);
  const latestHexRef = useRef(normalizeHex(value));

  const normalized = normalizeHex(value);
  const [r0, g0, b0] = hexToRgb(normalized);
  const [h0, s0, v0] = rgbToHsv(r0, g0, b0);

  const [hsv, setHsv] = useState<[number, number, number]>([h0, s0, Math.max(0.3, v0)]);
  const [hexDraft, setHexDraft] = useState(normalized);

  useEffect(() => {
    return () => {
      if (saveTimerRef.current) window.clearTimeout(saveTimerRef.current);
    };
  }, []);

  // Sync external hex changes (e.g. clicking a quick swatch or settings sync)
  useEffect(() => {
    const norm = normalizeHex(value);
    setHexDraft(norm);
    const [r, g, b] = hexToRgb(norm);
    const [nh, ns, nv] = rgbToHsv(r, g, b);
    setHsv((prev) => {
      // Preserve hue when saturation is ~0 (gray/white center) so puck doesn't jump
      return [ns < 0.01 ? prev[0] : nh, ns, Math.max(0.3, nv)];
    });
  }, [value]);

  const [hue, sat, val] = hsv;

  // Draw crisp retina HSV color wheel whenever brightness (`val`) changes.
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const dpr = Math.min(2, window.devicePixelRatio || 1);
    const size = Math.round(WHEEL_PX * dpr);
    if (canvas.width !== size || canvas.height !== size) {
      canvas.width = size;
      canvas.height = size;
    }
    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    const img = ctx.createImageData(size, size);
    const data = img.data;
    const radius = size / 2;

    for (let y = 0; y < size; y++) {
      for (let x = 0; x < size; x++) {
        const dx = x - radius + 0.5;
        const dy = y - radius + 0.5;
        const dist = Math.hypot(dx, dy);
        const idx = (y * size + x) * 4;
        if (dist > radius) {
          data[idx + 3] = 0;
          continue;
        }
        let deg = (Math.atan2(dy, dx) * 180) / Math.PI;
        if (deg < 0) deg += 360;
        const s = Math.min(1, dist / radius);
        const [r, g, b] = hsvToRgb(deg, s, val);
        // Smooth 1px anti-aliased outer edge
        const alpha = dist > radius - 1.2 ? Math.max(0, (radius - dist) / 1.2) : 1;
        data[idx] = r;
        data[idx + 1] = g;
        data[idx + 2] = b;
        data[idx + 3] = Math.round(alpha * 255);
      }
    }
    ctx.putImageData(img, 0, 0);
  }, [val]);

  const commitHex = (hex: string, immediate = false) => {
    latestHexRef.current = hex;
    // Apply CSS variables immediately for 60fps live recoloring without waiting
    // on async Tauri store writes or cross-component React effects.
    applyAppTheme("custom", hex);
    if (saveTimerRef.current) {
      window.clearTimeout(saveTimerRef.current);
      saveTimerRef.current = null;
    }
    if (immediate) {
      onChange(hex);
    } else {
      saveTimerRef.current = window.setTimeout(() => {
        saveTimerRef.current = null;
        onChange(latestHexRef.current);
      }, 80);
    }
  };

  const emitHsv = (nextH: number, nextS: number, nextV: number, immediate = false) => {
    setHsv([nextH, nextS, nextV]);
    const [r, g, b] = hsvToRgb(nextH, nextS, nextV);
    const hex = rgbToHex(r, g, b);
    setHexDraft(hex);
    commitHex(hex, immediate);
  };

  const pickFromPointer = (clientX: number, clientY: number, immediate = false) => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const rect = canvas.getBoundingClientRect();
    const cx = rect.left + rect.width / 2;
    const cy = rect.top + rect.height / 2;
    const radius = rect.width / 2;
    const dx = clientX - cx;
    const dy = clientY - cy;
    let deg = (Math.atan2(dy, dx) * 180) / Math.PI;
    if (deg < 0) deg += 360;
    const nextSat = Math.min(1, Math.hypot(dx, dy) / radius);
    emitHsv(deg, nextSat, val, immediate);
  };

  const rad = (hue * Math.PI) / 180;
  const puckX = WHEEL_PX / 2 + Math.cos(rad) * sat * (WHEEL_PX / 2 - 2);
  const puckY = WHEEL_PX / 2 + Math.sin(rad) * sat * (WHEEL_PX / 2 - 2);
  const [pureR, pureG, pureB] = hsvToRgb(hue, sat, 1);
  const fullBrightHex = rgbToHex(pureR, pureG, pureB);
  const [cr, cg, cb] = hexToRgb(normalized).map((v) => {
    const s = v / 255;
    return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
  });
  const relLum = 0.2126 * cr + 0.7152 * cg + 0.0722 * cb;
  const isLightMode =
    typeof document !== "undefined" &&
    document.documentElement.classList.contains("theme-light");
  const lowLightContrast = isLightMode && relLum > 0.72;

  return (
    <div className="mt-3 flex flex-col gap-5 rounded-xl border border-sv-accent/40 bg-sv-surface p-4 sm:flex-row sm:items-center">
      {/* Interactive circular HSV wheel */}
      <div className="relative mx-auto shrink-0 sm:mx-0" style={{ width: WHEEL_PX, height: WHEEL_PX }}>
        <canvas
          ref={canvasRef}
          style={{ width: WHEEL_PX, height: WHEEL_PX }}
          className="block cursor-crosshair rounded-full ring-1 ring-white/15"
          onPointerDown={(e) => {
            draggingRef.current = true;
            e.currentTarget.setPointerCapture(e.pointerId);
            pickFromPointer(e.clientX, e.clientY, false);
          }}
          onPointerMove={(e) => {
            if (!draggingRef.current) return;
            pickFromPointer(e.clientX, e.clientY, false);
          }}
          onPointerUp={() => {
            if (draggingRef.current) {
              draggingRef.current = false;
              commitHex(latestHexRef.current, true);
            }
          }}
          onPointerCancel={() => {
            if (draggingRef.current) {
              draggingRef.current = false;
              commitHex(latestHexRef.current, true);
            }
          }}
          aria-label="Accent color wheel"
        />
        <span
          className="pointer-events-none absolute h-4 w-4 -translate-x-1/2 -translate-y-1/2 rounded-full border-2 border-white shadow-[0_0_0_1.5px_rgba(0,0,0,0.65)]"
          style={{
            left: puckX,
            top: puckY,
            background: normalized,
          }}
        />
      </div>

      {/* Right side: brightness slider, hex input, and quick dots */}
      <div className="min-w-0 flex-1 space-y-4">
        <div>
          <div className="mb-1.5 flex items-center justify-between text-xs">
            <span className="font-medium text-sv-text">Brightness</span>
            <span className="font-mono text-sv-muted">{Math.round(val * 100)}%</span>
          </div>
          <input
            type="range"
            min={30}
            max={100}
            step={1}
            value={Math.round(val * 100)}
            onChange={(e) => emitHsv(hue, sat, Number(e.target.value) / 100)}
            aria-label="Accent color brightness"
            className="h-2.5 w-full cursor-pointer appearance-none rounded-full"
            style={{
              background: `linear-gradient(90deg, #1f1f24 0%, ${fullBrightHex} 100%)`,
            }}
          />
        </div>

        <div className="flex flex-wrap items-center gap-3">
          <span
            className="h-9 w-9 shrink-0 rounded-lg ring-1 ring-white/15"
            style={{ background: normalized }}
          />
          <label className="flex items-center gap-2 text-xs text-sv-muted">
            <span>Hex</span>
            <input
              type="text"
              value={hexDraft}
              maxLength={7}
              spellCheck={false}
              onChange={(e) => {
                const raw = e.target.value;
                setHexDraft(raw);
                if (/^#?[0-9a-fA-F]{6}$/.test(raw.trim())) {
                  onChange(normalizeHex(raw));
                }
              }}
              onBlur={() => setHexDraft(normalized)}
              aria-label="Custom accent hex color"
              className="w-24 rounded-lg border border-sv-border bg-sv-surface-2 px-2.5 py-1.5 font-mono text-xs text-sv-text focus:border-sv-accent focus:outline-none"
            />
          </label>
          {lowLightContrast && (
            <span className="text-[11px] text-sv-warn">
              Very light — pick a richer color for Light mode
            </span>
          )}
        </div>

        <div>
          <div className="mb-1.5 text-[11px] text-sv-muted">Quick picks</div>
          <div className="flex flex-wrap items-center gap-2">
            {QUICK_SWATCHES.map((q) => {
              const active = normalized === q.hex;
              return (
                <button
                  key={q.hex}
                  type="button"
                  onClick={() => onChange(q.hex)}
                  title={`${q.label} (${q.hex})`}
                  aria-label={`Pick ${q.label}`}
                  className={`h-6 w-6 rounded-full transition hover:scale-110 ${
                    active ? "ring-2 ring-white ring-offset-2 ring-offset-sv-surface" : "ring-1 ring-white/15"
                  }`}
                  style={{ background: q.hex }}
                />
              );
            })}
          </div>
        </div>
      </div>
    </div>
  );
}
