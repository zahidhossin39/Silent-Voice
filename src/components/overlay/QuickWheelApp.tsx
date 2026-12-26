import { useEffect, useRef, useState } from "react";
import PetalQuickMenu from "./PetalQuickMenu";
import {
  closeQuickWheel,
  emitEvent,
  hideSelfWindow,
  listenEvent,
  openDashboardRoute,
  ttsReadSelection,
  ttsStop,
} from "../../services/tauriBridge";
import {
  QUICKMENU_ACTION_EVENT,
  QUICKMENU_REQUEST_EVENT,
  QUICKMENU_STATE_EVENT,
  buildQuickMenuSnapshot,
  type QuickMenuAction,
  type QuickMenuSnapshot,
} from "../../services/quickMenuSync";
import type { RecordingState } from "../../types";
import type { TtsState } from "./OverlayApp";

const RADIAL_BG = "#11110c";

export default function QuickWheelApp() {
  const [open, setOpen] = useState(false);
  const [bloomKey, setBloomKey] = useState(0);
  const [tts, setTts] = useState<TtsState>("idle");
  const [snapshot, setSnapshot] = useState<QuickMenuSnapshot>(() =>
    buildQuickMenuSnapshot(false)
  );
  const ttsRef = useRef(tts);
  ttsRef.current = tts;

  // Keep page background matte warm obsidian on Windows (transparent on macOS/Linux).
  useEffect(() => {
    const isWin = navigator.userAgent.includes("Windows");
    const bg = isWin ? RADIAL_BG : "transparent";
    document.documentElement.style.background = bg;
    document.body.style.background = bg;
    document.body.style.overflow = "hidden";
  }, []);

  // Listen to Rust open/close lifecycle so every open plays a crisp clockwise
  // bloom from frame 0 and closing unmounts the 60fps loop (0% idle CPU).
  useEffect(() => {
    const unOpen = listenEvent<number>("quickwheel://open", () => {
      void emitEvent(QUICKMENU_REQUEST_EVENT, null);
      setBloomKey((k) => k + 1);
      setOpen(true);
    });
    const unClosed = listenEvent<void>("quickwheel://closed", () => {
      setOpen(false);
    });
    return () => {
      unOpen.then((f) => f());
      unClosed.then((f) => f());
    };
  }, []);

  // Keep snapshot synced from the main window.
  useEffect(() => {
    const un = listenEvent<QuickMenuSnapshot>(QUICKMENU_STATE_EVENT, (next) => {
      setSnapshot(next);
      if (!next.wheelEnabled) {
        void closeQuickWheel(false);
      }
    });
    void emitEvent(QUICKMENU_REQUEST_EVENT, null);
    return () => {
      un.then((f) => f());
    };
  }, []);

  // Sync TTS playback state and auto-close if dictation starts.
  useEffect(() => {
    const unTts = listenEvent<TtsState>("tts://state", (p) => setTts(p));
    const unPipe = listenEvent<{ state: RecordingState }>("pipeline://state", (p) => {
      if (p.state !== "idle") void closeQuickWheel(false);
    });
    return () => {
      unTts.then((f) => f());
      unPipe.then((f) => f());
    };
  }, []);

  const handleAction = (action: QuickMenuAction) => {
    void emitEvent(QUICKMENU_ACTION_EVENT, action);
  };

  const handleReadAloud = () => {
    if (ttsRef.current !== "idle") {
      void ttsStop();
      void closeQuickWheel(true);
      return;
    }
    // Close + restore focus to the user's underlying editor/browser first so
    // Ctrl+C inside tts_read_selection copies their highlighted text.
    void closeQuickWheel(true).then(() => {
      window.setTimeout(() => {
        void ttsReadSelection();
      }, 90);
    });
  };

  const handleOpenRoute = (route: string) => {
    void closeQuickWheel(false).then(() => {
      void openDashboardRoute(route);
    });
  };

  const handleHidePill = () => {
    void closeQuickWheel(false).then(() => {
      void hideSelfWindow();
    });
  };

  const isWin = typeof navigator !== "undefined" && navigator.userAgent.includes("Windows");

  if (!open) {
    return (
      <div
        className="h-full w-full rounded-full"
        style={{ background: isWin ? RADIAL_BG : "transparent" }}
      />
    );
  }

  return (
    <PetalQuickMenu
      key={bloomKey}
      snapshot={snapshot}
      tts={tts}
      onAction={handleAction}
      onReadAloud={handleReadAloud}
      onOpenRoute={handleOpenRoute}
      onHidePill={handleHidePill}
      onClose={() => void closeQuickWheel(true)}
    />
  );
}
