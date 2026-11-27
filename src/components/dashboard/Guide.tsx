import Page from "../shared/Page";
import { useSettingsStore } from "../../stores/settingsStore";

export default function Guide() {
  const hotkey = useSettingsStore((s) => s.settings.hotkey);

  return (
    <Page
      title="How to use Silent Voice"
      subtitle="Master local-first dictation in minutes."
    >
      <div className="max-w-[1180px] w-full pb-16 animate-in fade-in duration-500">
        
        {/* HERO SECTION / QUICK START */}
        <section className="mb-20">
          <div className="rounded-2xl border border-sv-border bg-sv-surface p-8 md:p-12">
            <h2 className="mb-10 text-2xl font-bold text-sv-text">Quick Start</h2>
            <div className="flex flex-col md:flex-row items-center justify-between gap-12">
              <div className="flex-1 space-y-8">
                <Step n={1} title="Click any input">
                  Focus on any text field (chat, code, email).
                </Step>
                <Step n={2} title={<>Hold <Kbd>{hotkey}</Kbd> and speak</>}>
                  The pill turns orange. Speak naturally.
                </Step>
                <Step n={3} title="Release to paste">
                  Your words are instantly typed at the cursor.
                </Step>
              </div>
              <div className="w-full md:w-auto flex justify-center">
                <HeroVisual />
              </div>
            </div>
          </div>
        </section>

        {/* CORE FEATURES */}
        <div className="flex flex-col gap-16">
          <section>
            <SectionTitle title="Hands-free dictation" accent="var(--color-sv-sec-dictation)" icon={<MicrophoneIcon />} />
            <div className="flex flex-col md:flex-row md:items-start gap-8">
              <div className="flex-1">
                <p className="text-base text-sv-muted max-w-[65ch] mb-8 leading-relaxed">
                  Tap <Kbd>{hotkey}</Kbd> <strong className="text-sv-text font-medium">twice quickly</strong> to lock recording on. Let go of the keyboard and speak freely. Press once more to stop and paste.
                </p>
                <p className="text-sm text-sv-muted max-w-[65ch] leading-relaxed">
                  Recording can also be started and stopped from the <strong className="text-sv-text font-medium">tray icon</strong> menu, without using the keyboard at all.
                </p>
              </div>
              <div className="w-full md:max-w-[420px]">
                <div className="p-4 rounded-2xl bg-sv-surface-2/30 w-fit flex items-center justify-center">
                  <KeyboardDoubleTapVisual hotkey={hotkey} />
                </div>
              </div>
            </div>
          </section>

          <hr className="border-sv-border/50" />

          <section>
            <SectionTitle title="AI rewrite modes" accent="var(--color-sv-sec-replace)" icon={<BrainIcon />} />
            <div className="flex flex-col md:flex-row md:items-start gap-8">
              <div className="flex-1">
                <p className="text-base text-sv-muted max-w-[65ch] mb-8 leading-relaxed">
                  In the <strong className="text-sv-text font-medium">Writing styles</strong> tab, have AI instantly format your speech. Turn raw thoughts into formal emails, bullet points, or clean code comments.
                </p>
                <p className="text-sm text-sv-muted max-w-[65ch] leading-relaxed">
                  When an AI rewrite fails for any reason, the <strong className="text-sv-text font-medium">raw transcription is pasted instead</strong> — you never lose your words.
                </p>
              </div>
              <div className="w-full md:max-w-[420px]">
                <div className="p-4 rounded-2xl bg-sv-surface-2/30 w-fit flex items-center justify-center">
                  <AIModeVisual />
                </div>
              </div>
            </div>
          </section>

          <hr className="border-sv-border/50" />

          <section>
            <SectionTitle title="Proofread as you type" accent="var(--color-sv-sec-vocab)" icon={<BookIcon />} />
            <div className="flex flex-col md:flex-row md:items-start gap-8">
              <div className="flex-1">
                <p className="text-base text-sv-muted max-w-[65ch] mb-8 leading-relaxed">
                  Silent Voice underlines spelling errors in <span className="border-b-2 border-red-500 pb-0.5 font-medium text-sv-text">red</span> and grammar issues in <span className="border-b-2 border-blue-500 pb-0.5 font-medium text-sv-text">blue</span> as you type in almost any app's text field (English only). With "Suggest clearer wording" on, wordy phrases get a <span className="border-b-2 border-violet-500 pb-0.5 font-medium text-sv-text">purple</span> underline with a shorter version.
                </p>
                <div className="max-w-[65ch] space-y-4 text-sm text-sv-muted leading-relaxed">
                  <p>Hover over an underline for about a quarter second to see what's wrong along with up to 3 smart suggestions. Click a suggestion to replace the word instantly. Your clipboard and the app's undo history remain completely untouched.</p>
                  <div className="pt-2 space-y-2.5">
                    <p className="text-xs text-sv-muted flex items-center gap-2">
                      <span className="shrink-0 text-sv-muted"><CogIcon /></span>
                      <span>Can be turned off in <strong className="text-sv-text font-medium">Settings → Grammar → 'Proofread as you type'</strong>.</span>
                    </p>
                    <p className="text-xs text-sv-muted flex items-center gap-2">
                      <span className="shrink-0 text-sv-muted"><BookIcon /></span>
                      <span>Words added to your <strong className="text-sv-text font-medium">Custom vocabulary</strong> are never flagged.</span>
                    </p>
                  </div>
                </div>
              </div>
              <div className="w-full md:max-w-[420px]">
                <div className="w-fit flex items-center justify-center">
                  <ProofreadingVisual />
                </div>
              </div>
            </div>
          </section>

          <hr className="border-sv-border/50" />

          <section>
            <SectionTitle title="Choosing a model" accent="var(--color-sv-sec-perf)" icon={<GaugeIcon />} />
            <div className="flex flex-col md:flex-row md:items-start gap-8">
              <div className="flex-1">
                <p className="text-base text-sv-muted max-w-[65ch] mb-8 leading-relaxed">
                  Without a dedicated GPU, <strong className="text-sv-text font-medium">smaller is faster</strong>. Models, voices, history and logs all live under <code className="rounded bg-sv-surface-2 px-1.5 py-0.5 text-xs text-sv-accent">%APPDATA%\SilentVoice\</code> — nothing is uploaded anywhere by default.
                </p>
                <ul className="space-y-3 text-sm max-w-[65ch]">
                  <FitRow title="Runs well on this PC" text="Pick from here first." />
                  <FitRow title="Runs, but may be slow" text="Works, with a longer wait each time." />
                  <FitRow title="Too heavy for this PC" text="Model Store asks before downloading these." />
                </ul>
              </div>
              <div className="w-full md:max-w-[420px]">
                <div className="p-4 rounded-2xl bg-sv-surface-2/30 w-fit flex items-center justify-center">
                  <ModelScaleVisual />
                </div>
              </div>
            </div>
          </section>

          <hr className="border-sv-border/50" />

          <section>
            <SectionTitle title="The floating pill" accent="var(--color-sv-sec-system)" icon={<AppIcon />} />
            <div className="flex flex-col md:flex-row md:items-start gap-8">
              <div className="flex-1">
                <p className="text-base text-sv-muted max-w-[65ch] leading-relaxed">
                  Your always-on-top companion. Drag to move, right-click for options.
                </p>
              </div>
              <div className="w-full md:max-w-[420px]">
                <div className="flex flex-col gap-4 w-full max-w-[320px]">
                  <PillRow label="Idle — waiting" active={false}>
                    <span className="h-[2px] w-4 rounded-full bg-sv-muted" />
                  </PillRow>
                  <PillRow label="Recording" active={true}>
                    <MiniBars className="bg-sv-accent" />
                  </PillRow>
                  <PillRow label="Processing" active={true}>
                    <MiniBars className="bg-sv-muted" />
                  </PillRow>
                </div>
              </div>
            </div>
          </section>
        </div>

        {/* POWER FEATURES & TROUBLESHOOTING */}
        <div className="mt-24 space-y-20 pt-16 border-t border-sv-border/50">
          <section>
            <h3 className="text-lg font-semibold text-sv-text mb-8">Power Features (Settings)</h3>
            <div className="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-4">
              <FeatureItem title="Custom vocabulary" icon={<BookIcon />}>
                Teach the model names and jargon ("n8n", "Kubernetes") so it never misspells them.
              </FeatureItem>
              <FeatureItem title="Text replacements" icon={<ReplaceIcon />}>
                Say a short trigger to paste full text. E.g. "my email" → you@example.com.
              </FeatureItem>
              <FeatureItem title="Per-app profiles" icon={<AppIcon />}>
                Auto-switch AI modes based on the active window. Formal in Outlook, Raw in VS Code.
              </FeatureItem>
              <FeatureItem title="Smart Numbers" icon={<NumberIcon />}>
                Spoken numbers turn into digits: "twenty five" → 25, "twenty twenty six" → 2026.
              </FeatureItem>
              <FeatureItem title="Corrections that teach" icon={<BrainIcon />}>
                Fix mistakes in the History tab. New words are added to your vocabulary automatically.
              </FeatureItem>
              <FeatureItem title="Input sensitivity" icon={<SliderIcon />}>
                Adjust the slider to filter out background noise (wind, keyboard clicks, fans).
              </FeatureItem>
              <FeatureItem title="Read aloud" icon={<SpeakerIcon />}>
                Select text in any app and press the read-aloud hotkey to hear it spoken. Voices live in Model Store → Text-to-Speech.
              </FeatureItem>
            </div>
          </section>

          <section>
            <h3 className="text-lg font-semibold text-sv-text mb-8">Troubleshooting</h3>
            <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
              <TroubleItem q="Nothing gets pasted?">
                Check that your model finished downloading and the correct microphone is selected in Settings.
              </TroubleItem>
              <TroubleItem q="Dashboard closed?">
                The app keeps running in the tray. Click the tray icon (near the clock) to bring it back.
              </TroubleItem>
              <TroubleItem q="Cloud STT errors?">
                Use "Test connection" in Cloud providers. If cloud fails mid-dictation, it falls back to your local model.
              </TroubleItem>
              <TroubleItem q="Something else broke?">
                Errors are logged to <code className="rounded bg-sv-surface-2 px-1.5 py-0.5 text-xs text-sv-accent">%APPDATA%\SilentVoice\logs</code>.
              </TroubleItem>
            </div>
          </section>
        </div>
        
      </div>
    </Page>
  );
}

