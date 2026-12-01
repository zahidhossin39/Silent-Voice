// Data shared between the inline-proofreading watchers and whatever draws the
// underlines. Windows draws them with Win32 layered windows (squiggle.rs);
// macOS draws them in a transparent Tauri window (squiggle_mac.rs). Both
// consume the same list, so the type lives here rather than inside either
// renderer.

pub(crate) const MAX_SQUIGGLES: usize = 64;

/// One flagged word occurrence on screen.
///
/// Units differ by platform, deliberately: Windows works in physical pixels
/// because GDI does, macOS works in points because both the Accessibility API
/// and Tauri's window positioning do. Neither renderer ever converts, so the
/// numbers are always already in the unit its own drawing code expects.
#[derive(Clone, PartialEq, serde::Serialize)]
pub struct SquiggleInfo {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub category: Category,
    pub message: String,
    pub suggestions: Vec<String>,
    /// Char range + exact current text of the flagged span, so the fix can
    /// verify nothing changed before replacing.
    pub start: usize,
    pub end: usize,
    pub expected: String,
}

/// What kind of problem an underline marks. Drives its colour and the popup
/// title: red spelling, blue grammar, purple clarity (a CoEdIT rewrite).
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    Spelling,
    Grammar,
    Clarity,
}

/// Issue kind the rewrite pass gives its suggestions (see `rewrites.rs`).
pub const CLARITY_KIND: &str = "Clarity";

impl Category {
    /// From a `ProofIssue::kind` (Harper lint kinds, "Gector", "Learned", "Clarity").
    pub fn of(kind: &str) -> Self {
        if kind.contains("Spell") {
            Category::Spelling
        } else if kind == CLARITY_KIND {
            Category::Clarity
        } else {
            Category::Grammar
        }
    }
}

