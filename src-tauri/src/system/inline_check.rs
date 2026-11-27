// Inline proofreading watcher (Grammarly Phase 2): polls the focused UI
// element in ANY app via UI Automation, runs Harper on its text, and drives
// the squiggle overlay (system/squiggle.rs). Rects are re-read every cycle so
// squiggles follow scrolling, typing, and window moves.
//
// Design constraints learned from the standalone prototype (uia-probe/):
// - UIA client threads must be MTA (COINIT_MULTITHREADED).
// - Harper spans are CHAR indices; UIA moves by TextUnit_Character — these
//   align for the English text Harper supports.
// - GetBoundingRectangles returns only the VISIBLE rects (scrolled-away text
//   yields none), so clipping is free.

use super::squiggle::{OverlayAction, SquiggleInfo};
use crate::proofread;
use crate::AppState;
use enigo::{Direction::Release, Enigo, Key, Keyboard, Settings as EnigoSettings};
use std::collections::HashSet;
use std::sync::mpsc::{channel, Sender};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use super::lint_worker::{rebase_issues, LintResult, LintWorker};
use tauri::{AppHandle, Emitter, Manager};
use windows::core::{implement, Interface};
use windows::Win32::Foundation::{CloseHandle, HANDLE, RECT};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, SAFEARRAY,
};
use windows::Win32::System::Ole::{
    SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetUBound, SafeArrayUnaccessData,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTextPattern,
    IUIAutomationTextRange, IUIAutomationValuePattern, SupportedTextSelection_None,
    TextPatternRangeEndpoint_End, TextPatternRangeEndpoint_Start, TextUnit_Character,
    UIA_TextPatternId, UIA_ValuePatternId, TreeScope_Descendants, UIA_HasKeyboardFocusPropertyId,
    IUIAutomationFocusChangedEventHandler, IUIAutomationFocusChangedEventHandler_Impl,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId, SystemParametersInfoW, SPI_SETSCREENREADER,
    SPIF_SENDCHANGE,
};

const MAX_TEXT: i32 = 6000;
const POLL_MS: u64 = 250;
// While squiggles are on screen, poll fast so they track typing/scrolling and
// — importantly — so a full delete is NOTICED quickly and the underlines clear
// in sync with the text instead of trailing it. There is no reliable UIA event
// for scroll/window-move, so this path stays a poll on purpose.
const ACTIVE_POLL_MS: u64 = 60;
// Editable field focused but stable (no new errors): poll gently — still
// catches typing within ~800ms, far cheaper than 250ms forever.
const FIELD_IDLE_MS: u64 = 800;
const STABLE_AFTER_POLLS: u32 = 6;
// No editable field focused at all: sleep deep. A UIA focus-changed event
// (FocusHandler → Wake::Uia) wakes the loop the instant focus lands on a
// real field, so this long timeout is just a safety-net heartbeat.
const DEEP_IDLE_MS: u64 = 3000;
/// Wait this long after the last text change before linting, so a burst of
/// keystrokes costs one lint instead of one per poll.
const LINT_DEBOUNCE_MS: u64 = 100;
/// How often the per-poll timing summary is written while a field is active.
const STATS_EVERY: Duration = Duration::from_secs(10);

/// Per-poll cost of talking to the target app, summed over STATS_EVERY.
#[derive(Default)]
struct PollStats {
    polls: u32,
    read_us: u128,
    read_max_us: u128,
    rects_us: u128,
    rects_max_us: u128,
    rect_reads: u32,
}

impl PollStats {
    fn summary(&self, secs: u64) -> String {
        let n = self.polls.max(1) as u128;
        format!(
            "timing: {} polls in {}s; text read avg {:.1}ms max {:.1}ms; rect reads {:.1}/poll, avg {:.1}ms max {:.1}ms",
            self.polls,
            secs,
            (self.read_us / n) as f64 / 1000.0,
            self.read_max_us as f64 / 1000.0,
            self.rect_reads as f64 / n as f64,
            (self.rects_us / n) as f64 / 1000.0,
            self.rects_max_us as f64 / 1000.0,
        )
    }
}

// Watcher inbox: overlay actions (fix/dismiss/add-vocab) plus UIA focus
// events, unified onto one channel so the watcher blocks on a single inbox
// and wakes on real changes instead of blind timer polling.
enum Wake {
    Action(OverlayAction),
    Uia,
    Lint(LintResult),
}

pub fn start(app: AppHandle) {
    std::thread::spawn(move || watcher(app));
}

/// Undo the system-wide screen-reader flag we set to activate WebView2
/// accessibility (WhatsApp etc.), so other apps don't stay in accessibility
/// mode after Silent Voice exits.
pub fn reset_screen_reader() {
    unsafe {
        let _ = SystemParametersInfoW(SPI_SETSCREENREADER, 0, None, SPIF_SENDCHANGE);
    }
}