/* ── UI Components ─────────────────────────────────────────── */

function SectionTitle({ title, accent, icon }: { title: string; accent: string; icon: React.ReactNode }) {
  return (
    <div className="flex items-center gap-3 mb-6">
      <span
        className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg"
        style={{ backgroundColor: `color-mix(in srgb, ${accent} 20%, transparent)`, color: accent }}
      >
        {icon}
      </span>
      <h3 className="text-xl font-semibold text-sv-text">{title}</h3>
    </div>
  );
}

function Step({ n, title, children }: { n: number; title: React.ReactNode; children: React.ReactNode }) {
  return (
    <div className="flex gap-4 items-start">
      <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-full bg-sv-accent/10 text-sm font-bold text-sv-accent ring-1 ring-sv-accent/30">
        {n}
      </div>
      <div>
        <div className="text-sm font-semibold text-sv-text">{title}</div>
        <div className="mt-1 text-sm text-sv-muted leading-relaxed">{children}</div>
      </div>
    </div>
  );
}

function Kbd({ children }: { children: React.ReactNode }) {
  return (
    <kbd className="rounded-md border border-sv-border border-b-[3px] bg-sv-surface-2 px-2 py-0.5 text-xs font-mono font-bold text-sv-text mx-1">
      {children}
    </kbd>
  );
}

