mod audio;
mod coedit;
mod gector;
mod history;
mod llm;
mod logging;
pub mod mcp;
mod models;
mod onnx;
mod proofread;
mod rewrites;
mod system;
mod meeting_job;
mod meeting_summary;
mod transcribe_job;
mod transcription;
mod transcripts;

use audio::capture::{self, Recorder};
use history::HistoryEntry;
use models::{downloader, registry, hf};
use serde::Deserialize;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use system::{hardware, hotkey, overlay, tray};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

/// Runtime config mirrored from the frontend so the global-hotkey pipeline
/// (which runs in Rust) knows which model/language/device to use.
pub struct RuntimeConfig {
    pub model_id: String,
    pub language: String,
    pub audio_device: Option<String>,
    pub hotkey: String,
    /// Pastes the last dictation again (Settings > Dictation > Advanced).
    pub paste_last_hotkey: String,
    /// Opens the suggestion card on the next underline (Shortcuts page).
    pub jump_hotkey: String,
    /// The jump key is switched on (Shortcuts page toggle).
    pub jump_enabled: bool,
    /// Opens the circular quick wheel right under the mouse cursor.
    pub quick_wheel_hotkey: String,
    pub quick_wheel_enabled: bool,
    pub quick_wheel_size: f64,
    // When false, whisper.cpp gets `-ng` (force CPU). When true, the sidecar
    // uses its GPU backend if the bundled binary was built with one.
    pub use_gpu: bool,
    // Comma/newline-separated custom words (names, jargon) fed to whisper.cpp
    // as a priming prompt so it recognizes them more reliably.
    pub vocabulary: String,
    // Whether to actually apply `vocabulary` as a decode-time bias (Whisper
    // initial prompt / Parakeet hotwords). Off = fastest path, no biasing.
    pub use_vocabulary: bool,
    // Parakeet hotword boost strength (0.5–5). Higher biases harder toward the
    // vocabulary. Only used by the sherpa transducer path; Whisper ignores it.
    pub vocabulary_strength: f32,
    // Cloud STT (optional): when stt_source is "cloud", transcription goes to
    // a cloud provider's OpenAI-shaped Whisper endpoint instead of the local
    // whisper.cpp sidecar. See llm::openai::transcribe_audio.
    pub stt_source: String, // "local" | "cloud"
    pub stt_base_url: String,
    pub stt_api_key: String,
    pub stt_cloud_model: String,
    // Spoken-trigger → inserted-text pairs, applied to the final transcript
    // (after AI processing) right before pasting. e.g. ("my email", "a@b.com").
    pub replacements: Vec<(String, String)>,
    // Active AI processing mode (applied after transcription, before paste).
    pub mode_id: String,
    pub mode_source: String, // "none" | "local" (bundled llama-server) | "api" (OpenAI-compatible)
    pub mode_prompt: String,
    pub mode_model: String, // LLM model id / bundled llama-server model
    pub mode_base_url: String, // for "api": e.g. http://localhost:1234/v1
    pub mode_api_key: String,  // for "api": optional (empty for local servers)
    // Behavior flags (Settings toggles).
    pub toggle_mode: bool, // double-tap the hotkey to lock recording on
    // 0–100 (Discord-style): how loud a sound must be to count as speech.
    // Quieter audio (wind, hum) is trimmed before transcription. See audio/gate.rs.
    pub input_sensitivity: u32,
    // Inline proofreading: squiggles under spelling/grammar errors in ANY
    // app's focused text field (system/inline_check.rs). English-only.
    pub inline_proofread: bool,
    // Purple "clearer wording" underlines from CoEdIT on finished sentences
    // (rewrites.rs). Heavy on CPU, so off by default; needs the CoEdIT model.
    pub inline_rewrites: bool,
    pub coedit_enabled: bool,
    // Transcribe natural speech chunks in background while hotkey is held.
    pub chunk_on_silence: bool,
    pub high_performance: bool,
    // Thread count when high_performance is on. 0 = auto (all cores). Otherwise
    // the user's chosen count, clamped to [default, all cores] in hotkey.rs.
    pub performance_threads: u32,
    // Harper rule ids the user turned off (Settings → Inline proofreading).
    pub proofread_disabled_rules: Vec<String>,
    pub gector_sensitivity: String,
    // Extra exe-name substrings (lowercase) where squiggles are suppressed.
    pub proofread_ignore_apps: Vec<String>,
    // Read-aloud (TTS): active Piper voice id + the hotkey that reads the
    // current text selection. See system/tts.rs.
    pub tts_voice_id: String,
    pub tts_hotkey: String,
    pub tts_enabled: bool,
    // Per-app profiles: when the focused app matches, that profile's AI mode
    // overrides the globally active one. Resolved by the frontend (like
    // set_active_mode) so Rust never needs the mode/provider tables.
    pub app_profiles: Vec<AppProfile>,
    // When true, the pill hides itself ~5s after returning to idle and
    // reappears on the next hotkey press. When false (default), it stays
    // visible the whole time the app is running, as before.
    pub pill_auto_hide: bool,
    // When true, a single trailing space is appended to the pasted text so the
    // next dictation doesn't butt up against this one. History stores the
    // clean text (no trailing space) — the space is a paste-time nicety only.
    pub append_trailing_space: bool,
    /// Start/stop sound pack id ("off" = silent). See hotkey::sound_pack.
    pub dictation_sound: String,
    pub save_audio: bool,
    pub audio_clip_limit: usize,
    pub model_unload_minutes: u32,
}

/// Whether the idle reaper should free the STT model now. `minutes == 0` is the
/// "Never" setting, and a dictation in progress always wins over the timer.
fn should_unload(idle_secs: Option<u64>, minutes: u32, recording: bool) -> bool {
    if minutes == 0 || recording {
        return false;
    }
    idle_secs.is_some_and(|s| s >= minutes as u64 * 60)
}

/// Run the keep-warm decode only while no transcription holds `gate` (the
/// STT gate), and hold it until the decode ends. A sherpa recognizer takes
/// one caller at a time; this decode used to run beside a meeting or file
/// piece on the same recognizer. Busy means skip: that job keeps it warm.
async fn warm_if_free(gate: &tokio::sync::Mutex<()>, warm: impl FnOnce() + Send + 'static) -> bool {
    let Ok(_turn) = gate.try_lock() else { return false };
    let _ = tokio::task::spawn_blocking(warm).await;
    true
}

/// Set when the startup preload waited 30 s for settings that never came.
static STARTUP_GAVE_UP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether a settings push should warm the speech model. The first push is
/// startup's to warm, unless startup already gave up waiting for it; later
/// pushes warm only when the model settings changed.
fn preload_on_push(first_push: bool, startup_gave_up: bool, changed: bool) -> bool {
    if first_push { startup_gave_up } else { changed }
}

/// One per-app profile rule, fully resolved by the frontend.
#[derive(Deserialize, Clone, Default)]
pub struct AppProfile {
    pub app_match: String, // lowercase substring of the exe name, e.g. "code"
    pub mode_source: String,
    pub mode_prompt: String,
    pub mode_model: String,
    pub mode_base_url: String,
    pub mode_api_key: String,
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            model_id: "base.en".into(),
            language: "auto".into(),
            audio_device: None,
            hotkey: "Ctrl+Shift+Space".into(),
            paste_last_hotkey: "Alt+Shift+Z".into(),
            jump_hotkey: "Alt+Shift+G".into(),
            jump_enabled: true,
            quick_wheel_hotkey: "Alt+Shift+Q".into(),
            quick_wheel_enabled: true,
            quick_wheel_size: 420.0,
            use_gpu: false,
            vocabulary: String::new(),
            use_vocabulary: true,
            vocabulary_strength: 1.5,
            stt_source: "local".into(),
            stt_base_url: String::new(),
            stt_api_key: String::new(),
            stt_cloud_model: String::new(),
            replacements: Vec::new(),
            mode_id: "raw".into(),
            mode_source: "none".into(),
            mode_prompt: String::new(),
            mode_model: String::new(),
            mode_base_url: String::new(),
            mode_api_key: String::new(),
            toggle_mode: true,
            input_sensitivity: 50,
            inline_proofread: false,
            inline_rewrites: false,
            coedit_enabled: false,
            chunk_on_silence: true,
            high_performance: false,
            performance_threads: 0,
            proofread_disabled_rules: Vec::new(),
            gector_sensitivity: "balanced".into(),
            proofread_ignore_apps: Vec::new(),
            tts_voice_id: String::new(),
            tts_hotkey: "Ctrl+Alt+S".into(),
            tts_enabled: true,
            app_profiles: Vec::new(),
            pill_auto_hide: false,
            append_trailing_space: false,
            dictation_sound: "chorus".into(),
            save_audio: true,
            audio_clip_limit: 20,
            model_unload_minutes: 0,
        }
    }
}

/// Hotkey tap-tracking for double-tap lock mode (see hotkey.rs).
#[derive(Default)]
pub struct TapState {
    /// Recording is locked on (double-tap); next press stops it.
    pub locked: bool,
    /// True while the physical key is held — filters OS key-repeat presses.
    pub key_down: bool,
    /// When the current press started (None when key is up).
    pub press_at: Option<Instant>,
    /// When the last quick tap's release happened (for double-tap detection).
    pub last_tap_at: Option<Instant>,
    /// Bumped on every press; lets the deferred single-tap finalizer detect
    /// that another press superseded it.
    pub press_seq: u64,
    /// Swallow the release that follows a press we already acted on.
    pub ignore_release: bool,
}

/// Shared app state.
#[derive(Default)]
pub struct AppState {
    pub recorder: Mutex<Option<Recorder>>,
    pub config: Mutex<RuntimeConfig>,
    pub llama: Mutex<llm::llama::LlamaServer>,
    pub whisper_server: Mutex<transcription::server::WhisperServer>,
    /// Resident sherpa-onnx STT recognizer (Moonshine or SenseVoice), keyed by
    /// "<model_id>|<threads>" so it loads once and reloads only when the model
    /// or thread count changes.
    pub sherpa_stt: Mutex<Option<(String, Arc<system::sherpa_stt::SherpaSttEngine>)>>,
    pub segmenter: Arc<audio::segmenter::Segmenter>,
    pub last_stt_use: Mutex<Option<std::time::Instant>>,
    /// Set once the frontend has pushed the real settings. Preload waits for it,
    /// otherwise it races startup and warms the default model instead of yours.
    pub config_pushed: AtomicBool,
    /// True only when the user explicitly hid the overlay (menu/tray). The
    /// keep-alive loop respects this and won't force it back.
    pub overlay_hidden: AtomicBool,
    /// Bumped on each overlay resize so an in-flight tween knows it's superseded.
    pub overlay_resize_gen: AtomicU64,
    /// Bumped whenever the pill has a reason to stay visible (recording
    /// starts, or a fresh idle period begins) so a stale auto-hide timer from
    /// an earlier idle period knows it's been superseded and does nothing.
    pub pill_activity_gen: AtomicU64,
    /// Double-tap hotkey lock state.
    pub tap: Mutex<TapState>,
    /// Exe basename of the app focused when the key went down. Only read when
    /// that recording stops, into its own `Target` (see hotkey.rs): the next
    /// press overwrites this, so a dictation still processing must not read it.
    pub active_app: Mutex<String>,
    /// Read-aloud playback state (see system/tts.rs).
    pub tts: system::tts::TtsState,
    pub download_cancels: Mutex<std::collections::HashMap<String, Arc<downloader::DownloadStopFlag>>>,
    pub download_locks: Mutex<std::collections::HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Serializes ALL speech-to-text inference to one at a time. The background
    /// chunk worker and the final tail must never decode on the shared engine
    /// concurrently — whisper-server and the sherpa recognizer both corrupt
    /// output (garbled/truncated text) under concurrent decode.
    pub stt_gate: tokio::sync::Mutex<()>,
}

