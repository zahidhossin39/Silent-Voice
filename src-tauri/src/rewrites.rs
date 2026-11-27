// Clarity rewrites for the inline checker ("clearer wording", step 8 of
// docs/grammar-vs-grammarly.md).
//
// CoEdIT rewrites each finished sentence the user has stopped typing in. The
// rewrite is diffed against the original word by word, and only the changed
// words become an underline whose single suggestion is the new wording, so
// the normal fix path (smallest edit, confirmed selection) applies it.
//
// Sentences that already have a spelling/grammar underline are skipped: fix
// the error first, then the sentence is rewritten from correct text.

use crate::proofread::ProofIssue;
use crate::system::inline_types::CLARITY_KIND;

/// The CoEdIT task prompt. Compared on sample sentences (`live_compare_
/// instructions`): "Make the sentence clear" left most wordy phrases alone,
/// "more concise" only reordered, "Remove unnecessary words" lowercased
/// sentence starts. "Simpler" turned "due to the fact that" into "because".
pub const INSTRUCTION: &str = "Make the sentence simpler";
const MIN_WORDS: usize = 5;
const MAX_WORDS: usize = 60;
/// Sentences rewritten per pass; earlier results come from CoEdIT's cache.
const MAX_PER_PASS: usize = 8;

/// Finished sentences in `chars`: char ranges that end with . ! or ? (then
/// whitespace or the end of text) and hold MIN_WORDS..=MAX_WORDS words. A line
/// break before the end restarts the sentence, so a half-typed line is skipped.
pub fn sentences(chars: &[char]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    for (i, &c) in chars.iter().enumerate() {
        if c == '\n' || c == '\r' {
            start = None;
            continue;
        }
        if start.is_none() {
            if c.is_whitespace() {
                continue;
            }
            start = Some(i);
        }
        let ends = matches!(c, '.' | '!' | '?') && chars.get(i + 1).map_or(true, |n| n.is_whitespace());
        if ends {
            let s = start.take().unwrap_or(i);
            let words = chars[s..=i].iter().collect::<String>().split_whitespace().count();
            if (MIN_WORDS..=MAX_WORDS).contains(&words) {
                out.push((s, i + 1));
            }
        }
    }
    out
}

/// Word char ranges inside `chars[s..e]`.
fn words(chars: &[char], s: usize, e: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = s;
    while i < e {
        while i < e && chars[i].is_whitespace() {
            i += 1;
        }
        let w = i;
        while i < e && !chars[i].is_whitespace() {
            i += 1;
        }
        if i > w {
            out.push((w, i));
        }
    }
    out
}

/// Turn a rewrite of the sentence `chars[span]` into one underline over the
/// changed words, or None if nothing changed.
pub fn clarity_issue(chars: &[char], span: (usize, usize), rewritten: &str) -> Option<ProofIssue> {
    let old = words(chars, span.0, span.1);
    let text = |r: &(usize, usize)| chars[r.0..r.1].iter().collect::<String>();
    let old_w: Vec<String> = old.iter().map(text).collect();
    let new_w: Vec<&str> = rewritten.split_whitespace().collect();
    let p = old_w.iter().zip(&new_w).take_while(|(a, b)| a.as_str() == **b).count();
    let max_q = old_w.len().min(new_w.len()) - p;
    let q = old_w
        .iter()
        .rev()
        .zip(new_w.iter().rev())
        .take(max_q)
        .take_while(|(a, b)| a.as_str() == **b)
        .count();
    let (mut lo, mut hi) = (p, old_w.len() - q); // changed old words: lo..hi
    let (mut nlo, mut nhi) = (p, new_w.len() - q);
    if lo == hi && nlo == nhi {
        return None;
    }
    // A pure insertion has no old word to underline: take in a neighbour.
    if lo == hi {
        if lo > 0 {
            lo -= 1;
            nlo -= 1;
        } else if hi < old_w.len() {
            hi += 1;
            nhi += 1;
        } else {
            return None;
        }
    }
    Some(ProofIssue {
        start: old[lo].0,
        end: old[hi - 1].1,
        message: "Clearer wording".into(),
        kind: CLARITY_KIND.into(),
        suggestions: vec![new_w[nlo..nhi].join(" ")],
    })
}

