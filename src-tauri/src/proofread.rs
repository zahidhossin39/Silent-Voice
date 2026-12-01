// Grammarly-style proofreading of transcriptions via Harper (Apache-2.0,
// pure Rust — compiles straight into the binary, no sidecar).
//
// Scope: English only, spelling + grammar + basic style. Offsets in the
// returned issues are CHAR indices (Harper's Span<char>), NOT UTF-16 units —
// the frontend must index with Array.from(text), not text.slice().
//
// The user's custom vocabulary (Settings → Custom vocabulary, same list that
// primes Whisper) doubles as the personal dictionary: those words are merged
// into Harper's dictionary so names/jargon are never flagged.

use harper_core::linting::{LintGroup, Linter, Suggestion};
use harper_core::spell::{FstDictionary, MergedDictionary, MutableDictionary};
use harper_core::{Dialect, DictWordMetadata, Document};
use serde::Serialize;
use std::sync::{Arc, Mutex};

/// Cheap heuristic: does this text look like code/JSON/template markup
/// rather than English prose? Inline proofreading polls whatever field has
/// focus, including code editors and workflow-builder expression fields
/// (n8n, VS Code, JSON viewers) — spelling/grammar rules read identifiers
/// and JSON keys as errors there. Skip proofreading entirely instead of
/// flagging them, so no squiggles are drawn on code in the first place.
fn looks_like_code(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.chars().count() < 12 {
        return false; // too short to judge reliably
    }
    // Template expressions ("{{ ... }}") are the strongest single signal —
    // n8n, Handlebars, Vue, Jinja all use this and it never appears in prose.
    if trimmed.contains("{{") && trimmed.contains("}}") {
        return true;
    }
    let chars: Vec<char> = trimmed.chars().collect();
    let mut code_punct = 0usize;
    let mut json_pairs = 0usize;
    for (i, &c) in chars.iter().enumerate() {
        if matches!(c, '{' | '}' | '[' | ']' | '`' | '<' | '>' | '|' | '\\' | '=') {
            code_punct += 1;
        }
        if c == ':' && i > 0 && chars[i - 1] == '"' {
            json_pairs += 1;
        }
    }
    // Two or more `"key":` pairs is unambiguously JSON.
    if json_pairs >= 2 {
        return true;
    }
    // Prose rarely exceeds a couple percent of structural punctuation;
    // code/JSON bodies are dense with it.
    // A ratio alone is too volatile on short text, where 2 symbols in a sentence is already over 6%.
    if code_punct < 3 {
        return false;
    }
    code_punct as f64 / chars.len() as f64 > 0.06
}

// Building the dictionary + curated LintGroup takes tens of ms and check()
// runs several times a second while inline proofreading — cache it and only
// rebuild when the vocabulary or disabled rules actually change.
struct CachedLinter {
    vocabulary: String,
    disabled_rules: Vec<String>,
    dict: Arc<MergedDictionary>,
    linter: LintGroup,
}

static LINTER_CACHE: Mutex<Option<CachedLinter>> = Mutex::new(None);

fn build_linter(vocabulary: &str, disabled_rules: &[String]) -> (Arc<MergedDictionary>, LintGroup) {
    let mut dict = MergedDictionary::new();
    dict.add_dictionary(FstDictionary::curated());

    let custom: Vec<&str> = vocabulary
        .split([',', '\n'])
        .map(str::trim)
        .filter(|w| !w.is_empty())
        .collect();
    if !custom.is_empty() {
        let mut user = MutableDictionary::new();
        for &w in &custom {
            // Harper tokenizes on punctuation, so "whisper.cpp" is checked as
            // "whisper" + "cpp" — whitelist each sub-token too, plus a
            // lowercase variant so sentence position doesn't re-flag it.
            for part in w
                .split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '-')
                .filter(|p| !p.is_empty())
                .chain(std::iter::once(w))
            {
                user.append_word_str(part, DictWordMetadata::default());
                user.append_word_str(&part.to_lowercase(), DictWordMetadata::default());
            }
        }
        dict.add_dictionary(Arc::new(user));
    }

    let dict = Arc::new(dict);
    let mut linter = LintGroup::new_curated(dict.clone(), Dialect::American);
    linter.config.set_rule_enabled("LongSentences", false);
    for rule in disabled_rules {
        linter.config.set_rule_enabled(rule, false);
    }
    (dict, linter)
}

