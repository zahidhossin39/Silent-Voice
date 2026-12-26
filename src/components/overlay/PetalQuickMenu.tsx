// ============================================================
// Petal Iris Radial Quick-Menu
//
// Faithful 60fps implementation of the cream-wave radial wheel:
//   - Matte warm charcoal wedges (#363430), cream inner petals (#ece6e0),
//     bone-white living orb (#f0eeea) over warm obsidian (#11110c)
//   - Clockwise staggered bloom on open (~34ms stagger)
//   - Independent per-petal liquid cream wave + dual-layer clip-path
//     text inversion (letters flip to dark ink right along the rising wave)
//   - Tactile squash-and-stretch click press + elastic rebound
//   - Living 3D-projected center orb eyes that track the hovered wedge
//     with sphere foreshortening and blink on saccades, clicks & idle
//   - Customizable 3–8 petals + vector-crisp scaling to any user-chosen size
// ============================================================
import { useEffect, useMemo, useRef, useState } from "react";
import type { QuickMenuAction, QuickMenuSnapshot } from "../../services/quickMenuSync";
import type { QuickWheelItemId } from "../../types";
import type { TtsState } from "./OverlayApp";

const SVG_NS = "http://www.w3.org/2000/svg";

// Normalized SVG coordinate system (-228..+228). Because the SVG fills 100% of
// the circular window, every user slider size (300–560px) scales vector-sharp.
export const DEFAULT_RADIAL_SIZE = 420;
const R_ORB = 23;
const R_IN = 52;
const R_CREAM_REST = 110;
const R_OUT = 200;

type SubGroup = null | "model" | "mode" | "lang" | "meeting";

interface WheelItem {
  id: string;
  topText?: string;
  icon?: keyof typeof ICONS;
  label: string;
  dotColor?: string;
  picked?: boolean;
  opensSub?: Exclude<SubGroup, null>;
  isSubOption?: boolean;
  subGroup?: Exclude<SubGroup, null>;
  cloudProviderId?: string | null;
  route?: string;
  hidePill?: boolean;
  isBack?: boolean;
}

const ICONS = {
  mic: `<rect x="9" y="3" width="6" height="11" rx="3" fill="currentColor"/><path d="M5 10a7 7 0 0 0 14 0M12 17v4M8.5 21h7" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round"/>`,
  tts: `<polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5" fill="currentColor"/><path d="M15.5 8.5a5 5 0 0 1 0 7M18.8 5.5a9 9 0 0 1 0 13" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round"/>`,
  grammar: `<path d="M5 19h14" stroke="currentColor" stroke-width="1.9" stroke-linecap="round"/><path d="M7.5 15l3.8-9.5L15 15M8.7 12.2h5" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"/>`,
  dashboard: `<rect x="3.5" y="3.5" width="7" height="7" rx="1.6" fill="currentColor"/><rect x="13.5" y="3.5" width="7" height="7" rx="1.6" fill="currentColor"/><rect x="3.5" y="13.5" width="7" height="7" rx="1.6" fill="currentColor"/><rect x="13.5" y="13.5" width="7" height="7" rx="1.6" fill="currentColor"/>`,
  stop: `<rect x="6" y="6" width="12" height="12" rx="2.5" fill="currentColor"/>`,
  wave: `<path d="M4 12h2l2-5 3 10 3-8 2 3h4" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>`,
  back: `<path d="M15 6l-6 6 6 6" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"/>`,
  notetaker: `<circle cx="12" cy="12" r="8" fill="none" stroke="currentColor" stroke-width="1.9"/><circle cx="12" cy="12" r="3.4" fill="currentColor"/>`,
  transcribe: `<path d="M4 9v6M7.5 6.5v11M11 10v4" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round"/><path d="M14.5 8.5h5.5M14.5 12h5.5M14.5 15.5h3.5" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round"/>`,
  shortcuts: `<rect x="3" y="6.5" width="18" height="11" rx="2" fill="none" stroke="currentColor" stroke-width="1.8"/><path d="M6.5 10h.01M10 10h.01M13.5 10h.01M17 10h.01M8.5 14h7" stroke="currentColor" stroke-width="1.9" stroke-linecap="round"/>`,
  settings: `<circle cx="12" cy="12" r="3" fill="none" stroke="currentColor" stroke-width="1.9"/><path d="M12 3.5v2.2M12 18.3v2.2M5.9 5.9l1.6 1.6M16.5 16.5l1.6 1.6M3.5 12h2.2M18.3 12h2.2M5.9 18.1l1.6-1.6M16.5 7.5l1.6-1.6" stroke="currentColor" stroke-width="1.9" stroke-linecap="round"/>`,
  appearance: `<path d="M18.6 3.9a2.1 2.1 0 0 1 2.9 2.9l-8.4 8.4-3-3 8.5-8.3z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"/><path d="M10.1 12.2c-2.2-.3-4.1.9-4.5 3.1-.3 1.5-.9 2.5-2.1 3.1 1.6.9 3.7 1.1 5.5.4 1.8-.7 3.1-2.2 3.1-4.1" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"/>`,
  hidePill: `<path d="M3.5 12s3.2-5.5 8.5-5.5 8.5 5.5 8.5 5.5-3.2 5.5-8.5 5.5S3.5 12 3.5 12z" fill="none" stroke="currentColor" stroke-width="1.8"/><path d="M4.5 19.5 19.5 4.5" stroke="currentColor" stroke-width="1.9" stroke-linecap="round"/>`,
};