impl AppState {
    pub async fn register_download(&self, model_id: &str) -> Result<(Arc<downloader::DownloadStopFlag>, tokio::sync::OwnedMutexGuard<()>), String> {
        let lock = {
            let mut locks = self.download_locks.lock().map_err(|e| e.to_string())?;
            locks.entry(model_id.to_string()).or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))).clone()
        };
        let guard = lock.lock_owned().await;
        let mut map = self.download_cancels.lock().map_err(|e| e.to_string())?;
        let flag = Arc::new(downloader::DownloadStopFlag::default());
        map.insert(model_id.to_string(), flag.clone());
        Ok((flag, guard))
    }

    pub fn unregister_download(&self, model_id: &str) {
        if let Ok(mut map) = self.download_cancels.lock() {
            map.remove(model_id);
        }
    }
}

pub struct DownloadGuard<'a>(pub &'a AppState, pub String, pub tokio::sync::OwnedMutexGuard<()>);
impl<'a> Drop for DownloadGuard<'a> {
    fn drop(&mut self) {
        self.0.unregister_download(&self.1);
    }
}

/// Ensure the bundled llama.cpp server is running for `model_id`, then run a
/// system+user chat through it. Used by the pipeline and the mode test.
pub async fn run_local_llm(
    app: &AppHandle,
    model_id: &str,
    system_prompt: &str,
    text: &str,
) -> Result<String, String> {
    // Held through the chat, so a meeting summary can't swap the model out mid-dictation.
    let _turn = LOCAL_LLM_TURN.lock().await;
    ensure_local_llm(app, model_id).await?;
    llm::openai::chat(&llm::llama::base_url(), "", model_id, system_prompt, text).await
}

/// Taken to start the local model and, for short calls (dictation AI, Qwen3-ASR), to use it.
/// Lock order: `stt_gate` first, then this; nothing holding this may wait on `stt_gate`.
pub(crate) static LOCAL_LLM_TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Start the bundled llama-server with `model_id` unless it already runs it.
pub async fn ensure_local_llm(app: &AppHandle, model_id: &str) -> Result<(), String> {
    let model_path = registry::llm_model_path(model_id);
    if !model_path.exists() {
        return Err(format!("Local model '{model_id}' is not downloaded"));
    }
    let (high_performance, performance_threads, use_gpu) = {
        let state = app.state::<AppState>();
        let cfg = state.config.lock().map_err(|e| e.to_string())?;
        (cfg.high_performance, cfg.performance_threads, cfg.use_gpu)
    };
    let threads = hotkey::resolve_thread_count(high_performance, performance_threads);

    let needs_wait = {
        let state = app.state::<AppState>();
        let mut server = state.llama.lock().map_err(|e| e.to_string())?;
        if server.is_running_model(model_id) {
            false
        } else {
            server.start(&model_path, model_id, threads, use_gpu, None)?;
            true
        }
    };
    if needs_wait {
        llm::llama::wait_ready(std::time::Duration::from_secs(120)).await?;
    }
    Ok(())
}

/// True when a system package manager owns this install (the Arch/AUR
/// package drops this marker). Its updates come from pacman/yay, so the
/// built-in updater — which would try to install a .deb — stays off.
#[tauri::command]
fn package_managed() -> bool {
    cfg!(target_os = "linux") && std::path::Path::new("/usr/lib/Silent Voice/.package-managed").exists()
}

// ---------------- Hardware ----------------

#[tauri::command]
async fn get_hardware_info() -> hardware::HardwareInfo {
    hardware::detect()
}

#[tauri::command]
async fn recommend_device_defaults() -> hardware::DeviceRecommendation {
    hardware::recommend(&hardware::detect())
}

/// One pasteable blob of app + system info and the tail of the log, so a
/// non-technical user reporting a problem can share everything at once.
#[tauri::command]
async fn copy_diagnostics(app: AppHandle) -> String {
    blocking(move || {
        let state = app.state::<AppState>();
        format!("{}--- recent log ---\n{}\n", diagnostics_header(&state), crate::logging::recent(400))
    })
    .await
}

/// Run file/audio/hardware work on the blocking pool. A plain sync command
/// runs on the main thread and freezes every window, and an async one that
/// blocks holds up a tokio worker other tasks need (review #42).
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    // A JoinError only comes from a panic (which aborts the app) or a
    // cancelled runtime, so there is no result to recover.
    tauri::async_runtime::spawn_blocking(f).await.expect("blocking task ended")
}

/// Save diagnostics + the whole log to Downloads and show the file.
#[tauri::command]
async fn export_logs(state: State<'_, AppState>) -> Result<String, String> {
    let path = crate::logging::export(&diagnostics_header(&state))?;
    crate::logging::reveal(&path);
    Ok(path.display().to_string())
}

#[tauri::command]
fn open_logs_folder() {
    crate::logging::reveal(&crate::logging::logs_folder());
}

/// Open a web page in the default browser (a provider's API-key page).
/// https only, and no spaces or quotes, so nothing but a URL reaches the OS.
#[tauri::command]
fn open_url(url: String) -> Result<(), String> {
    if !url.starts_with("https://") || url.chars().any(|c| c.is_whitespace() || c == '"' || c == '\'') {
        return Err("Only https links can be opened.".into());
    }
    // rundll32 instead of `cmd /c start`: cmd would treat & in a URL as a command separator.
    #[cfg(windows)]
    let r = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", &url]).spawn();
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(&url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(&url).spawn();
    r.map(|_| ()).map_err(|e| format!("Could not open the browser: {e}"))
}

#[cfg(any(target_os = "linux", test))]
fn format_linux_diagnostics(
    wayland_display: Option<&str>,
    display: Option<&str>,
    desktop: Option<&str>,
    has_tool: impl Fn(&str) -> bool,
) -> String {
    let display_server = if wayland_display.is_some_and(|v| !v.is_empty()) {
        "wayland"
    } else if display.is_some_and(|v| !v.is_empty()) {
        "x11"
    } else {
        "unknown"
    };
    let desktop = desktop
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or("unknown");
    let tools = ["wtype", "wl-paste", "xclip", "xsel", "xprop"]
        .iter()
        .map(|t| format!("{t}={}", if has_tool(t) { "yes" } else { "no" }))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "display server: {display_server}\n\
         desktop: {desktop}\n\
         linux tools: {tools}\n"
    )
}

#[cfg(target_os = "linux")]
fn tool_on_path(name: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| {
        dir.join(name)
            .metadata()
            .map(|m| m.is_file() && (m.permissions().mode() & 0o111 != 0))
            .unwrap_or(false)
    })
}

#[cfg(target_os = "linux")]
fn linux_diagnostics() -> String {
    let wayland = std::env::var("WAYLAND_DISPLAY").ok();
    let display = std::env::var("DISPLAY").ok();
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").ok();
    format_linux_diagnostics(
        wayland.as_deref(),
        display.as_deref(),
        desktop.as_deref(),
        tool_on_path,
    )
}

fn diagnostics_header(state: &AppState) -> String {
    let hw = hardware::detect();
    let (model, source, lang, gpu, hp, threads, mode) = state
        .config
        .lock()
        .map(|c| {
            (
                c.model_id.clone(),
                c.stt_source.clone(),
                c.language.clone(),
                c.use_gpu,
                c.high_performance,
                c.performance_threads,
                c.mode_id.clone(),
            )
        })
        .unwrap_or_default();
    #[cfg(target_os = "linux")]
    let linux_env = linux_diagnostics();
    #[cfg(not(target_os = "linux"))]
    let linux_env = "";
    format!(
        "Silent Voice diagnostics\n\
         version: {ver}\n\
         os: {os}\n\
         {linux_env}\
         cpu: {cpu} ({phys} cores / {logi} threads)\n\
         ram: {ram_total:.1} GB total, {ram_free:.1} GB free\n\
         gpu: {gpu_name}\n\
         disk free: {disk:.0} GB\n\
         avx2: {avx2}  avx512: {avx512}\n\
         --- settings ---\n\
         stt source: {source}\n\
         speech model: {model}\n\
         language: {lang}\n\
         use gpu: {gpu}\n\
         high performance: {hp} (threads: {threads})\n\
         active mode: {mode}\n\
         accessibility trusted: {ax}\n",
        ver = env!("CARGO_PKG_VERSION"),
        os = hw.os,
        cpu = hw.cpu_brand,
        phys = hw.physical_cores,
        logi = hw.logical_cores,
        ram_total = hw.total_ram_gb,
        ram_free = hw.available_ram_gb,
        gpu_name = hw.gpu_name.clone().unwrap_or_else(|| "none detected".into()),
        disk = hw.free_disk_gb,
        avx2 = hw.has_avx2,
        avx512 = hw.has_avx512,
        source = source,
        model = if model.trim().is_empty() { "(none selected)".to_string() } else { model },
        lang = lang,
        gpu = gpu,
        hp = hp,
        threads = threads,
        mode = if mode.trim().is_empty() { "raw".to_string() } else { mode },
        ax = crate::system::accessibility::is_trusted(),
    )
}

#[tauri::command]
async fn list_input_devices() -> Vec<String> {
    capture::list_input_devices()
}

static MIC_PROBE: Mutex<Option<std::sync::mpsc::Sender<capture::Control>>> = Mutex::new(None);

#[tauri::command]
fn start_mic_probe(app: AppHandle, device: Option<String>) -> Result<(), String> {
    stop_mic_probe()?;
    let tx = capture::start_level_probe(device, move |level| {
        let _ = app.emit("mic://level", level);
    });
    *MIC_PROBE.lock().map_err(|e| e.to_string())? = Some(tx);
    Ok(())
}

#[tauri::command]
fn stop_mic_probe() -> Result<(), String> {
    if let Some(tx) = MIC_PROBE.lock().map_err(|e| e.to_string())?.take() {
        let _ = tx.send(capture::Control::Stop);
    }
    Ok(())
}

// ---------------- Runtime config ----------------

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn update_runtime_config(
    app: AppHandle,
    state: State<AppState>,
    model_id: String,
    language: String,
    audio_device: Option<String>,
    vocabulary: String,
    use_vocabulary: bool,
    vocabulary_strength: f32,
    stt_source: String,
    stt_base_url: String,
    stt_api_key: String,
    stt_cloud_model: String,
    use_gpu: bool,
) -> Result<(), String> {
    let mut cfg = state.config.lock().map_err(|e| e.to_string())?;
    // What the loaded voice model is built from (the word list is baked into Parakeet).
    let stt_key = |c: &RuntimeConfig| {
        format!("{}|{}|{}|{}|{}|{}|{}", c.model_id, c.language, c.vocabulary, c.use_vocabulary, c.vocabulary_strength, c.use_gpu, c.stt_source)
    };
    let before = stt_key(&cfg);
    cfg.model_id = model_id;
    cfg.language = language;
    cfg.audio_device = audio_device;
    cfg.vocabulary = vocabulary;
    cfg.use_vocabulary = use_vocabulary;
    cfg.vocabulary_strength = vocabulary_strength;
    cfg.stt_source = stt_source;
    cfg.stt_base_url = stt_base_url;
    cfg.stt_api_key = stt_api_key;
    cfg.stt_cloud_model = stt_cloud_model;
    cfg.use_gpu = use_gpu;
    let changed = stt_key(&cfg) != before;
    drop(cfg);
    // Startup has its own preload; after that, rebuild the model as soon as the
    // user stops typing, so the next dictation doesn't wait ~10 s for it.
    let first_push = !state.config_pushed.swap(true, std::sync::atomic::Ordering::Relaxed);
    if preload_on_push(first_push, STARTUP_GAVE_UP.load(std::sync::atomic::Ordering::Relaxed), changed) {
        static GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let gen = GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
            if GEN.load(std::sync::atomic::Ordering::Relaxed) == gen {
                let _ = transcription::whisper::preload(&app).await;
            }
        });
    }
    Ok(())
}