function PillRow({ label, active, children }: { label: string; active: boolean; children: React.ReactNode }) {
  return (
    <div className={`flex items-center justify-between p-3.5 rounded-xl border transition-colors ${active ? 'border-sv-accent/20 bg-sv-accent/5' : 'border-sv-border/50 bg-sv-surface-2/30'}`}>
      <span className="text-sm font-medium text-sv-text">{label}</span>
      <div className="flex h-7 w-20 items-center justify-center gap-1 rounded-full bg-[#0e1116] shadow-inner">
        {children}
      </div>
    </div>
  );
}

// Model Store groups models under these headings (no coloured dots).
function FitRow({ title, text }: { title: string; text: string }) {
  return (
    <li className="flex flex-wrap items-baseline justify-between gap-x-4 gap-y-0.5 rounded-lg border border-sv-border/30 bg-sv-surface-2/30 p-2.5">
      <span className="text-sm font-medium text-sv-text">{title}</span>
      <span className="text-xs text-sv-muted">{text}</span>
    </li>
  );
}

function MiniBars({ className }: { className: string }) {
  const heights = [6, 10, 13, 9, 5];
  return (
    <div className="flex items-center gap-[2px]">
      {heights.map((h, i) => (
        <span
          key={i}
          className={`w-[2px] rounded-full ${className}`}
          style={{ height: `${h}px` }}
        />
      ))}
    </div>
  );
}

