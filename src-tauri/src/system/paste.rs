use arboard::Clipboard;
use enigo::{
    Direction::{Click, Press, Release},
    Enigo, Key, Keyboard, Settings as EnigoSettings,
};
use std::{thread, time::Duration};

/// Cmd on macOS, Ctrl everywhere else — the platform's clipboard modifier.
pub fn clipboard_modifier() -> Key {
    if cfg!(target_os = "macos") { Key::Meta } else { Key::Control }
}

/// Press the clipboard modifier + `letter` (Cmd/Ctrl+V, Cmd/Ctrl+C).
///
/// On macOS this runs on the main thread: enigo finds the key for a letter
/// through the keyboard-layout API (TSMGetInputSourceProperty), and macOS 14+
/// kills the app with SIGTRAP when that is called from any other thread. That
/// was the v0.1.11 crash after every dictation. Looking the key up (instead of
/// a fixed key code) keeps Cmd+V right on Dvorak and other layouts.
pub fn press_shortcut(letter: char) -> Result<(), String> {
    on_main_thread(move || {
        let mut enigo = Enigo::new(&EnigoSettings::default()).map_err(|e| e.to_string())?;
        enigo.key(clipboard_modifier(), Press).map_err(|e| e.to_string())?;
        let r = enigo.key(Key::Unicode(letter), Click).map_err(|e| e.to_string());
        // Always let go of Cmd/Ctrl, or it stays stuck down for the user.
        enigo.key(clipboard_modifier(), Release).map_err(|e| e.to_string())?;
        r
    })
}

/// Press Enter (the "press enter" voice command).
pub fn press_enter() -> Result<(), String> {
    on_main_thread(|| {
        let mut enigo = Enigo::new(&EnigoSettings::default()).map_err(|e| e.to_string())?;
        enigo.key(Key::Return, Click).map_err(|e| e.to_string())
    })
}

#[cfg(target_os = "macos")]
fn on_main_thread<F: FnOnce() -> R, R>(f: F) -> R {
    use std::ffi::c_void;
    extern "C" {
        static _dispatch_main_q: c_void; // what dispatch_get_main_queue() returns
        fn dispatch_sync_f(queue: *const c_void, ctx: *mut c_void, work: extern "C" fn(*mut c_void));
        fn pthread_main_np() -> i32;
    }
    extern "C" fn call<F: FnOnce() -> R, R>(ctx: *mut c_void) {
        let (f, out) = unsafe { &mut *(ctx as *mut (Option<F>, Option<R>)) };
        *out = f.take().map(|f| f());
    }
    // Already on main: dispatching to it synchronously would deadlock.
    if unsafe { pthread_main_np() } != 0 {
        return f();
    }
    let mut ctx = (Some(f), None);
    unsafe {
        dispatch_sync_f(std::ptr::addr_of!(_dispatch_main_q), &mut ctx as *mut _ as *mut c_void, call::<F, R>);
    }
    ctx.1.expect("main-thread task did not run")
}

#[cfg(not(target_os = "macos"))]
fn on_main_thread<R>(f: impl FnOnce() -> R) -> R {
    f()
}

/// Format the diagnostic log line when `wtype` exits non-zero.
#[cfg(any(target_os = "linux", test))]
fn format_wtype_failure(exit_code: Option<i32>, stderr: &str) -> String {
    let status = match exit_code {
        Some(code) => format!("exit {code}"),
        None => "terminated by signal".to_string(),
    };
    let detail = stderr.trim();
    if detail.is_empty() {
        format!("wtype failed ({status}); falling back to Ctrl+V (keeping clipboard)")
    } else {
        format!("wtype failed ({status}: {detail}); falling back to Ctrl+V (keeping clipboard)")
    }
}

/// Decide whether to restore the previous clipboard after simulating Ctrl+V.
/// On Linux Wayland when `wtype` fails and we fall back to XTest Ctrl+V,
/// native Wayland apps silently ignore the synthetic keystroke — leave the
/// dictated text on the clipboard so the user can press Ctrl+V manually.
fn should_restore_clipboard(wayland_fallback: bool, clipboard_still_ours: bool) -> bool {
    !wayland_fallback && clipboard_still_ours
}

