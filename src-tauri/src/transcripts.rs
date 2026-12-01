// Transcripts of dropped-in files: one JSON file each, next to history.json.
// Saved after every finished piece, so closing the app mid-way keeps the text
// done so far and Resume can carry on from `done_ms`.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Lines per paragraph in the reader and in .txt/.md (~1 min); also how many
/// pieces the job repunctuates together. The page mirrors it as TRANSCRIPT_PARAGRAPH.
pub const PARAGRAPH: usize = 6;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Line {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    /// Who said it, in a recorded meeting; absent for files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<Speaker>,
    /// Which of the Others it was (1, 2, ...), once the voices were told apart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub who: Option<u32>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Speaker {
    /// The microphone. Also its track number in a meeting.
    You = 0,
    /// The computer's sound: everyone else on the call.
    Others = 1,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    File,
    Meeting,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Transcript {
    pub id: i64,
    #[serde(default)]
    pub kind: Kind,
    /// File name shown in the list ("lecture.mp3").
    pub name: String,
    /// Full path, so Resume can reopen the file.
    pub source: String,
    pub created: i64,
    pub duration_ms: Option<u64>,
    pub model_id: String,
    pub status: Status,
    #[serde(default)]
    pub error: Option<String>,
    /// Audio handled so far: Resume starts here.
    pub done_ms: u64,
    /// How long the work took, summed over runs.
    #[serde(default)]
    pub work_ms: u64,
    pub lines: Vec<Line>,
    /// The meeting's Overview (Markdown), written by an LLM on request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// The AI agent (over MCP) that wrote the Overview, so it can be undone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_agent: Option<String>,
    /// A saved meeting being transcribed again from its audio (not recording).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub redo: bool,
    /// How many Others the user said were on the call; None = let the model guess.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub others: Option<u32>,
}

impl Transcript {
    /// A new, running transcript with no text yet.
    pub fn new(id: i64, kind: Kind, name: String, source: String, model_id: String) -> Self {
        Self {
            id,
            kind,
            name,
            source,
            created: id,
            duration_ms: None,
            model_id,
            status: Status::Running,
            error: None,
            done_ms: 0,
            work_ms: 0,
            lines: Vec::new(),
            summary: None,
            summary_agent: None,
            redo: false,
            others: None,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Running,
    Done,
    /// Cancelled, or the app closed mid-way: offers Resume.
    Stopped,
    Failed,
    /// Record-only meeting: audio saved, no transcript yet. An AI agent fills
    /// it in over MCP (mcp.rs), or the user picks Transcribe here.
    Recorded,
}

pub fn dir() -> PathBuf {
    crate::models::registry::history_path().parent().expect("history.json sits in the data folder").join("transcripts")
}

fn path_in(dir: &Path, id: i64) -> PathBuf {
    dir.join(format!("{id}.json"))
}

/// An id for a new transcript: its start time in ms, bumped past any taken one.
pub fn new_id() -> Result<i64, String> {
    let mut id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_millis() as i64;
    while path_in(&dir(), id).exists() {
        id += 1;
    }
    Ok(id)
}

pub fn save(t: &Transcript) -> Result<(), String> {
    save_in(&dir(), t)
}

/// Write via a temp file + rename, so a crash mid-write never leaves half a file.
pub(crate) fn save_in(dir: &Path, t: &Transcript) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    // Own temp name per write: two writers (the app and the MCP server, or two
    // agent calls) sharing one temp file could rename the other's half-written copy.
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = dir.join(format!("{}.json.{}-{n}.tmp", t.id, std::process::id()));
    std::fs::write(&tmp, serde_json::to_vec(t).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path_in(dir, t.id)).map_err(|e| e.to_string())
}

/// The text from before a Transcribe again, so closing the app mid-way can put it back.
/// Not ".json": the list must not pick it up as a meeting.
fn backup_in(dir: &Path, id: i64) -> PathBuf {
    dir.join(format!("{id}.json.before"))
}

pub fn save_backup(t: &Transcript) -> Result<(), String> {
    std::fs::write(backup_in(&dir(), t.id), serde_json::to_vec(t).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

pub fn drop_backup(id: i64) {
    let _ = std::fs::remove_file(backup_in(&dir(), id));
}

pub fn load(id: i64) -> Result<Transcript, String> {
    load_in(&dir(), id)
}

pub(crate) fn load_in(dir: &Path, id: i64) -> Result<Transcript, String> {
    let bytes = std::fs::read(path_in(dir, id)).map_err(|_| "That transcript no longer exists.".to_string())?;
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}

/// Put back the version from before an AI agent changed this meeting.
pub fn undo_agent(id: i64) -> Result<Transcript, String> {
    undo_agent_in(&dir(), id)
}

fn undo_agent_in(dir: &Path, id: i64) -> Result<Transcript, String> {
    let prev = prev_in(dir, id);
    let bytes = std::fs::read(&prev).map_err(|_| "There is nothing to undo for this meeting.".to_string())?;
    let before: Transcript = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    save_in(dir, &before)?;
    let _ = std::fs::remove_file(prev);
    Ok(before)
}

/// The version from before an AI agent's first save, kept so it can be undone.
/// Not ".json": the list must not pick it up as a meeting.
pub(crate) fn prev_in(dir: &Path, id: i64) -> PathBuf {
    dir.join(format!("{id}.json.prev"))
}

/// Every transcript in full, newest first.
pub(crate) fn all_in(dir: &Path) -> Vec<Transcript> {
    let mut out: Vec<Transcript> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok())
        .collect();
    out.sort_by(|a, b| b.id.cmp(&a.id));
    out
}

/// Newest first, headers only (`lines` empty): the page loads the one it opens.
// ponytail: still parses every file; keep a small index file if the list gets slow.
pub fn list() -> Vec<Transcript> {
    let mut out = all_in(&dir());
    out.iter_mut().for_each(|t| t.lines = Vec::new());
    out
}

pub fn delete(id: i64) -> Result<(), String> {
    for s in [Speaker::You, Speaker::Others] {
        let _ = std::fs::remove_file(audio_path(id, s));
    }
    drop_backup(id);
    let _ = std::fs::remove_file(prev_in(&dir(), id));
    std::fs::remove_file(path_in(&dir(), id)).map_err(|e| e.to_string())
}

/// A recorded meeting's audio, one 16 kHz WAV per track.
pub fn audio_path(id: i64, speaker: Speaker) -> PathBuf {
    audio_path_in(&dir(), id, speaker)
}

pub(crate) fn audio_path_in(dir: &Path, id: i64, speaker: Speaker) -> PathBuf {
    dir.join(format!("{id}-{}.wav", if speaker == Speaker::You { "you" } else { "others" }))
}

/// Meetings whose name, Overview or words contain `query` (any case), newest first.
pub fn search(query: &str) -> Vec<i64> {
    search_in(&dir(), query)
}

fn search_in(dir: &Path, query: &str) -> Vec<i64> {
    let q = query.trim().to_lowercase();
    all_in(dir)
        .into_iter()
        .filter(|t| t.kind == Kind::Meeting)
        .filter(|t| {
            q.is_empty()
                || t.name.to_lowercase().contains(&q)
                || t.summary.as_ref().is_some_and(|s| s.to_lowercase().contains(&q))
                || t.lines.iter().any(|l| l.text.to_lowercase().contains(&q))
        })
        .map(|t| t.id)
        .collect()
}

/// `start_ms..end_ms` of one track, or both mixed (`None`), as a small WAV for the page to play.
pub fn audio_clip(id: i64, speaker: Option<Speaker>, start_ms: u64, end_ms: u64) -> Result<Vec<u8>, String> {
    audio_clip_in(&dir(), id, speaker, start_ms, end_ms)
}

pub(crate) fn audio_clip_in(dir: &Path, id: i64, speaker: Option<Speaker>, start_ms: u64, end_ms: u64) -> Result<Vec<u8>, String> {
    let speakers = speaker.map_or(vec![Speaker::You, Speaker::Others], |s| vec![s]);
    let mut spec = None;
    let mut mix: Vec<i32> = Vec::new();
    for s in speakers {
        let Ok(mut r) = hound::WavReader::open(audio_path_in(dir, id, s)) else { continue };
        let rate = r.spec().sample_rate as u64;
        spec = Some(r.spec());
        let from = (start_ms * rate / 1000).min(r.duration() as u64);
        let n = (end_ms.saturating_sub(start_ms).min(10 * 60_000) * rate / 1000) as usize;
        r.seek(from as u32).map_err(|e| e.to_string())?;
        for (i, x) in r.samples::<i16>().take(n).enumerate() {
            let x = x.map_err(|e| e.to_string())? as i32;
            match mix.get_mut(i) {
                Some(m) => *m += x,
                None => mix.push(x),
            }
        }
    }
    let spec = spec.ok_or("This meeting's audio wasn't saved.")?;
    let mut out = std::io::Cursor::new(Vec::new());
    let mut w = hound::WavWriter::new(&mut out, spec).map_err(|e| e.to_string())?;
    for m in mix {
        w.write_sample(m.clamp(i16::MIN as i32, i16::MAX as i32) as i16).map_err(|e| e.to_string())?;
    }
    w.finalize().map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

/// At startup nothing is running, so a "running" transcript means the app was
/// closed mid-way: mark it stopped so it offers Resume. A Transcribe again cut
/// short gets its old text back instead of keeping half of the new.
pub fn mark_interrupted() {
    mark_interrupted_in(&dir());
}

fn mark_interrupted_in(dir: &Path) {
    for mut t in all_in(dir) {
        if t.status == Status::Running {
            let old = backup_in(dir, t.id);
            if let Some(before) = t.redo.then(|| std::fs::read(&old).ok()).flatten().and_then(|b| serde_json::from_slice::<Transcript>(&b).ok()) {
                if save_in(dir, &before).is_ok() {
                    let _ = std::fs::remove_file(old);
                }
                continue;
            }
            t.status = Status::Stopped;
            t.redo = false;
            // A meeting cut off by quitting never got its length (it's set at
            // Stop): take it from the audio, which was kept to the end.
            if t.kind == Kind::Meeting {
                let ms = [Speaker::You, Speaker::Others].into_iter().filter_map(|s| repair_wav(&audio_path_in(dir, t.id, s))).max();
                if let Some(ms) = ms.filter(|ms| *ms > 0) {
                    t.duration_ms = Some(ms);
                    if t.model_id == crate::meeting_job::RECORD_ONLY {
                        // Only the audio was wanted: it's complete, so it waits for an agent like any other.
                        t.done_ms = ms;
                        t.status = Status::Recorded;
                    }
                }
            }
            let _ = save_in(dir, &t);
        }
    }
}

/// A meeting's length from its saved audio, for a meeting that has none yet
/// (cut off before Stop). Read-only: the app may still be writing the file.
pub(crate) fn audio_ms_in(dir: &Path, id: i64) -> Option<u64> {
    [Speaker::You, Speaker::Others].into_iter().filter_map(|s| wav_len(&audio_path_in(dir, id, s)).map(|(ms, _, _)| ms)).max()
}

/// A 16-bit PCM WAV's real length from its file size, plus its data length
/// and the length its header claims. While recording the header is only
/// rewritten every ~10 s, so after a quit it can be short. Only the plain
/// 44-byte header the recorder writes is understood.
fn wav_len(path: &Path) -> Option<(u64, u32, u32)> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).ok()?;
    let size = f.metadata().ok()?.len();
    let mut h = [0u8; 44];
    f.read_exact(&mut h).ok()?;
    if &h[0..4] != b"RIFF" || &h[8..12] != b"WAVE" || &h[36..40] != b"data" {
        return None;
    }
    let rate = u32::from_le_bytes(h[24..28].try_into().ok()?) as u64;
    let block = u16::from_le_bytes(h[32..34].try_into().ok()?) as u64;
    if rate == 0 || block == 0 {
        return None;
    }
    let data = (size - 44) / block * block;
    let data = u32::try_from(data).ok()?;
    let claimed = u32::from_le_bytes(h[40..44].try_into().ok()?);
    Some((data as u64 / block * 1000 / rate, data, claimed))
}

/// Make a cut-off WAV's header cover all its audio (players and the clip
/// reader trust the header). Returns its length in ms.
fn repair_wav(path: &Path) -> Option<u64> {
    use std::io::{Seek, SeekFrom, Write};
    let (ms, data, claimed) = wav_len(path)?;
    if data != claimed {
        let mut f = std::fs::OpenOptions::new().write(true).open(path).ok()?;
        f.seek(SeekFrom::Start(4)).ok()?;
        f.write_all(&(36 + data).to_le_bytes()).ok()?;
        f.seek(SeekFrom::Start(40)).ok()?;
        f.write_all(&data.to_le_bytes()).ok()?;
    }
    Some(ms)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Format {
    Txt,
    Md,
    Srt,
}

impl Format {
    /// From a file name: only .txt, .md and .srt are ever written.
    pub fn from_path(path: &Path) -> Option<Self> {
        match path.extension()?.to_str()?.to_lowercase().as_str() {
            "txt" => Some(Self::Txt),
            "md" => Some(Self::Md),
            "srt" => Some(Self::Srt),
            _ => None,
        }
    }
}

pub(crate) fn join(lines: &[Line]) -> String {
    lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" ")
}

fn clock(ms: u64, srt: bool) -> String {
    let (h, m, s) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60);
    if srt {
        format!("{h:02}:{m:02}:{s:02},{:03}", ms % 1000)
    } else if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Runs of the same speaker, about PARAGRAPH lines each: one paragraph in
/// the reader and the exports, and one punctuation repair for meetings.
/// A full paragraph waits for the end of a sentence, up to twice as long, so
/// lines cut every few seconds don't split a sentence across paragraphs.
pub fn paragraphs(lines: &[Line]) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    let mut from = 0;
    for i in 1..=lines.len() {
        let n = i - from;
        let full = n >= 2 * PARAGRAPH || (n >= PARAGRAPH && ends_sentence(&lines[i - 1].text));
        if i == lines.len() || full || (lines[i].speaker, lines[i].who) != (lines[from].speaker, lines[from].who) {
            out.push(from..i);
            from = i;
        }
    }
    out
}

fn ends_sentence(text: &str) -> bool {
    text.trim_end().trim_end_matches(['"', '\'', '”', '’', ')']).ends_with(['.', '?', '!', '…', '。', '？', '！'])
}

pub(crate) fn label(l: &Line) -> String {
    match (l.speaker, l.who) {
        (Some(Speaker::You), _) => "You: ".into(),
        (Some(Speaker::Others), Some(n)) => format!("Speaker {n}: "),
        (Some(Speaker::Others), None) => "Others: ".into(),
        (None, _) => String::new(),
    }
}

/// The transcript as .txt (paragraphs), .md (timestamped paragraphs) or .srt.
pub fn render(t: &Transcript, format: Format) -> String {
    match format {
        Format::Srt => t
            .lines
            .iter()
            .enumerate()
            .map(|(i, l)| format!("{}\n{} --> {}\n{}{}\n", i + 1, clock(l.start_ms, true), clock(l.end_ms, true), label(l), l.text))
            .collect::<Vec<_>>()
            .join("\n"),
        Format::Md => {
            let mut s = format!("# {}\n\n", t.name);
            if let Some(sum) = &t.summary {
                s += &format!("{}\n\n## Transcript\n\n", sum.trim());
            }
            for r in paragraphs(&t.lines) {
                let p = &t.lines[r];
                s += &format!("**[{}]** {}{}\n\n", clock(p[0].start_ms, false), label(&p[0]), join(p));
            }
            s
        }
        Format::Txt => {
            let paras: Vec<String> = paragraphs(&t.lines).into_iter().map(|r| format!("{}{}", label(&t.lines[r.start]), join(&t.lines[r]))).collect();
            let head = t.summary.as_ref().map(|s| format!("{}\n\n---\n\n", s.trim())).unwrap_or_default();
            head + &paras.join("\n\n") + "\n"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undoing_an_agent_puts_the_meeting_back_once() {
        let dir = std::env::temp_dir().join(format!("sv-undo-agent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut before = Transcript::new(5, Kind::Meeting, String::new(), String::new(), "record only".into());
        before.status = Status::Recorded;
        std::fs::write(prev_in(&dir, 5), serde_json::to_vec(&before).unwrap()).unwrap();
        let mut after = before.clone();
        after.status = Status::Done;
        after.model_id = "agent: agy".into();
        save_in(&dir, &after).unwrap();
        assert_eq!(undo_agent_in(&dir, 5).unwrap().status, Status::Recorded);
        assert_eq!(load_in(&dir, 5).unwrap().model_id, "record only");
        assert!(!prev_in(&dir, 5).exists(), "the undo copy is used up");
        assert!(undo_agent_in(&dir, 5).unwrap_err().contains("nothing to undo"));
    }

    fn sample() -> Transcript {
        Transcript {
            kind: Kind::File,
            id: 1,
            name: "talk.mp3".into(),
            source: "C:/talk.mp3".into(),
            created: 1,
            duration_ms: Some(3_725_500),
            model_id: "parakeet".into(),
            status: Status::Done,
            error: None,
            done_ms: 3_725_500,
            work_ms: 0,
            lines: vec![
                Line { start_ms: 0, end_ms: 11_900, text: "First part.".into(), speaker: None, who: None },
                Line { start_ms: 3_661_005, end_ms: 3_725_500, text: "Last part.".into(), speaker: None, who: None },
            ],
            summary: None,
            summary_agent: None,
            redo: false,
            others: None,
        }
    }

    #[test]
    #[ignore] // reads a real saved meeting: SV_TEST_MEETING = its id
    fn a_real_meeting_clip_is_a_playable_wav_of_the_asked_length() {
        let id: i64 = std::env::var("SV_TEST_MEETING").unwrap().parse().unwrap();
        for speaker in [Some(Speaker::Others), None] {
            let bytes = audio_clip(id, speaker, 60_000, 63_500).unwrap();
            let r = hound::WavReader::new(std::io::Cursor::new(bytes)).unwrap();
            assert_eq!((r.spec().sample_rate, r.duration()), (16_000, 56_000));
        }
        // Both tracks mixed: louder than either alone where both have sound.
        let loudness = |s| hound::WavReader::new(std::io::Cursor::new(audio_clip(id, s, 60_000, 63_500).unwrap())).unwrap().samples::<i16>().map(|x| x.unwrap().unsigned_abs() as u32).sum::<u32>();
        assert!(loudness(None) >= loudness(Some(Speaker::Others)).max(loudness(Some(Speaker::You))));
        assert!(!search("").is_empty());
    }

    #[test]
    fn search_finds_meetings_by_name_overview_or_words() {
        let dir = std::env::temp_dir().join(format!("sv-search-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let meeting = |id, name: &str, summary: Option<&str>, words: &str| Transcript {
            id,
            kind: Kind::Meeting,
            name: name.into(),
            summary: summary.map(Into::into),
            lines: vec![said(Speaker::Others, 0, words)],
            ..sample()
        };
        save_in(&dir, &meeting(1, "Standup", None, "the budget is fine")).unwrap();
        save_in(&dir, &meeting(2, "", Some("## Summary
Hiring plan"), "hello")).unwrap();
        save_in(&dir, &Transcript { id: 3, ..sample() }).unwrap(); // a file, never listed
        let found = |q| search_in(&dir, q);
        let r = (found("BUDGET"), found("hiring"), found("standup"), found("nothing"), found(" "));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(r, (vec![1], vec![2], vec![1], vec![], vec![2, 1]));
    }

    #[test]
    fn srt_has_numbered_cues_with_comma_milliseconds() {
        assert_eq!(
            render(&sample(), Format::Srt),
            "1\n00:00:00,000 --> 00:00:11,900\nFirst part.\n\n2\n01:01:01,005 --> 01:02:05,500\nLast part.\n"
        );
    }

    #[test]
    fn md_and_txt_group_lines_into_paragraphs() {
        let mut t = sample();
        assert_eq!(render(&t, Format::Md), "# talk.mp3\n\n**[0:00]** First part. Last part.\n\n");
        // A seventh line starts the second paragraph.
        for i in 0..5 {
            t.lines.push(Line { start_ms: 3_725_500 + i * 1000, end_ms: 3_726_000 + i * 1000, text: format!("L{i}."), speaker: None, who: None });
        }
        assert_eq!(render(&t, Format::Txt), "First part. Last part. L0. L1. L2. L3.\n\nL4.\n");
        assert!(render(&t, Format::Md).ends_with("**[1:02:09]** L4.\n\n"));
    }

    #[test]
    fn only_txt_md_and_srt_files_are_written() {
        assert_eq!(Format::from_path(Path::new("C:/a/talk.SRT")), Some(Format::Srt));
        assert_eq!(Format::from_path(Path::new("talk.md")), Some(Format::Md));
        assert_eq!(Format::from_path(Path::new("talk.txt")), Some(Format::Txt));
        assert_eq!(Format::from_path(Path::new("talk.exe")), None);
        assert_eq!(Format::from_path(Path::new("talk")), None);
    }

    #[test]
    fn startup_marks_only_running_transcripts_as_stopped() {
        let dir = std::env::temp_dir().join(format!("sv-transcripts-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (id, status) in [(1, Status::Running), (2, Status::Done), (3, Status::Failed)] {
            save_in(&dir, &Transcript { id, status, ..sample() }).unwrap();
        }
        mark_interrupted_in(&dir);
        let after: Vec<(i64, Status, usize)> = all_in(&dir).iter().map(|t| (t.id, t.status, t.lines.len())).collect();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(after, vec![(3, Status::Failed, 2), (2, Status::Done, 2), (1, Status::Stopped, 2)]);
    }

    /// A `secs`-long 16 kHz WAV whose header claims only `claimed_secs`: what
    /// quitting mid-recording leaves (the header is rewritten every ~10 s).
    fn cut_off_wav(path: &Path, secs: u32, claimed_secs: u32) {
        let spec = hound::WavSpec { channels: 1, sample_rate: 16_000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut w = hound::WavWriter::create(path, spec).unwrap();
        for _ in 0..secs * 16_000 {
            w.write_sample(0i16).unwrap();
        }
        w.finalize().unwrap();
        let mut b = std::fs::read(path).unwrap();
        let claimed = claimed_secs * 32_000;
        b[4..8].copy_from_slice(&(36 + claimed).to_le_bytes());
        b[40..44].copy_from_slice(&claimed.to_le_bytes());
        std::fs::write(path, b).unwrap();
    }

    #[test]
    fn a_record_only_meeting_cut_off_by_quitting_gets_its_full_length_at_startup() {
        let dir = std::env::temp_dir().join(format!("sv-transcripts-cutoff-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut t = Transcript::new(9, Kind::Meeting, String::new(), String::new(), crate::meeting_job::RECORD_ONLY.into());
        t.done_ms = 2_000; // last progress save, seconds before the quit
        save_in(&dir, &t).unwrap();
        cut_off_wav(&audio_path_in(&dir, 9, Speaker::You), 5, 2);
        cut_off_wav(&audio_path_in(&dir, 9, Speaker::Others), 6, 3);
        assert_eq!(audio_ms_in(&dir, 9), Some(6_000), "the agent sees the length before any repair");
        mark_interrupted_in(&dir);
        let after = load_in(&dir, 9).unwrap();
        let header = hound::WavReader::open(audio_path_in(&dir, 9, Speaker::Others)).unwrap().duration();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!((after.status, after.duration_ms, after.done_ms), (Status::Recorded, Some(6_000), 6_000));
        assert_eq!(header, 6 * 16_000, "the header now covers all the audio");
    }

    #[test]
    fn startup_puts_back_the_text_from_before_an_unfinished_transcribe_again() {
        let dir = std::env::temp_dir().join(format!("sv-transcripts-redo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let before = Transcript { id: 7, status: Status::Done, ..sample() };
        save_in(&dir, &before).unwrap();
        std::fs::write(backup_in(&dir, 7), serde_json::to_vec(&before).unwrap()).unwrap();
        save_in(&dir, &Transcript { id: 7, status: Status::Running, redo: true, lines: before.lines[..1].to_vec(), ..sample() }).unwrap();
        mark_interrupted_in(&dir);
        let after = all_in(&dir);
        let backup_left = backup_in(&dir, 7).exists();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(after.len(), 1);
        assert_eq!((after[0].status, after[0].lines.len(), after[0].redo), (Status::Done, 2, false));
        assert!(!backup_left);
    }

    fn said(speaker: Speaker, start_ms: u64, text: &str) -> Line {
        Line { start_ms, end_ms: start_ms + 2_000, text: text.into(), speaker: Some(speaker), who: None }
    }

    #[test]
    fn each_told_apart_speaker_gets_a_paragraph_and_a_label() {
        let mut lines = vec![said(Speaker::Others, 0, "a."), said(Speaker::Others, 3_000, "b."), said(Speaker::Others, 6_000, "c.")];
        lines[0].who = Some(1);
        lines[1].who = Some(1);
        lines[2].who = Some(2);
        assert_eq!(paragraphs(&lines), vec![0..2, 2..3]);
        assert_eq!((label(&lines[2]), label(&said(Speaker::Others, 0, "x"))), ("Speaker 2: ".to_string(), "Others: ".to_string()));
    }

    #[test]
    fn paragraphs_split_on_speaker_change_and_length() {
        let mut lines: Vec<Line> = (0..8).map(|i| said(Speaker::Others, i * 3_000, "a b c.")).collect();
        lines.push(said(Speaker::You, 30_000, "d e f"));
        assert_eq!(paragraphs(&lines), vec![0..6, 6..8, 8..9]);
    }

    #[test]
    fn a_full_paragraph_waits_for_the_end_of_a_sentence() {
        let mut lines: Vec<Line> = (0..30).map(|i| said(Speaker::Others, i * 3_000, "and then it")).collect();
        lines[7].text = "so that is how it works.".into();
        lines[8].text = "Is that \"clear?\"".into();
        // Breaks after the sentence ending at line 7, not mid-sentence at line 6;
        // then after line 8 is too soon; with no sentence end it stops at 12 lines.
        assert_eq!(paragraphs(&lines)[..3], [0..8, 8..20, 20..30]);
    }

    #[test]
    fn meeting_exports_name_the_speaker_once_per_paragraph() {
        let mut t = sample();
        t.lines = vec![said(Speaker::You, 0, "Hi all."), said(Speaker::You, 2_000, "Let's start."), said(Speaker::Others, 5_000, "Sounds good.")];
        assert_eq!(render(&t, Format::Txt), "You: Hi all. Let's start.\n\nOthers: Sounds good.\n");
        assert!(render(&t, Format::Md).contains("**[0:05]** Others: Sounds good."));
        assert!(render(&t, Format::Srt).contains("00:00:05,000 --> 00:00:07,000\nOthers: Sounds good."));
    }
}
