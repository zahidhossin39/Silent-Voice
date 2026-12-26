// Dedicated circular Petal Iris quick-wheel window.
//
// Separating the radial wheel from the fixed 58x22 floating pill window solves
// every Windows WebView2 resize/region glitch by construction:
//   - The pill window (`overlay`) NEVER moves, resizes, hides, or blinks.
//   - This window (`quickwheel`) stays permanently clipped to a circle via
//     Win32 `CreateEllipticRgn` + `DWMWCP_DONOTROUND` while remaining opaque
//     (`transparent(false)`, honoring CLAUDE.md hard rule 1).
//   - `DWMWA_TRANSITIONS_FORCEDISABLED = TRUE` disables Windows 11 DWM's
//     hide/show fade & slide animations, eliminating the ghost circle flying
//     over the taskbar and any lingering trail frames.
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

pub const QUICKWHEEL_LABEL: &str = "quickwheel";
const DEFAULT_SIZE: f64 = 420.0;
const MIN_SIZE: f64 = 300.0;
const MAX_SIZE: f64 = 560.0;

static WHEEL_OPEN: AtomicBool = AtomicBool::new(false);
static BLUR_GRACE_UNTIL: AtomicU64 = AtomicU64::new(0);
/// Tracks `(logical_size, physical_px)` last applied to the quickwheel window
/// so both slider changes AND mixed-DPI monitor switches refresh `CreateEllipticRgn`.
static CURRENT_DIMS: Mutex<Option<(f64, i32)>> = Mutex::new(None);

fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn clamp_size(size: f64) -> f64 {
    if !size.is_finite() {
        return DEFAULT_SIZE;
    }
    size.clamp(MIN_SIZE, MAX_SIZE).round()
}

/// Disable Windows 11 DWM show/hide transition animations (fade/zoom/slide)
/// so SW_HIDE and SW_SHOW are 100% instantaneous with zero ghost trails.
#[cfg(windows)]
pub(crate) fn disable_dwm_transitions(win: &tauri::WebviewWindow) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_TRANSITIONS_FORCEDISABLED};

    let Ok(handle) = win.hwnd() else { return };
    let hwnd = HWND(handle.0 as *mut core::ffi::c_void);
    let disable: u32 = 1; // BOOL TRUE
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TRANSITIONS_FORCEDISABLED,
            &disable as *const _ as *const core::ffi::c_void,
            std::mem::size_of_val(&disable) as u32,
        );
    }
}

#[cfg(not(windows))]
pub(crate) fn disable_dwm_transitions(_win: &tauri::WebviewWindow) {}

/// Clip the opaque quickwheel window permanently to a crisp circle on Windows.
#[cfg(windows)]
fn apply_circular_region(win: &tauri::WebviewWindow, w: i32, h: i32) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
    };
    use windows::Win32::Graphics::Gdi::{CreateEllipticRgn, SetWindowRgn};

    let Ok(handle) = win.hwnd() else { return };
    let hwnd = HWND(handle.0 as *mut core::ffi::c_void);
    let pref = DWMWCP_DONOTROUND;
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &pref as *const _ as *const core::ffi::c_void,
            std::mem::size_of_val(&pref) as u32,
        );
        let rgn = CreateEllipticRgn(0, 0, w, h);
        let _ = SetWindowRgn(hwnd, rgn, true);
    }
}

#[cfg(not(windows))]
fn apply_circular_region(_win: &tauri::WebviewWindow, _w: i32, _h: i32) {}

#[cfg(windows)]
fn show_instant_active(win: &tauri::WebviewWindow) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{SetForegroundWindow, ShowWindow, SW_SHOW};
    disable_dwm_transitions(win);
    let _ = win.show();
    let Ok(handle) = win.hwnd() else { return };
    let hwnd = HWND(handle.0 as *mut core::ffi::c_void);
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

#[cfg(not(windows))]
fn show_instant_active(win: &tauri::WebviewWindow) {
    let _ = win.show();
    let _ = win.set_focus();
}

#[cfg(windows)]
fn hide_instant(win: &tauri::WebviewWindow) {
    disable_dwm_transitions(win);
    let _ = win.hide();
}

#[cfg(not(windows))]
fn hide_instant(win: &tauri::WebviewWindow) {
    let _ = win.hide();
}

