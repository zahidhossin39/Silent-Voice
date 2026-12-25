use serde::{Deserialize, Serialize};
use std::path::PathBuf;

// ── Fixed bootstrap location (always C:/Users/.../AppData/Roaming/SilentVoice) ──
// This tiny folder always exists and holds ONLY:
//  • data-location.json  ← where user wants their models/history stored
//  • audio/last.wav      ← temp recording (always C drive, small)
fn bootstrap_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("SilentVoice")
}

fn data_location_file() -> PathBuf {
    bootstrap_dir().join("data-location.json")
}

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub struct DataLocation {
    /// Override root for STT + LLM models (e.g. "D:/SilentVoiceData/models").
    pub models_root: Option<String>,
    /// Override root for history.json (e.g. "D:/SilentVoiceData").
    pub history_root: Option<String>,
}

/// Load the user's storage-location preferences (returns defaults if missing).
pub fn load_data_location() -> DataLocation {
    let path = data_location_file();
    match std::fs::read_to_string(&path) {
        Ok(s) => serde_json::from_str(&s).unwrap_or_default(),
        Err(_) => DataLocation::default(),
    }
}


// ── Resolved paths (honour overrides, fall back to bootstrap_dir) ──

/// Root data directory (fallback when no override is set).
fn default_data_dir() -> PathBuf {
    bootstrap_dir()
}

/// Where downloaded Whisper GGML models live.
pub fn models_dir() -> PathBuf {
    let loc = load_data_location();
    match loc.models_root {
        Some(p) if !p.is_empty() => PathBuf::from(p).join("stt"),
        _ => default_data_dir().join("models"),
    }
}

/// Where downloaded LLM GGUF models live.
pub fn llm_models_dir() -> PathBuf {
    let loc = load_data_location();
    match loc.models_root {
        Some(p) if !p.is_empty() => PathBuf::from(p).join("llm"),
        _ => default_data_dir().join("llm"),
    }
}

/// Full path for a downloaded LLM model.
pub fn llm_model_path(model_id: &str) -> PathBuf {
    llm_models_dir().join(format!("{model_id}.gguf"))
}

/// Where downloaded TTS (Piper) voices live. Each voice is a pair of files:
/// <id>.onnx (the model) + <id>.onnx.json (its config).
pub fn tts_models_dir() -> PathBuf {
    let loc = load_data_location();
    match loc.models_root {
        Some(p) if !p.is_empty() => PathBuf::from(p).join("tts"),
        _ => default_data_dir().join("tts"),
    }
}

/// Full path for a downloaded TTS voice model.
pub fn tts_model_path(voice_id: &str) -> PathBuf {
    tts_models_dir().join(format!("{voice_id}.onnx"))
}

/// Full path for a TTS voice's config JSON (required by Piper alongside .onnx).
pub fn tts_config_path(voice_id: &str) -> PathBuf {
    tts_models_dir().join(format!("{voice_id}.onnx.json"))
}

/// Directory of a sherpa-onnx voice (extracted archive). Sherpa voices are a
/// whole folder — model .onnx + tokens.txt (+ optional espeak-ng-data) — while
/// Piper voices are a flat .onnx/.onnx.json file pair in tts_models_dir().
pub fn sherpa_voice_dir(voice_id: &str) -> PathBuf {
    tts_models_dir().join(voice_id)
}

/// The .onnx model inside a sherpa voice dir (first *.onnx found), if the
/// voice looks complete (tokens.txt present too).
pub fn sherpa_voice_model(voice_id: &str) -> Option<PathBuf> {
    let dir = sherpa_voice_dir(voice_id);
    if !dir.join("tokens.txt").exists() {
        return None;
    }
    std::fs::read_dir(&dir).ok()?.flatten().find_map(|e| {
        let p = e.path();
        (p.extension().and_then(|x| x.to_str()) == Some("onnx")).then_some(p)
    })
}

/// List downloaded TTS voice ids — Piper voices (both files of the pair
/// present) and sherpa voices (directory with tokens.txt + a .onnx).
pub fn list_downloaded_tts() -> Vec<String> {
    let mut ids = Vec::new();
    if let Ok(entries) = std::fs::read_dir(tts_models_dir()) {
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                if entry.path().is_dir() {
                    if sherpa_voice_model(name).is_some() {
                        ids.push(name.to_string());
                    }
                } else if let Some(id) = name.strip_suffix(".onnx") {
                    if tts_config_path(id).exists() {
                        ids.push(id.to_string());
                    }
                }
            }
        }
    }
    ids
}

/// Directory for temporary audio captures (always next to the bootstrap dir).
pub fn audio_dir() -> PathBuf {
    bootstrap_dir().join("audio")
}

pub fn audio_clips_dir() -> PathBuf {
    audio_dir().join("clips")
}