fn watcher(app: AppHandle) {
    unsafe {
        if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
            crate::logging::log_error("inline_check", "CoInitializeEx failed");
            return;
        }
        let automation: IUIAutomation =
            match CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) {
                Ok(a) => a,
                Err(e) => {
                    crate::logging::log_error("inline_check", &format!("UIA init failed: {e}"));
                    return;
                }
            };
        let (wake_tx, wake_rx) = channel::<Wake>();
        let handler: IUIAutomationFocusChangedEventHandler =
            FocusHandler { tx: Mutex::new(wake_tx.clone()) }.into();

        // The overlay speaks OverlayActions on its own channel; forward them
        // onto the unified wake channel so the watcher blocks on ONE inbox
        // that also carries UIA focus events.
        let (action_tx, action_rx) = channel::<OverlayAction>();
        let overlay_tx = super::squiggle::spawn(action_tx);
        {
            let wake_tx = wake_tx.clone();
            std::thread::spawn(move || {
                while let Ok(a) = action_rx.recv() {
                    if wake_tx.send(Wake::Action(a)).is_err() {
                        break;
                    }
                }
            });
        }
        let my_pid = GetCurrentProcessId();
        // Lints run here, off the watcher thread, so underline positions keep
        // updating while GECToR works. Results come back on the wake channel.
        let lint = {
            let wake_tx = wake_tx.clone();
            LintWorker::spawn(
                Duration::from_millis(LINT_DEBOUNCE_MS),
                |job, cancel| {
                    proofread::check_timed(
                        &job.text,
                        &job.vocabulary,
                        &job.disabled_rules,
                        &job.gector_sensitivity,
                        cancel,
                    )
                },
                move |r| {
                    let _ = wake_tx.send(Wake::Lint(r));
                },
            )
        };
        let mut stats = PollStats::default();
        let mut stats_since = Instant::now();
        // A lint result waiting to be timed onto the screen: (text changed at, log line).
        let mut pending_log: Option<(Instant, String)> = None;

        let mut dismissed_words = HashSet::<String>::new();
        let mut last_text = String::new();
        let mut last_chars: Vec<char> = Vec::new();
        let mut last_rules: Vec<String> = Vec::new();
        let mut last_sensitivity = String::new();
        let mut issues: Vec<proofread::ProofIssue> = Vec::new();
        // Event-driven pacing: a UIA focus event wakes the loop instantly, so
        // we can sleep deeply when no editable field is focused. stable_polls
        // backs off the rate once a focused field stops changing.
        let mut stable_polls: u32 = 0;
        let mut last_field_focused = false;
        let mut last_squiggles: Vec<SquiggleInfo> = Vec::new();
        let mut was_active = false;
        // ~3 polls at ACTIVE_POLL_MS = about 300ms of cover for a UIA hiccup.
        const LOST_GRACE_POLLS: u32 = 3;
        let mut lost_polls: u32 = 0;
        // How many consecutive still polls before underlines come back after a
        // scroll. 2 × 60ms ≈ 120ms — long enough to not flicker mid-flick,
        // short enough to feel immediate once the text stops.
        const SCROLL_SETTLE_POLLS: u32 = 2;
        let mut scroll_settle: u32 = 0;
        // poll_once already computes exactly why a cycle produced nothing; it
        // used to be discarded, which left "squiggles don't show up yet" with
        // no evidence to diagnose from. Logged on transition only — logging
        // every poll would write thousands of lines an hour.
        let mut last_reason = "";
        // The screen-reader flag + focus handler make every Chromium/Electron
        // app build accessibility trees (needed for WebView2 apps like
        // WhatsApp, but a system-wide CPU/memory cost) — so they're only
        // engaged while the user's toggle is actually ON.
        let mut a11y_engaged = false;
        // First real lint pays a cold-start (GECToR ONNX ~100MB + Harper dict).
        // Warm both once, off-thread, the moment proofreading engages so the
        // user's first dictation isn't the one that hitches.
        let mut warmed = false;
        loop {
            // scroll_settle keeps the fast cadence through the settle window so
            // underlines come back promptly once the view stops moving.
            let timeout = Duration::from_millis(if !last_squiggles.is_empty() || scroll_settle > 0 {
                ACTIVE_POLL_MS
            } else if last_field_focused {
                if stable_polls >= STABLE_AFTER_POLLS { FIELD_IDLE_MS } else { POLL_MS }
            } else {
                DEEP_IDLE_MS
            });

            let mut actions = Vec::new();
            let mut woke_on_event = false;
            let mut lint_results = Vec::new();
            match wake_rx.recv_timeout(timeout) {
                Ok(msg) => {
                    let mut take = |m| match m {
                        Wake::Action(a) => actions.push(a),
                        Wake::Uia => woke_on_event = true,
                        Wake::Lint(r) => lint_results.push(r),
                    };
                    take(msg);
                    while let Ok(m) = wake_rx.try_recv() {
                        take(m);
                    }
                }
                // wake_tx is held for the whole watcher lifetime, so this only
                // fires if every sender is dropped; sleep rather than spin.
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    std::thread::sleep(timeout);
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            }
            // A focus event means the target likely changed — poll fast again.
            if woke_on_event {
                stable_polls = 0;
            }
            // A lint result replaces the (rebased) issues only if it is for the
            // text we are looking at now; older ones were superseded.
            for r in lint_results {
                if lint.is_current(r.gen) && r.text == last_text {
                    issues = r.issues;
                    issues.extend(learned_issues(&r.text));
                    stable_polls = 0;
                    pending_log = Some((
                        r.submitted,
                        format!(
                            "lint: {} chars, {} issues, harper {}ms, gector {}ms, waited {}ms, ready {}ms",
                            last_chars.len(),
                            issues.len(),
                            r.timing.harper_ms,
                            r.timing.gector_ms,
                            r.waited_ms,
                            r.total_ms
                        ),
                    ));
                }
            }

            // Process any incoming overlay actions.
            let mut check_needed = false;
            for action in actions {
                match action {
                    OverlayAction::Fix { start, end, expected, replacement } => {
                        crate::logging::log_info(
                            "inline_check",
                            &format!("fix request: {:?} -> {:?}", expected, replacement),
                        );
                        if let Err(e) = apply_fix(&automation, start, end, &expected, &replacement) {
                            crate::logging::log_error("inline_check", &format!("fix failed: {e}"));
                        }
                        check_needed = true;
                    }
                    OverlayAction::Dismiss { word } => {
                        forget_learned(&word);
                        crate::logging::log_info(
                            "inline_check",
                            &format!("dismiss request: {:?}", word),
                        );
                        dismissed_words.insert(word.to_lowercase());
                        check_needed = true;
                    }
                    OverlayAction::AddToVocab { word } => {
                        forget_learned(&word);
                        crate::logging::log_info(
                            "inline_check",
                            &format!("add to vocab request: {:?}", word),
                        );
                        let lower = word.to_lowercase();
                        dismissed_words.insert(lower);
                        if let Err(e) = app.emit("proofread://add-vocab", &word) {
                            crate::logging::log_error("inline_check", &format!("failed to emit add-vocab: {e}"));
                        }
                        check_needed = true;
                    }
                }
            }
            if LEARN_DIRTY.swap(false, std::sync::atomic::Ordering::Relaxed) {
                check_needed = true;
            }
            // Force a re-lint of the unchanged text. The old issues stay drawn
            // until the result lands (dismissed words are filtered at draw time),
            // so a dismiss or fix doesn't blink every other underline.
            if check_needed {
                last_text.clear();
            }

            let (enabled, vocabulary, disabled_rules, gector_sensitivity, ignore_apps) = {
                let state = app.state::<AppState>();
                let cfg = match state.config.lock() {
                    Ok(c) => c,
                    Err(_) => continue,
                };
                (
                    cfg.inline_proofread,
                    cfg.vocabulary.clone(),
                    cfg.proofread_disabled_rules.clone(),
                    cfg.gector_sensitivity.clone(),
                    cfg.proofread_ignore_apps.clone(),
                )
            };
            // Rule toggles changed → force a re-lint of the unchanged text.
            if disabled_rules != last_rules || gector_sensitivity != last_sensitivity {
                last_rules = disabled_rules.clone();
                last_sensitivity = gector_sensitivity.clone();
                last_text.clear();
            }
            if !enabled {
                if was_active {
                    let _ = overlay_tx.send(Vec::new());
                    was_active = false;
                    last_text.clear();
                    issues.clear();
                }
                lint.cancel();
                if a11y_engaged {
                    let _ = automation.RemoveFocusChangedEventHandler(&handler);
                    reset_screen_reader();
                    a11y_engaged = false;
                }
                std::thread::sleep(Duration::from_millis(600));
                continue;
            }
            if !a11y_engaged {
                let _ = SystemParametersInfoW(SPI_SETSCREENREADER, 1, None, SPIF_SENDCHANGE);
                let _ = automation.AddFocusChangedEventHandler(None, &handler);
                a11y_engaged = true;
            }
            if !warmed {
                warmed = true;
                let sens = gector_sensitivity.clone();
                std::thread::spawn(move || {
                    // Loads + caches the Harper linter and the GECToR session so
                    // the first real check doesn't. Result discarded.
                    let _ = proofread::check(
                        "This is a warmup sentance to preload the models.",
                        "",
                        &[],
                        &sens,
                    );
                });
            }

            // A panic anywhere in the poll (Harper, GECToR, UIA) must not
            // kill this thread — squiggles going permanently dead is worse
            // than one skipped cycle. Log it so the cause stays visible.
            let (squiggles, reason) = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                poll_once(
                    &automation,
                    my_pid,
                    &vocabulary,
                    &disabled_rules,
                    &gector_sensitivity,
                    &ignore_apps,
                    &dismissed_words,
                    &mut last_text,
                    &mut last_chars,
                    &mut issues,
                    &overlay_tx,
                    was_active,
                    scroll_settle > 0,
                    &lint,
                    &mut stats,
                )
            })) {
                Ok(r) => r,
                Err(p) => {
                    crate::logging::log_error(
                        "inline_check",
                        &format!("poll panicked: {}", crate::logging::panic_msg(&*p)),
                    );
                    last_text.clear();
                    issues.clear();
                    (Vec::new(), "panic")
                }
            };
            // Is an editable field currently focused? (These reasons all mean
            // a real text target was reached, just with nothing to squiggle.)
            // Governs whether we back off to FIELD_IDLE_MS or sleep deep.
            let field_focused =
                matches!(
                    reason,
                    "active"
                        | "empty text"
                        | "no visible issue rects"
                        | "scrolling"
                        | "scroll-move"
                )
                    || is_transient_miss(reason);
            // Back off only when nothing changed. Squiggles-visible always
            // polls fast (ACTIVE_POLL_MS above), so this only relaxes the
            // error-free focused-field case — no stale-trail risk.
            stable_polls = if squiggles == last_squiggles && !check_needed {
                stable_polls.saturating_add(1)
            } else {
                0
            };
            last_field_focused = field_focused;
            if stats_since.elapsed() >= STATS_EVERY {
                if stats.polls > 0 {
                    crate::logging::log_info("inline_check", &stats.summary(stats_since.elapsed().as_secs()));
                }
                stats = PollStats::default();
                stats_since = Instant::now();
            }
            
            let active = !squiggles.is_empty();
            if reason != last_reason {
                crate::logging::log_info(
                    "inline_check",
                    &format!("target: {last_reason} -> {reason}"),
                );
                last_reason = reason;
            }
            
            // Scroll debounce. A UIA rect read is a cross-process COM call, so
            // it can never keep up with a live scroll — redrawing mid-scroll
            // just drags stale underlines across the text, which reads as a
            // glitch. Instead: the instant positions move, hide everything;
            // bring it back once the view has been still for a couple of polls.
            // Detecting by rect delta (rather than a scroll event) is
            // deliberate — Chromium's UIA scroll events are unreliable.
            // Match squiggles by their char span, not by array index: while
            // scrolling, issues leave the top and enter the bottom, so the old
            // index-zip compared unrelated issues and the length guard made
            // `moved` false exactly when the view WAS moving.
            let moved = !squiggles.is_empty()
                && !last_squiggles.is_empty()
                && {
                let mut shifted = false;
                let mut matched = 0usize;
                for s in squiggles.iter() {
                    if let Some(p) = last_squiggles
                        .iter()
                        .find(|p| p.start == s.start && p.end == s.end && p.expected == s.expected)
                    {
                        matched += 1;
                        if (s.x - p.x).abs() > 2 || (s.y - p.y).abs() > 2 {
                            shifted = true;
                            break;
                        }
                    }
                }
                // No shared issue at all between two non-empty frames means the
                // view jumped somewhere new - also a move.
                    shifted || matched == 0
                };
            // Only a genuine mid-read move re-arms the settle window. The
            // lint-suppressed poll must NOT: it leaves last_text stale on
            // purpose, so `text != last_text` stays true every poll, and
            // re-arming there pinned scroll_settle above zero forever and the
            // underlines never came back after a scroll.
            if moved || reason == "scroll-move" {
                scroll_settle = SCROLL_SETTLE_POLLS;
            } else if scroll_settle > 0 {
                scroll_settle -= 1;
            }
            if scroll_settle > 0 {
                stable_polls = 0;
                if was_active {
                    let _ = overlay_tx.send(Vec::new());
                    was_active = false;
                }
                last_squiggles = squiggles;
                continue;
            }

            if let Some((changed_at, line)) = pending_log.take() {
                crate::logging::log_info(
                    "inline_check",
                    &format!("{line}, on screen {}ms after the change", changed_at.elapsed().as_millis()),
                );
            }
            if active {
                lost_polls = 0;
                last_squiggles = squiggles.clone();
                let _ = overlay_tx.send(squiggles);
                was_active = true;
            } else if was_active && is_transient_miss(reason) {
                lost_polls += 1;
                if lost_polls < LOST_GRACE_POLLS {
                    // skip the send entirely and leave was_active and last_squiggles unchanged
                } else {
                    crate::logging::log_info(
                        "inline_check",
                        &format!("cleared after {} consecutive transient misses", LOST_GRACE_POLLS)
                    );
                    last_squiggles = squiggles.clone();
                    let _ = overlay_tx.send(squiggles);
                    was_active = false;
                    lost_polls = 0;
                }
            } else {
                lost_polls = 0;
                last_squiggles = squiggles.clone();
                if was_active {
                    let _ = overlay_tx.send(squiggles);
                }
                was_active = false;
            }
        }
    }
}

