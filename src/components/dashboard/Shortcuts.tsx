// Every key Silent Voice listens for, in one place. Each row reads as
// "what it does · is it working · the keys". Click the keys to change them.
import { useEffect, useRef, useState, type ReactNode } from "react";
import { Link } from "react-router-dom";
import Page from "../shared/Page";
import { buildAccelerator } from "../shared/HotkeyRecorder";
import { Toggle } from "./settings/parts";
import { DEFAULT_SETTINGS, useSettingsStore } from "../../stores/settingsStore";
import { applyShortcut, useHotkeyStore, type ShortcutKind } from "../../stores/hotkeyStore";
import { listenEvent, startKeyCapture, stopKeyCapture } from "../../services/tauriBridge";

const JUMP_KEY = "Alt+Shift+G";
const SUGGESTED = ["F9", "PageUp", "Alt+Space"];

type Tone = "good" | "off" | "bad" | "warn";

export default function Shortcuts() {
  const s = useSettingsStore((st) => st.settings);
  const set = useSettingsStore((st) => st.setSettings);
  const errors = useHotkeyStore();
  // A key the user tried that clashes with another Silent Voice shortcut.
  const [clash, setClash] = useState<Partial<Record<ShortcutKind, string>>>({});

  const NAMES: Record<ShortcutKind, string> = {
    hotkey: "Push-to-talk",
    paste_last: "Paste last dictation",
    tts: "Read selected text aloud",
  };
  const current: Record<ShortcutKind, string> = {
    hotkey: s.hotkey,
    paste_last: s.paste_last_hotkey,
    tts: s.tts_hotkey,
  };

  const pick = (kind: ShortcutKind, accel: string) => {
    setClash((c) => ({ ...c, [kind]: undefined }));
    if (accel === current[kind]) return;
    const taken =
      (Object.keys(current) as ShortcutKind[]).find((k) => k !== kind && current[k] === accel) ??
      (accel === JUMP_KEY ? "jump" : accel === "Escape" ? "esc" : null);
    if (taken) {
      const what = taken === "jump" ? "Jump to the next mistake" : taken === "esc" ? "Cancel a dictation" : NAMES[taken as ShortcutKind];
      setClash((c) => ({ ...c, [kind]: `${accel} is already used for "${what}". Pick a different key.` }));
      return;
    }
    void applyShortcut(kind, accel);
  };

  const errorFor = (kind: ShortcutKind) => clash[kind] ?? errors[kind];
  const statusFor = (kind: ShortcutKind, on = true): [Tone, string] =>
    !on ? ["off", "Off"] : errors[kind] ? ["bad", "Not working"] : ["good", "Active"];

  const defaults = {
    hotkey: DEFAULT_SETTINGS.hotkey,
    paste_last: DEFAULT_SETTINGS.paste_last_hotkey,
    tts: DEFAULT_SETTINGS.tts_hotkey,
  };
  const changed = (Object.keys(defaults) as ShortcutKind[]).filter((k) => current[k] !== defaults[k]);
  const resetAll = async () => {
    setClash({});
    for (const k of changed) await applyShortcut(k, defaults[k]);
  };

  const noVoice = !s.active_tts_voice;

  return (
    <Page title="Shortcuts" subtitle="These work anywhere in Windows. Click a shortcut, then press the new keys.">
      <div className="max-w-[760px] space-y-9">
        <section>
          <Group>
            <Row
              title="Push-to-talk"
              desc="Hold to speak, let go to paste where your cursor is."
              status={statusFor("hotkey")}
              error={errorFor("hotkey")}
              keys={
                <KeyCapture
                  label="Push-to-talk"
                  value={s.hotkey}
                  onPick={(v) => pick("hotkey", v)}
                  suggestions={SUGGESTED}
                />
              }
            />
            <Row
              title="Hands-free recording"
              desc="Double-tap push-to-talk to keep recording. Tap once more to stop and paste."
              status={s.toggle_mode ? ["good", "Active"] : ["off", "Off"]}
              control={
                <Toggle label="Hands-free recording" checked={s.toggle_mode} onChange={(v) => set({ toggle_mode: v })} />
              }
              keys={
                <div
                  className={`flex items-center gap-2 ${s.toggle_mode ? "" : "opacity-40"}`}
                  title="Follows your push-to-talk key"
                >
                  <span className="text-[12px] font-semibold text-sv-muted">2×</span>
                  <Keycaps value={s.hotkey} />
                </div>
              }
            />
            <Row
              title="Paste last dictation"
              desc="Paste your last words again, for when they landed in the wrong place."
              status={statusFor("paste_last")}
              error={errorFor("paste_last")}
              keys={<KeyCapture label="Paste last dictation" value={s.paste_last_hotkey} onPick={(v) => pick("paste_last", v)} />}
            />
            <Row
              title="Read selected text aloud"
              desc={
                noVoice && s.tts_enabled ? (
                  <>
                    Needs a voice first.{" "}
                    <Link to="/models" className="font-medium text-sv-accent hover:underline">
                      Get one in Model Store
                    </Link>
                  </>
                ) : (
                  "Select text in any app and press this. Press again to stop."
                )
              }
              status={noVoice && s.tts_enabled ? ["warn", "Needs a voice"] : statusFor("tts", s.tts_enabled)}
              error={s.tts_enabled ? errorFor("tts") : undefined}
              control={
                <Toggle label="Read selected text aloud" checked={s.tts_enabled} onChange={(v) => set({ tts_enabled: v })} />
              }
              keys={
                <KeyCapture
                  label="Read selected text aloud"
                  value={s.tts_hotkey}
                  onPick={(v) => pick("tts", v)}
                  disabled={!s.tts_enabled}
                />
              }
            />
            <Row
              title="Cancel a dictation"
              desc="Throws the recording away. Nothing is pasted."
              status={["off", "While recording"]}
              keys={<Keycaps value="Esc" />}
            />
          </Group>
          {changed.length > 0 && (
            <button
              type="button"
              onClick={resetAll}
              className="mt-3 rounded-md px-1 text-[13px] font-medium text-sv-accent hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-sv-accent"
            >
              Reset to defaults
            </button>
          )}
        </section>

        <section>
          <SectionTitle
            note={
              !s.inline_proofread && (
                <Link to="/settings" className="font-medium text-sv-accent hover:underline">
                  Turn on underlines in Settings
                </Link>
              )
            }
          >
            Spelling and grammar underlines
          </SectionTitle>
          <Group>
            <Row
              title="Jump to the next mistake"
              desc="Opens the suggestion card on the next underline in the box you're typing in."
              status={s.inline_proofread ? ["good", "Active"] : ["off", "Off"]}
              keys={<Keycaps value={JUMP_KEY} />}
            />
          </Group>

          <h3 className="mb-2.5 mt-6 px-1 text-[13px] font-semibold text-sv-muted">In the suggestion card</h3>
          <div className="grid overflow-hidden rounded-xl border border-sv-border bg-sv-border sm:grid-cols-2 [&>*]:bg-sv-surface gap-px">
            <Cell keys={["1", "2", "3"]} what="Use that suggestion" />
            <Cell keys={["Enter"]} what="Use the first suggestion" />
            <Cell keys={["D"]} what="Dismiss this underline" />
            <Cell keys={["F"]} what="Fix all grammar issues" />
            <Cell keys={["Esc"]} what="Close the card" />
            <div aria-hidden className="hidden sm:block" />
          </div>
        </section>
      </div>
    </Page>
  );
}

