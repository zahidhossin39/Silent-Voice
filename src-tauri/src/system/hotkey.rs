use crate::audio::capture::{self, Recorder};
use crate::history::{self, HistoryEntry};
use crate::llm::openai;
use crate::logging;
use crate::models::registry;
use crate::system::{foreground, overlay, paste, textfmt};
use crate::transcription::whisper;
use crate::AppState;
use serde::Serialize;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::Shortcut;
#[cfg(windows)]
use tauri_plugin_global_shortcut::Code;

/// A press-release shorter than this counts as a "tap" (vs. push-to-talk hold).
const TAP_MS: u64 = 300;
/// A second press within this window after a tap locks recording on.
const DOUBLE_TAP_WINDOW_MS: u64 = 450;

/// Resolve how many CPU threads inference should use.
///
/// Balanced default is one thread per PHYSICAL core: on-device benchmarks show
/// going up to the logical (hyperthread) count is within measurement noise, so
/// physical cores get the speed without the extra power/heat under multitasking.
/// - high_performance OFF → one thread per physical core, capped at 8.
/// - high_performance ON  → the user's chosen `performance_threads`, allowed up
///   to the LOGICAL core count for those who want to try; 0 means "auto" = all
///   logical cores. Shared by STT (whisper) and sherpa TTS.
pub fn resolve_thread_count(high_performance: bool, performance_threads: u32) -> u32 {
    let physical = (super::hardware::physical_core_count().max(1)) as u32;
    let logical = (super::hardware::logical_core_count().max(physical as usize)) as u32;
    let default = physical.clamp(2, 8);
    if !high_performance {
        return default;
    }
    if performance_threads == 0 {
        logical.clamp(default, 16)
    } else {
        performance_threads.clamp(2, logical)
    }
}

/// Log + surface a pipeline error in one step so failures always leave a trace
/// in %APPDATA%/SilentVoice/logs even if the UI wasn't watching.
fn report_error(app: &AppHandle, context: &str, msg: &str) {
    logging::log_error(context, msg);
    let _ = app.emit("pipeline://error", msg.to_string());
    // Also on screen: the dashboard is usually closed to the tray. Paste
    // messages already say what to do (press Ctrl+V); real failures offer the logs.
    match context {
        "copied" => crate::system::notice::show(app, "Text copied instead", msg, ""),
        // The raw text still pasted; only the AI step was skipped.
        "ai-mode" => crate::system::notice::show(app, "Pasted without AI mode", msg, "logs"),
        _ => crate::system::notice::show(app, "Dictation didn't work", msg, "logs"),
    }
}

#[derive(Serialize, Clone)]
pub struct PipelineState {
    pub state: String, // "recording" | "processing" | "idle"
}

/// Small models often wrap their answer in a chatty preamble or quotes despite
/// being told not to. Conservatively strip a leading "Here is …:" line and a
/// single pair of surrounding quotes so only the clean result gets pasted.
fn tidy_ai_output(s: &str) -> String {
    let mut text = s.trim().to_string();

    // Drop a short leading preface line that ends with a colon, e.g.
    // "Here is the cleaned text:" or "Sure, here's the rewritten version:".
    if let Some((first, rest)) = text.split_once('\n') {
        let f = first.trim();
        let low = f.to_lowercase();
        let looks_preface = f.ends_with(':')
            && f.chars().count() < 70
            && (low.starts_with("here is")
                || low.starts_with("here's")
                || low.starts_with("sure")
                || low.starts_with("okay")
                || low.starts_with("certainly")
                || low.contains("cleaned")
                || low.contains("rewritten")
                || low.contains("following"));
        if looks_preface {
            text = rest.trim().to_string();
        }
    }

    // Strip one pair of matching surrounding quotes. Indexed by CHAR, not byte:
    // the old guard checked byte length before taking chars, so a single
    // multi-byte character passed a `len() >= 2` test with only one char in it
    // and `count() - 2` was one underflow away. It never fired because no
    // one-char string can match a quote pair, but that is luck, not design.
    let chars: Vec<char> = text.chars().collect();
    if chars.len() >= 2 {
        let first = chars[0];
        let last = chars[chars.len() - 1];
        let pair = matches!((first, last), ('"', '"') | ('\'', '\'') | ('“', '”'));
        if pair {
            let inner: String = chars[1..chars.len() - 1].iter().collect();
            if !inner.contains(first) {
                text = inner.trim().to_string();
            }
        }
    }

    text
}

/// Apply the user's text-replacement snippets to a transcript. Each pair is a
/// spoken trigger and the text to substitute for it (e.g. "my email" →
/// "a@b.com"). Matching is case-insensitive. Longer triggers are applied first
/// so a more specific phrase wins over a shorter one it contains.
pub(crate) fn apply_replacements(text: &str, pairs: &[(String, String)]) -> String {
    let mut ordered: Vec<&(String, String)> = pairs
        .iter()
        .filter(|(t, _)| !t.trim().is_empty())
        .collect();
    ordered.sort_by_key(|(t, _)| std::cmp::Reverse(t.trim().chars().count()));

    let mut out = text.to_string();
    for (trigger, replacement) in ordered {
        out = replace_case_insensitive(&out, trigger.trim(), replacement);
    }
    out
}

/// Replace every case-insensitive occurrence of `needle` in `haystack`.
/// Byte offsets are taken from the ORIGINAL string (not the lowercased copy)
/// so slicing stays valid; for ASCII triggers — the overwhelmingly common
/// case for dictation snippets — lowercasing preserves byte length exactly.
fn replace_case_insensitive(haystack: &str, needle: &str, replacement: &str) -> String {
    if needle.is_empty() {
        return haystack.to_string();
    }
    let hay_lower = haystack.to_lowercase();
    let need_lower = needle.to_lowercase();
    // If lowercasing shifted byte lengths (non-ASCII), fall back to a plain
    // case-sensitive replace to avoid slicing at an invalid boundary.
    if hay_lower.len() != haystack.len() || need_lower.len() != needle.len() {
        return haystack.replace(needle, replacement);
    }

    let mut result = String::with_capacity(haystack.len());
    let mut last = 0usize;
    let mut search_from = 0usize;
    // Whole words only: "unslop" must not fire inside "unsloppy", nor "tax"
    // inside "taxes". Only checked where the trigger itself starts/ends with a
    // letter or digit, so triggers like "c++" still match.
    let word_char = |c: Option<char>| c.map_or(false, |c| c.is_alphanumeric());
    let check_start = word_char(needle.chars().next());
    let check_end = word_char(needle.chars().last());
    while let Some(rel) = hay_lower[search_from..].find(&need_lower) {
        let idx = search_from + rel;
        let end = idx + need_lower.len();
        if (check_start && word_char(haystack[..idx].chars().last()))
            || (check_end && word_char(haystack[end..].chars().next()))
        {
            search_from = idx + haystack[idx..].chars().next().map_or(1, |c| c.len_utf8());
            continue;
        }
        result.push_str(&haystack[last..idx]);
        result.push_str(replacement);
        let mut after = end;
        // Whisper closes a lone trigger with punctuation ("my email" → "My
        // email."): drop it only when it ends the whole text, so the value pastes
        // alone. A "?" and anything mid-sentence ("my email, then…") stay.
        let tail = &haystack[after..];
        let closing = tail.trim_start_matches(['.', ',', ';', ':']);
        if closing.len() < tail.len() && closing.trim().is_empty() {
            after = haystack.len() - closing.len();
        }
        last = after;
        search_from = last;
    }
    result.push_str(&haystack[last..]);
    result
}