function polar(r: number, deg: number) {
  const rad = (deg * Math.PI) / 180;
  return { x: r * Math.cos(rad), y: r * Math.sin(rad) };
}

function roundedWedgePath(rIn: number, rOut: number, a0: number, a1: number, crIn = 10, crOut = 17): string {
  const span = a1 - a0;
  if (span <= 1.2 || rOut - rIn <= 2) return "";
  const thick = rOut - rIn;
  const cOut = Math.min(crOut, thick * 0.44);
  const cIn = Math.min(crIn, thick * 0.44);
  const dOut = Math.min(span * 0.42, (cOut / Math.max(1, rOut)) * (180 / Math.PI));
  const dIn = Math.min(span * 0.42, (cIn / Math.max(1, rIn)) * (180 / Math.PI));
  const large = span > 180 ? 1 : 0;

  const pOSc = polar(rOut, a0);
  const pOS = polar(rOut, a0 + dOut);
  const pOE = polar(rOut, a1 - dOut);
  const pOEc = polar(rOut, a1);
  const pRO = polar(rOut - cOut, a1);
  const pRI = polar(rIn + cIn, a1);
  const pIEc = polar(rIn, a1);
  const pIE = polar(rIn, a1 - dIn);
  const pIS = polar(rIn, a0 + dIn);
  const pISc = polar(rIn, a0);
  const pLI = polar(rIn + cIn, a0);
  const pLO = polar(rOut - cOut, a0);

  return [
    `M ${pOS.x.toFixed(2)} ${pOS.y.toFixed(2)}`,
    `A ${rOut.toFixed(2)} ${rOut.toFixed(2)} 0 ${large} 1 ${pOE.x.toFixed(2)} ${pOE.y.toFixed(2)}`,
    `Q ${pOEc.x.toFixed(2)} ${pOEc.y.toFixed(2)} ${pRO.x.toFixed(2)} ${pRO.y.toFixed(2)}`,
    `L ${pRI.x.toFixed(2)} ${pRI.y.toFixed(2)}`,
    `Q ${pIEc.x.toFixed(2)} ${pIEc.y.toFixed(2)} ${pIE.x.toFixed(2)} ${pIE.y.toFixed(2)}`,
    `A ${rIn.toFixed(2)} ${rIn.toFixed(2)} 0 ${large} 0 ${pIS.x.toFixed(2)} ${pIS.y.toFixed(2)}`,
    `Q ${pISc.x.toFixed(2)} ${pISc.y.toFixed(2)} ${pLI.x.toFixed(2)} ${pLI.y.toFixed(2)}`,
    `L ${pLO.x.toFixed(2)} ${pLO.y.toFixed(2)}`,
    `Q ${pOSc.x.toFixed(2)} ${pOSc.y.toFixed(2)} ${pOS.x.toFixed(2)} ${pOS.y.toFixed(2)}`,
    "Z",
  ].join(" ");
}

function createSvgEl<K extends keyof SVGElementTagNameMap>(
  tag: K,
  attrs: Record<string, string> = {}
): SVGElementTagNameMap[K] {
  const el = document.createElementNS(SVG_NS, tag);
  for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, v);
  return el;
}