/// Path to the local history file.
pub fn history_path() -> PathBuf {
    let loc = load_data_location();
    match loc.history_root {
        Some(p) if !p.is_empty() => PathBuf::from(p).join("history.json"),
        _ => default_data_dir().join("history.json"),
    }
}

/// Ensure all resolved app directories exist.
pub fn ensure_dirs() -> std::io::Result<()> {
    std::fs::create_dir_all(bootstrap_dir())?;
    std::fs::create_dir_all(models_dir())?;
    std::fs::create_dir_all(llm_models_dir())?;
    std::fs::create_dir_all(tts_models_dir())?;
    std::fs::create_dir_all(audio_dir())?;
    std::fs::create_dir_all(audio_clips_dir())?;
    Ok(())
}

/// Map an STT model id (e.g. "small.en") to its GGML filename.
pub fn model_file_name(model_id: &str) -> String {
    format!("ggml-{model_id}.bin")
}

/// Full path on disk for a downloaded STT model.
pub fn model_path(model_id: &str) -> PathBuf {
    models_dir().join(model_file_name(model_id))
}

/// Directory of an extracted sherpa STT model (e.g. Moonshine): a folder of
/// .onnx files + tokens.txt, living alongside the flat Whisper `ggml-*.bin`
/// files in models_dir(). Mirrors how sherpa TTS voices are whole folders.
pub fn stt_model_dir(model_id: &str) -> PathBuf {
    models_dir().join(model_id)
}

/// True if `model_id` is a fully-installed Moonshine model. All moonshine
/// int8 bundles ship these exact internal filenames, so the same check works
/// for tiny and base.
pub fn moonshine_installed(model_id: &str) -> bool {
    let d = stt_model_dir(model_id);
    d.join("preprocess.onnx").exists()
        && d.join("encode.int8.onnx").exists()
        && d.join("tokens.txt").exists()
}

/// True if `model_id` is a fully-installed SenseVoice model.
pub fn sense_voice_installed(model_id: &str) -> bool {
    let d = stt_model_dir(model_id);
    d.join("model.int8.onnx").exists() && d.join("tokens.txt").exists()
}

/// True if `model_id` is a fully-installed Transducer (Parakeet) model.
pub fn transducer_installed(model_id: &str) -> bool {
    let d = stt_model_dir(model_id);
    d.join("encoder.int8.onnx").exists()
        && d.join("decoder.int8.onnx").exists()
        && d.join("joiner.int8.onnx").exists()
        && d.join("tokens.txt").exists()
}

/// Which engine runs a given STT model, derived from its id. The frontend
/// carries this as `SttModel.engine`; this is the single backend source of
/// truth, so adding a new sherpa family is a one-place change.
#[derive(PartialEq, Eq, Clone, Copy, Debug)]
pub enum SttEngine {
    Whisper,
    Moonshine,
    SenseVoice,
    Transducer,
    /// Speech LLM (Qwen3-ASR) run by the bundled llama-server: a model GGUF plus its audio `mmproj`.
    LlamaAsr,
}

pub fn stt_engine(model_id: &str) -> SttEngine {
    if model_id.starts_with("sense-voice") {
        SttEngine::SenseVoice
    } else if model_id.starts_with("moonshine") {
        SttEngine::Moonshine
    } else if model_id.starts_with("qwen3-asr") {
        SttEngine::LlamaAsr
    } else if model_id.starts_with("parakeet") {
        SttEngine::Transducer
    } else {
        SttEngine::Whisper
    }
}

/// True if `model_id` names a fully-installed sherpa STT model of any family
/// (Moonshine or SenseVoice) — the two live in the same directory shape.
/// A llama-server speech model's `(model, mmproj)` GGUF files, once both are downloaded.
pub fn llama_asr_paths(model_id: &str) -> Option<(PathBuf, PathBuf)> {
    let (mut model, mut mmproj) = (None, None);
    for e in std::fs::read_dir(stt_model_dir(model_id)).ok()?.flatten() {
        let name = e.file_name().to_string_lossy().to_lowercase();
        // A download in progress is a .part file, so it never matches.
        if !name.ends_with(".gguf") {
            continue;
        }
        if name.starts_with("mmproj") {
            mmproj = Some(e.path());
        } else {
            model = Some(e.path());
        }
    }
    Some((model?, mmproj?))
}

pub fn sherpa_stt_installed(model_id: &str) -> bool {
    match stt_engine(model_id) {
        SttEngine::Moonshine => moonshine_installed(model_id),
        SttEngine::SenseVoice => sense_voice_installed(model_id),
        SttEngine::Transducer => transducer_installed(model_id),
        SttEngine::LlamaAsr => llama_asr_paths(model_id).is_some(),
        SttEngine::Whisper => false,
    }
}