#[tauri::command]
fn set_text_replacements(
    state: State<AppState>,
    pairs: Vec<(String, String)>,
) -> Result<(), String> {
    let mut cfg = state.config.lock().map_err(|e| e.to_string())?;
    cfg.replacements = pairs;
    Ok(())
}

#[tauri::command]
fn set_behavior(
    app: AppHandle,
    state: State<AppState>,
    toggle_mode: bool,
    input_sensitivity: u32,
    inline_proofread: bool,
    inline_rewrites: bool,
    high_performance: bool,
    performance_threads: u32,
    proofread_disabled_rules: Vec<String>,
    gector_sensitivity: String,
    proofread_ignore_apps: Vec<String>,
    pill_auto_hide: bool,
    append_trailing_space: bool,
    coedit_enabled: bool,
    chunk_on_silence: bool,
    save_audio: bool,
    audio_clip_limit: usize,
    model_unload_minutes: u32,
    dictation_sound: String,
) -> Result<(), String> {
    let (coedit_was_enabled, prev_auto_hide) = {
        let mut cfg = state.config.lock().map_err(|e| e.to_string())?;
        cfg.toggle_mode = toggle_mode;
        cfg.input_sensitivity = input_sensitivity.min(100);
        cfg.inline_proofread = inline_proofread;
        cfg.inline_rewrites = inline_rewrites;
        cfg.high_performance = high_performance;
        cfg.performance_threads = performance_threads;
        cfg.model_unload_minutes = model_unload_minutes;
        cfg.proofread_disabled_rules = proofread_disabled_rules;
        cfg.gector_sensitivity = gector_sensitivity;
        cfg.proofread_ignore_apps = proofread_ignore_apps
            .into_iter()
            .map(|a| a.trim().to_lowercase())
            .filter(|a| !a.is_empty())
            .collect();
        let prev_auto_hide = cfg.pill_auto_hide;
        cfg.pill_auto_hide = pill_auto_hide;
        cfg.append_trailing_space = append_trailing_space;
        cfg.dictation_sound = dictation_sound;
        let coedit_was_enabled = cfg.coedit_enabled;
        cfg.coedit_enabled = coedit_enabled;
        cfg.chunk_on_silence = chunk_on_silence;
        cfg.save_audio = save_audio;
        cfg.audio_clip_limit = audio_clip_limit;
        (coedit_was_enabled, prev_auto_hide)
    };
    if prev_auto_hide && !pill_auto_hide {
        system::overlay::on_autohide_setting_changed(&app, false);
    }
    if coedit_enabled && !coedit_was_enabled {
        std::thread::spawn(coedit::prewarm);
    }
    Ok(())
}

/// Active accent palette for the inline-proofread suggestion popup. Index maps
/// to squiggle::PALETTES order (violet, teal, amber-blue, orange, brightness).
/// Theme is a popup-only visual choice, so it lives here rather than in
/// RuntimeConfig — the frontend persists it and re-pushes on startup.
#[tauri::command]
fn set_popup_theme(theme: String) -> Result<(), String> {
    let idx = match theme.as_str() {
        "violet" => 0,
        "teal" => 1,
        "amber-blue" => 2,
        "orange" => 3,
        "brightness" => 4,
        _ => 0,
    };
    #[cfg(windows)]
    system::squiggle::set_theme(idx);
    #[cfg(not(windows))]
    let _ = idx;
    Ok(())
}


/// Card surface for the inline-proofread popup: "dark" (#151a26, the original
/// look) or "light" (#ffffff). Popup-only like the theme/style above, so the
/// frontend persists it and re-pushes on startup.
#[tauri::command]
fn set_popup_surface(surface: String) -> Result<(), String> {
    let idx = match surface.as_str() {
        "light" => 1,
        _ => 0,
    };
    #[cfg(windows)]
    system::squiggle::set_surface(idx);
    #[cfg(not(windows))]
    let _ = idx;
    Ok(())
}

#[tauri::command]
fn set_app_profiles(state: State<AppState>, profiles: Vec<AppProfile>) -> Result<(), String> {
    let mut cfg = state.config.lock().map_err(|e| e.to_string())?;
    cfg.app_profiles = profiles;
    Ok(())
}

#[tauri::command]
fn set_autostart(enabled: bool) -> Result<(), String> {
    system::autostart::set_enabled(enabled)
}

#[tauri::command]
fn get_autostart() -> bool {
    system::autostart::is_enabled()
}

/// Apply an inline-proofread suggestion the macOS popup is offering.
/// Returns false when the text moved under us, in which case nothing is written.
#[tauri::command]
async fn inline_fix(start: usize, end: usize, expected: String, replacement: String) -> bool {
    // Linux waits up to 1.5 s for the watcher to apply it.
    blocking(move || inline_fix_now(start, end, expected, replacement)).await
}

fn inline_fix_now(start: usize, end: usize, expected: String, replacement: String) -> bool {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        system::inline_unix::apply_pending_fix(start, end, &expected, &replacement)
    }
    #[cfg(windows)]
    {
        let _ = (start, end, expected, replacement);
        false
    }
}

#[tauri::command]
fn accessibility_granted() -> bool {
    system::accessibility::is_trusted()
}

#[tauri::command]
fn open_accessibility_settings() {
    system::accessibility::open_settings()
}

#[tauri::command]
fn set_hotkey(app: AppHandle, state: State<AppState>, accelerator: String) -> Result<(), String> {
    // Register the new key BEFORE dropping the old one: if the new key is
    // taken, the old one must keep working (dictation would be dead otherwise).
    let prev = state.config.lock().map_err(|e| e.to_string())?.hotkey.clone();
    let shortcut = Shortcut::from_str(&accelerator)
        .map_err(|_| format!("'{accelerator}' isn't a key combination Silent Voice can use."))?;
    let gs = app.global_shortcut();
    if prev == accelerator && gs.is_registered(shortcut) {
        return Ok(()); // startup sync / same key picked again
    }
    if let Err(e) = gs.register(shortcut) {
        crate::logging::log_error("hotkey", &format!("could not register '{accelerator}': {e}"));
        let keep = if prev == accelerator { String::new() } else { format!(" Still using {prev}.") };
        return Err(format!("{accelerator} is already used by Windows or another app.{keep}"));
    }
    if prev != accelerator {
        if let Ok(s) = Shortcut::from_str(&prev) {
            let _ = gs.unregister(s);
        }
    }
    state.config.lock().map_err(|e| e.to_string())?.hotkey = accelerator;
    Ok(())
}

/// The Shortcuts page is picking a key: Silent Voice's own global shortcuts
/// report themselves (`shortcut://captured`) instead of acting. Returns the
/// capture id for `stop_key_capture`.
#[tauri::command]
fn start_key_capture(app: AppHandle) -> u32 {
    crate::system::key_capture::start(app)
}

/// A line from the page for the log (e.g. why a new shortcut was refused).
/// Never pass user text here: logs are shared in bug reports.
#[tauri::command]
fn log_ui(scope: String, message: String) {
    let scope: String = scope.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(24).collect();
    let message: String = message.chars().take(300).collect();
    crate::logging::log_info(&format!("ui/{scope}"), &message);
}

/// The global shortcut whose key-down the Shortcuts picker took; its key-up
/// must be ignored too (a release without a press would confuse push-to-talk).
static PICKER_HELD: Mutex<Option<u32>> = Mutex::new(None);

fn picker_took(app: &AppHandle, shortcut: &Shortcut, state: ShortcutState) -> bool {
    let mut held = PICKER_HELD.lock().unwrap_or_else(|e| e.into_inner());
    if let ShortcutState::Released = state {
        if *held == Some(shortcut.id()) {
            *held = None;
            return true;
        }
        return false;
    }
    if !crate::system::key_capture::active() {
        return false;
    }
    // Report the key by the name the page uses (the saved setting string).
    let name = app.try_state::<AppState>().and_then(|s| {
        let c = s.config.lock().ok()?;
        let found = [&c.hotkey, &c.paste_last_hotkey, &c.tts_hotkey, &c.jump_hotkey, &c.quick_wheel_hotkey]
            .into_iter()
            .filter(|h| *h != &c.jump_hotkey || c.jump_enabled)
            .filter(|h| *h != &c.quick_wheel_hotkey || c.quick_wheel_enabled)
            .find(|h| Shortcut::from_str(h).map_or(false, |s| s == *shortcut))
            .cloned();
        found
    });
    let Some(name) = name else { return false }; // e.g. Esc-to-cancel: not a pickable key
    if crate::system::key_capture::intercept(&name) {
        *held = Some(shortcut.id());
        return true;
    }
    false
}

#[tauri::command]
fn stop_key_capture(id: u32) {
    crate::system::key_capture::stop(id);
}

#[tauri::command]
fn preview_dictation_sound(pack: String) {
    // Start, then stop, so the pair can be judged without dictating.
    hotkey::play_sound(&pack, true);
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(700));
        hotkey::play_sound(&pack, false);
    });
}

#[tauri::command]
fn set_paste_last_hotkey(app: AppHandle, state: State<AppState>, accelerator: String) -> Result<(), String> {
    let prev = state.config.lock().map_err(|e| e.to_string())?.paste_last_hotkey.clone();
    if prev == accelerator {
        return Ok(());
    }
    let new = Shortcut::from_str(&accelerator).map_err(|_| format!("invalid hotkey: {accelerator}"))?;
    if let Ok(s) = Shortcut::from_str(&prev) {
        let _ = app.global_shortcut().unregister(s);
    }
    if let Err(e) = app.global_shortcut().register(new) {
        if let Ok(s) = Shortcut::from_str(&prev) {
            let _ = app.global_shortcut().register(s);
        }
        return Err(format!("Could not use '{accelerator}' ({e}) — keeping '{prev}'."));
    }
    state.config.lock().map_err(|e| e.to_string())?.paste_last_hotkey = accelerator;
    Ok(())
}

/// Change the "jump to the next mistake" key. Same rule as push-to-talk: the
/// new key is registered before the old one is dropped, so a refused key
/// leaves the old one working.
#[tauri::command]
fn set_jump_hotkey(app: AppHandle, state: State<AppState>, accelerator: String, enabled: bool) -> Result<(), String> {
    let (prev, was_enabled) = {
        let c = state.config.lock().map_err(|e| e.to_string())?;
        (c.jump_hotkey.clone(), c.jump_enabled)
    };
    let new = Shortcut::from_str(&accelerator)
        .map_err(|_| format!("'{accelerator}' isn't a key combination Silent Voice can use."))?;
    let gs = app.global_shortcut();
    // Switched off: let go of the key entirely, so other apps can use it.
    if !enabled {
        for k in [&prev, &accelerator] {
            if let Ok(s) = Shortcut::from_str(k) {
                if gs.is_registered(s) {
                    let _ = gs.unregister(s);
                }
            }
        }
        let mut c = state.config.lock().map_err(|e| e.to_string())?;
        c.jump_hotkey = accelerator;
        c.jump_enabled = false;
        return Ok(());
    }
    if prev == accelerator && was_enabled && gs.is_registered(new) {
        return Ok(());
    }
    if let Err(e) = gs.register(new) {
        crate::logging::log_error("hotkey", &format!("could not register jump key '{accelerator}': {e}"));
        let keep = if prev == accelerator || !was_enabled { String::new() } else { format!(" Still using {prev}.") };
        return Err(format!("{accelerator} is already used by Windows or another app.{keep}"));
    }
    if prev != accelerator {
        if let Ok(s) = Shortcut::from_str(&prev) {
            let _ = gs.unregister(s);
        }
    }
    let mut c = state.config.lock().map_err(|e| e.to_string())?;
    c.jump_hotkey = accelerator;
    c.jump_enabled = true;
    Ok(())
}

