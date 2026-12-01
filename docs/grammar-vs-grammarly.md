# Inline grammar vs Grammarly: gap report

Branch `experiment-grammar`, 2026-11-27. Sources: our code (`system/inline_check.rs`,
`system/squiggle.rs`, `proofread.rs`, `gector.rs`, `coedit.rs`) and the Grammarly
reverse-engineering notes in `D:\Vibe-coding\REA AppS\Grammarly\docs` (01, 03, 04, 05,
08, 09, 10).

**Short version.** Our checks are good enough. The slowness comes from the plumbing
around them: we poll, re-read everything from the target app every 60 ms, and run the
lint on the same thread that draws the underlines. Grammarly reacts to events, reads
only what changed, never blocks the drawing on a check, and keeps old underlines
alive (moved to their new place) while a new check runs. Fix the plumbing first
(steps 1-6), then add the missing features (steps 7-9).

No timings are logged today. The speed claims below come from reading the code, not
from measurements. Step 0 adds the measurements.

---

## 1. How the two compare

| Area | Silent Voice | Grammarly |
|---|---|---|
| Change detection | Polls every 60 ms (active) or 250 ms (`inline_check.rs:47-52`) | UIA/WinEvent events per field, one state machine per field |
| Reading text | `GetText(6000)` on every poll, even if nothing changed (`:543`) | Reads on change. Sends only the edit (a delta) |
| Checking | Harper + GECToR, **synchronous on the watcher thread** (`:580`) | Server side. Async. The client never waits for it |
| While a check runs | Underline positions stop updating | Old underlines are shifted through the edit ("rebasing") and stay correct |
| Underline positions | Re-read for **every issue on every poll**: about 6 cross-process COM calls each (`range_for` `:802`, `issue_rects` `:849`) | Viewport only, cached, redraws only the tail after the edit, cancellable |
| Browser text | Turns on the system-wide screen-reader flag (`:79`, `:271`), so every Chromium app builds an accessibility tree | Wakes accessibility in one Chrome window only (WM_GETOBJECT "honeypot") |
| Slow apps | No limit on a hung UIA call | UIA timeout circuit breaker per app |
| Overlay | One click-through layered window for all strips (this report first said up to 64; that was wrong); hover by polling the cursor every 30 ms (`squiggle.rs`) | One click-through window; raw-mouse hit test throttled to 50 ms |
| Applying a fix | Select, wait 40 ms, type **one char at a time with 8 ms gaps** (`:727-743`) | Smallest diff, selection retried and confirmed, one atomic `SendInput`, clipboard for > 40 chars |
| Per-app quirks | A hard-coded ignore list (`inline_types.rs:51`) | 580-rule JSON rulebook, 45-check focus validator |
| Suggestion types | Spelling, grammar, repetition, filler, GECToR context fixes | Plus clarity, conciseness, tone, full-sentence rewrites, categories |
| Languages | English only (Harper) | Several English variants, plus others |

---

## 2. Why ours feels slow (biggest cost first)

1. **Lint blocks the drawing.** `proofread::check` runs on the watcher thread
   (`inline_check.rs:580`). A new sentence sends GECToR through a full pass on **one
   thread** (`gector.rs:78`). Until it returns, no positions are re-read, so the
   underlines lag behind typing and scrolling. There is no debounce and no cancel, so
   fast typing queues one stale lint after another.
2. **Every poll re-reads every underline.** While the field is active, every 60 ms
   each issue costs Clone, MoveEndpointByRange, 2x MoveEndpointByUnit, GetText and
   GetBoundingRectangles, all cross-process. 20 issues = about 120 COM calls per tick,
   or about 2,000 per second, even when nothing moved. `MoveEndpointByUnit(Character, n)`
   walks n characters from the start of the range, so issues near the end of a long
   field cost the most.
3. **Every poll re-reads the text and the app.** `GetText(6000)`, `process_name(pid)`
   (`:492`, opens the process each time), `resolve_text_element` and the editability
   check all run 16 times a second while you type.
4. **System-wide screen-reader flag.** It makes Chrome, Edge, Slack, Discord, VS Code
   and every other Chromium app build full accessibility trees. That slows the whole
   PC, and their UIA answers get slower too.
