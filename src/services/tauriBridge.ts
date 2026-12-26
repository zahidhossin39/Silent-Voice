// ============================================================
// Tauri bridge — safely calls Rust commands when running inside
// Tauri, and returns sensible mock data when running in a plain
// browser (Vite dev preview before the Rust backend is built).
// ============================================================
import type { HardwareInfo, DeviceRecommendation, HistoryEntry, HfSearchItem, HfModelDetails, PiperVoice } from "../types";

export function isTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

async function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  const mod = await import("@tauri-apps/api/core");
  return mod.invoke<T>(cmd, args);
}

/** Subscribe to a Tauri event; returns an unlisten fn (no-op in browser). */
export async function listenEvent<T>(
  event: string,
  handler: (payload: T) => void
): Promise<() => void> {
  if (!isTauri()) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  const unlisten = await listen<T>(event, (e) => handler(e.payload));
  return unlisten;
}

/** Broadcast a Tauri event to all windows (reaches the overlay pill). */
export async function emitEvent<T>(event: string, payload: T): Promise<void> {
  if (!isTauri()) return;
  const { emit } = await import("@tauri-apps/api/event");
  await emit(event, payload);
}

// ---------------- Overlay window self-control ----------------

/** Resize + re-center the overlay window (handled in Rust, bottom-anchored). */
export async function setOverlaySize(w: number, h: number): Promise<void> {
  if (!isTauri()) return;
  try {
    await invoke<void>("set_overlay_size", { width: w, height: h });
  } catch (e) {
    console.warn("set_overlay_size failed", e);
  }
}

/** Open the dedicated circular Petal Iris quick-wheel centered over the pill. */
export async function openQuickWheel(size: number): Promise<void> {
  if (!isTauri()) return;
  try {
    await invoke<void>("open_quickwheel", { size });
  } catch (e) {
    console.warn("open_quickwheel failed", e);
  }
}

/** Hide the dedicated circular quick-wheel instantly (zero DWM ghost). */
export async function closeQuickWheel(restoreFocus = true): Promise<void> {
  if (!isTauri()) return;
  try {
    await invoke<void>("close_quickwheel", { restoreFocus });
  } catch (e) {
    console.warn("close_quickwheel failed", e);
  }
}

/** Pre-size (or live-resize) the dedicated circular quick-wheel window. */
export async function resizeQuickWheel(size: number): Promise<void> {
  if (!isTauri()) return;
  try {
    await invoke<void>("resize_quickwheel", { size });
  } catch (e) {
    console.warn("resize_quickwheel failed", e);
  }
}

/** Bring the main dashboard window to the front and navigate to a route (e.g. "/home", "/history"). */
export async function openDashboardRoute(route = "/home"): Promise<void> {
  if (!isTauri()) return;
  try {
    await invoke<void>("open_dashboard_route", { route });
  } catch (e) {
    console.warn("open_dashboard_route failed", e);
  }
}

/** Hide the overlay via the backend (sets the user-hidden flag so the
 * keep-alive loop won't bring it back). Re-show via the tray menu. */
/** True when pacman/yay owns this install, so the built-in updater stays off. */
export async function packageManaged(): Promise<boolean> {
  if (!isTauri()) return false;
  try {
    return await invoke<boolean>("package_managed");
  } catch {
    return false;
  }
}

export async function hideSelfWindow(): Promise<void> {
  if (!isTauri()) return;
  try {
    await invoke<void>("hide_overlay");
  } catch (e) {
    console.warn("hide_overlay failed", e);
  }
}

export async function quitApp(): Promise<void> {
  if (!isTauri()) return;
  try {
    await invoke<void>("quit_app");
  } catch (e) {
    console.warn("quit_app failed", e);
  }
}

// Mock hardware used when the Rust backend isn't available yet.
const MOCK_HARDWARE: HardwareInfo = {
  cpu_brand: "Intel(R) Core(TM) i7-8650U CPU @ 1.90GHz",
  physical_cores: 4,
  logical_cores: 8,
  total_ram_gb: 16,
  available_ram_gb: 9.2,
  has_avx2: true,
  has_avx512: false,
  gpu_vendor: "Intel",
  gpu_name: "Intel(R) UHD Graphics 620",
  gpu_vram_gb: 0.125,
  free_disk_gb: 346,
  os: "Windows 11 Pro",
};

export async function getHardwareInfo(): Promise<HardwareInfo> {
  if (!isTauri()) return MOCK_HARDWARE;
  try {
    return await invoke<HardwareInfo>("get_hardware_info");
  } catch {
    return MOCK_HARDWARE;
  }
}

export async function recommendDeviceDefaults(): Promise<DeviceRecommendation | null> {
  if (!isTauri()) return null;
  try {
    return await invoke<DeviceRecommendation>("recommend_device_defaults");
  } catch {
    return null;
  }
}

