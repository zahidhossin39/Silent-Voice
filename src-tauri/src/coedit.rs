use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use ndarray::{Array2, Array3};
use ort::session::Session;
use ort::value::Tensor;
use tokenizers::Tokenizer;

struct Coedit {
    encoder: std::sync::Mutex<Session>,
    decoder: std::sync::Mutex<Session>,
    tokenizer: Tokenizer,
}

static COEDIT: Mutex<Option<Arc<Coedit>>> = Mutex::new(None);
static LAST_USED: Mutex<Option<Instant>> = Mutex::new(None);
static CACHE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();

fn cache_get(key: &str) -> Option<String> {
    CACHE
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .ok()
        .and_then(|m| m.get(key).cloned())
}

fn cache_put(key: String, value: String) {
    if let Ok(mut m) = CACHE.get_or_init(|| Mutex::new(HashMap::new())).lock() {
        // Crude bound: repeated dictation rarely exceeds this; clear wholesale
        // rather than track LRU.
        if m.len() >= 256 {
            m.clear();
        }
        m.insert(key, value);
    }
}

#[cfg(test)]
fn is_loaded() -> bool {
    COEDIT.lock().map(|g| g.is_some()).unwrap_or(false)
}

pub fn unload_if_idle(max_idle: Duration) {
    let idle = LAST_USED
        .lock()
        .ok()
        .and_then(|t| *t)
        .map(|t| t.elapsed() >= max_idle)
        .unwrap_or(false);
    if idle {
        if let Ok(mut slot) = COEDIT.lock() {
            if slot.take().is_some() {
                crate::logging::log_info("coedit", "unloaded idle model");
            }
        }
        if let Ok(mut t) = LAST_USED.lock() {
            *t = None;
        }
    }
}

fn init_coedit() -> Option<Coedit> {
    let base_dir = crate::models::registry::coedit_dir();

    let encoder_path = base_dir.join("encoder_model_int8.onnx");
    let decoder_path = base_dir.join("decoder_model_int8.onnx");
    let tokenizer_path = base_dir.join("tokenizer.json");

    if !encoder_path.exists() || !decoder_path.exists() || !tokenizer_path.exists() {
        return None;
    }

    crate::onnx::ensure_runtime()?;

    // Using ALL logical cores thrashes BLAS on hyperthreaded CPUs — use half.
    let cores = std::thread::available_parallelism().map(|x| x.get()).unwrap_or(4);
    let threads = (cores / 2).max(2);

    let encoder = match Session::builder()
        .and_then(|b| b.with_optimization_level(ort::session::builder::GraphOptimizationLevel::Level3))
        .and_then(|b| b.with_intra_threads(threads))
        .and_then(|b| b.with_inter_threads(1))
        .and_then(|b| b.commit_from_file(&encoder_path))
    {
        Ok(s) => s,
        Err(e) => {
            crate::logging::log_error("coedit", &format!("Failed to load ONNX encoder session: {}", e));
            return None;
        }
    };

    let decoder = match Session::builder()
        .and_then(|b| b.with_optimization_level(ort::session::builder::GraphOptimizationLevel::Level3))
        .and_then(|b| b.with_intra_threads(threads))
        .and_then(|b| b.with_inter_threads(1))
        .and_then(|b| b.commit_from_file(&decoder_path))
    {
        Ok(s) => s,
        Err(e) => {
            crate::logging::log_error("coedit", &format!("Failed to load ONNX decoder session: {}", e));
            return None;
        }
    };

    let tokenizer = match Tokenizer::from_file(&tokenizer_path) {
        Ok(t) => t,
        Err(e) => {
            crate::logging::log_error("coedit", &format!("Failed to load tokenizer: {}", e));
            return None;
        }
    };

    Some(Coedit {
        encoder: std::sync::Mutex::new(encoder),
        decoder: std::sync::Mutex::new(decoder),
        tokenizer,
    })
}

pub fn prewarm() {
    let mut slot = match COEDIT.lock() {
        Ok(s) => s,
        Err(_) => return,
    };
    if slot.is_none() {
        *slot = init_coedit().map(Arc::new);
    }
}

/// Grammar-fix `text` (the dictation pass).
pub fn correct(text: &str) -> String {
    // One sentence at a time: the decoder has a step cap, and the model was
    // trained on single sentences. Whitespace around each piece is kept as is.
    split_sentences(text)
        .into_iter()
        .map(|r| {
            let piece = &text[r];
            let core = piece.trim();
            if core.is_empty() {
                return piece.to_string();
            }
            let lead = &piece[..piece.len() - piece.trim_start().len()];
            let trail = &piece[piece.trim_end().len()..];
            format!("{lead}{}{trail}", rewrite("Fix grammar", core))
        })
        .collect()
}