/// After hiding the quickwheel, return focus to the nearest visible window
/// belonging to another app so features like Read Aloud (Ctrl+C) act on the
/// user's editor/browser rather than our hidden overlay.
#[cfg(windows)]
fn focus_external_window(win: &tauri::WebviewWindow) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindow, GetWindowLongW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
        SetForegroundWindow, GWL_EXSTYLE, GW_HWNDNEXT, WS_EX_TOOLWINDOW,
    };

    let Ok(handle) = win.hwnd() else { return };
    let my_pid = std::process::id();
    let mut cur = HWND(handle.0 as *mut core::ffi::c_void);
    unsafe {
        for _ in 0..64 {
            let Ok(next) = GetWindow(cur, GW_HWNDNEXT) else {
                break;
            };
            if next.0.is_null() {
                break;
            }
            cur = next;
            if !IsWindowVisible(cur).as_bool() || IsIconic(cur).as_bool() {
                continue;
            }
            let ex = GetWindowLongW(cur, GWL_EXSTYLE) as u32;
            if (ex & WS_EX_TOOLWINDOW.0) != 0 {
                continue;
            }
            // Skip invisible cloaked Win11 UWP/system windows (Settings, Movies & TV,
            // TextInputHost) that report IsWindowVisible == TRUE while hidden.
            let mut cloaked: u32 = 0;
            if DwmGetWindowAttribute(
                cur,
                DWMWA_CLOAKED,
                &mut cloaked as *mut _ as *mut core::ffi::c_void,
                std::mem::size_of_val(&cloaked) as u32,
            )
            .is_ok()
                && cloaked != 0
            {
                continue;
            }
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(cur, Some(&mut pid));
            if pid != 0 && pid != my_pid {
                let _ = SetForegroundWindow(cur);
                break;
            }
        }
    }
}

#[cfg(not(windows))]
fn focus_external_window(_win: &tauri::WebviewWindow) {}

/// Clamp a top-left physical position so the circular dial stays completely
/// inside the work area of the monitor containing `center` (never overlapping
/// the taskbar or clipping off screen edges).
fn clamp_to_monitor(win: &tauri::WebviewWindow, center: (i32, i32), w: i32, h: i32) -> (i32, i32) {
    let raw_x = center.0 - w / 2;
    let raw_y = center.1 - h / 2;
    let monitor = win
        .available_monitors()
        .ok()
        .and_then(|list| {
            list.into_iter().find(|m| {
                let p = m.position();
                let s = m.size();
                center.0 >= p.x
                    && center.0 <= p.x + s.width as i32
                    && center.1 >= p.y
                    && center.1 <= p.y + s.height as i32
            })
        })
        .or_else(|| win.primary_monitor().ok().flatten());
    let Some(m) = monitor else {
        return (raw_x, raw_y);
    };
    let area = m.work_area();
    let pad = (10.0 * m.scale_factor()).round() as i32;
    let min_x = area.position.x + pad;
    let min_y = area.position.y + pad;
    let max_x = (area.position.x + area.size.width as i32 - w - pad).max(min_x);
    let max_y = (area.position.y + area.size.height as i32 - h - pad).max(min_y);
    (raw_x.clamp(min_x, max_x), raw_y.clamp(min_y, max_y))
}

/// Pre-create the hidden circular quickwheel window at startup so the first
/// left-click on the pill opens immediately with zero WebView2 cold start.
pub fn create_quickwheel(app: &AppHandle) -> tauri::Result<()> {
    if app.get_webview_window(QUICKWHEEL_LABEL).is_some() {
        return Ok(());
    }

    let builder = WebviewWindowBuilder::new(
        app,
        QUICKWHEEL_LABEL,
        WebviewUrl::App("index.html?view=quickwheel".into()),
    )
    .title("Silent Voice Quick Wheel")
    .inner_size(DEFAULT_SIZE, DEFAULT_SIZE)
    .decorations(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .shadow(false)
    .focused(false)
    .visible(false);

    #[cfg(not(target_os = "linux"))]
    let builder = builder.resizable(false);
    #[cfg(target_os = "linux")]
    let builder = builder
        .resizable(true)
        .min_inner_size(DEFAULT_SIZE, DEFAULT_SIZE)
        .max_inner_size(DEFAULT_SIZE, DEFAULT_SIZE);

    #[cfg(not(windows))]
    let builder = builder.transparent(true);

    let win = builder.build()?;
    let scale = win.scale_factor().unwrap_or(1.0);
    let phys = (DEFAULT_SIZE * scale).round() as i32;

    disable_dwm_transitions(&win);
    apply_circular_region(&win, phys, phys);
    if let Ok(mut dims) = CURRENT_DIMS.lock() {
        *dims = Some((DEFAULT_SIZE, phys));
    }

    let app_handle = app.clone();
    win.on_window_event(move |event| match event {
        tauri::WindowEvent::Focused(false) => {
            if WHEEL_OPEN.load(Ordering::Relaxed)
                && now_ms() >= BLUR_GRACE_UNTIL.load(Ordering::Relaxed)
            {
                close(&app_handle, false);
            }
        }
        // Pressing Alt+F4 while the wheel has focus hides it instead of
        // destroying the pre-warmed window.
        tauri::WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            close(&app_handle, true);
        }
        _ => {}
    });

    Ok(())
}

