import { NavLink, Navigate, Route, Routes, useLocation, useNavigate } from "react-router-dom";
import { useEffect, useRef, useState } from "react";
import { getVersion } from "@tauri-apps/api/app";
import Home from "./components/dashboard/Home";
import ModelStore from "./components/dashboard/ModelStore";
import Modes from "./components/dashboard/Modes";
import ApiKeys from "./components/dashboard/ApiKeys";
import Settings from "./components/dashboard/Settings";
import History from "./components/dashboard/History";
import Guide from "./components/dashboard/Guide";
import Theme from "./components/dashboard/Theme";
import OverlayApp from "./components/overlay/OverlayApp";
import QuickWheelApp from "./components/overlay/QuickWheelApp";
import SquiggleOverlay from "./components/overlay/SquiggleOverlay";
import SquigglePopup from "./components/overlay/SquigglePopup";
import NoticeCard from "./components/overlay/NoticeCard";
import Onboarding from "./components/onboarding/Onboarding";
import { applyDownloadProgress, useModelStore } from "./stores/modelStore";
import type { DownloadProgress } from "./types";
import { useSettingsStore } from "./stores/settingsStore";
import { useHistoryStore } from "./stores/historyStore";
import { useStatsStore } from "./stores/statsStore";
import { useAnnounceStore } from "./stores/announceStore";
import { usePipeline } from "./hooks/usePipeline";
import { useRuntimeSync } from "./hooks/useRuntimeSync";
import { useAutoVoiceDetection } from "./hooks/useAutoVoiceDetection";
import { useQuickMenuBridge } from "./services/quickMenuSync";
import { useResolvedTheme } from "./hooks/useResolvedTheme";
import { useUpdateStore } from "./stores/updateStore";
import { isTauri, emitEvent, listenEvent } from "./services/tauriBridge";
import { applyAppTheme } from "./services/appThemes";
import {
  HomeIcon,
  StoreIcon,
  ModesIcon,
  KeyIcon,
  GearIcon,
  HistoryIcon,
  GuideIcon,
  AppearanceIcon,
  ProgressIcon,
  TranscribeIcon,
  KeyboardIcon,
  NotetakerIcon,
} from "./components/shared/NavIcons";
import Progress from "./components/dashboard/Progress";
import Transcribe from "./components/dashboard/Transcribe";
import Shortcuts from "./components/dashboard/Shortcuts";
import Notetaker, { useMeetingRecording } from "./components/dashboard/Notetaker";
import { Titlebar } from "./components/shared/Titlebar";
import ThemeSwitch from "./components/shared/ThemeSwitch";

const NAV = [
  { to: "/home", label: "Home", Icon: HomeIcon },
  { to: "/progress", label: "Progress", Icon: ProgressIcon },
  { to: "/notetaker", label: "Notetaker", Icon: NotetakerIcon },
  { to: "/models", label: "Model Store", Icon: StoreIcon },
  { to: "/modes", label: "Writing styles", Icon: ModesIcon },
  { to: "/theme", label: "Appearance", Icon: AppearanceIcon },
  { to: "/shortcuts", label: "Shortcuts", Icon: KeyboardIcon },
  { to: "/settings", label: "Settings", Icon: GearIcon },
  { to: "/history", label: "History", Icon: HistoryIcon },
  { to: "/transcribe", label: "Transcribe", Icon: TranscribeIcon },
  { to: "/api", label: "Cloud providers", Icon: KeyIcon },
  { to: "/guide", label: "How to use", Icon: GuideIcon },
];

export default function App() {
  // The transparent overlay window loads the same bundle with ?view=overlay.
  const view = new URLSearchParams(window.location.search).get("view");
  const isOverlay = view === "overlay";
  const isQuickWheel = view === "quickwheel";

  const theme = useResolvedTheme();
  const appTheme = useSettingsStore((s) => s.settings.app_theme);
  const customAccent = useSettingsStore((s) => s.settings.custom_accent_color);
  const onboarded = useSettingsStore((s) => s.settings.onboarded);
  // Settings now persist to a file (async), so gate the UI until the store
  // has hydrated — otherwise defaults flash (onboarding wizard, wrong config
  // pushed to Rust) before the saved settings load.
  const [hydrated, setHydrated] = useState(() =>
    useSettingsStore.persist.hasHydrated()
  );
  useEffect(() => {
    document.documentElement.classList.toggle("theme-light", theme === "light");
  }, [theme]);
  useEffect(() => {
    applyAppTheme(appTheme, customAccent);
    // The pill is a separate window with its own store instance, so a live
    // change here never reaches it — broadcast so it recolors too. Only the
    // main window emits (the overlay just listens) to avoid an echo loop.
    if (!isOverlay && !isQuickWheel) {
      emitEvent("app-theme://changed", { id: appTheme, customHex: customAccent });
    }
  }, [appTheme, customAccent, isOverlay, isQuickWheel]);
  useEffect(() => useSettingsStore.persist.onFinishHydration(() => setHydrated(true)), []);

  if (isOverlay) {
    return <OverlayApp />;
  }
  if (isQuickWheel) {
    return <QuickWheelApp />;
  }
  if (view === "squiggle") {
    return <SquiggleOverlay />;
  }
  if (view === "squiggle-popup") {
    return <SquigglePopup />;
  }
  if (view === "notice") {
    return <NoticeCard />;
  }

  return (
    <div className="flex h-screen w-full flex-col overflow-hidden bg-sv-bg">
      <Titlebar />
      <div className="flex-1 overflow-hidden relative">
        {!hydrated ? null : !onboarded ? <Onboarding /> : <Dashboard />}
      </div>
      <DownloadEvents />
      <QuickMenuBridge />
      <Announcer />
    </div>
  );
}