/// Register or unregister the global shortcut that blooms the circular quick
/// wheel directly under the mouse cursor anywhere on screen.
#[tauri::command]
fn set_quick_wheel_hotkey(
    app: AppHandle,
    state: State<AppState>,
    accelerator: String,
    enabled: bool,
    size: f64,
) -> Result<(), String> {
    let (prev, was_enabled) = {
        let mut c = state.config.lock().map_err(|e| e.to_string())?;
        c.quick_wheel_size = size;
        (c.quick_wheel_hotkey.clone(), c.quick_wheel_enabled)
    };
    let new = Shortcut::from_str(&accelerator)
        .map_err(|_| format!("'{accelerator}' isn't a key combination Silent Voice can use."))?;
    let gs = app.global_shortcut();
    if !enabled {
        for k in [&prev, &accelerator] {
            if let Ok(s) = Shortcut::from_str(k) {
                if gs.is_registered(s) {
                    let _ = gs.unregister(s);
                }
            }
        }
        let mut c = state.config.lock().map_err(|e| e.to_string())?;
        c.quick_wheel_hotkey = accelerator;
        c.quick_wheel_enabled = false;
        return Ok(());
    }
    if prev == accelerator && was_enabled && gs.is_registered(new) {
        return Ok(());
    }
    if let Err(e) = gs.register(new) {
        crate::logging::log_error("hotkey", &format!("could not register quick wheel key '{accelerator}': {e}"));
        let keep = if prev == accelerator || !was_enabled {
            String::new()
        } else {
            format!(" Still using {prev}.")
        };
        return Err(format!("{accelerator} is already used by Windows or another app.{keep}"));
    }
    if prev != accelerator {
        if let Ok(s) = Shortcut::from_str(&prev) {
            let _ = gs.unregister(s);
        }
    }
    let mut c = state.config.lock().map_err(|e| e.to_string())?;
    c.quick_wheel_hotkey = accelerator;
    c.quick_wheel_enabled = true;
    Ok(())
}

// ---------------- Read aloud (TTS) ----------------

#[tauri::command]
fn set_tts(app: AppHandle, state: State<AppState>, voice_id: String, hotkey: String, enabled: bool) -> Result<(), String> {
    // Store the voice FIRST, unconditionally — a hotkey problem must never
    // leave the voice unset (that bug made every TTS action report
    // "No voice downloaded" even with voices installed).
    let prev = {
        let mut cfg = state.config.lock().map_err(|e| e.to_string())?;
        cfg.tts_voice_id = voice_id;
        cfg.tts_hotkey.clone()
    };
    let prev_enabled = { let c = state.config.lock().map_err(|e| e.to_string())?; c.tts_enabled };
    let was_registered = prev_enabled;              // prev hotkey was registered iff it was enabled (and valid)
    let want_registered = enabled;
    if prev != hotkey || prev_enabled != enabled {
        // Validate the new hotkey up-front only if we intend to register it.
        let new_shortcut = if want_registered {
            match Shortcut::from_str(&hotkey) {
                Ok(s) => Some(s),
                Err(_) => {
                    let msg = format!("Read-aloud hotkey '{hotkey}' is not valid — keeping '{prev}'.");
                    crate::logging::log_error("tts", &msg);
                    let _ = app.emit("pipeline://error", msg.clone());
                    return Err(msg);
                }
            }
        } else { None };
        // Unregister the previously-registered hotkey.
        if was_registered {
            if let Ok(s) = Shortcut::from_str(&prev) { let _ = app.global_shortcut().unregister(s); }
        }
        // Register the new one if enabled.
        if let Some(s) = new_shortcut {
            if let Err(e) = app.global_shortcut().register(s) {
                // Roll back to the previous registration.
                if was_registered { if let Ok(ps) = Shortcut::from_str(&prev) { let _ = app.global_shortcut().register(ps); } }
                let msg = format!("Could not register read-aloud hotkey '{hotkey}' ({e}) — keeping '{prev}'.");
                crate::logging::log_error("tts", &msg);
                let _ = app.emit("pipeline://error", msg.clone());
                return Err(msg);
            }
        }
        let mut cfg = state.config.lock().map_err(|e| e.to_string())?;
        cfg.tts_hotkey = hotkey;
        cfg.tts_enabled = enabled;
    }
    Ok(())
}

#[tauri::command]
fn tts_read_selection(app: AppHandle) {
    system::tts::read_selection(&app);
}

#[tauri::command]
fn tts_stop(app: AppHandle) {
    system::tts::stop(&app);
}

#[tauri::command]
fn tts_pause(app: AppHandle) {
    system::tts::pause(&app);
}

#[tauri::command]
fn tts_resume(app: AppHandle) {
    system::tts::resume(&app);
}

#[tauri::command]
fn tts_speak_text(app: AppHandle, text: String, voice_id: Option<String>) {
    system::tts::speak_text(&app, text, voice_id);
}

#[tauri::command]
async fn list_downloaded_tts() -> Vec<String> {
    registry::list_downloaded_tts()
}

// ---------------- Proofreading (Harper) ----------------