export async function startMicProbe(device: string | null): Promise<void> {
  if (!isTauri()) return;
  await invoke<void>("start_mic_probe", { device });
}
export async function stopMicProbe(): Promise<void> {
  if (!isTauri()) return;
  await invoke<void>("stop_mic_probe");
}

export async function listInputDevices(): Promise<string[]> {
  if (!isTauri()) return ["Default microphone (preview)"];
  try {
    return await invoke<string[]>("list_input_devices");
  } catch {
    return [];
  }
}

export async function listDownloadedModels(): Promise<string[]> {
  if (!isTauri()) return [];
  try {
    return await invoke<string[]>("list_downloaded_models");
  } catch {
    return [];
  }
}

export async function downloadModel(
  modelId: string,
  url: string,
  fileName: string
): Promise<boolean> {
  if (!isTauri()) return false; // simulated no-op in browser preview
  return invoke<boolean>("download_model", { modelId, url, fileName });
}

/// Download a sherpa STT model (Moonshine): a .tar.bz2 archive extracted into a
/// folder. `url` is the archive URL from the catalog.
export async function downloadSttArchive(
  modelId: string,
  url: string
): Promise<boolean> {
  if (!isTauri()) return false;
  return invoke<boolean>("download_stt_archive", { modelId, url });
}

/// Download a llama-server speech model (Qwen3-ASR): the model GGUF and its audio mmproj.
export async function downloadLlamaAsr(modelId: string, modelUrl: string, mmprojUrl: string): Promise<boolean> {
  if (!isTauri()) return false;
  return invoke<boolean>("download_llama_asr", { modelId, modelUrl, mmprojUrl });
}

export async function pauseDownload(modelId: string): Promise<void> {
  if (!isTauri()) return;
  await invoke<void>("pause_download", { modelId });
}

export async function cancelDownload(modelId: string): Promise<void> {
  if (!isTauri()) return;
  await invoke<void>("cancel_download", { modelId });
}

export async function deleteModel(modelId: string): Promise<void> {
  if (!isTauri()) return;
  await invoke<void>("delete_model", { modelId });
}

/// Re-transcribe a saved history clip with the currently active model.
/// Returns the fresh text and the model id that produced it.
export async function retranscribeClip(
  fileName: string
): Promise<{ text: string; model_id: string }> {
  return invoke<{ text: string; model_id: string }>("retranscribe_clip", { fileName });
}

// ---------------- Runtime config + hotkey ----------------

export async function updateRuntimeConfig(
  modelId: string,
  language: string,
  audioDevice: string | null,
  vocabulary: string = "",
  useVocabulary: boolean = true,
  vocabularyStrength: number = 2,
  sttSource: "local" | "cloud" = "local",
  sttBaseUrl: string = "",
  sttApiKey: string = "",
  sttCloudModel: string = "",
  useGpu: boolean = false
): Promise<void> {
  if (!isTauri()) return;
  try {
    await invoke<void>("update_runtime_config", {
      modelId,
      language,
      audioDevice,
      vocabulary,
      useVocabulary,
      vocabularyStrength,
      sttSource,
      sttBaseUrl,
      sttApiKey,
      sttCloudModel,
      useGpu,
    });
  } catch (e) {
    console.warn("update_runtime_config failed", e);
  }
}

export async function setHotkey(accelerator: string): Promise<void> {
  if (!isTauri()) return;
  await invoke<void>("set_hotkey", { accelerator });
}

// Push spoken-trigger → inserted-text pairs to the backend. Applied to the
// transcript after AI processing, right before pasting. Empty triggers are
// dropped here so the backend never has to guard against them.
export async function setTextReplacements(
  pairs: { trigger: string; replacement: string }[]
): Promise<void> {
  if (!isTauri()) return;
  const clean = pairs
    .filter((p) => p.trigger.trim().length > 0)
    .map((p) => [p.trigger, p.replacement] as [string, string]);
  try {
    await invoke<void>("set_text_replacements", { pairs: clean });
  } catch (e) {
    console.warn("set_text_replacements failed", e);
  }
}

// Push behavior settings (double-tap lock, input sensitivity, inline proofread, high performance).
export async function setBehavior(
  toggleMode: boolean,
  inputSensitivity: number,
  inlineProofread: boolean,
  inlineRewrites: boolean,
  highPerformance: boolean,
  performanceThreads: number,
  proofreadDisabledRules: string[],
  gectorSensitivity: string,
  proofreadIgnoreApps: string[],
  pillAutoHide: boolean,
  appendTrailingSpace: boolean,
  coeditEnabled: boolean,
  chunkOnSilence: boolean,
  saveAudio: boolean,
  audioClipLimit: number,
  modelUnloadMinutes: number,
  dictationSound: string
): Promise<void> {
  if (!isTauri()) return;
  try {
    await invoke<void>("set_behavior", {
      toggleMode,
      inputSensitivity,
      inlineProofread,
      inlineRewrites,
      highPerformance,
      performanceThreads,
      proofreadDisabledRules,
      gectorSensitivity,
      proofreadIgnoreApps,
      pillAutoHide,
      appendTrailingSpace,
      coeditEnabled,
      chunkOnSilence,
      saveAudio,
      audioClipLimit,
      modelUnloadMinutes,
      dictationSound,
    });
  } catch (e) {
    console.warn("set_behavior failed", e);
  }
}

