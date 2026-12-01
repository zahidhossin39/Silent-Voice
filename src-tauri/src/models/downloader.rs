use super::registry;
use futures_util::StreamExt;
use serde::Serialize;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Emitter};

// CoEdIT-large grammar model, INT8 ONNX. Hosted on Hugging Face — upload the
// three files from coedit-work/coedit_onnx/ to this repo (see release notes).
// If the HF username differs from the GitHub one, update the repo path here.
const PUNCT_URL: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/punctuation-models/sherpa-onnx-online-punct-en-2024-08-06.tar.bz2";
const VAD_URL: &str =
    "https://huggingface.co/onnx-community/silero-vad/resolve/main/onnx/model.onnx";
const COEDIT_ENCODER_URL: &str = "https://huggingface.co/Zaid-Hossain/coedit-large-int8-onnx/resolve/main/encoder_model_int8.onnx";
const COEDIT_DECODER_URL: &str = "https://huggingface.co/Zaid-Hossain/coedit-large-int8-onnx/resolve/main/decoder_model_int8.onnx";
const COEDIT_TOKENIZER_URL: &str = "https://huggingface.co/Zaid-Hossain/coedit-large-int8-onnx/resolve/main/tokenizer.json";
const GECTOR_BASE_URL: &str =
    "https://huggingface.co/Zaid-Hossain/gector-roberta-onnx/resolve/main/";

#[derive(Default, Debug)]
pub struct DownloadStopFlag {
    pub stop: AtomicBool,
    pub cancel: AtomicBool,
}

#[derive(Serialize, Clone)]
pub struct DownloadProgress {
    pub model_id: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub status: String, // "downloading" | "downloaded" | "paused" | "cancelled" | "error"
    pub error: Option<String>,
}

/// Reject an id/filename that could escape its target directory before it's
/// ever joined into a path. Model/voice ids and archive filenames are simple
/// slugs (e.g. "ggml-tiny.bin", "moonshine-base", "kokoro-en"); a path
/// separator, a `..`, or an absolute/drive-qualified path is never legitimate
/// and is the only way these frontend-supplied strings could write or delete
/// outside the app's own data dirs.
fn safe_id(id: &str) -> Result<(), String> {
    use std::path::{Component, Path};
    if id.is_empty() {
        return Err("empty model id".into());
    }
    // `\` is not a separator on non-Windows, so components() wouldn't flag it —
    // reject both separators explicitly, then require every component be Normal
    // (rules out `..`, absolute roots, and Windows drive prefixes).
    if id.contains('/')
        || id.contains('\\')
        || Path::new(id)
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(format!("invalid model id: {id}"));
    }
    Ok(())
}

/// True only if a tar entry's (already top-stripped) relative path is made purely
/// of Normal components — no `..` (ParentDir), absolute root, or Windows drive
/// prefix that could climb out of the extraction dir.
fn rel_is_safe(rel: &std::path::Path) -> bool {
    rel.components()
        .all(|c| matches!(c, std::path::Component::Normal(_)))
}

/// Download a Whisper GGML model from `url` to the models directory.
pub async fn download_model(
    app: AppHandle,
    model_id: String,
    url: String,
    file_name: String,
    stop_flag: Option<&DownloadStopFlag>,
) -> Result<bool, String> {
    safe_id(&file_name)?;
    registry::ensure_dirs().map_err(|e| e.to_string())?;
    let dest = registry::models_dir().join(&file_name);
    download_to(app, model_id, url, dest, stop_flag).await
}

/// Download an LLM GGUF model to the llm directory (stored as <id>.gguf).
pub async fn download_llm_model(
    app: AppHandle,
    model_id: String,
    url: String,
    stop_flag: Option<&DownloadStopFlag>,
) -> Result<bool, String> {
    safe_id(&model_id)?;
    registry::ensure_dirs().map_err(|e| e.to_string())?;
    let dest = registry::llm_model_path(&model_id);
    download_to(app, model_id, url, dest, stop_flag).await
}