/// Harper can flag one misspelled word twice ("nam": Spelling, plus
/// Capitalization to "Nam"). Both got drawn and the blue one hid the red, so
/// one word gets one issue: the Spelling one. But the twin's fix can be the
/// right one ("paypal" -> "PayPal" while spelling offers "papal"), so a twin
/// fix that is the same word in another case AND a real dictionary entry
/// becomes the second suggestion. The dictionary check keeps sentence-start
/// noise like "Recieve" out.
fn merge_same_span_into_spelling(issues: &mut Vec<ProofIssue>, text: &str, dict: &dyn harper_core::spell::Dictionary) {
    let spelled: Vec<usize> = (0..issues.len()).filter(|&i| issues[i].kind == "Spelling").collect();
    for &s in &spelled {
        let (start, end) = (issues[s].start, issues[s].end);
        let word: String = text.chars().skip(start).take(end - start).collect();
        let case_fixes: Vec<String> = issues
            .iter()
            .filter(|o| o.kind != "Spelling" && o.start == start && o.end == end)
            .flat_map(|o| o.suggestions.iter().cloned())
            .filter(|f| f != &word && f.to_lowercase() == word.to_lowercase() && dict.contains_exact_word_str(f))
            .collect();
        let sugg = &mut issues[s].suggestions;
        for f in case_fixes {
            if !sugg.contains(&f) {
                sugg.insert(sugg.len().min(1), f);
                sugg.truncate(3);
            }
        }
    }
    let spans: Vec<(usize, usize)> = spelled.iter().map(|&s| (issues[s].start, issues[s].end)).collect();
    issues.retain(|i| i.kind == "Spelling" || !spans.contains(&(i.start, i.end)));
}

#[derive(Serialize, Clone)]
pub struct ProofIssue {
    /// Char-index range into the checked text (exclusive end).
    pub start: usize,
    pub end: usize,
    /// Human-readable problem description.
    pub message: String,
    /// Lint category (e.g. "Spelling", "Grammar") for possible filtering.
    pub kind: String,
    /// Replacement suggestions (best first), already rendered as strings.
    pub suggestions: Vec<String>,
}

/// Check `text`, treating each word of `vocabulary` (comma/newline separated)
/// as correctly spelled. `disabled_rules` holds Harper rule ids the user
/// turned off in Settings (unknown ids are ignored by Harper).
/// Drop a "capitalize" fix on the first word. For checked text that starts
/// mid-sentence (the top line of a scrolled field), not a real sentence start.
pub fn drop_opening_capital(issues: &mut Vec<ProofIssue>, text: &str) {
    let first_end = text.chars().position(|c| c.is_whitespace()).unwrap_or(text.chars().count());
    issues.retain(|i| !(i.kind == "Capitalization" && i.start < first_end));
}

/// An insertion at `at` shown as a fix on the word starting at `from`: keep
/// everything in between ("home. " + "I " → "home. I "), not just the word.
fn widened_insertion(chars: &[char], from: usize, at: usize, insert: &str) -> String {
    let mut s: String = chars[from..at].iter().collect();
    s.push_str(insert);
    s
}

pub fn check(text: &str, vocabulary: &str, disabled_rules: &[String], gector_sensitivity: &str) -> Vec<ProofIssue> {
    check_timed(text, vocabulary, disabled_rules, gector_sensitivity, &|| false)
        .map(|(issues, _)| issues)
        .unwrap_or_default()
}

/// Where a lint spent its time, for the inline checker's timing log.
#[derive(Debug, Default, Clone, Copy)]
pub struct LintTiming {
    pub harper_ms: u128,
    pub gector_ms: u128,
}