// One pasteable blob of app + system info and recent logs, for bug reports.
export async function copyDiagnostics(): Promise<string> {
  if (!isTauri()) return "";
  try {
    return await invoke<string>("copy_diagnostics");
  } catch (e) {
    console.warn("copy_diagnostics failed", e);
    return "";
  }
}

// Saves diagnostics + the full log to Downloads and shows the file. Returns
// its path, or throws with the reason.
export async function exportLogs(): Promise<string> {
  if (!isTauri()) throw new Error("Needs the desktop app");
  return await invoke<string>("export_logs");
}

export async function openLogsFolder(): Promise<void> {
  if (!isTauri()) return;
  await invoke("open_logs_folder").catch((e) => console.warn("open_logs_folder failed", e));
}

/** Open a web page in the default browser (https only). In the browser preview, a new tab. */
export async function openUrl(url: string): Promise<void> {
  if (!isTauri()) {
    window.open(url, "_blank", "noopener,noreferrer");
    return;
  }
  await invoke("open_url", { url }).catch((e) => console.warn("open_url failed", e));
}

// Manual record → transcribe (returns the text, does NOT paste). Used by the
// onboarding self-test.
export async function startRecording(device: string | null): Promise<void> {
  if (!isTauri()) return;
  await invoke<void>("start_recording", { device });
}

/** Catch the next key combination at the system level (keys other apps hold
 *  still arrive). Resolves false where unavailable: read keys in the page. */
/** Returns the capture id, or 0 when keys must be read from the page. */
export async function startKeyCapture(): Promise<number> {
  if (!isTauri()) return 0;
  try {
    return await invoke<number>("start_key_capture");
  } catch {
    return 0;
  }
}

/** One line into the app log. Never pass user-typed or dictated text. */
export async function logUi(scope: string, message: string): Promise<void> {
  if (!isTauri()) return;
  await invoke<void>("log_ui", { scope, message }).catch(() => {});
}

export async function stopKeyCapture(id: number): Promise<void> {
  if (!isTauri() || !id) return;
  await invoke<void>("stop_key_capture", { id }).catch(() => {});
}

/** Discard a recording started with startRecording; nothing is transcribed. */
export async function cancelRecording(): Promise<void> {
  if (!isTauri()) return;
  await invoke<void>("cancel_recording");
}

export async function stopAndTranscribe(
  modelId: string,
  language: string
): Promise<string> {
  if (!isTauri()) return "";
  return await invoke<string>("stop_and_transcribe", { modelId, language });
}

// Add/remove the per-user Windows Run-key entry ("Launch at startup").
export async function setAutostart(enabled: boolean): Promise<void> {
  if (!isTauri()) return;
  try {
    await invoke<void>("set_autostart", { enabled });
  } catch (e) {
    console.warn("set_autostart failed", e);
  }
}

/** Whether the Run-key entry actually exists right now (registry truth). */
export async function getAutostart(): Promise<boolean> {
  if (!isTauri()) return false;
  try {
    return await invoke<boolean>("get_autostart");
  } catch {
    return false;
  }
}

export async function accessibilityGranted(): Promise<boolean> {
  if (!isTauri()) return true;
  try {
    return await invoke<boolean>("accessibility_granted");
  } catch {
    return true;
  }
}

/** Apply an inline-proofread suggestion. False means the text moved and
 *  nothing was written. */
export async function applyInlineFix(
  start: number,
  end: number,
  expected: string,
  replacement: string
): Promise<boolean> {
  if (!isTauri()) return false;
  try {
    return await invoke<boolean>("inline_fix", { start, end, expected, replacement });
  } catch (e) {
    console.warn("inline_fix failed", e);
    return false;
  }
}

export async function openAccessibilitySettings(): Promise<void> {
  if (!isTauri()) return;
  try {
    await invoke<void>("open_accessibility_settings");
  } catch (e) {
    console.warn("open_accessibility_settings failed", e);
  }
}

// ---------------- Read aloud (TTS) ----------------

/** Push the active read-aloud voice + hotkey to Rust (registers the hotkey). */
export async function previewDictationSound(pack: string): Promise<void> {
  if (!isTauri()) return;
  try {
    await invoke<void>("preview_dictation_sound", { pack });
  } catch (e) {
    console.warn("preview_dictation_sound failed", e);
  }
}

