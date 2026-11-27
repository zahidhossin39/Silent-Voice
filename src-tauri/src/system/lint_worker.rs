// Background lint for the inline checker.
//
// The watcher thread must keep reading underline positions while a lint runs:
// GECToR on a new sentence can take a few hundred ms, and when the lint ran on
// the watcher thread the underlines froze for that long. The watcher now hands
// each new text to this worker and keeps drawing the old issues, shifted
// through the edit by `rebase_issues`, until the fresh result comes back.
//
// Newest text wins: jobs are debounced, a job that went stale before it
// started is skipped, and a running GECToR pass stops at the next sentence.

use crate::proofread::{LintTiming, ProofIssue};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub struct LintJob {
    pub gen: u64,
    pub text: String,
    pub vocabulary: String,
    pub disabled_rules: Vec<String>,
    pub gector_sensitivity: String,
    pub submitted: Instant,
}

pub struct LintResult {
    pub gen: u64,
    pub text: String,
    pub issues: Vec<ProofIssue>,
    pub timing: LintTiming,
    /// Submit → lint start (debounce plus any wait behind an older job).
    pub waited_ms: u128,
    /// Submit → result ready.
    pub total_ms: u128,
    pub submitted: Instant,
}

pub struct LintWorker {
    tx: Sender<LintJob>,
    latest: Arc<AtomicU64>,
}

impl LintWorker {
    /// `lint` does the work (cancellable through the closure it is given);
    /// `notify` receives every result that is still current when it finishes.
    pub fn spawn<L, N>(debounce: Duration, lint: L, notify: N) -> Self
    where
        L: Fn(&LintJob, &dyn Fn() -> bool) -> Option<(Vec<ProofIssue>, LintTiming)> + Send + 'static,
        N: Fn(LintResult) + Send + 'static,
    {
        let (tx, rx) = channel::<LintJob>();
        let latest = Arc::new(AtomicU64::new(0));
        let current = latest.clone();
        std::thread::spawn(move || loop {
            let Ok(mut job) = rx.recv() else { return };
            // Trailing debounce: wait until no newer text arrives for `debounce`.
            loop {
                match rx.recv_timeout(debounce) {
                    Ok(newer) => job = newer,
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
            let stale = || current.load(Ordering::SeqCst) != job.gen;
            if stale() {
                continue;
            }
            let started = Instant::now();
            let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| lint(&job, &stale)));
            match out {
                Ok(Some((issues, timing))) if !stale() => notify(LintResult {
                    gen: job.gen,
                    text: std::mem::take(&mut job.text),
                    issues,
                    timing,
                    waited_ms: started.duration_since(job.submitted).as_millis(),
                    total_ms: job.submitted.elapsed().as_millis(),
                    submitted: job.submitted,
                }),
                Ok(_) => {} // cancelled or superseded
                Err(p) => crate::logging::log_error(
                    "inline_check",
                    &format!("lint panicked: {}", crate::logging::panic_msg(&*p)),
                ),
            }
        });
        Self { tx, latest }
    }

    pub fn submit(&self, text: String, vocabulary: &str, disabled_rules: &[String], gector_sensitivity: &str) {
        let gen = self.latest.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.tx.send(LintJob {
            gen,
            text,
            vocabulary: vocabulary.to_string(),
            disabled_rules: disabled_rules.to_vec(),
            gector_sensitivity: gector_sensitivity.to_string(),
            submitted: Instant::now(),
        });
    }

    /// Drop whatever is queued or running: its result will be ignored.
    pub fn cancel(&self) {
        self.latest.fetch_add(1, Ordering::SeqCst);
    }

    pub fn is_current(&self, gen: u64) -> bool {
        self.latest.load(Ordering::SeqCst) == gen
    }
}

/// The one changed region between two texts: `old[start..old_end]` became
/// `new[start..new_end]`; everything before and after it is unchanged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextEdit {
    pub start: usize,
    pub old_end: usize,
    pub new_end: usize,
}

impl TextEdit {
    pub fn between(old: &[char], new: &[char]) -> Self {
        let start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
        // Capped so prefix and suffix never overlap ("a b" -> "a a b").
        let max_suffix = old.len().min(new.len()) - start;
        let suffix = old
            .iter()
            .rev()
            .zip(new.iter().rev())
            .take(max_suffix)
            .take_while(|(a, b)| a == b)
            .count();
        Self { start, old_end: old.len() - suffix, new_end: new.len() - suffix }
    }

    /// Typing or a paste changes a small part of the old text. Scrolling a
    /// visible-range field, or replacing everything, changes most of it.
    pub fn is_local(&self) -> bool {
        self.old_end - self.start <= 64
    }
}

