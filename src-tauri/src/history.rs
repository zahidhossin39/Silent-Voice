use crate::models::registry;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;

/// A single transcription record. Mirrors the frontend `HistoryEntry` type.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct HistoryEntry {
    pub id: i64,
    pub timestamp: i64,
    pub raw_text: String,
    pub processed_text: String,
    pub mode_id: String,
    pub model_id: String,
    pub duration_ms: i64,
    #[serde(default)]
    pub audio_ms: Option<i64>,
    #[serde(default)]
    pub audio_file: Option<String>,
    /// How long the key was held (the whole recording), for speaking speed.
    #[serde(default)]
    pub speak_ms: Option<i64>,
    /// The app dictated into (exe name, lowercase), for the Progress page.
    #[serde(default)]
    pub app: Option<String>,
}

const MAX_ENTRIES: usize = 1000;

/// One history write at a time. `append` holds it from load to save, so a
/// dictation's entry can't be lost to a save from the page landing between.
static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Load all history entries from the local JSON file. Empty if there's no
/// file yet.
pub fn load() -> Vec<HistoryEntry> {
    load_in(&registry::history_path())
}

/// A file that can't be read is set aside (never treated as an empty list:
/// the next save would write over a whole history). Entries that still read
/// are kept.
fn load_in(path: &Path) -> Vec<HistoryEntry> {
    let Ok(contents) = std::fs::read_to_string(path) else { return Vec::new() };
    if let Ok(entries) = serde_json::from_str::<Vec<HistoryEntry>>(&contents) {
        return entries;
    }
    let rescued: Vec<HistoryEntry> = serde_json::from_str::<Vec<serde_json::Value>>(&contents)
        .map(|all| all.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect())
        .unwrap_or_default();
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let aside = path.with_extension(format!("json.damaged-{stamp}"));
    let kept = std::fs::copy(path, &aside).is_ok();
    crate::logging::log_error(
        "history",
        &format!(
            "history file could not be read; {} entries rescued, the file {}",
            rescued.len(),
            if kept { format!("was kept as {}", aside.file_name().and_then(|n| n.to_str()).unwrap_or("?")) } else { "could not be copied".into() }
        ),
    );
    if !kept && rescued.is_empty() {
        // No copy and nothing rescued: the history is only in this file.
        // Read-only from here, or the next save would wipe it.
        READ_ONLY.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    rescued
}

/// Set when a damaged history file could not be copied aside: saving would
/// destroy the only copy, so saves are refused until the app restarts.
static READ_ONLY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Overwrite the history file with the given entries (newest first), capped.
pub fn save(entries: Vec<HistoryEntry>) -> Result<(), String> {
    let _one_at_a_time = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    save_locked(entries)
}

fn save_locked(mut entries: Vec<HistoryEntry>) -> Result<(), String> {
    if READ_ONLY.load(std::sync::atomic::Ordering::Relaxed) {
        return Err("History is not saved: the history file is damaged and could not be backed up.".into());
    }
    entries.truncate(MAX_ENTRIES);
    registry::ensure_dirs().map_err(|e| e.to_string())?;
    
    // Delete any clip file whose entry is no longer present
    let surviving_clips: HashSet<String> = entries
        .iter()
        .filter_map(|e| e.audio_file.clone())
        .collect();
        
    // A clip newer than every surviving entry belongs to a dictation the caller
    // did not know about yet (Rust appends the entry, then the frontend saves a
    // list it built moments earlier) — deleting it would destroy the recording
    // that was just made. An empty list is different: it only comes from an
    // explicit "clear all", which really should take every clip with it.
    let clearing_all = entries.is_empty();
    let newest_entry_id = entries.iter().map(|e| e.id).max().unwrap_or(0);

    let clips_dir = registry::audio_clips_dir();
    if let Ok(dir_entries) = std::fs::read_dir(&clips_dir) {
        for entry in dir_entries.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                if name.ends_with(".wav") && !surviving_clips.contains(name) {
                    if clearing_all {
                        let _ = std::fs::remove_file(entry.path());
                    } else if let Some(id_str) =
                        name.strip_prefix("rec-").and_then(|s| s.strip_suffix(".wav"))
                    {
                        if let Ok(clip_id) = id_str.parse::<i64>() {
                            if clip_id < newest_entry_id {
                                let _ = std::fs::remove_file(entry.path());
                            }
                        }
                    }
                }
            }
        }
    }

    write_in(&registry::history_path(), &entries)
}