/** Rejects with a readable message when the key can't be registered; the
 *  backend then keeps the previous key. */
export async function setPasteLastHotkey(accelerator: string): Promise<void> {
  if (!isTauri()) return;
  await invoke<void>("set_paste_last_hotkey", { accelerator });
}

/** The underline jump key (default Alt+Shift+G). Rejects when it can't be registered; the old key keeps working. */
export async function setJumpHotkey(accelerator: string, enabled = true): Promise<void> {
  if (!isTauri()) return;
  await invoke<void>("set_jump_hotkey", { accelerator, enabled });
}

/** Global shortcut to bloom the circular quick wheel right under the mouse cursor. */
export async function setQuickWheelHotkey(
  accelerator: string,
  enabled = true,
  size = 420
): Promise<void> {
  if (!isTauri()) return;
  await invoke<void>("set_quick_wheel_hotkey", { accelerator, enabled, size });
}

/** Rejects when the hotkey can't be registered; the voice is stored anyway. */
export async function setTts(voiceId: string, hotkey: string, enabled: boolean): Promise<void> {
  if (!isTauri()) return;
  await invoke<void>("set_tts", { voiceId, hotkey, enabled });
}

export async function setPopupTheme(theme: string): Promise<void> {
  if (!isTauri()) return;
  try {
    await invoke<void>("set_popup_theme", { theme });
  } catch (e) {
    console.warn("set_popup_theme failed", e);
  }
}


export async function setPopupSurface(surface: string): Promise<void> {
  if (!isTauri()) return;
  try {
    await invoke<void>("set_popup_surface", { surface });
  } catch (e) {
    console.warn("set_popup_surface failed", e);
  }
}

export async function ttsReadSelection(): Promise<void> {
  if (!isTauri()) return;
  await invoke<void>("tts_read_selection");
}

export async function ttsStop(): Promise<void> {
  if (!isTauri()) return;
  await invoke<void>("tts_stop");
}

export async function ttsPause(): Promise<void> {
  if (!isTauri()) return;
  await invoke<void>("tts_pause");
}

export async function ttsResume(): Promise<void> {
  if (!isTauri()) return;
  await invoke<void>("tts_resume");
}

export async function listDownloadedTts(): Promise<string[]> {
  if (!isTauri()) return [];
  return invoke<string[]>("list_downloaded_tts");
}

export async function downloadTtsModel(
  voiceId: string,
  urlOnnx: string,
  urlJson: string
): Promise<boolean> {
  if (!isTauri()) throw new Error("Voice downloads require the desktop app");
  return invoke<boolean>("download_tts_model", { voiceId, urlOnnx, urlJson });
}

export async function deleteTtsModel(voiceId: string): Promise<void> {
  if (!isTauri()) return;
  await invoke<void>("delete_tts_model", { voiceId });
}



/** Speak an explicit string with the active voice (Settings "Test voice"). */
/** Speak `text` once. `voiceId` picks the voice for this sample (Model Store
 *  Preview); without it the active voice speaks. */
export async function ttsSpeakText(text: string, voiceId?: string): Promise<void> {
  if (!isTauri()) return;
  await invoke<void>("tts_speak_text", { text, voiceId: voiceId ?? null });
}

/** One spelling/grammar issue found by Harper. Offsets are CHAR indices
 * (use Array.from(text), not text.slice, to map them). */
export interface ProofIssue {
  start: number;
  end: number;
  message: string;
  kind: string;
  suggestions: string[];
}



// Push per-app profile rules, fully resolved (mode → prompt/model/keys) so the
// Rust pipeline never needs the frontend's mode/provider tables.
export interface ResolvedAppProfile {
  app_match: string;
  mode_source: string;
  mode_prompt: string;
  mode_model: string;
  mode_base_url: string;
  mode_api_key: string;
}

export async function setAppProfiles(
  profiles: ResolvedAppProfile[]
): Promise<void> {
  if (!isTauri()) return;
  try {
    await invoke<void>("set_app_profiles", { profiles });
  } catch (e) {
    console.warn("set_app_profiles failed", e);
  }
}



// ---------------- Local LLM (bundled llama.cpp) ----------------

export async function listDownloadedLlm(): Promise<string[]> {
  if (!isTauri()) return [];
  try {
    return await invoke<string[]>("list_downloaded_llm");
  } catch {
    return [];
  }
}

export async function downloadLlmModel(
  modelId: string,
  url: string
): Promise<boolean> {
  if (!isTauri()) return false;
  return invoke<boolean>("download_llm_model", { modelId, url });
}

export async function deleteLlmModel(modelId: string): Promise<void> {
  if (!isTauri()) return;
  await invoke<void>("delete_llm_model", { modelId });
}