/// Clarity underlines for `text`. `existing` are the spelling/grammar issues
/// already found (their sentences are skipped); `rewrite` runs the model on
/// one sentence; `cancel` stops between sentences when newer text arrived.
pub fn suggest(
    text: &str,
    existing: &[ProofIssue],
    cancel: &dyn Fn() -> bool,
    rewrite: &dyn Fn(&str) -> String,
) -> Vec<ProofIssue> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let spans = sentences(&chars)
        .into_iter()
        .filter(|&(s, e)| !existing.iter().any(|i| i.start < e && i.end > s))
        .take(MAX_PER_PASS);
    for span in spans {
        if cancel() {
            break;
        }
        let sentence: String = chars[span.0..span.1].iter().collect();
        let new = rewrite(&sentence);
        // Clearer here means shorter: a same-length rewrite is a paraphrase
        // ("work" -> "job"), not an improvement worth an underline.
        if new.split_whitespace().count() < sentence.split_whitespace().count() {
            out.extend(clarity_issue(&chars, span, &new));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    #[test]
    fn finds_finished_sentences_and_skips_short_or_unfinished_ones() {
        let t = chars("Hi there. This one is long enough to count. And this one is still being typ");
        let got: Vec<String> = sentences(&t).iter().map(|&(s, e)| t[s..e].iter().collect()).collect();
        assert_eq!(got, vec!["This one is long enough to count."]);
    }

    #[test]
    fn a_line_break_restarts_the_sentence() {
        let t = chars("a list item without a stop\nThe next line is a full sentence here.");
        let got: Vec<String> = sentences(&t).iter().map(|&(s, e)| t[s..e].iter().collect()).collect();
        assert_eq!(got, vec!["The next line is a full sentence here."]);
    }

    #[test]
    fn a_full_stop_inside_a_number_is_not_a_sentence_end() {
        let t = chars("The price went up by 2.5 percent this year.");
        assert_eq!(sentences(&t), vec![(0, t.len())]);
    }

    #[test]
    fn only_the_changed_words_are_underlined() {
        let t = chars("We will make a decision about it at some point soon.");
        let i = clarity_issue(&t, (0, t.len()), "We will decide about it at some point soon.").unwrap();
        assert_eq!(t[i.start..i.end].iter().collect::<String>(), "make a decision");
        assert_eq!(i.suggestions, vec!["decide"]);
        assert_eq!(i.kind, CLARITY_KIND);
    }

    #[test]
    fn a_pure_insertion_takes_in_the_word_before() {
        let t = chars("The report was sent to the whole team today.");
        let i = clarity_issue(&t, (0, t.len()), "The final report was sent to the whole team today.").unwrap();
        assert_eq!(t[i.start..i.end].iter().collect::<String>(), "The");
        assert_eq!(i.suggestions, vec!["The final"]);
    }

    #[test]
    fn an_unchanged_rewrite_gives_no_underline() {
        let t = chars("This sentence is already perfectly clear.");
        assert!(clarity_issue(&t, (0, t.len()), "This sentence is already perfectly clear.").is_none());
    }

    /// Real CoEdIT on sample sentences; prints what it suggests and how long
    /// it takes. Needs the model:
    /// `cargo test --no-default-features --lib rewrites::tests::live -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_clarity_suggestions() {
        assert!(crate::models::registry::coedit_installed(), "CoEdIT model not installed");
        let text = "We will make a decision about the budget at some point in the near future. \
                    Due to the fact that the server was down, the team was not able to finish the work. \
                    The meeting is on Tuesday at three. \
                    In my personal opinion, it is very important to actually read the whole report.";
        for pass in ["cold", "warm"] {
            let t = std::time::Instant::now();
            let out = suggest(text, &[], &|| false, &|s| crate::coedit::rewrite(INSTRUCTION, s));
            println!("{pass} pass: {} suggestions in {}ms", out.len(), t.elapsed().as_millis());
            for i in &out {
                let old: String = text.chars().skip(i.start).take(i.end - i.start).collect();
                println!("  {old:?} -> {:?}", i.suggestions[0]);
            }
        }
    }

    /// Raw model output per instruction and sentence, with timings, for
    /// choosing INSTRUCTION. Needs the model.
    #[test]
    #[ignore]
    fn live_compare_instructions() {
        let sentences = [
            "We will make a decision about the budget at some point in the near future.",
            "Due to the fact that the server was down, the team was not able to finish the work.",
            "In my personal opinion, it is very important to actually read the whole report.",
            "The meeting is on Tuesday at three.",
        ];
        let _ = crate::coedit::rewrite("Fix grammar", "Warm the model up first."); // load once
        for instr in ["Make the sentence clear", "Make this more concise", "Make the sentence simpler", "Remove unnecessary words"] {
            println!("== {instr}");
            for s in sentences {
                let t = std::time::Instant::now();
                let out = crate::coedit::rewrite(instr, s);
                println!("  {}ms  {:?}", t.elapsed().as_millis(), out);
            }
        }
    }

    #[test]
    fn a_rewrite_that_is_not_shorter_is_not_suggested() {
        let text = "The team was not able to finish the work today.";
        let out = suggest(text, &[], &|| false, &|s| s.replace("work", "job"));
        assert!(out.is_empty());
    }

    #[test]
    fn sentences_with_an_error_underline_are_not_rewritten() {
        let text = "Teh first sentence has a typo in it. The second sentence is fine as written.";
        let typo = ProofIssue { start: 0, end: 3, message: String::new(), kind: "Spelling".into(), suggestions: vec![] };
        let seen = std::cell::RefCell::new(Vec::new());
        let out = suggest(text, &[typo], &|| false, &|s| {
            seen.borrow_mut().push(s.to_string());
            s.replace("fine as written", "fine")
        });
        assert_eq!(*seen.borrow(), vec!["The second sentence is fine as written."]);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].suggestions, vec!["fine."]);
    }
}
