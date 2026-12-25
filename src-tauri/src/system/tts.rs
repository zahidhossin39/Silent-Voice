// Read-aloud (text-to-speech) via the bundled Piper engine.
//
// Flow: user selects text anywhere → presses the TTS hotkey → we copy the
// selection (Ctrl+C, clipboard preserved), synthesize a WAV with
// exe_dir/piper/piper.exe, and play it. Pressing the hotkey again while
// speaking stops playback (toggle).
//
// Piper CLI (release 2023.11.14-2): text on stdin,
//   piper.exe --model <voice.onnx> --output_file <out.wav>
// The voice's .onnx.json config must sit next to the .onnx (registry
// guarantees that — both files download together).

use crate::models::registry;
use crate::AppState;
use arboard::Clipboard;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

pub enum TtsCmd {
    Pause,
    Resume,
    Stop,
}

/// Playback bookkeeping stored in AppState.
#[derive(Default)]
pub struct TtsState {
    /// Send a command to the active playback thread (Pause/Resume/Stop).
    pub ctrl: Mutex<Option<Sender<TtsCmd>>>,
    /// True while a playback thread is synthesizing/speaking.
    pub speaking: Arc<AtomicBool>,
    /// True while playback is paused (subset of speaking).
    pub paused: Arc<AtomicBool>,
}

fn exe_dir() -> PathBuf {
    crate::system::paths::bundled_dir()
}

fn piper_exe() -> PathBuf {
    exe_dir()
        .join("piper")
        .join(if cfg!(windows) { "piper.exe" } else { "piper" })
}


fn report_with_notice(app: &AppHandle, msg: &str, show_notice: bool) {
    crate::logging::log_error("tts", msg);
    let _ = app.emit("pipeline://error", msg.to_string());
    // Hotkey/CLI Read Aloud usually runs with the dashboard hidden or minimized
    // to the tray, so show a floating notice instead of a silent blue blink.
    // Dashboard buttons (Preview / Test voice) already show the in-window banner.
    if show_notice {
        crate::system::notice::show(app, "Read aloud didn't work", msg, "");
    }
}

fn report(app: &AppHandle, msg: &str) {
    report_with_notice(app, msg, true);
}

fn report_quiet(app: &AppHandle, msg: &str) {
    report_with_notice(app, msg, false);
}

/// Wait (up to ~400ms) until the user physically releases all modifier keys.
///
/// The TTS hotkey (e.g. Ctrl+Alt+S) is still held down when we get here — if
/// we sent our synthetic Ctrl+C immediately, the user's held Alt would merge
/// into it (Ctrl+Alt+C) and nothing would be copied ("Nothing selected" bug).
/// Kept short and runs on a background thread (see `read_selection`) so the
/// pill's "synthesizing" animation is already showing before this returns —
/// it reads as instant instead of a stall.
#[cfg(windows)]
fn wait_modifiers_released() {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    // VK_SHIFT, VK_CONTROL, VK_MENU (Alt), VK_LWIN, VK_RWIN
    const VKS: [i32; 5] = [0x10, 0x11, 0x12, 0x5B, 0x5C];
    for _ in 0..20 {
        let held = VKS
            .iter()
            .any(|&vk| (unsafe { GetAsyncKeyState(vk) } as u16) & 0x8000 != 0);
        if !held {
            // Small settle delay so the key-up events finish propagating.
            std::thread::sleep(Duration::from_millis(20));
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(not(windows))]
fn wait_modifiers_released() {
    // We don't poll raw key state on Unix, so give the user's fingers a brief
    // moment to release the TTS hotkey modifiers before sending synthetic Ctrl/Cmd+C.
    std::thread::sleep(Duration::from_millis(240));
}

#[cfg(any(target_os = "linux", test))]
#[derive(Debug, PartialEq, Eq)]
enum SelectionOutcome {
    /// Helper ran and returned text (may still be whitespace-only).
    Text(String),
    /// Helper ran and reported an empty/unavailable primary selection (or timed out).
    Empty,
    /// Helper binary is not installed on PATH.
    NotInstalled,
}

#[cfg(any(target_os = "linux", test))]
fn primary_selection_commands(wayland: bool) -> &'static [(&'static str, &'static [&'static str])] {
    const WAYLAND_CMDS: &[(&str, &[&str])] = &[
        ("wl-paste", &["--primary", "--no-newline"]),
        ("xclip", &["-o", "-selection", "primary"]),
        ("xsel", &["-o", "-p"]),
    ];
    const X11_CMDS: &[(&str, &[&str])] = &[
        ("xclip", &["-o", "-selection", "primary"]),
        ("xsel", &["-o", "-p"]),
    ];
    if wayland { WAYLAND_CMDS } else { X11_CMDS }
}