/** Run a downloaded local model via the bundled llama.cpp engine. */
export async function localLlmGenerate(
  modelId: string,
  systemPrompt: string,
  text: string
): Promise<string> {
  if (!isTauri()) return "(local AI requires the desktop app)";
  return invoke<string>("local_llm_generate", { modelId, systemPrompt, text });
}

// ---------------- AI modes ----------------

export async function setActiveMode(
  modeId: string,
  modeSource: string,
  modePrompt: string,
  modeModel: string,
  modeBaseUrl = "",
  modeApiKey = ""
): Promise<void> {
  if (!isTauri()) return;
  try {
    await invoke<void>("set_active_mode", {
      modeId,
      modeSource,
      modePrompt,
      modeModel,
      modeBaseUrl,
      modeApiKey,
    });
  } catch (e) {
    console.warn("set_active_mode failed", e);
  }
}

/** Fetch all model ids a provider offers (GET {base_url}/models). */
/** A provider's model; price (USD per token, as text) only where the provider publishes it. */
export interface ModelInfo {
  id: string;
  pricing?: { prompt: string; completion: string };
  context_length?: number;
}

export async function apiListModels(baseUrl: string, apiKey: string): Promise<ModelInfo[]> {
  if (!isTauri()) return [];
  return invoke<ModelInfo[]>("api_list_models", { baseUrl, apiKey });
}

/** Generic OpenAI-compatible call (OpenAI, OpenRouter, Groq, Together…). */
export async function apiGenerate(
  baseUrl: string,
  apiKey: string,
  model: string,
  systemPrompt: string,
  text: string
): Promise<string> {
  if (!isTauri())
    return "(API processing requires the desktop app)";
  return invoke<string>("api_generate", {
    baseUrl,
    apiKey,
    model,
    systemPrompt,
    text,
  });
}

/** Round-trip test of a provider's cloud STT endpoint (sends a short silent clip). */
export async function apiTestStt(
  baseUrl: string,
  apiKey: string,
  sttModel: string
): Promise<string> {
  if (!isTauri()) return "(Cloud STT requires the desktop app)";
  return invoke<string>("api_test_stt", { baseUrl, apiKey, model: sttModel });
}

// Writes to the OS clipboard via Rust (arboard) — the webview's
// navigator.clipboard.writeText() has no permission-prompt UI in a desktop
// WebView2 window and can silently fail. Falls back to the browser API
// outside Tauri (dev preview).
export async function copyToClipboard(text: string): Promise<void> {
  if (!isTauri()) {
    await navigator.clipboard.writeText(text);
    return;
  }
  await invoke<void>("copy_to_clipboard", { text });
}

// ---------------- History (local JSON file via Rust) ----------------

export async function loadHistory(): Promise<HistoryEntry[] | null> {
  if (!isTauri()) return null; // signal: use localStorage fallback
  try {
    return await invoke<HistoryEntry[]>("load_history");
  } catch {
    return [];
  }
}

export async function saveHistory(entries: HistoryEntry[]): Promise<void> {
  if (!isTauri()) return;
  try {
    await invoke<void>("save_history", { entries });
  } catch (e) {
    console.warn("save_history failed", e);
  }
}

export async function clearHistoryFile(): Promise<void> {
  if (!isTauri()) return;
  try {
    await invoke<void>("clear_history");
  } catch (e) {
    console.warn("clear_history failed", e);
  }
}

// The Rust side answers with a raw binary IPC response, so this really is an
// ArrayBuffer. It used to be annotated Uint8Array while actually arriving as a
// number[], and the lie went unnoticed because the caller cast it to any.
// Widened deliberately: Tauri's raw IPC response has been reported as both an
// ArrayBuffer and a Uint8Array across versions, and Blob()/byteLength accept
// either. Claiming one specific type here is what broke playback before — the
// bridge said Uint8Array while a number[] actually arrived, and an `as any` at
// the call site hid it. Accept both rather than assert the wrong one.
export async function readAudioClip(fileName: string): Promise<ArrayBuffer | null> {
  if (!isTauri()) return null;
  try {
    const raw = await invoke<ArrayBuffer | Uint8Array>("read_audio_clip", { fileName });
    if (!raw) return null;
    // Normalise here so callers have exactly one type to handle. Tauri's raw
    // IPC body has been reported as both ArrayBuffer and Uint8Array, and a
    // Uint8Array may sit on a SharedArrayBuffer, which Blob() rejects.
    if (raw instanceof Uint8Array) {
      const copy = new ArrayBuffer(raw.byteLength);
      new Uint8Array(copy).set(raw);
      return copy;
    }
    return raw;
  } catch (e) {
    console.warn("read_audio_clip failed", e);
    return null;
  }
}

export async function copyAudioFile(fileName: string): Promise<void> {
  if (!isTauri()) return;
  await invoke<void>("copy_audio_file", { fileName });
}