/// A poll that produced nothing because UIA momentarily lost the field —
/// not because the user left it. Chromium/Electron hosts drop and rebuild
/// their accessibility tree constantly while typing, so treating these as
/// "no more errors" and clearing the overlay is what makes squiggles blink.
fn is_transient_miss(reason: &str) -> bool {
    matches!(
        reason,
        "no text element"
            | "no text pattern"
            | "no document range"
            | "GetText failed"
            | "empty text"
            // GetFocusedElement() itself fails transiently in Chromium too;
            // without this it cleared instantly AND dropped the poll rate to
            // DEEP_IDLE_MS, blanking squiggles for up to 3s on a field the
            // user never left.
            | "no focused element"
    )
}

fn poll_once(
    automation: &IUIAutomation,
    my_pid: u32,
    vocabulary: &str,
    disabled_rules: &[String],
    gector_sensitivity: &str,
    ignore_apps: &[String],
    dismissed_words: &HashSet<String>,
    last_text: &mut String,
    last_chars: &mut Vec<char>,
    issues: &mut Vec<proofread::ProofIssue>,
    overlay_tx: &std::sync::mpsc::Sender<Vec<SquiggleInfo>>,
    was_active: bool,
    suppress_lint: bool,
    lint: &LintWorker,
    stats: &mut PollStats,
) -> (Vec<SquiggleInfo>, &'static str) {
    let poll_start = Instant::now();
    unsafe {
        // Never squiggle our own dashboard (its WebView2 child has a different
        // pid, so check the foreground WINDOW's owner, not the element's).
        let fg = GetForegroundWindow();
        let mut fg_pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut fg_pid));
        if fg_pid == my_pid {
            return (Vec::new(), "own process foreground");
        }

        let el: IUIAutomationElement = match automation.GetFocusedElement() {
            Ok(e) => e,
            Err(_) => return (Vec::new(), "no focused element"),
        };
        let pid = el.CurrentProcessId().unwrap_or(0) as u32;
        if pid == my_pid {
            return (Vec::new(), "own element focused");
        }
        if el.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(false) {
            return (Vec::new(), "password field");
        }
        let exe = process_name(pid);
        if super::inline_types::is_ignored_app(&exe) {
            return (Vec::new(), "ignored app");
        }
        // User's own "don't check in these apps" list (lowercase substrings).
        if ignore_apps.iter().any(|a| exe.contains(a.as_str())) {
            return (Vec::new(), "user-ignored exe");
        }
        let el = match resolve_text_element(automation, &el) {
            Some(e) => e,
            None => return (Vec::new(), "no text element"),
        };
        // The field's own screen box. Rects that fall outside it belong to text
        // scrolled out of view — UIA still reports rects for some of those, and
        // drawing them left underlines stranded below/above the visible field.
        let el_rect = el.CurrentBoundingRectangle().unwrap_or(RECT::default());

        let pattern: IUIAutomationTextPattern = match el
            .GetCurrentPattern(UIA_TextPatternId)
            .and_then(|unk| unk.cast())
        {
            Ok(p) => p,
            Err(_) => return (Vec::new(), "no text pattern"),
        };
        // Editability gate.
        let mut editable = false;
        if let Ok(vp) = el
            .GetCurrentPattern(UIA_ValuePatternId)
            .and_then(|unk| unk.cast::<IUIAutomationValuePattern>())
        {
            // Form control (input/textarea, Notepad, WPF Edit): editable unless read-only.
            if vp.CurrentIsReadOnly().map(|b| b.as_bool()) == Ok(true) {
                return (Vec::new(), "read-only");
            }
            editable = true;
        }
        if !editable {
            // No ValuePattern: contenteditable / rich editor (e.g. ProseMirror,
            // which does not implement TextPattern2). Treat it as editable only
            // if the text supports selection -- static read-only labels report
            // SupportedTextSelection_None. Read-only browser documents are
            // already rejected above via ValuePattern IsReadOnly.
            match pattern.SupportedTextSelection() {
                Ok(sel) if sel != SupportedTextSelection_None => {}
                _ => return (Vec::new(), "not selectable"),
            }
        }
        let doc = match checkable_range(&pattern) {
            Some(d) => d,
            None => return (Vec::new(), "no document range"),
        };
        let text = match doc.GetText(MAX_TEXT) {
            Ok(t) => t.to_string(),
            Err(_) => return (Vec::new(), "GetText failed"),
        };
        if text.trim().is_empty() {
            // The field was cleared (select-all delete, or the last words
            // erased). That is the ultimate "big edit" — hide the strips NOW
            // instead of waiting out the transient-miss grace, which left
            // underlines hanging for a second or more after the text was gone.
            // Same reasoning as the big_edit wipe below; the empty path just
            // returned before reaching it.
            if was_active {
                let _ = overlay_tx.send(Vec::new());
            }
            last_text.clear();
            last_chars.clear();
            issues.clear();
            lint.cancel();
            return (Vec::new(), "empty text");
        }
        // Re-lint only when the text actually changed; rects refresh every poll.
        // While the view is still settling from a scroll, skip the whole cycle:
        // the visible range keeps changing, so linting it would re-run GECToR
        // every poll and the rect reads would be stale anyway. last_text is left
        // untouched so the lint runs once the view stops.
        if text != *last_text && suppress_lint {
            return (Vec::new(), "scrolling");
        }
        let read_us = poll_start.elapsed().as_micros();
        if text != *last_text {
            // Don't wait for the lint: shift the current issues through the
            // edit so the ones before and after it stay drawn, and lint in the
            // background. The result replaces this list when it lands.
            let new_chars: Vec<char> = text.chars().collect();
            rebase_issues(issues, last_chars, &new_chars);
            *last_chars = new_chars;
            lint.submit(text.clone(), vocabulary, disabled_rules, gector_sensitivity);
            *last_text = text;
        }
        let rects_start = Instant::now();
        let mut rect_reads = 0u32;
        let chars: &Vec<char> = last_chars;
        let mut squiggles = Vec::new();
        // Anchor: the first issue that yields a rect, remembered with that rect.
        // Reading N issues' rects takes N cross-process COM calls, so the view
        // can scroll midway and the frame ends up describing two different
        // scroll positions at once — that is what draws underlines above the
        // text or through the middle of words. We re-read this one rect after
        // the loop; if it moved, the whole frame is discarded.
        let mut anchor: Option<(usize, f64, f64)> = None;
        for (issue_idx, issue) in issues.iter().enumerate() {
            // The overlay draws at most MAX_SQUIGGLES; fetching rects (COM
            // calls) for more would also leave invisible squiggles hoverable.
            if squiggles.len() >= super::squiggle::MAX_SQUIGGLES {
                break;
            }
            let expected: String = chars
                .get(issue.start..issue.end)
                .map(|c| c.iter().collect())
                .unwrap_or_default();
            if dismissed_words.contains(&expected.to_lowercase()) {
                continue;
            }
            rect_reads += 1;
            if let Some(rects) = issue_rects(&doc, chars, issue) {
                if anchor.is_none() {
                    if let Some(r) = rects.first() {
                        anchor = Some((issue_idx, r.0, r.1));
                    }
                }
                for (x, y, w, h) in rects {
                    if squiggles.len() >= super::squiggle::MAX_SQUIGGLES {
                        break;
                    }
                    if w < 2.0 || h < 2.0 {
                        continue;
                    }
                    // Clip to the field: a word scrolled out of view must not
                    // leave a floating underline behind. Small tolerance so a
                    // partially-clipped last line still counts.
                    if el_rect.right > el_rect.left {
                        let (l, t, r, b) = (
                            el_rect.left as f64,
                            el_rect.top as f64,
                            el_rect.right as f64,
                            el_rect.bottom as f64,
                        );
                        let cy = y + h / 2.0;
                        if cy < t - 1.0 || cy > b + 1.0 || x + w < l - 1.0 || x > r + 1.0 {
                            continue;
                        }
                    }
                    // Two lints on the same span (e.g. spelling + style) would
                    // stack identical strips — keep the first.
                    if squiggles
                        .iter()
                        .any(|s: &SquiggleInfo| s.x == x as i32 && s.y == y as i32 && s.w == w as i32)
                    {
                        continue;
                    }
                    squiggles.push(SquiggleInfo {
                        x: x as i32,
                        y: y as i32,
                        w: w as i32,
                        h: h as i32,
                        spelling: issue.kind.contains("Spell"),
                        message: issue.message.clone(),
                        suggestions: issue.suggestions.clone(),
                        start: issue.start,
                        end: issue.end,
                        expected: expected.clone(),
                    });
                }
            }
        }
        // Did the view move while we were reading? If so this frame is a
        // mix of scroll positions — throw it away rather than draw it wrong.
        if anchor.is_some() {
            rect_reads += 1;
        }
        let rects_us = rects_start.elapsed().as_micros();
        stats.polls += 1;
        stats.read_us += read_us;
        stats.read_max_us = stats.read_max_us.max(read_us);
        stats.rects_us += rects_us;
        stats.rects_max_us = stats.rects_max_us.max(rects_us);
        stats.rect_reads += rect_reads;
        if let Some((idx, ax, ay)) = anchor {
            let still = issues
                .get(idx)
                .and_then(|i| issue_rects(&doc, chars, i))
                .and_then(|r| r.first().map(|f| (f.0, f.1)));
            match still {
                Some((nx, ny)) if (nx - ax).abs() <= 1.0 && (ny - ay).abs() <= 1.0 => {}
                _ => return (Vec::new(), "scroll-move"),
            }
        }
        if squiggles.is_empty() {
            (squiggles, "no visible issue rects")
        } else {
            (squiggles, "active")
        }
    }
}