/// Check text for spelling/grammar issues. Runs on a blocking thread — the
/// curated dictionary load takes a moment on first call. Custom vocabulary
/// words are never flagged (personal dictionary).
#[tauri::command]
async fn proofread_text(state: State<'_, AppState>, text: String) -> Result<Vec<proofread::ProofIssue>, String> {
    let (vocabulary, disabled_rules, gector_sensitivity) = state
        .config
        .lock()
        .map(|c| (c.vocabulary.clone(), c.proofread_disabled_rules.clone(), c.gector_sensitivity.clone()))
        .unwrap_or_default();
    tokio::task::spawn_blocking(move || proofread::check(&text, &vocabulary, &disabled_rules, &gector_sensitivity))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn pause_download(state: State<'_, AppState>, model_id: String) -> Result<(), String> {
    let map = state.download_cancels.lock().map_err(|e| e.to_string())?;
    if let Some(flag) = map.get(&model_id) {
        flag.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    Ok(())
}

#[tauri::command]
fn cancel_download(app: AppHandle, state: State<'_, AppState>, model_id: String) -> Result<(), String> {
    let mut active = false;
    {
        let map = state.download_cancels.lock().map_err(|e| e.to_string())?;
        if let Some(flag) = map.get(&model_id) {
            flag.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            flag.stop.store(true, std::sync::atomic::Ordering::Relaxed);
            active = true;
        }
    }
    if !active {
        downloader::clean_part_and_emit_cancelled(&app, &model_id);
    }
    Ok(())
}

#[tauri::command]
async fn download_tts_model(
    app: AppHandle,
    state: State<'_, AppState>,
    voice_id: String,
    url_onnx: String,
    url_json: String,
) -> Result<bool, String> {
    let (flag, lock_guard) = state.register_download(&voice_id).await?;
    let _guard = DownloadGuard(&state, voice_id.clone(), lock_guard);
    downloader::download_tts_model(app, voice_id, url_onnx, url_json, Some(&flag)).await
}

#[tauri::command]
async fn delete_tts_model(voice_id: String) -> Result<(), String> {
    downloader::delete_tts_model(&voice_id)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn set_active_mode(
    state: State<AppState>,
    mode_id: String,
    mode_source: String,
    mode_prompt: String,
    mode_model: String,
    mode_base_url: String,
    mode_api_key: String,
) -> Result<(), String> {
    let mut cfg = state.config.lock().map_err(|e| e.to_string())?;
    cfg.mode_id = mode_id;
    cfg.mode_source = mode_source;
    cfg.mode_prompt = mode_prompt;
    cfg.mode_model = mode_model;
    cfg.mode_base_url = mode_base_url;
    cfg.mode_api_key = mode_api_key;
    Ok(())
}

/// Generic OpenAI-compatible call — works for LM Studio, llama.cpp server,
/// OpenAI, OpenRouter, Groq, etc. Used for mode tests and "Test connection".
#[tauri::command]
async fn api_generate(
    base_url: String,
    api_key: String,
    model: String,
    system_prompt: String,
    text: String,
) -> Result<String, String> {
    llm::openai::chat(&base_url, &api_key, &model, &system_prompt, &text).await
}

#[tauri::command]
async fn api_list_models(base_url: String, api_key: String) -> Result<Vec<llm::openai::ModelInfo>, String> {
    llm::openai::list_models(&base_url, &api_key).await
}

/// Test a cloud STT provider end-to-end: sends a short silent clip through
/// the real transcribe_audio path (auth + endpoint shape + model name), the
/// same code the hotkey pipeline uses. A clean response (even empty text, for
/// silence) means the connection actually works.
#[tauri::command]
async fn api_test_stt(base_url: String, api_key: String, model: String) -> Result<String, String> {
    if model.trim().is_empty() {
        return Err("No STT model set for this provider — fill in the STT model field.".into());
    }
    let dir = std::env::temp_dir();
    let path = dir.join("silent-voice-stt-test.wav");
    // 0.5s of silence at 16kHz — enough for providers to accept the request
    // and return a (likely empty) transcript.
    capture::write_wav(&path, &vec![0.0f32; 8_000])?;
    let result = llm::openai::transcribe_audio(&base_url, &api_key, &model, &path, "", "").await;
    let _ = std::fs::remove_file(&path);
    result.map(|t| {
        if t.is_empty() {
            "Connected — provider accepted the request (silence transcribed as empty text, as expected).".to_string()
        } else {
            format!("Connected — provider replied: \"{t}\"")
        }
    })
}

// ---------------- Storage location ----------------


// ---------------- Local LLM (bundled llama.cpp) ----------------

#[tauri::command]
async fn list_downloaded_llm() -> Vec<String> {
    registry::list_downloaded_llm()
}

#[tauri::command]
async fn download_llm_model(
    app: AppHandle,
    state: State<'_, AppState>,
    model_id: String,
    url: String,
) -> Result<bool, String> {
    let (flag, lock_guard) = state.register_download(&model_id).await?;
    let _guard = DownloadGuard(&state, model_id.clone(), lock_guard);
    downloader::download_llm_model(app, model_id, url, Some(&flag)).await
}

#[tauri::command]
async fn delete_llm_model(app: AppHandle, model_id: String) -> Result<(), String> {
    let _turn = release_local_model(&app, &model_id).await;
    downloader::delete_llm_model(&model_id)
}

/// Wait for any local-model call to finish, then stop llama-server if it has
/// `model_id` open, so its file can be deleted (review #39). The caller keeps
/// the returned turn until the file is gone: let go earlier, and a waiting
/// call could start the server on the same file again and lock it.
async fn release_local_model(app: &AppHandle, model_id: &str) -> tokio::sync::MutexGuard<'static, ()> {
    let turn = LOCAL_LLM_TURN.lock().await;
    if let Ok(mut server) = app.state::<AppState>().llama.lock() {
        server.release(model_id);
    }
    turn
}

/// Run a downloaded local model through the bundled llama.cpp engine. Used by
/// the mode "Test" button.
#[tauri::command]
async fn local_llm_generate(
    app: AppHandle,
    model_id: String,
    system_prompt: String,
    text: String,
) -> Result<String, String> {
    run_local_llm(&app, &model_id, &system_prompt, &text).await
}

// ---------------- Whisper STT models ----------------

#[tauri::command]
async fn list_downloaded_models() -> Vec<String> {
    registry::list_downloaded()
}

#[tauri::command]
async fn download_model(
    app: AppHandle,
    state: State<'_, AppState>,
    model_id: String,
    url: String,
    file_name: String,
) -> Result<bool, String> {
    let (flag, lock_guard) = state.register_download(&model_id).await?;
    let _guard = DownloadGuard(&state, model_id.clone(), lock_guard);
    downloader::download_model(app, model_id, url, file_name, Some(&flag)).await
}

/// Download a sherpa STT model archive (Moonshine) and extract it. Separate
/// from download_model because it's a multi-file .tar.bz2, not a single .bin.
/// Download a llama-server speech model (Qwen3-ASR): model + audio mmproj GGUF.
#[tauri::command]
async fn download_llama_asr(
    app: AppHandle,
    state: State<'_, AppState>,
    model_id: String,
    model_url: String,
    mmproj_url: String,
) -> Result<bool, String> {
    let (flag, lock_guard) = state.register_download(&model_id).await?;
    let _guard = DownloadGuard(&state, model_id.clone(), lock_guard);
    downloader::download_llama_asr(app, model_id, model_url, mmproj_url, Some(&flag)).await
}

#[tauri::command]
async fn download_stt_archive(
    app: AppHandle,
    state: State<'_, AppState>,
    model_id: String,
    url: String,
) -> Result<bool, String> {
    let (flag, lock_guard) = state.register_download(&model_id).await?;
    let _guard = DownloadGuard(&state, model_id.clone(), lock_guard);
    downloader::download_stt_archive(app, model_id, url, Some(&flag)).await
}

#[tauri::command]
async fn delete_model(app: AppHandle, model_id: String) -> Result<(), String> {
    // Qwen3-ASR runs in llama-server too. Other speech models don't, so they
    // skip the wait for the local-model turn (a model load can take minutes).
    let _turn = if registry::stt_engine(&model_id) == registry::SttEngine::LlamaAsr {
        Some(release_local_model(&app, &model_id).await)
    } else {
        None
    };
    downloader::delete_model(&model_id)
}

// ---------------- Transcribe a file ----------------

#[tauri::command]
fn file_transcribe_start(app: AppHandle, path: Option<String>, resume: Option<i64>) -> Result<transcripts::Transcript, String> {
    transcribe_job::start(&app, path, resume)
}

#[tauri::command]
fn file_transcribe_cancel() {
    transcribe_job::cancel();
}

/// Record the mic (You) and the computer's sound (Others) into a live transcript,
/// or (`record_only`) just the audio, for an AI agent to transcribe over MCP.
#[tauri::command]
async fn meeting_start(
    app: AppHandle,
    cloud: Option<transcribe_job::Cloud>,
    language: Option<String>,
    speakers: Option<bool>,
    record_only: Option<bool>,
) -> Result<transcripts::Transcript, String> {
    meeting_job::start(&app, cloud, language, speakers.unwrap_or(false), record_only.unwrap_or(false))
}

/// The mic and speakers a meeting would record: `[mic, speakers]`.
#[tauri::command]
fn meeting_devices(state: State<AppState>) -> [Option<String>; 2] {
    let mic = state.config.lock().ok().and_then(|c| c.audio_device.clone());
    let (m, s) = audio::live::device_names(mic.as_deref());
    [m, s]
}

/// Why the computer's sound (Others) can't be recorded here, or null when it
/// can: `{kind: "unsupported" | "permission" | "failed", reason?}`.
#[tauri::command]
fn meeting_capture_support() -> Option<serde_json::Value> {
    use audio::system_audio::CaptureError::*;
    audio::system_audio::support().err().map(|e| match e {
        Unsupported(reason) => serde_json::json!({ "kind": "unsupported", "reason": reason }),
        PermissionDenied => serde_json::json!({ "kind": "permission" }),
        Failed(reason) => serde_json::json!({ "kind": "failed", "reason": reason }),
    })
}

/// macOS: open System Settings at Screen & System Audio Recording.
#[tauri::command]
fn meeting_open_capture_settings() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    std::process::Command::new("open")
        .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture")
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Stop recording; the transcript finishes the queued pieces, then reads "done".
#[tauri::command]
async fn meeting_stop(app: AppHandle) -> Result<(), String> {
    meeting_job::stop(&app)
}

/// Transcribe a saved meeting again from its audio.
#[tauri::command]
async fn meeting_retranscribe(app: AppHandle, id: i64, cloud: Option<transcribe_job::Cloud>, language: Option<String>, speakers: Option<bool>) -> Result<transcripts::Transcript, String> {
    meeting_job::retranscribe(&app, id, cloud, language, speakers.unwrap_or(false))
}

/// This app's own exe: what an AI agent runs (with `--mcp`) to reach the
/// local MCP server. Settings shows it in the agents' setup text.
#[tauri::command]
fn mcp_server_path() -> Result<String, String> {
    // An AppImage runs from a temporary mount renamed on every launch; $APPIMAGE is the file the user keeps.
    if let Some(p) = std::env::var_os("APPIMAGE").filter(|p| !p.is_empty()) {
        return Ok(p.to_string_lossy().into_owned());
    }
    std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).map_err(|e| e.to_string())
}

/// Put a meeting back to how it was before an AI agent changed it over MCP.
#[tauri::command]
fn meeting_undo_agent(id: i64) -> Result<transcripts::Transcript, String> {
    transcribe_job::unless_running(id, "Wait for the meeting to finish first.", || transcripts::undo_agent(id))
}

/// Set how many Others were on a meeting (None = let the model guess) and
/// label its lines again with that count. Labels arrive as a transcript update.
#[tauri::command]
fn meeting_set_people(app: AppHandle, id: i64, others: Option<u32>) -> Result<(), String> {
    if !models::registry::diarize_installed() {
        return Err("Download the speaker models first (Notetaker settings).".into());
    }
    transcribe_job::unless_running(id, "Wait for the meeting to finish first.", || {
        let mut t = transcripts::load(id)?;
        t.others = others;
        transcripts::save(&t)
    })?;
    std::thread::spawn(move || meeting_job::tell_speakers_apart(&app, id, None));
    Ok(())
}

/// Ids of the meetings that mention `query`, newest first.
#[tauri::command]
async fn meetings_search(query: String) -> Vec<i64> {
    blocking(move || transcripts::search(&query)).await
}

/// A stretch of one meeting track, or both mixed (no speaker), as WAV bytes (an ArrayBuffer in the page).
#[tauri::command]
async fn meeting_audio_clip(id: i64, speaker: Option<transcripts::Speaker>, start_ms: u64, end_ms: u64) -> Result<tauri::ipc::Response, String> {
    blocking(move || transcripts::audio_clip(id, speaker, start_ms, end_ms).map(tauri::ipc::Response::new)).await
}

#[tauri::command]
async fn transcripts_list() -> Vec<transcripts::Transcript> {
    blocking(transcripts::list).await
}

#[tauri::command]
async fn transcript_get(id: i64) -> Result<transcripts::Transcript, String> {
    blocking(move || transcripts::load(id)).await
}

#[tauri::command]
fn transcript_delete(id: i64) -> Result<(), String> {
    transcribe_job::unless_running(id, "Cancel the transcription before deleting it.", || transcripts::delete(id))
}

/// Writes the meeting's Overview with the provider the page picked: source
/// "local" = the bundled llama-server, "api" = an OpenAI-compatible provider.
#[tauri::command]
async fn meeting_summarize(
    app: AppHandle,
    id: i64,
    source: String,
    model: String,
    base_url: String,
    api_key: String,
) -> Result<transcripts::Transcript, String> {
    const BUSY: &str = "Wait for the meeting to finish before summarizing it.";
    let local = match source.as_str() {
        "local" => true,
        "api" => false,
        _ => return Err(format!("Unknown model source '{source}'.")),
    };
    if model.trim().is_empty() || (!local && base_url.trim().is_empty()) {
        return Err("Pick a model to summarize with.".into());
    }
    let _busy = meeting_summary::claim(id)?;
    let t = transcribe_job::unless_running(id, BUSY, || transcripts::load(id))?;
    let budget = if local { meeting_summary::LOCAL_TOKENS } else { meeting_summary::CLOUD_TOKENS };
    let base_url = if local { llm::llama::base_url() } else { base_url };
    let summary = meeting_summary::summarize(&t, budget, |prompt, text| {
        let (app, model, base_url, api_key) = (app.clone(), model.clone(), base_url.clone(), api_key.clone());
        async move {
            if !local {
                return llm::openai::chat_long(&base_url, &api_key, &model, prompt, &text).await;
            }
            // A dictation with another local model restarts llama-server under this
            // long call: load ours back (after that dictation is done) and redo the part.
            let mut tries = 0;
            loop {
                {
                    let _turn = LOCAL_LLM_TURN.lock().await;
                    ensure_local_llm(&app, &model).await?;
                }
                match llm::openai::chat_long(&base_url, &api_key, &model, prompt, &text).await {
                    Err(_) if tries < 3 && !app.state::<AppState>().llama.lock().map_err(|e| e.to_string())?.is_running_model(&model) => tries += 1,
                    r => return r,
                }
            }
        }
    })
    .await
    .inspect_err(|e| crate::logging::log_error("summary", e))?;
    // Reload under the job lock, like rename and delete: the user may have
    // renamed it while the model wrote, and a deleted meeting stays deleted.
    transcribe_job::unless_running(id, BUSY, || {
        let mut t = transcripts::load(id)?;
        t.summary = Some(summary);
        t.summary_agent = None;
        transcripts::save(&t)?;
        Ok(t)
    })
}

#[tauri::command]
fn transcript_rename(id: i64, name: String) -> Result<(), String> {
    transcribe_job::unless_running(id, "Wait for the transcription to finish before renaming it.", || {
        let mut t = transcripts::load(id)?;
        t.name = name.trim().chars().take(200).collect();
        transcripts::save(&t)
    })
}

/// Show the Save dialog here, not in the page, so the page can never pick
/// where a file is written. Returns the saved path, or None when cancelled.
#[tauri::command]
async fn transcript_export(app: AppHandle, id: i64) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    let t = transcripts::load(id)?;
    let base = std::path::Path::new(&t.name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let Some(picked) = app
        .dialog()
        .file()
        .set_file_name(format!("{}.txt", if base.is_empty() { "transcript" } else { &base }))
        .add_filter("Plain text", &["txt"])
        .add_filter("Markdown with timestamps", &["md"])
        .add_filter("Subtitles", &["srt"])
        .blocking_save_file()
    else {
        return Ok(None);
    };
    let path = picked.into_path().map_err(|e| e.to_string())?;
    let format = transcripts::Format::from_path(&path).ok_or("Save as .txt, .md or .srt.")?;
    std::fs::write(&path, transcripts::render(&t, format)).map_err(|e| e.to_string())?;
    Ok(Some(path.to_string_lossy().into_owned()))
}

// ---------------- History (local JSON file) ----------------

#[tauri::command]
async fn load_history() -> Vec<HistoryEntry> {
    history::load()
}

#[tauri::command]
async fn save_history(entries: Vec<HistoryEntry>) -> Result<(), String> {
    history::save(entries)
}

#[tauri::command]
async fn clear_history() -> Result<(), String> {
    history::clear()
}

#[derive(serde::Serialize)]
struct RetranscribeResult {
    text: String,
    model_id: String,
}

/// Re-run transcription on a saved history clip using the CURRENTLY active STT
/// model + settings, then apply the same deterministic text cleanup a fresh
/// dictation gets (repeat-collapse, replacements, number formatting). Lets the
/// user re-transcribe an old clip with a model they've since switched to.
#[tauri::command]
async fn retranscribe_clip(
    app: AppHandle,
    state: State<'_, AppState>,
    file_name: String,
) -> Result<RetranscribeResult, String> {
    if file_name.contains('/') || file_name.contains('\\') || file_name.contains("..") {
        return Err("invalid clip name".into());
    }
    let wav = registry::audio_clips_dir().join(&file_name);
    if !wav.exists() {
        return Err("this recording's audio was not saved, so it can't be re-transcribed".into());
    }

    let (
        model_id,
        language,
        vocabulary,
        use_vocabulary,
        use_gpu,
        high_performance,
        performance_threads,
        stt_source,
        stt_base_url,
        stt_api_key,
        stt_cloud_model,
        replacements,
    ) = {
        let cfg = state.config.lock().map_err(|e| e.to_string())?;
        (
            cfg.model_id.clone(),
            cfg.language.clone(),
            cfg.vocabulary.clone(),
            cfg.use_vocabulary,
            cfg.use_gpu,
            cfg.high_performance,
            cfg.performance_threads,
            cfg.stt_source.clone(),
            cfg.stt_base_url.clone(),
            cfg.stt_api_key.clone(),
            cfg.stt_cloud_model.clone(),
            cfg.replacements.clone(),
        )
    };
    if model_id.is_empty() {
        return Err("no speech model is selected — pick one in the Model Store first".into());
    }

    let threads = hotkey::resolve_thread_count(high_performance, performance_threads);
    let raw = transcription::whisper::transcribe_dispatch(
        &app,
        &wav,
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
    )
    .await?;

    let text = system::textfmt::strip_fillers(&raw);
    let text = system::textfmt::collapse_repeated_words(&text);
    let text = system::textfmt::spoken_symbols(&text);
    let text = if use_vocabulary { system::soundalike::fix(&text, &vocabulary) } else { text };
    let text = hotkey::apply_replacements(&text, &replacements);
    let text = system::textfmt::format_numbers(&text);
    Ok(RetranscribeResult { text, model_id })
}

/// Returns the clip as a RAW binary IPC response, not a serialised Vec<u8>.
/// A plain Vec<u8> crosses the bridge as a JSON array of numbers, which the
/// frontend cannot hand to Blob() — it stringifies to "82,73,70,70,..." and
/// produces an undecodable text blob. It is also several times larger on the
/// wire than the audio it carries.
#[tauri::command]
async fn read_audio_clip(file_name: String) -> Result<tauri::ipc::Response, String> {
    if file_name.contains('/') || file_name.contains('\\') || file_name.contains("..") {
        return Err("Invalid file name".into());
    }
    let path = registry::audio_clips_dir().join(&file_name);
    let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
async fn copy_audio_file(file_name: String) -> Result<(), String> {
    if file_name.contains('/') || file_name.contains('\\') || file_name.contains("..") {
        return Err("Invalid file name".into());
    }
    let path = registry::audio_clips_dir().join(&file_name);
    system::clipboard_file::copy_audio_file(&path)
}

#[tauri::command]
async fn prune_audio_clips(keep: usize) -> Result<(), String> {
    history::prune_clips(keep);
    Ok(())
}

// ---------------- Manual recording (UI buttons) ----------------

#[tauri::command]
fn start_recording(state: State<AppState>, device: Option<String>) -> Result<(), String> {
    let mut slot = state.recorder.lock().map_err(|e| e.to_string())?;
    if slot.is_some() {
        return Err("already recording".into());
    }
    *slot = Some(Recorder::start(device)?);
    Ok(())
}

/// Throw away a recording started with `start_recording` (onboarding's mic
/// test when the user skips setup). Same path as Esc during a dictation.
#[tauri::command]
fn cancel_recording(app: AppHandle) {
    crate::system::hotkey::cancel_capture(&app);
}

#[tauri::command]
async fn stop_and_transcribe(
    app: AppHandle,
    state: State<'_, AppState>,
    model_id: String,
    language: String,
) -> Result<String, String> {
    state.segmenter.reset();
    let recorder = {
        let mut slot = state.recorder.lock().map_err(|e| e.to_string())?;
        slot.take().ok_or("not recording")?
    };
    let samples = recorder.stop();
    if samples.is_empty() {
        return Err("no audio captured".into());
    }
    registry::ensure_dirs().map_err(|e| e.to_string())?;
    let wav_path = registry::audio_dir().join("last.wav");
    capture::write_wav(&wav_path, &samples)?;
    let (vocabulary, use_vocabulary, stt_source, stt_base_url, stt_api_key, stt_cloud_model, use_gpu, threads) = {
        let cfg = state.config.lock().map_err(|e| e.to_string())?;
        let threads = hotkey::resolve_thread_count(cfg.high_performance, cfg.performance_threads);
        (
            cfg.vocabulary.clone(),
            cfg.use_vocabulary,
            cfg.stt_source.clone(),
            cfg.stt_base_url.clone(),
            cfg.stt_api_key.clone(),
            cfg.stt_cloud_model.clone(),
            cfg.use_gpu,
            threads,
        )
    };
    transcription::whisper::transcribe_dispatch(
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
    )
    .await
}

// The webview's navigator.clipboard.writeText() needs a clipboard permission
// WebView2 has no prompt UI for in a desktop app, so it can silently fail.
// Going through arboard (already a dependency for paste) writes to the OS
// clipboard directly and always works.
#[tauri::command]
fn copy_to_clipboard(text: String) -> Result<(), String> {
    arboard::Clipboard::new()
        .and_then(|mut c| c.set_text(text))
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    app.exit(0);
}

#[tauri::command]
fn hide_overlay(app: AppHandle) {
    system::overlay::hide_overlay(&app);
}

#[tauri::command]
fn notice_current() -> Option<system::notice::Notice> {
    system::notice::current()
}

#[tauri::command]
fn notice_hide(app: AppHandle) {
    system::notice::hide(&app);
}

/// The notice's "Select microphone" / "Open settings" button.
#[tauri::command]
fn notice_open_settings(app: AppHandle) {
    system::notice::hide(&app);
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
        let _ = win.emit("nav://to", "/settings");
    }
}

#[tauri::command]
fn show_overlay(app: AppHandle) {
    system::overlay::show_overlay(&app);
}

#[tauri::command]
fn set_overlay_size(app: AppHandle, width: f64, height: f64) {
    system::overlay::animate_resize(&app, width, height);
}

#[tauri::command]
fn open_quickwheel(app: AppHandle, size: f64) {
    system::quickwheel::open(&app, size);
}

#[tauri::command]
fn close_quickwheel(app: AppHandle, restore_focus: Option<bool>) {
    system::quickwheel::close(&app, restore_focus.unwrap_or(true));
}

#[tauri::command]
fn resize_quickwheel(app: AppHandle, size: f64) {
    system::quickwheel::set_size(&app, size);
}

#[tauri::command]
fn open_dashboard_route(app: AppHandle, route: String) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
        let _ = win.emit("nav://to", route);
    }
}