export async function pruneAudioClips(keep: number): Promise<void> {
  if (!isTauri()) return;
  await invoke<void>("prune_audio_clips", { keep });
}

// ---------------- Hugging Face ----------------

export async function hfSearchModels(
  query: string,
  sort: string,
  limit: number,
  track: string
): Promise<HfSearchItem[]> {
  if (!isTauri()) {
    // Mock data for browser preview
    return [
      {
        id: "bartowski/Meta-Llama-3-8B-Instruct-GGUF",
        downloads: 12500,
        likes: 450,
        last_modified: new Date().toISOString(),
        tags: ["text-generation", "llama3", "gguf"],
        pipeline_tag: "text-generation",
        gated: false,
        params_b: 8,
        siblings_gguf: 1,
      }
    ];
  }
  return invoke<HfSearchItem[]>("hf_search_models", { query, sort, limit, track });
}

export async function hfModelDetails(repoId: string, track: string): Promise<HfModelDetails> {
  if (!isTauri()) {
    // Mock data for browser preview
    return {
      id: repoId,
      downloads: 12500,
      likes: 450,
      last_modified: new Date().toISOString(),
      tags: ["text-generation", "llama3", "gguf"],
      gated: false,
      context_length: 8192,
      has_tools: true,
      pipeline_tag: "text-generation",
      arch: "llama",
      params_b: 8.0,
      files: [
        { name: "Meta-Llama-3-8B-Instruct-Q4_K_M.gguf", size_bytes: 4920000000 }
      ],
      readme: "# Meta Llama 3 8B Instruct\n\nThis is a mock readme for browser preview.",
    };
  }
  return invoke<HfModelDetails>("hf_model_details", { repoId, track });
}

export async function hfPiperVoices(): Promise<PiperVoice[]> {
  if (!isTauri()) {
    return [
      {
        key: "en_US-amy-medium",
        name: "amy",
        language_code: "en_US",
        language_english: "English",
        country_english: "United States",
        quality: "medium",
        num_speakers: 1,
        onnx_path: "en/en_US/amy/medium/en_US-amy-medium.onnx",
        onnx_size_bytes: 65000000,
        json_path: "en/en_US/amy/medium/en_US-amy-medium.onnx.json"
      }
    ];
  }
  return invoke<PiperVoice[]>("hf_piper_voices");
}

export async function downloadVadModel(): Promise<boolean> {
  if (!isTauri()) return false;
  return invoke<boolean>("download_vad_model");
}
export async function vadInstalled(): Promise<boolean> {
  if (!isTauri()) return false;
  return invoke<boolean>("vad_installed");
}
export async function downloadDiarizeModel(): Promise<boolean> {
  if (!isTauri()) return false;
  return invoke<boolean>("download_diarize_model");
}
export async function diarizeInstalled(): Promise<boolean> {
  if (!isTauri()) return false;
  return invoke<boolean>("diarize_installed");
}
export async function deleteDiarizeModel(): Promise<void> {
  if (!isTauri()) return;
  await invoke<void>("delete_diarize_model");
}
export async function deleteVadModel(): Promise<void> {
  if (!isTauri()) return;
  await invoke<void>("delete_vad_model");
}

export async function downloadCoeditModel(): Promise<boolean> {
  if (!isTauri()) return false;
  return invoke<boolean>("download_coedit_model");
}
export async function coeditInstalled(): Promise<boolean> {
  if (!isTauri()) return false;
  return invoke<boolean>("coedit_installed");
}
export async function deleteCoeditModel(): Promise<void> {
  if (!isTauri()) return;
  await invoke<void>("delete_coedit_model");
}

export async function downloadGectorModel(variant: string): Promise<boolean> {
  if (!isTauri()) return false;
  return invoke<boolean>("download_gector_model", { variant });
}
export async function gectorInstalled(): Promise<boolean> {
  if (!isTauri()) return false;
  return invoke<boolean>("gector_installed");
}
export async function deleteGectorModel(): Promise<void> {
  if (!isTauri()) return;
  await invoke<void>("delete_gector_model");
}


// ---------------- On-screen notice (system/notice.rs) ----------------

export type Notice = { title: string; body: string; action: "mic" | "settings" | "logs" | "" };

export async function noticeCurrent(): Promise<Notice | null> {
  if (!isTauri()) return null;
  return invoke<Notice | null>("notice_current");
}

export async function noticeHide(): Promise<void> {
  if (isTauri()) await invoke<void>("notice_hide");
}

export async function noticeOpenSettings(): Promise<void> {
  if (isTauri()) await invoke<void>("notice_open_settings");
}

// ---------- Transcribe a file ----------

export interface TranscriptLine {
  start_ms: number;
  end_ms: number;
  text: string;
  /** Recorded meetings only: the mic ("you") or the computer's sound ("others"). */
  speaker?: "you" | "others";
  /** Which of the Others (1, 2, ...), once their voices were told apart. */
  who?: number;
}

