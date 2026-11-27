// Applying an inline-check fix as a small, atomic edit.
//
// The old path selected the whole flagged span and typed the suggestion one
// character at a time with 8 ms gaps: a 30-char fix took ~280 ms of visible
// typing, and the user's own keystrokes could land in the middle of it.
// Now only the differing characters are replaced, and they go to the app in
// ONE SendInput call (the system queues it as one batch, so real keys can't
// interleave). Long replacements are pasted instead.

use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, VIRTUAL_KEY, VK_CONTROL, VK_DELETE, VK_LWIN, VK_MENU,
    VK_RWIN, VK_SHIFT,
};

/// Past this many characters, paste instead of typing (Grammarly's split too):
/// some web editors lose part of a long synthetic key burst.
pub const PASTE_OVER_CHARS: usize = 40;

/// The smallest change that turns `expected` into `replacement`: replace
/// `expected[from..to]` (char offsets) with the returned text.
pub fn smallest_edit(expected: &str, replacement: &str) -> (usize, usize, String) {
    let a: Vec<char> = expected.chars().collect();
    let b: Vec<char> = replacement.chars().collect();
    let p = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let max_s = a.len().min(b.len()) - p;
    let s = a.iter().rev().zip(b.iter().rev()).take(max_s).take_while(|(x, y)| x == y).count();
    (p, a.len() - s, b[p..b.len() - s].iter().collect())
}

fn key(vk: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 },
        },
    }
}

/// Key-ups for modifiers the user is physically holding: a held Ctrl would
/// turn the typed text into shortcuts. Only held keys are released, because
/// a stray Alt key-up can open an app's menu bar.
fn release_held_modifiers(out: &mut Vec<INPUT>) {
    for vk in [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN] {
        if unsafe { GetAsyncKeyState(vk.0 as i32) } as u16 & 0x8000 != 0 {
            out.push(key(vk, 0, KEYEVENTF_KEYUP));
        }
    }
}

fn send(inputs: &[INPUT]) -> Result<(), String> {
    let sent = unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
    if sent as usize == inputs.len() {
        Ok(())
    } else {
        // Usually UIPI: the target runs elevated and we don't.
        Err(format!("SendInput delivered {sent} of {} events", inputs.len()))
    }
}

/// Type `text` into the focused field as one atomic batch.
pub fn type_text(text: &str) -> Result<(), String> {
    let mut inputs = Vec::new();
    release_held_modifiers(&mut inputs);
    for unit in text.encode_utf16() {
        inputs.push(key(VIRTUAL_KEY(0), unit, KEYEVENTF_UNICODE));
        inputs.push(key(VIRTUAL_KEY(0), unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
    }
    send(&inputs)
}

/// Delete the current selection.
pub fn delete_selection() -> Result<(), String> {
    let mut inputs = Vec::new();
    release_held_modifiers(&mut inputs);
    inputs.push(key(VK_DELETE, 0, KEYBD_EVENT_FLAGS(0)));
    inputs.push(key(VK_DELETE, 0, KEYEVENTF_KEYUP));
    send(&inputs)
}

#[cfg(test)]
mod tests {
    use super::smallest_edit;

    #[test]
    fn a_swapped_letter_replaces_only_the_letters_that_differ() {
        assert_eq!(smallest_edit("teh", "the"), (1, 3, "he".into()));
    }

    #[test]
    fn an_added_letter_is_a_pure_insertion() {
        // "a apple" -> "an apple": insert "n" after the "a", replace nothing.
        assert_eq!(smallest_edit("a apple", "an apple"), (1, 1, "n".into()));
    }

    #[test]
    fn a_removed_word_is_a_pure_deletion() {
        assert_eq!(smallest_edit("the the", "the"), (3, 7, String::new()));
    }

    #[test]
    fn a_repeated_letter_does_not_overlap_prefix_and_suffix() {
        assert_eq!(smallest_edit("aa", "aaa"), (2, 2, "a".into()));
    }

    #[test]
    fn offsets_are_chars_not_bytes() {
        assert_eq!(smallest_edit("café x", "café y"), (5, 6, "y".into()));
    }
}