// ─── Layout pieces ──────────────────────────────────────────────────────────

function SectionTitle({ children, note }: { children: ReactNode; note?: ReactNode }) {
  return (
    <div className="mb-2.5 flex flex-wrap items-baseline justify-between gap-2 px-1">
      <h2 className="text-[13px] font-semibold text-sv-muted">{children}</h2>
      {note && <span className="text-[12.5px]">{note}</span>}
    </div>
  );
}

function Group({ children }: { children: ReactNode }) {
  return (
    <div className="divide-y divide-sv-border/70 overflow-hidden rounded-xl border border-sv-border bg-sv-surface">
      {children}
    </div>
  );
}

const TONE: Record<Tone, string> = {
  good: "bg-sv-good",
  off: "bg-sv-muted/50",
  bad: "bg-sv-bad",
  warn: "bg-sv-warn",
};

function Row({
  title,
  desc,
  status,
  error,
  control,
  keys,
}: {
  title: string;
  desc: ReactNode;
  status: [Tone, string];
  error?: string | null;
  control?: ReactNode;
  keys: ReactNode;
}) {
  const [tone, label] = status;
  return (
    <div className="px-5 py-4">
      <div className="flex items-center gap-5">
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
            <span className="text-[15px] font-semibold text-sv-text">{title}</span>
            <span className="inline-flex items-center gap-1.5 text-[12px] text-sv-muted">
              <span className={`h-1.5 w-1.5 rounded-full ${TONE[tone]}`} aria-hidden />
              {label}
            </span>
          </div>
          <p className="mt-1 text-[12.5px] leading-relaxed text-sv-muted">{desc}</p>
        </div>
        {control && <div className="shrink-0">{control}</div>}
        <div className="flex shrink-0 justify-end sm:min-w-[170px]">{keys}</div>
      </div>
      {error && (
        <p role="alert" className="mt-2.5 rounded-lg bg-sv-bad/10 px-3 py-2 text-[12.5px] text-sv-bad">
          {error}
        </p>
      )}
    </div>
  );
}