/// Replace the flagged char range in the focused field with the clicked
/// suggestion: select the range via UIA, then type the replacement (typed
/// text replaces a selection — preserves the app's undo stack and never
/// touches the clipboard). The popup is WS_EX_NOACTIVATE, so the target
/// field still owns focus and receives the synthetic input.
fn apply_fix(
    automation: &IUIAutomation,
    start: usize,
    end: usize,
    expected: &str,
    replacement: &str,
) -> Result<(), String> {
    unsafe {
        let el: IUIAutomationElement = automation
            .GetFocusedElement()
            .map_err(|e| format!("no focused element: {e}"))?;
        let el = resolve_text_element(automation, &el).ok_or("no text element")?;
        let pattern: IUIAutomationTextPattern = el
            .GetCurrentPattern(UIA_TextPatternId)
            .and_then(|unk| unk.cast())
            .map_err(|e| format!("no text pattern: {e}"))?;
        // Must be the SAME base range the lint offsets were computed against
        // (visible range, not document) or start/end point at the wrong text.
        let doc = checkable_range(&pattern).ok_or("no document range")?;

        // The text may have changed between the popup opening and the click —
        // verify the range still holds exactly the word we flagged.
        let text = doc
            .GetText(MAX_TEXT)
            .map_err(|e| e.to_string())?
            .to_string();
        let chars: Vec<char> = text.chars().collect();
        let current: String = chars
            .get(start..end)
            .map(|c| c.iter().collect())
            .unwrap_or_default();
        if current != expected {
            return Err(format!(
                "text changed under fix (expected {:?}, found {:?})",
                expected, current
            ));
        }

        let r = range_for(&doc, &chars, start, end)
            .ok_or("could not build a verified range for the fix")?;
        r.Select().map_err(|e| format!("select failed: {e}"))?;

        // Let the selection settle before the synthetic keystrokes arrive
        // (Chromium applies UIA selections asynchronously).
        std::thread::sleep(Duration::from_millis(40));
        let mut enigo =
            Enigo::new(&EnigoSettings::default()).map_err(|e| e.to_string())?;
        // A physically held Ctrl/Shift/Alt would turn the typed chars into
        // shortcuts — release them before typing.
        for key in [Key::Control, Key::Shift, Key::Alt] {
            let _ = enigo.key(key, Release);
        }
        
        if replacement.is_empty() {
            enigo.key(Key::Delete, enigo::Direction::Click).map_err(|e| e.to_string())?;
        } else {
            // Type char-by-char with a small gap: web apps drop synthetic input
            // that arrives faster than their event loop reconciles.
            for ch in replacement.chars() {
                enigo.text(&ch.to_string()).map_err(|e| e.to_string())?;
                std::thread::sleep(Duration::from_millis(8));
            }
        }
        Ok(())
    }
}