function buildContentMarkup(item: WheelItem, cx: number, cy: number, isInverted: boolean): SVGGElement {
  const color = isInverted ? "#141310" : "#b0aca5";
  const labelColor = isInverted ? "#141310" : "#a39f98";
  const g = createSvgEl("g", {
    style: `color:${color};pointer-events:none;`,
  });

  if (item.topText) {
    const fontSize = item.topText.length >= 3 ? 19 : 24;
    const t = createSvgEl("text", {
      x: cx.toFixed(2),
      y: (cy - 3).toFixed(2),
      "text-anchor": "middle",
      fill: color,
      "font-size": String(fontSize),
      "font-weight": "600",
      "letter-spacing": "-0.02em",
      "font-family": "Inter, system-ui, -apple-system, sans-serif",
    });
    t.textContent = item.topText;
    g.appendChild(t);
  } else if (item.icon) {
    const sc = 0.9;
    const ig = createSvgEl("g", {
      transform: `translate(${(cx - 12 * sc).toFixed(2)}, ${(cy - 22 * sc).toFixed(2)}) scale(${sc})`,
    });
    ig.innerHTML = ICONS[item.icon];
    g.appendChild(ig);
  }

  const lbl = createSvgEl("text", {
    x: cx.toFixed(2),
    y: (cy + 14).toFixed(2),
    "text-anchor": "middle",
    fill: labelColor,
    "font-size": "11.5",
    "font-weight": isInverted ? "600" : "500",
    "font-family": "Inter, system-ui, -apple-system, sans-serif",
  });
  lbl.textContent = item.label.length > 11 ? `${item.label.slice(0, 10)}…` : item.label;
  g.appendChild(lbl);

  if (item.dotColor) {
    g.appendChild(
      createSvgEl("circle", {
        cx: cx.toFixed(2),
        cy: (cy + 24).toFixed(2),
        r: "2.8",
        fill: item.dotColor,
      })
    );
  } else if (item.picked) {
    g.appendChild(
      createSvgEl("circle", {
        cx: cx.toFixed(2),
        cy: (cy + 24).toFixed(2),
        r: "2.8",
        fill: isInverted ? "#141310" : "#ece6e0",
      })
    );
  }

  return g;
}

function buildMainItem(
  id: QuickWheelItemId,
  snapshot: QuickMenuSnapshot,
  tts: TtsState
): WheelItem {
  const activeModel =
    snapshot.models.find((m) =>
      m.cloudProviderId
        ? snapshot.sttCloudProviderId === m.cloudProviderId
        : !snapshot.sttCloudProviderId && snapshot.activeSttModel === m.id
    ) ?? snapshot.models[0];
  const activeMode = snapshot.modes.find((m) => m.id === snapshot.activeModeId) ?? snapshot.modes[0];
  const activeLang = snapshot.languages.find((l) => l.code === snapshot.language) ?? snapshot.languages[0];
  const ttsActive = tts !== "idle";

  switch (id) {
    case "model":
      return { id: "model", topText: activeModel?.shortCode ?? "AI", label: "Model ›", opensSub: "model" };
    case "mode":
      return { id: "mode", topText: activeMode?.shortCode ?? "Aa", label: "Style ›", opensSub: "mode" };
    case "lang":
      return { id: "lang", topText: activeLang?.shortCode ?? "∗", label: "Lang ›", opensSub: "lang" };
    case "meeting":
      return {
        id: "meeting",
        icon: "mic",
        label: snapshot.meetingRecording ? "REC ●" : "Meeting ›",
        opensSub: "meeting",
        dotColor: snapshot.meetingRecording ? "#ef4444" : undefined,
      };
    case "tts":
      return {
        id: "tts",
        icon: "tts",
        label: ttsActive ? "Stop TTS" : "Read",
        dotColor: ttsActive ? "#38bdf8" : undefined,
      };
    case "grammar":
      return {
        id: "grammar",
        icon: "grammar",
        label: snapshot.inlineProofread ? "Grammar" : "Off",
        dotColor: snapshot.inlineProofread ? "#22c55e" : undefined,
      };
    case "history":
      return { id: "history", topText: String(snapshot.historyCount), label: "History", route: "/history" };
    case "dashboard":
      return { id: "dashboard", icon: "dashboard", label: "Dashboard", route: "/home" };
    case "notetaker":
      return {
        id: "notetaker",
        icon: "notetaker",
        label: "Notetaker",
        route: "/notetaker",
        dotColor: snapshot.meetingRecording ? "#ef4444" : undefined,
      };
    case "transcribe":
      return { id: "transcribe", icon: "transcribe", label: "Transcribe", route: "/transcribe" };
    case "shortcuts":
      return { id: "shortcuts", icon: "shortcuts", label: "Shortcuts", route: "/shortcuts" };
    case "settings":
      return { id: "settings", icon: "settings", label: "Settings", route: "/settings" };
    case "appearance":
      return { id: "appearance", icon: "appearance", label: "Appear", route: "/theme" };
    case "hide_pill":
      return { id: "hide_pill", icon: "hidePill", label: "Hide Pill", hidePill: true };
  }
}

