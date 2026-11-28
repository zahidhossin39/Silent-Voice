// Catch the next key combination the user presses, for the Shortcuts page.
//
// The page can't do this itself: a combination some app (or Silent Voice)
// already holds as a global hotkey goes straight to that app, so the webview
// never sees it and picking a taken key gave no feedback at all. A low-level
// keyboard hook sees keys BEFORE hotkey dispatch, so every combination
// arrives here; the page then reports "already used" instead of nothing.
//
// One capture at a time, on its own thread (a low-level hook must answer
// within ~300 ms, so it never waits on the app). Only the one main key is
// swallowed; modifiers pass through so the page can show them while held.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, PeekMessageW, SetWindowsHookExW, TranslateMessage,
    UnhookWindowsHookEx, KBDLLHOOKSTRUCT, MSG, PM_REMOVE, WH_KEYBOARD_LL, WM_KEYDOWN,
    WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

/// Event carrying the caught combination ("Ctrl+Alt+V"); "" = cancelled.
pub const EVENT: &str = "shortcut://captured";
/// Give up (and stop swallowing anything) if nothing is pressed for this long.
const TIMEOUT: Duration = Duration::from_secs(20);

static ACTIVE: AtomicBool = AtomicBool::new(false);
static GEN: AtomicU32 = AtomicU32::new(0);
/// What the hook caught, waiting for the pump thread to emit it.
static CAUGHT: Mutex<Option<String>> = Mutex::new(None);
/// The main key swallowed on key-down, so its key-up is swallowed too.
static SWALLOWED_VK: AtomicU32 = AtomicU32::new(0);