/// `check` plus timings, cancellable between GECToR sentences. None means
/// `cancel` said the text went stale before the lint finished.
pub fn check_timed(
    text: &str,
    vocabulary: &str,
    disabled_rules: &[String],
    gector_sensitivity: &str,
    cancel: &dyn Fn() -> bool,
) -> Option<(Vec<ProofIssue>, LintTiming)> {
    let mut timing = LintTiming::default();
    if looks_like_code(text) {
        return Some((Vec::new(), timing));
    }
    let harper_start = std::time::Instant::now();

    let custom_lower: std::collections::HashSet<String> = vocabulary
        .split([',', '\n'])
        .map(str::trim)
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase())
        .collect();

    let mut cache_guard = LINTER_CACHE.lock().unwrap();
    let stale = match cache_guard.as_ref() {
        Some(c) => c.vocabulary != vocabulary || c.disabled_rules != disabled_rules,
        None => true,
    };
    if stale {
        let (dict, linter) = build_linter(vocabulary, disabled_rules);
        *cache_guard = Some(CachedLinter {
            vocabulary: vocabulary.to_string(),
            disabled_rules: disabled_rules.to_vec(),
            dict,
            linter,
        });
    }
    let cached = cache_guard.as_mut().unwrap();

    let doc = Document::new_plain_english(text, &*cached.dict);

    let mut issues: Vec<ProofIssue> = cached
        .linter
        .lint(&doc)
        .into_iter()
        .map(|l| ProofIssue {
            start: l.span.start,
            end: l.span.end,
            message: l.message,
            kind: format!("{:?}", l.lint_kind),
            suggestions: l
                .suggestions
                .iter()
                .filter_map(|s| match s {
                    Suggestion::ReplaceWith(chars) => Some(chars.iter().collect::<String>()),
                    Suggestion::InsertAfter(chars) => {
                        let mut s: String = text.chars().skip(l.span.start).take(l.span.end - l.span.start).collect();
                        s.extend(chars.iter());
                        Some(s)
                    }
                    Suggestion::Remove => Some(String::new()),
                })
                .take(3)
                .collect(),
        })
        .collect();
    merge_same_span_into_spelling(&mut issues, text, &*cached.dict);
    drop(cache_guard); // don't hold the linter lock through GECToR below
    timing.harper_ms = harper_start.elapsed().as_millis();
    // Scan text for consecutive duplicate words
    let chars: Vec<char> = text.chars().collect();
    struct Word {
        start: usize,
        end: usize,
        text: String,
    }
    let mut words = Vec::new();
    let mut in_word = false;
    let mut word_start = 0;
    for (idx, &c) in chars.iter().enumerate() {
        let is_word_char = c.is_alphanumeric() || c == '\'' || c == '-';
        if is_word_char {
            if !in_word {
                word_start = idx;
                in_word = true;
            }
        } else {
            if in_word {
                let word_text: String = chars[word_start..idx].iter().collect();
                words.push(Word {
                    start: word_start,
                    end: idx,
                    text: word_text,
                });
                in_word = false;
            }
        }
    }
    if in_word {
        let word_text: String = chars[word_start..chars.len()].iter().collect();
        words.push(Word {
            start: word_start,
            end: chars.len(),
            text: word_text,
        });
    }

    // Find duplicate pairs
    for i in 0..words.len().saturating_sub(1) {
        let w1 = &words[i];
        let w2 = &words[i + 1];
        if w1.text.to_lowercase() == w2.text.to_lowercase() {
            // Check if they are separated only by whitespace (spaces, tabs, newlines)
            let sep_slice = &chars[w1.end..w2.start];
            if !sep_slice.is_empty() && sep_slice.iter().all(|&c| c == ' ' || c == '\t' || c == '\n' || c == '\r') {
                let start = w1.start;
                let end = w2.end;
                // Skip adding it if any existing Harper issue already overlaps that exact range (avoid duplicates)
                let overlaps = issues.iter().any(|hi| hi.start < end && start < hi.end);
                if !overlaps {
                    issues.push(ProofIssue {
                        start,
                        end,
                        message: format!("Repeated word: '{}'", w1.text),
                        kind: "Repetition".to_string(),
                        suggestions: vec![w1.text.clone()],
                    });
                }
            }
        }
    }

    // --- GECToR Integration ---
    if !disabled_rules.iter().any(|r| r == "Gector") {
        let gector_start = std::time::Instant::now();
        let gector_edits = crate::gector::check_cancellable(text, gector_sensitivity, cancel)?;
        timing.gector_ms = gector_start.elapsed().as_millis();
        for edit in gector_edits {
            let mut start = edit.start;
            let end = edit.end;
            let mut suggestion = edit.replacement.clone();
            
            if start == end && edit.tag.starts_with("$APPEND_") {
                if let Some(prev_w) = words.iter().rev().find(|w| w.end <= start) {
                    suggestion = widened_insertion(&chars, prev_w.start, start, &suggestion);
                    start = prev_w.start;
                }
            }

            let overlaps = issues.iter().any(|hi| hi.start < end && start < hi.end);
            if !overlaps {
                // The popup already shows the before → after visually, so the
                // message stays a plain description of the problem rather than
                // repeating "'told' -> 'tell'", which read as technical noise.
                issues.push(ProofIssue {
                    start,
                    end,
                    message: edit.message.clone(),
                    kind: "Context".to_string(),
                    suggestions: vec![suggestion],
                });
            }
        }
    }
    // -------------------------

    // "Filler" is our own pseudo-rule id, honoring the same Settings toggles
    // as Harper's rules.
    let filler_enabled = !disabled_rules.iter().any(|r| r == "Filler");
    for word in &words {
        if !filler_enabled {
            break;
        }
        let text_lower = word.text.to_lowercase();
        if crate::system::textfmt::FILLER_WORDS.contains(&text_lower.as_str()) && !custom_lower.contains(&text_lower) {
            let mut start = word.start;
            let mut end = word.end;
            
            if end < chars.len() && chars[end] == ' ' {
                end += 1;
            } else if start > 0 && chars[start - 1] == ' ' {
                start -= 1;
            }
            
            // A filler beats whatever Harper said about the same span (e.g.
            // "capitalize um" at sentence start) — removing it is the fix.
            issues.retain(|hi| !(hi.start < end && start < hi.end));
            issues.push(ProofIssue {
                start,
                end,
                message: format!("Filler word: '{}'", word.text),
                kind: "Filler".to_string(),
                suggestions: vec![String::new()],
            });
        }
    }

    issues.sort_by_key(|i| i.start);
    Some((issues, timing))
}