/// The range to proofread: the VISIBLE portion of the text (item 8 — reading
/// a 6000-char document every poll wastes CPU when only a screenful can show
/// squiggles anyway). Providers that don't support GetVisibleRanges fall back
/// to the full document, which is exactly the old behavior.
unsafe fn checkable_range(pattern: &IUIAutomationTextPattern) -> Option<IUIAutomationTextRange> {
    if let Ok(arr) = pattern.GetVisibleRanges() {
        if let Ok(len) = arr.Length() {
            if len >= 1 {
                if let Ok(first) = arr.GetElement(0) {
                    // Chromium/Electron editors return ONE visible range PER
                    // VISIBLE LINE. Taking only GetElement(0) checked just the
                    // first line — every wrapped line below it was never read.
                    // Stretch the first range's end to the LAST visible range's
                    // end so the whole on-screen block is one checkable range
                    // (still skips text scrolled out of view).
                    if len > 1 {
                        if let Ok(last) = arr.GetElement(len - 1) {
                            let _ = first.MoveEndpointByRange(
                                TextPatternRangeEndpoint_End,
                                &last,
                                TextPatternRangeEndpoint_End,
                            );
                        }
                    }
                    return Some(first);
                }
            }
        }
    }
    pattern.DocumentRange().ok()
}