function FeatureItem({ title, icon, children }: { title: string; icon: React.ReactNode; children: React.ReactNode }) {
  return (
    <div className="flex gap-4 p-4 rounded-xl border border-transparent hover:border-sv-border/50 hover:bg-sv-surface-2/30 transition-all cursor-default">
      <div className="mt-1 shrink-0 text-sv-accent/90 flex h-9 w-9 items-center justify-center rounded-lg bg-sv-accent/10 ring-1 ring-sv-accent/20">
        {icon}
      </div>
      <div>
        <h4 className="text-sm font-semibold text-sv-text mb-1.5">{title}</h4>
        <p className="text-xs text-sv-muted leading-relaxed">{children}</p>
      </div>
    </div>
  );
}

function TroubleItem({ q, children }: { q: string; children: React.ReactNode }) {
  return (
    <div className="p-5 rounded-xl border border-sv-border/50 bg-sv-surface-2/20">
      <h4 className="text-sm font-semibold text-sv-text mb-2 flex items-center gap-2">
        <span className="text-sv-warn font-bold">?</span> {q}
      </h4>
      <p className="text-xs text-sv-muted leading-relaxed">{children}</p>
    </div>
  );
}

/* ── SVG Visualizations ────────────────────────────────────── */

function HeroVisual() {
  return (
    <svg width="240" height="160" viewBox="0 0 240 160" fill="none" xmlns="http://www.w3.org/2000/svg" className="drop-shadow-2xl">
      {/* Background Window */}
      <rect x="20" y="20" width="200" height="120" rx="8" fill="#131722" stroke="#262c3d" strokeWidth="2"/>
      <rect x="20" y="20" width="200" height="24" rx="8" fill="#1b2030" stroke="#262c3d" strokeWidth="1" />
      <circle cx="36" cy="32" r="4" fill="#ef4444" />
      <circle cx="52" cy="32" r="4" fill="#eab308" />
      <circle cx="68" cy="32" r="4" fill="#22c55e" />
      
      {/* Editor Content */}
      <rect x="40" y="64" width="80" height="6" rx="3" fill="#262c3d" />
      <rect x="40" y="84" width="120" height="6" rx="3" fill="#262c3d" />
      <rect x="40" y="104" width="140" height="6" rx="3" fill="#f97316" fillOpacity="0.8" />
      
      {/* Voice Wave */}
      <path d="M170 84 Q 185 64 200 84 T 230 84" stroke="#f97316" strokeWidth="3" strokeLinecap="round" fill="none" className="animate-[pulse_1.5s_ease-in-out_infinite]" />
      
      {/* Cursor */}
      <rect x="185" y="102" width="2" height="10" fill="#f97316" className="animate-[pulse_1s_ease-in-out_infinite]" />
    </svg>
  );
}

function KeyboardDoubleTapVisual({ hotkey }: { hotkey: string }) {
  return (
    <div className="relative flex items-center justify-center h-24">
       <svg width="120" height="80" viewBox="0 0 120 80" fill="none" xmlns="http://www.w3.org/2000/svg">
         {/* Key */}
         <rect x="30" y="20" width="60" height="40" rx="6" fill="#1b2030" stroke="#262c3d" strokeWidth="3"/>
         <rect x="30" y="50" width="60" height="10" rx="2" fill="#0b0e14" opacity="0.5"/>
         <text x="60" y="45" fill="#e6e9f0" fontSize="14" fontWeight="bold" fontFamily="monospace" textAnchor="middle">{hotkey}</text>
         
         {/* Tap Indicators */}
         <circle cx="60" cy="40" r="25" stroke="#f97316" strokeWidth="2" strokeDasharray="4 4" fill="none" className="animate-[ping_1.5s_ease-in-out_infinite]" />
         <circle cx="60" cy="40" r="15" stroke="#f97316" strokeWidth="2" fill="none" className="animate-[ping_1.5s_ease-in-out_infinite_0.3s]" />
       </svg>
    </div>
  );
}