/// Try each Linux primary-selection helper in order and return the first
/// non-empty trimmed result. On Wayland, if `wl-paste` IS installed and reports
/// an empty selection, stop immediately instead of falling through to X11
/// `xclip`/`xsel` (which would read stale text from an older XWayland window).
#[cfg(any(target_os = "linux", test))]
fn read_primary_selection_with<F>(wayland: bool, mut run: F) -> Option<String>
where
    F: FnMut(&str, &[&str]) -> SelectionOutcome,
{
    for &(program, args) in primary_selection_commands(wayland) {
        match run(program, args) {
            SelectionOutcome::Text(raw) => {
                let trimmed = raw.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
                if wayland && program == "wl-paste" {
                    return None;
                }
            }
            SelectionOutcome::Empty => {
                if wayland && program == "wl-paste" {
                    return None;
                }
            }
            SelectionOutcome::NotInstalled => {}
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn run_selection_cmd(program: &str, args: &[&str]) -> SelectionOutcome {
    use std::io::Read;
    use std::time::Instant;

    let mut child = match Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return SelectionOutcome::NotInstalled;
        }
        Err(_) => return SelectionOutcome::Empty,
    };

    // Bounded wait: an unresponsive selection owner must never freeze the blue
    // pill forever.
    let deadline = Instant::now() + Duration::from_millis(500);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return SelectionOutcome::Empty;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return SelectionOutcome::Empty;
            }
        }
    };

    if !status.success() {
        return SelectionOutcome::Empty;
    }
    let mut buf = Vec::new();
    if let Some(mut stdout) = child.stdout.take() {
        let _ = stdout.read_to_end(&mut buf);
    }
    SelectionOutcome::Text(String::from_utf8_lossy(&buf).into_owned())
}

#[cfg(target_os = "linux")]
fn read_primary_selection() -> Option<String> {
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
    read_primary_selection_with(wayland, run_selection_cmd)
}

/// Copy the current selection via Ctrl+C without clobbering the clipboard.
fn copy_selection() -> Result<String, String> {
    // On Linux (especially Wayland, where synthetic Ctrl+C is blocked for native
    // windows), highlighted text lives in the primary selection. Reading it
    // directly avoids synthetic keystrokes and leaves the clipboard untouched.
    #[cfg(target_os = "linux")]
    if let Some(text) = read_primary_selection() {
        return Ok(text);
    }

    wait_modifiers_released();
    // Windows: keep EVERY format (images, copied files, rich text), like paste
    // does, so reading aloud never wipes a copied screenshot or file.
    #[cfg(windows)]
    let original = super::paste::win_clip::save();
    let mut clipboard = Clipboard::new().map_err(|e| e.to_string())?;
    #[cfg(not(windows))]
    let original = clipboard.get_text().ok();
    // Clear so we can tell "nothing was selected" from "old clipboard text".
    let _ = clipboard.clear();

    super::paste::press_shortcut('c')?;
    std::thread::sleep(Duration::from_millis(180));

    let selected = clipboard.get_text().unwrap_or_default();

    // Put the user's original clipboard back.
    #[cfg(windows)]
    if !original.is_empty() {
        drop(clipboard);
        super::paste::win_clip::restore(&original);
    }
    #[cfg(not(windows))]
    if let Some(orig) = original {
        let _ = clipboard.set_text(orig);
    }
    Ok(selected.trim().to_string())
}