/// How many complete "\r\n" pairs sit fully before char index `idx`.
/// Harper spans count CRLF as two chars; some UIA providers (WPF, RichEdit)
/// move TextUnit_Character over it as ONE — offsets drift by one per line.
fn crlf_pairs_before(chars: &[char], idx: usize) -> usize {
    let mut n = 0;
    let mut i = 0;
    while i + 1 < idx.min(chars.len()) {
        if chars[i] == '\r' && chars[i + 1] == '\n' {
            n += 1;
            i += 2;
        } else {
            i += 1;
        }
    }
    n
}

/// Build a UIA range for chars `start..end`, verified by reading the range's
/// text back and comparing to what we flagged. Tries the CRLF-collapsed
/// offset first (WPF/RichEdit behavior), then the raw char offset.
fn range_for(
    doc: &IUIAutomationTextRange,
    chars: &[char],
    start: usize,
    end: usize,
) -> Option<IUIAutomationTextRange> {
    let expected: String = chars.get(start..end)?.iter().collect();
    let d_start = crlf_pairs_before(chars, start);
    let d_end = crlf_pairs_before(chars, end);
    let mut candidates = vec![(start - d_start, end - d_end)];
    if d_start != 0 || d_end != 0 {
        candidates.push((start, end));
    }
    unsafe {
        for (s, e) in candidates {
            let Ok(r) = doc.Clone() else { continue };
            if r.MoveEndpointByRange(
                TextPatternRangeEndpoint_End,
                doc,
                TextPatternRangeEndpoint_Start,
            )
            .is_err()
            {
                continue;
            }
            if r.MoveEndpointByUnit(TextPatternRangeEndpoint_Start, TextUnit_Character, s as i32)
                .is_err()
                || r.MoveEndpointByUnit(
                    TextPatternRangeEndpoint_End,
                    TextUnit_Character,
                    (e - s) as i32,
                )
                .is_err()
            {
                continue;
            }
            if let Ok(got) = r.GetText(256) {
                if got.to_string() == expected {
                    return Some(r);
                }
            }
        }
    }
    None
}