/// Keep one persistent `arboard::Clipboard` handle alive on Linux.
/// When `arboard` falls back to its X11 backend, dropping the last `Clipboard`
/// handle destroys the X11 selection-owner window and exits its serving thread
/// (`arboard::platform::linux::x11::Clipboard::drop`), wiping the clipboard
/// immediately on setups without a separate X11 clipboard manager.
#[cfg(target_os = "linux")]
fn with_linux_clipboard<R>(f: impl FnOnce(&mut Clipboard) -> Result<R, String>) -> Result<R, String> {
    use std::sync::Mutex;
    static LINUX_CLIPBOARD: Mutex<Option<Clipboard>> = Mutex::new(None);
    let mut guard = LINUX_CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        *guard = Some(Clipboard::new().map_err(|e| e.to_string())?);
    }
    f(guard.as_mut().expect("clipboard initialized"))
}

/// Copy `text` to the clipboard, simulate the paste shortcut at the current
/// cursor, then restore the previous clipboard contents.
///
/// Build plan §13 — Paste at Cursor.
pub fn paste_at_cursor(text: &str) -> Result<(), String> {
    // Wayland: the XTest Ctrl+V below can't reach native Wayland windows.
    // `wtype` types through the virtual-keyboard protocol instead (Hyprland,
    // Sway, other wlroots compositors). If it's missing or the compositor
    // refuses it (GNOME, KDE), fall through to the old path, which still
    // reaches XWayland windows — and keep the dictated text on the clipboard
    // so native Wayland users can immediately press Ctrl+V themselves.
    #[cfg(target_os = "linux")]
    let wayland_fallback = if std::env::var_os("WAYLAND_DISPLAY")
        .is_some_and(|v| !v.is_empty())
    {
        match std::process::Command::new("wtype").arg("--").arg(text).output() {
            Ok(out) if out.status.success() => return Ok(()),
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr);
                crate::logging::log_info(
                    "paste",
                    &format_wtype_failure(out.status.code(), &stderr),
                );
                true
            }
            Err(e) => {
                crate::logging::log_info(
                    "paste",
                    &format!("wtype unavailable ({e}); falling back to Ctrl+V (keeping clipboard)"),
                );
                true
            }
        }
    } else {
        false
    };
    #[cfg(not(target_os = "linux"))]
    let wayland_fallback = false;

    #[cfg(target_os = "linux")]
    {
        let original = if wayland_fallback {
            None
        } else {
            with_linux_clipboard(|c| Ok(c.get_text().ok()))?
        };
        with_linux_clipboard(|c| c.set_text(text.to_string()).map_err(|e| e.to_string()))?;

        thread::sleep(Duration::from_millis(50));
        press_shortcut('v')?;

        if !wayland_fallback {
            thread::sleep(Duration::from_millis(250));
            let still_ours = with_linux_clipboard(|c| Ok(c.get_text().ok().as_deref() == Some(text)))
                .unwrap_or(false);
            if should_restore_clipboard(wayland_fallback, still_ours) {
                if let Some(original_text) = original {
                    let _ = with_linux_clipboard(|c| {
                        c.set_text(original_text).map_err(|e| e.to_string())
                    });
                }
            }
        }
        return Ok(());
    }

    // Windows: snapshot EVERY format (images, copied files, rich text), not just
    // text, so a dictation never wipes a copied screenshot or file.
    #[cfg(not(target_os = "linux"))]
    {
        #[cfg(windows)]
        let original = win_clip::save();
        let mut clipboard = Clipboard::new().map_err(|e| e.to_string())?;
        #[cfg(not(windows))]
        let original = clipboard.get_text().ok();

        clipboard
            .set_text(text.to_string())
            .map_err(|e| e.to_string())?;

        thread::sleep(Duration::from_millis(50));
        press_shortcut('v')?;

        // Restore the user's original clipboard after the paste lands — but only if
        // the clipboard still holds OUR text. If the user copied something new during
        // the paste window, restoring our saved copy would clobber their fresh one.
        thread::sleep(Duration::from_millis(250));
        let still_ours = clipboard.get_text().ok().as_deref() == Some(text);
        drop(clipboard);
        if should_restore_clipboard(wayland_fallback, still_ours) {
            #[cfg(windows)]
            if !original.is_empty() {
                win_clip::restore(&original);
            }
            #[cfg(not(windows))]
            if let Some(original_text) = original {
                let _ = Clipboard::new().and_then(|mut c| c.set_text(original_text));
            }
        }

        Ok(())
    }
}