/// Hotkey entry point: toggle — stop if speaking, otherwise read the selection.
pub fn read_selection(app: &AppHandle) {
    let state = app.state::<AppState>();

    // Toggle off if currently speaking.
    if state.tts.speaking.load(Ordering::SeqCst) {
        if let Ok(mut slot) = state.tts.ctrl.lock() {
            if let Some(tx) = slot.take() {
                let _ = tx.send(TtsCmd::Stop);
            }
        }
        return;
    }

    let voice_id = state
        .config
        .lock()
        .map(|c| c.tts_voice_id.clone())
        .unwrap_or_default();
    if voice_id.is_empty() {
        report(
            app,
            "No voice selected — download one in Model Store → Text to Speech.",
        );
        return;
    }
    let Some(voice) = resolve_voice(&voice_id) else {
        report(
            app,
            &format!("Voice '{voice_id}' is not downloaded — get it in Model Store → Text to Speech."),
        );
        return;
    };

    // Show feedback immediately — the pill turns blue right away, before the
    // (short) modifier-release wait and clipboard copy below, so nothing
    // feels like a stall. Also unblocks the global-shortcut handler thread.
    let _ = app.emit("tts://state", "synthesizing");
    let app = app.clone();
    std::thread::spawn(move || {
        let text = match copy_selection() {
            Ok(t) => t,
            Err(e) => {
                report(&app, &format!("Could not read the selection: {e}"));
                let _ = app.emit("tts://state", "idle");
                return;
            }
        };
        // Length only: the text itself never goes in the log (logs are shared in bug reports).
        crate::logging::log_info("tts", &format!("read aloud: {} chars selected", text.chars().count()));
        if text.is_empty() {
            report(&app, "Nothing selected — highlight some text, then press the read-aloud hotkey.");
            let _ = app.emit("tts://state", "idle");
            return;
        }
        spawn_playback(&app, voice, text, true);
    });
}

/// Speak an explicit string (Settings "Test voice", Model Store "Preview").
/// `voice_id` picks a voice for this one sample; None uses the active voice.
pub fn speak_text(app: &AppHandle, text: String, voice_id: Option<String>) {
    let state = app.state::<AppState>();
    if state.tts.speaking.load(Ordering::SeqCst) {
        stop(app);
        return;
    }
    let active = state
        .config
        .lock()
        .map(|c| c.tts_voice_id.clone())
        .unwrap_or_default();
    let voice_id = voice_to_speak(voice_id, active);
    let voice = if voice_id.is_empty() { None } else { resolve_voice(&voice_id) };
    let Some(voice) = voice else {
        report_quiet(app, "No voice downloaded — pick one in Model Store → Text-to-Speech.");
        return;
    };
    spawn_playback(app, voice, text, false);
}

/// The voice a sample plays in: the one asked for (a Model Store row), else the active one.
fn voice_to_speak(requested: Option<String>, active: String) -> String {
    requested.filter(|v| !v.is_empty()).unwrap_or(active)
}

#[cfg(test)]
mod voice_tests {
    // Review #35: every row's Preview played the active voice.
    #[test]
    fn a_preview_plays_its_own_voice() {
        assert_eq!(super::voice_to_speak(Some("en_GB-alba".into()), "en_US-amy".into()), "en_GB-alba");
        assert_eq!(super::voice_to_speak(None, "en_US-amy".into()), "en_US-amy");
        assert_eq!(super::voice_to_speak(Some(String::new()), "en_US-amy".into()), "en_US-amy");
    }
}

#[cfg(test)]
mod primary_selection_tests {
    use super::{primary_selection_commands, read_primary_selection_with, SelectionOutcome};