/// Write atomically via a temp file (a crash never leaves half a file), with
/// its own temp name per process so the app and a second process can't
/// rename each other's half-written copy.
fn write_in(path: &Path, entries: &[HistoryEntry]) -> Result<(), String> {
    let json = serde_json::to_string_pretty(entries).map_err(|e| e.to_string())?;
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

/// Prepend a new entry and persist.
pub fn append(entry: HistoryEntry) -> Result<Vec<HistoryEntry>, String> {
    let _one_at_a_time = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    let mut entries = load();
    entries.insert(0, entry);
    save_locked(entries.clone())?;
    Ok(entries)
}

pub fn clear() -> Result<(), String> {
    save(Vec::new())
}

/// Delete all but the `keep` newest files in `audio_clips_dir()`, 
/// newest determined by the numeric id in the filename.
pub fn prune_clips(keep: usize) {
    let dir = registry::audio_clips_dir();
    let mut files = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                if let Some(id_str) = name.strip_prefix("rec-").and_then(|s| s.strip_suffix(".wav")) {
                    if let Ok(id) = id_str.parse::<i64>() {
                        files.push((id, entry.path()));
                    }
                }
            }
        }
    }
    
    // Sort descending by id (newest first)
    files.sort_by_key(|&(id, _)| std::cmp::Reverse(id));
    
    // Delete files after `keep`
    for (_, path) in files.into_iter().skip(keep) {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // History written before audio clips existed has no `audio_file` key. If it
    // ever fails to deserialise, load() swallows the error and returns an empty
    // list — the user would see their whole history silently disappear.
    fn temp_history(name: &str, contents: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("sv-history-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("history.json");
        std::fs::write(&path, contents).unwrap();
        path
    }

    fn damaged_copies(path: &Path) -> Vec<String> {
        std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .flatten()
            .filter_map(|e| e.file_name().to_str().map(String::from))
            .filter(|n| n.contains(".damaged-"))
            .collect()
    }

    const GOOD: &str = r#"{"id":2,"timestamp":2,"raw_text":"b","processed_text":"B.","mode_id":"raw","model_id":"m","duration_ms":1}"#;

    #[test]
    fn a_cut_off_history_file_is_kept_aside_not_read_as_empty() {
        let full = format!("[{GOOD},{GOOD}]");
        let path = temp_history("cut", &full[..full.len() - 20]); // a crash mid-write
        assert!(load_in(&path).is_empty());
        let copies = damaged_copies(&path);
        assert_eq!(copies.len(), 1, "the damaged file is kept: {copies:?}");
        let kept = std::fs::read_to_string(path.with_file_name(&copies[0])).unwrap();
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
        assert_eq!(kept, full[..full.len() - 20]);
    }

    #[test]
    fn one_bad_entry_does_not_lose_the_others() {
        let path = temp_history("one-bad", &format!(r#"[{GOOD},{{"id":"not a number"}},{GOOD}]"#));
        let got = load_in(&path).len();
        let copies = damaged_copies(&path).len();
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
        assert_eq!((got, copies), (2, 1));
    }

    #[test]
    fn a_good_file_loads_and_writes_back_without_any_copy() {
        let path = temp_history("good", &format!("[{GOOD}]"));
        let entries = load_in(&path);
        write_in(&path, &entries).unwrap();
        let again = load_in(&path).len();
        let copies = damaged_copies(&path).len();
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
        assert_eq!((entries.len(), again, copies), (1, 1, 0));
    }

    #[test]
    fn legacy_entries_without_audio_file_still_load() {
        let legacy = r#"[{
            "id": 1753600000000,
            "timestamp": 1753600000000,
            "raw_text": "hello there",
            "processed_text": "Hello there.",
            "mode_id": "raw",
            "model_id": "tiny.en",
            "duration_ms": 1200
        }]"#;

        let entries: Vec<HistoryEntry> = serde_json::from_str(legacy).expect("legacy history must parse");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].raw_text, "hello there");
        assert!(entries[0].audio_file.is_none());
    }

    #[test]
    fn entries_with_audio_file_round_trip() {
        let entry = HistoryEntry {
            id: 1,
            timestamp: 1,
            raw_text: "a".into(),
            processed_text: "A.".into(),
            mode_id: "raw".into(),
            model_id: "tiny.en".into(),
            duration_ms: 10,
            audio_ms: Some(1500),
            audio_file: Some("rec-1.wav".into()),
            speak_ms: Some(1500),
            app: Some("code.exe".into()),
        };
        let json = serde_json::to_string(&entry).unwrap();
        let back: HistoryEntry = serde_json::from_str(&json).unwrap();
        assert_eq!(back.audio_file.as_deref(), Some("rec-1.wav"));
    }
}