function AIModeVisual() {
  return (
    <svg width="200" height="100" viewBox="0 0 200 100" fill="none" xmlns="http://www.w3.org/2000/svg">
      {/* Raw Bubble */}
      <rect x="10" y="20" width="70" height="40" rx="8" fill="#1b2030" stroke="#262c3d" strokeWidth="2" />
      <path d="M20 35 H60 M20 45 H45" stroke="#5c6473" strokeWidth="3" strokeLinecap="round" />
      
      {/* Arrow / AI Process */}
      <path d="M90 40 L110 40 M105 35 L112 40 L105 45" stroke="#f97316" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" />
      <circle cx="100" cy="40" r="16" fill="#f97316" fillOpacity="0.15" className="animate-[pulse_2s_ease-in-out_infinite]" />
      
      {/* Polished Bubble */}
      <rect x="120" y="20" width="70" height="40" rx="8" fill="#f97316" fillOpacity="0.05" stroke="#f97316" strokeWidth="2" strokeOpacity="0.8" />
      <path d="M130 35 H170 M130 45 H160" stroke="#f97316" strokeWidth="3" strokeLinecap="round" />
      
      <text x="45" y="78" fill="#8b93a7" fontSize="10" textAnchor="middle" fontWeight="500">Raw Speech</text>
      <text x="155" y="78" fill="#f97316" fontSize="10" textAnchor="middle" fontWeight="500">Polished Text</text>
    </svg>
  );
}

function ModelScaleVisual() {
  return (
    <svg width="200" height="100" viewBox="0 0 200 100" fill="none" xmlns="http://www.w3.org/2000/svg">
      <path d="M20 80 L180 80" stroke="#262c3d" strokeWidth="2" strokeLinecap="round" />
      <path d="M20 80 L20 20" stroke="#262c3d" strokeWidth="2" strokeLinecap="round" />
      
      {/* Bars */}
      <rect x="40" y="60" width="30" height="20" rx="4" fill="#22c55e" />
      <rect x="90" y="40" width="30" height="40" rx="4" fill="#eab308" />
      <rect x="140" y="20" width="30" height="60" rx="4" fill="#ef4444" />
      
      {/* Labels */}
      <text x="55" y="95" fill="#8b93a7" fontSize="10" textAnchor="middle" fontWeight="500">Tiny</text>
      <text x="105" y="95" fill="#8b93a7" fontSize="10" textAnchor="middle" fontWeight="500">Base</text>
      <text x="155" y="95" fill="#8b93a7" fontSize="10" textAnchor="middle" fontWeight="500">Large</text>
      
      {/* Speed Line */}
      <path d="M55 50 L105 30 L155 10" stroke="#f97316" strokeWidth="2" strokeLinecap="round" strokeDasharray="4 4" className="animate-[pulse_2s_ease-in-out_infinite]" />
      <circle cx="55" cy="50" r="4" fill="#f97316" />
      <circle cx="105" cy="30" r="4" fill="#f97316" />
      <circle cx="155" cy="10" r="4" fill="#f97316" />
    </svg>
  );
}