#[cfg(test)]
mod replacement_tests {
    use super::apply_replacements;

    // Review #58: "İ" is 2 bytes but lowercases to 3 ("i" + a combining dot), so
    // the end of a match used to land inside a character and panic.
    #[test]
    fn a_trigger_whose_lowercase_is_longer_never_panics() {
        let p = vec![("İ".to_string(), "I".to_string())];
        assert_eq!(apply_replacements("x i\u{307} y", &p), "x i\u{307} y");
        // A non-ASCII text takes the plain (case-sensitive) path and still works.
        let p = vec![("İstanbul".to_string(), "Istanbul".to_string())];
        assert_eq!(apply_replacements("I flew to İstanbul.", &p), "I flew to Istanbul.");
    }

    #[test]
    fn whole_words_only() {
        let p = vec![("unslop".to_string(), "/Unslop".to_string()), ("tax".to_string(), "task".to_string())];
        assert_eq!(apply_replacements("Use unsloppy scale.", &p), "Use unsloppy scale.");
        assert_eq!(apply_replacements("Use unslop now", &p), "Use /Unslop now");
        assert_eq!(apply_replacements("Unslop.", &p), "/Unslop");
        assert_eq!(apply_replacements("pay taxes, add tax", &p), "pay taxes, add task");
        let c = vec![("c++".to_string(), "C++".to_string())];
        assert_eq!(apply_replacements("I like c++ a lot", &c), "I like C++ a lot");
    }

    fn pairs() -> Vec<(String, String)> {
        vec![("my email".into(), "a@b.com".into())]
    }

    #[test]
    fn strips_trailing_period_whisper_adds() {
        // Whisper capitalizes + adds a period to the standalone utterance.
        assert_eq!(apply_replacements("My email.", &pairs()), "a@b.com");
    }

    #[test]
    fn strips_trailing_comma() {
        assert_eq!(apply_replacements("my email,", &pairs()), "a@b.com");
    }

    #[test]
    fn leaves_following_words_intact() {
        assert_eq!(
            apply_replacements("send my email to John", &pairs()),
            "send a@b.com to John"
        );
    }

    // Review #25: only the full stop/comma closing the whole dictation goes.
    #[test]
    fn keeps_a_question_mark_or_mid_sentence_punctuation() {
        assert_eq!(apply_replacements("What is my email?", &pairs()), "What is a@b.com?");
        assert_eq!(apply_replacements("send it to my email, then call me", &pairs()), "send it to a@b.com, then call me");
        assert_eq!(apply_replacements("That is my email. Thanks", &pairs()), "That is a@b.com. Thanks");
    }

    #[test]
    fn no_punctuation_unchanged() {
        assert_eq!(apply_replacements("my email", &pairs()), "a@b.com");
    }
}

#[derive(Serialize, Clone)]
pub struct PipelineResult {
    pub id: i64,
    pub raw_text: String,
    pub processed_text: String,
    pub mode_id: String,
    pub model_id: String,
    pub duration_ms: i64,
    pub audio_ms: Option<i64>,
    pub audio_file: Option<String>,
    pub speak_ms: Option<i64>,
    pub app: Option<String>,
}

fn emit_state(app: &AppHandle, state: &str) {
    let _ = app.emit("pipeline://state", PipelineState { state: state.into() });
}

/// The pipeline finished (successfully or not) and the pill returns to idle.
/// Also starts the pill's auto-hide countdown (no-op unless the user turned
/// that setting on).
fn go_idle(app: &AppHandle) {
    emit_state(app, "idle");
    overlay::schedule_autohide(app);
}

/// Hotkey pressed. Behavior:
///  - idle → start recording (push-to-talk begins)
///  - recording + this press is the second tap of a double-tap → lock recording on
///  - recording locked → stop & process (single press ends a locked session)
/// OS key-repeat presses (key held down) are filtered via `key_down`.
pub fn on_pressed(app: &AppHandle) {
    let state = app.state::<AppState>();
    let toggle_mode = state
        .config
        .lock()
        .map(|c| c.toggle_mode)
        .unwrap_or(true);

    // Tap bookkeeping — and early exits for repeat/locked cases.
    {
        let mut tap = match state.tap.lock() {
            Ok(t) => t,
            Err(_) => return,
        };
        if tap.key_down {
            return; // OS auto-repeat while held — not a new press
        }
        tap.key_down = true;
        tap.press_seq += 1;
        tap.press_at = Some(Instant::now());

        if tap.locked {
            // Single press while locked → stop and process.
            tap.locked = false;
            tap.last_tap_at = None;
            tap.ignore_release = true;
            drop(tap);
            finalize_recording(app.clone());
            return;
        }

        let recording = state
            .recorder
            .lock()
            .map(|s| s.is_some())
            .unwrap_or(false);
        if recording {
            // Recording is still running from a recent quick tap. If this
            // press lands inside the double-tap window → lock recording on.
            if toggle_mode {
                if let Some(last) = tap.last_tap_at {
                    if last.elapsed() < Duration::from_millis(DOUBLE_TAP_WINDOW_MS) {
                        tap.locked = true;
                        tap.last_tap_at = None;
                        tap.ignore_release = true;
                    }
                }
            }
            return;
        }
    }

    start_capture(app);
}