/// Overlay → watcher: actions representing either fixing a word, dismissing,
/// or adding to the vocabulary.
pub enum OverlayAction {
    Fix { start: usize, end: usize, expected: String, replacement: String },
    /// "Fix all": every fix from `fixable`, applied by the watcher from the
    /// end of the text backwards so earlier offsets stay valid.
    FixAll { fixes: Vec<FixRequest> },
    Dismiss { word: String },
    AddToVocab { word: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct FixRequest {
    pub start: usize,
    pub end: usize,
    pub expected: String,
    pub replacement: String,
}

/// What "Fix all" applies: the first suggestion of every grammar issue on
/// screen, once per issue (a wrapped issue has several strips). Spelling only
/// when the fix is obvious (`obvious_spelling`): otherwise its first
/// suggestion is a guess ("paypal" -> "papal", "nam" -> "nag") that needs your
/// eyes. Clarity rewrites are left out: they change meaning-bearing wording
/// and should be read one at a time.
pub fn fixable(infos: &[SquiggleInfo]) -> Vec<FixRequest> {
    let mut out: Vec<FixRequest> = Vec::new();
    for s in infos {
        let take = match s.category {
            Category::Grammar => true,
            Category::Spelling => obvious_spelling(&s.expected, &s.suggestions),
            Category::Clarity => false,
        };
        if !take || out.iter().any(|f| f.start == s.start && f.end == s.end) {
            continue;
        }
        if let Some(r) = s.suggestions.first() {
            out.push(FixRequest { start: s.start, end: s.end, expected: s.expected.clone(), replacement: r.clone() });
        }
    }
    out
}

/// A spelling fix with no real choice: the only suggestion, or the first one
/// is the word with two neighbouring letters swapped ("teh" -> "the"), the
/// commonest typo. One added/dropped/changed letter is NOT enough: that's
/// exactly how "paypal" -> "papal" happens.
fn obvious_spelling(word: &str, suggestions: &[String]) -> bool {
    let real: Vec<&String> = suggestions.iter().filter(|s| !s.trim().is_empty()).collect();
    let Some(first) = real.first() else { return false };
    if real.len() == 1 {
        return true;
    }
    let a: Vec<char> = word.to_lowercase().chars().collect();
    let b: Vec<char> = first.to_lowercase().chars().collect();
    if a.len() != b.len() {
        return false;
    }
    let diff: Vec<usize> = (0..a.len()).filter(|&i| a[i] != b[i]).collect();
    diff.len() == 2 && diff[1] == diff[0] + 1 && a[diff[0]] == b[diff[1]] && a[diff[1]] == b[diff[0]]
}

/// Which apps the inline checker skips. Code editors, IDEs, terminals and
/// password managers by default: code is not prose (every identifier looks
/// misspelled, and a "fix" would corrupt source), and password managers are
/// none of our business.
///
/// The rules are data (`inline_rules.json`, compiled in) so they can change
/// without touching code, and a user copy at
/// `<config dir>/SilentVoice/inline-rules.json` is read first, so it can add
/// apps or force-check one the defaults skip. First matching rule wins.
/// `match` is a lowercase substring of the process/app name, so one entry
/// covers `Code.exe`, `code` and `Visual Studio Code` across platforms.
/// Entries must be distinctive ("sublime_text", not "text").
#[derive(serde::Deserialize, Clone, Debug, PartialEq)]
pub struct AppRule {
    #[serde(rename = "match")]
    pub pattern: String,
    pub action: RuleAction,
}

#[derive(serde::Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum RuleAction {
    Ignore,
    Check,
}

#[derive(serde::Deserialize)]
struct RuleFile {
    rules: Vec<AppRule>,
}

const DEFAULT_RULES: &str = include_str!("inline_rules.json");

fn parse_rules(json: &str) -> Result<Vec<AppRule>, String> {
    let mut rules = serde_json::from_str::<RuleFile>(json).map_err(|e| e.to_string())?.rules;
    for r in &mut rules {
        r.pattern = r.pattern.to_lowercase();
    }
    Ok(rules)
}

fn rules() -> &'static [AppRule] {
    static RULES: std::sync::OnceLock<Vec<AppRule>> = std::sync::OnceLock::new();
    RULES.get_or_init(|| {
        let mut all = Vec::new();
        if let Some(path) = dirs::config_dir().map(|d| d.join("SilentVoice").join("inline-rules.json")) {
            if let Ok(json) = std::fs::read_to_string(&path) {
                match parse_rules(&json) {
                    Ok(user) => {
                        crate::logging::log_info("inline_check", &format!("loaded {} user rules from {}", user.len(), path.display()));
                        all.extend(user);
                    }
                    // A broken user file must not break checking: log, use defaults.
                    Err(e) => crate::logging::log_error("inline_check", &format!("ignoring {}: {e}", path.display())),
                }
            }
        }
        all.extend(parse_rules(DEFAULT_RULES).expect("built-in inline_rules.json is valid"));
        all
    })
}

fn decide(rules: &[AppRule], name: &str) -> bool {
    let lower = name.to_lowercase();
    rules
        .iter()
        .find(|r| lower.contains(&r.pattern))
        .is_some_and(|r| r.action == RuleAction::Ignore)
}

/// True when the focused app is one we never proofread.
pub fn is_ignored_app(name: &str) -> bool {
    decide(rules(), name)
}

/// Most text the checker reads from one field: Windows (GetText) and Linux
/// (atspi MAX_TEXT) stop here too. The text is linted on every change, so a
/// whole long document would keep a core busy and the underlines far behind.
pub const MAX_FIELD_CHARS: usize = 6000;