/// Raw save/restore of every clipboard format, so non-text content survives.
#[cfg(windows)]
pub(crate) mod win_clip {
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, OpenClipboard,
        SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};

    /// GDI-handle formats aren't memory blocks; Windows re-creates them from
    /// their memory twins (CF_DIB → CF_BITMAP), so skipping them loses nothing.
    const HANDLE_FORMATS: [u32; 8] = [2, 3, 9, 14, 0x80, 0x82, 0x83, 0x8E];
    /// Past this the snapshot isn't worth the memory; the clipboard keeps our text.
    const MAX_BYTES: usize = 64 << 20;

    fn open() -> bool {
        // Another app can hold the clipboard for a moment; retry briefly.
        for _ in 0..10 {
            if unsafe { OpenClipboard(HWND::default()) }.is_ok() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        false
    }

    pub fn save() -> Vec<(u32, Vec<u8>)> {
        let mut out = Vec::new();
        if !open() {
            return out;
        }
        let mut total = 0usize;
        let mut fmt = 0u32;
        let mut have_dib = false;
        unsafe {
            loop {
                fmt = EnumClipboardFormats(fmt);
                if fmt == 0 {
                    break;
                }
                if HANDLE_FORMATS.contains(&fmt) {
                    continue;
                }
                // CF_DIB (8) and CF_DIBV5 (17) are one picture: Windows makes
                // the second from the first. Keeping both doubled a 4K
                // screenshot to ~66 MB, past MAX_BYTES, and it was lost. The
                // copying app's own format is listed first, so keep that one.
                if fmt == 8 || fmt == 17 {
                    if have_dib {
                        continue;
                    }
                    have_dib = true;
                }
                let Ok(h) = GetClipboardData(fmt) else { continue };
                let g = HGLOBAL(h.0);
                let size = GlobalSize(g);
                let ptr = GlobalLock(g);
                if ptr.is_null() || size == 0 {
                    continue;
                }
                total += size;
                if total > MAX_BYTES {
                    let _ = GlobalUnlock(g);
                    out.clear();
                    crate::logging::log_info(
                        "paste",
                        &format!("clipboard over {} MB: not kept, it will hold the pasted text", MAX_BYTES >> 20),
                    );
                    break;
                }
                out.push((fmt, std::slice::from_raw_parts(ptr as *const u8, size).to_vec()));
                let _ = GlobalUnlock(g);
            }
            let _ = CloseClipboard();
        }
        out
    }

    /// Touches the real system clipboard, so it's opt-in:
    /// `cargo test --lib clipboard_roundtrip -- --ignored`
    #[test]
    #[ignore]
    fn clipboard_roundtrip() {
        let users = save(); // put the developer's clipboard back afterwards
        // A tiny 1×1 CF_DIB image (format 8) plus an app-private format.
        let mut dib = vec![0u8; 44];
        dib[0] = 40; dib[4] = 1; dib[8] = 1; dib[12] = 1; dib[14] = 24; dib[40] = 0xAB;
        let image = vec![(8u32, dib.clone()), (0xC123, b"private".to_vec())];
        restore(&image);
        let snap = save();
        arboard::Clipboard::new().unwrap().set_text("dictated").unwrap();
        restore(&snap);
        let back = save();
        restore(&users);
        let get = |f| back.iter().find(|(x, _)| *x == f).map(|(_, b)| b.clone());
        assert_eq!(get(8).as_deref().map(|b| &b[..44]), Some(&dib[..]));
        assert_eq!(get(0xC123).as_deref().map(|b| &b[..7]), Some(&b"private"[..]));
    }

    /// Real clipboard, opt-in like the one above.
    #[test]
    #[ignore]
    fn a_4k_screenshot_is_kept_once_not_twice() {
        let users = save();
        // 3840×2160 32-bit CF_DIB, ~33 MB; Windows also offers it as CF_DIBV5.
        let (w, h) = (3840i32, 2160i32);
        let mut dib = vec![0u8; 40 + (w * h * 4) as usize];
        dib[0..4].copy_from_slice(&40u32.to_le_bytes());
        dib[4..8].copy_from_slice(&w.to_le_bytes());
        dib[8..12].copy_from_slice(&h.to_le_bytes());
        dib[12..14].copy_from_slice(&1u16.to_le_bytes());
        dib[14..16].copy_from_slice(&32u16.to_le_bytes());
        restore(&[(8, dib)]);
        let snap = save();
        restore(&users);
        let formats: Vec<u32> = snap.iter().map(|(f, _)| *f).collect();
        assert!(formats.contains(&8), "the screenshot was kept: {formats:?}");
        assert!(!formats.contains(&17), "but only once: {formats:?}");
    }

    pub fn restore(saved: &[(u32, Vec<u8>)]) {
        if !open() {
            return;
        }
        unsafe {
            let _ = EmptyClipboard();
            for (fmt, bytes) in saved {
                let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) else { continue };
                let ptr = GlobalLock(g);
                if ptr.is_null() {
                    let _ = GlobalFree(g);
                    continue;
                }
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr as *mut u8, bytes.len());
                let _ = GlobalUnlock(g);
                // On success the clipboard owns the memory; free it only on failure.
                if SetClipboardData(*fmt, HANDLE(g.0)).is_err() {
                    let _ = GlobalFree(g);
                }
            }
            let _ = CloseClipboard();
        }
    }
}