/// Byte ranges of the sentences in `text`, each with its trailing whitespace,
/// together covering the whole text. A sentence ends at `.`, `!` or `?`
/// followed by whitespace and then a capital letter or digit, so "e.g. the"
/// stays in one piece.
fn split_sentences(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut i = 0;
    while i < chars.len() {
        if matches!(chars[i].1, '.' | '!' | '?') {
            let mut j = i + 1;
            while j < chars.len() && chars[j].1.is_whitespace() {
                j += 1;
            }
            if j > i + 1 && j < chars.len() && (chars[j].1.is_uppercase() || chars[j].1.is_ascii_digit()) {
                out.push(start..chars[j].0);
                start = chars[j].0;
                i = j;
                continue;
            }
        }
        i += 1;
    }
    if start < text.len() {
        out.push(start..text.len());
    }
    out
}

/// The highest-scoring token, skipping NaN scores (comparing a NaN used to
/// panic); None when every score is NaN.
fn best_token(logits: &[f32]) -> Option<i64> {
    logits
        .iter()
        .enumerate()
        .filter(|(_, v)| !v.is_nan())
        .max_by(|a, b| a.1.total_cmp(b.1))
        .map(|(i, _)| i as i64)
}

/// Run one CoEdIT instruction ("Fix grammar", "Make the sentence clear", ...)
/// on `text`. Returns `text` unchanged when the model is missing, fails, or
/// produces something the guards below reject.
pub fn rewrite(instruction: &str, text: &str) -> String {
    let text_trim = text.trim();
    if text_trim.is_empty() {
        return text.to_string();
    }

    // Gate: single-word utterances ("yes", "okay", a command) get no useful
    // grammar correction and risk being mangled — skip the model.
    if text_trim.split_whitespace().count() < 2 {
        return text.to_string();
    }

    // Cache: identical prior input returns instantly, no model call.
    let key = format!("{instruction}\n{text_trim}");
    if let Some(hit) = cache_get(&key) {
        return hit;
    }

    let coedit = {
        let mut slot = match COEDIT.lock() {
            Ok(s) => s,
            Err(_) => return text.to_string(),
        };
        if slot.is_none() {
            *slot = init_coedit().map(Arc::new);
        }
        slot.clone()
    };

    let Some(c) = coedit else {
        return text.to_string();
    };
    if let Ok(mut t) = LAST_USED.lock() {
        *t = Some(Instant::now());
    }

    let prompt = format!("{instruction}: {text_trim}");
    let encoding = match c.tokenizer.encode(prompt, true) {
        Ok(e) => e,
        Err(_) => return text.to_string(),
    };
    // A character outside T5's vocabulary (a Chinese name, an emoji, "{")
    // encodes as <unk> and would be dropped from the output: keep the words.
    if c.tokenizer.token_to_id("<unk>").map_or(false, |unk| encoding.get_ids().contains(&unk)) {
        return text.to_string();
    }

    let input_ids: Vec<i64> = encoding.get_ids().iter().map(|&x| x as i64).collect();
    let attn: Vec<i64> = encoding.get_attention_mask().iter().map(|&x| x as i64).collect();
    let enc_len = input_ids.len();

    let input_ids_arr = match Array2::from_shape_vec((1, enc_len), input_ids) {
        Ok(a) => a,
        Err(_) => return text.to_string(),
    };
    let attn_arr = match Array2::from_shape_vec((1, enc_len), attn.clone()) {
        Ok(a) => a,
        Err(_) => return text.to_string(),
    };

    let (Ok(input_ids_t), Ok(attention_mask_t)) = (
        Tensor::from_array(input_ids_arr),
        Tensor::from_array(attn_arr),
    ) else {
        return text.to_string();
    };

    let encoder_inputs = ort::inputs![
        "input_ids" => input_ids_t,
        "attention_mask" => attention_mask_t,
    ];

    let hidden_shape;
    let hidden_data: Vec<f32>;
    {
        let Ok(mut encoder) = c.encoder.lock() else {
            return text.to_string();
        };
        let outputs = match encoder.run(encoder_inputs) {
            Ok(o) => o,
            Err(_) => return text.to_string(),
        };
        let (shape, data) = match outputs["last_hidden_state"].try_extract_tensor::<f32>() {
            Ok(t) => t,
            Err(_) => return text.to_string(),
        };
        hidden_shape = shape.to_vec();
        hidden_data = data.to_vec();
    }

    if hidden_shape.len() != 3 || hidden_shape[0] != 1 || hidden_shape[1] as usize != enc_len || hidden_shape[2] != 1024 {
        return text.to_string();
    }

    let mut dec_ids: Vec<i64> = vec![0];
    let max_steps = (enc_len + 16).min(128);
    let mut finished = false;

    let vocab = 32100;

    for _ in 0..max_steps {
        let cur = dec_ids.len();
        
        let dec_input = match Array2::from_shape_vec((1, cur), dec_ids.clone()) {
            Ok(a) => a,
            Err(_) => return text.to_string(),
        };
        let enc_hidden = match Array3::from_shape_vec((1, enc_len, 1024), hidden_data.clone()) {
            Ok(a) => a,
            Err(_) => return text.to_string(),
        };
        let enc_mask = match Array2::from_shape_vec((1, enc_len), attn.clone()) {
            Ok(a) => a,
            Err(_) => return text.to_string(),
        };

        let (Ok(dec_input_t), Ok(enc_hidden_t), Ok(enc_mask_t)) = (
            Tensor::from_array(dec_input),
            Tensor::from_array(enc_hidden),
            Tensor::from_array(enc_mask),
        ) else {
            return text.to_string();
        };

        let decoder_inputs = ort::inputs![
            "input_ids" => dec_input_t,
            "encoder_hidden_states" => enc_hidden_t,
            "encoder_attention_mask" => enc_mask_t,
        ];

        let logits_data;
        {
            let Ok(mut decoder) = c.decoder.lock() else {
                return text.to_string();
            };
            let outputs = match decoder.run(decoder_inputs) {
                Ok(o) => o,
                Err(_) => return text.to_string(),
            };
            let (shape, data) = match outputs["logits"].try_extract_tensor::<f32>() {
                Ok(t) => t,
                Err(_) => return text.to_string(),
            };
            if shape.len() != 3 || shape[0] != 1 || shape[1] as usize != cur || shape[2] as usize != vocab {
                return text.to_string();
            }
            logits_data = data.to_vec();
        }

        let last = cur - 1;
        let base = last * vocab;
        
        let Some(next) = best_token(&logits_data[base..base + vocab]) else {
            return text.to_string(); // every score NaN: keep the user's words
        };

        if next == 1 {
            finished = true;
            break;
        }
        dec_ids.push(next);
    }

    // Hit the step cap without the end token: the output is cut off and would
    // lose the end of the text. Keep the user's words instead.
    if !finished {
        cache_put(key.clone(), text.to_string());
        return text.to_string();
    }

    let out_ids: Vec<u32> = dec_ids[1..].iter().map(|&x| x as u32).collect();
    let corrected = match c.tokenizer.decode(&out_ids, true) {
        Ok(s) => s.trim().to_string(),
        Err(_) => return text.to_string(),
    };

    if corrected.is_empty() {
        return text.to_string();
    }

    if corrected.chars().count() > text.chars().count() * 3 + 30 {
        return text.to_string();
    }

    // Digit-preservation: the model must never alter numbers the user dictated
    // (format_numbers handles formatting later). If the digit stream changed,
    // reject the whole correction.
    let in_digits: String = text_trim.chars().filter(|c| c.is_ascii_digit()).collect();
    let out_digits: String = corrected.chars().filter(|c| c.is_ascii_digit()).collect();
    if in_digits != out_digits {
        cache_put(key.clone(), text.to_string());
        return text.to_string();
    }

    // Over-rewrite guard: a real grammar fix keeps most of the original words.
    // If the output dropped more than half the input words, it is a hallucinated
    // rewrite — reject it.
    let in_words: Vec<&str> = text_trim.split_whitespace().collect();
    if in_words.len() >= 4 {
        let out_lower: std::collections::HashSet<String> =
            corrected.split_whitespace().map(|w| w.to_lowercase()).collect();
        let kept = in_words
            .iter()
            .filter(|w| out_lower.contains(&w.to_lowercase()))
            .count();
        if (kept as f32) < 0.5 * in_words.len() as f32 {
            cache_put(key.clone(), text.to_string());
            return text.to_string();
        }
    }

    cache_put(key, corrected.clone());
    corrected
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_corrects_homophones() {
        let text = "their going to they're house over there.";
        let corrected = correct(text);
        if !is_loaded() {
            return;
        }
        assert!(corrected.contains("They're"));
        assert!(corrected.contains("their"));
        assert_ne!(corrected, text);
    }

    #[test]
    fn test_empty_string() {
        assert_eq!(correct(""), "");
    }

    // Live smoke test against the real downloaded model. Ignored by default;
    // run with: cargo test --no-default-features coedit::tests::live_correct -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_correct() {
        let input = "I was fighting with him in future.";
        let out = correct(input);
        eprintln!("loaded={}  in=\"{}\"  out=\"{}\"", is_loaded(), input, out);
        assert!(is_loaded(), "model did not load — init_coedit returned None");
        assert_ne!(out, input, "model loaded but produced no correction");
    }

    // Bug: decoding stops at 128 tokens, so a long dictation's ending was cut
    // off and pasted without it. Run with:
    // cargo test --no-default-features coedit::tests::live_long_dictation_keeps_its_ending -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_long_dictation_keeps_its_ending() {
        let input = "So today I want to talk about the plan for next week. \
            First we need to finish the report that the team started on Monday. \
            Then we should meet with the design people and go over the new screens. \
            After that I think we can start testing the app on older laptops. \
            We also need to check the download page because some users said it was slow. \
            On Thursday we will look at the numbers from the last release. \
            Next we write a short summary and send it to everyone before Friday afternoon. \
            The week after that we plan the bigger update for the meeting recorder. \
            It needs better speaker labels and a faster way to search old meetings. \
            We also want the summary to show the main decisions at the very top. \
            Some people asked for a dark theme that is easier on the eyes at night. \
            Others want the hotkey to work in games without stealing focus. \
            Last of all remember to bring the purple notebook.";
        let out = correct(input);
        eprintln!("loaded={}\nout=\"{out}\"", is_loaded());
        assert!(is_loaded(), "model did not load");
        assert!(out.to_lowercase().contains("purple notebook"), "ending lost: {out}");
    }

    // One run-on sentence (no full stops to split at) longer than the step cap:
    // a cut-off output must be rejected, keeping the user's words.
    #[test]
    #[ignore]
    fn live_run_on_sentence_is_never_cut_off() {
        let input = "so today I want to talk about the plan for next week and first we need \
            to finish the report that the team started on monday and then we should meet with \
            the design people and go over the new screens and after that I think we can start \
            testing the app on older laptops and we also need to check the download page because \
            some users said it was slow and on thursday we will look at the numbers from the last \
            release and then we write a short summary and send it to everyone before friday and \
            the week after that we plan the bigger update for the meeting recorder which needs \
            better speaker labels and last of all remember to bring the purple notebook";
        let out = correct(input);
        eprintln!("out=\"{out}\"");
        assert!(is_loaded(), "model did not load");
        assert!(out.to_lowercase().contains("purple notebook"), "ending lost: {out}");
    }

    #[test]
    fn sentences_split_after_end_punctuation_before_a_capital() {
        let t = "First one. Second one? Third one! e.g. not here. 4 starts too.";
        let parts: Vec<&str> = split_sentences(t).into_iter().map(|r| &t[r]).collect();
        assert_eq!(parts, ["First one. ", "Second one? ", "Third one! e.g. not here. ", "4 starts too."]);
    }

    #[test]
    fn split_pieces_cover_the_whole_text() {
        let t = "  One here.  Two here.\nThree";
        let joined: String = split_sentences(t).into_iter().map(|r| &t[r]).collect();
        assert_eq!(joined, t);
    }

    // Review #27: characters T5 can't encode became <unk> and were dropped.
    #[test]
    fn words_the_model_cannot_read_are_kept() {
        let input = "Send the file to 张伟 tomorrow please.";
        let out = correct(input);
        if !is_loaded() {
            println!("words_the_model_cannot_read_are_kept skip: model missing");
            return;
        }
        assert!(out.contains("张伟"), "name dropped: {out}");
    }

    // Review #58: a NaN score panicked the decode step.
    #[test]
    fn a_nan_score_is_skipped_not_a_panic() {
        assert_eq!(best_token(&[0.1, f32::NAN, 0.9, 0.3]), Some(2));
        assert_eq!(best_token(&[f32::NAN, f32::NAN]), None);
    }

    #[test]
    fn test_single_word_skipped() {
        // Gate: one-word input returns unchanged without touching the model.
        assert_eq!(correct("hello"), "hello");
        assert_eq!(correct("  yes  "), "  yes  ");
    }

    #[test]
    fn test_already_correct() {
        let text = "This is a correct sentence.";
        let corrected = correct(text);
        if is_loaded() {
            assert!(!corrected.is_empty());
        }
    }
}