/// Begin capturing (no tap bookkeeping). Shared by the hotkey path and the
/// tray-menu record toggle.
pub fn start_capture(app: &AppHandle) {
    let state = app.state::<AppState>();

    // First-run guard: refuse to record into a dead pipeline when no local
    // speech model is selected yet. Bring the dashboard forward and say why,
    // instead of failing with a raw error only after the user has spoken.
    {
        let (model_id, stt_source) = state
            .config
            .lock()
            .map(|c| (c.model_id.clone(), c.stt_source.clone()))
            .unwrap_or_default();
        if stt_source != "cloud" && model_id.trim().is_empty() {
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.show();
                let _ = win.unminimize();
                let _ = win.set_focus();
            }
            report_error(
                app,
                "stt",
                "No voice model is selected. Open the Model Store and select (or download) one to start dictating.",
            );
            return;
        }
    }

    // Remember which app the user is dictating into (per-app profiles). The
    // window itself is taken at release, into this dictation's Target.
    // Always overwritten: an unreadable app must not leave the last
    // dictation's app behind (Target::capture then asks again at release).
    if let Ok(mut a) = state.active_app.lock() {
        *a = foreground::foreground_app().unwrap_or_default();
    }

    let (device, chunk_cfg) = match state.config.lock() {
        Ok(cfg) => {
            let dev = cfg.audio_device.clone();
            // English only: elsewhere no punctuation model repairs the
            // pause-broken sentences, so one full pass reads better.
            let should_spawn = cfg.chunk_on_silence
                && cfg.stt_source == "local"
                && english_text(&cfg.language, &cfg.model_id)
                && registry::vad_dir().join("silero_vad.onnx").exists();
            let chunk_cfg = if should_spawn {
                let threads = resolve_thread_count(cfg.high_performance, cfg.performance_threads);
                Some(crate::audio::segmenter::ChunkCfg {
                    model_id: cfg.model_id.clone(),
                    language: cfg.language.clone(),
                    vocabulary: cfg.vocabulary.clone(),
                    use_vocabulary: cfg.use_vocabulary,
                    use_gpu: cfg.use_gpu,
                    threads,
                    input_sensitivity: cfg.input_sensitivity,
                })
            } else {
                None
            };
            (dev, chunk_cfg)
        }
        Err(_) => (None, None),
    };

    let mut slot = match state.recorder.lock() {
        Ok(s) => s,
        Err(_) => return,
    };
    if slot.is_some() {
        return;
    }
    match Recorder::start(device) {
        Ok(rec) => {
            let level = rec.level_handle();
            let generation = state.segmenter.reset();
            if let Some(cfg) = chunk_cfg {
                // Load it now (~400 ms cold) so release doesn't pay for it.
                std::thread::spawn(crate::system::sherpa_stt::warm_punct);
                crate::audio::segmenter::spawn(
                    app.clone(),
                    state.segmenter.clone(),
                    cfg,
                    generation,
                );
            }
            *slot = Some(rec);
            grab_escape(app, true);
            beep(app, true);

            // If idle-unload may have dropped the model, start reloading it now
            // so it's warm by the time the key is released. A no-op when loaded.
            let unload_on = state.config.lock().map_or(false, |c| c.model_unload_minutes > 0);
            if unload_on {
                let warm_app = app.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = whisper::preload(&warm_app).await;
                });
            }
            overlay::show_overlay(app);
            overlay::mark_active(app); // cancel any pending auto-hide from before
            emit_state(app, "recording");

            // Stream live mic loudness to the pill/waveform (~60ms cadence) so
            // the bars track the real voice. Stops when the recorder is taken
            // (release → stop), off the RT thread entirely.
            let level_app = app.clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_millis(60)).await;
                    let (recording, mic_error) = level_app
                        .state::<AppState>()
                        .recorder
                        .lock()
                        .map(|s| (s.is_some(), s.as_ref().and_then(|r| r.error())))
                        .unwrap_or((false, None));
                    if !recording {
                        break;
                    }
                    // The mic failed to open or died mid-recording. Say so now,
                    // while the user can still react, and keep whatever audio
                    // did arrive — instead of silently pasting nothing at release.
                    if let Some(e) = mic_error {
                        report_error(&level_app, "audio", &format!("The microphone stopped working: {e}"));
                        finalize_recording(level_app.clone());
                        break;
                    }
                    let v = f32::from_bits(level.load(std::sync::atomic::Ordering::Relaxed));
                    let _ = level_app.emit("pipeline://level", v);
                }
            });

        }
        Err(e) => {
            report_error(app, "audio", &e);
        }
    }
}

/// `--start` / `--stop` / `--toggle` from the command line (a Hyprland or Sway
/// keybind: `bind` → --start, `bindr` on release → --stop). Same path as the
/// tray toggle, so it never touches the hotkey tap state machine.
pub fn cli_record(app: &AppHandle, flag: &str) {
    let recording = app
        .state::<AppState>()
        .recorder
        .lock()
        .map(|slot| slot.is_some())
        .unwrap_or(false);
    match (flag, recording) {
        ("--start", false) | ("--toggle", false) => start_capture(app),
        ("--stop", true) | ("--toggle", true) => stop_capture(app),
        _ => {}
    }
}

fn last_dictation() -> Option<String> {
    history::load().into_iter().map(|e| e.processed_text).find(|t| !t.trim().is_empty())
}