function buildItems(snapshot: QuickMenuSnapshot, subGroup: SubGroup, tts: TtsState): WheelItem[] {
  if (subGroup === "model") {
    const list: WheelItem[] = snapshot.models.map((m) => ({
      id: m.id,
      topText: m.shortCode,
      label: m.label,
      picked: m.cloudProviderId
        ? snapshot.sttCloudProviderId === m.cloudProviderId
        : !snapshot.sttCloudProviderId && snapshot.activeSttModel === m.id,
      isSubOption: true,
      subGroup: "model",
      cloudProviderId: m.cloudProviderId,
    }));
    list.push({ id: "__back__", icon: "back", label: "Back", isBack: true });
    return list;
  }

  if (subGroup === "mode") {
    const list: WheelItem[] = snapshot.modes.map((m) => ({
      id: m.id,
      topText: m.shortCode,
      label: m.name,
      picked: snapshot.activeModeId === m.id,
      isSubOption: true,
      subGroup: "mode",
    }));
    list.push({ id: "__back__", icon: "back", label: "Back", isBack: true });
    return list;
  }

  if (subGroup === "lang") {
    const list: WheelItem[] = snapshot.languages.map((l) => ({
      id: l.code,
      topText: l.shortCode,
      label: l.label,
      picked: snapshot.language === l.code,
      isSubOption: true,
      subGroup: "lang",
    }));
    list.push({ id: "__back__", icon: "back", label: "Back", isBack: true });
    return list;
  }

  if (subGroup === "meeting") {
    return [
      {
        id: "live",
        icon: "mic",
        label: "Live Notes",
        isSubOption: true,
        subGroup: "meeting",
        dotColor: snapshot.meetingRecording ? "#ef4444" : undefined,
      },
      { id: "record-only", icon: "wave", label: "Rec Only", isSubOption: true, subGroup: "meeting" },
      { id: "stop", icon: "stop", label: "Stop", isSubOption: true, subGroup: "meeting" },
      { id: "__back__", icon: "back", label: "Back", isBack: true },
    ];
  }

  const chosen = snapshot.wheelItems.length >= 3
    ? snapshot.wheelItems
    : (["model", "mode", "lang", "meeting", "tts", "grammar", "history", "dashboard"] as QuickWheelItemId[]);
  return chosen.map((id) => buildMainItem(id, snapshot, tts));
}

interface PetalQuickMenuProps {
  snapshot: QuickMenuSnapshot;
  tts: TtsState;
  onAction: (action: QuickMenuAction) => void;
  onReadAloud: () => void;
  onOpenRoute: (route: string) => void;
  onHidePill?: () => void;
  onClose: () => void;
  /** True when embedded as an interactive preview inside the Appearance page. */
  previewMode?: boolean;
}