#[cfg(test)]
mod tests {
    // Review #31: a scrolled field's visible text starts mid-sentence; its first
    // word must not get a "capitalize" fix.
    #[test]
    fn a_mid_sentence_start_gets_no_capital_fix() {
        let text = "onto the next page and then we stop.";
        let mut issues = super::check(text, "", &["Gector".to_string()], "balanced");
        assert!(issues.iter().any(|i| i.start == 0 && i.kind == "Capitalization"),
            "expected Harper to flag the opening word: {:?}", issues.iter().map(|i| (i.start, &i.kind)).collect::<Vec<_>>());
        super::drop_opening_capital(&mut issues, text);
        assert!(!issues.iter().any(|i| i.start == 0 && i.kind == "Capitalization"));
    }

    // Review #26: "home. Was" used to become "homeI Was".
    #[test]
    fn an_insertion_after_punctuation_keeps_the_punctuation() {
        let chars: Vec<char> = "I was home. Was it fine".chars().collect();
        assert_eq!(super::widened_insertion(&chars, 6, 12, "I "), "home. I ");
    }

    use super::*;

    /// "nam" got a spelling AND a capitalization lint ("Nam"); both were
    /// drawn and the blue one covered the red. One word, one issue: spelling.
    #[test]
    fn a_misspelled_word_gets_only_the_spelling_issue() {
        let text = "my nam is Sam";
        let on_nam: Vec<String> = check(text, "", &["Gector".to_string()], "medium")
            .into_iter()
            .filter(|i| i.start == 3 && i.end == 6)
            .map(|i| i.kind)
            .collect();
        assert_eq!(on_nam, vec!["Spelling".to_string()]);
    }

