// Chunk-at-silence: transcribe finished sentences while the hotkey is still held.
//
// A background worker watches the growing recording, and when Silero VAD shows a
// real pause (enough speech, then enough trailing silence) it cuts there and
// transcribes that chunk immediately. By the time the user releases the key only
// the tail is left to transcribe, so the paste lands sooner.
//
// The cut always lands in the MIDDLE of the silence, never inside a word, which
// is what makes this lossless. Everything here is best-effort: no VAD model, no
// boundary, or any chunk error means the pipeline falls back to transcribing the
// whole clip exactly as it always has.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Manager};

use crate::audio::{capture, vad};
use crate::models::registry;
use crate::transcription::whisper;

const POLL_MS: u64 = 250;
const MIN_SPEECH_MS: usize = 2500; // a chunk must hold at least this much speech
const SILENCE_MS: usize = 700; // trailing silence that marks a boundary
/// After this much audio with no real pause, a breath is enough to cut at.
/// People talk 12 s without a 700 ms pause; that all landed in one tail that
/// cost 7.8 s after release.
const LONG_PENDING_MS: usize = 5000;
const BREATH_MS: usize = 300;
/// Each Silero frame is 512 samples at 16 kHz.
const FRAME_MS: usize = vad::FRAME * 1000 / capture::WHISPER_SAMPLE_RATE as usize;

/// What the worker has finished so far. Both fields live under ONE lock: the
/// pipeline reads them together, and a torn read (text from before a chunk
/// landed, sample count from after) would silently drop that chunk's words.
#[derive(Default)]
pub struct Progress {
    text: Vec<String>,
    consumed_16k: usize,
}

#[derive(Default)]
pub struct Segmenter {
    done: Mutex<Progress>,
    /// Bumped by every `reset()`. A worker whose generation is stale exits
    /// without committing: releasing and immediately re-pressing the hotkey
    /// starts a new recording while the previous chunk may still be
    /// transcribing, and that text must not land in the new dictation.
    generation: AtomicUsize,
    /// Set when a chunk fails to transcribe. The pipeline then discards all
    /// chunk work and re-transcribes the whole clip, so no words are lost.
    pub failed: AtomicBool,
    pub stop: AtomicBool,
}

impl Segmenter {
    /// Clear all progress and return the generation new workers must carry.
    pub fn reset(&self) -> usize {
        // All under the `done` lock, the generation bumped first: a stale
        // worker's commit or fail (which check the generation under this lock)
        // then lands entirely before or entirely after, never in between.
        let done = self.done.lock();
        let generation = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        if let Ok(mut done) = done {
            *done = Progress::default();
        }
        self.failed.store(false, Ordering::Relaxed);
        self.stop.store(false, Ordering::Relaxed);
        generation
    }

    fn is_current(&self, generation: usize) -> bool {
        self.generation.load(Ordering::Relaxed) == generation
    }

    /// Transcribed text so far, and how many 16 kHz samples it covers.
    /// Returns nothing once a chunk has failed.
    /// The committed chunk texts (kept apart so the punctuation repair knows
    /// where the joins are) and how much audio they cover.
    pub fn prefix(&self) -> (Vec<String>, usize) {
        if self.failed.load(Ordering::Relaxed) {
            return (Vec::new(), 0);
        }
        match self.done.lock() {
            Ok(done) => (done.text.clone(), done.consumed_16k),
            Err(_) => (Vec::new(), 0),
        }
    }

    /// A chunk failed: only the dictation it belongs to falls back to one pass.
    fn fail(&self, generation: usize) {
        if let Ok(_done) = self.done.lock() {
            if self.is_current(generation) {
                self.failed.store(true, Ordering::Relaxed);
            }
        }
    }

    fn commit(&self, generation: usize, text: &str, samples: usize) {
        if let Ok(mut done) = self.done.lock() {
            if !self.is_current(generation) {
                return;
            }
            if !text.is_empty() {
                done.text.push(text.to_string());
            }
            done.consumed_16k += samples;
        }
    }
}