    #[test]
    fn wayland_tries_wl_paste_first_then_x11_fallbacks() {
        let cmds: Vec<&str> = primary_selection_commands(true)
            .iter()
            .map(|(prog, _)| *prog)
            .collect();
        assert_eq!(cmds, vec!["wl-paste", "xclip", "xsel"]);
    }

    #[test]
    fn x11_skips_wl_paste() {
        let cmds: Vec<&str> = primary_selection_commands(false)
            .iter()
            .map(|(prog, _)| *prog)
            .collect();
        assert_eq!(cmds, vec!["xclip", "xsel"]);
    }

    #[test]
    fn trims_and_stops_at_first_non_empty_result() {
        let mut called = Vec::new();
        let res = read_primary_selection_with(true, |prog, _| {
            called.push(prog.to_string());
            match prog {
                "wl-paste" => SelectionOutcome::Text("  hello world \n".into()),
                _ => SelectionOutcome::Text("should not run".into()),
            }
        });
        assert_eq!(res.as_deref(), Some("hello world"));
        assert_eq!(called, vec!["wl-paste"]);
    }

    #[test]
    fn wayland_stops_when_wl_paste_reports_empty_instead_of_reading_stale_x11() {
        let mut called = Vec::new();
        let res = read_primary_selection_with(true, |prog, _| {
            called.push(prog.to_string());
            match prog {
                "wl-paste" => SelectionOutcome::Empty,
                "xclip" => SelectionOutcome::Text("stale xwayland selection".into()),
                _ => SelectionOutcome::Empty,
            }
        });
        assert_eq!(res, None);
        assert_eq!(called, vec!["wl-paste"]);

        let mut called_ws = Vec::new();
        let res_ws = read_primary_selection_with(true, |prog, _| {
            called_ws.push(prog.to_string());
            match prog {
                "wl-paste" => SelectionOutcome::Text("   \n\t ".into()),
                "xclip" => SelectionOutcome::Text("stale xwayland selection".into()),
                _ => SelectionOutcome::Empty,
            }
        });
        assert_eq!(res_ws, None);
        assert_eq!(called_ws, vec!["wl-paste"]);
    }

    #[test]
    fn falls_through_only_when_wl_paste_is_not_installed() {
        let mut called = Vec::new();
        let res = read_primary_selection_with(true, |prog, _| {
            called.push(prog.to_string());
            match prog {
                "wl-paste" => SelectionOutcome::NotInstalled,
                "xclip" => SelectionOutcome::NotInstalled,
                "xsel" => SelectionOutcome::Text("selected on xsel".into()),
                _ => SelectionOutcome::Empty,
            }
        });
        assert_eq!(res.as_deref(), Some("selected on xsel"));
        assert_eq!(called, vec!["wl-paste", "xclip", "xsel"]);
    }

    #[test]
    fn returns_none_when_all_helpers_fail_or_empty() {
        let res = read_primary_selection_with(false, |_, _| SelectionOutcome::Empty);
        assert_eq!(res, None);

        let res = read_primary_selection_with(true, |_, _| SelectionOutcome::NotInstalled);
        assert_eq!(res, None);
    }
}

/// A downloaded voice, resolved to whichever bundled engine can speak it.
enum Voice {
    /// Piper: flat .onnx file (its .onnx.json config sits next to it).
    Piper(PathBuf),
    /// sherpa-onnx VITS voice: extracted archive directory. `model` is the
    /// .onnx inside; tokens.txt (and optional espeak-ng-data) live in `dir`.
    Sherpa { dir: PathBuf, model: PathBuf },
    /// Kokoro sherpa-onnx voice: one archive holds many voices, picked by sid.
    Kokoro { dir: PathBuf, model: PathBuf, sid: i32 },
}

