import { useEffect, useRef, useState } from "react";
import RecordingOverlay from "./RecordingOverlay";
import { DEFAULT_RADIAL_SIZE } from "./PetalQuickMenu";
import {
  emitEvent,
  listenEvent,
  setOverlaySize,
  openQuickWheel,
  closeQuickWheel,
  hideSelfWindow,
  quitApp,
  ttsPause,
  ttsResume,
  ttsStop,
  isTauri,
} from "../../services/tauriBridge";
import {
  QUICKMENU_REQUEST_EVENT,
  QUICKMENU_STATE_EVENT,
  buildQuickMenuSnapshot,
  type QuickMenuSnapshot,
} from "../../services/quickMenuSync";
import { applyAppTheme, type AppThemePayload } from "../../services/appThemes";
import type { RecordingState, AppTheme } from "../../types";

// Read-aloud playback state (mirrors the Rust `tts://state` event).
export type TtsState = "idle" | "synthesizing" | "speaking" | "paused";

// Opaque pill window (matches overlay.rs). The circular Petal Iris quick-wheel
// lives in its own dedicated window (`quickwheel`), so this pill stays fixed at
// 58x22 for all dictation states and never resizes, hides, or blinks when the
// wheel opens or closes.
const PILL = { w: 58, h: 22 };
const MENU = { w: 190, h: 152 };
const TTS_BAR = { w: 132, h: 30 };

const PILL_BG = "#0e1116";

export default function OverlayApp() {
  const [state, setState] = useState<RecordingState>("idle");
  const [tts, setTts] = useState<TtsState>("idle");
  const [level, setLevel] = useState(0);
  const [menuOpen, setMenuOpen] = useState(false);
  const [snapshot, setSnapshot] = useState<QuickMenuSnapshot>(() =>
    buildQuickMenuSnapshot(false)
  );

  // Track pointer down vs drag on the compact pill so left-click opens the
  // dedicated circular quickwheel while dragging > 4px moves the pill natively.
  const dragRef = useRef<{ x: number; y: number; dragged: boolean } | null>(null);
  const snapshotRef = useRef(snapshot);
  snapshotRef.current = snapshot;

  const ttsControls = (tts === "speaking" || tts === "paused") && state === "idle";

  useEffect(() => {
    const bg = navigator.userAgent.includes("Windows") ? PILL_BG : "transparent";
    document.documentElement.style.background = bg;
    document.body.style.background = bg;
    document.body.style.overflow = "hidden";
  }, []);

  useEffect(() => {
    const unlisten = listenEvent<{ state: RecordingState }>(
      "pipeline://state",
      (p) => setState(p.state)
    );
    return () => {
      unlisten.then((f) => f());
    };
  }, []);

  useEffect(() => {
    const unlisten = listenEvent<AppTheme | AppThemePayload>(
      "app-theme://changed",
      (payload) => {
        if (typeof payload === "string") applyAppTheme(payload);
        else applyAppTheme(payload.id, payload.customHex);
      }
    );
    return () => {
      unlisten.then((f) => f());
    };
  }, []);

  useEffect(() => {
    const unlisten = listenEvent<number>("pipeline://level", (v) => setLevel(v));
    return () => {
      unlisten.then((f) => f());
    };
  }, []);

  useEffect(() => {
    const unlisten = listenEvent<TtsState>("tts://state", (p) => setTts(p));
    return () => {
      unlisten.then((f) => f());
    };
  }, []);

  useEffect(() => {
    const un = listenEvent<QuickMenuSnapshot>(QUICKMENU_STATE_EVENT, (next) => {
      setSnapshot(next);
    });
    void emitEvent(QUICKMENU_REQUEST_EVENT, null);
    return () => {
      un.then((f) => f());
    };
  }, []);

  useEffect(() => {
    if (menuOpen) setOverlaySize(MENU.w, MENU.h);
    else if (ttsControls) setOverlaySize(TTS_BAR.w, TTS_BAR.h);
    else setOverlaySize(PILL.w, PILL.h);
  }, [menuOpen, ttsControls]);

  const triggerOpenWheel = () => {
    if (!snapshotRef.current.wheelEnabled) return;
    const size = snapshotRef.current.wheelSize || DEFAULT_RADIAL_SIZE;
    void openQuickWheel(size);
  };

  const onPillPointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0 || menuOpen || ttsControls) return;
    if (e.detail === 2) e.stopPropagation();
    dragRef.current = { x: e.clientX, y: e.clientY, dragged: false };
  };

  const onPillPointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    const d = dragRef.current;
    if (!d || d.dragged) return;
    if (Math.hypot(e.clientX - d.x, e.clientY - d.y) > 4) {
      d.dragged = true;
      if (isTauri()) {
        import("@tauri-apps/api/window")
          .then(({ getCurrentWindow }) => getCurrentWindow().startDragging())
          .catch(() => {});
      }
    }
  };

  const onPillPointerUp = (e: React.PointerEvent<HTMLDivElement>) => {
    const d = dragRef.current;
    dragRef.current = null;
    if (!d || d.dragged || e.button !== 0) return;
    if (state === "idle" && !menuOpen && !ttsControls) {
      triggerOpenWheel();
    }
  };

  return (
    <div
      onPointerDown={onPillPointerDown}
      onPointerMove={onPillPointerMove}
      onPointerUp={onPillPointerUp}
      onPointerCancel={() => {
        dragRef.current = null;
      }}
      onMouseDown={(e) => {
        if (e.detail === 2) e.stopPropagation();
      }}
      onContextMenu={(e) => {
        e.preventDefault();
        void closeQuickWheel(false);
        setMenuOpen(true);
      }}
      className={`flex h-full w-full items-center justify-center overflow-hidden ${
        menuOpen ? "" : "rounded-full border border-[#262c3d]"
      }`}
      style={{ background: PILL_BG }}
    >
      {menuOpen ? (
        <ContextMenu
          wheelEnabled={snapshot.wheelEnabled}
          onOpenQuickMenu={() => {
            setMenuOpen(false);
            triggerOpenWheel();
          }}
          onHide={() => {
            setMenuOpen(false);
            hideSelfWindow();
          }}
          onQuit={quitApp}
          onClose={() => setMenuOpen(false)}
        />
      ) : ttsControls ? (
        <TtsControlBar tts={tts} />
      ) : (
        <RecordingOverlay state={state} tts={tts} level={level} />
      )}
    </div>
  );
}