/// Start catching the next combination. Replaces a capture already running.
/// Returns this capture's id, which `stop` needs (so a late stop from an
/// older picker can't kill a newer capture).
pub fn start(app: AppHandle) -> Result<u32, String> {
    let gen = GEN.fetch_add(1, Ordering::SeqCst) + 1;
    if let Ok(mut c) = CAUGHT.lock() {
        *c = None;
    }
    ACTIVE.store(true, Ordering::SeqCst);
    std::thread::spawn(move || unsafe {
        let hinst = match GetModuleHandleW(None) {
            Ok(h) => h,
            Err(_) => return,
        };
        let hook = match SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), HINSTANCE(hinst.0), 0) {
            Ok(h) => h,
            Err(e) => {
                crate::logging::log_error("shortcuts", &format!("key capture hook failed: {e}"));
                let _ = app.emit(EVENT, "");
                return;
            }
        };
        let started = Instant::now();
        let mut msg = MSG::default();
        let result = loop {
            if GEN.load(Ordering::SeqCst) != gen || !ACTIVE.load(Ordering::SeqCst) {
                break None; // stopped or replaced: emit nothing
            }
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if let Some(accel) = CAUGHT.lock().ok().and_then(|mut c| c.take()) {
                break Some(accel);
            }
            if started.elapsed() > TIMEOUT {
                break Some(String::new());
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        // Let the swallowed key's key-up arrive (and be swallowed) first.
        let until = Instant::now() + Duration::from_millis(400);
        while SWALLOWED_VK.load(Ordering::SeqCst) != 0 && Instant::now() < until {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = UnhookWindowsHookEx(hook);
        SWALLOWED_VK.store(0, Ordering::SeqCst);
        if GEN.load(Ordering::SeqCst) == gen {
            ACTIVE.store(false, Ordering::SeqCst);
        }
        if let Some(accel) = result {
            let shown = if accel.is_empty() { "nothing (cancelled)" } else { accel.as_str() };
            crate::logging::log_info("shortcuts", &format!("key capture caught {shown}"));
            let _ = app.emit(EVENT, accel);
        }
    });
    Ok(gen)
}

/// Stop capture `id` (the page closed the picker). Ignored if a newer
/// capture has started since.
pub fn stop(id: u32) {
    if GEN.load(Ordering::SeqCst) == id {
        ACTIVE.store(false, Ordering::SeqCst);
    }
}

unsafe extern "system" fn hook_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        let kb = &*(lp.0 as *const KBDLLHOOKSTRUCT);
        let msg = wp.0 as u32;
        let down = matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN);
        let up = matches!(msg, WM_KEYUP | WM_SYSKEYUP);
        let swallowed = SWALLOWED_VK.load(Ordering::SeqCst);
        if up && swallowed != 0 && kb.vkCode == swallowed {
            SWALLOWED_VK.store(0, Ordering::SeqCst);
            return LRESULT(1);
        }
        if down && ACTIVE.load(Ordering::SeqCst) && !is_modifier(kb.vkCode) {
            let held = |vk: VIRTUAL_KEY| GetAsyncKeyState(vk.0 as i32) as u16 & 0x8000 != 0;
            let mods = Mods {
                ctrl: held(VK_CONTROL),
                alt: held(VK_MENU),
                shift: held(VK_SHIFT),
                win: held(VK_LWIN) || held(VK_RWIN),
            };
            if let Some(accel) = accelerator(kb.vkCode, mods) {
                if let Ok(mut c) = CAUGHT.lock() {
                    if c.is_none() {
                        *c = Some(accel);
                    }
                }
                ACTIVE.store(false, Ordering::SeqCst);
                SWALLOWED_VK.store(kb.vkCode, Ordering::SeqCst);
                return LRESULT(1);
            }
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

fn is_modifier(vk: u32) -> bool {
    // Shift/Ctrl/Alt (generic + left/right), Win keys, Caps/Num/Scroll lock.
    matches!(vk, 0x10..=0x12 | 0xA0..=0xA5 | 0x5B | 0x5C | 0x14 | 0x90)
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
}

/// The Tauri accelerator for a key press, using the same names as the page
/// ("Ctrl+Alt+V", "PageUp", "F9"). Esc with no modifiers means cancel ("").
/// None = a key Tauri can't register (media keys, IME keys…), keep waiting.
pub(crate) fn accelerator(vk: u32, m: Mods) -> Option<String> {
    let none = !(m.ctrl || m.alt || m.shift || m.win);
    let main = match vk {
        0x1B if none => return Some(String::new()),
        0x30..=0x39 | 0x41..=0x5A => char::from_u32(vk)?.to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x20 => "Space".into(),
        0x26 => "Up".into(),
        0x28 => "Down".into(),
        0x25 => "Left".into(),
        0x27 => "Right".into(),
        0x1B => "Escape".into(),
        0x09 => "Tab".into(),
        0x0D => "Return".into(),
        0x08 => "Backspace".into(),
        0x2E => "Delete".into(),
        0x24 => "Home".into(),
        0x23 => "End".into(),
        0x21 => "PageUp".into(),
        0x22 => "PageDown".into(),
        0x2D => "Insert".into(),
        0x13 => "Pause".into(),
        0x91 => "ScrollLock".into(),
        0x2C => "PrintScreen".into(),
        _ => return None,
    };
    let mut parts: Vec<&str> = Vec::new();
    if m.ctrl {
        parts.push("Ctrl");
    }
    if m.alt {
        parts.push("Alt");
    }
    if m.shift {
        parts.push("Shift");
    }
    if m.win {
        parts.push("Super");
    }
    Some(format!("{}{}", parts.iter().map(|p| format!("{p}+")).collect::<String>(), main))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(ctrl: bool, alt: bool, shift: bool) -> Mods {
        Mods { ctrl, alt, shift, win: false }
    }

    #[test]
    fn three_key_combos_use_the_pages_names() {
        assert_eq!(accelerator(0x47, m(false, true, true)).as_deref(), Some("Alt+Shift+G"));
        assert_eq!(accelerator(0x77, m(true, true, false)).as_deref(), Some("Ctrl+Alt+F8"));
        assert_eq!(accelerator(0x20, m(true, false, true)).as_deref(), Some("Ctrl+Shift+Space"));
    }

    #[test]
    fn named_keys_and_digits() {
        assert_eq!(accelerator(0x21, Mods::default()).as_deref(), Some("PageUp"));
        assert_eq!(accelerator(0x31, m(false, true, false)).as_deref(), Some("Alt+1"));
        assert_eq!(accelerator(0x78, Mods::default()).as_deref(), Some("F9"));
    }

    #[test]
    fn bare_esc_cancels_but_ctrl_esc_is_a_key() {
        assert_eq!(accelerator(0x1B, Mods::default()).as_deref(), Some(""));
        assert_eq!(accelerator(0x1B, m(true, false, false)).as_deref(), Some("Ctrl+Escape"));
    }

    #[test]
    fn unsupported_keys_keep_waiting() {
        assert_eq!(accelerator(0xAD, Mods::default()), None); // volume mute
    }
}