pub fn paste_last() {
    // Own thread: never paste from the hotkey callback (see grab_escape).
    std::thread::spawn(|| {
        let Some(text) = last_dictation() else { return };
        logging::log_info("paste", &format!("paste last: {} chars", text.chars().count()));
        // Wait for Alt/Shift to come up, or Ctrl+V lands as Ctrl+Alt+Shift+V.
        #[cfg(windows)]
        for _ in 0..40 {
            use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
            let held = [0x10, 0x12].iter().any(|&vk| (unsafe { GetAsyncKeyState(vk) } as u16) & 0x8000 != 0);
            if !held {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        if let Err(e) = paste::paste_at_cursor(&text) {
            logging::log_error("paste", &format!("paste last failed: {e}"));
        }
    });
}

pub fn copy_last() {
    if let Some(text) = last_dictation() {
        let _ = paste::set_clipboard(&text);
    }
}

pub fn escape_shortcut() -> Shortcut {
    Shortcut::new(None, tauri_plugin_global_shortcut::Code::Escape)
}

/// True if the user made Esc one of their own hotkeys — then we leave it alone.
fn escape_taken(app: &AppHandle) -> bool {
    use std::str::FromStr;
    app.state::<AppState>().config.lock().map_or(true, |c| {
        [&c.hotkey, &c.tts_hotkey].iter().any(|h| Shortcut::from_str(h).map_or(false, |s| s == escape_shortcut()))
    })
}

/// The fired shortcut is our recording-only Esc (not a user hotkey).
pub fn is_cancel_key(app: &AppHandle, shortcut: &Shortcut) -> bool {
    *shortcut == escape_shortcut() && !escape_taken(app)
}

/// Esc is grabbed globally only while recording, so it keeps working
/// normally in every other app the rest of the time.
fn grab_escape(app: &AppHandle, on: bool) {
    use tauri_plugin_global_shortcut::GlobalShortcutExt;
    if escape_taken(app) {
        return;
    }
    // Off the hotkey callback's thread: registering a shortcut from inside the
    // shortcut handler waits on that same thread and freezes the whole app.
    // The on/off threads can finish out of order on a quick tap; each one
    // applies the LATEST wish, so Esc can't stay grabbed after recording.
    static WANT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    WANT.store(on, std::sync::atomic::Ordering::SeqCst);
    let app = app.clone();
    std::thread::spawn(move || {
        let _turn = TURN.lock();
        let gs = app.global_shortcut();
        let (want, have) = (WANT.load(std::sync::atomic::Ordering::SeqCst), gs.is_registered(escape_shortcut()));
        let _ = match (want, have) {
            (true, false) => gs.register(escape_shortcut()),
            (false, true) => gs.unregister(escape_shortcut()),
            _ => Ok(()),
        };
    });
}

/// Start/stop sound packs, bundled into the binary (a few KB each).
fn sound_pack(pack: &str) -> Option<(&'static [u8], &'static [u8])> {
    macro_rules! pair {
        ($n:literal) => {
            (
                &include_bytes!(concat!("../../sounds/", $n, "-start.wav"))[..],
                &include_bytes!(concat!("../../sounds/", $n, "-stop.wav"))[..],
            )
        };
    }
    Some(match pack {
        "chorus" => pair!("chorus"),
        "double-double" => pair!("double-double"),
        "double-single" => pair!("double-single"),
        "single-double" => pair!("single-double"),
        _ => return None, // "off"
    })
}

/// Play a pack's start or stop sound on its own thread (never blocks the hotkey).
pub fn play_sound(pack: &str, start: bool) {
    let Some((s, e)) = sound_pack(pack) else { return };
    let bytes = if start { s } else { e };
    std::thread::spawn(move || {
        let Ok((_stream, handle)) = rodio::OutputStream::try_default() else { return };
        let Ok(sink) = rodio::Sink::try_new(&handle) else { return };
        let Ok(src) = rodio::Decoder::new(std::io::Cursor::new(bytes)) else { return };
        sink.append(src);
        sink.sleep_until_end();
    });
}

#[cfg(test)]
mod sound_tests {
    #[test]
    fn every_pack_decodes() {
        for pack in ["chorus", "double-double", "double-single", "single-double"] {
            let (s, e) = super::sound_pack(pack).unwrap();
            for b in [s, e] {
                assert!(rodio::Decoder::new(std::io::Cursor::new(b)).is_ok(), "{pack}");
            }
        }
        assert!(super::sound_pack("off").is_none());
    }
}

fn beep(app: &AppHandle, start: bool) {
    let pack = app.state::<AppState>().config.lock().map(|c| c.dictation_sound.clone()).unwrap_or_default();
    play_sound(&pack, start);
}

/// Esc while recording: throw the audio away, paste nothing.
pub fn cancel_capture(app: &AppHandle) {
    grab_escape(app, false);
    let state = app.state::<AppState>();
    state.segmenter.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    if let Ok(mut tap) = state.tap.lock() {
        tap.locked = false;
        tap.last_tap_at = None;
    }
    let rec = state.recorder.lock().ok().and_then(|mut s| s.take());
    if let Some(rec) = rec {
        let _ = rec.stop();
        crate::logging::log_info("pipeline", "dictation cancelled with Esc");
        go_idle(app);
    }
}

/// Stop the current recording and run the pipeline (no tap bookkeeping).
/// Used by the tray-menu record toggle.
pub fn stop_capture(app: &AppHandle) {
    finalize_recording(app.clone());
}

/// Map a shortcut's MAIN key to its Windows Virtual-Key code, so we can poll
/// its physical state. Returns None for keys we don't map (guard then skipped).
#[cfg(windows)]
fn main_key_vk(shortcut: &Shortcut) -> Option<i32> {
    let vk: i32 = match shortcut.key {
        Code::Space => 0x20,
        Code::Enter => 0x0D,
        Code::Tab => 0x09,
        Code::Backspace => 0x08,
        Code::Escape => 0x1B,
        Code::ArrowLeft => 0x25,
        Code::ArrowUp => 0x26,
        Code::ArrowRight => 0x27,
        Code::ArrowDown => 0x28,
        Code::PageUp => 0x21,
        Code::PageDown => 0x22,
        Code::End => 0x23,
        Code::Home => 0x24,
        Code::Insert => 0x2D,
        Code::Delete => 0x2E,
        Code::KeyA => 0x41, Code::KeyB => 0x42, Code::KeyC => 0x43, Code::KeyD => 0x44,
        Code::KeyE => 0x45, Code::KeyF => 0x46, Code::KeyG => 0x47, Code::KeyH => 0x48,
        Code::KeyI => 0x49, Code::KeyJ => 0x4A, Code::KeyK => 0x4B, Code::KeyL => 0x4C,
        Code::KeyM => 0x4D, Code::KeyN => 0x4E, Code::KeyO => 0x4F, Code::KeyP => 0x50,
        Code::KeyQ => 0x51, Code::KeyR => 0x52, Code::KeyS => 0x53, Code::KeyT => 0x54,
        Code::KeyU => 0x55, Code::KeyV => 0x56, Code::KeyW => 0x57, Code::KeyX => 0x58,
        Code::KeyY => 0x59, Code::KeyZ => 0x5A,
        Code::Digit0 => 0x30, Code::Digit1 => 0x31, Code::Digit2 => 0x32, Code::Digit3 => 0x33,
        Code::Digit4 => 0x34, Code::Digit5 => 0x35, Code::Digit6 => 0x36, Code::Digit7 => 0x37,
        Code::Digit8 => 0x38, Code::Digit9 => 0x39,
        Code::F1 => 0x70, Code::F2 => 0x71, Code::F3 => 0x72, Code::F4 => 0x73,
        Code::F5 => 0x74, Code::F6 => 0x75, Code::F7 => 0x76, Code::F8 => 0x77,
        Code::F9 => 0x78, Code::F10 => 0x79, Code::F11 => 0x7A, Code::F12 => 0x7B,
        _ => return None,
    };
    Some(vk)
}

/// True if the shortcut's main key is still physically held. global-hotkey
/// synthesizes release events by polling on Windows, so during a held key with
/// OS auto-repeat it can fire a SPURIOUS Released while the key is still down —
/// we must ignore those or recording stops mid-hold.
#[cfg(windows)]
fn key_still_down(shortcut: &Shortcut) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    match main_key_vk(shortcut) {
        Some(vk) => (unsafe { GetAsyncKeyState(vk) } as u16) & 0x8000 != 0,
        None => false,
    }
}

#[cfg(not(windows))]
fn key_still_down(_shortcut: &Shortcut) -> bool {
    false
}

/// Hotkey released. A long hold releases normally (classic push-to-talk).
/// A quick tap defers the stop briefly: if a second tap arrives in time the
/// recording locks on instead of stopping.
pub fn on_released(app: &AppHandle, shortcut: &Shortcut) {
    // Ignore spurious releases fired while the key is still physically held
    // (global-hotkey polling artifact) — otherwise recording stops mid-hold.
    // Touch no state here so the still-true key_down keeps filtering auto-repeat.
    if key_still_down(shortcut) {
        return;
    }

    let state = app.state::<AppState>();
    let toggle_mode = state
        .config
        .lock()
        .map(|c| c.toggle_mode)
        .unwrap_or(true);

    let (was_tap, seq) = {
        let mut tap = match state.tap.lock() {
            Ok(t) => t,
            Err(_) => return,
        };
        tap.key_down = false;
        if tap.ignore_release {
            tap.ignore_release = false;
            return;
        }
        let held = tap
            .press_at
            .map(|t| t.elapsed())
            .unwrap_or(Duration::MAX);
        let was_tap = toggle_mode && held < Duration::from_millis(TAP_MS);
        if was_tap {
            tap.last_tap_at = Some(Instant::now());
        }
        (was_tap, tap.press_seq)
    };

    if !was_tap {
        finalize_recording(app.clone());
        return;
    }

    // Quick tap: wait out the double-tap window. If no second press claimed
    // the recording (and it didn't get locked), finalize what we captured.
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(DOUBLE_TAP_WINDOW_MS + 30)).await;
        let state = app.state::<AppState>();
        let superseded = state
            .tap
            .lock()
            .map(|t| t.press_seq != seq || t.locked)
            .unwrap_or(true);
        if !superseded {
            finalize_recording(app.clone());
        }
    });
}