pub struct ChunkCfg {
    pub model_id: String,
    pub language: String,
    pub vocabulary: String,
    pub use_vocabulary: bool,
    pub use_gpu: bool,
    pub threads: u32,
    pub input_sensitivity: u32,
}

fn is_sentence_punct(c: char) -> bool {
    matches!(c, '.' | ',' | '!' | '?' | '-' | '…')
}

/// Whisper invents filler and ellipses when it is handed near-silence.
/// A chunk that comes back looking like that is not committed: its audio
/// goes out again inside the next, longer chunk, whose context fixes it.
fn looks_hallucinated(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() {
        return true;
    }
    let is_punct_strip = |c: char| is_sentence_punct(c) || c.is_whitespace();
    if t.chars().all(is_punct_strip) {
        return true;
    }
    if (t.starts_with('[') && t.ends_with(']')) || (t.starts_with('(') && t.ends_with(')')) {
        return true;
    }
    const FILLERS: &[&str] = &[
        "uh", "um", "umm", "uhh", "hmm", "mm", "mhm", "ah", "eh", "er", "erm", "huh",
    ];
    let lower = t.to_lowercase();
    for token in lower.split_whitespace() {
        let cleaned: String = token
            .chars()
            .filter(|&c| !is_sentence_punct(c))
            .collect();
        if !cleaned.is_empty() {
            if !FILLERS.contains(&cleaned.as_str()) {
                return false;
            }
        }
    }
    true
}

pub fn spawn(app: AppHandle, seg: Arc<Segmenter>, cfg: ChunkCfg, generation: usize) {
    tauri::async_runtime::spawn(async move {
        let mut raw_mark = 0usize;
        let mut pending: Vec<f32> = Vec::new();
        // Speech flags for `pending`, one per Silero frame. Kept across ticks so
        // each poll only runs VAD over the audio that just arrived — rescanning
        // the whole buffer every 250ms would burn power while the user is still
        // talking, which is exactly what this feature is trying to save.
        let mut mask: Vec<bool> = Vec::new();
        let mut analyzed = 0usize;
        // Frame of a cut whose chunk came back as filler: only a later pause
        // may cut now, so that audio goes out again inside a longer chunk.
        let mut held = 0usize;

        loop {
            tokio::time::sleep(std::time::Duration::from_millis(POLL_MS)).await;
            if seg.stop.load(Ordering::Relaxed) || !seg.is_current(generation) {
                return;
            }

            let snapshot = {
                let state = app.state::<crate::AppState>();
                let lock = match state.recorder.lock() {
                    Ok(l) => l,
                    Err(_) => return,
                };
                match lock.as_ref() {
                    Some(r) => r.snapshot_16k(raw_mark),
                    // Recording ended.
                    None => return,
                }
            };
            let (new, mark) = snapshot;
            raw_mark = mark;
            pending.extend(new);

            // Whole frames only — Silero rejects a short frame, and a partial one
            // would be re-analyzed with different neighbours on the next tick.
            let ready = pending.len() / vad::FRAME * vad::FRAME;
            if ready > analyzed {
                if let Some(flags) = vad::speech_mask(
                    &pending[analyzed..ready],
                    vad::threshold_for(cfg.input_sensitivity),
                ) {
                    mask.extend(flags);
                    analyzed = ready;
                } else {
                    // No VAD model (or inference failed) — chunking is off entirely.
                    return;
                }
            }

            let Some(cut_frame) = next_cut(&mask, held) else {
                continue;
            };
            let cut = cut_frame * vad::FRAME;

            match transcribe_chunk(&app, &pending[..cut], &cfg, generation).await {
                Ok(text) => {
                    // Filler (a breath heard as "Mm-hmm."): keep this audio and
                    // send it again with the next chunk, which gives it the
                    // context that removes the filler. Never skip it: a gap
                    // can't be described by `consumed_16k` and would paste the
                    // later words twice. Stopping here instead (the old way)
                    // left the whole rest of the dictation to transcribe after
                    // release: 4.5-30 s waits in the logs.
                    if looks_hallucinated(&text) {
                        crate::logging::log_info(
                            "segmenter",
                            "chunk looked hallucinated — sending it again with the next chunk",
                        );
                        held = cut_frame;
                        continue;
                    }
                    seg.commit(generation, text.trim(), cut);
                    pending.drain(..cut);
                    mask.drain(..cut_frame);
                    analyzed -= cut;
                    held = 0;
                }
                Err(e) => {
                    crate::logging::log_error("segmenter", &format!("chunk STT failed: {e}"));
                    seg.fail(generation);
                    return;
                }
            }
        }
    });
}