function Cell({ keys, what }: { keys: string[]; what: string }) {
  return (
    <div className="flex items-center gap-4 px-5 py-3.5">
      <div className="flex w-[104px] shrink-0 flex-wrap gap-1.5">
        {keys.map((k) => (
          <Cap key={k}>{k}</Cap>
        ))}
      </div>
      <span className="text-[13px] text-sv-text">{what}</span>
    </div>
  );
}

// ─── Keys ───────────────────────────────────────────────────────────────────

function Cap({ children, dim = false }: { children: ReactNode; dim?: boolean }) {
  return (
    <kbd
      className={`inline-flex h-8 min-w-8 items-center justify-center rounded-lg border border-sv-border bg-sv-surface-2 px-2.5 font-sans text-[13px] font-semibold text-sv-text shadow-[inset_0_-2px_0_rgba(0,0,0,0.25)] ${
        dim ? "opacity-50" : ""
      }`}
    >
      {children}
    </kbd>
  );
}

function Keycaps({ value, dim = false }: { value: string; dim?: boolean }) {
  const parts = (value || "").split("+").filter(Boolean);
  return (
    <span className="inline-flex items-center gap-1.5">
      {parts.map((p, i) => (
        <span key={i} className="inline-flex items-center gap-1.5">
          {i > 0 && <span className="text-[12px] text-sv-muted">+</span>}
          <Cap dim={dim}>{p}</Cap>
        </span>
      ))}
    </span>
  );
}

function PencilIcon() {
  return (
    <svg
      viewBox="0 0 24 24"
      aria-hidden
      className="h-3.5 w-3.5 shrink-0 text-sv-muted transition group-enabled:group-hover:text-sv-accent"
      fill="none"
      stroke="currentColor"
      strokeWidth={2}
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <path d="M4 20h4L19 9a2.8 2.8 0 0 0-4-4L4 16z" />
      <path d="m13.5 6.5 4 4" />
    </svg>
  );
}

const MOD_NAMES: [keyof KeyboardEvent, string][] = [
  ["ctrlKey", "Ctrl"],
  ["altKey", "Alt"],
  ["shiftKey", "Shift"],
  ["metaKey", "Win"],
];