fn resolve_voice(voice_id: &str) -> Option<Voice> {
    let (base_id, sid) = match voice_id.split_once('#') {
        Some((a, b)) => (a, b.parse::<i32>().unwrap_or(0)),
        None => (voice_id, 0),
    };
    let piper = registry::tts_model_path(base_id);
    if piper.exists() {
        return Some(Voice::Piper(piper));
    }
    let model = registry::sherpa_voice_model(base_id)?;
    let dir = registry::sherpa_voice_dir(base_id);
    if dir.join("voices.bin").exists() {
        return Some(Voice::Kokoro { dir, model, sid });
    }
    Some(Voice::Sherpa { dir, model })
}

fn spawn_playback(app: &AppHandle, voice: Voice, text: String, show_notice: bool) {
    let state = app.state::<AppState>();
    // Register a fresh cancel channel (replacing any stale one).
    let (tx, rx) = std::sync::mpsc::channel::<TtsCmd>();
    if let Ok(mut slot) = state.tts.ctrl.lock() {
        *slot = Some(tx);
    }
    let speaking = state.tts.speaking.clone();
    speaking.store(true, Ordering::SeqCst);
    state.tts.paused.store(false, Ordering::SeqCst);

    let paused = state.tts.paused.clone();
    let app = app.clone();
    std::thread::spawn(move || {
        let result = synth_and_play(&app, &voice, &text, &rx);
        speaking.store(false, Ordering::SeqCst);
        paused.store(false, Ordering::SeqCst);
        let _ = app.emit("tts://state", "idle");
        if let Err(e) = result {
            report_with_notice(&app, &format!("Read aloud failed: {e}"), show_notice);
        }
    });
}

/// Explicit stop (command / future UI button).
pub fn stop(app: &AppHandle) {
    let state = app.state::<AppState>();
    let tx = state.tts.ctrl.lock().ok().and_then(|mut slot| slot.take());
    if let Some(tx) = tx {
        let _ = tx.send(TtsCmd::Stop);
    }
}

/// Pause the current read-aloud (no-op if not speaking).
pub fn pause(app: &AppHandle) {
    let state = app.state::<AppState>();
    if !state.tts.speaking.load(Ordering::SeqCst) { return; }
    if let Ok(slot) = state.tts.ctrl.lock() {
        if let Some(tx) = slot.as_ref() { let _ = tx.send(TtsCmd::Pause); }
    }
    state.tts.paused.store(true, Ordering::SeqCst);
    let _ = app.emit("tts://state", "paused");
}

/// Resume a paused read-aloud.
pub fn resume(app: &AppHandle) {
    let state = app.state::<AppState>();
    if !state.tts.speaking.load(Ordering::SeqCst) { return; }
    if let Ok(slot) = state.tts.ctrl.lock() {
        if let Some(tx) = slot.as_ref() { let _ = tx.send(TtsCmd::Resume); }
    }
    state.tts.paused.store(false, Ordering::SeqCst);
    let _ = app.emit("tts://state", "speaking");
}

