// Change notices from the app being checked (WinEvents), so the inline
// checker can wake when the text, caret or scroll position changes instead of
// re-reading the field on a fixed timer.
//
// Hooks are registered for ONE process at a time (the focused field's owner):
// out-of-context hooks marshal every event to this thread, so a system-wide
// hook would pay for every app's events. Not every app sends these events,
// so the watcher treats them as a speed-up and keeps a slow poll as the
// safety net (see `inline_check`).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::OnceLock;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, PeekMessageW, PostThreadMessageW, TranslateMessage, MSG,
    PM_NOREMOVE, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_APP,
};

const WM_WATCH: u32 = WM_APP + 1;
const OBJID_WINDOW: i32 = 0;
const OBJID_CARET: i32 = -8;
const EVENT_OBJECT_LOCATIONCHANGE: u32 = 0x800B;

/// Event ranges worth a look. Each is its own hook so the noisy object
/// events in between (show/hide/reorder/name) are never marshaled to us.
const RANGES: &[(u32, u32)] = &[
    (0x000B, 0x000B), // EVENT_SYSTEM_MOVESIZEEND
    (0x0012, 0x0013), // EVENT_SYSTEM_SCROLLINGSTART / END
    (0x0101, 0x012F), // IAccessible2 events (Chromium/Firefox text inserted/removed/caret)
    (0x800B, 0x800B), // EVENT_OBJECT_LOCATIONCHANGE (caret or window only, filtered below)
    (0x800E, 0x800E), // EVENT_OBJECT_VALUECHANGE
    (0x8014, 0x8015), // EVENT_OBJECT_TEXTSELECTIONCHANGED / CONTENTSCROLLED
];

static EVENTS: AtomicU64 = AtomicU64::new(0);
static PENDING: AtomicBool = AtomicBool::new(false);
static NOTIFY: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

pub struct WinEvents {
    thread_id: u32,
}

impl WinEvents {
    /// `notify` runs (on the hook thread) for the first event after each
    /// `rearm()`, so a burst of events costs one wake-up.
    pub fn spawn(notify: impl Fn() + Send + Sync + 'static) -> Option<Self> {
        if NOTIFY.set(Box::new(notify)).is_err() {
            return None; // one hook thread per process
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || unsafe {
            // Create the message queue before the id is handed out, or an
            // early PostThreadMessage would fail.
            let mut msg = MSG::default();
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
            let _ = tx.send(GetCurrentThreadId());
            let mut hooks: Vec<HWINEVENTHOOK> = Vec::new();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                if msg.message == WM_WATCH {
                    for h in hooks.drain(..) {
                        let _ = UnhookWinEvent(h);
                    }
                    let pid = msg.wParam.0 as u32;
                    if pid != 0 {
                        for &(lo, hi) in RANGES {
                            let h = SetWinEventHook(
                                lo,
                                hi,
                                None,
                                Some(on_event),
                                pid,
                                0,
                                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                            );
                            if !h.is_invalid() {
                                hooks.push(h);
                            }
                        }
                    }
                    continue;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        });
        let thread_id = rx.recv().ok()?;
        Some(Self { thread_id })
    }

    /// Listen to this process only (0 = stop listening).
    pub fn watch(&self, pid: u32) {
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_WATCH, WPARAM(pid as usize), LPARAM(0));
        }
    }

    /// Events received so far, for "did anything happen since then?" checks.
    pub fn count() -> u64 {
        EVENTS.load(Ordering::SeqCst)
    }

    /// Allow the next event to call `notify` again.
    pub fn rearm() {
        PENDING.store(false, Ordering::SeqCst);
    }
}

unsafe extern "system" fn on_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    _hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    // Location changes fire for every moving object (mouse cursor, animated
    // elements); only the caret and whole windows matter here.
    if event == EVENT_OBJECT_LOCATIONCHANGE && id_object != OBJID_CARET && id_object != OBJID_WINDOW {
        return;
    }
    EVENTS.fetch_add(1, Ordering::SeqCst);
    if !PENDING.swap(true, Ordering::SeqCst) {
        if let Some(n) = NOTIFY.get() {
            n();
        }
    }
}