/// Where one dictation pastes: the window and app in front when its key was
/// released. Each dictation carries its own copy, because a second dictation
/// started while the first is still transcribing would overwrite a shared one
/// and the first would paste into the second's window (review #6).
pub struct Target {
    /// Raw HWND (as isize). 0 = unknown, and the window checks fail open.
    pub hwnd: isize,
    /// Exe basename, for per-app profiles and the Progress page.
    pub app: String,
}

impl Target {
    fn capture(app: &AppHandle) -> Self {
        let pressed_in = app.state::<AppState>().active_app.lock().map(|a| a.clone()).unwrap_or_default();
        Target {
            hwnd: foreground::foreground_hwnd(),
            app: if pressed_in.is_empty() { foreground::foreground_app().unwrap_or_default() } else { pressed_in },
        }
    }
}

/// Stop the active recording (if any), then run the full pipeline.
fn finalize_recording(app: AppHandle) {
    // Before the spawn: taken at release, not whenever the task first runs.
    let target = Target::capture(&app);
    tauri::async_runtime::spawn(async move {
        let started = std::time::Instant::now();

        let recorder: Option<Recorder> = {
            let state = app.state::<AppState>();
            state.segmenter.stop.store(true, std::sync::atomic::Ordering::Relaxed);
            if let Ok(mut tap) = state.tap.lock() {
                tap.last_tap_at = None;
            }
            let mut slot = match state.recorder.lock() {
                Ok(s) => s,
                Err(_) => return,
            };
            slot.take()
        };

        let Some(rec) = recorder else {
            return;
        };
        grab_escape(&app, false);
        beep(&app, false);

        emit_state(&app, "processing");
        let samples = rec.stop();
        if samples.is_empty() {
            // pill stays visible; just return to idle state
            go_idle(&app);
            return;
        }

        // Snapshot the background chunks now: a new recording may start (and
        // reset the segmenter) while this one waits its turn below.
        let prefix = app.state::<AppState>().segmenter.prefix();

        // One pipeline at a time. Otherwise a dictation started while the last
        // one is still transcribing overwrites the shared last.wav under it and
        // the two pastes can land out of order.
        static PIPELINE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let _turn = PIPELINE.lock().await;
        process_audio_pipeline(app, samples, prefix, started, target).await;
    });
}

/// Ctrl+V "succeeds" even when nothing editable took it. Re-read the field
/// off the critical path; if it's readable, non-empty and lacks the end of
/// the dictation, the paste didn't land: put the text back on the clipboard
/// and say so. An unreadable field is trusted, so this never false-alarms
/// in apps UIA can't see (terminals, games, Electron with accessibility off).
#[cfg(windows)]
fn verify_paste(app: AppHandle, text: String, hwnd: isize) {
    std::thread::spawn(move || {
        let mut verdict = None;
        for wait_ms in [300, 600] {
            std::thread::sleep(Duration::from_millis(wait_ms));
            // The user may have moved on to another window: then the focused
            // field isn't ours to judge.
            if foreground::foreground_hwnd() != hwnd {
                break;
            }
            verdict = paste_verdict(crate::system::inline_check::focused_field_text().as_deref(), &text).or(verdict);
            if verdict == Some(true) {
                break;
            }
        }
        logging::log_info("paste", &format!("verify: {}", match verdict { Some(true) => "landed", Some(false) => "missing", None => "unknown" }));
        if verdict == Some(false) && paste::set_clipboard(&text).is_ok() {
            report_error(&app, "copied", "Couldn't confirm the text landed here — it's on your clipboard (press Ctrl+V).");
        }
        if verdict == Some(true) {
            learn_from_edits(&app, &text, hwnd);
        }
    });
}

/// #7: for a minute after a paste lands, re-read the field. A small
/// sound-alike swap the user made ("cloud code" -> "Claude Code") that looks
/// like a name or jargon gets an "add to dictionary" underline. Shown by the
/// inline proofreader, so it only runs while that's on.
#[cfg(windows)]
fn learn_from_edits(app: &AppHandle, pasted: &str, hwnd: isize) {
    let (on, vocab) = match app.state::<AppState>().config.lock() {
        Ok(c) => (c.inline_proofread, c.vocabulary.clone()),
        Err(_) => return,
    };
    if !on {
        return;
    }
    let mut seen: Vec<String> = Vec::new();
    for _ in 0..20 {
        std::thread::sleep(Duration::from_secs(3));
        if foreground::foreground_hwnd() != hwnd {
            break;
        }
        let Some(field) = crate::system::inline_check::focused_field_text() else { continue };
        for p in textfmt::corrected_phrases(pasted, &field) {
            let known = vocab.split([',', '\n']).any(|v| v.trim().eq_ignore_ascii_case(&p));
            // Same "is it a name or jargon?" rule the vocabulary boost uses.
            if known || seen.contains(&p) || crate::system::sherpa_stt::hotword_phrases(&p).is_empty() {
                continue;
            }
            logging::log_info("learn", "offering a corrected word for the dictionary");
            crate::system::inline_check::suggest_learned(&p);
            seen.push(p);
        }
    }
}

/// Some(true) landed, Some(false) the readable field lacks it, None unknown
/// (unreadable or empty field: Chromium can report "" when it can't see).
/// Matches the last 24 letters/digits, since apps re-flow spaces and quotes.
fn paste_verdict(field: Option<&str>, text: &str) -> Option<bool> {
    let field = field.filter(|f| !f.trim().is_empty())?;
    let key = |s: &str| -> Vec<char> { s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect() };
    let want = key(text);
    let want: String = want[want.len().saturating_sub(24)..].iter().collect();
    Some(key(field).into_iter().collect::<String>().contains(&want))
}

#[cfg(test)]
mod paste_verdict_tests {
    use super::paste_verdict;
    #[test]
    fn verdicts() {
        let t = "Send the “café” report — today, please.";
        assert_eq!(paste_verdict(Some("Hi,\r\nsend the \"Café\" report, today please. "), t), Some(true));
        assert_eq!(paste_verdict(Some("Hi, older text only"), t), Some(false));
        assert_eq!(paste_verdict(Some("  "), t), None);
        assert_eq!(paste_verdict(None, t), None);
    }
}