    /// The dropped twin's case fix must survive: "paypal" used to offer only
    /// papal/papa/pascal once the Capitalization twin ("PayPal") was dropped.
    #[test]
    fn a_dropped_case_fix_becomes_the_second_suggestion() {
        let text = "send it by paypal or nyc mail";
        let issues = check(text, "", &["Gector".to_string()], "medium");
        let on = |w: &str| {
            let start = text.find(w).unwrap();
            issues.iter().filter(|i| i.start == start).map(|i| (i.kind.clone(), i.suggestions.clone())).collect::<Vec<_>>()
        };
        let paypal = on("paypal");
        assert_eq!(paypal.len(), 1, "{paypal:?}");
        assert_eq!(paypal[0].0, "Spelling");
        assert_eq!(paypal[0].1.get(1).map(String::as_str), Some("PayPal"), "{paypal:?}");
        assert!(paypal[0].1.len() <= 3);
        assert!(on("nyc")[0].1.contains(&"NYC".to_string()), "{:?}", on("nyc"));
    }

    /// A sentence-start "Recieve" is not a dictionary word, so it must not
    /// be offered as a fix for "recieve".
    #[test]
    fn a_capitalized_misspelling_is_not_offered() {
        let issues = check("recieve it", "", &["Gector".to_string()], "medium");
        let s = &issues.iter().find(|i| i.start == 0 && i.kind == "Spelling").unwrap().suggestions;
        assert!(!s.contains(&"Recieve".to_string()), "{s:?}");
        assert_eq!(s[0], "receive");
    }

    /// Blast-radius probe: raw Harper lints (before the spelling dedupe) on
    /// words likely to get two lints on one span. Prints each pair the
    /// dedupe drops, with both suggestion lists.
    #[test]
    #[ignore]
    fn probe_same_span_pairs() {
        let (dict, mut linter) = build_linter("", &[]);
        let samples = [
            "my nam is sam", "i use an iphone and youtube daily", "see you on monday in january",
            "she speaks english and french", "teh cat", "recieve the paypal invoice from github",
            "i live in london near the thames", "ive got a macbook and an ipad", "dont do it",
            "its a nice day in paris", "my freind from nyc texted", "we use javascript and typescript",
            "ok so wifi is down", "he said im fine", "the usa and uk", "visit ebay or linkedin",
            "the cia and fbi", "mr smith and dr jones", "tuesday wedensday", "a ai model",
        ];
        let mut dropped = 0;
        for text in samples {
            let doc = Document::new_plain_english(text, &*dict);
            let lints = linter.lint(&doc);
            for s in lints.iter().filter(|l| format!("{:?}", l.lint_kind) == "Spelling") {
                for o in lints.iter().filter(|l| l.span == s.span && format!("{:?}", l.lint_kind) != "Spelling") {
                    dropped += 1;
                    let w: String = text.chars().skip(s.span.start).take(s.span.end - s.span.start).collect();
                    let sug = |l: &harper_core::linting::Lint| format!("{:?}", l.suggestions.iter().take(3).collect::<Vec<_>>());
                    println!("{w:?}: KEEP Spelling {}  |  DROP {:?} {}", sug(s), o.lint_kind, sug(o));
                }
            }
        }
        println!("pairs dropped: {dropped}");
        for text in samples {
            for i in check(text, "", &["Gector".to_string()], "medium").into_iter().filter(|i| i.kind == "Spelling") {
                let w: String = text.chars().skip(i.start).take(i.end - i.start).collect();
                println!("AFTER {w:?} -> {:?}", i.suggestions);
            }
        }
    }