/// Frame index to cut at, or None when there is no real pause yet.
///
/// Takes the LATEST real pause anywhere in the buffer, not only one at its end:
/// the user keeps talking while a chunk decodes, and a pause made then must
/// still count, or everything after it piles into one slow tail (a 14 s tail
/// cost 6.9 s after release in the logs).
pub(crate) fn find_boundary(mask: &[bool]) -> Option<usize> {
    pause_after(mask, SILENCE_MS)
        .or_else(|| (mask.len() * FRAME_MS >= LONG_PENDING_MS).then(|| pause_after(mask, BREATH_MS)).flatten())
}

/// Where to cut next: a pause past `held` (the cut of a chunk that came back
/// as filler), so that chunk's audio is sent again with what came after it.
fn next_cut(mask: &[bool], held: usize) -> Option<usize> {
    find_boundary(mask).filter(|&cut| cut > held)
}

/// Latest silence of at least `silence_ms` that follows enough speech.
fn pause_after(mask: &[bool], silence_ms: usize) -> Option<usize> {
    let mut end = mask.len();
    while end > 0 {
        let start = mask[..end].iter().rposition(|&s| s)? + 1;
        if (end - start) * FRAME_MS >= silence_ms
            && mask[..start].iter().filter(|&&s| s).count() * FRAME_MS >= MIN_SPEECH_MS
        {
            // Middle of the silence: far from any word on either side.
            return Some((start + end) / 2);
        }
        // Step back over this run of speech to the silence before it.
        end = mask[..start].iter().rposition(|&s| !s).map_or(0, |i| i + 1);
    }
    None
}