/// The first MAX_FIELD_CHARS chars. Offsets into the result are offsets into
/// the field, so fixes still land in the right place.
pub fn cap_field_text(text: String) -> String {
    match text.char_indices().nth(MAX_FIELD_CHARS) {
        Some((cut, _)) => text[..cut].to_string(),
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Review #47: macOS read a whole document with no cap.
    #[test]
    fn field_text_is_capped_on_a_char_boundary() {
        let long = "é".repeat(MAX_FIELD_CHARS + 10);
        let capped = cap_field_text(long);
        assert_eq!(capped.chars().count(), MAX_FIELD_CHARS);
        assert_eq!(cap_field_text("short".into()), "short");
    }

    fn strip(start: usize, category: Category, suggestions: &[&str]) -> SquiggleInfo {
        SquiggleInfo {
            x: 0,
            y: 0,
            w: 10,
            h: 10,
            category,
            message: String::new(),
            suggestions: suggestions.iter().map(|s| s.to_string()).collect(),
            start,
            end: start + 3,
            expected: "teh".into(),
        }
    }

    #[test]
    fn fix_all_takes_one_fix_per_issue_and_skips_clarity_and_unfixable() {
        let infos = vec![
            strip(0, Category::Grammar, &["the", "tea"]),
            strip(0, Category::Grammar, &["the", "tea"]), // same issue, second line
            strip(10, Category::Grammar, &[]),            // nothing to apply
            strip(20, Category::Clarity, &["shorter"]),
            strip(30, Category::Grammar, &[""]),          // a removal is still a fix
            strip(40, Category::Spelling, &["papal", "PayPal"]), // a guess: needs eyes
        ];
        let got: Vec<(usize, String)> = fixable(&infos).into_iter().map(|f| (f.start, f.replacement)).collect();
        assert_eq!(got, vec![(0, "the".into()), (30, String::new())]);
    }

    #[test]
    fn fix_all_takes_obvious_spelling_only() {
        let s = |w: &str, sugg: &[&str]| obvious_spelling(w, &sugg.iter().map(|x| x.to_string()).collect::<Vec<_>>());
        assert!(s("teh", &["the", "tea", "ten"]), "swapped neighbours");
        assert!(s("recieve", &["receive", "relieve"]), "swapped neighbours mid-word");
        assert!(s("Teh", &["The", "Tea"]), "case doesn't matter");
        assert!(s("colour", &["color"]), "the only suggestion");
        assert!(!s("paypal", &["papal", "PayPal"]), "one letter dropped is a guess");
        assert!(!s("nam", &["nag", "name"]), "one letter changed is a guess");
        assert!(!s("abc", &["cba", "bca"]), "far swap is not a typo");
        assert!(!s("teh", &[]), "nothing to apply");
    }

    #[test]
    fn a_user_rule_overrides_a_built_in_ignore() {
        let mut all = parse_rules(r#"{"rules":[{"match":"Notepad++","action":"check"},{"match":"obsidian","action":"ignore"}]}"#).unwrap();
        all.extend(parse_rules(DEFAULT_RULES).unwrap());
        assert!(!decide(&all, "notepad++.exe"), "user 'check' beats the default ignore");
        assert!(decide(&all, "Obsidian.exe"), "user can add an app");
        assert!(decide(&all, "Code.exe"), "other defaults still apply");
    }

    #[test]
    fn a_broken_rule_file_is_an_error_not_a_panic() {
        assert!(parse_rules("{not json").is_err());
        assert!(parse_rules(r#"{"rules":[{"match":"x","action":"maybe"}]}"#).is_err());
    }

    #[test]
    fn ignores_editors_and_terminals_across_platforms() {
        // Windows exe names, macOS/Linux app names — same list covers both.
        for name in [
            "Code.exe", "code", "Visual Studio Code", "Cursor.exe",
            "Antigravity IDE", "idea64.exe", "pycharm64.exe", "nvim",
            "WindowsTerminal.exe", "gnome-terminal", "1Password.exe",
        ] {
            assert!(is_ignored_app(name), "{name} should be ignored");
        }
        // Ordinary places people actually write prose must stay proofread.
        for name in [
            "chrome.exe", "WhatsApp.exe", "Slack", "notion", "Mail",
            "winword.exe", "Obsidian.exe", "Discord.exe",
        ] {
            assert!(!is_ignored_app(name), "{name} should NOT be ignored");
        }
    }
}