/// Tell WebView2 to shed renderer memory while the dashboard is hidden in the
/// tray, and go back to normal when it's shown (perf roadmap item 10).
fn set_webview_memory_low(app: &AppHandle, low: bool) {
    #[cfg(windows)]
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.with_webview(move |webview| unsafe {
            use webview2_com::Microsoft::Web::WebView2::Win32::{
                ICoreWebView2_19, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
            };
            use windows_core_061::Interface;
            if let Ok(core) = webview.controller().CoreWebView2() {
                if let Ok(wv19) = core.cast::<ICoreWebView2_19>() {
                    let level = if low {
                        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
                    } else {
                        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
                    };
                    let _ = wv19.SetMemoryUsageTargetLevel(level);
                }
            }
        });
    }
    #[cfg(not(windows))]
    let _ = (app, low);
}

#[tauri::command]
async fn download_coedit_model(app: AppHandle, state: State<'_, AppState>) -> Result<bool, String> {
    let model_id = "coedit".to_string();
    let (flag, lock_guard) = state.register_download(&model_id).await?;
    let _guard = DownloadGuard(&state, model_id, lock_guard);
    models::downloader::download_coedit_model(app, Some(&flag)).await
}
#[tauri::command]
fn coedit_installed() -> bool { models::registry::coedit_installed() }
#[tauri::command]
async fn delete_coedit_model() -> Result<(), String> { models::downloader::delete_coedit_model() }

#[tauri::command]
async fn download_gector_model(app: AppHandle, state: State<'_, AppState>, variant: String) -> Result<bool, String> {
    let model_id = "gector".to_string();
    let (flag, lock_guard) = state.register_download(&model_id).await?;
    let _guard = DownloadGuard(&state, model_id, lock_guard);
    models::downloader::download_gector_model(app, variant, Some(&flag)).await
}
#[tauri::command]
fn gector_installed() -> bool { models::registry::gector_installed() }
#[tauri::command]
async fn delete_gector_model() -> Result<(), String> { models::downloader::delete_gector_model() }

#[tauri::command]
async fn download_vad_model(app: AppHandle, state: State<'_, AppState>) -> Result<bool, String> {
    let model_id = "vad".to_string();
    let (flag, lock_guard) = state.register_download(&model_id).await?;
    let _guard = DownloadGuard(&state, model_id, lock_guard);
    models::downloader::download_vad_model(app, Some(&flag)).await
}
#[tauri::command]
fn vad_installed() -> bool { models::registry::vad_installed() }
#[tauri::command]
async fn delete_vad_model() -> Result<(), String> { models::downloader::delete_vad_model() }

#[tauri::command]
async fn download_diarize_model(app: AppHandle, state: State<'_, AppState>) -> Result<bool, String> {
    let model_id = "speakers".to_string();
    let (flag, lock_guard) = state.register_download(&model_id).await?;
    let _guard = DownloadGuard(&state, model_id, lock_guard);
    models::downloader::download_diarize_model(app, Some(&flag)).await
}
#[tauri::command]
fn diarize_installed() -> bool { models::registry::diarize_installed() }
#[tauri::command]
async fn delete_diarize_model() -> Result<(), String> { models::downloader::delete_diarize_model() }