/// Put text on the clipboard WITHOUT pasting. Used when a safety guard blocks
/// an automatic paste, so the user can paste it themselves with Ctrl+V.
pub fn set_clipboard(text: &str) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        return with_linux_clipboard(|c| c.set_text(text.to_string()).map_err(|e| e.to_string()));
    }
    #[cfg(not(target_os = "linux"))]
    {
        let mut clipboard = Clipboard::new().map_err(|e| e.to_string())?;
        clipboard.set_text(text.to_string()).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wayland_fallback_never_restores_clipboard() {
        assert!(!should_restore_clipboard(true, true));
        assert!(!should_restore_clipboard(true, false));
    }

    #[test]
    fn normal_path_restores_only_when_clipboard_still_ours() {
        assert!(should_restore_clipboard(false, true));
        assert!(!should_restore_clipboard(false, false));
    }

    #[test]
    fn format_wtype_failure_includes_exit_code_and_trimmed_stderr() {
        let msg = format_wtype_failure(
            Some(1),
            "  Compositor does not support the virtual keyboard protocol\n",
        );
        assert!(msg.contains("exit 1"), "missing exit code: {msg}");
        assert!(
            msg.contains("Compositor does not support the virtual keyboard protocol"),
            "missing stderr: {msg}"
        );
        assert!(!msg.contains('\n'), "stderr was not trimmed: {msg}");
    }

    #[test]
    fn format_wtype_failure_handles_empty_stderr_and_signal() {
        let empty = format_wtype_failure(Some(127), "   \n");
        assert!(empty.contains("exit 127"), "missing exit code: {empty}");
        assert!(!empty.contains("exit 127:"), "unexpected colon for empty stderr: {empty}");

        let sig = format_wtype_failure(None, "killed");
        assert!(sig.contains("terminated by signal"), "missing signal note: {sig}");
        assert!(sig.contains("killed"), "missing stderr: {sig}");
    }
}
