import { useEffect, useRef, useState } from "react";
import RecordingOverlay from "./RecordingOverlay";
import PetalQuickMenu, { RADIAL_WINDOW_SIZE } from "./PetalQuickMenu";
import {
  emitEvent,
  listenEvent,
  setOverlayMode,
  hideSelfWindow,
  quitApp,
  openDashboardRoute,
  ttsPause,
  ttsResume,
  ttsStop,
  ttsReadSelection,
  isTauri,
} from "../../services/tauriBridge";
import {
  QUICKMENU_ACTION_EVENT,
  QUICKMENU_REQUEST_EVENT,
  QUICKMENU_STATE_EVENT,
  buildQuickMenuSnapshot,
  type QuickMenuAction,
  type QuickMenuSnapshot,
} from "../../services/quickMenuSync";
import { applyAppTheme } from "../../services/appThemes";
import type { RecordingState, AppTheme } from "../../types";

// Read-aloud playback state (mirrors the Rust `tts://state` event).
export type TtsState = "idle" | "synthesizing" | "speaking" | "paused";

// Opaque pill window (matches overlay.rs). The window stays a FIXED size for
// all dictation states — resizing a WebView2 window is unavoidably janky on
// Windows, so every idle/recording/processing transition is a CSS animation
// inside the pill instead. Discrete popups (Petal Iris radial menu, right-click
// menu, TTS bar) snap in one step.
const PILL = { w: 58, h: 22 };
const MENU = { w: 190, h: 152 };
const TTS_BAR = { w: 132, h: 30 };

// Near-black pill fill (darker than the app surface) — matches the reference
// look: compact dark capsule + subtle outline + orange waveform.
const PILL_BG = "#0e1116";
const RADIAL_BG = "#11110c";