5. **Old issues are thrown away instead of shifted.** After a big edit (more than 8
   characters) the overlay is wiped (`:576`) and redrawn only when the new lint
   finishes. Grammarly moves existing underlines through the edit at once.
6. **Fixes are typed slowly.** A 30-character fix takes about 40 + 30 x 8 = 280 ms of
   visible typing, and your own keystrokes can mix into it.
7. **The overlay is heavy.** Up to 64 separate windows, each moved and repainted on
   its own, plus a 30 ms cursor-polling loop whenever underlines are on screen.

What is already good, and stays: the GECToR per-sentence cache, the cached Harper
linter, the scroll-settle logic, the frame-discard check (anchor), the editability
gate, the CRLF `range_for` check, and the panic-safe threads.

---

## 3. Features we are missing

| Feature | Grammarly | Us | Notes |
|---|---|---|---|
| Sentence rewrites (clarity, conciseness) | Yes, shown as a "super underline" on the whole sentence | CoEdIT exists but runs only on dictation (`hotkey.rs`) | Reuse CoEdIT inline. Turn its output into underlines with a word-level diff (ERRANT-style) |
| Tone and formality | Yes | No | Later. Needs a bigger model or a cloud provider |
| Categories and colours (Correctness / Clarity / Engagement) | Yes | All issues look the same | Cheap: tag each issue with its source |
| Suggestion card | Explanation, Accept, Dismiss, keyboard A / D | Popup with rows, mouse only | Add the keyboard and a one-line "why" |
| Keyboard navigation | Ctrl+Alt+Shift+G jumps between issues | None | |
| Rewrite bar (select text, then rewrite) | Ctrl+Shift+] | None (dictation modes do something similar) | Could reuse Modes and the LLM |
| Accept all | Yes | No | |
| Per-app rulebook | JSON, 580 rules, updated without a release | A hard-coded ignore list | Move to a JSON file with per-app overrides |
| Sensitive fields | Password, plus card, OTP and similar patterns | `IsPassword` + `secure_field.rs` | Add name/automation-id patterns |
| Chromium honeypot / IA2 | Yes | No | Fixes item 2.4 |
| DPI correction, rect merging | Yes | Partial | Mixed-DPI multi-monitor setups |
| More languages | Yes | English only | Harper is English-only. LanguageTool or an LLM would be needed |

**Not worth copying** (we are local-first): cloud checking, the OT/WebSocket protocol,
telemetry, server-driven UI, remote per-hook kill switches, DLP pseudonymization (only
needed when text leaves the PC).

**License reminder:** the GECToR and CoEdIT weights are non-commercial. That is fine
for a free app, but it blocks any paid version.

---

## 4. Step-by-step plan

Each step is small, can ship alone, and is checked in the dev app before the next one.

| # | Step | What changes | Done when |
|---|---|---|---|
| 0 | **Measure** | Log per-tick times: text read, lint, rect reads (count + ms), and keystroke-to-underline time | One log line per check, so later steps show real numbers |
| 1 | **Lint off the drawing thread** | A worker thread runs the lint with debounce (~150 ms) and a cancel token; the watcher keeps drawing | Underlines keep up with scrolling while GECToR runs |
| 2 | **Shift old issues instead of dropping them** | Diff old/new text, move issue offsets through the edit, drop only issues the edit touched | No blink or wipe on paste or big edits |
| 3 | **Cache positions** | Keep each issue's rects; re-read only when text changes, the field scrolls or moves, or the window moves. Re-read issues after the edit point only | Idle field = 0 COM calls per tick |
| 4 | **Events instead of polling** | UIA TextChanged / TextSelectionChanged + WinEvent LOCATIONCHANGE / scroll hooks; keep a slow poll as a safety net. Cache `process_name` per pid | CPU near zero when idle; reaction time no longer tied to 60 ms |
| 5 | **Per-window accessibility** | Replace the system screen-reader flag with the Chromium honeypot (WM_GETOBJECT on `Chrome_RenderWidgetHostHWND`) | Squiggles still work in Chrome/Edge/Slack with the global flag off |
| 6 | **Fast, safe fixes** | Smallest diff, confirm the selection with retries (0/25/50/100/200 ms), one atomic `SendInput`, clipboard for > 40 chars | Fixes land instantly and are never garbled by typing |
| 7 | **Single overlay + UIA timeouts** | One click-through layered window for all strips; per-app timeout circuit breaker; JSON per-app rulebook | One window instead of 64; a hung app cannot freeze checking |
| 8 | **Sentence rewrites** | CoEdIT (or the local LLM) on idle sentences, diffed into word-level issues plus a sentence underline; categories and colours | Clarity suggestions appear inline, with the category shown |
| 9 | **Card + keyboard** | Explanation line, Accept/Dismiss keys, jump-between-issues hotkey, accept all | Every action works without the mouse |