export default function PetalQuickMenu({
  snapshot,
  tts,
  onAction,
  onReadAloud,
  onOpenRoute,
  onHidePill,
  onClose,
  previewMode = false,
}: PetalQuickMenuProps) {
  const svgRef = useRef<SVGSVGElement | null>(null);
  const [subGroup, setSubGroup] = useState<SubGroup>(null);
  const [confirmText, setConfirmText] = useState<string>("");
  const confirmTimerRef = useRef<number | null>(null);
  const clipSeqRef = useRef(0);
  const lastSubRef = useRef<SubGroup | "__init__">("__init__");

  const items = useMemo(() => buildItems(snapshot, subGroup, tts), [snapshot, subGroup, tts]);

  // Stable signature of visible petals so an unrelated snapshot refresh
  // arriving 15ms after mount never aborts the clockwise opening bloom!
  const itemsSignature = useMemo(
    () =>
      `${subGroup ?? "main"}::` +
      items
        .map((it) => `${it.id}|${it.topText ?? ""}|${it.icon ?? ""}|${it.label}|${it.dotColor ?? ""}|${it.picked ? 1 : 0}`)
        .join(";"),
    [items, subGroup]
  );

  const itemsRef = useRef(items);
  itemsRef.current = items;

  const callbacksRef = useRef({
    onAction,
    onReadAloud,
    onOpenRoute,
    onHidePill,
    onClose,
    snapshot,
    previewMode,
  });
  callbacksRef.current = {
    onAction,
    onReadAloud,
    onOpenRoute,
    onHidePill,
    onClose,
    snapshot,
    previewMode,
  };

  const flashConfirm = (text: string) => {
    setConfirmText(text);
    if (confirmTimerRef.current) window.clearTimeout(confirmTimerRef.current);
    confirmTimerRef.current = window.setTimeout(() => setConfirmText(""), 1800);
  };

  // Esc steps back out of a sub-wheel or closes the radial menu (disabled in preview).
  useEffect(() => {
    if (previewMode) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        if (subGroup) setSubGroup(null);
        else callbacksRef.current.onClose();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [subGroup, previewMode]);

  useEffect(() => {
    const svgEl = svgRef.current;
    if (!svgEl) return;

    const currentItems = itemsRef.current;
    svgEl.innerHTML = "";

    const shouldBloom = lastSubRef.current !== subGroup;
    lastSubRef.current = subGroup;

    const defs = createSvgEl("defs");
    svgEl.appendChild(defs);
    const petalsLayer = createSvgEl("g");
    svgEl.appendChild(petalsLayer);

    const count = currentItems.length;
    const stepDeg = 360 / count;
    const baseStart = -90 - stepDeg / 2;
    const gapDeg = count <= 4 ? 3.2 : 2.4;
    const staggerMs = count <= 5 ? 42 : 34;
    // Start the bloom clock on the FIRST animation frame when the window is
    // actually visible so hidden-window setup never eats the bloom frames!
    let openStartTime: number | null = null;

    let hoveredIdx = -1;
    let pressedIdx = -1;

    const orb = {
      scale: shouldBloom ? 0.86 : 1,
      scaleV: 0,
      targetScale: 1,
      gx: 0,
      gy: 0,
      gxV: 0,
      gyV: 0,
      targetGx: 0,
      targetGy: 0,
      lastGazeAngle: null as number | null,
      blinkStart: -1000,
      blinkDur: 145,
      nextIdleBlink: performance.now() + 3400,
    };

    const triggerBlink = (dur = 145) => {
      const now = performance.now();
      if (now - orb.blinkStart < orb.blinkDur * 0.65) return;
      orb.blinkStart = now;
      orb.blinkDur = dur;
      orb.nextIdleBlink = now + 3400 + Math.random() * 2600;
    };

    const getBlinkOpenness = (now: number) => {
      const t = (now - orb.blinkStart) / orb.blinkDur;
      if (t < 0 || t >= 1) return 1;
      if (t < 0.42) {
        const k = t / 0.42;
        return 1 - 0.93 * (k * k);
      }
      const k = (t - 0.42) / 0.58;
      return 0.07 + 0.93 * (1 - Math.pow(1 - k, 2.2));
    };

    const setGazeToAngle = (deg: number, fromIdle: boolean) => {
      const rad = (deg * Math.PI) / 180;
      orb.targetGx = Math.cos(rad);
      orb.targetGy = Math.sin(rad);
      if (fromIdle || orb.lastGazeAngle === null) {
        triggerBlink(145);
      } else {
        let diff = Math.abs(deg - orb.lastGazeAngle) % 360;
        if (diff > 180) diff = 360 - diff;
        if (diff >= 85) triggerBlink(135);
      }
      orb.lastGazeAngle = deg;
    };

    const handleSelect = (item: WheelItem) => {
      triggerBlink(130);
      orb.scaleV += 0.09;
      const cbs = callbacksRef.current;

      if (item.isBack) {
        setSubGroup(null);
        return;
      }

      if (item.opensSub) {
        window.setTimeout(() => setSubGroup(item.opensSub!), 110);
        return;
      }

      if (cbs.previewMode) {
        flashConfirm(item.label);
        if (item.isSubOption) {
          window.setTimeout(() => setSubGroup(null), 150);
        }
        return;
      }

      if (item.isSubOption && item.subGroup) {
        if (item.subGroup === "model") {
          cbs.onAction({
            type: "set-model",
            modelId: item.id,
            cloudProviderId: item.cloudProviderId ?? null,
          });
          flashConfirm(item.label);
        } else if (item.subGroup === "mode") {
          cbs.onAction({ type: "set-mode", modeId: item.id });
          flashConfirm(item.label);
        } else if (item.subGroup === "lang") {
          cbs.onAction({ type: "set-language", language: item.id });
          flashConfirm(item.label);
        } else if (item.subGroup === "meeting") {
          if (item.id === "stop") {
            cbs.onAction({ type: "stop-meeting" });
            flashConfirm("Meeting stopped");
          } else {
            cbs.onAction({ type: "start-meeting", recordOnly: item.id === "record-only" });
            flashConfirm(item.id === "record-only" ? "Recording audio" : "Live notes started");
          }
        }
        window.setTimeout(() => setSubGroup(null), 150);
        return;
      }

      if (item.id === "tts") {
        cbs.onReadAloud();
        return;
      }
      if (item.id === "grammar") {
        cbs.onAction({ type: "toggle-grammar" });
        flashConfirm(cbs.snapshot.inlineProofread ? "Grammar off" : "Grammar on");
        return;
      }
      if (item.hidePill) {
        cbs.onHidePill?.();
        return;
      }
      if (item.route) {
        cbs.onOpenRoute(item.route);
      }
    };

    interface PetalNode {
      idx: number;
      a0: number;
      a1: number;
      midDeg: number;
      cPt: { x: number; y: number };
      gRoot: SVGGElement;
      darkPath: SVGPathElement;
      creamPath: SVGPathElement;
      clipShape: SVGPathElement;
      contentDarkWrap: SVGGElement;
      contentCreamWrap: SVGGElement;
      openDelay: number;
      openP: number;
      openV: number;
      creamP: number;
      creamV: number;
      pressP: number;
      pressV: number;
    }

    const petals: PetalNode[] = currentItems.map((item, idx) => {
      const a0 = baseStart + idx * stepDeg + gapDeg / 2;
      const a1 = baseStart + (idx + 1) * stepDeg - gapDeg / 2;
      const midDeg = (a0 + a1) / 2;

      const clipId = `sv-petal-clip-${++clipSeqRef.current}`;
      const clipPath = createSvgEl("clipPath", { id: clipId });
      const clipShape = createSvgEl("path");
      clipPath.appendChild(clipShape);
      defs.appendChild(clipPath);

      const gRoot = createSvgEl("g", { style: "cursor:pointer;" });
      const darkPath = createSvgEl("path", { fill: "#363430" });
      gRoot.appendChild(darkPath);

      const contentRadius = R_CREAM_REST + (R_OUT - R_CREAM_REST) * 0.54;
      const cPt = polar(contentRadius, midDeg);

      const contentDarkWrap = createSvgEl("g");
      contentDarkWrap.appendChild(buildContentMarkup(item, cPt.x, cPt.y, false));
      gRoot.appendChild(contentDarkWrap);

      const creamPath = createSvgEl("path", { fill: "#ece6e0" });
      gRoot.appendChild(creamPath);

      const contentCreamClip = createSvgEl("g", { "clip-path": `url(#${clipId})` });
      const contentCreamWrap = createSvgEl("g");
      contentCreamWrap.appendChild(buildContentMarkup(item, cPt.x, cPt.y, true));
      contentCreamClip.appendChild(contentCreamWrap);
      gRoot.appendChild(contentCreamClip);

      gRoot.addEventListener("pointerenter", () => {
        const prev = hoveredIdx;
        hoveredIdx = idx;
        setGazeToAngle(midDeg, prev === -1);
      });
      gRoot.addEventListener("pointerleave", () => {
        if (pressedIdx === idx) pressedIdx = -1;
        if (hoveredIdx === idx) {
          hoveredIdx = -1;
          window.setTimeout(() => {
            if (hoveredIdx === -1) {
              orb.targetGx = 0;
              orb.targetGy = 0;
              orb.lastGazeAngle = null;
            }
          }, 90);
        }
      });
      gRoot.addEventListener("pointerdown", (e) => {
        if (e.button !== 0) return;
        e.stopPropagation();
        pressedIdx = idx;
      });
      gRoot.addEventListener("pointerup", (e) => {
        if (e.button !== 0) return;
        e.stopPropagation();
        const wasPressed = pressedIdx === idx;
        pressedIdx = -1;
        if (wasPressed) handleSelect(item);
      });

      petalsLayer.appendChild(gRoot);

      return {
        idx,
        a0,
        a1,
        midDeg,
        cPt,
        gRoot,
        darkPath,
        creamPath,
        clipShape,
        contentDarkWrap,
        contentCreamWrap,
        openDelay: shouldBloom ? idx * staggerMs : 0,
        openP: shouldBloom ? 0 : 1,
        openV: 0,
        creamP: 0,
        creamV: 0,
        pressP: 0,
        pressV: 0,
      };
    });

    // Living center orb (click to go back from sub-wheel or collapse back to pill)
    const orbGroup = createSvgEl("g", { style: "cursor:pointer;" });
    const orbCircle = createSvgEl("circle", {
      cx: "0",
      cy: "0",
      r: String(R_ORB),
      fill: "#f0eeea",
    });
    const eyeL = createSvgEl("ellipse", { fill: "#141310" });
    const eyeR = createSvgEl("ellipse", { fill: "#141310" });
    orbGroup.appendChild(orbCircle);
    orbGroup.appendChild(eyeL);
    orbGroup.appendChild(eyeR);
    orbGroup.addEventListener("click", (e) => {
      e.stopPropagation();
      if (subGroup) {
        setSubGroup(null);
      } else if (callbacksRef.current.previewMode) {
        triggerBlink(140);
        orb.scaleV += 0.1;
      } else {
        callbacksRef.current.onClose();
      }
    });
    svgEl.appendChild(orbGroup);

    let rafId = 0;
    const tick = (now: number) => {
      if (openStartTime === null) openStartTime = now;
      const elapsed = now - openStartTime;

      for (const p of petals) {
        if (elapsed >= p.openDelay) {
          p.openV = (p.openV + (1 - p.openP) * 0.24) * 0.72;
          p.openP += p.openV;
        }
        const op = Math.max(0, p.openP);

        const isHov = hoveredIdx === p.idx;
        const targetCream = isHov ? 1 : 0;
        p.creamV = (p.creamV + (targetCream - p.creamP) * (isHov ? 0.26 : 0.21)) * (isHov ? 0.72 : 0.74);
        p.creamP += p.creamV;
        const cp = Math.max(0, p.creamP);

        const isPrs = pressedIdx === p.idx;
        p.pressV = (p.pressV + ((isPrs ? 1 : 0) - p.pressP) * 0.34) * 0.66;
        p.pressP += p.pressV;
        const pr = p.pressP;

        if (op <= 0.015) {
          p.gRoot.setAttribute("opacity", "0");
          continue;
        }

        p.gRoot.setAttribute("opacity", Math.min(1, op * 1.4).toFixed(3));

        const angFlare = pr * 1.85;
        const a0 = p.a0 - angFlare;
        const a1 = p.a1 + angFlare;

        const hoverLiftIn = cp * 2.8;
        const hoverLiftOut = cp * 3.4;

        const curRIn = (R_IN + hoverLiftIn + pr * 3.2) * op;
        const curROut = (R_OUT + hoverLiftOut - pr * 10.5) * op;
        const baseCreamOut = (R_CREAM_REST + (R_OUT + hoverLiftOut - pr * 10.5 - R_CREAM_REST) * cp) * op;
        const curCreamOut = Math.max(curRIn + 2, Math.min(curROut, baseCreamOut));

        const crIn = 10 * op;
        const crOut = 16 * op;
        const crCreamOut = (10.5 + 5.5 * cp) * op;

        p.darkPath.setAttribute("d", roundedWedgePath(curRIn, curROut, a0, a1, crIn, crOut));
        const creamD = roundedWedgePath(curRIn, curCreamOut, a0, a1, crIn, crCreamOut);
        p.creamPath.setAttribute("d", creamD);
        p.clipShape.setAttribute("d", creamD);

        const contentScale = op * (1 - pr * 0.055);
        const radialShift = (hoverLiftOut * 0.45 - pr * 5.2) * op;
        const rad = (p.midDeg * Math.PI) / 180;
        const sx = Math.cos(rad) * radialShift;
        const sy = Math.sin(rad) * radialShift;
        const tf = `translate(${(p.cPt.x + sx).toFixed(2)}, ${(p.cPt.y + sy).toFixed(2)}) scale(${contentScale.toFixed(3)}) translate(${(-p.cPt.x).toFixed(2)}, ${(-p.cPt.y).toFixed(2)})`;
        p.contentDarkWrap.setAttribute("transform", tf);
        p.contentCreamWrap.setAttribute("transform", tf);
      }

      if (now >= orb.nextIdleBlink && hoveredIdx === -1) {
        triggerBlink(150);
      }
      orb.gxV = (orb.gxV + (orb.targetGx - orb.gx) * 0.22) * 0.68;
      orb.gyV = (orb.gyV + (orb.targetGy - orb.gy) * 0.22) * 0.68;
      orb.gx += orb.gxV;
      orb.gy += orb.gyV;

      orb.scaleV = (orb.scaleV + (orb.targetScale - orb.scale) * 0.24) * 0.7;
      orb.scale += orb.scaleV;
      orbGroup.setAttribute("transform", `scale(${Math.max(0.01, orb.scale).toFixed(3)})`);

      const mag = Math.min(1, Math.hypot(orb.gx, orb.gy));
      const turnAngle = mag * 1.06;
      const dirX = mag > 0.001 ? orb.gx / mag : 0;
      const dirY = mag > 0.001 ? orb.gy / mag : 0;
      const ax = -dirY;
      const ay = dirX;
      const c = Math.cos(turnAngle);
      const s = Math.sin(turnAngle);

      const eyeSep = 0.255;
      const baseEyes = [
        { x: -Math.sin(eyeSep), y: 0, z: Math.cos(eyeSep) },
        { x: Math.sin(eyeSep), y: 0, z: Math.cos(eyeSep) },
      ];
      const blinkOpen = getBlinkOpenness(now);
      const baseEyeR = R_ORB * 0.178;
      const els = [eyeL, eyeR];

      baseEyes.forEach((pt, i) => {
        const dot = pt.x * ax + pt.y * ay;
        const cx = ay * pt.z;
        const cy = -ax * pt.z;
        const cz = ax * pt.y - ay * pt.x;
        const rx = pt.x * c + cx * s + ax * dot * (1 - c);
        const ry = pt.y * c + cy * s + ay * dot * (1 - c);
        const rz = pt.z * c + cz * s;

        const px = rx * (R_ORB * 0.92);
        const py = ry * (R_ORB * 0.92);
        const facing = Math.max(0.28, rz);
        const radialSquish = 0.52 + 0.48 * facing;
        const tangentAngle = Math.atan2(ry, rx) * (180 / Math.PI);
        const el = els[i];

        if (blinkOpen < 0.85) {
          const slitW = baseEyeR * 1.18 * (0.6 + 0.4 * facing);
          const slitH = Math.max(0.65, baseEyeR * blinkOpen * radialSquish);
          const tilt = mag > 0.25 && Math.abs(dirY) < 0.7 ? Math.atan2(dirY, dirX) * (180 / Math.PI) * 0.18 : 0;
          el.setAttribute("rx", slitW.toFixed(2));
          el.setAttribute("ry", slitH.toFixed(2));
          el.setAttribute("transform", `translate(${px.toFixed(2)}, ${py.toFixed(2)}) rotate(${tilt.toFixed(1)})`);
        } else {
          el.setAttribute("rx", (baseEyeR * radialSquish).toFixed(2));
          el.setAttribute("ry", (baseEyeR * (0.78 + 0.22 * facing)).toFixed(2));
          el.setAttribute("transform", `translate(${px.toFixed(2)}, ${py.toFixed(2)}) rotate(${tangentAngle.toFixed(1)})`);
        }
      });

      rafId = requestAnimationFrame(tick);
    };

    rafId = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(rafId);
  }, [itemsSignature, subGroup]);

  const isWindows = typeof navigator !== "undefined" && navigator.userAgent.includes("Windows");

  return (
    <div
      className="relative flex h-full w-full select-none items-center justify-center overflow-hidden rounded-full"
      style={{
        background: previewMode || isWindows ? "#11110c" : "transparent",
      }}
      onContextMenu={(e) => {
        if (previewMode) return;
        e.preventDefault();
        if (subGroup) setSubGroup(null);
        else onClose();
      }}
    >
      <svg
        ref={svgRef}
        viewBox="-228 -228 456 456"
        className="h-full w-full"
        aria-label="Silent Voice Petal Iris quick controls"
      />
      {confirmText && (
        <div
          className="pointer-events-none absolute bottom-2 left-1/2 -translate-x-1/2 rounded-full px-2.5 py-0.5 text-[11px] font-medium"
          style={{
            background: "rgba(20, 19, 16, 0.9)",
            color: "#ece6e0",
            border: "1px solid rgba(236, 230, 224, 0.16)",
          }}
        >
          {confirmText}
        </div>
      )}
    </div>
  );
}