function ProofreadingVisual() {
  return (
    <div className="relative w-full max-w-[320px] rounded-2xl border border-sv-border p-4">
      <div className="flex items-center justify-between border-b border-sv-border/30 pb-3 mb-4">
        <div className="flex items-center gap-1.5">
          <span className="h-2.5 w-2.5 rounded-full bg-sv-accent animate-pulse" />
          <span className="text-xs font-semibold text-sv-text">Active App Input</span>
        </div>
        <span className="text-[10px] text-sv-muted font-mono bg-sv-surface-2 px-2 py-0.5 rounded border border-sv-border/50">English only</span>
      </div>
      
      <div className="space-y-4">
        <p className="text-sm text-sv-text leading-relaxed font-normal">
          Silent Voice <span className="border-b-2 border-blue-500 pb-0.5 cursor-help">detect</span> spelling <span className="border-b-2 border-red-500 pb-0.5 cursor-help">erors</span> as you type.
        </p>

        {/* Hover Suggestion Box Mockup */}
        <div className="rounded-xl border border-sv-border bg-sv-surface p-3 max-w-[260px] mx-auto animate-in fade-in slide-in-from-top-2 duration-300">
          <div className="flex items-center justify-between mb-2">
            <span className="text-[10px] font-bold text-sv-bad uppercase tracking-wider">Spelling Issue</span>
            <span className="text-[9px] text-sv-muted">Hovered (0.25s)</span>
          </div>
          <p className="text-xs text-sv-text mb-2.5 font-medium">Did you mean <span className="text-sv-accent font-semibold">errors</span>?</p>
          <div className="flex flex-wrap gap-1.5">
            <button className="text-[11px] font-semibold text-sv-accent bg-sv-accent/10 border border-sv-accent/20 px-2.5 py-1 rounded-lg hover:bg-sv-accent/20 transition-colors cursor-pointer">
              errors
            </button>
            <button className="text-[11px] text-sv-text bg-sv-surface-2 border border-sv-border px-2.5 py-1 rounded-lg hover:bg-sv-surface-2/80 transition-colors cursor-pointer">
              error
            </button>
            <button className="text-[11px] text-sv-text bg-sv-surface-2 border border-sv-border px-2.5 py-1 rounded-lg hover:bg-sv-surface-2/80 transition-colors cursor-pointer">
              eras
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}

/* ── Icons ─────────────────────────────────────────────────── */
function BookIcon() {
  return <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round" strokeLinejoin="round"><path d="M2 3h6a4 4 0 0 1 4 4v14a3 3 0 0 0-3-3H2z"/><path d="M22 3h-6a4 4 0 0 0-4 4v14a3 3 0 0 1 3-3h7z"/></svg>;
}
function ReplaceIcon() {
  return <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round" strokeLinejoin="round"><path d="m16 3 4 4-4 4"/><path d="M20 7H4"/><path d="m8 21-4-4 4-4"/><path d="M4 17h16"/></svg>;
}
function AppIcon() {
  return <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round" strokeLinejoin="round"><rect x="2" y="4" width="20" height="16" rx="2"/><path d="M10 4v4"/><path d="M2 8h20"/><path d="M6 4v4"/></svg>;
}
function NumberIcon() {
  return <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round" strokeLinejoin="round"><line x1="4" x2="20" y1="9" y2="9"/><line x1="4" x2="20" y1="15" y2="15"/><line x1="10" x2="8" y1="3" y2="21"/><line x1="16" x2="14" y1="3" y2="21"/></svg>;
}
function BrainIcon() {
  return <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round" strokeLinejoin="round"><path d="M21.42 10.922a2 2 0 0 0-.019-3.838L12.83 4.3a2 2 0 0 0-1.66 0L2.6 7.08a2 2 0 0 0 0 3.832l8.57 2.776a2 2 0 0 0 1.66 0z"/><path d="M22 10v6"/><path d="M6 12.5V16a6 3 0 0 0 12 0v-3.5"/></svg>;
}
function SliderIcon() {
  return <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round" strokeLinejoin="round"><line x1="21" x2="14" y1="4" y2="4"/><line x1="10" x2="3" y1="4" y2="4"/><line x1="21" x2="12" y1="12" y2="12"/><line x1="8" x2="3" y1="12" y2="12"/><line x1="21" x2="16" y1="20" y2="20"/><line x1="12" x2="3" y1="20" y2="20"/><line x1="14" x2="14" y1="2" y2="6"/><line x1="8" x2="8" y1="10" y2="14"/><line x1="16" x2="16" y1="18" y2="22"/></svg>;
}
function SpeakerIcon() {
  return <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round" strokeLinejoin="round"><path d="M11 5 6 9H3v6h3l5 4z"/><path d="M15.5 8.5a5 5 0 0 1 0 7"/></svg>;
}
function MicrophoneIcon() {
  return <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round" strokeLinejoin="round"><path d="M12 1a3 3 0 0 0-3 3v8a3 3 0 0 0 6 0V4a3 3 0 0 0-3-3z" /><path d="M19 10v2a7 7 0 0 1-14 0v-2M12 19v4M8 23h8" /></svg>;
}
function GaugeIcon() {
  return <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round" strokeLinejoin="round"><polygon points="13 2 3 14 12 14 11 22 21 10 12 10 13 2" /></svg>;
}
function CogIcon() {
  return <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round" strokeLinejoin="round"><circle cx="12" cy="12" r="3" /><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 0 1 0 2.83 2 2 0 0 1-2.83 0l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-2 2 2 2 0 0 1-2-2v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 0 1-2.83 0 2 2 0 0 1 0-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1-2-2 2 2 0 0 1 2-2h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 0 1 0-2.83 2 2 0 0 1 2.83 0l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 2-2 2 2 0 0 1 2 2v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 0 1 2.83 0 2 2 0 0 1 0 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 2 2 2 2 0 0 1-2 2h-.09a1.65 1.65 0 0 0-1.51 1z" /></svg>;
}