fn apply_size_and_region(win: &tauri::WebviewWindow, size: f64) -> (i32, i32) {
    let scale = win.scale_factor().unwrap_or(1.0);
    let phys = (size * scale).round() as i32;
    let (logical_changed, phys_changed) = CURRENT_DIMS
        .lock()
        .map(|mut cur| {
            let (l_diff, p_diff) = match *cur {
                Some((prev_s, prev_p)) => ((prev_s - size).abs() >= 1.0, prev_p != phys),
                None => (true, true),
            };
            if l_diff || p_diff {
                *cur = Some((size, phys));
            }
            (l_diff, p_diff)
        })
        .unwrap_or((true, true));

    if logical_changed {
        let logical = tauri::LogicalSize::new(size, size);
        #[cfg(target_os = "linux")]
        {
            let _ = win.set_min_size(None::<tauri::Size>);
            let _ = win.set_max_size(None::<tauri::Size>);
        }
        let _ = win.set_size(logical);
        #[cfg(target_os = "linux")]
        {
            let _ = win.set_min_size(Some(logical));
            let _ = win.set_max_size(Some(logical));
        }
    }
    if logical_changed || phys_changed {
        apply_circular_region(win, phys, phys);
    }

    (phys, phys)
}

/// True while the circular quickwheel is currently shown.
pub fn is_open() -> bool {
    WHEEL_OPEN.load(Ordering::Relaxed)
}

#[cfg(windows)]
fn cursor_pos() -> Option<(i32, i32)> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt).is_ok() } {
        Some((pt.x, pt.y))
    } else {
        None
    }
}

#[cfg(not(windows))]
fn cursor_pos() -> Option<(i32, i32)> {
    None
}

fn open_centered_at(app: &AppHandle, size: f64, center: (i32, i32)) {
    let size = clamp_size(size);
    // Cancel any pending 5-second pill auto-hide timer while the wheel is open.
    super::overlay::mark_active(app);
    if app.get_webview_window(QUICKWHEEL_LABEL).is_none() {
        if let Err(e) = create_quickwheel(app) {
            crate::logging::log_error("quickwheel", &format!("create failed: {e}"));
            return;
        }
    }
    let Some(win) = app.get_webview_window(QUICKWHEEL_LABEL) else {
        return;
    };

    let (phys_w, phys_h) = apply_size_and_region(&win, size);
    let (x, y) = clamp_to_monitor(&win, center, phys_w, phys_h);
    let _ = win.set_position(tauri::PhysicalPosition::new(x, y));

    WHEEL_OPEN.store(true, Ordering::SeqCst);
    BLUR_GRACE_UNTIL.store(now_ms() + 280, Ordering::SeqCst);

    let _ = win.emit("quickwheel://open", size);
    show_instant_active(&win);
    super::overlay::raise_topmost(&win);
}

/// Show the circular quickwheel centered over the pill (clamped on-screen).
pub fn open(app: &AppHandle, size: f64) {
    let center = super::overlay::pill_center(app).unwrap_or((600, 500));
    open_centered_at(app, size, center);
}

/// Global shortcut toggle: bloom the circular quickwheel right under the mouse
/// cursor anywhere on screen (even when the pill is auto-hidden), or close it
/// if already open.
pub fn toggle_at_cursor(app: &AppHandle, size: f64) {
    if is_open() {
        close(app, true);
        return;
    }
    let center = cursor_pos()
        .or_else(|| super::overlay::pill_center(app))
        .unwrap_or((600, 500));
    open_centered_at(app, size, center);
}

/// Hide the circular quickwheel immediately with zero DWM transition ghost.
/// Pass `restore_focus = true` when closed intentionally via Esc / orb / Read Aloud
/// so the user's underlying app regains focus right away; pass `false` on blur
/// because the user just clicked another window that already has focus.
pub fn close(app: &AppHandle, restore_focus: bool) {
    let was_open = WHEEL_OPEN.swap(false, Ordering::SeqCst);
    let Some(win) = app.get_webview_window(QUICKWHEEL_LABEL) else {
        return;
    };
    hide_instant(&win);
    if was_open {
        let _ = win.emit("quickwheel://closed", ());
        if restore_focus {
            focus_external_window(&win);
        }
        // Resume the 5-second auto-hide countdown if Hide pill when idle is on.
        super::overlay::schedule_autohide(app);
    }
}

/// Update the circular quickwheel size live if it is currently open (or pre-size
/// while hidden so the next open is already the exact right dimensions).
pub fn set_size(app: &AppHandle, size: f64) {
    let size = clamp_size(size);
    let Some(win) = app.get_webview_window(QUICKWHEEL_LABEL) else {
        return;
    };
    let (phys_w, phys_h) = apply_size_and_region(&win, size);
    if WHEEL_OPEN.load(Ordering::Relaxed) {
        let center = super::overlay::pill_center(app).unwrap_or((600, 500));
        let (x, y) = clamp_to_monitor(&win, center, phys_w, phys_h);
        let _ = win.set_position(tauri::PhysicalPosition::new(x, y));
    }
}

/// Keep the open quickwheel strictly above the pill in z-order whenever the
/// pill keep-alive re-asserts HWND_TOPMOST.
pub(crate) fn ensure_topmost_if_open(app: &AppHandle) {
    if !WHEEL_OPEN.load(Ordering::Relaxed) {
        return;
    }
    if let Some(win) = app.get_webview_window(QUICKWHEEL_LABEL) {
        super::overlay::raise_topmost(&win);
    }
}