/// Move issue offsets from `old` text to `new` text. Text before the edit and
/// text after it are unchanged, so issues there stay valid (the ones after it
/// shift by the length change); issues touching the edited part are dropped
/// until the next lint result replaces the whole list.
pub fn rebase_issues(issues: &mut Vec<ProofIssue>, old: &[char], new: &[char]) {
    if old == new {
        return;
    }
    let TextEdit { start: prefix, old_end: old_edit_end, new_end: new_edit_end } = TextEdit::between(old, new);
    // An edit touching a word (typing "s" right after "teh") changes that
    // word, so an issue ending exactly at the edit only survives if the
    // characters on both sides of the boundary are not word characters.
    let word = |c: Option<&char>| c.is_some_and(|c| c.is_alphanumeric() || *c == '\'');
    let before_ok = |end: usize| end < prefix || (end == prefix && !word(old.get(prefix)) && !word(new.get(prefix)));
    let after_ok = |start: usize| {
        start > old_edit_end
            || (start == old_edit_end
                && !word(old_edit_end.checked_sub(1).and_then(|k| old.get(k)))
                && !word(new_edit_end.checked_sub(1).and_then(|k| new.get(k))))
    };
    issues.retain_mut(|i| {
        if before_ok(i.end) {
            true
        } else if after_ok(i.start) {
            i.start = i.start - old_edit_end + new_edit_end;
            i.end = i.end - old_edit_end + new_edit_end;
            true
        } else {
            false
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    fn issue(start: usize, end: usize) -> ProofIssue {
        ProofIssue { start, end, message: String::new(), kind: String::new(), suggestions: vec![] }
    }
    fn chars(s: &str) -> Vec<char> {
        s.chars().collect()
    }
    fn spans(v: &[ProofIssue]) -> Vec<(usize, usize)> {
        v.iter().map(|i| (i.start, i.end)).collect()
    }

    #[test]
    fn typing_before_an_issue_shifts_it() {
        // "teh" at 8..11; insert "big " at 4.
        let mut v = vec![issue(8, 11)];
        rebase_issues(&mut v, &chars("the cat teh dog"), &chars("the big cat teh dog"));
        assert_eq!(spans(&v), vec![(12, 15)]);
    }

    #[test]
    fn typing_after_an_issue_keeps_it() {
        let mut v = vec![issue(4, 7)];
        rebase_issues(&mut v, &chars("the teh"), &chars("the teh dog"));
        assert_eq!(spans(&v), vec![(4, 7)]);
    }

    #[test]
    fn editing_inside_an_issue_drops_it() {
        let mut v = vec![issue(0, 3), issue(4, 7), issue(8, 11)];
        rebase_issues(&mut v, &chars("aaa teh bbb"), &chars("aaa the bbb"));
        assert_eq!(spans(&v), vec![(0, 3), (8, 11)]);
    }

    #[test]
    fn deleting_text_shifts_later_issues_back() {
        let mut v = vec![issue(10, 13)];
        rebase_issues(&mut v, &chars("one two x teh"), &chars("one x teh"));
        assert_eq!(spans(&v), vec![(6, 9)]);
    }

    #[test]
    fn typing_onto_the_end_of_a_flagged_word_drops_it() {
        let mut v = vec![issue(0, 3)];
        rebase_issues(&mut v, &chars("teh"), &chars("tehs"));
        assert!(v.is_empty());
    }

    #[test]
    fn typing_onto_the_start_of_a_flagged_word_drops_it() {
        let mut v = vec![issue(4, 7)];
        rebase_issues(&mut v, &chars("the teh"), &chars("the xteh"));
        assert!(v.is_empty());
    }

    #[test]
    fn replacing_everything_drops_everything() {
        let mut v = vec![issue(0, 3), issue(4, 7)];
        rebase_issues(&mut v, &chars("abc def"), &chars("xyz"));
        assert!(v.is_empty());
    }

    #[test]
    fn repeated_text_at_the_edit_does_not_double_count() {
        // "a b" -> "a a b": prefix and suffix must not overlap; "b" moves 2..3 -> 4..5.
        let mut v = vec![issue(2, 3)];
        rebase_issues(&mut v, &chars("a b"), &chars("a a b"));
        assert_eq!(spans(&v), vec![(4, 5)]);
    }

    #[test]
    fn typing_is_a_local_edit_but_scrolling_is_not() {
        let typed = TextEdit::between(&chars("the cat sat"), &chars("the big cat sat"));
        assert_eq!(typed, TextEdit { start: 4, old_end: 4, new_end: 8 });
        assert!(typed.is_local());
        // A visible-range field scrolled by one line: first line gone, a new one in.
        let old = chars(&format!("{}\n{}", "a".repeat(80), "b".repeat(80)));
        let new = chars(&format!("{}\n{}", "b".repeat(80), "c".repeat(80)));
        assert!(!TextEdit::between(&old, &new).is_local());
    }

    #[test]
    fn worker_runs_only_the_newest_text() {
        let ran = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let ran2 = ran.clone();
        let (tx, rx) = channel();
        let w = LintWorker::spawn(
            Duration::from_millis(40),
            move |job, _| {
                ran2.lock().unwrap().push(job.text.clone());
                Some((vec![], LintTiming::default()))
            },
            move |r| tx.send(r.text).unwrap(),
        );
        for t in ["a", "ab", "abc"] {
            w.submit(t.into(), "", &[], "balanced");
        }
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), "abc");
        assert_eq!(*ran.lock().unwrap(), vec!["abc".to_string()]);
    }

    #[test]
    fn worker_drops_a_result_that_went_stale_while_running() {
        let (tx, rx) = channel();
        let (started_tx, started_rx) = channel();
        let w = LintWorker::spawn(
            Duration::from_millis(1),
            move |job, cancel| {
                if job.text == "slow" {
                    started_tx.send(()).unwrap();
                    while !cancel() {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    return None;
                }
                Some((vec![], LintTiming::default()))
            },
            move |r| tx.send(r.text).unwrap(),
        );
        w.submit("slow".into(), "", &[], "balanced");
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        w.submit("fast".into(), "", &[], "balanced");
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), "fast");
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
    }
}