/// Background chunks -> one text with repaired punctuation. Fillers go first:
/// the punctuation model saw "thing ah anymore" and put a full stop before
/// the "ah", which stayed behind after the filler was removed.
fn repunctuate_chunks(parts: &[&str]) -> String {
    let cleaned: Vec<String> = parts.iter().map(|p| textfmt::strip_fillers(p)).collect();
    crate::system::sherpa_stt::repunctuate(&cleaned.iter().map(String::as_str).collect::<Vec<_>>())
}

#[cfg(test)]
mod chunk_tests {
    /// Real dictation: Parakeet ended a chunk at "thing." and began the next
    /// with "Ah". Must read "that thing anymore", no stray full stop.
    #[test]
    #[ignore] // needs the downloaded punctuation model
    fn filler_at_a_seam_leaves_no_stray_stop() {
        let out = super::repunctuate_chunks(&["but I don't see that thing.", "Ah anymore. So could you check it out?"]);
        assert!(out.contains("that thing anymore"), "{out}");
    }
}

/// The punctuation model is English-only.
pub(crate) fn english_text(language: &str, model_id: &str) -> bool {
    language.starts_with("en")
        || model_id == "parakeet-tdt-0.6b-v2"
        || model_id.starts_with("moonshine")
        || model_id.ends_with(".en")
}

fn join_parts(a: &str, b: &str) -> String {
    let a_trim = a.trim();
    let b_trim = b.trim();
    if a_trim.is_empty() {
        b_trim.to_string()
    } else if b_trim.is_empty() {
        a_trim.to_string()
    } else {
        format!("{a_trim} {b_trim}")
    }
}

