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
    /// Run the slow clarity-rewrite phase after the lint (once typing pauses).
    pub rewrites: bool,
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
    /// Set on the second result of a job: the lint issues plus clarity
    /// rewrites, and how long the rewrite phase took.
    pub rewrite_ms: Option<u128>,
}

/// The slow phase: extra issues for a job, given the lint's issues.
pub type Slow = Box<dyn Fn(&LintJob, &[ProofIssue], &dyn Fn() -> bool) -> Vec<ProofIssue> + Send>;

pub struct LintWorker {
    tx: Sender<LintJob>,
    latest: Arc<AtomicU64>,
}

impl LintWorker {
    /// `lint` does the work (cancellable through the closure it is given);
    /// `notify` receives every result that is still current when it finishes.
    #[cfg(test)]
    pub fn spawn<L, N>(debounce: Duration, lint: L, notify: N) -> Self
    where
        L: Fn(&LintJob, &dyn Fn() -> bool) -> Option<(Vec<ProofIssue>, LintTiming)> + Send + 'static,
        N: Fn(LintResult) + Send + Sync + 'static,
    {
        Self::spawn_with_slow(debounce, Duration::ZERO, lint, None, notify)
    }

    /// Like `spawn`, plus a slow phase (clarity rewrites) for jobs that ask
    /// for it. It starts only after `idle` passes with no newer text, so it
    /// never runs while the user types, and its result is sent as a second
    /// `LintResult` for the same job. It runs on its own thread (review #32):
    /// a CoEdIT load inside it can't be cancelled, and on the lint thread it
    /// held back every newer underline for seconds.
    pub fn spawn_with_slow<L, N>(debounce: Duration, idle: Duration, lint: L, slow: Option<Slow>, notify: N) -> Self
    where
        L: Fn(&LintJob, &dyn Fn() -> bool) -> Option<(Vec<ProofIssue>, LintTiming)> + Send + 'static,
        N: Fn(LintResult) + Send + Sync + 'static,
    {
        let (tx, rx) = channel::<LintJob>();
        let latest = Arc::new(AtomicU64::new(0));
        let notify = Arc::new(notify);
        let slow_tx = slow.map(|slow| {
            let (stx, srx) = channel::<(LintJob, Vec<ProofIssue>, LintTiming, Instant)>();
            let current = latest.clone();
            let notify = notify.clone();
            std::thread::spawn(move || {
                while let Ok(mut handoff) = srx.recv() {
                    // Newest handoff wins.
                    while let Ok(newer) = srx.try_recv() {
                        handoff = newer;
                    }
                    let (job, issues, timing, started) = handoff;
                    let stale = || current.load(Ordering::SeqCst) != job.gen;
                    // Wait out `idle`; any newer text makes this job stale.
                    let until = Instant::now() + idle;
                    while !stale() {
                        let left = until.saturating_duration_since(Instant::now());
                        if left.is_zero() {
                            break;
                        }
                        std::thread::sleep(left.min(Duration::from_millis(10)));
                    }
                    if stale() {
                        continue;
                    }
                    let t = Instant::now();
                    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| slow(&job, &issues, &stale))) {
                        Ok(extra) if !extra.is_empty() && !stale() => {
                            let mut all = issues;
                            all.extend(extra);
                            notify(make_result(&job, all, timing, started, Some(t.elapsed().as_millis())));
                        }
                        Ok(_) => {}
                        Err(p) => crate::logging::log_error(
                            "inline_check",
                            &format!("rewrite panicked: {}", crate::logging::panic_msg(&*p)),
                        ),
                    }
                }
            });
            stx
        });
        let current = latest.clone();
        std::thread::spawn(move || {
            loop {
                let mut job = match rx.recv() {
                    Ok(j) => j,
                    Err(_) => return,
                };
                // Trailing debounce: wait until no newer text arrives for `debounce`.
                loop {
                    match rx.recv_timeout(debounce) {
                        Ok(newer) => job = newer,
                        Err(RecvTimeoutError::Timeout) => break,
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                let gen = job.gen;
                let stale = || current.load(Ordering::SeqCst) != gen;
                if stale() {
                    continue;
                }
                let started = Instant::now();
                let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| lint(&job, &stale)));
                let (issues, timing) = match out {
                    Ok(Some(r)) if !stale() => r,
                    Ok(_) => continue, // cancelled or superseded
                    Err(p) => {
                        crate::logging::log_error(
                            "inline_check",
                            &format!("lint panicked: {}", crate::logging::panic_msg(&*p)),
                        );
                        continue;
                    }
                };
                notify(make_result(&job, issues.clone(), timing, started, None));
                if let Some(stx) = slow_tx.as_ref().filter(|_| job.rewrites) {
                    let _ = stx.send((job, issues, timing, started));
                }
            }
        });
        Self { tx, latest }
    }

    pub fn submit(
        &self,
        text: String,
        vocabulary: &str,
        disabled_rules: &[String],
        gector_sensitivity: &str,
        rewrites: bool,
    ) {
        let gen = self.latest.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.tx.send(LintJob {
            gen,
            text,
            vocabulary: vocabulary.to_string(),
            disabled_rules: disabled_rules.to_vec(),
            gector_sensitivity: gector_sensitivity.to_string(),
            rewrites,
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

fn make_result(job: &LintJob, issues: Vec<ProofIssue>, timing: LintTiming, started: Instant, rewrite_ms: Option<u128>) -> LintResult {
    LintResult {
        gen: job.gen,
        text: job.text.clone(),
        issues,
        timing,
        waited_ms: started.duration_since(job.submitted).as_millis(),
        total_ms: job.submitted.elapsed().as_millis(),
        submitted: job.submitted,
        rewrite_ms,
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
            w.submit(t.into(), "", &[], "balanced", false);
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
        w.submit("slow".into(), "", &[], "balanced", false);
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        w.submit("fast".into(), "", &[], "balanced", false);
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), "fast");
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
    }

    fn slow_worker(idle_ms: u64) -> (LintWorker, std::sync::mpsc::Receiver<(String, usize, bool)>) {
        let (tx, rx) = channel();
        let w = LintWorker::spawn_with_slow(
            Duration::from_millis(1),
            Duration::from_millis(idle_ms),
            |_, _| Some((vec![issue(0, 1)], LintTiming::default())),
            Some(Box::new(|_, _, _| vec![issue(2, 3)])),
            move |r| tx.send((r.text, r.issues.len(), r.rewrite_ms.is_some())).unwrap(),
        );
        (w, rx)
    }

    #[test]
    fn the_slow_phase_sends_a_second_result_with_both_sets_of_issues() {
        let (w, rx) = slow_worker(30);
        w.submit("text".into(), "", &[], "balanced", true);
        let t = Duration::from_secs(2);
        assert_eq!(rx.recv_timeout(t).unwrap(), ("text".into(), 1, false));
        assert_eq!(rx.recv_timeout(t).unwrap(), ("text".into(), 2, true));
    }

    #[test]
    fn typing_during_the_idle_wait_skips_the_slow_phase() {
        let (w, rx) = slow_worker(300);
        w.submit("a".into(), "", &[], "balanced", true);
        let t = Duration::from_secs(2);
        assert_eq!(rx.recv_timeout(t).unwrap(), ("a".into(), 1, false));
        w.submit("ab".into(), "", &[], "balanced", true);
        assert_eq!(rx.recv_timeout(t).unwrap(), ("ab".into(), 1, false));
        assert_eq!(rx.recv_timeout(t).unwrap(), ("ab".into(), 2, true));
    }

    // Review #32: a CoEdIT reload inside the rewrite phase can't be
    // cancelled, and it ran on the lint thread, so new underlines waited
    // about 9 s behind it.
    #[test]
    fn a_slow_rewrite_never_delays_the_next_lint() {
        let (tx, rx) = channel();
        let (started_tx, started_rx) = channel();
        let started_tx = std::sync::Mutex::new(started_tx);
        let w = LintWorker::spawn_with_slow(
            Duration::from_millis(1),
            Duration::from_millis(1),
            |_, _| Some((vec![issue(0, 1)], LintTiming::default())),
            Some(Box::new(move |_, _, _| {
                let _ = started_tx.lock().unwrap().send(());
                std::thread::sleep(Duration::from_millis(1500)); // ignores cancel, like a model load
                vec![issue(2, 3)]
            })),
            move |r| { let _ = tx.send((r.text, r.rewrite_ms.is_some())); },
        );
        w.submit("a".into(), "", &[], "balanced", true);
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), ("a".into(), false));
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let t = Instant::now();
        w.submit("b".into(), "", &[], "balanced", false);
        assert_eq!(rx.recv_timeout(Duration::from_secs(3)).unwrap(), ("b".into(), false));
        assert!(t.elapsed() < Duration::from_millis(500), "lint waited {:?} behind the rewrite", t.elapsed());
        // The stale rewrite for "a" is dropped, not sent.
        assert!(rx.recv_timeout(Duration::from_millis(1700)).is_err());
    }

    #[test]
    fn jobs_without_rewrites_get_one_result() {
        let (w, rx) = slow_worker(10);
        w.submit("x".into(), "", &[], "balanced", false);
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), ("x".into(), 1, false));
        assert!(rx.recv_timeout(Duration::from_millis(150)).is_err());
    }

}