/// Map one issue's char range to its visible screen rectangles.
fn issue_rects(
    doc: &IUIAutomationTextRange,
    chars: &[char],
    issue: &proofread::ProofIssue,
) -> Option<Vec<(f64, f64, f64, f64)>> {
    let r = range_for(doc, chars, issue.start, issue.end)?;
    unsafe { r.GetBoundingRectangles().ok().map(read_rects) }
}

fn read_rects(sa: *mut SAFEARRAY) -> Vec<(f64, f64, f64, f64)> {
    let mut out = Vec::new();
    if sa.is_null() {
        return out;
    }
    unsafe {
        if let Ok(ubound) = SafeArrayGetUBound(sa, 1) {
            // Guard against a misbehaving UIA provider: negative (empty) or an
            // absurd count would overflow/over-allocate. A text range never has
            // more than a handful of bounding rects.
            if !(0..=100_000).contains(&ubound) {
                let _ = SafeArrayDestroy(sa);
                return out;
            }
            let count = (ubound + 1) as usize;
            let mut data: *mut std::ffi::c_void = std::ptr::null_mut();
            if SafeArrayAccessData(sa, &mut data).is_ok() {
                let vals = std::slice::from_raw_parts(data as *const f64, count);
                for q in vals.chunks_exact(4) {
                    out.push((q[0], q[1], q[2], q[3]));
                }
                let _ = SafeArrayUnaccessData(sa);
            }
        }
        let _ = SafeArrayDestroy(sa);
    }
    out
}

fn process_name(pid: u32) -> String {
    unsafe {
        let handle: HANDLE = match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(h) => h,
            Err(_) => return String::new(),
        };
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let name = if QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok()
        {
            let full = String::from_utf16_lossy(&buf[..len as usize]);
            full.rsplit(['\\', '/'])
                .next()
                .unwrap_or(&full)
                .to_lowercase()
        } else {
            String::new()
        };
        let _ = CloseHandle(handle);
        name
    }
}

#[implement(IUIAutomationFocusChangedEventHandler)]
struct FocusHandler {
    tx: Mutex<Sender<Wake>>,
}

impl IUIAutomationFocusChangedEventHandler_Impl for FocusHandler_Impl {
    fn HandleFocusChangedEvent(&self, _sender: Option<&IUIAutomationElement>) -> windows::core::Result<()> {
        // COM apartment rule: only the watcher thread may touch UIA. This
        // handler fires on a UIA thread, so it just nudges the watcher awake
        // (Wake::Uia) — the watcher then does the actual UIA read itself.
        if let Ok(tx) = self.tx.lock() {
            let _ = tx.send(Wake::Uia);
        }
        Ok(())
    }
}

// When the focused element has no TextPattern (e.g. a WebView2/WinUI3 host
// like WhatsApp), the real editable field is a descendant with keyboard
// focus. Resolve to it; otherwise return the element itself.
/// Phrases the user corrected in a dictated paste ("Claude Code"), waiting
/// for their click. They show as underlines with the normal popup, whose
/// "Add to Dictionary" adds them to the vocabulary. Never added on our own.
static LEARNED: Mutex<Vec<(String, std::time::Instant)>> = Mutex::new(Vec::new());
static LEARN_DIRTY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const LEARN_TTL: Duration = Duration::from_secs(600);