/// Core audio post-processing pipeline: writes WAV, transcribes via Whisper,
/// runs active AI mode processing, pastes to active window, and records in history.
pub async fn process_audio_pipeline(
    app: AppHandle,
    samples: Vec<f32>,
    (chunks, tail_start): (Vec<String>, usize),
    started: std::time::Instant,
    target: Target,
) {
    // For the Progress page: the app being dictated into, and how long the key was held.
    let target_app = Some(target.app.clone()).filter(|a| !a.is_empty());
    let speak_ms = Some(samples.len() as i64 * 1000 / crate::audio::capture::WHISPER_SAMPLE_RATE as i64);
    // Read runtime config (STT model, language, active AI mode).
    let (
        model_id,
        language,
        vocabulary,
        use_vocabulary,
        stt_source,
        stt_base_url,
        stt_api_key,
        stt_cloud_model,
        use_gpu,
        high_performance,
        performance_threads,
        input_sensitivity,
        replacements,
        app_profiles,
        mode_id,
        mut mode_source,
        mut mode_prompt,
        mut mode_model,
        mut mode_base_url,
        mut mode_api_key,
        save_audio,
        audio_clip_limit,
        coedit_enabled,
    ) = {
        let state = app.state::<AppState>();
        let cfg = match state.config.lock() {
            Ok(c) => c,
            Err(_) => {
                report_error(&app, "config", "config mutex poisoned — skipping this dictation");
                go_idle(&app);
                return;
            }
        };
        (
            cfg.model_id.clone(),
            cfg.language.clone(),
            cfg.vocabulary.clone(),
            cfg.use_vocabulary,
            cfg.stt_source.clone(),
            cfg.stt_base_url.clone(),
            cfg.stt_api_key.clone(),
            cfg.stt_cloud_model.clone(),
            cfg.use_gpu,
            cfg.high_performance,
            cfg.performance_threads,
            cfg.input_sensitivity,
            cfg.replacements.clone(),
            cfg.app_profiles.clone(),
            cfg.mode_id.clone(),
            cfg.mode_source.clone(),
            cfg.mode_prompt.clone(),
            cfg.mode_model.clone(),
            cfg.mode_base_url.clone(),
            cfg.mode_api_key.clone(),
            cfg.save_audio,
            cfg.audio_clip_limit,
            cfg.coedit_enabled,
        )
    };

    // Per-app profile override: if the app that was focused when recording
    // started matches a profile rule, that profile's mode wins.
    {
        let active_app = target.app.to_lowercase();
        if !active_app.is_empty() {
            if let Some(p) = app_profiles.iter().find(|p| {
                let m = p.app_match.trim().to_lowercase();
                !m.is_empty() && active_app.contains(&m)
            }) {
                mode_source = p.mode_source.clone();
                mode_prompt = p.mode_prompt.clone();
                mode_model = p.mode_model.clone();
                mode_base_url = p.mode_base_url.clone();
                mode_api_key = p.mode_api_key.clone();
            }
        }
    }

    if let Err(e) = registry::ensure_dirs() {
        report_error(&app, "storage", &e.to_string());
    }

    // `prefix`: sentences already transcribed in the background while the key
    // was held, and `tail_start`: how much of the clip they cover. Empty unless
    // chunking actually fired.
    let t_pipeline = std::time::Instant::now();
    let prefix = chunks.join(" ");
    let chunked = !prefix.trim().is_empty();

    // Only the audio nobody has transcribed yet. Without chunking that is the
    // whole clip, so this path stays identical to what it always did.
    let remaining = &samples[tail_start.min(samples.len())..];

    // Input-sensitivity gate: trim leading/trailing audio quieter than the
    // user's threshold (wind, hum). A clip with no speech at all is skipped
    // entirely — no transcription time wasted on noise.
    let trimmed = crate::audio::gate::trim_silence(remaining, input_sensitivity);
    if trimmed.is_none() && !chunked {
        crate::logging::log_info("gate", "clip below sensitivity threshold — skipped");
        // Say so — otherwise the dictation just vanishes (no paste, no history).
        let _ = app.emit(
            "pipeline://error",
            "Didn't catch any speech. Speak a bit louder, or move Background noise filter toward Sensitive in Settings.",
        );
        // A muted mic (Windows mute, privacy switch, hardware key) records
        // exact digital silence; a live mic always has some room noise.
        let peak = remaining.iter().fold(0f32, |m, x| m.max(x.abs()));
        if peak < 1e-4 {
            let mic = app
                .state::<AppState>()
                .config
                .lock()
                .ok()
                .and_then(|c| c.audio_device.clone())
                .unwrap_or_else(|| "your default microphone".into());
            crate::system::notice::show(
                &app,
                "Is your microphone muted?",
                &format!("We didn't pick up any audio from {mic}."),
                "mic",
            );
        } else {
            crate::system::notice::show(
                &app,
                "Didn't catch any speech",
                "Speak a bit louder, or move Background noise filter toward Sensitive.",
                "settings",
            );
        }
        go_idle(&app);
        return;
    }
    let clip_len = trimmed.as_ref().map(|c| c.len()).unwrap_or(0);

    let wav_path = registry::audio_dir().join("last.wav");
    let tail_text = match trimmed {
        // Nothing but silence since the last chunk — the prefix is the whole
        // result, so there is nothing left to transcribe.
        None => String::new(),
        Some(clip) => {
            if let Err(e) = capture::write_wav(&wav_path, &clip) {
                report_error(&app, "audio", &e);
                // pill stays visible; just return to idle state
                go_idle(&app);
                return;
            }

            let threads = resolve_thread_count(high_performance, performance_threads);

            // Watchdog: a wedged sidecar/engine would otherwise freeze the pill
            // in "processing" forever. Cap the wait at a very generous ceiling
            // (well beyond any real transcription, including a cold model load),
            // scaled to clip length, so only a true hang trips it — then reset
            // the resident whisper-server (in case IT wedged) and recover to idle.
            let audio_secs = clip_audio_secs(clip.len());
            let budget = std::time::Duration::from_secs(
                180u64.saturating_add((audio_secs.ceil() as u64).saturating_mul(3)),
            );
            let t_tail = std::time::Instant::now();
            let dispatch = whisper::transcribe_dispatch(
                &app,
                &wav_path,
                &model_id,
                threads,
                &language,
                &vocabulary,
                use_vocabulary,
                use_gpu,
                &stt_source,
                &stt_base_url,
                &stt_api_key,
                &stt_cloud_model,
            );
            match tokio::time::timeout(budget, dispatch).await {
                Ok(Ok(t)) => {
                    crate::logging::log_info(
                        "stt",
                        &format_tail_stats(clip.len(), t_tail.elapsed().as_millis()),
                    );
                    t
                }
                Ok(Err(e)) => {
                    report_error(&app, "stt", &e);
                    // pill stays visible; just return to idle state
                    go_idle(&app);
                    return;
                }
                Err(_) => {
                    if let Ok(mut server) = app.state::<AppState>().whisper_server.lock() {
                        server.stop();
                    }
                    report_error(
                        &app,
                        "stt",
                        "Transcription timed out and the speech engine was reset — please try again.",
                    );
                    go_idle(&app);
                    return;
                }
            }
        }
    };

    let raw_text = join_parts(&prefix, &tail_text);
    // Chunks were decoded alone, so every thinking pause became a full stop.
    // The punctuation model is English-only.
    let raw_text = if chunked && english_text(&language, &model_id) {
        let t = std::time::Instant::now();
        let parts: Vec<&str> = chunks.iter().map(String::as_str).chain([tail_text.as_str()]).collect();
        let fixed = repunctuate_chunks(&parts);
        crate::logging::log_info("punct", &format!("repunctuated in {}ms", t.elapsed().as_millis()));
        fixed
    } else {
        raw_text
    };

    let raw_text = textfmt::strip_fillers(&raw_text);
    let raw_text = textfmt::collapse_repeated_words(&raw_text);
    let raw_text = textfmt::spoken_symbols(&raw_text);
    let raw_text = if use_vocabulary {
        crate::system::soundalike::fix(&raw_text, &vocabulary)
    } else {
        raw_text
    };

    let (raw_text, command) = textfmt::trailing_command(&raw_text);
    let press_enter = command == textfmt::VoiceCommand::Enter;

    let will_run_llm = !raw_text.is_empty()
        && !mode_prompt.is_empty()
        && (mode_source == "local" || mode_source == "api");

    let processed_text = if will_run_llm {
        let result = match mode_source.as_str() {
            "local" => {
                crate::run_local_llm(&app, &mode_model, &mode_prompt, &raw_text).await
            }
            "api" => {
                openai::chat(
                    &mode_base_url,
                    &mode_api_key,
                    &mode_model,
                    &mode_prompt,
                    &raw_text,
                )
                .await
            }
            _ => Ok(raw_text.clone()),
        };
        match result {
            Ok(out) if !out.trim().is_empty() => tidy_ai_output(&out),
            Ok(_) => raw_text.clone(),
            Err(e) => {
                report_error(&app, "ai-mode", &format!("AI mode skipped: {e}"));
                raw_text.clone()
            }
        }
    } else if coedit_enabled {
        let t = raw_text.clone();
        tokio::task::spawn_blocking(move || crate::coedit::correct(&t))
            .await
            .unwrap_or_else(|_| raw_text.clone())
    } else {
        raw_text.clone()
    };

    // Deterministic structure pass — turns spoken commands ("new line",
    // "new paragraph", "bullet point", "number one"…) into real breaks and
    // list markers, and cleans capitalization. Runs for EVERY mode, so Raw
    // gets structure too, not just AI modes.
    let processed_text = textfmt::structure_text(&processed_text);

    // Smart number formatting ("twenty five percent" → "25%") — always on.
    // PER LINE because format_numbers joins on spaces and would otherwise
    // flatten the line breaks structure_text just added.
    let processed_text = processed_text
        .split('\n')
        .map(textfmt::format_numbers)
        .collect::<Vec<_>>()
        .join("\n");

    // Apply user text-replacement snippets (spoken trigger → inserted text)
    // LAST, after every formatting pass — the replacement text is pasted
    // exactly as the user typed it, never capitalized or renumbered.
    let processed_text = apply_replacements(&processed_text, &replacements);

    // Paste the processed (or raw) text at the cursor. When the trailing-space
    // toggle is on, append one space just for the paste (history keeps the
    // clean text) so the next dictation has a gap before it.
    let ms = t_pipeline.elapsed().as_millis();
    crate::logging::log_info(
        "stt",
        &format!("pipeline total: {ms}ms from release to paste (chunked: {chunked})"),
    );
    let mut pasted_ok = false;
    if !processed_text.is_empty() {
        let append_space = app
            .state::<AppState>()
            .config
            .lock()
            .map(|c| c.append_trailing_space)
            .unwrap_or(false);
        let to_paste = if append_space && !processed_text.ends_with(' ') {
            format!("{processed_text} ")
        } else {
            processed_text.clone()
        };
        // Safety guards before auto-typing: never paste into a password/secure
        // field, and never paste into a different window than the one focused
        // when recording started (focus can be stolen mid-processing). Either
        // way, leave the text on the clipboard so the user can paste it and say
        // why. Both fail OPEN — if detection can't run, a normal paste proceeds.
        let target_hwnd = target.hwnd;
        let mut current_hwnd = foreground::foreground_hwnd();
        // Focus moved while we were processing: bring the original window back
        // first (Wispr does the same). Only if that fails do we fall back to
        // leaving the text on the clipboard.
        if target_hwnd != 0 && current_hwnd != 0 && current_hwnd != target_hwnd && foreground::refocus(target_hwnd) {
            logging::log_info("paste", "focus had moved; restored the original window");
            current_hwnd = target_hwnd;
        }
        let window_changed =
            target_hwnd != 0 && current_hwnd != 0 && current_hwnd != target_hwnd;
        let secure = crate::system::secure_field::focused_is_password();
        // macOS silently drops the synthetic Cmd+V without Accessibility, while
        // the call still "succeeds" — the text would just disappear.
        let no_access = !crate::system::accessibility::is_trusted();
        if no_access {
            match paste::set_clipboard(&to_paste) {
                Err(e) => report_error(&app, "paste", &e),
                Ok(()) => {
                    report_error(
                        &app,
                        "copied",
                        "Silent Voice needs Accessibility permission to paste — text copied, press Cmd+V. Turn it on in System Settings > Privacy & Security > Accessibility.",
                    );
                    static OPENED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
                    if !OPENED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                        crate::system::accessibility::open_settings();
                    }
                }
            }
        } else if secure || window_changed {
            if let Err(e) = paste::set_clipboard(&to_paste) {
                report_error(&app, "paste", &e);
            } else {
                report_error(
                    &app,
                    "copied",
                    if secure {
                        "Protected field detected — text copied to clipboard (press Ctrl+V to paste it)."
                    } else {
                        "The active window changed before pasting — text copied to clipboard (press Ctrl+V to paste it)."
                    },
                );
            }
        } else if let Err(e) = paste::paste_at_cursor(&to_paste) {
            report_error(&app, "paste", &e);
        } else {
            pasted_ok = true;
            #[cfg(windows)]
            verify_paste(app.clone(), to_paste.clone(), current_hwnd);
        }
        // After the paste, so the extra frontmost lookup (osascript on macOS)
        // never delays it. Every fact needed to tell why a paste did not land, in one line
        // (shared via Settings > Logs). No dictated text is logged.
        crate::logging::log_info(
            "paste",
            &format!(
                "chars={} trusted={} frontmost={:?} target={target_hwnd} now={current_hwnd} window_changed={window_changed} secure={secure} pasted_ok={pasted_ok}",
                to_paste.chars().count(),
                crate::system::accessibility::is_trusted(),
                foreground::foreground_app(),
            ),
        );
    }

    // "… press enter": only when the text really landed (or there was none),
    // never into a window that changed or a password field.
    let safe_target = || {
        foreground::foreground_hwnd() == target.hwnd && !crate::system::secure_field::focused_is_password()
    };
    if press_enter && (pasted_ok || (processed_text.is_empty() && safe_target())) {
        tokio::time::sleep(Duration::from_millis(120)).await;
        if let Err(e) = paste::press_enter() {
            report_error(&app, "paste", &e);
        }
    }

    let elapsed = started.elapsed().as_millis() as i64;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);

    let mut audio_ms = None;
    let audio_file = if save_audio {
        let name = format!("rec-{}.wav", now);
        let dest = registry::audio_clips_dir().join(&name);
        // After chunking, last.wav holds only the tail — save the whole
        // recording instead, so history still plays back everything the user said.
        let saved = if chunked {
            capture::write_wav(&dest, &samples).map(|_| samples.len())
        } else {
            std::fs::copy(&wav_path, &dest)
                .map_err(|e| e.to_string())
                .map(|_| clip_len)
        };
        match saved {
            Ok(len) => {
                crate::history::prune_clips(audio_clip_limit);
                audio_ms = Some(len as i64 * 1000 / crate::audio::capture::WHISPER_SAMPLE_RATE as i64);
                Some(name)
            }
            Err(e) => {
                crate::logging::log_error("audio", &format!("Failed to save audio clip: {}", e));
                None
            }
        }
    } else {
        None
    };

    let entry = HistoryEntry {
        id: now,
        timestamp: now,
        raw_text: raw_text.clone(),
        processed_text: processed_text.clone(),
        mode_id: mode_id.clone(),
        model_id: model_id.clone(),
        duration_ms: elapsed,
        audio_ms,
        audio_file: audio_file.clone(),
        speak_ms,
        app: target_app.clone(),
    };
    let _ = history::append(entry);

    let _ = app.emit(
        "pipeline://result",
        PipelineResult {
            id: now,
            raw_text,
            processed_text,
            mode_id,
            model_id,
            duration_ms: elapsed,
            audio_ms,
            audio_file,
            speak_ms,
            app: target_app.clone(),
        },
    );

    // Success beat: the words actually landed at the cursor, so flash the pill's
    // "done" check briefly before returning to idle. Only on a real paste — the
    // clipboard-fallback and empty-text paths skip it (nothing landed to confirm).
    if pasted_ok {
        emit_state(&app, "done");
        tokio::time::sleep(std::time::Duration::from_millis(700)).await;
    }

    // pill stays visible; just return to idle state
    go_idle(&app);
}