Later or optional: tone, more languages, rewrite bar, Mac/Linux parity for steps 1-3
(`inline_unix.rs` has the same polling design).

**Progress (2026-11-27).** Steps 0 and 1 are done, plus the issue-shifting half of
step 2 (needed so step 1 does not blink). First numbers, Notepad, debug build:

| What | Measured |
|---|---|
| Text read per poll | 7-11 ms (max 51 ms) |
| Underline position reads per poll | 6-10 reads, 7-14 ms (max 64 ms) |
| Harper per check | ~30 ms (380 ms cold) |
| GECToR per changed sentence | ~210 ms |
| Text change → underlines on screen | ~370 ms (100 ms of it is the debounce) |

So each 60 ms poll spends 15-25 ms in COM calls to the target app even in
Notepad: steps 3-4 are next in value. GECToR on one thread is the biggest
single cost per check.

**Steps 3 and 4 (2026-11-27).** Positions are cached per issue and checked
with one "anchor" read per poll (`RectCache` in `inline_check.rs`). An edit
drops only the positions after the edit point. A moved field or a moved
anchor drops them all. Change notices (WinEvents) from the focused app's
process wake the loop (`system/win_events.rs`). An app becomes "trusted" when
an edit arrives together with notices. Trusted apps get light polls (the
anchor check only) and a full read at least every second. The first edit
that arrives without a notice drops the trust. Same Notepad test, debug build:

| What | Before | After |
|---|---|---|
| Underline position reads per full poll | 6-10 reads, 7-14 ms | ~1 read, 0.5-0.7 ms |
| Idle field with underlines, 10 s | ~160 full polls | 20 full + 142 light polls |
| Editing at the start of the text | underlines hid ("scroll-move") | stay drawn |
| Harper-only change → on screen | — | 155 ms |

Not yet tested: Chromium/Electron apps (do they send notices?) and
scrolling. Both fall back to the old polling if notices don't arrive.

**Step 5 (2026-11-27).** The system-wide screen-reader flag is no longer set.
`system/chromium_a11y.rs` wakes accessibility in the foreground app only
(`WM_GETOBJECT` id 1 to its `Chrome_RenderWidgetHostHWND`), and the event
thread answers Chromium's `EVENT_SYSTEM_ALERT` probes. A fresh Edge with the
flag off was readable even before the wake (today's Chromium wakes on a UIA
query), so the wake is a safety net for WebView2 apps. If a Chromium field
still has no accessibility tree after 4 s, the old flag is turned on as a
fallback (logged), and it is reset only if Silent Voice set it.
WhatsApp (checked 2026-11-28): it is now a WinUI 3 app whose WebView2 is
visually hosted, so it has no render widget, only a `Chrome_WidgetWin_0`
window. The wake now pings those too, but WhatsApp still exposes no tree
from it. Before, the fallback never fired there, because "is this Chromium?"
was judged per window by render widgets. It is now remembered per process
and counts `Chrome_WidgetWin_*` windows. With that, the flag fallback turns
on after 4 s and WhatsApp gets underlines (confirmed by hand).

**Step 6 (2026-11-27).** A fix now changes only the characters that differ
(`smallest_edit` in `system/fix_input.rs`: "teh"→"the" retypes 2 chars,
"a"→"an" inserts 1). The selection is confirmed through UIA `GetSelection`
with retries at 0/25/50/100/200 ms, and nothing is typed if it never lands.
Text goes in as one `SendInput` batch, so real keystrokes can't interleave.
Over 40 chars it is pasted, keeping the clipboard. Only modifiers that are
really held get released (a stray Alt key-up can open a menu bar). The
ignored test `fixes_land_in_a_web_textarea` applies a retype, an insertion,
a 46-char paste and a deletion in a fresh Edge textarea; it passed in 4 of 4
runs once Edge's sign-in popup was avoided. Win32 EDIT, WinForms RichTextBox
and WPF TextBox expose no TextPattern, so the inline checker can't see them
at all. That gap existed before this step.