fn synthesize(voice: &Voice, text: &str, wav: &std::path::Path, num_threads: i32) -> Result<(), String> {
    // Both engines get the text flattened to one line so the whole selection
    // is spoken as one passage.
    let one_line = text.replace(['\r', '\n'], " ");

    // sherpa voices go through the in-process C API (see sherpa.rs) — the
    // CLI mangles non-Latin text on Windows (narrow argv → ANSI codepage).
    let model = match voice {
        Voice::Sherpa { dir, model } => return super::sherpa::synthesize(dir, model, &one_line, wav, num_threads, 0),
        Voice::Kokoro { dir, model, sid } => return super::sherpa::synthesize(dir, model, &one_line, wav, num_threads, *sid),
        Voice::Piper(model) => model,
    };

    let exe = piper_exe();
    if !exe.exists() {
        return Err(format!(
            "Piper engine not found at {} — reinstall the app.",
            exe.display()
        ));
    }
    let mut cmd = Command::new(&exe);
    cmd.arg("--model")
        .arg(model)
        .arg("--output_file")
        .arg(wav)
        .stdin(Stdio::piped()) // Piper reads the text from stdin (UTF-8-safe)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().map_err(|e| format!("could not start TTS engine: {e}"))?;
    if let Some(stdin) = child.stdin.take() {
        let mut stdin = stdin;
        let _ = stdin.write_all(one_line.as_bytes());
        // stdin drops here, closing the pipe so Piper finishes.
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if !status.success() {
        return Err("TTS engine exited with an error (voice files may be corrupted — re-download the voice).".into());
    }
    Ok(())
}

/// Fold the commands pressed during synthesis: None if any was Stop, else
/// whether playback starts paused (the last Pause/Resume wins).
fn after_synthesis(cmds: Vec<TtsCmd>) -> Option<bool> {
    let mut paused = false;
    for cmd in cmds {
        match cmd {
            TtsCmd::Stop => return None,
            TtsCmd::Pause => paused = true,
            TtsCmd::Resume => paused = false,
        }
    }
    Some(paused)
}

#[cfg(test)]
mod synthesis_cmd_tests {
    use super::{after_synthesis, TtsCmd};

    // Review #53: a Pause (or a Stop queued behind it) pressed during synthesis was dropped.
    #[test]
    fn commands_pressed_while_synthesizing_are_all_kept() {
        assert_eq!(after_synthesis(vec![TtsCmd::Pause]), Some(true));
        assert_eq!(after_synthesis(vec![TtsCmd::Pause, TtsCmd::Stop]), None);
        assert_eq!(after_synthesis(vec![TtsCmd::Pause, TtsCmd::Resume]), Some(false));
        assert_eq!(after_synthesis(vec![]), Some(false));
    }
}

fn synth_and_play(
    app: &AppHandle,
    voice: &Voice,
    text: &str,
    rx: &Receiver<TtsCmd>,
) -> Result<(), String> {
    let (high_performance, performance_threads) = app
        .state::<AppState>()
        .config
        .lock()
        .map(|c| (c.high_performance, c.performance_threads))
        .unwrap_or((false, 0));
    let threads = super::hotkey::resolve_thread_count(high_performance, performance_threads) as i32;

    let wav = registry::audio_dir().join("tts.wav");

    let _ = app.emit("tts://state", "synthesizing");

    synthesize(voice, text, &wav, threads)?;

    // Every Pause/Resume/Stop pressed while synthesizing, in order (reading
    // only the first used to drop a Pause, or a Stop queued behind it).
    let mut queued = Vec::new();
    loop {
        match rx.try_recv() {
            Ok(cmd) => queued.push(cmd),
            Err(TryRecvError::Empty) => break,
            Err(TryRecvError::Disconnected) => return Ok(()),
        }
    }
    let Some(start_paused) = after_synthesis(queued) else {
        return Ok(()); // stopped while synthesizing
    };

    let _ = app.emit("tts://state", if start_paused { "paused" } else { "speaking" });

    let (_stream, handle) =
        rodio::OutputStream::try_default().map_err(|e| format!("no audio output: {e}"))?;
    let sink = rodio::Sink::try_new(&handle).map_err(|e| e.to_string())?;
    let file = std::fs::File::open(&wav).map_err(|e| e.to_string())?;
    let source =
        rodio::Decoder::new(std::io::BufReader::new(file)).map_err(|e| e.to_string())?;
    sink.append(source);
    if start_paused {
        sink.pause();
    }

    loop {
        match rx.try_recv() {
            Ok(TtsCmd::Stop) | Err(TryRecvError::Disconnected) => {
                sink.stop();
                break;
            }
            Ok(TtsCmd::Pause) => sink.pause(),
            Ok(TtsCmd::Resume) => sink.play(),
            Err(TryRecvError::Empty) => {}
        }
        if sink.empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(60));
    }
    Ok(())
}