// The keys themselves are the button: click (or Enter/Space), press the new
// combination, done. Recording starts only on an explicit click, never on
// focus, so tabbing through the page can't bind Tab.
function KeyCapture({
  label,
  value,
  onPick,
  disabled = false,
  suggestions,
}: {
  label: string;
  value: string;
  onPick: (accel: string) => void;
  disabled?: boolean;
  suggestions?: string[];
}) {
  const [recording, setRecording] = useState(false);
  const [held, setHeld] = useState<string[]>([]);
  const [rejected, setRejected] = useState<string | null>(null);
  const ref = useRef<HTMLDivElement>(null);
  const pickRef = useRef(onPick);
  pickRef.current = onPick;

  useEffect(() => {
    if (!recording) return;
    let live = true;
    let native = false; // system-level capture is running (desktop app)
    const stop = () => {
      setRecording(false);
      setHeld([]);
    };
    const finish = (accel: string) => {
      stop();
      if (accel) pickRef.current(accel);
    };
    // Keys another app (or Silent Voice) holds never reach the page, so in the
    // app the backend catches the combination before Windows hands it over.
    let unlisten: () => void = () => {};
    void listenEvent<string>("shortcut://captured", (accel) => live && native && finish(accel)).then((u) => {
      if (live) unlisten = u;
      else u();
    });
    void startKeyCapture().then((ok) => {
      native = ok;
      if (!live && ok) void stopKeyCapture();
    });
    const mods = (e: KeyboardEvent) => MOD_NAMES.filter(([k]) => e[k]).map(([, n]) => n);
    const onDown = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (["Control", "Alt", "Shift", "Meta"].includes(e.key)) return setHeld(mods(e));
      if (native) return; // the backend reports the main key
      if (e.key === "Escape" && !e.ctrlKey && !e.altKey && !e.shiftKey) return stop();
      const accel = buildAccelerator(e);
      if (accel) finish(accel);
      else setRejected(`${e.key === " " ? "Space" : e.key} can't be used here`);
    };
    const onUp = (e: KeyboardEvent) => setHeld(mods(e));
    const onDownOutside = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) stop();
    };
    window.addEventListener("keydown", onDown, true);
    window.addEventListener("keyup", onUp, true);
    window.addEventListener("mousedown", onDownOutside);
    return () => {
      live = false;
      unlisten();
      if (native) void stopKeyCapture();
      window.removeEventListener("keydown", onDown, true);
      window.removeEventListener("keyup", onUp, true);
      window.removeEventListener("mousedown", onDownOutside);
    };
  }, [recording]);

  return (
    <div ref={ref} className="relative flex flex-col items-end">
      <button
        type="button"
        disabled={disabled}
        aria-label={`${label}: ${value}. Click to change.`}
        onClick={() => {
          setRejected(null);
          setRecording((r) => !r);
        }}
        // Changeable keys sit in a framed button with a pencil; built-in keys
        // (Esc, Alt+Shift+G) are bare keycaps, so the difference reads at a glance.
        className={`group flex min-h-11 items-center gap-2.5 rounded-xl border py-1.5 pl-2 pr-2.5 transition focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-sv-accent disabled:cursor-not-allowed disabled:opacity-60 ${
          recording
            ? "border-sv-accent bg-sv-accent/10 ring-2 ring-sv-accent/25"
            : "border-sv-border bg-sv-bg/50 enabled:hover:border-sv-accent/70 enabled:hover:bg-sv-accent/5"
        }`}
      >
        {recording ? (
          held.length ? (
            <span className="inline-flex items-center gap-1.5">
              <Keycaps value={held.join("+")} />
              <span className="text-[12px] text-sv-muted">+ …</span>
            </span>
          ) : (
            <span className="px-2 text-[13px] font-medium text-sv-accent">Press the new keys…</span>
          )
        ) : (
          <Keycaps value={value} dim={disabled} />
        )}
        {!recording && <PencilIcon />}
      </button>
      {recording && (
        <div className="absolute right-0 top-full z-10 mt-1.5 w-max max-w-[280px] rounded-lg border border-sv-border bg-sv-surface-2 px-3 py-2 text-right text-[12px] text-sv-muted shadow-xl">
          {rejected ? <span className="text-sv-warn">{rejected}. </span> : null}
          Esc to cancel
          {suggestions && (
            <div className="mt-1.5 flex justify-end gap-1.5">
              {suggestions.map((k) => (
                <button
                  key={k}
                  type="button"
                  onClick={() => {
                    setRecording(false);
                    setHeld([]);
                    onPick(k);
                  }}
                  className="rounded-md border border-sv-border px-2 py-0.5 text-[12px] font-medium text-sv-text hover:border-sv-accent hover:text-sv-accent"
                >
                  {k}
                </button>
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