async fn transcribe_chunk(
    app: &AppHandle,
    chunk: &[f32],
    cfg: &ChunkCfg,
    generation: usize,
) -> Result<String, String> {
    let Some(trimmed) = crate::audio::gate::trim_silence(chunk, cfg.input_sensitivity) else {
        return Ok(String::new());
    };
    // One file per dictation: a stale worker still decoding the last
    // dictation's chunk must not have its audio overwritten by the new one.
    let path = registry::audio_dir().join(format!("chunk-{generation}.wav"));
    capture::write_wav(&path, &trimmed)?;
    // Always local: the caller only starts this worker for local STT, since
    // chunking a paid cloud endpoint would multiply the request count.
    let t = std::time::Instant::now();
    let res = whisper::transcribe_dispatch(
        app,
        &path,
        &cfg.model_id,
        cfg.threads,
        &cfg.language,
        &cfg.vocabulary,
        cfg.use_vocabulary,
        cfg.use_gpu,
        "local",
        "",
        "",
        "",
    )
    .await;
    let _ = std::fs::remove_file(&path);
    let audio_secs = trimmed.len() as f64 / 16000.0;
    let ms = t.elapsed().as_millis();
    let ratio = if audio_secs > 0.0 {
        ms as f64 / (audio_secs * 1000.0)
    } else {
        0.0
    };
    crate::logging::log_info(
        "stt",
        &format!("chunk: {audio_secs:.2}s audio, {ms}ms decode, ratio {ratio:.2}"),
    );
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    // Review #50: a chunk failing for the last dictation must not mark the new one.
    #[test]
    fn a_stale_chunk_failure_leaves_the_new_dictation_alone() {
        let seg = Segmenter::default();
        let old = seg.reset();
        let new = seg.reset();
        seg.fail(old);
        assert!(!seg.failed.load(Ordering::Relaxed));
        seg.fail(new);
        assert!(seg.failed.load(Ordering::Relaxed));
    }

    fn frames(speech: usize, silence: usize) -> Vec<bool> {
        let mut m = vec![true; speech];
        m.extend(vec![false; silence]);
        m
    }

    fn ms_to_frames(ms: usize) -> usize {
        ms / FRAME_MS + 1
    }

    #[test]
    fn no_pause_means_no_cut() {
        // The common case: one short sentence, still talking. Must not cut.
        assert!(find_boundary(&frames(ms_to_frames(3000), 0)).is_none());
    }

    #[test]
    fn brief_gap_is_not_a_boundary() {
        // A gap between words is not a sentence break.
        assert!(find_boundary(&frames(ms_to_frames(3000), ms_to_frames(150))).is_none());
    }

    #[test]
    fn too_little_speech_is_not_a_boundary() {
        // Cutting here would hand Whisper a fragment it tends to hallucinate on.
        assert!(find_boundary(&frames(ms_to_frames(400), ms_to_frames(900))).is_none());
    }

    #[test]
    fn real_pause_cuts_inside_the_silence() {
        let speech = ms_to_frames(3000);
        let silence = ms_to_frames(900);
        let cut = find_boundary(&frames(speech, silence)).expect("boundary");
        assert!(cut > speech, "cut landed in speech at {cut} (speech ends {speech})");
        assert!(cut < speech + silence, "cut ran past the silence at {cut}");
    }

    #[test]
    fn pause_made_while_busy_still_cuts() {
        // Speech, a real pause, then more speech still going: the pause was
        // missed at the live edge (a chunk was decoding) but must still cut.
        let first = ms_to_frames(3000);
        let pause = ms_to_frames(900);
        let mut m = frames(first, pause);
        m.extend(vec![true; ms_to_frames(4000)]);
        let cut = find_boundary(&m).expect("boundary");
        assert!(cut > first && cut < first + pause, "cut at {cut}");
        // The latest qualifying pause wins.
        let mut later = m.clone();
        later.extend(vec![false; pause]);
        later.extend(vec![true; 10]);
        assert!(find_boundary(&later).unwrap() > m.len());
    }

    #[test]
    fn long_talk_without_pauses_cuts_at_a_breath() {
        let breath = ms_to_frames(BREATH_MS);
        // 9 s of talk with one breath in it: cut there.
        let mut m = frames(ms_to_frames(4000), breath);
        m.extend(vec![true; ms_to_frames(5000)]);
        let cut = find_boundary(&m).expect("boundary");
        assert!(cut > ms_to_frames(4000) && cut < ms_to_frames(4000) + breath);
        // Short so far: a breath is just a breath.
        let mut short = frames(ms_to_frames(3000), breath);
        short.extend(vec![true; ms_to_frames(1000)]);
        assert!(find_boundary(&short).is_none());
    }

    #[test]
    fn after_a_filler_chunk_the_next_pause_still_cuts() {
        // 3 s of talk, a pause: cut there. Say that chunk came back "Mm-hmm."
        let pause = ms_to_frames(900);
        let first = frames(ms_to_frames(3000), pause);
        let held = next_cut(&first, 0).expect("first pause cuts");
        // Same audio, no new pause yet: don't send the same chunk again.
        assert_eq!(next_cut(&first, held), None);
        // More talk and another pause: cut again, past the held one, so the
        // filler audio goes out inside this longer chunk.
        let mut more = first.clone();
        more.extend(frames(ms_to_frames(3000), pause));
        let cut = next_cut(&more, held).expect("background transcription keeps going");
        assert!(cut > first.len(), "cut at {cut}, second pause starts after {}", first.len());
    }

    #[test]
    fn hallucinated_outputs() {
        assert!(looks_hallucinated("..."));
        assert!(looks_hallucinated("[BLANK_AUDIO]"));
        assert!(looks_hallucinated("(sighs)"));
        assert!(looks_hallucinated("Uh... um."));
        assert!(looks_hallucinated(""));

        assert!(!looks_hallucinated("Uh, I need the report."));
        assert!(!looks_hallucinated("So the meeting is at three."));
    }
}
