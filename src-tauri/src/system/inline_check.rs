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
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, Sender};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use super::lint_worker::{rebase_issues, LintResult, LintWorker, TextEdit};
use super::win_events::WinEvents;
use tauri::{AppHandle, Emitter, Manager};
use windows::core::{implement, Interface};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, RECT};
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
    CUIAutomation, CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationElement, IUIAutomationTextPattern,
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
/// Clarity rewrites start only after this long without new text: CoEdIT
/// takes about a second per sentence, too slow to run between keystrokes.
const REWRITE_IDLE_MS: u64 = 1200;
/// How often the per-poll timing summary is written while a field is active.
const STATS_EVERY: Duration = Duration::from_secs(10);
/// For apps whose change notices (WinEvents) proved reliable: the longest gap
/// between full reads of the field. Notices wake the loop sooner; this only
/// catches a change an app forgot to announce.
const SAFETY_NET_MS: u64 = 1000;
/// A burst of change notices (a held key, an animated page) is read at most
/// this often.
const EVENT_MIN_GAP_MS: u64 = 30;

/// The longest one UIA call into the checked app may take.
const UIA_CALL_TIMEOUT_MS: u32 = 1500;
/// A full poll slower than this counts as a strike against the app.
const SLOW_POLL: Duration = Duration::from_millis(500);
/// Strikes in a row before the app is paused.
const SLOW_STRIKES: u32 = 3;
/// First pause; it doubles on each repeat, up to SLOW_PAUSE_MAX.
const SLOW_PAUSE: Duration = Duration::from_secs(30);
const SLOW_PAUSE_MAX: Duration = Duration::from_secs(300);

/// Circuit breaker: an app whose checks keep crawling (hung, or a huge
/// document) is paused for a while, so it can't keep the watcher busy and
/// the machine sluggish. Keyed by the foreground exe.
#[derive(Default)]
struct SlowApps {
    apps: HashMap<String, SlowApp>,
}

#[derive(Default)]
struct SlowApp {
    strikes: u32,
    pauses: u32,
    until: Option<Instant>,
}

impl SlowApps {
    fn paused(&self, exe: &str, now: Instant) -> bool {
        self.apps.get(exe).and_then(|a| a.until).is_some_and(|t| now < t)
    }

    /// Count one full poll. Returns the pause length when this poll paused the app.
    fn record(&mut self, exe: &str, took: Duration, now: Instant) -> Option<Duration> {
        let a = self.apps.entry(exe.to_string()).or_default();
        if took < SLOW_POLL {
            a.strikes = 0;
            return None;
        }
        a.strikes += 1;
        if a.strikes < SLOW_STRIKES {
            return None;
        }
        a.strikes = 0;
        let pause = (SLOW_PAUSE * 2u32.pow(a.pauses.min(4))).min(SLOW_PAUSE_MAX);
        a.pauses += 1;
        a.until = Some(now + pause);
        Some(pause)
    }
}

/// What a full poll found about the text since the previous one.
#[derive(Clone, Copy, PartialEq)]
enum Change {
    None,
    /// First read of a field (nothing to compare with).
    Fresh,
    /// Typing or a paste: only `TextEdit` changed.
    Edit(TextEdit),
    /// Most of the text changed (a visible-range field scrolled, select-all).
    Replaced,
}

type Rect4 = (f64, f64, f64, f64);

/// One drawn issue whose position is checked each poll with a single COM call
/// (GetBoundingRectangles on a range kept from an earlier poll). If it has not
/// moved, the field did not scroll or move, so every cached position holds.
struct Anchor {
    range: IUIAutomationTextRange,
    key: (usize, usize),
    x: f64,
    y: f64,
}

/// Underline positions from earlier polls, keyed by issue span. Reading one
/// issue's rects costs about six cross-process calls, so re-reading every
/// issue on every poll was most of the inline checker's cost.
#[derive(Default)]
struct RectCache {
    field: (i32, i32, i32, i32),
    rects: HashMap<(usize, usize), Vec<Rect4>>,
    anchor: Option<Anchor>,
}

impl RectCache {
    fn clear(&mut self) {
        self.rects.clear();
        self.anchor = None;
    }

    /// Text before the edit did not move; everything from the edit on did.
    fn apply_edit(&mut self, e: &TextEdit) {
        self.rects.retain(|k, _| k.1 <= e.start);
        if self.anchor.as_ref().is_some_and(|a| a.key.1 > e.start) {
            self.anchor = None;
        }
    }

    /// True if the anchor moved, left the view, or can no longer be read.
    /// False when there is no anchor.
    unsafe fn anchor_moved(&self) -> bool {
        let Some(a) = &self.anchor else { return false };
        match a.range.GetBoundingRectangles() {
            Ok(sa) => !read_rects(sa)
                .first()
                .is_some_and(|f| (f.0 - a.x).abs() <= 1.0 && (f.1 - a.y).abs() <= 1.0),
            Err(_) => true,
        }
    }
}

/// Per-poll cost of talking to the target app, summed over STATS_EVERY.
#[derive(Default)]
struct PollStats {
    polls: u32,
    read_us: u128,
    read_max_us: u128,
    rects_us: u128,
    rects_max_us: u128,
    rect_reads: u32,
    /// Polls answered by the anchor check alone (trusted apps, nothing changed).
    light: u32,
}