export interface Transcript {
  id: number;
  /** Missing on transcripts saved before meetings existed: those are files. */
  kind?: "file" | "meeting";
  name: string;
  source: string;
  created: number;
  duration_ms: number | null;
  model_id: string;
  status: "running" | "done" | "stopped" | "failed" | "recorded";
  error?: string | null;
  done_ms: number;
  work_ms: number;
  lines: TranscriptLine[];
  /** A saved meeting being transcribed again (running, but not recording). */
  redo?: boolean;
  /** A meeting's AI-written Overview (Markdown). */
  summary?: string | null;
  /** The AI agent (over MCP) that wrote the Overview, so it can be undone. */
  summary_agent?: string | null;
  /** How many Others the user said were on the call; missing = the model guessed. */
  others?: number | null;
}

/** Paragraph size in lines (~1 min). Must match `PARAGRAPH` in src-tauri/src/transcripts.rs. */
export const TRANSCRIPT_PARAGRAPH = 6;

const ENDS_SENTENCE = /[.?!…。？！]["'”’)]*\s*$/;

/** Runs of the same speaker, about TRANSCRIPT_PARAGRAPH lines, ending on a sentence end when one comes within twice that: mirrors `paragraphs` in transcripts.rs. */
export function transcriptParagraphs(lines: TranscriptLine[]) {
  const out: { start: number; end: number; speaker?: "you" | "others"; who?: number; text: string }[] = [];
  let from = 0;
  for (let i = 1; i <= lines.length; i++) {
    const n = i - from;
    const full = n >= 2 * TRANSCRIPT_PARAGRAPH || (n >= TRANSCRIPT_PARAGRAPH && ENDS_SENTENCE.test(lines[i - 1].text));
    if (i === lines.length || full || lines[i].speaker !== lines[from].speaker || lines[i].who !== lines[from].who) {
      const group = lines.slice(from, i);
      out.push({ start: group[0].start_ms, end: group[group.length - 1].end_ms, speaker: group[0].speaker, who: group[0].who, text: group.map((l) => l.text).join(" ") });
      from = i;
    }
  }
  return out;
}

/** Who said a meeting paragraph: "You", "Speaker 2", or "Others" before the voices are told apart. */
export function speakerName(speaker?: "you" | "others", who?: number): string {
  return speaker === "you" ? "You" : who ? `Speaker ${who}` : speaker === "others" ? "Others" : "";
}

/** "You: " / "Speaker 2: " / "Others: " before a meeting paragraph; mirrors `label` in transcripts.rs. */
export function speakerLabel(speaker?: "you" | "others", who?: number): string {
  const name = speakerName(speaker, who);
  return name && `${name}: `;
}

export const MEDIA_EXTENSIONS = ["mp3", "m4a", "mp4", "mov", "wav", "flac", "ogg", "mkv", "aac", "m4v"];

export async function transcribeStart(opts: { path?: string; resume?: number }): Promise<Transcript> {
  if (!isTauri()) throw new Error("Needs the desktop app");
  return invoke<Transcript>("file_transcribe_start", { path: opts.path ?? null, resume: opts.resume ?? null });
}

export async function transcribeCancel(): Promise<void> {
  if (isTauri()) await invoke("file_transcribe_cancel");
}

export async function transcriptsList(): Promise<Transcript[]> {
  if (!isTauri()) return [];
  return invoke<Transcript[]>("transcripts_list").catch(() => []);
}

/** Which model writes a meeting summary: "local" = bundled llama-server. */
export interface SummaryWith {
  source: "local" | "api";
  model: string;
  base_url: string;
  api_key: string;
}

/** Writes the meeting's Overview; returns the transcript with it saved. */
export async function meetingSummarize(id: number, w: SummaryWith): Promise<Transcript> {
  if (!isTauri()) throw new Error("Needs the desktop app");
  return invoke<Transcript>("meeting_summarize", { id, source: w.source, model: w.model, baseUrl: w.base_url, apiKey: w.api_key });
}

/** One full transcript (the list only carries headers). */
export async function transcriptGet(id: number): Promise<Transcript> {
  if (!isTauri()) throw new Error("Needs the desktop app");
  return invoke<Transcript>("transcript_get", { id });
}

export async function transcriptDelete(id: number): Promise<void> {
  if (!isTauri()) throw new Error("Needs the desktop app");
  await invoke("transcript_delete", { id });
}

export async function transcriptRename(id: number, name: string): Promise<void> {
  if (!isTauri()) throw new Error("Needs the desktop app");
  await invoke("transcript_rename", { id, name });
}

/** Browse for an audio/video file. Null when cancelled. */
export async function pickMediaFile(): Promise<string | null> {
  if (!isTauri()) return null;
  const { open } = await import("@tauri-apps/plugin-dialog");
  const r = await open({ multiple: false, filters: [{ name: "Audio or video", extensions: MEDIA_EXTENSIONS }] });
  return typeof r === "string" ? r : null;
}

/** Rust shows the Save dialog and writes the file. False when the user cancelled. */
export async function transcriptSaveAs(id: number): Promise<boolean> {
  if (!isTauri()) return false;
  return (await invoke<string | null>("transcript_export", { id })) !== null;
}

/** Record the mic and the computer's sound into a live transcript, transcribed
 * locally or, with `cloud`, by a provider's speech-to-text. */
/** `language`: the meeting's language code ("auto" detects); unset = the dictation language. */
/** Start recording a meeting. `recordOnly`: save the audio only, for an AI
 *  agent to transcribe over MCP (status "recorded" once stopped). */
export async function meetingStart(cloud?: { base_url: string; api_key: string; model: string }, language?: string, speakers = false, recordOnly = false): Promise<Transcript> {
  if (!isTauri()) throw new Error("Needs the desktop app");
  return invoke<Transcript>("meeting_start", { cloud: cloud ?? null, language: language ?? null, speakers, recordOnly });
}

/** The app's exe, which AI agents run with `--mcp` to reach the local MCP server. */
export async function mcpServerPath(): Promise<string> {
  if (!isTauri()) return String.raw`C:\Program Files\Silent Voice\silent-voice.exe`;
  return invoke<string>("mcp_server_path");
}

/** Put a meeting back to how it was before an AI agent changed it over MCP. */
export async function meetingUndoAgent(id: number): Promise<Transcript> {
  if (!isTauri()) throw new Error("Needs the desktop app");
  return invoke<Transcript>("meeting_undo_agent", { id });
}

/** What wrote a meeting's text when an AI agent did it over MCP ("agy"), else null. */
export function agentOf(t: Transcript): string | null {
  return t.model_id.startsWith("agent: ") ? t.model_id.slice("agent: ".length) : null;
}

/** Transcribe a saved meeting again from its audio; updates arrive like a recording's. */
export async function meetingRetranscribe(id: number, cloud?: { base_url: string; api_key: string; model: string }, language?: string, speakers = false): Promise<Transcript> {
  if (!isTauri()) throw new Error("Needs the desktop app");
  return invoke<Transcript>("meeting_retranscribe", { id, cloud: cloud ?? null, language: language ?? null, speakers });
}

/** Set how many people besides you were on a meeting (null = let the model guess).
 *  Its lines are labelled again; the result arrives as a transcript://update. */
export async function meetingSetPeople(id: number, others: number | null): Promise<void> {
  if (!isTauri()) throw new Error("Needs the desktop app");
  await invoke("meeting_set_people", { id, others });
}

/** Ids of the meetings whose name, Overview or words contain `query`. */
export async function meetingsSearch(query: string): Promise<number[]> {
  if (!isTauri()) return [];
  return invoke<number[]>("meetings_search", { query });
}

/** A stretch of one meeting track (or both mixed, with no speaker), as WAV bytes. */
export async function meetingAudioClip(id: number, speaker: "you" | "others" | null, startMs: number, endMs: number): Promise<ArrayBuffer> {
  if (!isTauri()) throw new Error("Needs the desktop app");
  return invoke<ArrayBuffer>("meeting_audio_clip", { id, speaker, startMs, endMs });
}

/** Stop recording; the transcript then finishes the queued pieces. */
export async function meetingStop(): Promise<void> {
  if (isTauri()) await invoke("meeting_stop");
}

/** The mic and speakers a meeting would record. */
export async function meetingDevices(): Promise<{ mic: string | null; speakers: string | null }> {
  if (!isTauri()) return { mic: null, speakers: null };
  const [mic, speakers] = await invoke<[string | null, string | null]>("meeting_devices");
  return { mic, speakers };
}

/** Why the computer's sound can't be recorded here; null when it can. */
export type CaptureSupport = { kind: "unsupported" | "permission" | "failed"; reason?: string } | null;

/** Browser preview: add `?capture=unsupported|permission|failed` to the URL to see each state. */
export async function meetingCaptureSupport(): Promise<CaptureSupport> {
  if (!isTauri()) {
    const kind = new URLSearchParams(window.location.search).get("capture");
    if (kind === "unsupported") return { kind, reason: "needs macOS 13 or newer" };
    if (kind === "permission") return { kind };
    if (kind === "failed") return { kind, reason: "No speakers or headphones found." };
    return null;
  }
  return invoke<CaptureSupport>("meeting_capture_support");
}

/** macOS: open System Settings at Screen & System Audio Recording. */
export async function meetingOpenCaptureSettings(): Promise<void> {
  if (isTauri()) await invoke("meeting_open_capture_settings");
}