fn capture_selftest(secs: u64) -> String {
    // Straight to open, not support(): CI should exercise the real start path
    // (on macOS that asks for the permission; a runner says no at once).
    let got = std::sync::Arc::new(std::sync::Mutex::new(Vec::<f32>::new()));
    let g = got.clone();
    let live = match audio::live::Live::start(audio::live::Source::Speakers, move |c| g.lock().unwrap().extend(c), |_| {}) {
        Ok(l) => l,
        Err(e) => return format!("capture: {e}"),
    };
    std::thread::sleep(std::time::Duration::from_secs(secs));
    let stopped = live.stop();
    let s = got.lock().unwrap();
    let peak = s.iter().fold(0f32, |m, x| m.max(x.abs()));
    let rms = (s.iter().map(|x| x * x).sum::<f32>() / s.len().max(1) as f32).sqrt();
    format!(
        "capture: captured {:.1} s, peak {peak:.4}, rms {rms:.4}{}",
        s.len() as f32 / audio::capture::WHISPER_SAMPLE_RATE as f32,
        stopped.err().map(|e| format!(", then failed: {e}")).unwrap_or_default()
    )
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
/// Sizes the main window to the screen it opens on. The fixed 980x700 in
/// tauri.conf.json ran past the taskbar on small laptop screens (1280x720 at
/// 150% scaling), and looked small on big ones.
fn fit_to_screen(win: &tauri::WebviewWindow) {
    let Ok(Some(monitor)) = win.current_monitor() else { return };
    let area = monitor.work_area().size.to_logical::<f64>(monitor.scale_factor());
    let (w, h) = window_size(area.width, area.height);
    let _ = win.set_size(tauri::LogicalSize::new(w, h));
}

/// Up to 1100x740, leaving a margin of the work area free; never under the
/// window's minimum (820x520) unless the screen itself is smaller.
fn window_size(area_w: f64, area_h: f64) -> (f64, f64) {
    let w = (area_w * 0.88).clamp(820.0, 1100.0).min(area_w);
    let h = (area_h * 0.9).clamp(520.0, 740.0).min(area_h);
    (w, h)
}

pub fn run() {
    // Stop WebView2 from suspending/blanking occluded background windows — this
    // is what made the always-on-top overlay vanish after a while.
    std::env::set_var(
        "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
        "--disable-features=CalculateNativeWinOcclusion",
    );

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            // `silent-voice --start/--stop/--toggle/--read-aloud` from a
            // compositor keybind (Wayland gives apps no global hotkeys).
            // Handled by the running instance; no window pops up.
            if let Some(flag) = args.iter().find(|a| matches!(a.as_str(), "--start" | "--stop" | "--toggle")) {
                system::hotkey::cli_record(app, flag);
                return;
            }
            if args.iter().any(|a| a == "--read-aloud") {
                system::tts::read_selection(app);
                return;
            }
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.show();
                let _ = win.unminimize();
                let _ = win.set_focus();
            }
        }))
        .plugin(tauri_plugin_shell::init())

        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_store::Builder::new().build())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    // The Shortcuts page is picking a key: report ours to it
                    // instead of acting (and ignore that key's release).
                    if picker_took(app, shortcut, event.state()) {
                        return;
                    }
                    // Route between the dictation hotkey and the read-aloud
                    // (TTS) hotkey — both are registered globally.
                    let tts_hotkey = app
                        .try_state::<AppState>()
                        .and_then(|s| s.config.lock().ok().map(|c| c.tts_hotkey.clone()))
                        .unwrap_or_default();
                    let is_tts = Shortcut::from_str(&tts_hotkey)
                        .map(|s| s == *shortcut)
                        .unwrap_or(false);
                    let paste_last = app
                        .try_state::<AppState>()
                        .and_then(|s| s.config.lock().ok().map(|c| c.paste_last_hotkey.clone()))
                        .unwrap_or_default();
                    let jump = app
                        .try_state::<AppState>()
                        .and_then(|s| s.config.lock().ok().map(|c| c.jump_hotkey.clone()))
                        .unwrap_or_default();
                    let (qw_hotkey, qw_enabled, qw_size) = app
                        .try_state::<AppState>()
                        .and_then(|s| {
                            s.config.lock().ok().map(|c| {
                                (c.quick_wheel_hotkey.clone(), c.quick_wheel_enabled, c.quick_wheel_size)
                            })
                        })
                        .unwrap_or_else(|| ("Alt+Shift+Q".into(), true, 420.0));
                    if Shortcut::from_str(&paste_last).map_or(false, |s| s == *shortcut) {
                        if let ShortcutState::Pressed = event.state() {
                            hotkey::paste_last();
                        }
                    } else if qw_enabled
                        && Shortcut::from_str(&qw_hotkey).map_or(false, |s| s == *shortcut)
                    {
                        if let ShortcutState::Pressed = event.state() {
                            system::quickwheel::toggle_at_cursor(app, qw_size);
                        }
                    } else if Shortcut::from_str(&jump).map_or(false, |s| s == *shortcut) {
                        #[cfg(windows)]
                        if let ShortcutState::Pressed = event.state() {
                            system::squiggle::request_jump();
                        }
                    } else if hotkey::is_cancel_key(app, shortcut) {
                        if let ShortcutState::Pressed = event.state() {
                            hotkey::cancel_capture(app);
                        }
                    } else if is_tts {
                        if let ShortcutState::Pressed = event.state() {
                            system::tts::read_selection(app);
                        }
                    } else {
                        match event.state() {
                            ShortcutState::Pressed => hotkey::on_pressed(app),
                            ShortcutState::Released => hotkey::on_released(app, shortcut),
                        }
                    }
                })
                .build(),
        )
        .manage(AppState::default())
        // Closing the dashboard hides it to the tray instead of destroying the
        // window — otherwise "Open Dashboard" (tray) has nothing left to show
        // and the app can never surface its UI again without a restart.
        .on_window_event(|window, event| {
            if window.label() == "main" {
                match event {
                    tauri::WindowEvent::CloseRequested { api, .. } => {
                        api.prevent_close();
                        let _ = window.hide();
                        set_webview_memory_low(window.app_handle(), true);
                    }
                    // Any focus regain means the window is visible again.
                    tauri::WindowEvent::Focused(true) => {
                        set_webview_memory_low(window.app_handle(), false);
                    }
                    _ => {}
                }
            }
        })
        .setup(|app| {
            logging::log_info("app", &format!("Silent Voice starting (v{})", env!("CARGO_PKG_VERSION")));
            let _ = registry::ensure_dirs();
            // The pre-release speaker model (titanet, 40 MB), replaced by CAM++ `voice.onnx`.
            let _ = std::fs::remove_file(registry::diarize_dir().join("embedding.onnx"));
            // Neither needs a window, so they run before anything that could
            // block on the desktop (tray, overlay).
            // Load sherpa-onnx now, off the UI thread, so its version check
            // logs once at startup instead of at the first TTS/STT use.
            std::thread::spawn(|| { let _ = system::sherpa::lib(); });
            // Others-capture check, release builds too (CI on macOS/Linux):
            // record the computer's sound for this many seconds, log one line,
            // save nothing.
            if let Some(secs) = std::env::var("SV_SELFTEST_CAPTURE").ok().and_then(|v| v.parse::<u64>().ok()) {
                std::thread::spawn(move || logging::log_info("selftest", &capture_selftest(secs)));
            }
            // A transcript still "running" means the app closed mid-way.
            transcripts::mark_interrupted();
            tray::build_tray(app.handle())?;
            overlay::create_overlay(app.handle())?;
            logging::log_info("app", "tray and overlay ready");
            // Pre-warm the hidden circular quickwheel AFTER startup finishes on
            // Windows so it never blocks boot or Linux Xvfb CI smoke checks
            // (macOS/Linux create it lazily on first click).
            #[cfg(windows)]
            {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
                    let h2 = handle.clone();
                    let _ = handle.run_on_main_thread(move || {
                        let _ = system::quickwheel::create_quickwheel(&h2);
                    });
                });
            }

            // Transcribe-a-file check on a real file, no UI needed: waits for the
            // dashboard to push the user's settings (model, language) first.
            if let Some(file) = std::env::var_os("SV_SELFTEST_TRANSCRIBE") {
                let app = app.handle().clone();
                std::thread::spawn(move || {
                    while !app.state::<AppState>().config_pushed.load(std::sync::atomic::Ordering::Relaxed) {
                        std::thread::sleep(std::time::Duration::from_millis(500));
                    }
                    let r = transcribe_job::start(&app, Some(file.to_string_lossy().into_owned()), None);
                    logging::log_info("selftest", &format!("transcribe started: {:?}", r.map(|t| (t.id, t.model_id))));
                    if let Some(w) = app.get_webview_window("main") {
                        let _ = w.show();
                    }
                    let _ = app.emit("nav://to", "/transcribe");
                });
            }
            // Meeting-recorder check: record for this many seconds, then stop.
            // Dev builds only: it records with no consent note.
            #[cfg(debug_assertions)]
            if let Some(secs) = std::env::var("SV_SELFTEST_MEETING").ok().and_then(|v| v.parse::<u64>().ok()) {
                let app = app.handle().clone();
                std::thread::spawn(move || {
                    // Wait for the dashboard to send the user's settings (model, mic).
                    while !app.state::<AppState>().config_pushed.load(std::sync::atomic::Ordering::Relaxed) {
                        std::thread::sleep(std::time::Duration::from_millis(500));
                    }
                    std::thread::sleep(std::time::Duration::from_secs(5));
                    let r = meeting_job::start(&app, None, None, false, false);
                    logging::log_info("selftest", &format!("meeting started: {:?}", r.map(|t| t.id)));
                    if let Some(w) = app.get_webview_window("main") {
                        let _ = w.show();
                    }
                    let _ = app.emit("nav://to", "/notetaker");
                    std::thread::sleep(std::time::Duration::from_secs(secs));
                    logging::log_info("selftest", &format!("meeting stop: {:?}", meeting_job::stop(&app)));
                });
            }
            // CI smoke test (scripts/smoke-test.sh): paste once from a tokio
            // worker, the same thread a real dictation pastes from. macOS kills
            // the app if the paste touches main-thread-only APIs from there.
            // The value is a delay in seconds, so the test can focus a text
            // editor first and then check the text really landed there.
            if let Some(v) = std::env::var_os("SV_SELFTEST_PASTE") {
                let delay = v.to_str().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_secs(delay)).await;
                    logging::log_info(
                        "selftest",
                        &format!(
                            "before paste: accessibility trusted={}, frontmost={:?}",
                            system::accessibility::is_trusted(),
                            system::foreground::foreground_app()
                        ),
                    );
                    let r = system::paste::paste_at_cursor("silent voice selftest");
                    logging::log_info("selftest", &format!("paste from worker thread: {r:?}"));
                });
            }

            // Force the main window to be visible, centered, and focused.
            if let Some(win) = app.get_webview_window("main") {
                fit_to_screen(&win);
                let _ = win.center();
                let _ = win.show();
                let _ = win.set_focus();
            }

            // Register the default push-to-talk + read-aloud hotkeys.
            let defaults = RuntimeConfig::default();
            if let Ok(shortcut) = Shortcut::from_str(&defaults.hotkey) {
                let _ = app.global_shortcut().register(shortcut);
            }
            // Skipped quietly if another app already owns Alt+Shift+Z.
            if let Ok(s) = Shortcut::from_str(&defaults.paste_last_hotkey) {
                let _ = app.global_shortcut().register(s);
            }
            // The underline jump key is registered by the page's settings sync,
            // and only while inline proofreading is on (review #32).
            if defaults.tts_enabled {
                if let Ok(shortcut) = Shortcut::from_str(&defaults.tts_hotkey) {
                    let _ = app.global_shortcut().register(shortcut);
                }
            }

            // Inline proofreading watcher (squiggles in any app's text field).
            #[cfg(windows)]
            system::inline_check::start(app.handle().clone());
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            system::inline_unix::start(app.handle().clone());

            system::job::reap_orphans();

            // Keep-alive: periodically re-assert the overlay as visible +
            // topmost so it never silently disappears (unless the user hid it).
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                    overlay::ensure_visible(&handle);
                }
            });

            // Idle-unload sweep (perf roadmap item 7, GECToR half only):
            // whisper-server is intentionally NOT auto-stopped here — killing
            // it means the next dictation pays a multi-second model reload
            // mid-recording, which clips the start of what gets said. GECToR
            // reloads in well under a second (no audio involved), so it's
            // safe to free after 10 min idle.
            tauri::async_runtime::spawn(async move {
                let idle = std::time::Duration::from_secs(600);
                loop {
                    tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                    gector::unload_if_idle(idle);
                    coedit::unload_if_idle(std::time::Duration::from_secs(180));
                }
            });

            let handle_stt = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                // Give the frontend up to 30s to push the real settings, then
                // warm whatever model it named. Falls through on timeout so a
                // frontend that never reports still gets the default warmed.
                for _ in 0..120 {
                    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                    if handle_stt
                        .state::<AppState>()
                        .config_pushed
                        .load(std::sync::atomic::Ordering::Relaxed)
                    {
                        break;
                    }
                }
                let pushed = || handle_stt.state::<AppState>().config_pushed.load(std::sync::atomic::Ordering::Relaxed);
                if !pushed() {
                    // No settings yet: warming the built-in default (base.en, often
                    // never downloaded) helps nobody. Hand the preload to the first
                    // settings push, and re-check in case it landed just now.
                    STARTUP_GAVE_UP.store(true, std::sync::atomic::Ordering::Relaxed);
                    crate::logging::log_info("stt", "startup preload: no settings after 30 s; the first settings push will preload");
                }
                if pushed() {
                    let _ = transcription::whisper::preload(&handle_stt).await;
                }
                loop {
                    tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                    let state = handle_stt.state::<AppState>();
                    let minutes = match state.config.lock() {
                        Ok(c) => c.model_unload_minutes,
                        Err(_) => continue,
                    };
                    let recording = match state.recorder.lock() {
                        Ok(r) => r.is_some(),
                        Err(_) => continue,
                    };
                    let idle_secs = match state.last_stt_use.lock() {
                        Ok(l) => l.map(|t| t.elapsed().as_secs()),
                        Err(_) => continue,
                    };
                    if !should_unload(idle_secs, minutes, recording) {
                        // Keep the resident sherpa engine hot. The engine object
                        // stays in RAM, but Windows trims an idle process's working
                        // set and pages the model weights out, so the first decode
                        // after a long idle pays a 5-6x cold penalty. A tiny silent
                        // decode each tick keeps its pages and ORT session warm.
                        // Bypasses last_stt_use (no stamp) so finite unload still fires.
                        if !recording {
                            let engine = state
                                .sherpa_stt
                                .lock()
                                .ok()
                                .and_then(|s| s.as_ref().map(|(_, e)| e.clone()));
                            if let Some(engine) = engine {
                                warm_if_free(&state.stt_gate, move || {
                                    let _ = engine.transcribe(&[0.0f32; 1600]);
                                })
                                .await;
                            }
                        }
                        continue;
                    }
                    // Cleared so the next tick can't fire again before a dictation
                    // reloads the model and stamps a fresh timestamp.
                    if let Ok(mut last_use) = state.last_stt_use.lock() {
                        *last_use = None;
                    }
                    if let Ok(mut server) = state.whisper_server.lock() {
                        server.stop();
                    }
                    if let Ok(mut sherpa) = state.sherpa_stt.lock() {
                        *sherpa = None;
                    }
                    crate::logging::log_info("stt", "idle timeout reached, unloaded STT model");
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            file_transcribe_start,
            file_transcribe_cancel,
            meeting_start,
            meeting_undo_agent,
            mcp_server_path,
            meeting_stop,
            meeting_retranscribe,
            meeting_set_people,
            meetings_search,
            meeting_audio_clip,
            meeting_devices,
            meeting_capture_support,
            meeting_open_capture_settings,
            transcripts_list,
            transcript_get,
            transcript_delete,
            transcript_rename,
            meeting_summarize,
            transcript_export,
            package_managed,
            get_hardware_info,
            recommend_device_defaults,
            copy_diagnostics,
            export_logs,
            open_logs_folder,
            open_url,
            list_input_devices,
            start_mic_probe,
            stop_mic_probe,
            update_runtime_config,
            set_text_replacements,
            set_behavior,
            set_popup_theme,

            set_popup_surface,
            set_app_profiles,
            set_autostart,
            get_autostart,
            accessibility_granted,
            open_accessibility_settings,
            inline_fix,
            set_hotkey,
            set_paste_last_hotkey,
            set_jump_hotkey,
            set_quick_wheel_hotkey,
            preview_dictation_sound,
            set_tts,
            tts_read_selection,
            tts_stop,
            tts_pause,
            tts_resume,
            tts_speak_text,
            list_downloaded_tts,
            proofread_text,
            download_tts_model,
            delete_tts_model,
            pause_download,
            cancel_download,
            set_active_mode,
            api_generate,
            api_list_models,
            api_test_stt,

            list_downloaded_llm,
            download_llm_model,
            delete_llm_model,
            local_llm_generate,
            list_downloaded_models,
            download_model,
            download_llama_asr,
            download_stt_archive,
            delete_model,
            retranscribe_clip,
            load_history,
            save_history,
            clear_history,
            read_audio_clip,
            copy_audio_file,
            prune_audio_clips,
            start_recording,
            cancel_recording,
            start_key_capture,
            stop_key_capture,
            log_ui,
            stop_and_transcribe,
            copy_to_clipboard,
            quit_app,
            hide_overlay,
            notice_current,
            notice_hide,
            notice_open_settings,
            show_overlay,
            set_overlay_size,
            open_quickwheel,
            close_quickwheel,
            resize_quickwheel,
            open_dashboard_route,
            hf::hf_search_models,
            hf::hf_model_details,
            hf::hf_piper_voices,
            download_coedit_model,
            coedit_installed,
            delete_coedit_model,
            download_gector_model,
            gector_installed,
            delete_gector_model,
            download_vad_model,
            vad_installed,
            download_diarize_model,
            diarize_installed,
            delete_diarize_model,
            delete_vad_model,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Silent Voice")
        .run(|app_handle, event| {
            // Make sure the bundled llama-server is stopped when the app exits.
            if let tauri::RunEvent::Exit = event {
                if let Some(state) = app_handle.try_state::<AppState>() {
                    if let Ok(mut server) = state.llama.lock() {
                        server.stop();
                    }
                    if let Ok(mut server) = state.whisper_server.lock() {
                        server.stop();
                    }
                }
                #[cfg(windows)]
                system::inline_check::reset_screen_reader();
            }
        });
}