impl PollStats {
    fn summary(&self, secs: u64) -> String {
        let n = self.polls.max(1) as u128;
        format!(
            "timing: {} full + {} light polls in {}s; text read avg {:.1}ms max {:.1}ms; rect reads {:.1}/poll, avg {:.1}ms max {:.1}ms",
            self.polls,
            self.light,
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
    /// A change notice (WinEvent) from the app being checked.
    Event,
    Lint(LintResult),
}

pub fn start(app: AppHandle) {
    recover_after_crash();
    std::thread::spawn(move || watcher(app));
}

/// Set only when the per-window wake-up (chromium_a11y) did not give a
/// Chromium field a text pattern and we fell back to the system-wide flag.
static FLAG_SET_BY_US: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// How long a Chromium field may stay unreadable after the wake-up before we
/// fall back to the system-wide screen-reader flag.
const WAKE_FALLBACK: Duration = Duration::from_secs(4);

/// On disk while the flag is ours. FLAG_SET_BY_US alone dies with the process,
/// so after a crash or a force-quit nothing ever turned the flag off and every
/// Chromium app on the PC kept running its accessibility tree (review #7).
fn flag_marker() -> std::path::PathBuf {
    dirs::config_dir().unwrap_or_else(|| ".".into()).join("SilentVoice").join("screen-reader-flag-set")
}

fn set_screen_reader_flag() {
    if !FLAG_SET_BY_US.swap(true, std::sync::atomic::Ordering::SeqCst) {
        // Marker first: a crash between the two lines then still gets cleaned up.
        let m = flag_marker();
        if let Some(dir) = m.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&m, b"");
        unsafe {
            let _ = SystemParametersInfoW(SPI_SETSCREENREADER, 1, None, SPIF_SENDCHANGE);
        }
    }
}

/// Undo the system-wide screen-reader flag, but only if we set it: a real
/// screen reader (NVDA, Narrator) sets it too and must keep it.
pub fn reset_screen_reader() {
    if FLAG_SET_BY_US.swap(false, std::sync::atomic::Ordering::SeqCst) {
        unsafe {
            let _ = SystemParametersInfoW(SPI_SETSCREENREADER, 0, None, SPIF_SENDCHANGE);
        }
        let _ = std::fs::remove_file(flag_marker());
    }
}

/// Screen readers that turn the flag on themselves (and need it to stay on).
const SCREEN_READERS: &[&str] = &["narrator.exe", "nvda.exe", "jfw.exe", "zt.exe", "dolphin.exe"];

/// The first running process that is a screen reader, by exe name.
fn running_screen_reader(names: impl IntoIterator<Item = String>) -> Option<String> {
    names.into_iter().map(|n| n.to_lowercase()).find(|n| SCREEN_READERS.contains(&n.as_str()))
}

/// At startup: the last run set the flag and never got to clear it. Clear it
/// now, unless a real screen reader started since and needs it.
fn recover_after_crash() {
    let m = flag_marker();
    if !m.exists() {
        return;
    }
    let mut sys = sysinfo::System::new();
    sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    match running_screen_reader(sys.processes().values().map(|p| p.name().to_string_lossy().into_owned())) {
        Some(r) => {
            crate::logging::log_info("inline_check", &format!("left the screen-reader flag on: {r} is running"));
            let _ = std::fs::remove_file(&m);
        }
        None => {
            crate::logging::log_info("inline_check", "turned off the screen-reader flag a previous run left on");
            FLAG_SET_BY_US.store(true, std::sync::atomic::Ordering::SeqCst);
            reset_screen_reader();
        }
    }
}

fn watcher(app: AppHandle) {
    unsafe {
        if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
            crate::logging::log_error("inline_check", "CoInitializeEx failed");
            return;
        }
        // CUIAutomation8 (Windows 8+) allows call time limits; plain
        // CUIAutomation is the fallback.
        let automation: IUIAutomation = match CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
            .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER))
        {
            Ok(a) => a,
            Err(e) => {
                crate::logging::log_error("inline_check", &format!("UIA init failed: {e}"));
                return;
            }
        };
        // Windows waits up to 20 s for a hung app to answer one UIA call, and
        // the whole watcher waits with it. Cap each call instead.
        if let Ok(a2) = automation.cast::<IUIAutomation2>() {
            let _ = a2.SetConnectionTimeout(UIA_CALL_TIMEOUT_MS);
            let _ = a2.SetTransactionTimeout(UIA_CALL_TIMEOUT_MS);
        }
        let mut slow_apps = SlowApps::default();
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
            LintWorker::spawn_with_slow(
                Duration::from_millis(LINT_DEBOUNCE_MS),
                Duration::from_millis(REWRITE_IDLE_MS),
                |job, cancel| {
                    proofread::check_timed(
                        &job.text,
                        &job.vocabulary,
                        &job.disabled_rules,
                        &job.gector_sensitivity,
                        cancel,
                    )
                },
                // Clarity rewrites (CoEdIT), only after typing pauses.
                Some(Box::new(|job, issues, cancel| {
                    crate::rewrites::suggest(&job.text, issues, cancel, &|s| {
                        crate::coedit::rewrite(crate::rewrites::INSTRUCTION, s)
                    })
                })),
                move |r| {
                    let _ = wake_tx.send(Wake::Lint(r));
                },
            )
        };
        // Change notices from the checked app wake the loop early. Apps that
        // prove they send them ("trusted") skip the full re-read on quiet polls.
        let events = {
            let tx = Mutex::new(wake_tx.clone());
            WinEvents::spawn(move || {
                if let Ok(t) = tx.lock() {
                    let _ = t.send(Wake::Event);
                }
            })
        };
        let mut watched_pid = 0u32;
        let mut target_pid = 0u32;
        let mut trusted = false;
        let mut last_event_snap = 0u64;
        let mut last_full = Instant::now();
        let mut wheel_at_full = 0u64;
        let mut cache = RectCache::default();
        let mut stats = PollStats::default();
        let mut stats_since = Instant::now();
        // A lint result waiting to be timed onto the screen: (text changed at, log line).
        let mut pending_log: Option<(Instant, String)> = None;

        let mut dismissed_words = HashSet::<String>::new();
        let mut last_text = String::new();
        // The checked text starts below the top of the field (scrolled): its
        // first word is mid-sentence, not a sentence start.
        let mut mid_start = false;
        let mut last_chars: Vec<char> = Vec::new();
        let mut last_rules: Vec<String> = Vec::new();
        let mut last_sensitivity = String::new();
        let mut last_rewrites = false;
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
        // The focus handler makes UiaClientsAreListening() true, and the
        // Chromium wake-up (chromium_a11y) turns on accessibility in the
        // foreground app only. Both are engaged only while the toggle is ON.
        let mut a11y_engaged = false;
        let mut last_fg = HWND::default();
        let mut fg_is_chromium = false;
        let mut chromium_pids: std::collections::HashSet<u32> = std::collections::HashSet::new();
        let mut unreadable_since: Option<Instant> = None;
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
                if trusted {
                    SAFETY_NET_MS
                } else if stable_polls >= STABLE_AFTER_POLLS {
                    FIELD_IDLE_MS
                } else {
                    POLL_MS
                }
            } else {
                DEEP_IDLE_MS
            });

            let mut actions = Vec::new();
            let mut woke_on_event = false;
            let mut woke_on_change = false;
            let mut lint_results = Vec::new();
            match wake_rx.recv_timeout(timeout) {
                Ok(msg) => {
                    let mut take = |m| match m {
                        Wake::Action(a) => actions.push(a),
                        Wake::Uia => woke_on_event = true,
                        Wake::Event => woke_on_change = true,
                        Wake::Lint(r) => lint_results.push(r),
                    };
                    take(msg);
                    while let Ok(m) = wake_rx.try_recv() {
                        take(m);
                    }
                    if woke_on_change {
                        WinEvents::rearm();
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
            let had_work = woke_on_event || woke_on_change || !actions.is_empty() || !lint_results.is_empty();
            // A lint result replaces the (rebased) issues only if it is for the
            // text we are looking at now; older ones were superseded.
            for r in lint_results {
                if lint.is_current(r.gen) && r.text == last_text {
                    issues = r.issues;
                    if mid_start {
                        proofread::drop_opening_capital(&mut issues, &r.text);
                    }
                    issues.extend(learned_issues(&r.text));
                    stable_polls = 0;
                    let line = match r.rewrite_ms {
                        Some(ms) => format!(
                            "rewrites: {} clarity suggestions in {ms}ms",
                            issues.iter().filter(|i| i.kind == super::inline_types::CLARITY_KIND).count()
                        ),
                        None => format!(
                            "lint: {} chars, {} issues ({}), harper {}ms, gector {}ms, waited {}ms, ready {}ms",
                            last_chars.len(),
                            issues.len(),
                            issues.iter().map(|i| i.kind.as_str()).collect::<Vec<_>>().join(" "),
                            r.timing.harper_ms,
                            r.timing.gector_ms,
                            r.waited_ms,
                            r.total_ms
                        ),
                    };
                    pending_log = Some((r.submitted, line));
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
                    OverlayAction::FixAll { mut fixes } => {
                        // Last first: a fix only moves text after it, so the
                        // offsets of the fixes still to come stay valid.
                        fixes.sort_by(|a, b| b.start.cmp(&a.start));
                        let total = fixes.len();
                        let mut done = 0;
                        for f in fixes {
                            crate::logging::log_info(
                                "inline_check",
                                &format!("fix all: {:?} -> {:?} at {}", f.expected, f.replacement, f.start),
                            );
                            match apply_fix(&automation, f.start, f.end, &f.expected, &f.replacement) {
                                Ok(()) => done += 1,
                                Err(e) => {
                                    crate::logging::log_error(
                                        "inline_check",
                                        &format!("fix all: {:?} skipped: {e}", f.expected),
                                    );
                                    // Keys may still be queued: typing more now could garble the text.
                                    if e.starts_with("the fix was sent") {
                                        break;
                                    }
                                }
                            }
                        }
                        crate::logging::log_info("inline_check", &format!("fix all: {done} of {total} applied"));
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

            let (enabled, vocabulary, disabled_rules, gector_sensitivity, ignore_apps, rewrites) = {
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
                    cfg.inline_rewrites,
                )
            };
            // Rule toggles changed → force a re-lint of the unchanged text.
            if disabled_rules != last_rules || gector_sensitivity != last_sensitivity || rewrites != last_rewrites {
                last_rules = disabled_rules.clone();
                last_sensitivity = gector_sensitivity.clone();
                last_rewrites = rewrites;
                last_text.clear();
            }
            crate::system::squiggle::set_wheel_hook(enabled);
            if !enabled {
                if was_active {
                    let _ = overlay_tx.send(Vec::new());
                    was_active = false;
                    last_text.clear();
                    issues.clear();
                }
                lint.cancel();
                cache.clear();
                if watched_pid != 0 {
                    if let Some(ev) = &events {
                        ev.watch(0);
                    }
                    watched_pid = 0;
                    trusted = false;
                }
                if a11y_engaged {
                    let _ = automation.RemoveFocusChangedEventHandler(&handler);
                    if let Some(ev) = &events {
                        ev.answer_probes(false);
                    }
                    reset_screen_reader();
                    a11y_engaged = false;
                    last_fg = HWND::default();
                }
                std::thread::sleep(Duration::from_millis(600));
                continue;
            }
            if !a11y_engaged {
                let _ = automation.AddFocusChangedEventHandler(None, &handler);
                if let Some(ev) = &events {
                    ev.answer_probes(true);
                }
                a11y_engaged = true;
            }
            // A new foreground window: wake Chromium accessibility in it (a
            // no-op for non-Chromium apps, which have no render widget).
            let fg = GetForegroundWindow();
            if fg != last_fg {
                last_fg = fg;
                let woke = super::chromium_a11y::wake(fg);
                let mut pid = 0u32;
                GetWindowThreadProcessId(fg, Some(&mut pid));
                // Remember the process, not the window: WhatsApp has several
                // top-level windows and only some hold the render widgets, so
                // a per-window answer switched the fallback below off.
                if woke > 0 {
                    chromium_pids.insert(pid);
                }
                fg_is_chromium = chromium_pids.contains(&pid);
                unreadable_since = None;
                crate::logging::log_info(
                    "inline_check",
                    &format!("foreground changed: woke {woke} Chromium widget(s), chromium process: {fg_is_chromium}"),
                );
            }
            // A paused (slow) app: draw nothing and don't touch it.
            let mut fg_pid = 0u32;
            GetWindowThreadProcessId(fg, Some(&mut fg_pid));
            let fg_exe = process_name(fg_pid);
            if slow_apps.paused(&fg_exe, Instant::now()) {
                if was_active {
                    let _ = overlay_tx.send(Vec::new());
                    was_active = false;
                }
                last_squiggles.clear();
                last_field_focused = false;
                if last_reason != "app paused (slow)" {
                    crate::logging::log_info("inline_check", &format!("target: {last_reason} -> app paused (slow)"));
                    last_reason = "app paused (slow)";
                }
                continue;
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

            if stats_since.elapsed() >= STATS_EVERY {
                if stats.polls > 0 {
                    crate::logging::log_info("inline_check", &stats.summary(stats_since.elapsed().as_secs()));
                }
                stats = PollStats::default();
                stats_since = Instant::now();
            }

            // Light poll: a trusted app sent no change notice, no wheel tick
            // happened, and the anchor underline is where it was, so the
            // drawn frame is still right. One COM call instead of a full read.
            if trusted
                && !had_work
                && !check_needed
                && was_active
                && scroll_settle == 0
                && last_full.elapsed() < Duration::from_millis(SAFETY_NET_MS)
                && super::squiggle::last_wheel_ms() == wheel_at_full
                && cache.anchor.is_some()
                && !cache.anchor_moved()
            {
                stats.light += 1;
                continue;
            }
            // Coalesce a storm of change notices.
            if woke_on_change {
                let gap = Duration::from_millis(EVENT_MIN_GAP_MS);
                if let Some(rest) = gap.checked_sub(last_full.elapsed()) {
                    std::thread::sleep(rest);
                }
            }
            let snap = WinEvents::count();
            let saw_events = snap != last_event_snap;
            last_event_snap = snap;
            last_full = Instant::now();
            wheel_at_full = super::squiggle::last_wheel_ms();

            // A panic anywhere in the poll (Harper, GECToR, UIA) must not
            // kill this thread — squiggles going permanently dead is worse
            // than one skipped cycle. Log it so the cause stays visible.
            let (squiggles, reason, change) = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                poll_once(
                    &automation,
                    my_pid,
                    &vocabulary,
                    &disabled_rules,
                    &gector_sensitivity,
                    rewrites,
                    &ignore_apps,
                    &dismissed_words,
                    &mut last_text,
                    &mut mid_start,
                    &mut last_chars,
                    &mut issues,
                    &overlay_tx,
                    was_active,
                    scroll_settle > 0,
                    &lint,
                    &mut stats,
                    &mut cache,
                    &mut target_pid,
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
                    cache.clear();
                    (Vec::new(), "panic", Change::None)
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
            // Listen to the focused field's app. An app is trusted once an
            // edit arrives together with its change notices, and dropped
            // again the first time an edit arrives without one.
            if target_pid != 0 && target_pid != watched_pid {
                if let Some(ev) = &events {
                    ev.watch(target_pid);
                }
                watched_pid = target_pid;
                trusted = false;
            } else if let Change::Edit(_) = change {
                if trusted != saw_events {
                    crate::logging::log_info(
                        "inline_check",
                        &format!(
                            "change notices {} for pid {target_pid}",
                            if saw_events { "trusted" } else { "missed an edit, polling" }
                        ),
                    );
                }
                trusted = saw_events;
            }
            
            if let Some(pause) = slow_apps.record(&fg_exe, last_full.elapsed(), Instant::now()) {
                crate::logging::log_info(
                    "inline_check",
                    &format!(
                        "{fg_exe} answered slowly {SLOW_STRIKES} times in a row; pausing checks there for {}s",
                        pause.as_secs()
                    ),
                );
            }
            let active = !squiggles.is_empty();
            // Safety net for the per-window wake-up: a Chromium field that
            // still has no text pattern after WAKE_FALLBACK gets the old
            // system-wide flag (WebView2 apps like WhatsApp must keep working).
            if fg_is_chromium && reason == "no text element (no tree)" {
                let since = *unreadable_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= WAKE_FALLBACK && !FLAG_SET_BY_US.load(std::sync::atomic::Ordering::SeqCst) {
                    crate::logging::log_info(
                        "inline_check",
                        "Chromium field still unreadable after the wake-up; turning on the screen-reader flag",
                    );
                    set_screen_reader_flag();
                }
            } else {
                unreadable_since = None;
            }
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
                && if let Change::Edit(e) = change {
                    // Typing moves the underlines after the edit point on
                    // purpose; only ones wholly before it can show a scroll.
                    squiggles.iter().filter(|s| s.end <= e.start).any(|s| {
                        last_squiggles.iter().any(|p| {
                            p.start == s.start
                                && p.end == s.end
                                && p.expected == s.expected
                                && ((s.x - p.x).abs() > 2 || (s.y - p.y).abs() > 2)
                        })
                    })
                } else {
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
            | "no text element (no tree)"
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
    rewrites: bool,
    ignore_apps: &[String],
    dismissed_words: &HashSet<String>,
    last_text: &mut String,
    mid_start: &mut bool,
    last_chars: &mut Vec<char>,
    issues: &mut Vec<proofread::ProofIssue>,
    overlay_tx: &std::sync::mpsc::Sender<Vec<SquiggleInfo>>,
    was_active: bool,
    suppress_lint: bool,
    lint: &LintWorker,
    stats: &mut PollStats,
    cache: &mut RectCache,
    target_pid: &mut u32,
) -> (Vec<SquiggleInfo>, &'static str, Change) {
    let poll_start = Instant::now();
    unsafe {
        // Never squiggle our own dashboard (its WebView2 child has a different
        // pid, so check the foreground WINDOW's owner, not the element's).
        let fg = GetForegroundWindow();
        let mut fg_pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut fg_pid));
        if fg_pid == my_pid {
            return (Vec::new(), "own process foreground", Change::None);
        }

        let el: IUIAutomationElement = match automation.GetFocusedElement() {
            Ok(e) => e,
            Err(_) => return (Vec::new(), "no focused element", Change::None),
        };
        let pid = el.CurrentProcessId().unwrap_or(0) as u32;
        *target_pid = pid;
        if pid == my_pid {
            return (Vec::new(), "own element focused", Change::None);
        }
        if el.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(false) {
            return (Vec::new(), "password field", Change::None);
        }
        let exe = process_name(pid);
        if super::inline_types::is_ignored_app(&exe) {
            return (Vec::new(), "ignored app", Change::None);
        }
        // User's own "don't check in these apps" list (lowercase substrings).
        if ignore_apps.iter().any(|a| exe.contains(a.as_str())) {
            return (Vec::new(), "user-ignored exe", Change::None);
        }
        let el = match resolve_text_element(automation, &el) {
            Some(e) => e,
            // Chromium elements report FrameworkId "Chrome" once its tree is
            // awake; anything else in a Chromium window means it is still asleep.
            None => {
                let awake = el.CurrentFrameworkId().map(|f| f.to_string() == "Chrome").unwrap_or(false);
                return (Vec::new(), if awake { "no text element" } else { "no text element (no tree)" }, Change::None);
            }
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
            Err(_) => return (Vec::new(), "no text pattern", Change::None),
        };
        // Editability gate.
        let mut editable = false;
        if let Ok(vp) = el
            .GetCurrentPattern(UIA_ValuePatternId)
            .and_then(|unk| unk.cast::<IUIAutomationValuePattern>())
        {
            // Form control (input/textarea, Notepad, WPF Edit): editable unless read-only.
            if vp.CurrentIsReadOnly().map(|b| b.as_bool()) == Ok(true) {
                return (Vec::new(), "read-only", Change::None);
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
                _ => return (Vec::new(), "not selectable", Change::None),
            }
        }
        let doc = match checkable_range(&pattern) {
            Some(d) => d,
            None => return (Vec::new(), "no document range", Change::None),
        };
        let text = match doc.GetText(MAX_TEXT) {
            Ok(t) => t.to_string(),
            Err(_) => return (Vec::new(), "GetText failed", Change::None),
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
            cache.clear();
            lint.cancel();
            return (Vec::new(), "empty text", Change::None);
        }
        // Re-lint only when the text actually changed; rects refresh every poll.
        // While the view is still settling from a scroll, skip the whole cycle:
        // the visible range keeps changing, so linting it would re-run GECToR
        // every poll and the rect reads would be stale anyway. last_text is left
        // untouched so the lint runs once the view stops.
        if text != *last_text && suppress_lint {
            return (Vec::new(), "scrolling", Change::None);
        }
        let read_us = poll_start.elapsed().as_micros();
        let mut change = Change::None;
        if text != *last_text {
            // Don't wait for the lint: shift the current issues through the
            // edit so the ones before and after it stay drawn, and lint in the
            // background. The result replaces this list when it lands.
            let new_chars: Vec<char> = text.chars().collect();
            if new_chars != *last_chars {
                change = if last_chars.is_empty() {
                    Change::Fresh
                } else {
                    let e = TextEdit::between(last_chars, &new_chars);
                    if e.is_local() { Change::Edit(e) } else { Change::Replaced }
                };
            }
            rebase_issues(issues, last_chars, &new_chars);
            *last_chars = new_chars;
            let rewrites = rewrites && crate::models::registry::coedit_installed();
            lint.submit(text.clone(), vocabulary, disabled_rules, gector_sensitivity, rewrites);
            *mid_start = starts_mid_text(&pattern, &doc);
            *last_text = text;
        }
        let rects_start = Instant::now();
        let mut rect_reads = 0u32;
        let chars: &Vec<char> = last_chars;
        let mut squiggles = Vec::new();
        // Drop positions this change invalidated. A moved or resized field
        // moves every underline.
        let field = (el_rect.left, el_rect.top, el_rect.right, el_rect.bottom);
        if cache.field != field {
            cache.clear();
            cache.field = field;
        }
        match change {
            Change::Fresh | Change::Replaced => cache.clear(),
            Change::Edit(e) => cache.apply_edit(&e),
            Change::None => {}
        }
        // The anchor moved since the last poll: the view is scrolling. Don't
        // re-read every issue mid-scroll; the watcher hides the strips and
        // polls again once it settles.
        if cache.anchor.is_some() {
            rect_reads += 1;
            if cache.anchor_moved() {
                cache.clear();
                stats.polls += 1;
                stats.rect_reads += rect_reads;
                return (Vec::new(), "scroll-move", change);
            }
        }
        let mut fresh = 0u32;
        for issue in issues.iter() {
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
            let key = (issue.start, issue.end);
            let rects = match cache.rects.get(&key) {
                Some(r) => r.clone(),
                None => {
                    rect_reads += 1;
                    // A failed read (the app's ranges lag its text) is not
                    // cached, so the next poll tries again.
                    let Some((range, r)) = issue_rects(&doc, chars, issue) else { continue };
                    fresh += 1;
                    if cache.anchor.is_none() {
                        if let Some(f) = r.first() {
                            cache.anchor = Some(Anchor { range, key, x: f.0, y: f.1 });
                        }
                    }
                    cache.rects.insert(key, r.clone());
                    r
                }
            };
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
                    category: super::inline_types::Category::of(&issue.kind),
                    message: issue.message.clone(),
                    suggestions: issue.suggestions.clone(),
                    start: issue.start,
                    end: issue.end,
                    expected: expected.clone(),
                });
            }
        }
        // Every drawn issue came from the cache but the anchor was edited
        // away: adopt one of them so the next poll can still spot a scroll.
        if cache.anchor.is_none() {
            let pick = issues.iter().find_map(|i| {
                let key = (i.start, i.end);
                cache.rects.get(&key).and_then(|r| r.first().map(|f| (key, *f)))
            });
            if let Some((key, f)) = pick {
                rect_reads += 1;
                if let Some(range) = range_for(&doc, chars, key.0, key.1) {
                    cache.anchor = Some(Anchor { range, key, x: f.0, y: f.1 });
                    fresh += 1;
                }
            }
        }
        // Reading N issues' rects takes N cross-process calls, so the view can
        // scroll midway and the frame ends up describing two scroll positions
        // at once (underlines above the text or through words). Re-check the
        // anchor after any fresh read; if it moved, discard the frame.
        let mixed = fresh > 0 && {
            rect_reads += 1;
            cache.anchor_moved()
        };
        let rects_us = rects_start.elapsed().as_micros();
        stats.polls += 1;
        stats.read_us += read_us;
        stats.read_max_us = stats.read_max_us.max(read_us);
        stats.rects_us += rects_us;
        stats.rects_max_us = stats.rects_max_us.max(rects_us);
        stats.rect_reads += rect_reads;
        if mixed {
            cache.clear();
            return (Vec::new(), "scroll-move", change);
        }
        if squiggles.is_empty() {
            (squiggles, "no visible issue rects", change)
        } else {
            (squiggles, "active", change)
        }
    }
}

/// Replace the flagged char range in the focused field with the clicked
/// suggestion. Only the characters that differ are touched (`smallest_edit`):
/// that range is selected via UIA, the selection is confirmed, and the new
/// text goes in as one atomic SendInput batch (pasted when long). Typed text
/// replaces a selection, which keeps the app's undo stack. The popup is
/// WS_EX_NOACTIVATE, so the target field still owns focus.
fn apply_fix(
    automation: &IUIAutomation,
    start: usize,
    end: usize,
    expected: &str,
    replacement: &str,
) -> Result<(), String> {
    let began = Instant::now();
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

        let (from, to, insert) = super::fix_input::smallest_edit(expected, replacement);
        if from == to && insert.is_empty() {
            return Ok(()); // suggestion equals the text
        }
        let r = if from == to {
            insertion_point(&doc, &chars, start + from)
        } else {
            range_for(&doc, &chars, start + from, start + to)
        }
        .ok_or("could not build a verified range for the fix")?;
        let confirmed_ms = select_confirmed(&pattern, &doc, &r)?;

        let how = if insert.is_empty() {
            super::fix_input::delete_selection()?;
            "delete"
        } else if insert.chars().count() > super::fix_input::PASTE_OVER_CHARS {
            super::paste::paste_at_cursor(&insert)?;
            "paste"
        } else {
            super::fix_input::type_text(&insert)?;
            "typed"
        };
        // SendInput only queues the keys; the app types them later. Wait
        // until the field shows the new text, or a following fix (Fix all)
        // would move the selection while these keys are still queued and
        // they would land in the wrong word ("teh" -> "tihe").
        let landed_ms = wait_landed(&pattern, &landed_text(&chars, start, end, replacement));
        crate::logging::log_info(
            "inline_check",
            &format!(
                "fix applied: {} of {} chars changed ({how}), selection confirmed after {}, landed after {}, {}ms total",
                to - from,
                expected.chars().count(),
                confirmed_ms.map_or("no check".into(), |ms| format!("{ms}ms")),
                landed_ms.map_or("not seen".into(), |ms| format!("{ms}ms")),
                began.elapsed().as_millis()
            ),
        );
        match landed_ms {
            Some(_) => Ok(()),
            None => Err("the fix was sent but the field did not show it within 500ms".into()),
        }
    }
}

/// What the field must start with once a fix has landed: the text before it,
/// the replacement, then up to 16 chars of what followed. The tail matters:
/// without it a deletion ("um " -> "") is "seen" before its keys arrive, since
/// the text before it was already there.
fn landed_text(chars: &[char], start: usize, end: usize, replacement: &str) -> Vec<char> {
    let tail = &chars[end.min(chars.len())..];
    chars[..start]
        .iter()
        .copied()
        .chain(replacement.chars())
        .chain(tail.iter().copied().take(16))
        .collect()
}

/// A collapsed range at char `pos`, for a pure insertion. An empty range
/// can't be verified by its text, so check the char next to it instead
/// (both chars of a CRLF), then collapse onto `pos`.
fn insertion_point(doc: &IUIAutomationTextRange, chars: &[char], pos: usize) -> Option<IUIAutomationTextRange> {
    let crlf_at = |i: usize| chars.get(i) == Some(&'\r') && chars.get(i + 1) == Some(&'\n');
    let (r, at_end) = if pos > 0 {
        let n = if pos >= 2 && crlf_at(pos - 2) { 2 } else { 1 };
        (range_for(doc, chars, pos - n, pos)?, true)
    } else if pos < chars.len() {
        let n = if crlf_at(pos) { 2 } else { 1 };
        (range_for(doc, chars, pos, pos + n)?, false)
    } else {
        return range_for(doc, chars, pos, pos); // empty field: nothing to check against
    };
    unsafe {
        let anchor = r.Clone().ok()?;
        let (moving, to) = if at_end {
            (TextPatternRangeEndpoint_Start, TextPatternRangeEndpoint_End)
        } else {
            (TextPatternRangeEndpoint_End, TextPatternRangeEndpoint_Start)
        };
        r.MoveEndpointByRange(moving, &anchor, to).ok()?;
    }
    Some(r)
}

/// Poll the field until it starts with `want` (see `landed_text`). Returns how
/// long that took, or None after 500 ms.
unsafe fn wait_landed(pattern: &IUIAutomationTextPattern, want: &[char]) -> Option<u128> {
    let t0 = Instant::now();
    loop {
        if let Some(doc) = checkable_range(pattern) {
            if let Ok(t) = doc.GetText(MAX_TEXT) {
                if t.to_string().chars().take(want.len()).eq(want.iter().copied()) {
                    return Some(t0.elapsed().as_millis());
                }
            }
        }
        if t0.elapsed() > Duration::from_millis(500) {
            return None;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

/// Select `r` and wait until the app reports that exact selection (Chromium
/// applies UIA selections asynchronously). Never type into an unconfirmed
/// selection: the text would land in the wrong place. Returns how long it
/// took, or None if the app can't report its selection (then a short wait
/// stands in, as before).
unsafe fn select_confirmed(
    pattern: &IUIAutomationTextPattern,
    doc: &IUIAutomationTextRange,
    r: &IUIAutomationTextRange,
) -> Result<Option<u128>, String> {
    let t0 = Instant::now();
    r.Select().map_err(|e| format!("select failed: {e}"))?;
    let want = r.GetText(256).map(|t| t.to_string()).unwrap_or_default();
    let want_at = text_before(doc, r);
    let mut seen = String::from("no selection reported");
    for (i, delay) in [0u64, 25, 50, 100, 200].into_iter().enumerate() {
        std::thread::sleep(Duration::from_millis(delay));
        let sel = match pattern.GetSelection() {
            Ok(s) => s,
            Err(_) if i == 0 => {
                std::thread::sleep(Duration::from_millis(40));
                return Ok(None);
            }
            Err(_) => continue,
        };
        let cur = if sel.Length().ok() == Some(1) { sel.GetElement(0).ok() } else { None };
        if let Some(cur) = cur {
            let exact = r.CompareEndpoints(TextPatternRangeEndpoint_Start, &cur, TextPatternRangeEndpoint_Start) == Ok(0)
                && r.CompareEndpoints(TextPatternRangeEndpoint_End, &cur, TextPatternRangeEndpoint_End) == Ok(0);
            if exact {
                return Ok(Some(t0.elapsed().as_millis()));
            }
            // Rich-text editors (ProseMirror: the Claude chat box) can report
            // the end of a paragraph as a different position than the one we
            // selected, though it is the same place in the text. What
            // matters is the same text at the same offset.
            let got = cur.GetText(256).map(|t| t.to_string()).unwrap_or_default();
            let got_at = text_before(doc, &cur);
            if got == want && got_at.is_some() && got_at == want_at {
                return Ok(Some(t0.elapsed().as_millis()));
            }
            seen = format!("selected {got:?} after {got_at:?} chars");
        }
        // Lost (the app or the user moved the caret): ask again.
        if delay >= 50 {
            let _ = r.Select();
        }
    }
    Err(format!(
        "the selection never landed on the text to fix (wanted {want:?} after {want_at:?} chars, {seen})"
    ))
}

/// Chars of `doc` before the start of `r`, or None if UIA can't tell.
unsafe fn text_before(doc: &IUIAutomationTextRange, r: &IUIAutomationTextRange) -> Option<usize> {
    let head = doc.Clone().ok()?;
    head.MoveEndpointByRange(TextPatternRangeEndpoint_End, r, TextPatternRangeEndpoint_Start).ok()?;
    Some(head.GetText(MAX_TEXT).ok()?.to_string().chars().count())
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

/// True when `range` starts after the start of the whole document.
unsafe fn starts_mid_text(pattern: &IUIAutomationTextPattern, range: &IUIAutomationTextRange) -> bool {
    let Ok(doc) = pattern.DocumentRange() else { return false };
    range.CompareEndpoints(TextPatternRangeEndpoint_Start, &doc, TextPatternRangeEndpoint_Start).map_or(false, |d| d > 0)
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

/// The offsets of chars `start..end` in each unit a UIA provider may move
/// TextUnit_Character by, most likely first, without repeats: chars with CRLF
/// as one (WPF/RichEdit), plain chars, graphemes (Chromium: "❤️" is one), and
/// UTF-16 units with and without CRLF as one (Win32 edits: "😀" is two).
#[cfg(test)]
fn offset_candidates(chars: &[char], start: usize, end: usize) -> Vec<(usize, usize)> {
    let mut out = char_candidates(chars, start, end);
    out.extend(unit_candidates(chars, start, end, &out));
    out
}

/// The char offsets: CRLF as one first, then raw. Cheap, and right for most apps.
fn char_candidates(chars: &[char], start: usize, end: usize) -> Vec<(usize, usize)> {
    let (cs, ce) = (crlf_pairs_before(chars, start), crlf_pairs_before(chars, end));
    let mut out = vec![(start - cs, end - ce)];
    if cs != 0 || ce != 0 {
        out.push((start, end));
    }
    out
}

/// Grapheme and UTF-16 offsets not already in `tried`. Costs a pass over the
/// text, so `range_for` only asks once the char offsets failed.
fn unit_candidates(chars: &[char], start: usize, end: usize, tried: &[(usize, usize)]) -> Vec<(usize, usize)> {
    use unicode_segmentation::UnicodeSegmentation;
    let graphemes = |i: usize| chars[..i].iter().collect::<String>().graphemes(true).count();
    let utf16 = |i: usize| chars[..i].iter().map(|c| c.len_utf16()).sum::<usize>();
    let (cs, ce) = (crlf_pairs_before(chars, start), crlf_pairs_before(chars, end));
    let mut out: Vec<(usize, usize)> = Vec::new();
    for c in [
        (graphemes(start), graphemes(end)),
        (utf16(start) - cs, utf16(end) - ce),
        (utf16(start), utf16(end)),
    ] {
        if !tried.contains(&c) && !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

/// Build a UIA range for chars `start..end`, verified by reading the range's
/// text back and comparing to what we flagged. Tries the char offsets first,
/// then (only if those fail) grapheme and UTF-16 offsets; the read-back keeps
/// a wrong guess from being used.
fn range_for(
    doc: &IUIAutomationTextRange,
    chars: &[char],
    start: usize,
    end: usize,
) -> Option<IUIAutomationTextRange> {
    let expected: String = chars.get(start..end)?.iter().collect();
    let try_at = |(s, e): (usize, usize)| unsafe {
        let r = doc.Clone().ok()?;
        r.MoveEndpointByRange(TextPatternRangeEndpoint_End, doc, TextPatternRangeEndpoint_Start).ok()?;
        r.MoveEndpointByUnit(TextPatternRangeEndpoint_Start, TextUnit_Character, s as i32).ok()?;
        r.MoveEndpointByUnit(TextPatternRangeEndpoint_End, TextUnit_Character, (e - s) as i32).ok()?;
        (r.GetText(256).ok()?.to_string() == expected).then_some(r)
    };
    let tried = char_candidates(chars, start, end);
    tried.iter().copied().find_map(&try_at)
        .or_else(|| unit_candidates(chars, start, end, &tried).into_iter().find_map(&try_at))
}

/// Map one issue's char range to its visible screen rectangles, plus the
/// range itself (kept as the scroll anchor).
fn issue_rects(
    doc: &IUIAutomationTextRange,
    chars: &[char],
    issue: &proofread::ProofIssue,
) -> Option<(IUIAutomationTextRange, Vec<Rect4>)> {
    let r = range_for(doc, chars, issue.start, issue.end)?;
    let rects = unsafe { r.GetBoundingRectangles().ok().map(read_rects)? };
    Some((r, rects))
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

/// The exe name, cached per pid: opening the process on every poll was a
/// syscall pair 16 times a second.
fn process_name(pid: u32) -> String {
    thread_local! {
        static NAMES: std::cell::RefCell<HashMap<u32, String>> = Default::default();
    }
    NAMES.with(|n| {
        let mut n = n.borrow_mut();
        if let Some(name) = n.get(&pid) {
            return name.clone();
        }
        // Pids get reused; a small cap keeps a stale name from living forever.
        if n.len() > 64 {
            n.clear();
        }
        let name = read_process_name(pid);
        if !name.is_empty() {
            n.insert(pid, name.clone());
        }
        name
    })
}

fn read_process_name(pid: u32) -> String {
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
    use super::*;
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
        let form = "Add-Type -A PresentationFramework; $w=New-Object Windows.Window; $w.Width=700; $w.Height=200; $w.Topmost=$true; $t=New-Object Windows.Controls.TextBox; $t.FontSize=20; $t.Text='I has teh apple and a apple.'; $w.Content=$t; $w.Add_ContentRendered({$w.Activate(); [void]$t.Focus()}); [void]$w.ShowDialog()";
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


    /// Test-only: Edge hands the launch over to another process, so kill
    /// every chrome.exe using the throwaway profile, then delete it.
    fn kill_browser_profile(profile: &std::path::Path) {
        let script = format!(
            "Get-CimInstance Win32_Process -Filter \"name='chrome.exe'\" | Where-Object {{ $_.CommandLine -like '*{}*' }} | ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }}",
            profile.file_name().unwrap().to_string_lossy()
        );
        let _ = std::process::Command::new("powershell").args(["-NoProfile", "-Command", &script]).output();
        std::thread::sleep(std::time::Duration::from_millis(500));
        let _ = std::fs::remove_dir_all(profile);
    }

    /// Test-only: put the process's visible top-level window in front. A
    /// background process may not take the foreground, so borrow the input
    /// queue of the window that has it.
    fn bring_to_front(pid: u32) -> HWND {
        use windows::Win32::Foundation::{BOOL, LPARAM};
        use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
        use windows::Win32::UI::WindowsAndMessaging::{
            BringWindowToTop, EnumWindows, IsWindowVisible, SetForegroundWindow, ShowWindow, SW_RESTORE,
        };
        unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
            let want = &mut *(lp.0 as *mut (u32, HWND));
            let mut p = 0u32;
            GetWindowThreadProcessId(h, Some(&mut p));
            let mut cls = [0u16; 64];
            let n = windows::Win32::UI::WindowsAndMessaging::GetClassNameW(h, &mut cls).max(0) as usize;
            let main = String::from_utf16_lossy(&cls[..n]).starts_with("Chrome_WidgetWin");
            if p == want.0 && main && IsWindowVisible(h).as_bool() {
                want.1 = h;
                return false.into();
            }
            true.into()
        }
        unsafe {
            let mut want = (pid, HWND::default());
            let _ = EnumWindows(Some(each), LPARAM(&mut want as *mut _ as isize));
            let target = want.1;
            assert!(!target.is_invalid(), "no window for pid {pid}");
            let fg_thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
            let me = GetCurrentThreadId();
            let _ = AttachThreadInput(me, fg_thread, true);
            let _ = ShowWindow(target, SW_RESTORE);
            let _ = BringWindowToTop(target);
            let _ = SetForegroundWindow(target);
            let _ = AttachThreadInput(me, fg_thread, false);
            target
        }
    }

    /// Test-only: give keyboard focus to the edit box in `top` whose text
    /// starts with `prefix` (skips the browser's address bar).
    fn focus_edit_with_text(top: HWND, prefix: &str) {
        use windows::Win32::UI::Accessibility::{UIA_ControlTypePropertyId, UIA_EditControlTypeId};
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
            crate::system::chromium_a11y::wake(top);
            let cond = uia
                .CreatePropertyCondition(UIA_ControlTypePropertyId, &windows::core::VARIANT::from(UIA_EditControlTypeId.0))
                .unwrap();
            for _ in 0..25 {
                std::thread::sleep(std::time::Duration::from_millis(200));
                let Ok(root) = uia.ElementFromHandle(top) else { continue };
                let Ok(all) = root.FindAll(TreeScope_Descendants, &cond) else { continue };
                for i in 0..all.Length().unwrap_or(0) {
                    let Ok(el) = all.GetElement(i) else { continue };
                    let Ok(tp) = el.GetCurrentPattern(UIA_TextPatternId).and_then(|p| p.cast::<IUIAutomationTextPattern>()) else { continue };
                    if tp.DocumentRange().and_then(|r| r.GetText(200)).is_ok_and(|t| t.to_string().trim_start_matches(|c: char| c.is_whitespace() || c == '\u{fffc}').starts_with(prefix)) {
                        el.SetFocus().unwrap();
                        return;
                    }
                }
            }
            let root = uia.ElementFromHandle(top);
            // A contenteditable box may expose no text until it has focus:
            // focus the one unnamed edit box (callers re-check the text).
            if let Some(all) = root.as_ref().ok().and_then(|r| r.FindAll(TreeScope_Descendants, &cond).ok()) {
                let unnamed: Vec<IUIAutomationElement> = (0..all.Length().unwrap_or(0))
                    .filter_map(|i| all.GetElement(i).ok())
                    .filter(|e| e.CurrentName().is_ok_and(|n| n.is_empty()))
                    .collect();
                if let [only] = unnamed.as_slice() {
                    only.SetFocus().unwrap();
                    return;
                }
            }
            let name = root.as_ref().ok().and_then(|r| r.CurrentName().ok()).map(|n| n.to_string());
            let edits: Vec<String> = root
                .ok()
                .and_then(|r| r.FindAll(TreeScope_Descendants, &cond).ok())
                .map(|all| {
                    (0..all.Length().unwrap_or(0))
                        .filter_map(|i| all.GetElement(i).ok()?.CurrentName().ok().map(|n| n.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            panic!("no edit box starting with {prefix:?}; window {top:?} {name:?}, edits {edits:?}");
        }
    }

    /// Apply fixes the way a popup click does, reading offsets from the live text.
    fn apply_fixes_to_focused_field() -> String {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
            let fix = |expected: &str, replacement: &str| {
                let text: Vec<char> = super::focused_field_text().unwrap().chars().collect();
                let s: String = text.iter().collect();
                let at = s.find(expected).unwrap_or_else(|| panic!("{expected:?} not in {s:?}"));
                let start = s[..at].chars().count();
                super::apply_fix(&uia, start, start + expected.chars().count(), expected, replacement).unwrap();
                std::thread::sleep(std::time::Duration::from_millis(400));
            };
            // Never touch whatever else has focus: act only on the test field.
            let first = super::focused_field_text();
            assert_eq!(first.as_deref().map(str::trim_end), Some("I has teh apple and a apple."), "the test field does not have focus");
            fix("teh", "the"); // two letters retyped
            fix("a apple.", "an apple."); // pure insertion
            fix("I has", "I have, after a great deal of careful thought,"); // > 40 chars: pasted
            fix(" and an apple", ""); // pure deletion
            super::focused_field_text().unwrap().trim_end().to_string()
        }
    }

    /// `cargo test --lib fixes_land -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn fixes_land_in_a_web_textarea() {
        let profile = std::env::temp_dir().join(format!("sv-fix-test-{}", std::process::id()));
        let mut edge = std::process::Command::new(r"C:\Program Files\Google\Chrome\Application\chrome.exe")
            .arg(format!("--user-data-dir={}", profile.display()))
            .args(["--no-first-run", "--no-default-browser-check", "--new-window", "--incognito"])
            .arg("data:text/html,<textarea autofocus cols=60 rows=5>I has teh apple and a apple.</textarea>")
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_secs(5));
        let top = bring_to_front(edge.id());
        focus_edit_with_text(top, "I has teh apple");
        std::thread::sleep(std::time::Duration::from_millis(500));
        let got = std::panic::catch_unwind(apply_fixes_to_focused_field);
        kill_browser_profile(&profile);
        let _ = edge.kill();
        assert_eq!(got.unwrap(), "I have, after a great deal of careful thought, the apple.");
    }

    /// The Claude chat box (a rich-text editor): "ok" -> "okay" and "ok" ->
    /// "OK" both failed with "the selection never landed". Both edits reach
    /// the end of the text. `cargo test --no-default-features --lib
    /// fixes_land_at_the_end -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn fixes_land_at_the_end_of_a_rich_text_box() {
        let profile = std::env::temp_dir().join(format!("sv-fix-test-ce-{}", std::process::id()));
        let mut edge = std::process::Command::new(r"C:\Program Files\Google\Chrome\Application\chrome.exe")
            .arg(format!("--user-data-dir={}", profile.display()))
            .args(["--no-first-run", "--no-default-browser-check", "--new-window", "--incognito"])
            // ProseMirror (the Claude chat box) ends each paragraph with a
            // trailing <br class="ProseMirror-trailingBreak">.
            .arg("data:text/html,<div contenteditable role=textbox style='width:400px;border:1px solid'><p>ok<br class=ProseMirror-trailingBreak></p></div>")
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_secs(5));
        let top = bring_to_front(edge.id());
        focus_edit_with_text(top, "ok");
        std::thread::sleep(std::time::Duration::from_millis(500));
        let got = std::panic::catch_unwind(|| unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
            let raw = || super::focused_field_text().unwrap();
            let now = || raw().trim().to_string();
            println!("field text: {:?}", raw());
            assert_eq!(now(), "ok", "the test field does not have focus");
            let at = |w: &str| {
                let t = raw();
                t[..t.find(w).unwrap()].chars().count()
            };
            let s = at("ok");
            let a = super::apply_fix(&uia, s, s + 2, "ok", "okay"); // insertion at the very end
            std::thread::sleep(std::time::Duration::from_millis(400));
            let after_a = now();
            let s = at("okay");
            let b = super::apply_fix(&uia, s, s + 4, "okay", "OK"); // the whole text
            std::thread::sleep(std::time::Duration::from_millis(400));
            (a, after_a, b, now())
        });
        kill_browser_profile(&profile);
        let _ = edge.kill();
        let (a, after_a, b, end) = got.unwrap();
        println!("okay: {a:?} -> {after_a:?}; OK: {b:?} -> {end:?}");
        assert_eq!((a, after_a.as_str(), b, end.as_str()), (Ok(()), "okay", Ok(()), "OK"));
    }

}

// Review #30: apps count text in different units; each unit's offset of a
// word after an emoji must be among the candidates range_for tries.
#[cfg(test)]
mod offset_unit_tests {
    use super::offset_candidates;

    fn span(text: &str, word: &str) -> (Vec<char>, usize, usize) {
        let chars: Vec<char> = text.chars().collect();
        let start = text[..text.find(word).unwrap()].chars().count();
        (chars, start, start + word.chars().count())
    }

    #[test]
    fn chromium_counts_an_emoji_as_one_unit() {
        // "❤️" is 2 chars (heart + variation selector) but 1 grapheme.
        let (chars, s, e) = span("Thanks ❤️ see you tomorow", "tomorow");
        assert!(offset_candidates(&chars, s, e).contains(&(s - 1, e - 1)));
    }

    #[test]
    fn windows_text_boxes_count_utf16_units() {
        // "😀" is 1 char but 2 UTF-16 units.
        let (chars, s, e) = span("Nice 😀 see you tomorow", "tomorow");
        assert!(offset_candidates(&chars, s, e).contains(&(s + 1, e + 1)));
    }

    #[test]
    fn plain_text_tries_only_the_char_offset() {
        let (chars, s, e) = span("see you tomorow", "tomorow");
        assert_eq!(offset_candidates(&chars, s, e), vec![(s, e)]);
    }

    // Safety of #30: whatever resolved before still resolves to the same range,
    // because the old candidates (CRLF-collapsed, then raw) stay first, in order.
    #[test]
    fn the_old_candidates_always_come_first() {
        let pieces = ["a", "b", " ", ".", "\r\n", "\n", "é", "e\u{301}", "😀", "❤️", "ক্ষ", "👍🏽"];
        let mut seed = 0x2545_f491_u64;
        let mut rnd = |n: usize| { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; (seed % n as u64) as usize };
        for _ in 0..20_000 {
            let text: String = (0..rnd(14) + 1).map(|_| pieces[rnd(pieces.len())]).collect();
            let chars: Vec<char> = text.chars().collect();
            let s = rnd(chars.len() + 1);
            let e = s + rnd(chars.len() - s + 1);
            let (cs, ce) = (super::crlf_pairs_before(&chars, s), super::crlf_pairs_before(&chars, e));
            let mut old = vec![(s - cs, e - ce)];
            if cs != 0 || ce != 0 { old.push((s, e)); }
            let new = offset_candidates(&chars, s, e);
            assert_eq!(&new[..old.len()], &old[..], "text {text:?} span {s}..{e}");
        }
    }

    #[test]
    fn crlf_collapsed_comes_first() {
        let (chars, s, e) = span("line one\r\nsee tomorow", "tomorow");
        assert_eq!(offset_candidates(&chars, s, e)[0], (s - 1, e - 1));
        assert!(offset_candidates(&chars, s, e).contains(&(s, e)));
    }
}

#[cfg(test)]
mod landed_tests {
    use super::landed_text;

    fn want(text: &str, from: &str, to: &str) -> String {
        let chars: Vec<char> = text.chars().collect();
        let start = text[..text.find(from).unwrap()].chars().count();
        landed_text(&chars, start, start + from.chars().count(), to).into_iter().collect()
    }

    #[test]
    fn a_deletion_is_not_seen_before_the_text_after_it_moves_up() {
        // Old check wanted only "" here, which the unchanged text already matched.
        assert_eq!(want("um I has teh apple", "um ", ""), "I has teh apple");
    }

    #[test]
    fn the_text_after_the_fix_is_checked_up_to_16_chars() {
        assert_eq!(want("I has teh apple and a long tail here", "teh", "the"), "I has the apple and a lon");
    }
}

#[cfg(test)]
mod screen_reader_tests {
    use super::*;

    #[test]
    fn a_running_screen_reader_keeps_the_flag_on_after_a_crash() {
        let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(running_screen_reader(names(&["explorer.exe", "Narrator.exe"])), Some("narrator.exe".into()));
        assert_eq!(running_screen_reader(names(&["nvda.exe"])), Some("nvda.exe".into()));
        assert_eq!(running_screen_reader(names(&["chrome.exe", "silent-voice.exe"])), None);
    }
}

#[cfg(test)]
mod slow_app_tests {
    use super::*;

    #[test]
    fn three_slow_checks_in_a_row_pause_the_app_and_the_pause_doubles() {
        let mut s = SlowApps::default();
        let t = Instant::now();
        let slow = Duration::from_millis(800);
        assert_eq!(s.record("x.exe", slow, t), None);
        assert_eq!(s.record("x.exe", slow, t), None);
        assert_eq!(s.record("x.exe", slow, t), Some(SLOW_PAUSE));
        assert!(s.paused("x.exe", t + Duration::from_secs(29)));
        assert!(!s.paused("x.exe", t + Duration::from_secs(31)));
        assert!(!s.paused("other.exe", t));
        for _ in 0..2 {
            s.record("x.exe", slow, t);
        }
        assert_eq!(s.record("x.exe", slow, t), Some(SLOW_PAUSE * 2));
    }

    #[test]
    fn one_fast_check_resets_the_strikes() {
        let mut s = SlowApps::default();
        let t = Instant::now();
        let slow = Duration::from_millis(800);
        s.record("x.exe", slow, t);
        s.record("x.exe", slow, t);
        s.record("x.exe", Duration::from_millis(20), t);
        assert_eq!(s.record("x.exe", slow, t), None);
    }
}
