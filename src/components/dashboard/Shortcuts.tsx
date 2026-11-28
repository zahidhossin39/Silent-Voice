// Every key Silent Voice listens for, in one place: the ones you can change
// (push-to-talk, paste last, read aloud) and the fixed ones (Esc, Alt+Shift+G
// and the suggestion-card keys), so nobody has to hunt through Settings.
import type { ReactNode } from "react";
import { Link } from "react-router-dom";
import Page from "../shared/Page";
import HotkeyRecorder, { KeyChips } from "../shared/HotkeyRecorder";
import { Info, Toggle } from "./settings/parts";
import { useSettingsStore } from "../../stores/settingsStore";
import { applyShortcut, useHotkeyStore } from "../../stores/hotkeyStore";

export default function Shortcuts() {
  const s = useSettingsStore((st) => st.settings);
  const set = useSettingsStore((st) => st.setSettings);
  const errors = useHotkeyStore();

  return (
    <Page
      title="Shortcuts"
      subtitle="Every key Silent Voice listens for. Click a key to change it."
    >
      <div className="max-w-3xl space-y-6">
        <Section title="Dictation">
          <Row
            label="Push-to-talk"
            hint="Hold anywhere, speak, then let go to paste."
            info="Works in every app. Pick a combination no other app uses; if it's taken, your current key keeps working."
          >
            <HotkeyRecorder
              value={s.hotkey}
              onChange={(v) => void applyShortcut("hotkey", v)}
              error={errors.hotkey}
            />
          </Row>
          <Row
            label="Hands-free recording"
            hint={
              <>
                Double-tap your push-to-talk key to keep recording without holding it. Tap once more to stop and paste.
              </>
            }
            aside={
              <div className="flex items-center gap-3">
                <span className="text-xs text-sv-muted">Double-tap</span>
                <KeyChips value={s.hotkey} />
                <Toggle
                  label="Hands-free recording"
                  checked={s.toggle_mode}
                  onChange={(v) => set({ toggle_mode: v })}
                />
              </div>
            }
          />
          <Row
            label="Cancel a dictation"
            hint="While recording: throws the audio away, nothing is pasted."
            aside={<Fixed keys="Esc" />}
          />
          <Row
            label="Paste last dictation again"
            hint="For when your words landed in the wrong place."
          >
            <HotkeyRecorder
              value={s.paste_last_hotkey}
              onChange={(v) => void applyShortcut("paste_last", v)}
              error={errors.paste_last}
              presets={[]}
            />
          </Row>
        </Section>

        <Section title="Read aloud">
          <Row
            label="Read selected text aloud"
            hint={
              s.active_tts_voice ? (
                "Select text in any app and press this. Press again to stop."
              ) : (
                <>
                  Needs a voice first.{" "}
                  <Link to="/models" className="text-sv-accent hover:underline">
                    Get one in Model Store
                  </Link>
                  .
                </>
              )
            }
            aside={
              <Toggle
                label="Read selected text aloud"
                checked={s.tts_enabled}
                onChange={(v) => set({ tts_enabled: v })}
              />
            }
          >
            {s.tts_enabled && (
              <HotkeyRecorder
                value={s.tts_hotkey}
                onChange={(v) => void applyShortcut("tts", v)}
                error={errors.tts}
                presets={[]}
              />
            )}
          </Row>
        </Section>

        <Section
          title="Spelling and grammar underlines"
          note={
            !s.inline_proofread && (
              <>
                Underlines are off.{" "}
                <Link to="/settings" className="text-sv-accent hover:underline">
                  Turn them on in Settings › Writing help
                </Link>
              </>
            )
          }
        >
          <Row
            label="Jump to the next mistake"
            hint="Opens the suggestion card on the next underline in the text box you're typing in."
            aside={<Fixed keys="Alt+Shift+G" />}
          />
          <Row label="In the suggestion card" hint="These work only while a card you opened from the keyboard is showing.">
            <ul className="grid gap-x-8 gap-y-2 text-[13px] text-sv-muted sm:grid-cols-2">
              <CardKey keys="1 – 3" what="Use that suggestion" />
              <CardKey keys="Enter" what="Use the first suggestion" />
              <CardKey keys="D" what="Dismiss the underline" />
              <CardKey keys="F" what="Fix all grammar issues" />
              <CardKey keys="Esc" what="Close the card" />
            </ul>
          </Row>
        </Section>
      </div>
    </Page>
  );
}

function Section({ title, note, children }: { title: string; note?: ReactNode; children: ReactNode }) {
  return (
    <section>
      <div className="mb-2 flex flex-wrap items-baseline justify-between gap-2 px-1">
        <h2 className="text-sm font-semibold text-sv-text">{title}</h2>
        {note && <p className="text-xs text-sv-muted">{note}</p>}
      </div>
      <div className="divide-y divide-sv-border/70 rounded-xl border border-sv-border bg-sv-surface">
        {children}
      </div>
    </section>
  );
}

// Label and hint on the left, a compact control on the right (`aside`), and an
// optional full-width control underneath (`children`).
function Row({
  label,
  hint,
  info,
  aside,
  children,
}: {
  label: string;
  hint?: ReactNode;
  info?: string;
  aside?: ReactNode;
  children?: ReactNode;
}) {
  return (
    <div className="px-5 py-4">
      <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-2">
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-1.5">
            <span className="text-[13.5px] font-medium text-sv-text">{label}</span>
            {info && <Info text={info} label={label} />}
          </div>
          {hint && <p className="mt-0.5 text-xs leading-relaxed text-sv-muted">{hint}</p>}
        </div>
        {aside && <div className="shrink-0">{aside}</div>}
      </div>
      {children && <div className="mt-3">{children}</div>}
    </div>
  );
}

function Fixed({ keys }: { keys: string }) {
  return (
    <div className="flex items-center gap-2">
      <KeyChips value={keys} />
      <span className="text-[11px] text-sv-muted">fixed</span>
    </div>
  );
}

function CardKey({ keys, what }: { keys: string; what: string }) {
  return (
    <li className="flex items-center gap-2.5">
      <kbd className="min-w-[44px] rounded-md border border-sv-border bg-sv-surface-2 px-2 py-0.5 text-center text-xs font-medium text-sv-text shadow-sm">
        {keys}
      </kbd>
      <span>{what}</span>
    </li>
  );
}
