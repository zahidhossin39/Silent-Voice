import { useCallback, useEffect, useRef, useState } from "react";
import RecordingOverlay from "./RecordingOverlay";
import PetalQuickMenu, { DEFAULT_RADIAL_SIZE } from "./PetalQuickMenu";
import {
  emitEvent,
  listenEvent,
  setOverlayMode,
  revealOverlay,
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
// menu, TTS bar) snap atomically while hidden so no intermediate square frame
// can ever flash on Windows.
const PILL = { w: 58, h: 22 };
const MENU = { w: 190, h: 152 };
const TTS_BAR = { w: 132, h: 30 };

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
  const radialOpenRef = useRef(false);
  const radialOpenedAtRef = useRef(0);
  const transitioningRef = useRef(false);
  const revealTimerRef = useRef<number | null>(null);
  const snapshotRef = useRef(snapshot);
  snapshotRef.current = snapshot;
  const ttsRef = useRef(tts);
  ttsRef.current = tts;

  const ttsControls =
    (tts === "speaking" || tts === "paused") && state === "idle" && !radialOpen;

  const applyDocBg = useCallback((isRadial: boolean) => {
    const isWin = navigator.userAgent.includes("Windows");
    const bg = isWin ? (isRadial ? RADIAL_BG : PILL_BG) : "transparent";
    document.documentElement.style.background = bg;
    document.body.style.background = bg;
    document.body.style.overflow = "hidden";
  }, []);

  useEffect(() => {
    applyDocBg(radialOpen);
  }, [radialOpen, applyDocBg]);

  const scheduleReveal = useCallback((focus: boolean, delayMs = 24) => {
    if (revealTimerRef.current) window.clearTimeout(revealTimerRef.current);
    revealTimerRef.current = window.setTimeout(() => {
      revealTimerRef.current = null;
      void revealOverlay(focus);
    }, delayMs);
  }, []);

  /** Atomically hide -> reshape to circular wheel -> mount wheel -> reveal.
   *  Zero unclipped square frame and full clockwise bloom from frame 0. */
  const openRadial = useCallback(async () => {
    if (radialOpenRef.current || transitioningRef.current) return;
    if (!snapshotRef.current.wheelEnabled) return;
    transitioningRef.current = true;
    const size = snapshotRef.current.wheelSize || DEFAULT_RADIAL_SIZE;
    try {
      setMenuOpen(false);
      void emitEvent(QUICKMENU_REQUEST_EVENT, null);
      applyDocBg(true);
      await setOverlayMode(size, size, true);
      radialOpenRef.current = true;
      radialOpenedAtRef.current = performance.now();
      setRadialOpen(true);
      scheduleReveal(true, 26);
    } finally {
      transitioningRef.current = false;
    }
  }, [applyDocBg, scheduleReveal]);

  /** Atomically hide circular wheel -> clear region & shrink to pill ->
   *  swap React back to pill -> reveal. Eliminates BOTH the black square
   *  corners frame AND the giant 456×456 stretched pill frame on close! */
  const closeRadial = useCallback(async () => {
    if (!radialOpenRef.current || transitioningRef.current) return;
    transitioningRef.current = true;
    const target =
      (ttsRef.current === "speaking" || ttsRef.current === "paused")
        ? TTS_BAR
        : PILL;
    try {
      await setOverlayMode(target.w, target.h, false);
      radialOpenRef.current = false;
      applyDocBg(false);
      setRadialOpen(false);
      scheduleReveal(false, 24);
    } finally {
      transitioningRef.current = false;
    }
  }, [applyDocBg, scheduleReveal]);

  useEffect(() => {
    const unlisten = listenEvent<{ state: RecordingState }>(
      "pipeline://state",
      (p) => {
        setState(p.state);
        if (p.state !== "idle" && radialOpenRef.current) {
          void closeRadial();
        }
      }
    );
    return () => {
      unlisten.then((f) => f());
    };
  }, [closeRadial]);

  useEffect(() => {
    const unlisten = listenEvent<AppTheme>("app-theme://changed", (id) =>
      applyAppTheme(id)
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

  // Keep live quick-menu snapshot synced from the main window.
  useEffect(() => {
    const un = listenEvent<QuickMenuSnapshot>(QUICKMENU_STATE_EVENT, (next) => {
      const prevSize = snapshotRef.current.wheelSize;
      setSnapshot(next);
      // If the user disables the wheel or drags the size slider while open, apply live.
      if (radialOpenRef.current) {
        if (!next.wheelEnabled) {
          void closeRadial();
        } else if (next.wheelSize !== prevSize) {
          void setOverlayMode(next.wheelSize, next.wheelSize, true).then(() =>
            scheduleReveal(true, 20)
          );
        }
      }
    });
    void emitEvent(QUICKMENU_REQUEST_EVENT, null);
    return () => {
      un.then((f) => f());
    };
  }, [closeRadial, scheduleReveal]);

  // Auto-dismiss Petal Iris when clicking outside the circular dial.
  useEffect(() => {
    const un = listenEvent<void>("overlay://blur", () => {
      if (
        radialOpenRef.current &&
        performance.now() - radialOpenedAtRef.current > 300
      ) {
        void closeRadial();
      }
    });
    return () => {
      un.then((f) => f());
    };
  }, [closeRadial]);

  // Non-radial window sizing (context menu and TTS control bar).
  useEffect(() => {
    if (radialOpen || radialOpenRef.current) return;
    if (menuOpen) {
      void setOverlayMode(MENU.w, MENU.h, false);
    } else if (ttsControls) {
      void setOverlayMode(TTS_BAR.w, TTS_BAR.h, false);
    } else {
      void setOverlayMode(PILL.w, PILL.h, false);
    }
  }, [menuOpen, ttsControls, radialOpen]);

  const handleAction = (action: QuickMenuAction) => {
    void emitEvent(QUICKMENU_ACTION_EVENT, action);
  };

  const handleReadAloud = () => {
    if (tts !== "idle") {
      void ttsStop();
      void closeRadial();
      return;
    }
    // Close first so Rust restores focus to the user's previous app on Windows,
    // allowing Ctrl+C inside tts_read_selection to copy their highlighted text.
    void closeRadial().then(() => {
      window.setTimeout(() => {
        void ttsReadSelection();
      }, 90);
    });
  };

  const handleOpenRoute = (route: string) => {
    void closeRadial().then(() => {
      void openDashboardRoute(route);
    });
  };

  const handleHidePill = () => {
    void closeRadial().then(() => {
      void hideSelfWindow();
    });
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
    if (state === "idle" && !menuOpen && !ttsControls && snapshotRef.current.wheelEnabled) {
      void openRadial();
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
        onHidePill={handleHidePill}
        onClose={() => void closeRadial()}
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
      onMouseDown={(e) => {
        if (e.detail === 2) e.stopPropagation();
      }}
      onContextMenu={(e) => {
        e.preventDefault();
        if (radialOpenRef.current) void closeRadial();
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
            void openRadial();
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