function QuickMenuBridge() {
  useQuickMenuBridge();
  return null;
}

// Download progress for every model bar. Lives above Onboarding and the
// Dashboard: onboarding downloads the first model, and with the listener only
// in the Dashboard its rail sat at 0% for the whole download (review #33).
function DownloadEvents() {
  useEffect(() => {
    const un = listenEvent<DownloadProgress>("download://progress", applyDownloadProgress);
    return () => {
      un.then((f) => f());
    };
  }, []);
  return null;
}

// Single polite live region for the whole app. Visually hidden; screen readers
// speak whatever the announce store last set (dictation done, learned words,
// download finished, errors).
function Announcer() {
  const message = useAnnounceStore((s) => s.message);
  return (
    <div aria-live="polite" role="status" className="sr-only">
      {message}
    </div>
  );
}

function Dashboard() {
  const recordingMeeting = useMeetingRecording();
  const refresh = useModelStore((s) => s.refresh);
  const hydrate = useHistoryStore((s) => s.hydrate);
  const seedStats = useStatsStore((s) => s.seedFromEntries);
  const checkSilently = useUpdateStore((s) => s.checkSilently);
  const updateAvailable = useUpdateStore((s) => s.available);
  const updateVersion = useUpdateStore((s) => s.version);
  const installing = useUpdateStore((s) => s.installing);
  const updateProgress = useUpdateStore((s) => s.progress);
  const updateDismissed = useUpdateStore((s) => s.dismissed);
  const installNow = useUpdateStore((s) => s.installNow);
  const cancelUpdate = useUpdateStore((s) => s.cancel);
  const dismissUpdate = useUpdateStore((s) => s.dismiss);
  const [version, setVersion] = useState("");
  const mainRef = useRef<HTMLElement>(null);
  const navRef = useRef<HTMLElement>(null);
  const { pathname } = useLocation();

  // The on-screen notice's "Select microphone" / "Open settings" button.
  const navigate = useNavigate();
  useEffect(() => {
    const un = listenEvent<string>("nav://to", (path) => navigate(path));
    return () => {
      un.then((f) => f());
    };
  }, [navigate]);

  // Subscribe to backend pipeline + download events and keep Rust in sync.
  usePipeline();
  useRuntimeSync();
  useAutoVoiceDetection();

  useEffect(() => {
    refresh();
    // Seed the durable stats aggregate once from whatever history survives, so
    // upgrading users keep today's numbers. Wait for the stats store to finish
    // its own (async) hydration first, else its persisted `seeded` flag would
    // load in after we seed and clobber it.
    hydrate().then(() => {
      const runSeed = () => seedStats(useHistoryStore.getState().entries);
      if (useStatsStore.persist.hasHydrated()) runSeed();
      else useStatsStore.persist.onFinishHydration(runSeed);
    });
    if (isTauri()) getVersion().then(setVersion);
    const t = setTimeout(() => checkSilently(), 5000);
    return () => clearTimeout(t);
  }, [refresh, hydrate, seedStats, checkSilently]);

  // <main> is a single persistent scroll container across routes (Routes
  // swaps only its children) — without this, switching pages keeps whatever
  // scroll position the previous page was left at.
  useEffect(() => {
    mainRef.current?.scrollTo({ top: 0 });
    // On a very short window the menu scrolls: keep the open page's item visible.
    navRef.current?.querySelector('[aria-current="page"]')?.scrollIntoView({ block: "nearest" });
  }, [pathname]);

  return (
    <div className="flex h-full text-sv-text">
      {/* Sidebar */}
      <aside className="flex w-56 shrink-0 flex-col border-r border-sv-border bg-sv-surface">
        <div className="flex items-center gap-2 px-5 py-5 [@media(max-height:700px)]:py-3.5">
          <svg viewBox="0 0 1024 1024" className="h-8 w-8 rounded-lg shrink-0">
            <rect x="0" y="0" width="1024" height="1024" rx="224" fill="#0d0f14"/>
            <rect x="232" y="432" width="80" height="160" rx="40" fill="var(--color-sv-accent)"/>
            <rect x="360" y="352" width="80" height="320" rx="40" fill="var(--color-sv-accent)"/>
            <rect x="488" y="252" width="80" height="520" rx="40" fill="#ffffff"/>
            <rect x="616" y="352" width="80" height="320" rx="40" fill="var(--color-sv-accent)"/>
            <rect x="744" y="432" width="80" height="160" rx="40" fill="var(--color-sv-accent)"/>
          </svg>
          <div>
            <div className="text-sm font-semibold leading-tight">
              Silent Voice
            </div>
            <div className="text-[11px] text-sv-muted">local-first dictation</div>
          </div>
        </div>

        <nav ref={navRef} className="min-h-0 flex-1 space-y-1 overflow-y-auto px-3 pb-2 [@media(max-height:700px)]:space-y-0.5">
          {NAV.map((n) => (
            <NavLink
              key={n.to}
              to={n.to}
              className={({ isActive }) =>
                `flex items-center gap-3 rounded-lg px-3 py-2 text-sm transition [@media(max-height:700px)]:py-1.5 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-sv-accent focus-visible:ring-offset-2 focus-visible:ring-offset-sv-surface ${
                  isActive
                    ? "bg-sv-accent text-sv-on-accent"
                    : "text-sv-muted hover:bg-sv-surface-2 hover:text-sv-text"
                }`
              }
            >
              <n.Icon className="h-[18px] w-[18px] shrink-0" />
              {n.label}
              {n.to === "/notetaker" && recordingMeeting && (
                <span className="ml-auto h-2 w-2 animate-pulse rounded-full bg-sv-bad" role="status" aria-label="Recording" />
              )}
            </NavLink>
          ))}
        </nav>

        {installing ? (
          // Live progress + cancel. Determinate bar when the download size is
          // known; a pulsing bar + spinner while it's still indeterminate.
          <div className="mx-3 mb-2 rounded-lg border border-sv-accent/40 bg-sv-accent/10 px-3 py-2">
            <div className="flex items-center justify-between gap-2">
              <span className="flex items-center gap-2 text-xs font-medium text-sv-text">
                <span className="h-3 w-3 shrink-0 animate-spin rounded-full border-2 border-sv-accent/30 border-t-sv-accent" />
                Updating…
                {updateProgress >= 0 && (
                  <span className="tabular-nums text-sv-muted">
                    {Math.round(updateProgress * 100)}%
                  </span>
                )}
              </span>
              <button
                onClick={cancelUpdate}
                aria-label="Cancel update"
                title="Cancel update"
                className="shrink-0 rounded p-0.5 text-sv-muted transition hover:text-sv-text"
              >
                ✕
              </button>
            </div>
            <div className="mt-2 h-1.5 w-full overflow-hidden rounded-full bg-sv-border/60">
              {updateProgress >= 0 ? (
                <div
                  className="h-full rounded-full bg-sv-accent transition-[width] duration-200"
                  style={{ width: `${Math.round(updateProgress * 100)}%` }}
                />
              ) : (
                <div className="h-full w-full animate-pulse rounded-full bg-sv-accent" />
              )}
            </div>
          </div>
        ) : updateAvailable && !updateDismissed ? (
          <div className="mx-3 mb-2 flex items-stretch gap-1">
            <button
              onClick={installNow}
              className="flex flex-1 items-center justify-center gap-1.5 rounded-lg bg-sv-accent px-3 py-2 text-xs font-medium text-sv-on-accent transition hover:bg-sv-accent/90"
            >
              {`Update available${updateVersion ? ` (v${updateVersion})` : ""}`}
            </button>
            <button
              onClick={dismissUpdate}
              aria-label="Dismiss update for now"
              title="Not now"
              className="shrink-0 rounded-lg border border-sv-border px-2 text-sm text-sv-muted transition hover:text-sv-text"
            >
              ✕
            </button>
          </div>
        ) : null}
        {/* The footer row was a version string nobody acts on. The theme
            switch earns that space; the version keeps its place beside it. */}
        <div className="flex items-center justify-between gap-3 border-t border-sv-border px-4 py-3">
          <ThemeSwitch />
          <span className="truncate text-[11px] text-sv-muted">
            {version ? `v${version}` : "Silent Voice"}
          </span>
        </div>
      </aside>

      {/* Main content */}
      <main ref={mainRef} className="flex-1 overflow-y-auto">
        <Routes>
          <Route path="/" element={<Navigate to="/home" replace />} />
          <Route path="/home" element={<Home />} />
          <Route path="/progress" element={<Progress />} />
          <Route path="/transcribe" element={<Transcribe />} />
          <Route path="/notetaker" element={<Notetaker />} />
          <Route path="/models" element={<ModelStore />} />
          <Route path="/modes" element={<Modes />} />
          <Route path="/theme" element={<Theme />} />
          <Route path="/appearance" element={<Navigate to="/theme" replace />} />
          <Route path="/api" element={<ApiKeys />} />
          <Route path="/settings" element={<Settings />} />
          <Route path="/shortcuts" element={<Shortcuts />} />
          <Route path="/history" element={<History />} />
          <Route path="/guide" element={<Guide />} />
        </Routes>
      </main>
    </div>
  );
}