/// Commands that read every transcript, decode audio, or scan the hardware.
/// A plain sync command runs on the main thread and freezes every window
/// while it works (review #42), so each is async and runs through `blocking`.
#[cfg(test)]
const SLOW_COMMANDS: [&str; 6] = ["inline_fix", "copy_diagnostics", "meetings_search", "meeting_audio_clip", "transcripts_list", "transcript_get"];

#[cfg(test)]
mod slow_command_tests {
    #[test]
    fn slow_commands_stay_off_the_main_thread() {
        let src = include_str!("lib.rs").replace("\r\n", "\n");
        for name in super::SLOW_COMMANDS {
            let at = src.find(&format!("fn {name}(")).unwrap_or_else(|| panic!("{name} not found"));
            // Just this function: up to its closing brace at the start of a line.
            let body = &src[at..at + src[at..].find("\n}\n").unwrap_or(src.len() - at)];
            let ok = src[..at].ends_with("async ") && body.contains("blocking(");
            assert!(ok, "{name} must be an async fn that runs its work through blocking()");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{preload_on_push, should_unload, warm_if_free};

    // Review #51: settings that arrived after the 30 s startup wait were never
    // preloaded (startup had warmed the never-downloaded default instead).
    #[test]
    fn late_settings_still_get_preloaded() {
        assert!(preload_on_push(true, true, false), "first push after startup gave up");
        assert!(!preload_on_push(true, false, true), "first push while startup still waits: startup warms it");
        assert!(preload_on_push(false, false, true), "a later change rebuilds the model");
        assert!(!preload_on_push(false, true, false), "a later push with no model change does nothing");
    }

    #[test]
    fn window_fits_small_screens_and_caps_on_big_ones() {
        // 1280x720 at 150%, minus a 48 px taskbar.
        let size = |w, h| {
            let (w, h) = super::window_size(w, h);
            (w.round(), h.round())
        };
        assert_eq!(size(1280.0, 672.0), (1100.0, 605.0));
        assert_eq!(size(2560.0, 1400.0), (1100.0, 740.0));
        // A screen smaller than the minimum gets the whole work area.
        assert_eq!(size(800.0, 500.0), (800.0, 500.0));
    }

    /// Real speakers: the self-test line reports sound while a tone plays and
    /// near-silence after. `cargo test --lib capture_selftest -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn capture_selftest_hears_a_tone_and_silence() {
        let player = std::thread::spawn(|| {
            let (_out, handle) = rodio::OutputStream::try_default().unwrap();
            let sink = rodio::Sink::try_new(&handle).unwrap();
            sink.append(rodio::source::Source::amplify(
                rodio::source::Source::take_duration(rodio::source::SineWave::new(440.0), std::time::Duration::from_secs(3)),
                0.3,
            ));
            sink.sleep_until_end();
        });
        let loud = super::capture_selftest(2);
        player.join().unwrap();
        let quiet = super::capture_selftest(2);
        println!("{loud}\n{quiet}");
        let rms = |l: &str| l.split("rms ").nth(1).unwrap().split(',').next().unwrap().parse::<f32>().unwrap();
        assert!(rms(&loud) > 0.05, "{loud}");
        assert!(rms(&quiet) < 0.01, "{quiet}");
    }

    #[test]
    fn never_setting_and_active_dictation_keep_the_model() {
        // 0 = "Never", regardless of how long it has been idle.
        assert!(!should_unload(Some(86_400), 0, false));
        // Recording in progress outranks an expired timer.
        assert!(!should_unload(Some(86_400), 5, true));
        // Nothing transcribed yet, so nothing to free.
        assert!(!should_unload(None, 5, false));
        // Not idle long enough.
        assert!(!should_unload(Some(299), 5, false));
        // Exactly at, and past, the threshold.
        assert!(should_unload(Some(300), 5, false));
        assert!(should_unload(Some(7_200), 60, false));
    }

    // The keep-warm decode ran on the recognizer while a meeting or file
    // piece was decoding on it; sherpa takes one caller at a time.
    #[tokio::test]
    async fn keep_warm_never_decodes_beside_a_transcription() {
        use std::sync::{atomic::{AtomicBool, Ordering}, Arc};
        let gate = Arc::new(tokio::sync::Mutex::new(()));

        // A piece is decoding: the warm-up is skipped.
        let piece = gate.lock().await;
        let ran = Arc::new(AtomicBool::new(false));
        let r = ran.clone();
        assert!(!warm_if_free(&gate, move || r.store(true, Ordering::SeqCst)).await);
        assert!(!ran.load(Ordering::SeqCst));
        drop(piece);

        // Free: it runs, and a piece arriving meanwhile has to wait for it.
        let g = gate.clone();
        let piece_could_start = Arc::new(AtomicBool::new(true));
        let p = piece_could_start.clone();
        assert!(warm_if_free(&gate, move || p.store(g.try_lock().is_ok(), Ordering::SeqCst)).await);
        assert!(!piece_could_start.load(Ordering::SeqCst), "a piece got the recognizer during the warm-up");
        assert!(gate.try_lock().is_ok(), "released afterwards");
    }

    #[test]
    fn linux_diagnostics_reports_display_desktop_and_tools() {
        let out = super::format_linux_diagnostics(
            Some("wayland-1"),
            Some(":0"),
            Some("Hyprland"),
            |t| matches!(t, "wtype" | "wl-paste"),
        );
        assert!(out.contains("display server: wayland\n"), "{out}");
        assert!(out.contains("desktop: Hyprland\n"), "{out}");
        assert!(
            out.contains("linux tools: wtype=yes, wl-paste=yes, xclip=no, xsel=no, xprop=no\n"),
            "{out}"
        );

        let x11 = super::format_linux_diagnostics(
            Some(""),
            Some(":0"),
            Some("  "),
            |t| t == "xclip" || t == "xprop",
        );
        assert!(x11.contains("display server: x11\n"), "{x11}");
        assert!(x11.contains("desktop: unknown\n"), "{x11}");
        assert!(
            x11.contains("linux tools: wtype=no, wl-paste=no, xclip=yes, xsel=no, xprop=yes\n"),
            "{x11}"
        );

        let headless = super::format_linux_diagnostics(None, None, None, |_| false);
        assert!(headless.contains("display server: unknown\n"), "{headless}");
        assert!(headless.contains("desktop: unknown\n"), "{headless}");
        assert!(
            headless.contains("linux tools: wtype=no, wl-paste=no, xclip=no, xsel=no, xprop=no\n"),
            "{headless}"
        );
    }
}