    /// Prints each issue's word, kind and category for the WhatsApp sample.
    /// Needs the GECToR model: `cargo test --no-default-features --lib
    /// proofread::tests::live_kinds -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_kinds() {
        for text in ["yo i yo nam is a hreo and to the heroen how are youo nice to meat you", "My nam is Sam."] {
        for i in check(text, "", &[], "medium") {
            let w: String = text.chars().skip(i.start).take(i.end - i.start).collect();
            println!("{w:?} kind={} cat={:?} sugg={:?} msg={:?}", i.kind, crate::system::inline_types::Category::of(&i.kind), i.suggestions, i.message);
        }
        }
    }

    #[test]
    fn skips_json_and_template_text() {
        let json_text = r#"{ "article": { "title": {{ JSON.stringify($('Code in JavaScript').item.json.title) }}, "body_markdown": {{ JSON.stringify($('Code in JavaScript').item.json.body_markdown) }}, "published": false, "tags": {{ JSON.stringify($('Code in JavaScript').item.json.tags) }}, "main_image": } }"#;
        let issues = check(json_text, "", &[], "balanced");
        assert!(issues.is_empty(), "expected code to be skipped, got: {:?}", issues.iter().map(|i| &i.message).collect::<Vec<_>>());

        let plain_json = r#"{"name": "value", "count": 42, "active": true}"#;
        let issues = check(plain_json, "", &[], "balanced");
        assert!(issues.is_empty(), "expected plain JSON to be skipped, got: {:?}", issues.iter().map(|i| &i.message).collect::<Vec<_>>());
    }

    #[test]
    fn still_checks_normal_prose_with_occasional_punctuation() {
        // Real English with a semicolon and a parenthetical should NOT be
        // mistaken for code by the punctuation-density heuristic.
        let issues = check("This is a mispeled word; it happens sometimes (rarely).", "", &[], "balanced");
        assert!(
            issues.iter().any(|i| i.kind.contains("Spell")),
            "expected prose to still be checked, got: {:?}",
            issues.iter().map(|i| &i.message).collect::<Vec<_>>()
        );
    }

    #[test]
    fn flags_misspelling_and_respects_vocabulary() {
        let issues = check("This is a mispelled word.", "", &[], "balanced");
        assert!(
            issues.iter().any(|i| i.kind.contains("Spell")),
            "expected a spelling issue, got: {:?}",
            issues.iter().map(|i| &i.message).collect::<Vec<_>>()
        );

        // The same "word" whitelisted via vocabulary must not be flagged.
        let issues = check("Tauri and whisper.cpp are neat.", "Tauri, whisper.cpp", &[], "balanced");
        assert!(
            !issues.iter().any(|i| i.kind.contains("Spell")),
            "vocabulary words were still flagged: {:?}",
            issues.iter().map(|i| &i.message).collect::<Vec<_>>()
        );
    }

    #[test]
    fn clean_text_has_no_issues() {
        let issues = check("This sentence is perfectly fine.", "", &[], "balanced");
        assert!(issues.is_empty(), "unexpected issues: {:?}",
            issues.iter().map(|i| &i.message).collect::<Vec<_>>());
    }

    #[test]
    fn test_repeated_word_the_the() {
        let issues = check("the the cat sat", "", &[], "balanced");
        let rep_issues: Vec<_> = issues.iter().filter(|i| i.kind == "Repetition").collect();
        assert_eq!(rep_issues.len(), 1);
        assert_eq!(rep_issues[0].start, 0);
        assert_eq!(rep_issues[0].end, 7);
        assert!(rep_issues[0].suggestions.contains(&"the".to_string()));
    }

    #[test]
    fn test_repeated_word_popup() {
        let issues = check("my pop-up pop-up window", "", &[], "balanced");
        let rep_issues: Vec<_> = issues.iter().filter(|i| i.kind == "Repetition").collect();
        assert_eq!(rep_issues.len(), 1);
        assert_eq!(rep_issues[0].start, 3);
        assert_eq!(rep_issues[0].end, 16);
        assert_eq!(rep_issues[0].message, "Repeated word: 'pop-up'");
        assert_eq!(rep_issues[0].suggestions, vec!["pop-up".to_string()]);
    }

    #[test]
    fn test_repeated_word_clean() {
        let issues = check("this sentence is clean", "", &[], "balanced");
        let rep_issues: Vec<_> = issues.iter().filter(|i| i.kind == "Repetition").collect();
        assert!(rep_issues.is_empty());
    }

    #[test]
    fn test_repeated_word_case_insensitive() {
        let issues = check("The the cat sat", "", &[], "balanced");
        let rep_issues: Vec<_> = issues.iter().filter(|i| i.kind == "Repetition").collect();
        assert_eq!(rep_issues.len(), 1);
        assert_eq!(rep_issues[0].start, 0);
        assert_eq!(rep_issues[0].end, 7);
        assert!(
            rep_issues[0].suggestions.contains(&"The".to_string())
                || rep_issues[0].suggestions.contains(&"the".to_string())
        );
    }

    #[test]
    fn long_sentences_do_not_produce_lint() {
        // A sentence with more than 50 words should not produce a "sentence is X words long" lint.
        let long_sentence = "This is a very long sentence that has a lot of words to ensure that it exceeds the default long sentence threshold of fifty words which would normally trigger the long sentence style lint from harper core but since we disabled it there should be no issues at all in this text.";
        let issues = check(long_sentence, "", &[], "balanced");
        let long_sentence_issues: Vec<_> = issues
            .iter()
            .filter(|i| i.message.contains("words long"))
            .collect();
        assert!(
            long_sentence_issues.is_empty(),
            "expected no long sentence lint, got: {:?}",
            long_sentence_issues.iter().map(|i| &i.message).collect::<Vec<_>>()
        );
    }

    #[test]
    fn test_insertion_suggestion() {
        // The Oxford comma lint uses InsertAfter.
        let issues = check("I like apples, oranges and bananas.", "", &[], "balanced");
        let comma_issues: Vec<_> = issues
            .iter()
            .filter(|i| i.message.contains("Oxford comma"))
            .collect();
        
        assert!(!comma_issues.is_empty(), "expected an Oxford comma lint");
        assert!(!comma_issues[0].suggestions.is_empty(), "expected a suggestion for the insertion lint");
        // The span should be around 'oranges', so inserting ',' makes it 'oranges,'
        assert!(comma_issues[0].suggestions.iter().any(|s| s.contains(",")));
    }

    #[test]
    fn disabled_rules_are_respected() {
        // Same text as test_insertion_suggestion, but with the Oxford comma
        // rule disabled — the lint must disappear. This also pins the rule id:
        // if Harper renames "OxfordComma", this test fails loudly.
        let issues = check(
            "I like apples, oranges and bananas.",
            "",
            &["OxfordComma".to_string()],
            "balanced",
        );
        assert!(
            !issues.iter().any(|i| i.message.contains("Oxford comma")),
            "OxfordComma rule was disabled but still fired"
        );
    }

    #[test]
    fn test_filler_words_trailing_space() {
        let issues = check("um I think we should go", "", &[], "balanced");
        let filler_issues: Vec<_> = issues.iter().filter(|i| i.kind == "Filler").collect();
        assert_eq!(filler_issues.len(), 1);
        assert_eq!(filler_issues[0].start, 0);
        assert_eq!(filler_issues[0].end, 3);
        assert_eq!(filler_issues[0].suggestions, vec!["".to_string()]);
    }

    #[test]
    fn test_filler_words_substring_safety() {
        let issues = check("the drum is loud", "", &[], "balanced");
        assert!(!issues.iter().any(|i| i.kind == "Filler"));
        
        let issues2 = check("give him a hug", "", &[], "balanced");
        assert!(!issues2.iter().any(|i| i.kind == "Filler"));
    }

    #[test]
    fn test_filler_words_whitelisted() {
        let issues = check("um", "um", &[], "balanced");
        assert!(!issues.iter().any(|i| i.kind == "Filler"));
    }

    #[test]
    fn test_filler_words_case_and_punctuation() {
        let issues = check("Um, let me think", "", &[], "balanced");
        let filler_issues: Vec<_> = issues.iter().filter(|i| i.kind == "Filler").collect();
        assert_eq!(filler_issues.len(), 1);
        assert_eq!(filler_issues[0].start, 0);
        assert_eq!(filler_issues[0].end, 2);
    }

    #[test]
    fn prose_with_a_few_symbols_is_not_code() {
        assert!(!looks_like_code("Press <Enter> to continue ok"));
        assert!(!looks_like_code("he said x=1 and y=2 fine"));
        assert!(!looks_like_code("yes | no | maybe pick one"));
        assert!(!looks_like_code("a > b > c ordering"));
    }

    #[test]
    fn real_code_is_still_detected() {
        assert!(looks_like_code(r#"{"key": "value", "key2": 42}"#));
        assert!(looks_like_code("Hello {{ name }}"));
        assert!(looks_like_code("const result = [1, 2, 3].map(x => x * 2);"));
    }
}