pub fn suggest_learned(phrase: &str) {
    if let Ok(mut l) = LEARNED.lock() {
        if !l.iter().any(|(w, _)| w.eq_ignore_ascii_case(phrase)) {
            l.push((phrase.to_string(), std::time::Instant::now()));
            LEARN_DIRTY.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

fn forget_learned(word: &str) {
    if let Ok(mut l) = LEARNED.lock() {
        l.retain(|(w, _)| !w.eq_ignore_ascii_case(word));
    }
}

/// Every whole-word occurrence of a pending learned phrase in `text`.
fn learned_issues(text: &str) -> Vec<proofread::ProofIssue> {
    let Ok(mut l) = LEARNED.lock() else { return Vec::new() };
    l.retain(|(_, t)| t.elapsed() < LEARN_TTL);
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    for (w, _) in l.iter() {
        let wc: Vec<char> = w.chars().collect();
        if wc.is_empty() {
            continue;
        }
        for p in 0..chars.len().saturating_sub(wc.len() - 1) {
            let end = p + wc.len();
            let edge = |i: Option<&char>| i.map_or(true, |c| !c.is_alphanumeric());
            if chars[p..end] == wc[..] && edge(p.checked_sub(1).and_then(|i| chars.get(i))) && edge(chars.get(end)) {
                out.push(proofread::ProofIssue {
                    start: p,
                    end,
                    message: "You corrected this. Add it to your dictionary so dictation spells it right.".into(),
                    kind: "Spelling".into(),
                    suggestions: Vec::new(),
                });
            }
        }
    }
    out
}

/// Whole text of the focused field, for paste verification. None when it
/// can't be read (no UIA text support, Chromium with accessibility off, or
/// bigger than the cap): callers must treat None as "unknown", never "failed".
pub fn focused_field_text() -> Option<String> {
    const CAP: i32 = 200_000;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let automation: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let el = automation.GetFocusedElement().ok()?;
        let text = if let Some(t) = resolve_text_element(&automation, &el) {
            let p: IUIAutomationTextPattern = t.GetCurrentPattern(UIA_TextPatternId).ok()?.cast().ok()?;
            p.DocumentRange().ok()?.GetText(CAP).ok()?.to_string()
        } else {
            let v: IUIAutomationValuePattern = el.GetCurrentPattern(UIA_ValuePatternId).ok()?.cast().ok()?;
            v.CurrentValue().ok()?.to_string()
        };
        (text.chars().count() < CAP as usize).then_some(text)
    }
}

unsafe fn resolve_text_element(automation: &IUIAutomation, el: &IUIAutomationElement) -> Option<IUIAutomationElement> {
    if el.GetCurrentPattern(UIA_TextPatternId).and_then(|u| u.cast::<IUIAutomationTextPattern>()).is_ok() {
        return Some(el.clone());
    }
    // find the descendant with keyboard focus (the compose box)
    let cond = automation.CreatePropertyCondition(UIA_HasKeyboardFocusPropertyId, &windows::core::VARIANT::from(true)).ok()?;
    let found = el.FindFirst(TreeScope_Descendants, &cond).ok()?;
    // must expose a TextPattern to be usable
    if found.GetCurrentPattern(UIA_TextPatternId).and_then(|u| u.cast::<IUIAutomationTextPattern>()).is_ok() {
        Some(found)
    } else { None }
}


#[cfg(test)]
mod verify_tests {
    /// Real paste into a throwaway WinForms text box, then read it back.
    #[test]
    #[ignore] // opens a window and sends Ctrl+V
    fn focused_field_text_sees_a_real_paste() {
        let form = "Add-Type -A System.Windows.Forms; $f=New-Object Windows.Forms.Form; $t=New-Object Windows.Forms.TextBox; $t.Multiline=$true; $t.Dock='Fill'; $t.Text='existing words '; $f.Controls.Add($t); $f.TopMost=$true; $f.Add_Shown({$f.Activate(); $t.Focus(); $t.SelectionStart=$t.Text.Length}); [void]$f.ShowDialog()";
        let mut child = std::process::Command::new("powershell").args(["-NoProfile", "-Command", form]).spawn().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2500));
        let before = super::focused_field_text();
        crate::system::paste::paste_at_cursor("Café test 42 landed.").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let after = super::focused_field_text();
        let _ = child.kill();
        println!("before {before:?}\nafter  {after:?}");
        assert_eq!(before.as_deref(), Some("existing words "));
        assert!(after.unwrap().contains("Café test 42 landed."));
    }

    /// #7 core, for real: paste a dictation into a throwaway text box, make the
    /// user's correction, then read -> diff -> name/jargon filter -> underline.
    #[test]
    #[ignore] // opens a window and sends Ctrl+A / Ctrl+V
    fn learns_a_corrected_word_from_a_real_field() {
        let form = "Add-Type -A System.Windows.Forms; $f=New-Object Windows.Forms.Form; $t=New-Object Windows.Forms.RichTextBox; $t.Dock='Fill'; $f.Controls.Add($t); $f.TopMost=$true; $f.Add_Shown({$f.Activate(); $t.Focus()}); [void]$f.ShowDialog()";
        let mut child = std::process::Command::new("powershell").args(["-NoProfile", "-Command", form]).spawn().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2500));
        let pasted = "Please ask cloud code about the jet sap animation, it needs a fix.";
        crate::system::paste::paste_at_cursor(pasted).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        // The user's edit: select all, paste their corrected version.
        crate::system::paste::press_shortcut('a').unwrap();
        crate::system::paste::paste_at_cursor("Please ask Claude Code about the GSAP animation, it needs a fix.").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let field = super::focused_field_text();
        let _ = child.kill();
        let field = field.expect("field readable");
        let learned: Vec<String> = crate::system::textfmt::corrected_phrases(pasted, &field)
            .into_iter()
            .filter(|p| !crate::system::sherpa_stt::hotword_phrases(p).is_empty())
            .collect();
        println!("field {field:?}\nlearned {learned:?}");
        assert_eq!(learned, vec!["Claude Code", "GSAP"]);
        for p in &learned {
            super::suggest_learned(p);
        }
        let issues = super::learned_issues(&field);
        let spans: Vec<String> = issues.iter().map(|i| field.chars().skip(i.start).take(i.end - i.start).collect()).collect();
        assert_eq!(spans, vec!["Claude Code", "GSAP"]);
        super::forget_learned("claude code");
        assert_eq!(super::learned_issues(&field).len(), 1, "Add/Dismiss clears it");
    }

}