function TtsControlBar({ tts }: { tts: TtsState }) {
  const paused = tts === "paused";
  return (
    <div className="flex h-full w-full items-center justify-center gap-1.5 px-2">
      <button
        onClick={() => (paused ? ttsResume() : ttsPause())}
        title={paused ? "Resume" : "Pause"}
        className="flex h-5 w-5 items-center justify-center rounded-full text-[11px] text-[#38bdf8] hover:bg-white/10"
      >
        {paused ? "▶" : "❚❚"}
      </button>
      <button
        onClick={() => ttsStop()}
        title="Stop"
        aria-label="Stop"
        className="flex h-5 w-5 items-center justify-center rounded-full text-[11px] text-sv-bad hover:bg-white/10"
      >
        ■
      </button>
    </div>
  );
}

function ContextMenu({
  wheelEnabled,
  onOpenQuickMenu,
  onHide,
  onQuit,
  onClose,
}: {
  wheelEnabled: boolean;
  onOpenQuickMenu: () => void;
  onHide: () => void;
  onQuit: () => void;
  onClose: () => void;
}) {
  return (
    <div className="w-full p-1.5">
      <div className="overflow-hidden rounded-lg border border-sv-border bg-sv-surface">
        {wheelEnabled && (
          <MenuButton label="◎  Quick wheel" onClick={onOpenQuickMenu} />
        )}
        <MenuButton label="✕  Hide overlay" onClick={onHide} />
        <MenuButton label="↩  Dismiss menu" onClick={onClose} />
        <div className="h-px bg-sv-border" />
        <MenuButton label="⏻  Quit Silent Voice" onClick={onQuit} danger />
      </div>
    </div>
  );
}

function MenuButton({
  label,
  onClick,
  danger,
}: {
  label: string;
  onClick: () => void;
  danger?: boolean;
}) {
  return (
    <button
      onClick={onClick}
      className={`block w-full px-3 py-1.5 text-left text-xs hover:bg-sv-surface-2 ${
        danger ? "text-sv-bad" : "text-sv-text"
      }`}
    >
      {label}
    </button>
  );
}
