// While the Shortcuts page is picking a new key, Silent Voice's own global
// shortcuts report themselves to the page instead of acting.
//
// Why: a key Silent Voice holds as a global hotkey (push-to-talk, paste-last,
// read-aloud, the Alt+Shift+G jump) goes to the hotkey handler, never to the
// webview, so pressing it in the picker started a dictation and the page saw
// nothing. The page reads every other key itself.
//
// A low-level keyboard hook was tried first: it was never called for keys
// pressed while Silent Voice's own window was in front (0 calls in the log,
// though the same code caught keys in a standalone test), so it is gone.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter};

/// Event carrying the pressed combination ("PageUp", "Alt+Shift+G").
pub const EVENT: &str = "shortcut://captured";

static ACTIVE: AtomicBool = AtomicBool::new(false);
static GEN: AtomicU32 = AtomicU32::new(0);
static APP: Mutex<Option<AppHandle>> = Mutex::new(None);

/// Start relaying. Returns this capture's id, which `stop` needs (so a late
/// stop from an older picker can't end a newer one).
pub fn start(app: AppHandle) -> u32 {
    let gen = GEN.fetch_add(1, Ordering::SeqCst) + 1;
    if let Ok(mut a) = APP.lock() {
        *a = Some(app);
    }
    ACTIVE.store(true, Ordering::SeqCst);
    gen
}

/// Stop capture `id` (the page closed the picker). Ignored if a newer one started.
pub fn stop(id: u32) {
    if GEN.load(Ordering::SeqCst) == id {
        ACTIVE.store(false, Ordering::SeqCst);
    }
}

pub fn active() -> bool {
    ACTIVE.load(Ordering::SeqCst)
}

/// Called by a global shortcut handler on key-down. If the page is picking a
/// key, hand it `accelerator` and return true: the caller must not act.
pub fn intercept(accelerator: &str) -> bool {
    if !ACTIVE.swap(false, Ordering::SeqCst) {
        return false;
    }
    crate::logging::log_info("shortcuts", &format!("picker got Silent Voice's own key {accelerator}"));
    if let Some(app) = APP.lock().ok().and_then(|a| a.clone()) {
        let _ = app.emit(EVENT, accelerator.to_string());
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intercepts_only_while_picking_and_only_once() {
        // No AppHandle in unit tests: intercept still flips the flag.
        assert!(!intercept("PageUp"));
        let id = GEN.fetch_add(1, Ordering::SeqCst) + 1;
        ACTIVE.store(true, Ordering::SeqCst);
        assert!(intercept("PageUp"));
        assert!(!intercept("PageUp")); // one key per pick
        ACTIVE.store(true, Ordering::SeqCst);
        stop(id + 5); // a stale or wrong id doesn't stop it
        assert!(active());
        stop(id);
        assert!(!active());
    }
}