export default function OverlayApp() {
  const [state, setState] = useState<RecordingState>("idle");
  const [tts, setTts] = useState<TtsState>("idle");
  const [level, setLevel] = useState(0);
  const [menuOpen, setMenuOpen] = useState(false);
  const [radialOpen, setRadialOpen] = useState(false);
  const [snapshot, setSnapshot] = useState<QuickMenuSnapshot>(() =>
    buildQuickMenuSnapshot(false)
  );

  // Track pointer down vs drag on the compact pill so left-click opens the
  // Petal Iris menu while dragging > 4px moves the pill natively.
  const dragRef = useRef<{ x: number; y: number; dragged: boolean } | null>(null);

  const ttsControls =
    (tts === "speaking" || tts === "paused") && state === "idle" && !radialOpen;

  // Windows: opaque dark fill (this window is the pill; DWM rounds its corners,
  // or Win32 elliptic region clips it to a circle while Petal Iris is open).
  // macOS/Linux: the window is transparent, so the page stays transparent.
  useEffect(() => {
    const isWin = navigator.userAgent.includes("Windows");
    const bg = isWin ? (radialOpen ? RADIAL_BG : PILL_BG) : "transparent";
    document.documentElement.style.background = bg;
    document.body.style.background = bg;
    document.body.style.overflow = "hidden";
  }, [radialOpen]);

  useEffect(() => {
    const unlisten = listenEvent<{ state: RecordingState }>(
      "pipeline://state",
      (p) => {
        setState(p.state);
        // If dictation starts while Petal Iris is open, collapse immediately so
        // the pill shows the live waveform without getting in the way.
        if (p.state !== "idle") setRadialOpen(false);
      }
    );
    return () => {
      unlisten.then((f) => f());
    };
  }, []);

  // Live app-accent changes from the main window (this pill has its own store
  // instance, so it never sees the dashboard's setSettings). The waveform is
  // bg-sv-accent, so re-pointing the accent tokens recolors it instantly.
  useEffect(() => {
    const unlisten = listenEvent<AppTheme>("app-theme://changed", (id) =>
      applyAppTheme(id)
    );
    return () => {
      unlisten.then((f) => f());
    };
  }, []);

  // Live mic loudness (0–100) drives the recording waveform's bar heights.
  useEffect(() => {
    const unlisten = listenEvent<number>("pipeline://level", (v) => setLevel(v));
    return () => {
      unlisten.then((f) => f());
    };
  }, []);

  // Read-aloud (TTS) state — shows a distinct blue waveform in the pill so
  // the user can see TTS is working (and tell it apart from dictation).
  useEffect(() => {
    const unlisten = listenEvent<TtsState>("tts://state", (p) => setTts(p));
    return () => {
      unlisten.then((f) => f());
    };
  }, []);

  // Keep live quick-menu snapshot synced from the main window.
  useEffect(() => {
    const un = listenEvent<QuickMenuSnapshot>(QUICKMENU_STATE_EVENT, (next) => {
      setSnapshot(next);
    });
    void emitEvent(QUICKMENU_REQUEST_EVENT, null);
    return () => {
      un.then((f) => f());
    };
  }, []);

  // Auto-dismiss Petal Iris when clicking outside the circular dial.
  useEffect(() => {
    const un = listenEvent<void>("overlay://blur", () => {
      setRadialOpen(false);
    });
    return () => {
      un.then((f) => f());
    };
  }, []);

  // Window resize + shape switch only when a discrete mode opens/closes.
  useEffect(() => {
    if (radialOpen) {
      void emitEvent(QUICKMENU_REQUEST_EVENT, null);
      void setOverlayMode(RADIAL_WINDOW_SIZE, RADIAL_WINDOW_SIZE, true);
    } else if (menuOpen) {
      void setOverlayMode(MENU.w, MENU.h, false);
    } else if (ttsControls) {
      void setOverlayMode(TTS_BAR.w, TTS_BAR.h, false);
    } else {
      void setOverlayMode(PILL.w, PILL.h, false);
    }
  }, [radialOpen, menuOpen, ttsControls]);

  const handleAction = (action: QuickMenuAction) => {
    void emitEvent(QUICKMENU_ACTION_EVENT, action);
  };

  const handleReadAloud = () => {
    if (tts !== "idle") {
      void ttsStop();
      setRadialOpen(false);
      return;
    }
    // Close first so Rust restores focus to the user's previous app on Windows,
    // allowing Ctrl+C inside tts_read_selection to copy their highlighted text.
    setRadialOpen(false);
    window.setTimeout(() => {
      void ttsReadSelection();
    }, 90);
  };

  const handleOpenRoute = (route: string) => {
    setRadialOpen(false);
    void openDashboardRoute(route);
  };

  const onPillPointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0 || radialOpen || menuOpen || ttsControls) return;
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
      setRadialOpen(true);
    }
  };

  if (radialOpen) {
    return (
      <PetalQuickMenu
        snapshot={snapshot}
        tts={tts}
        onAction={handleAction}
        onReadAloud={handleReadAloud}
        onOpenRoute={handleOpenRoute}
        onClose={() => setRadialOpen(false)}
      />
    );
  }

  return (
    <div
      onPointerDown={onPillPointerDown}
      onPointerMove={onPillPointerMove}
      onPointerUp={onPillPointerUp}
      onPointerCancel={() => {
        dragRef.current = null;
      }}
      // Tauri maximizes a resizable window on a double-click of its drag region,
      // and on Linux the pill is resizable (min=max pins it, see overlay.rs).
      onMouseDown={(e) => {
        if (e.detail === 2) e.stopPropagation();
      }}
      onContextMenu={(e) => {
        e.preventDefault();
        setRadialOpen(false);
        setMenuOpen(true);
      }}
      className={`flex h-full w-full items-center justify-center overflow-hidden ${
        menuOpen ? "" : "rounded-full border border-[#262c3d]"
      }`}
      style={{ background: PILL_BG }}
    >
      {menuOpen ? (
        <ContextMenu
          onOpenQuickMenu={() => {
            setMenuOpen(false);
            setRadialOpen(true);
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
  onOpenQuickMenu,
  onHide,
  onQuit,
  onClose,
}: {
  onOpenQuickMenu: () => void;
  onHide: () => void;
  onQuit: () => void;
  onClose: () => void;
}) {
  return (
    <div className="w-full p-1.5">
      <div className="overflow-hidden rounded-lg border border-sv-border bg-sv-surface">
        <MenuButton label="◎  Quick wheel" onClick={onOpenQuickMenu} />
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