pub fn delete_llm_model(model_id: &str) -> Result<(), String> {
    safe_id(model_id)?;
    let path = registry::llm_model_path(model_id);
    if path.exists() {
        std::fs::remove_file(&path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Download a TTS voice.
///
/// Piper voice (url_json non-empty): the .onnx model (with progress events)
/// plus its small .onnx.json config. Progress is reported against the .onnx
/// size — the JSON is a few KB and fetched after.
///
/// Sherpa voice (url_json EMPTY): url_onnx is a .tar.bz2 archive whose top-level
/// folder name equals `voice_id` (that's how k2-fsa distributes them). We
/// download it, extract into the tts dir with native bzip2+tar, and delete the archive.
pub async fn download_tts_model(
    app: AppHandle,
    voice_id: String,
    url_onnx: String,
    url_json: String,
    stop_flag: Option<&DownloadStopFlag>,
) -> Result<bool, String> {
    safe_id(&voice_id)?;
    registry::ensure_dirs().map_err(|e| e.to_string())?;

    if url_json.ends_with("tokens.txt") {
        // Sherpa two-file voice (e.g. MMS conversions): url_onnx → dir/model.onnx,
        // url_json → dir/tokens.txt. No archive involved.
        let dir = registry::sherpa_voice_dir(&voice_id);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let client = reqwest::Client::builder()
            .user_agent("SilentVoice/0.1.6 (+https://github.com/zahidhossin39/Silent-Voice)")
            .build()
            .map_err(|e| e.to_string())?;
        let tokens = client.get(&url_json)
            .send()
            .await
            .map_err(|e| e.to_string())?
            .error_for_status()
            .map_err(|e| e.to_string())?
            .bytes()
            .await
            .map_err(|e| e.to_string())?;
        std::fs::write(dir.join("tokens.txt"), &tokens).map_err(|e| e.to_string())?;
        return download_to(app, voice_id, url_onnx, dir.join("model.onnx"), stop_flag).await;
    }

    if url_json.is_empty() {
        // Sherpa archive path.
        let archive = registry::tts_models_dir().join(format!("{voice_id}.tar.bz2"));
        if !download_to(app.clone(), voice_id.clone(), url_onnx, archive.clone(), stop_flag).await? {
            return Ok(false);
        }

        extract_tar_bz2(archive, registry::tts_models_dir(), false).await?;
        if registry::sherpa_voice_model(&voice_id).is_none() {
            return Err("voice archive did not contain the expected files".into());
        }
        return Ok(true);
    }

    // Piper pair path. Config first (tiny) — if it fails we haven't wasted a
    // big download.
    let client = reqwest::Client::builder()
        .user_agent("SilentVoice/0.1.6 (+https://github.com/zahidhossin39/Silent-Voice)")
        .build()
        .map_err(|e| e.to_string())?;
    let json = client.get(&url_json)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?
        .bytes()
        .await
        .map_err(|e| e.to_string())?;
    std::fs::write(registry::tts_config_path(&voice_id), &json).map_err(|e| e.to_string())?;

    download_to(app, voice_id.clone(), url_onnx, registry::tts_model_path(&voice_id), stop_flag).await
}

pub fn delete_tts_model(voice_id: &str) -> Result<(), String> {
    safe_id(voice_id)?;
    // Sherpa voice = a whole directory.
    let dir = registry::sherpa_voice_dir(voice_id);
    if dir.is_dir() {
        std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
    }
    for path in [
        registry::tts_model_path(voice_id),
        registry::tts_config_path(voice_id),
    ] {
        if path.exists() {
            std::fs::remove_file(&path).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Extract a `.tar.bz2` into `dest` on a blocking thread using native Rust
/// decompressors (bzip2 + tar), then delete the archive. `strip_top_folder` drops
/// the archive's own top-level directory so files land directly in `dest`.
/// Shared by the sherpa TTS-voice and STT-model download paths.
async fn extract_tar_bz2(
    archive: std::path::PathBuf,
    dest: std::path::PathBuf,
    strip_top_folder: bool,
) -> Result<(), String> {
    let archive_path = archive.clone();
    let dest_path = dest.clone();
    let res = tokio::task::spawn_blocking(move || -> Result<(), String> {
        let file = std::fs::File::open(&archive_path)
            .map_err(|e| format!("cannot open archive: {e}"))?;
        let decompressor = bzip2::read::BzDecoder::new(std::io::BufReader::new(file));
        let mut tar_archive = tar::Archive::new(decompressor);

        for entry_res in tar_archive.entries().map_err(|e| format!("invalid tar archive: {e}"))? {
            let mut entry = entry_res.map_err(|e| format!("corrupted tar entry: {e}"))?;
            let path = entry.path().map_err(|e| format!("invalid entry path: {e}"))?.into_owned();

            let rel = if strip_top_folder {
                // Some archives prefix every entry with "./"; skip it so the
                // real top folder is the one stripped.
                let mut components = path.components();
                if path.starts_with(".") {
                    components.next();
                }
                components.next();
                let subpath = components.as_path();
                if subpath.as_os_str().is_empty() {
                    continue;
                }
                subpath.to_path_buf()
            } else {
                path.clone()
            };

            // Prevent Zip Slip: reject any entry whose relative path isn't made
            // purely of Normal components. `starts_with` alone is NOT enough —
            // it's lexical, so `dest/../../evil` still "starts with" dest.
            if !rel_is_safe(&rel) {
                continue;
            }
            // A link could point outside `dest`, and a later entry written
            // "through" it would land there too (review #43). Model archives
            // never need links, so skip them.
            let kind = entry.header().entry_type();
            if kind.is_symlink() || kind.is_hard_link() {
                continue;
            }
            let target_path = dest_path.join(&rel);

            if entry.header().entry_type().is_dir() {
                std::fs::create_dir_all(&target_path).map_err(|e| e.to_string())?;
            } else {
                if let Some(parent) = target_path.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                entry.unpack(&target_path).map_err(|e| format!("failed unpacking {}: {e}", target_path.display()))?;
            }
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?;

    let _ = std::fs::remove_file(&archive);

    res
}

/// Download a sherpa STT model (Moonshine / Parakeet): a `.tar.bz2` whose top-level
/// folder is the k2-fsa release name. We fetch it, extract with native bzip2+tar,
/// and strip the archive's own top folder so the files land directly in models_dir()/<model_id>/.
pub async fn download_stt_archive(
    app: AppHandle,
    model_id: String,
    url: String,
    stop_flag: Option<&DownloadStopFlag>,
) -> Result<bool, String> {
    safe_id(&model_id)?;
    registry::ensure_dirs().map_err(|e| e.to_string())?;
    let dest_dir = registry::stt_model_dir(&model_id);
    let archive = registry::models_dir().join(format!("{model_id}.tar.bz2"));

    if !download_to(app.clone(), model_id.clone(), url, archive.clone(), stop_flag).await? {
        return Ok(false);
    }

    std::fs::create_dir_all(&dest_dir).map_err(|e| e.to_string())?;
    extract_tar_bz2(archive, dest_dir, true).await?;
    if !registry::sherpa_stt_installed(&model_id) {
        return Err("model archive did not contain the expected files".into());
    }
    Ok(true)
}

/// Download a llama-server speech model (Qwen3-ASR): its audio `mmproj` GGUF,
/// then the model GGUF, into models_dir()/<model_id>/ under their own names.
pub async fn download_llama_asr(
    app: AppHandle,
    model_id: String,
    model_url: String,
    mmproj_url: String,
    stop_flag: Option<&DownloadStopFlag>,
) -> Result<bool, String> {
    safe_id(&model_id)?;
    let dir = registry::stt_model_dir(&model_id);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    for url in [mmproj_url, model_url] {
        let name = url.split('?').next().unwrap_or_default().rsplit('/').next().unwrap_or_default().to_string();
        safe_id(&name)?;
        let dest = dir.join(&name);
        if !dest.exists() && !download_to(app.clone(), model_id.clone(), url, dest, stop_flag).await? {
            return Ok(false);
        }
    }
    if !registry::sherpa_stt_installed(&model_id) {
        return Err("the model files did not download completely".into());
    }
    Ok(true)
}

pub async fn download_vad_model(app: AppHandle, stop_flag: Option<&DownloadStopFlag>) -> Result<bool, String> {
    registry::ensure_dirs().map_err(|e| e.to_string())?;
    let dir = registry::vad_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    if !dir.join("silero_vad.onnx").exists()
        && !download_to(app.clone(), "vad".into(), VAD_URL.into(), dir.join("silero_vad.onnx"), stop_flag).await?
    {
        return Ok(false);
    }
    if registry::punct_installed() {
        return Ok(true);
    }
    // The archive also carries the fp32 model (30 MB); only int8 + vocab are used.
    let archive = dir.join("punct.tar.bz2");
    if !download_to(app, "vad".into(), PUNCT_URL.into(), archive.clone(), stop_flag).await? {
        return Ok(false);
    }
    let punct = registry::punct_dir();
    let _ = std::fs::remove_dir_all(&punct); // leftovers of a failed extract
    std::fs::create_dir_all(&punct).map_err(|e| e.to_string())?;
    extract_tar_bz2(archive, punct.clone(), true).await?;
    let _ = std::fs::remove_file(punct.join("model.onnx"));
    if !registry::punct_installed() {
        return Err("punctuation archive did not contain the expected files".into());
    }
    Ok(true)
}

const SEGMENTATION_URL: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-segmentation-models/sherpa-onnx-pyannote-segmentation-3-0.tar.bz2";
/// CAM++ (3D-Speaker, Apache-2.0): on two real calls it told voices apart
/// better than titanet-small, at 28 MB instead of 40.
const VOICE_URL: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx";

/// The two speaker models (~35 MB download, 30 MB on disk).
pub async fn download_diarize_model(app: AppHandle, stop_flag: Option<&DownloadStopFlag>) -> Result<bool, String> {
    registry::ensure_dirs().map_err(|e| e.to_string())?;
    let dir = registry::diarize_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let voice = dir.join(crate::system::diarize::VOICE_MODEL);
    if !voice.exists() && !download_to(app.clone(), "speakers".into(), VOICE_URL.into(), voice, stop_flag).await? {
        return Ok(false);
    }
    let _ = std::fs::remove_file(dir.join("embedding.onnx")); // titanet, used before CAM++
    if registry::diarize_installed() {
        return Ok(true);
    }
    let archive = dir.join("segmentation.tar.bz2");
    if !download_to(app, "speakers".into(), SEGMENTATION_URL.into(), archive.clone(), stop_flag).await? {
        return Ok(false);
    }
    let seg = dir.join("seg");
    let _ = std::fs::remove_dir_all(&seg); // leftovers of a failed extract
    std::fs::create_dir_all(&seg).map_err(|e| e.to_string())?;
    extract_tar_bz2(archive.clone(), seg.clone(), true).await?;
    let _ = std::fs::remove_file(&archive);
    std::fs::rename(seg.join("model.int8.onnx"), dir.join("segmentation.int8.onnx")).map_err(|_| "segmentation archive did not contain the expected files".to_string())?;
    let _ = std::fs::remove_dir_all(&seg);
    Ok(registry::diarize_installed())
}

pub fn delete_diarize_model() -> Result<(), String> {
    let dir = registry::diarize_dir();
    if dir.is_dir() {
        std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn delete_vad_model() -> Result<(), String> {
    let dir = registry::vad_dir();
    if dir.is_dir() {
        std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub async fn download_coedit_model(app: AppHandle, stop_flag: Option<&DownloadStopFlag>) -> Result<bool, String> {
    registry::ensure_dirs().map_err(|e| e.to_string())?;
    let dir = registry::coedit_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    for (name, url) in [
        ("encoder_model_int8.onnx", COEDIT_ENCODER_URL),
        ("decoder_model_int8.onnx", COEDIT_DECODER_URL),
        ("tokenizer.json", COEDIT_TOKENIZER_URL),
    ] {
        if !download_to(app.clone(), "coedit".into(), url.into(), dir.join(name), stop_flag).await? {
            return Ok(false);
        }
    }
    Ok(true)
}

pub fn delete_coedit_model() -> Result<(), String> {
    let dir = registry::coedit_dir();
    if dir.is_dir() { std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?; }
    Ok(())
}

pub async fn download_gector_model(app: AppHandle, variant: String, stop_flag: Option<&DownloadStopFlag>) -> Result<bool, String> {
    registry::ensure_dirs().map_err(|e| e.to_string())?;
    let dir = registry::gector_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;

    // Both variants present would be ~630MB on disk and gector_model_path would silently prefer fp32, so the user's choice would not take effect.
    match variant.as_str() {
        "int8" => {
            let _ = std::fs::remove_file(dir.join("gector.onnx"));
            let _ = std::fs::remove_file(dir.join("gector.onnx.data"));
        }
        "fp32" => {
            let _ = std::fs::remove_file(dir.join("gector-int8.onnx"));
        }
        _ => return Err(format!("unknown gector variant: {variant}")),
    }

    let mut files = match variant.as_str() {
        "int8" => vec!["gector-int8.onnx"],
        "fp32" => vec!["gector.onnx", "gector.onnx.data"],
        _ => unreachable!(),
    };
    files.extend(["tokenizer.json", "labels.txt", "verb-form-vocab.txt"]);

    for name in files {
        if !download_to(
            app.clone(),
            "gector".into(),
            format!("{GECTOR_BASE_URL}{name}"),
            dir.join(name),
            stop_flag,
        )
        .await? {
            return Ok(false);
        }
    }
    Ok(true)
}

pub fn delete_gector_model() -> Result<(), String> {
    let dir = registry::gector_dir();
    if dir.is_dir() {
        std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The folder whose `.part` files belong to `model_id`, for downloads that save
/// under their own file names there (several files, or names from the URL).
fn part_dir(model_id: &str) -> Option<std::path::PathBuf> {
    match model_id {
        "vad" => Some(registry::vad_dir()),
        "coedit" => Some(registry::coedit_dir()),
        "gector" => Some(registry::gector_dir()),
        "speakers" => Some(registry::diarize_dir()),
        id if registry::stt_engine(id) == registry::SttEngine::LlamaAsr => Some(registry::stt_model_dir(id)),
        _ => None,
    }
}

pub fn clean_part_and_emit_cancelled(app: &AppHandle, model_id: &str) {
    // Cancelling an already-PAUSED download has no live transfer to stop, so the
    // dest path is gone with it — the .part has to be found by name across every
    // track that could have produced this model_id.
    let mut candidate_parts = vec![
        registry::models_dir().join(format!("ggml-{model_id}.bin.part")),
        registry::models_dir().join(format!("{model_id}.part")),
        registry::models_dir().join(format!("{model_id}.tar.bz2.part")),
        registry::llm_model_path(model_id).with_file_name(format!("{model_id}.gguf.part")),
        registry::tts_models_dir().join(format!("{model_id}.onnx.part")),
        registry::tts_models_dir().join(format!("{model_id}.tar.bz2.part")),
        registry::sherpa_voice_dir(model_id).join("model.onnx.part"),
    ];

    if let Some(dir) = part_dir(model_id) {
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for e in entries.flatten() {
                let p = e.path();
                if p.extension().is_some_and(|x| x == "part") {
                    candidate_parts.push(p);
                }
            }
        }
    }

    for p in candidate_parts {
        drop_part(&p);
    }

    emit(
        app,
        DownloadProgress {
            model_id: model_id.to_string(),
            downloaded_bytes: 0,
            total_bytes: 0,
            status: "cancelled".into(),
            error: None,
        },
    );
}

/// Stream `url` to `dest` with resume support, emitting `download://progress` events. §4 / §14.
pub async fn download_to(
    app: AppHandle,
    model_id: String,
    url: String,
    dest: std::path::PathBuf,
    stop_flag: Option<&DownloadStopFlag>,
) -> Result<bool, String> {
    let mut last_downloaded = 0u64;
    let mut last_total = 0u64;

    let res = fetch_to_file(&url, &dest, stop_flag, |downloaded, total| {
        last_downloaded = downloaded;
        last_total = total;
        emit(
            &app,
            DownloadProgress {
                model_id: model_id.clone(),
                downloaded_bytes: downloaded,
                total_bytes: total,
                status: "downloading".into(),
                error: None,
            },
        );
    })
    .await;

    match res {
        Ok(()) => {
            let size = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
            emit(
                &app,
                DownloadProgress {
                    model_id,
                    downloaded_bytes: size,
                    total_bytes: size,
                    status: "downloaded".into(),
                    error: None,
                },
            );
            // Returns true if downloaded to completion, false if stopped early (paused/cancelled)
            Ok(true)
        }
        Err(ref e) if e == "__paused__" => {
            let tmp = part_path(&dest);
            let size = std::fs::metadata(&tmp).map(|m| m.len()).unwrap_or(last_downloaded);
            emit(
                &app,
                DownloadProgress {
                    model_id,
                    downloaded_bytes: size,
                    total_bytes: last_total,
                    status: "paused".into(),
                    error: None,
                },
            );
            Ok(false)
        }
        Err(ref e) if e == "__cancelled__" => {
            let tmp = part_path(&dest);
            drop_part(&tmp);
            emit(
                &app,
                DownloadProgress {
                    model_id,
                    downloaded_bytes: 0,
                    total_bytes: 0,
                    status: "cancelled".into(),
                    error: None,
                },
            );
            Ok(false)
        }
        Err(e) => Err(e),
    }
}

fn part_path(dest: &std::path::Path) -> std::path::PathBuf {
    let mut tmp_name = dest.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(".part");
    dest.with_file_name(tmp_name)
}

/// Where a `.part` came from: its URL, then the server's ETag (may be empty).
/// Two repos can share a file name ("model.gguf"), so a `.part` is only
/// continued from the same URL, and with `If-Range` so a changed file
/// restarts instead of getting a mismatched tail.
fn source_path(tmp: &std::path::Path) -> std::path::PathBuf {
    let mut n = tmp.file_name().unwrap_or_default().to_os_string();
    n.push(".src");
    tmp.with_file_name(n)
}

/// The `.part`'s ETag if it may be continued from `url`; otherwise the
/// `.part` is deleted (a leftover from another URL, or one older than this
/// note, can't be trusted) and None.
fn resumable_etag(tmp: &std::path::Path, url: &str) -> Option<String> {
    let note = std::fs::read_to_string(source_path(tmp)).unwrap_or_default();
    let mut lines = note.lines();
    if tmp.exists() && lines.next() == Some(url) {
        return Some(lines.next().unwrap_or_default().to_string());
    }
    drop_part(tmp);
    None
}

fn drop_part(tmp: &std::path::Path) {
    let _ = std::fs::remove_file(tmp);
    let _ = std::fs::remove_file(source_path(tmp));
}

/// The actual transport: resume-aware, retrying, size-verified fetch of `url`
/// into `dest`. Kept free of `AppHandle` so it is testable without a Tauri
/// runtime — progress is reported through `on_progress(downloaded, total)`.
async fn fetch_to_file(
    url: &str,
    dest: &std::path::Path,
    stop_flag: Option<&DownloadStopFlag>,
    on_progress: impl FnMut(u64, u64),
) -> Result<(), String> {
    fetch_to_file_with(url, dest, stop_flag, STALL_AFTER, on_progress).await
}

/// No bytes for this long = the connection is dead even if it never closed
/// (Wi-Fi switch, sleep): give up on it and retry from where we were.
const STALL_AFTER: std::time::Duration = std::time::Duration::from_secs(30);

enum Waited<T> {
    Got(T),
    Stopped,
    Stalled,
}

/// Await `fut`, but look at the Pause/Cancel flag every 250 ms and give up
/// after `limit`. Without this a stalled connection blocked forever: the flag
/// was only read between chunks, and no chunk ever came.
async fn wait_for<T>(fut: impl std::future::Future<Output = T>, stop_flag: Option<&DownloadStopFlag>, limit: std::time::Duration) -> Waited<T> {
    tokio::pin!(fut);
    let began = std::time::Instant::now();
    loop {
        if let Ok(v) = tokio::time::timeout(std::time::Duration::from_millis(250), &mut fut).await {
            return Waited::Got(v);
        }
        if stop_flag.is_some_and(|f| f.stop.load(Ordering::Relaxed)) {
            return Waited::Stopped;
        }
        if began.elapsed() >= limit {
            return Waited::Stalled;
        }
    }
}

fn stopped(flag: Option<&DownloadStopFlag>) -> String {
    if flag.is_some_and(|f| f.cancel.load(Ordering::Relaxed)) { "__cancelled__" } else { "__paused__" }.into()
}

async fn fetch_to_file_with(
    url: &str,
    dest: &std::path::Path,
    stop_flag: Option<&DownloadStopFlag>,
    stall_after: std::time::Duration,
    mut on_progress: impl FnMut(u64, u64),
) -> Result<(), String> {
    let tmp = part_path(dest);

    let client = reqwest::Client::builder()
        .user_agent("SilentVoice/0.1.6 (+https://github.com/zahidhossin39/Silent-Voice)")
        .connect_timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())?;

    for attempt in 1..=4 {
        if let Some(flag) = stop_flag {
            if flag.stop.load(Ordering::Relaxed) {
                if flag.cancel.load(Ordering::Relaxed) {
                    return Err("__cancelled__".into());
                } else {
                    return Err("__paused__".into());
                }
            }
        }

        let etag = resumable_etag(&tmp, url);
        let resume_from = std::fs::metadata(&tmp).map(|m| m.len()).unwrap_or(0);

        let mut req = client.get(url);
        if resume_from > 0 {
            req = req.header("Range", format!("bytes={resume_from}-"));
            // Changed since the .part began: the server sends it whole (200).
            if let Some(tag) = etag.filter(|t| !t.is_empty()) {
                req = req.header("If-Range", tag);
            }
        }

        let sent = match wait_for(req.send(), stop_flag, stall_after).await {
            Waited::Got(r) => r.map_err(|e| e.to_string()),
            Waited::Stopped => return Err(stopped(stop_flag)),
            Waited::Stalled => Err(format!("the server sent no reply for {} s", stall_after.as_secs())),
        };
        let resp = match sent {
            Ok(r) => r,
            Err(e) => {
                if attempt < 4 {
                    tokio::time::sleep(std::time::Duration::from_secs(2 * attempt as u64)).await;
                    continue;
                }
                return Err(e.to_string());
            }
        };

        if resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS && attempt < 4 {
            tokio::time::sleep(std::time::Duration::from_secs(2 * attempt as u64)).await;
            continue;
        }

        // 416 means our .part is longer than the file the server now has (it was
        // replaced, or the leftover belongs to a different build). Resuming can
        // never recover from that, and keeping the .part would make every future
        // attempt fail the same way — so drop it and restart from scratch.
        if resp.status() == reqwest::StatusCode::RANGE_NOT_SATISFIABLE && resume_from > 0 {
            drop_part(&tmp);
            if attempt < 4 {
                continue;
            }
            return Err("stale partial download; please try again".into());
        }

        let resp = resp.error_for_status().map_err(|e| e.to_string())?;

        let status = resp.status();
        let (mut file, mut downloaded) =
            if resume_from > 0 && status == reqwest::StatusCode::PARTIAL_CONTENT {
                let f = std::fs::OpenOptions::new()
                    .append(true)
                    .open(&tmp)
                    .map_err(|e| e.to_string())?;
                (f, resume_from)
            } else {
                // A 200 reply to a Range request means the server ignored it, so appending would corrupt the file by duplicating the leading bytes.
                let f = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
                // Only strong ETags work with If-Range; a weak one is never sent back.
                let tag = resp.headers().get(reqwest::header::ETAG).and_then(|v| v.to_str().ok()).filter(|t| !t.starts_with("W/")).unwrap_or("");
                std::fs::write(source_path(&tmp), format!("{url}\n{tag}\n")).map_err(|e| e.to_string())?;
                (f, 0)
            };

        let total = if status == reqwest::StatusCode::PARTIAL_CONTENT {
            resume_from + resp.content_length().unwrap_or(0)
        } else {
            resp.content_length().unwrap_or(0)
        };

        let mut stream = resp.bytes_stream();
        let mut stream_err: Option<String> = None;
        let mut last_emit = downloaded;

        loop {
            let next = match wait_for(stream.next(), stop_flag, stall_after).await {
                Waited::Got(n) => n,
                Waited::Stopped => {
                    let _ = file.flush();
                    return Err(stopped(stop_flag));
                }
                Waited::Stalled => {
                    stream_err = Some(format!("no data for {} s", stall_after.as_secs()));
                    break;
                }
            };
            let Some(chunk) = next else { break };
            if stop_flag.is_some_and(|f| f.stop.load(Ordering::Relaxed)) {
                let _ = file.flush();
                return Err(stopped(stop_flag));
            }

            let chunk = match chunk {
                Ok(c) => c,
                Err(e) => {
                    stream_err = Some(e.to_string());
                    break;
                }
            };

            if let Err(e) = file.write_all(&chunk) {
                stream_err = Some(e.to_string());
                break;
            }

            downloaded += chunk.len() as u64;

            // Throttle events to ~every 1 MB to avoid flooding the UI.
            if downloaded - last_emit > 1_000_000 {
                last_emit = downloaded;
                on_progress(downloaded, total);
            }
        }

        if stream_err.is_none() {
            if let Err(e) = file.flush() {
                stream_err = Some(e.to_string());
            }
        }
        drop(file);

        if let Some(err) = stream_err {
            if attempt < 4 {
                tokio::time::sleep(std::time::Duration::from_secs(2 * attempt as u64)).await;
                continue;
            }
            return Err(err);
        }

        let actual_len = std::fs::metadata(&tmp).map(|m| m.len()).unwrap_or(0);
        if total > 0 && actual_len != total {
            if attempt < 4 {
                tokio::time::sleep(std::time::Duration::from_secs(2 * attempt as u64)).await;
                continue;
            } else {
                drop_part(&tmp);
                return Err(format!(
                    "download truncated: expected {total} bytes, got {actual_len}"
                ));
            }
        }

        std::fs::rename(&tmp, dest).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_file(source_path(&tmp));
        return Ok(());
    }

    // Unreachable: the final attempt always either returns Ok or Err above.
    Err("download failed".into())
}

pub fn delete_model(model_id: &str) -> Result<(), String> {
    safe_id(model_id)?;
    // Sherpa STT models (Moonshine) are a whole directory; Whisper models are a
    // single ggml .bin file. A whisper id never names a directory, so checking
    // both is safe.
    let dir = registry::stt_model_dir(model_id);
    if dir.is_dir() {
        std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
    }
    let path = registry::model_path(model_id);
    if path.exists() {
        std::fs::remove_file(&path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn emit<R: tauri::Runtime>(app: &AppHandle<R>, payload: DownloadProgress) {
    let _ = app.emit("download://progress", payload);
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    // Review #56: cancelling a paused speaker-model or Qwen3-ASR download left its .part files.
    #[test]
    fn a_cancelled_paused_download_sweeps_its_own_folder() {
        assert_eq!(part_dir("speakers"), Some(registry::diarize_dir()));
        assert_eq!(part_dir("qwen3-asr-0.6b"), Some(registry::stt_model_dir("qwen3-asr-0.6b")));
        assert_eq!(part_dir("vad"), Some(registry::vad_dir()));
        assert_eq!(part_dir("base.en"), None, "single-file models are found by name");
    }

    const TOTAL: usize = 1000;

    fn body() -> Vec<u8> {
        (0..TOTAL).map(|i| (i % 251) as u8).collect()
    }

    /// How the fake server should answer one request.
    #[derive(Clone, Copy)]
    enum Reply {
        /// Honour Range with a 206, or send the whole body with a 200.
        Serve,
        /// Claim the full length but send half the bytes and hang up — this is
        /// what a dropped connection mid-download looks like to the client.
        Truncated,
        /// Reject the Range (what a real server does when our .part is longer
        /// than the file it currently has).
        Range416,
        /// Send half the bytes, then go silent with the connection still open:
        /// a stall (Wi-Fi switch, sleep), which never ends on its own.
        Stall,
    }

    /// The file's version, as a real server's ETag.
    const ETAG: &str = "\"v1\"";

    /// Serve `replies.len()` sequential requests on an ephemeral port, then stop.
    async fn spawn_server(replies: Vec<Reply>) -> u16 {
        spawn_logged(replies).await.0
    }

    /// Same, plus the byte each served request started from (0 = from scratch).
    async fn spawn_logged(replies: Vec<Reply>) -> (u16, std::sync::Arc<std::sync::Mutex<Vec<usize>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let served = log.clone();
        tokio::spawn(async move {
            for reply in replies {
                let Ok((mut sock, _)) = listener.accept().await else { return };

                let mut req = Vec::new();
                let mut buf = [0u8; 1024];
                while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                    match sock.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => req.extend_from_slice(&buf[..n]),
                    }
                }
                let text = String::from_utf8_lossy(&req).to_lowercase();
                let start: usize = text
                    .split("range: bytes=")
                    .nth(1)
                    .and_then(|r| r.split('-').next())
                    .and_then(|n| n.trim().parse().ok())
                    .unwrap_or(0);
                // If-Range with another version: the file changed, send it whole.
                let if_range = text.split("if-range: ").nth(1).and_then(|r| r.lines().next()).map(str::trim);
                let start = if if_range.is_some_and(|t| t != ETAG) { 0 } else { start };
                served.lock().unwrap().push(start);

                let full = body();
                let _ = match reply {
                    Reply::Range416 if start > 0 => {
                        sock.write_all(
                            format!(
                                "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{TOTAL}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            )
                            .as_bytes(),
                        )
                        .await
                    }
                    Reply::Stall => {
                        let head = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {TOTAL}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n"
                        );
                        let _ = sock.write_all(head.as_bytes()).await;
                        let _ = sock.write_all(&full[..TOTAL / 2]).await;
                        let _ = sock.flush().await;
                        // Hold the socket open, silent, past every test's patience.
                        tokio::spawn(async move {
                            tokio::time::sleep(std::time::Duration::from_secs(120)).await;
                            drop(sock);
                        });
                        continue;
                    }
                    Reply::Truncated => {
                        let remaining = TOTAL - start;
                        let head = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {remaining}\r\nAccept-Ranges: bytes\r\nETag: {ETAG}\r\nConnection: close\r\n\r\n"
                        );
                        let _ = sock.write_all(head.as_bytes()).await;
                        sock.write_all(&full[start..start + remaining / 2]).await
                    }
                    _ if start > 0 && start < TOTAL => {
                        let last = TOTAL - 1;
                        let head = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {start}-{last}/{TOTAL}\r\nAccept-Ranges: bytes\r\nETag: {ETAG}\r\nConnection: close\r\n\r\n",
                            TOTAL - start
                        );
                        let _ = sock.write_all(head.as_bytes()).await;
                        sock.write_all(&full[start..]).await
                    }
                    _ => {
                        let head = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {TOTAL}\r\nAccept-Ranges: bytes\r\nETag: {ETAG}\r\nConnection: close\r\n\r\n"
                        );
                        let _ = sock.write_all(head.as_bytes()).await;
                        sock.write_all(&full).await
                    }
                };
                let _ = sock.shutdown().await;
            }
        });
        (port, log)
    }

    /// A unique dest path per test so they can run in parallel.
    fn dest_for(name: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("sv-dl-test-{name}.bin"));
        let _ = std::fs::remove_file(&p);
        drop_part(&part_of(&p));
        p
    }

    /// A leftover `.part` holding `bytes`, noted as coming from `url` at `etag`.
    fn leftover(dest: &std::path::Path, bytes: &[u8], url: &str, etag: &str) {
        std::fs::write(part_of(dest), bytes).unwrap();
        std::fs::write(source_path(&part_of(dest)), format!("{url}\n{etag}\n")).unwrap();
    }

    #[tokio::test]
    async fn a_part_from_another_url_is_never_continued() {
        let dest = dest_for("other-url");
        let (port, served) = spawn_logged(vec![Reply::Serve]).await;
        // Same file name, another repo: its first 400 bytes are not this file's.
        leftover(&dest, &[7u8; 400], "https://huggingface.co/other/repo/resolve/main/model.bin", ETAG);
        fetch_to_file(&format!("http://127.0.0.1:{port}/model.bin"), &dest, None, |_, _| {}).await.unwrap();
        assert_eq!(*served.lock().unwrap(), vec![0], "started from scratch");
        assert_eq!(std::fs::read(&dest).unwrap(), body());
        assert!(!source_path(&part_of(&dest)).exists(), "the note goes with the .part");
        let _ = std::fs::remove_file(&dest);
    }

    #[tokio::test]
    async fn a_part_with_no_note_is_never_continued() {
        let dest = dest_for("no-note");
        let (port, served) = spawn_logged(vec![Reply::Serve]).await;
        std::fs::write(part_of(&dest), [7u8; 400]).unwrap(); // from before notes existed
        fetch_to_file(&format!("http://127.0.0.1:{port}/model.bin"), &dest, None, |_, _| {}).await.unwrap();
        assert_eq!(*served.lock().unwrap(), vec![0]);
        assert_eq!(std::fs::read(&dest).unwrap(), body());
        let _ = std::fs::remove_file(&dest);
    }

    #[tokio::test]
    async fn a_file_changed_on_the_server_is_fetched_whole() {
        let dest = dest_for("changed");
        let (port, served) = spawn_logged(vec![Reply::Serve]).await;
        let url = format!("http://127.0.0.1:{port}/model.bin");
        leftover(&dest, &[7u8; 400], &url, "\"v0\""); // began at an older version
        fetch_to_file(&url, &dest, None, |_, _| {}).await.unwrap();
        assert_eq!(*served.lock().unwrap(), vec![0], "If-Range made the server send it whole");
        assert_eq!(std::fs::read(&dest).unwrap(), body());
        let _ = std::fs::remove_file(&dest);
    }

    fn part_of(dest: &std::path::Path) -> std::path::PathBuf {
        let mut n = dest.file_name().unwrap().to_os_string();
        n.push(".part");
        dest.with_file_name(n)
    }

    async fn run(replies: Vec<Reply>, dest: &std::path::Path) -> Result<(), String> {
        let port = spawn_server(replies).await;
        let url = format!("http://127.0.0.1:{port}/model.bin");
        fetch_to_file(&url, dest, None, |_, _| {}).await
    }

    #[tokio::test]
    async fn a_stalled_connection_is_dropped_and_the_download_resumes() {
        let dest = dest_for("stall");
        let port = spawn_server(vec![Reply::Stall, Reply::Serve]).await;
        let url = format!("http://127.0.0.1:{port}/model.bin");
        let t0 = std::time::Instant::now();
        let got = fetch_to_file_with(&url, &dest, None, std::time::Duration::from_millis(500), |_, _| {}).await;
        assert_eq!(got, Ok(()));
        assert!(t0.elapsed() < std::time::Duration::from_secs(10), "took {:?}", t0.elapsed());
        assert_eq!(std::fs::read(&dest).unwrap(), body());
        let _ = std::fs::remove_file(&dest);
    }

    #[tokio::test]
    async fn pause_works_while_no_data_arrives() {
        let dest = dest_for("stall-pause");
        let port = spawn_server(vec![Reply::Stall]).await;
        let url = format!("http://127.0.0.1:{port}/model.bin");
        let flag = std::sync::Arc::new(DownloadStopFlag::default());
        let f = flag.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
            f.stop.store(true, Ordering::Relaxed);
        });
        let t0 = std::time::Instant::now();
        let got = fetch_to_file_with(&url, &dest, Some(&flag), std::time::Duration::from_secs(60), |_, _| {}).await;
        assert_eq!(got, Err("__paused__".to_string()));
        assert!(t0.elapsed() < std::time::Duration::from_secs(2), "took {:?}", t0.elapsed());
        assert_eq!(std::fs::metadata(part_of(&dest)).unwrap().len(), (TOTAL / 2) as u64, "what arrived is kept for resume");
        let _ = std::fs::remove_file(part_of(&dest));
    }

    #[tokio::test]
    async fn full_download_writes_every_byte() {
        let dest = dest_for("full");
        run(vec![Reply::Serve], &dest).await.unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), body());
        assert!(!part_of(&dest).exists(), ".part should be renamed away");
        let _ = std::fs::remove_file(&dest);
    }

    #[tokio::test]
    async fn resumes_from_an_existing_part_file() {
        let dest = dest_for("resume");
        let (port, served) = spawn_logged(vec![Reply::Serve]).await;
        let url = format!("http://127.0.0.1:{port}/model.bin");
        // Pretend a previous run of this same URL already fetched the first 400 bytes.
        leftover(&dest, &body()[..400], &url, ETAG);

        fetch_to_file(&url, &dest, None, |_, _| {}).await.unwrap();
        assert_eq!(*served.lock().unwrap(), vec![400], "continued, not restarted");

        // Exactly the original bytes — not 1400, which is what appending a full
        // second body onto the partial file would produce.
        assert_eq!(std::fs::read(&dest).unwrap(), body());
        let _ = std::fs::remove_file(&dest);
    }

    #[tokio::test]
    async fn recovers_from_a_midstream_drop() {
        let dest = dest_for("midstream");
        // First reply dies halfway; the retry must resume, not start over.
        run(vec![Reply::Truncated, Reply::Serve], &dest).await.unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), body());
        let _ = std::fs::remove_file(&dest);
    }

    #[tokio::test]
    async fn stale_oversized_part_is_discarded() {
        let dest = dest_for("stale");
        // A leftover .part LONGER than the remote file makes the server reject
        // the Range with 416. Without the 416 branch this download could never
        // succeed again, on this run or any future one.
        let (port, served) = spawn_logged(vec![Reply::Range416, Reply::Serve]).await;
        let url = format!("http://127.0.0.1:{port}/model.bin");
        leftover(&dest, &vec![9u8; TOTAL + 400], &url, ETAG);

        fetch_to_file(&url, &dest, None, |_, _| {}).await.unwrap();
        assert_eq!(*served.lock().unwrap(), vec![TOTAL + 400, 0], "416, then from scratch");

        assert_eq!(std::fs::read(&dest).unwrap(), body());
        let _ = std::fs::remove_file(&dest);
    }

    #[tokio::test]
    async fn extract_tar_bz2_unpacks_and_strips_top_folder() {
        use bzip2::write::BzEncoder;
        use bzip2::Compression;
        use std::io::Write;

        let tmp = std::env::temp_dir().join(format!("sv-test-extract-{}", std::process::id()));
        let dest = tmp.join("dest");
        let archive_path = tmp.join("test.tar.bz2");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&dest).unwrap();

        // Create a small .tar.bz2 in memory with a top folder
        let mut tar_builder = tar::Builder::new(Vec::new());
        let data = b"parakeet model weights test content";
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        tar_builder.append_data(&mut header, "top_folder/model.txt", &data[..]).unwrap();
        let tar_bytes = tar_builder.into_inner().unwrap();

        let mut encoder = BzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&tar_bytes).unwrap();
        let bz2_bytes = encoder.finish().unwrap();
        std::fs::write(&archive_path, &bz2_bytes).unwrap();

        // Extract with strip_top_folder = true
        extract_tar_bz2(archive_path.clone(), dest.clone(), true).await.unwrap();

        // Verify model.txt extracted directly to dest and archive was deleted
        assert_eq!(std::fs::read(dest.join("model.txt")).unwrap(), data);

        // Same archive shape but every entry under "./" (the punctuation model's
        // archive): the real top folder must still be stripped.
        let mut tar_builder = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.as_gnu_mut().unwrap().name[..23].copy_from_slice(b"./top_folder/dotted.txt");
        header.set_cksum();
        tar_builder.append(&header, &data[..]).unwrap();
        let mut encoder = BzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&tar_builder.into_inner().unwrap()).unwrap();
        std::fs::write(&archive_path, encoder.finish().unwrap()).unwrap();
        extract_tar_bz2(archive_path.clone(), dest.clone(), true).await.unwrap();
        assert_eq!(std::fs::read(dest.join("dotted.txt")).unwrap(), data);
        assert!(!archive_path.exists(), "archive should be deleted after extraction");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    // Review #43: a link entry pointing outside the models folder, followed by
    // a file "through" it, could write anywhere. Links are skipped.
    #[tokio::test]
    async fn extract_tar_bz2_skips_links() {
        use bzip2::write::BzEncoder;
        use bzip2::Compression;
        use std::io::Write;

        let tmp = std::env::temp_dir().join(format!("sv-test-links-{}", std::process::id()));
        let dest = tmp.join("dest");
        let archive_path = tmp.join("test.tar.bz2");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&dest).unwrap();

        let mut b = tar::Builder::new(Vec::new());
        for (kind, name) in [(tar::EntryType::Symlink, "top/soft"), (tar::EntryType::Link, "top/hard")] {
            let mut h = tar::Header::new_gnu();
            h.set_entry_type(kind);
            h.set_size(0);
            h.set_mode(0o777);
            h.set_link_name("../../outside").unwrap();
            h.set_cksum();
            b.append_data(&mut h, name, &[][..]).unwrap();
        }
        let data = b"weights";
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        b.append_data(&mut h, "top/model.bin", &data[..]).unwrap();
        let mut enc = BzEncoder::new(Vec::new(), Compression::default());
        enc.write_all(&b.into_inner().unwrap()).unwrap();
        std::fs::write(&archive_path, enc.finish().unwrap()).unwrap();

        extract_tar_bz2(archive_path.clone(), dest.clone(), true).await.unwrap();
        assert_eq!(std::fs::read(dest.join("model.bin")).unwrap(), data);
        assert!(std::fs::symlink_metadata(dest.join("soft")).is_err(), "symlink must not be created");
        assert!(std::fs::symlink_metadata(dest.join("hard")).is_err(), "hard link must not be created");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn safe_id_accepts_slugs_and_rejects_traversal() {
        // Real ids/filenames used by the download commands.
        for ok in ["ggml-tiny.bin", "moonshine-base", "kokoro-en", "voice#3"] {
            assert!(safe_id(ok).is_ok(), "{ok} should be allowed");
        }
        // Every way a frontend string could escape its target dir.
        for bad in [
            "",
            "..",
            "../evil",
            "../../evil.exe",
            "a/b",
            "a\\b",
            "/etc/passwd",
            "C:\\Windows\\System32",
        ] {
            assert!(safe_id(bad).is_err(), "{bad} should be rejected");
        }
    }

    #[test]
    fn rel_is_safe_blocks_zip_slip_paths() {
        use std::path::Path;
        // Normal, in-dir paths pass.
        assert!(rel_is_safe(Path::new("model.txt")));
        assert!(rel_is_safe(Path::new("sub/dir/model.onnx")));
        // Anything that could climb out is rejected. `dest.join(these)` would
        // otherwise escape while still lexically "starting with" dest — the
        // exact hole the old `starts_with` guard left open.
        assert!(!rel_is_safe(Path::new("../evil")));
        assert!(!rel_is_safe(Path::new("../../evil.exe")));
        assert!(!rel_is_safe(Path::new("a/../../b")));
        assert!(!rel_is_safe(Path::new("/etc/passwd")));
    }
}