fn clip_audio_secs(sample_count: usize) -> f64 {
    sample_count as f64 / crate::audio::capture::WHISPER_SAMPLE_RATE as f64
}

fn format_tail_stats(sample_count: usize, decode_ms: u128) -> String {
    let audio_secs = clip_audio_secs(sample_count);
    let ratio = if audio_secs > 0.0 {
        decode_ms as f64 / (audio_secs * 1000.0)
    } else {
        0.0
    };
    format!("tail: {audio_secs:.2}s audio, {decode_ms}ms decode, ratio {ratio:.2}")
}

#[cfg(test)]
mod tidy_tests {
    use super::{clip_audio_secs, format_tail_stats, tidy_ai_output};

    #[test]
    fn sub_second_clip_logs_real_duration_and_ratio() {
        // 0.50 s at 16 kHz = 8000 samples (integer division used to yield 0.00s).
        assert!((clip_audio_secs(8_000) - 0.5).abs() < 1e-9);
        assert_eq!(
            format_tail_stats(8_000, 250),
            "tail: 0.50s audio, 250ms decode, ratio 0.50"
        );
        assert_eq!(
            format_tail_stats(0, 100),
            "tail: 0.00s audio, 100ms decode, ratio 0.00"
        );
        assert_eq!(
            format_tail_stats(24_000, 300),
            "tail: 1.50s audio, 300ms decode, ratio 0.20"
        );
    }

    // Multi-byte characters are the hazard here: the old guard measured BYTES
    // before slicing by CHARS, so these inputs sat one step from an underflow.
    #[test]
    fn single_multibyte_char_is_left_alone() {
        assert_eq!(tidy_ai_output("“"), "“");
        assert_eq!(tidy_ai_output("é"), "é");
        assert_eq!(tidy_ai_output("日"), "日");
    }

    #[test]
    fn strips_one_pair_of_quotes() {
        assert_eq!(tidy_ai_output("\"hello there\""), "hello there");
        assert_eq!(tidy_ai_output("“hello there”"), "hello there");
    }

    #[test]
    fn keeps_quotes_that_are_part_of_the_text() {
        // Inner quote means the outer pair is not a wrapper.
        assert_eq!(tidy_ai_output("\"a\" and \"b\""), "\"a\" and \"b\"");
    }

    #[test]
    fn handles_empty_and_two_char_input() {
        assert_eq!(tidy_ai_output(""), "");
        assert_eq!(tidy_ai_output("\"\""), "");
    }
}