**Step 7 (2026-11-27).** The overlay was already one window (item 2.7 above
was wrong), so this step is the other two parts. UIA calls are capped at
1.5 s (`IUIAutomation2` connection and transaction timeouts, via
`CUIAutomation8`); Windows' default lets one hung app stall the watcher for
20 s. A circuit breaker (`SlowApps` in `inline_check.rs`) pauses checking in
an app whose full polls take over 500 ms three times in a row: 30 s, doubling
up to 5 min. The ignore list moved to `system/inline_rules.json` (compiled
in), and a user copy at `%APPDATA%\SilentVoice\inline-rules.json` is read
first, so it can add apps or force-check one the defaults skip
(`"action": "check"`). Notepad typing test after the change: checking works,
no false pauses.

Open: one lint in that test waited 8.4 s before starting (normally ~0.1 s),
and the lint for the text typed just before it never showed up in the log.
Nothing in step 7 touches the lint worker. Needs a look (maybe a GECToR run
that can't be cancelled mid-sentence while the CPU is busy).

**Step 8 (2026-11-27).** Issues carry a category: spelling (red), grammar
(blue), clarity (purple), in the Win32 overlay, the popup title ("Clearer
Wording") and the web overlay. A new setting, "Suggest clearer wording" (off
by default; needs the CoEdIT model), adds a second phase to the lint worker:
1.2 s after typing stops, CoEdIT rewrites each finished sentence that has no
error underline (`rewrites.rs`, max 8 per pass, cached). The rewrite is
diffed word by word and only the changed words are underlined, with the new
wording as the one suggestion, so the step-6 fix path applies it.

Instruction choice, measured on 4 sample sentences (debug build, 0.5-1.9 s
per sentence once loaded): "Make the sentence clear" fixed 1 of 3 wordy
sentences; "Make this more concise" only reordered; "Remove unnecessary
words" lowercased sentence starts; "Make the sentence simpler" fixed all 3
("due to the fact that" -> "because", "in my personal opinion" -> "in my
opinion"). Rewrites must be shorter than the original, which drops plain
paraphrases. Cold pass with model load: ~13 s for 4 sentences.

Not yet tested end to end in the running app (the PC was in use); the logic
is covered by unit tests and the live model tests
(`rewrites::tests::live_*`, ignored by default).

**Step 9 (2026-11-28, Windows only).** The card shows the issue's
explanation on up to two lines (wrapped, not cut at 40 chars). The footer
has "Add word", "Dismiss" and, when 2 or more issues on screen have a fix,
"Fix all N". Fix all takes the first suggestion of every grammar issue
(`inline_types::fixable`). Spelling is left out because its first
suggestion is a guess ("paypal" -> "papal"), and clarity rewrites because
they should be read one at a time and applies them from the end of the text
backwards, so earlier offsets stay valid; any that no longer match are
skipped and logged. **Alt+Shift+G** opens the card on the first issue in
reading order, and pressing it again moves to the next one. While that
keyboard card is open, 1-3 or Enter applies a suggestion, D dismisses, F
fixes all and Esc closes. Those keys are read by a low-level keyboard hook
that exists only while the card is open (and is removed after 20 s), so
normal typing is never captured. Not RegisterHotKey: other apps often own
Esc globally (here Wispr Flow did; registration fails with error 1409). A keyboard
card stays open when the mouse is elsewhere. If another app owns
Alt+Shift+G, the log says so. The Mac/web overlay has no card keys yet.
Checked in Notepad (2026-11-28): Enter, jump to next, Esc, and Fix all on 4
issues ("The cat sat on the mat. I received a letter today."). That test
found a real bug: fixes sent back to back garbled the text ("teh" ->
"tihe"), because SendInput only queues keys and the next fix moved the
selection before the app typed them. `apply_fix` now waits until the field
shows the new text (about 20 ms in Notepad, 500 ms cap), and Fix all stops
if a fix never shows up.

**Expected gain.** Steps 1-4 remove most of the per-tick work: about 2,000 COM
calls/s go to almost none when idle, and the lint stops blocking the drawing.
That is where "much faster" comes from. Step 0 will give the real before/after
numbers.