/// True if `model_id` is downloaded, whatever its engine (Whisper `.bin`, a
/// sherpa directory, or a llama-server speech model).
pub fn stt_installed(model_id: &str) -> bool {
    match stt_engine(model_id) {
        SttEngine::Whisper => model_path(model_id).exists(),
        _ => sherpa_stt_installed(model_id),
    }
}

/// List downloaded STT model ids — flat Whisper `ggml-*.bin` files plus
/// extracted sherpa model directories (Moonshine, SenseVoice).
pub fn list_downloaded() -> Vec<String> {
    let mut ids = Vec::new();
    if let Ok(entries) = std::fs::read_dir(models_dir()) {
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                if entry.path().is_dir() {
                    if sherpa_stt_installed(name) {
                        ids.push(name.to_string());
                    }
                } else if let Some(rest) = name.strip_prefix("ggml-") {
                    if let Some(id) = rest.strip_suffix(".bin") {
                        ids.push(id.to_string());
                    }
                }
            }
        }
    }
    ids
}

/// List downloaded LLM model ids.
pub fn list_downloaded_llm() -> Vec<String> {
    let mut ids = Vec::new();
    if let Ok(entries) = std::fs::read_dir(llm_models_dir()) {
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                if let Some(id) = name.strip_suffix(".gguf") {
                    ids.push(id.to_string());
                }
            }
        }
    }
    ids
}

pub fn vad_dir() -> PathBuf {
    models_dir().join("vad")
}

/// The punctuation model rides in the VAD folder: both exist only to make
/// background (chunked) transcription work, so they download and delete together.
pub fn punct_dir() -> PathBuf {
    vad_dir().join("punct")
}

pub fn punct_installed() -> bool {
    let d = punct_dir();
    d.join("model.int8.onnx").exists() && d.join("bpe.vocab").exists()
}

pub fn vad_installed() -> bool {
    vad_dir().join("silero_vad.onnx").exists() && punct_installed()
}

/// Speaker separation for meetings: pyannote segmentation + CAM++ voiceprints.
pub fn diarize_dir() -> PathBuf {
    models_dir().join("speakers")
}

pub fn diarize_installed() -> bool {
    let d = diarize_dir();
    d.join("segmentation.int8.onnx").exists() && d.join(crate::system::diarize::VOICE_MODEL).exists()
}

pub fn coedit_dir() -> PathBuf {
    models_dir().join("coedit")
}

pub fn coedit_installed() -> bool {
    let d = coedit_dir();
    d.join("encoder_model_int8.onnx").exists()
        && d.join("decoder_model_int8.onnx").exists()
        && d.join("tokenizer.json").exists()
}

pub fn gector_dir() -> PathBuf {
    models_dir().join("gector")
}

// ORT auto-loads the sibling gector.onnx.data external-data file, so only the .onnx path is returned.
pub fn gector_model_path() -> Option<PathBuf> {
    let dir = gector_dir();
    let fp32 = dir.join("gector.onnx");
    if fp32.exists() {
        return Some(fp32);
    }
    let int8 = dir.join("gector-int8.onnx");
    if int8.exists() {
        return Some(int8);
    }
    None
}

pub fn gector_installed() -> bool {
    let dir = gector_dir();
    gector_model_path().is_some()
        && dir.join("tokenizer.json").exists()
        && dir.join("labels.txt").exists()
        && dir.join("verb-form-vocab.txt").exists()
}

/// True when a local STT model only transcribes English (catalog models,
/// quantized `.en-*` variants, and Hugging Face `.en.bin` downloads).
pub fn is_english_only_model(model_id: &str) -> bool {
    let id = model_id.trim().to_ascii_lowercase();
    id.ends_with(".en")
        || id.ends_with("-en")
        || id.contains(".en.")
        || id.contains(".en-")
        || id == "parakeet-tdt-0.6b-v2"
        || id.starts_with("moonshine")
        || id.starts_with("distil-")
}

#[cfg(test)]
mod english_model_tests {
    use super::is_english_only_model;

    #[test]
    fn recognizes_english_only_catalog_quantized_and_hf_models() {
        for id in [
            "tiny.en",
            "base.en",
            "small.en-q5_1",
            "hf--ggerganov--whisper.cpp--ggml-small.en.bin",
            "parakeet-tdt-0.6b-v2",
            "moonshine-base-en",
            "moonshine-tiny-en",
            "distil-large-v3.5",
        ] {
            assert!(is_english_only_model(id), "expected English-only: {id}");
        }
        for id in [
            "base",
            "small",
            "large-v3-turbo",
            "parakeet-tdt-0.6b-v3",
            "sense-voice-small",
            "bangla-small",
            "hf--ggerganov--whisper.cpp--ggml-small.bin",
        ] {
            assert!(!is_english_only_model(id), "expected multilingual: {id}");
        }
    }
}


