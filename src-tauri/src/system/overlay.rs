use crate::AppState;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

/// True ONLY when the pill was hidden by the 5-second idle auto-hide timer
/// (never when the user manually clicked "Hide overlay"). Enables hover-to-peek.
static AUTO_HIDDEN: AtomicBool = AtomicBool::new(false);
/// Resting physical center `(x, y)` and DPI scale recorded right before the
/// pill auto-hides, so brushing the cursor over that spot wakes it up.
static AUTO_HIDE_SPOT: Mutex<Option<((i32, i32), f64)>> = Mutex::new(None);
/// Guards against spawning duplicate hover-peek polling tasks.
static PEEK_WATCHER_RUNNING: AtomicBool = AtomicBool::new(false);

pub const OVERLAY_LABEL: &str = "overlay";
// OPAQUE pill window. Opaque is the reliability choice: a transparent
// always-on-top WebView2 window gets occlusion-blanked (vanishes) on Windows,
// and the documented occlusion-disable browser arg breaks rendering here. The
// window is a FIXED size for idle/recording/processing — WebView2 window
// resizing is inherently janky/flickery on Windows (tauri#4236, #6322), so all
// state transitions are CSS animations INSIDE the window instead. Only the
// right-click menu or TTS bar changes the window size (a discrete snap).
// The circular Petal Iris quick-wheel lives in its own dedicated window
// (`system/quickwheel.rs`) so this pill never resizes, hides, or drifts.
const OVERLAY_W: f64 = 68.0;
const OVERLAY_H: f64 = 22.0;
const BOTTOM_MARGIN: f64 = 72.0;

/// Create the always-visible floating pill window.
pub fn create_overlay(app: &AppHandle) -> tauri::Result<()> {
    if app.get_webview_window(OVERLAY_LABEL).is_some() {
        return Ok(());
    }
    let builder = WebviewWindowBuilder::new(
        app,
        OVERLAY_LABEL,
        WebviewUrl::App("index.html?view=overlay".into()),
    )
    .title("Silent Voice Overlay")
    .inner_size(OVERLAY_W, OVERLAY_H)
    .decorations(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .shadow(false)
    .focused(false)
    .visible(false);

    // GTK sizes a NON-resizable window to its content's natural size and ignores
    // the requested one, so on Linux the pill came up as a 200x200 square. There
    // the window stays "resizable" but pinned by equal min/max sizes (apply_size
    // moves the pin).
    #[cfg(not(target_os = "linux"))]
    let builder = builder.resizable(false);
    #[cfg(target_os = "linux")]
    let builder = builder
        .resizable(true)
        .min_inner_size(OVERLAY_W, OVERLAY_H)
        .max_inner_size(OVERLAY_W, OVERLAY_H);

    // Windows stays opaque on purpose: a transparent always-on-top WebView2 window
    // goes invisible on some hardware (see CLAUDE.md hard rule 1). macOS and Linux
    // use WKWebView/WebKitGTK, where transparency works and is the only way to get
    // the pill's rounded corners - round_corners() is Windows-only.
    #[cfg(not(windows))]
    let builder = builder.transparent(true);

    let win = builder.build()?;
    super::quickwheel::disable_dwm_transitions(&win);

    let saved_pos: Option<(i32, i32)> = (|| {
        let path = dirs::config_dir()?.join("SilentVoice").join("overlay-pos.json");
        let data = std::fs::read_to_string(path).ok()?;
        let json: serde_json::Value = serde_json::from_str(&data).ok()?;
        Some((
            json.get("x")?.as_i64()? as i32,
            json.get("y")?.as_i64()? as i32,
        ))
    })();

    let mut restored = false;
    if let Some((x, y)) = saved_pos {
        if let Ok(monitors) = win.available_monitors() {
            for m in monitors {
                let pos = m.position();
                let size = m.size();
                let margin = 20;
                if x >= pos.x - margin && x <= pos.x + size.width as i32 + margin
                    && y >= pos.y - margin && y <= pos.y + size.height as i32 + margin
                {
                    let scale = win.scale_factor().unwrap_or(1.0);
                    let (w, h) = win
                        .outer_size()
                        .map(|s| (s.width as i32, s.height as i32))
                        .unwrap_or((
                            (OVERLAY_W * scale).round() as i32,
                            (OVERLAY_H * scale).round() as i32,
                        ));
                    let _ = win.set_position(tauri::PhysicalPosition::new(x - w / 2, y - h / 2));
                    restored = true;
                    break;
                }
            }
        }
    }

    if !restored {
        position_centered(&win, OVERLAY_W, OVERLAY_H);
    }

    let scale = win.scale_factor().unwrap_or(1.0);
    round_corners(
        &win,
        (OVERLAY_W * scale).round() as i32,
        (OVERLAY_H * scale).round() as i32,
    );

    let win_clone = win.clone();
    win.on_window_event(move |event| {
        if let tauri::WindowEvent::Moved(_) = event {
            if let Some(center) = current_center(&win_clone) {
                static LAST_POS: std::sync::Mutex<Option<(i32, i32)>> = std::sync::Mutex::new(None);
                if let Ok(mut last) = LAST_POS.lock() {
                    if *last != Some(center) {
                        *last = Some(center);
                        if let Some(mut path) = dirs::config_dir() {
                            path.push("SilentVoice");
                            let _ = std::fs::create_dir_all(&path);
                            path.push("overlay-pos.json");
                            let json = serde_json::json!({ "x": center.0, "y": center.1 });
                            let _ = std::fs::write(path, json.to_string());
                        }
                    }
                }
            }
        }
    });

    let _ = win.show();
    Ok(())
}

/// Round the window corners at the given PHYSICAL size. Windows 11 does it
/// via DWM (which keeps rounding through resizes). On Windows 10 that
/// attribute doesn't exist — DWM rejects it and the opaque pill shows square
/// corners — so fall back to a classic rounded window region.
#[cfg(windows)]
pub(crate) fn round_corners(win: &tauri::WebviewWindow, w: i32, h: i32) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    };
    use windows::Win32::Graphics::Gdi::{CreateRoundRectRgn, SetWindowRgn};

    let Ok(handle) = win.hwnd() else { return };
    let hwnd = HWND(handle.0 as *mut core::ffi::c_void);
    let pref = DWMWCP_ROUND;
    let dwm_ok = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &pref as *const _ as *const core::ffi::c_void,
            std::mem::size_of_val(&pref) as u32,
        )
        .is_ok()
    };
    if dwm_ok {
        return;
    }
    let scale = win.scale_factor().unwrap_or(1.0);
    let d = ((16.0 * scale) as i32).min(h);
    unsafe {
        let rgn = CreateRoundRectRgn(0, 0, w, h, d, d);
        let _ = SetWindowRgn(hwnd, rgn, true);
    }
}

#[cfg(not(windows))]
pub(crate) fn round_corners(_win: &tauri::WebviewWindow, _w: i32, _h: i32) {}

/// Position the window at bottom-center of the primary monitor.
fn position_centered(win: &tauri::WebviewWindow, w: f64, h: f64) {
    if let Ok(Some(monitor)) = win.primary_monitor() {
        let scale = monitor.scale_factor();
        let mw = monitor.size().width as f64 / scale;
        let mh = monitor.size().height as f64 / scale;
        let x = (mw - w) / 2.0;
        let y = mh - h - BOTTOM_MARGIN;
        let _ = win.set_position(tauri::LogicalPosition::new(x, y));
    }
}

/// Current window center in physical pixels (shadow is off, so outer == inner).
fn current_center(win: &tauri::WebviewWindow) -> Option<(i32, i32)> {
    if let (Ok(pos), Ok(size)) = (win.outer_position(), win.outer_size()) {
        Some((pos.x + size.width as i32 / 2, pos.y + size.height as i32 / 2))
    } else {
        None
    }
}

/// Physical center of the floating pill (used to anchor the circular quickwheel).
pub(crate) fn pill_center(app: &AppHandle) -> Option<(i32, i32)> {
    let win = app.get_webview_window(OVERLAY_LABEL)?;
    current_center(&win)
}

/// Current size in logical pixels.
fn current_logical_size(win: &tauri::WebviewWindow) -> (f64, f64) {
    let scale = win.scale_factor().unwrap_or(1.0);
    win.inner_size()
        .map(|s| (s.width as f64 / scale, s.height as f64 / scale))
        .unwrap_or((OVERLAY_W, OVERLAY_H))
}

/// Apply a size while keeping the given physical CENTER fixed.
fn apply_size(win: &tauri::WebviewWindow, width: f64, height: f64, center: (i32, i32)) {
    let scale = win.scale_factor().unwrap_or(1.0);
    let new_w = (width * scale).round() as i32;
    let new_h = (height * scale).round() as i32;
    let size = tauri::LogicalSize::new(width, height);
    #[cfg(target_os = "linux")]
    {
        let _ = win.set_min_size(None::<tauri::Size>);
        let _ = win.set_max_size(None::<tauri::Size>);
    }
    let _ = win.set_size(size);
    #[cfg(target_os = "linux")]
    {
        let _ = win.set_min_size(Some(size));
        let _ = win.set_max_size(Some(size));
    }
    let _ = win.set_position(tauri::PhysicalPosition::new(
        center.0 - new_w / 2,
        center.1 - new_h / 2,
    ));
    round_corners(win, new_w, new_h);
}

/// Resize the overlay window, center-anchored, in ONE step (used for right-click
/// context menu and TTS control bar).
pub fn animate_resize(app: &AppHandle, target_w: f64, target_h: f64) {
    if let Some(state) = app.try_state::<AppState>() {
        state.overlay_resize_gen.fetch_add(1, Ordering::SeqCst);
    }
    let Some(win) = app.get_webview_window(OVERLAY_LABEL) else {
        return;
    };
    let Some(center) = current_center(&win) else {
        return;
    };
    let (sw, sh) = current_logical_size(&win);
    if (sw - target_w).abs() < 1.0 && (sh - target_h).abs() < 1.0 {
        return;
    }
    apply_size(&win, target_w, target_h, center);
}

#[cfg(windows)]
fn show_window_noactivate_win32(win: &tauri::WebviewWindow) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_SHOWNOACTIVATE};
    if let Ok(handle) = win.hwnd() {
        unsafe {
            let _ = ShowWindow(HWND(handle.0 as *mut core::ffi::c_void), SW_SHOWNOACTIVATE);
        }
    }
}

#[cfg(windows)]
fn is_hwnd_visible(win: &tauri::WebviewWindow) -> bool {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::IsWindowVisible;
    win.hwnd()
        .map(|h| unsafe { IsWindowVisible(HWND(h.0 as *mut core::ffi::c_void)).as_bool() })
        .unwrap_or(false)
}

/// Show the overlay and clear the user-hidden + auto-hidden flags.
///
/// On Windows, both manual hide (`hide_overlay`) and idle auto-hide
/// (`autohide_overlay`) hide the HWND via `ShowWindow(SW_HIDE)` so WebView2
/// keeps `IsVisible = true`. Waking via `SW_SHOWNOACTIVATE` restores the pill
/// reliably on every path (dictation, hover-to-peek, tray toggle, settings)
/// with zero focus steal.
pub fn show_overlay(app: &AppHandle) {
    AUTO_HIDDEN.store(false, Ordering::SeqCst);
    if let Some(state) = app.try_state::<AppState>() {
        state.overlay_hidden.store(false, Ordering::Relaxed);
    }
    if let Some(win) = app.get_webview_window(OVERLAY_LABEL) {
        #[cfg(windows)]
        {
            show_window_noactivate_win32(&win);
        }
        #[cfg(not(windows))]
        {
            let _ = win.show();
        }
        raise_topmost(&win);
    }
}

fn show_overlay_noactivate(app: &AppHandle) {
    show_overlay(app);
}

#[cfg(windows)]
fn cursor_pos_phys() -> Option<(i32, i32)> {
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
fn cursor_pos_phys() -> Option<(i32, i32)> {
    None
}

fn cursor_near_spot(center: (i32, i32), scale: f64) -> bool {
    let Some((cx, cy)) = cursor_pos_phys() else {
        return false;
    };
    let rx = (48.0 * scale).round() as i32;
    let ry = (28.0 * scale).round() as i32;
    (cx - center.0).abs() <= rx && (cy - center.1).abs() <= ry
}

fn cursor_near_pill(app: &AppHandle) -> bool {
    let Some(win) = app.get_webview_window(OVERLAY_LABEL) else {
        return false;
    };
    let Some(center) = current_center(&win) else {
        return false;
    };
    let scale = win.scale_factor().unwrap_or(1.0);
    cursor_near_spot(center, scale)
}

/// Lightweight hover-to-peek watcher: active ONLY while the pill is auto-hidden.
/// Brushing the mouse over the pill's resting spot wakes it right back up; once
/// the mouse leaves, the 5-second auto-hide countdown resumes cleanly.
fn spawn_hover_peek_watcher(app: &AppHandle) {
    if !cfg!(windows) {
        return;
    }
    if PEEK_WATCHER_RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        while AUTO_HIDDEN.load(Ordering::Relaxed) {
            tokio::time::sleep(Duration::from_millis(120)).await;
            if !AUTO_HIDDEN.load(Ordering::Relaxed) {
                break;
            }
            let spot = AUTO_HIDE_SPOT.lock().ok().and_then(|g| *g);
            let Some((center, scale)) = spot else {
                break;
            };
            if cursor_near_spot(center, scale) {
                let app2 = app.clone();
                let _ = app.run_on_main_thread(move || {
                    show_overlay_noactivate(&app2);
                    // Wait until cursor moves away, then start the 5s auto-hide timer.
                    schedule_autohide(&app2);
                });
                break;
            }
        }
        PEEK_WATCHER_RUNNING.store(false, Ordering::SeqCst);
    });
}

/// Put a topmost window at the top of the always-on-top band.
#[cfg(windows)]
pub(crate) fn raise_topmost(win: &tauri::WebviewWindow) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE,
    };
    let Ok(handle) = win.hwnd() else { return };
    unsafe {
        let _ = SetWindowPos(
            HWND(handle.0 as *mut core::ffi::c_void),
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
    }
}

#[cfg(not(windows))]
pub(crate) fn raise_topmost(win: &tauri::WebviewWindow) {
    let _ = win.set_always_on_top(true);
}

/// Hide the overlay manually (tray / context menu) and disable hover-to-peek.
pub fn hide_overlay(app: &AppHandle) {
    AUTO_HIDDEN.store(false, Ordering::SeqCst);
    if let Some(state) = app.try_state::<AppState>() {
        state.overlay_hidden.store(true, Ordering::Relaxed);
    }
    super::quickwheel::close(app, false);
    if let Some(win) = app.get_webview_window(OVERLAY_LABEL) {
        hide_window_win32(&win);
    }
}

/// Called when the user toggles "Hide pill when idle" in Settings.
/// If turned OFF while the pill is currently auto-hidden, wake it immediately
/// (manual "Hide overlay" is still respected).
pub fn on_autohide_setting_changed(app: &AppHandle, enabled: bool) {
    if !enabled {
        mark_active(app);
        if AUTO_HIDDEN.load(Ordering::Relaxed) {
            show_overlay(app);
        }
    }
}

/// True when the user explicitly clicked "Hide overlay" (manual hide, not auto-hide).
fn is_manually_hidden(app: &AppHandle) -> bool {
    let hidden = app
        .try_state::<AppState>()
        .map(|s| s.overlay_hidden.load(Ordering::Relaxed))
        .unwrap_or(false);
    hidden && !AUTO_HIDDEN.load(Ordering::Relaxed)
}

#[cfg(windows)]
fn hide_window_win32(win: &tauri::WebviewWindow) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};
    if let Ok(handle) = win.hwnd() {
        unsafe {
            let _ = ShowWindow(HWND(handle.0 as *mut core::ffi::c_void), SW_HIDE);
        }
    }
}

#[cfg(not(windows))]
fn hide_window_win32(win: &tauri::WebviewWindow) {
    let _ = win.hide();
}

/// Auto-hide the pill after idle timeout, enabling hover-to-peek at its resting spot.
fn autohide_overlay(app: &AppHandle) {
    if is_manually_hidden(app) {
        return;
    }
    if let Some(win) = app.get_webview_window(OVERLAY_LABEL) {
        if let Some(center) = current_center(&win) {
            let scale = win.scale_factor().unwrap_or(1.0);
            if let Ok(mut spot) = AUTO_HIDE_SPOT.lock() {
                *spot = Some((center, scale));
            }
        }
        // Symmetry with SW_SHOWNOACTIVATE: keep WebView2 IsVisible intact so
        // hover-to-peek can wake the pill with zero focus steal.
        hide_window_win32(&win);
    }
    if let Some(state) = app.try_state::<AppState>() {
        state.overlay_hidden.store(true, Ordering::Relaxed);
    }
    AUTO_HIDDEN.store(true, Ordering::SeqCst);
    spawn_hover_peek_watcher(app);
}

/// Toggle overlay visibility (tray menu).
pub fn toggle_overlay(app: &AppHandle) {
    let hidden = app
        .try_state::<AppState>()
        .map(|s| s.overlay_hidden.load(Ordering::Relaxed))
        .unwrap_or(false);
    if hidden {
        show_overlay(app);
    } else {
        hide_overlay(app);
    }
}

/// Mark the pill as actively needed (about to record, or a fresh idle period
/// just started) — invalidates any pending auto-hide timer from before.
pub fn mark_active(app: &AppHandle) -> u64 {
    app.try_state::<AppState>()
        .map(|s| s.pill_activity_gen.fetch_add(1, Ordering::SeqCst) + 1)
        .unwrap_or(0)
}

/// If "hide the pill when idle" is on, hide it 5s from now — unless a newer
/// activity supersedes it, the quick wheel is open, or the cursor is hovering
/// over the pill (in which case we re-check once the cursor leaves).
pub fn schedule_autohide(app: &AppHandle) {
    if is_manually_hidden(app) {
        return;
    }
    let auto_hide = app
        .try_state::<AppState>()
        .and_then(|s| s.config.lock().ok().map(|c| c.pill_auto_hide))
        .unwrap_or(false);
    if !auto_hide {
        AUTO_HIDDEN.store(false, Ordering::SeqCst);
        return;
    }
    let my_gen = mark_active(app);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            let still_current = app
                .try_state::<AppState>()
                .map(|s| s.pill_activity_gen.load(Ordering::SeqCst) == my_gen)
                .unwrap_or(false);
            if !still_current {
                return;
            }
            // Pause auto-hide while the quick wheel is open or mouse hovers the pill.
            if super::quickwheel::is_open() || cursor_near_pill(&app) {
                continue;
            }
            let app2 = app.clone();
            let _ = app.run_on_main_thread(move || {
                let still_ok = app2
                    .try_state::<AppState>()
                    .map(|s| s.pill_activity_gen.load(Ordering::SeqCst) == my_gen)
                    .unwrap_or(false);
                if still_ok && !super::quickwheel::is_open() {
                    autohide_overlay(&app2);
                }
            });
            return;
        }
    });
}

/// Keep-alive: ensure the pill stays shown + topmost (unless the user hid it).
pub fn ensure_visible(app: &AppHandle) {
    let hidden = app
        .try_state::<AppState>()
        .map(|s| s.overlay_hidden.load(Ordering::Relaxed))
        .unwrap_or(false);
    if hidden {
        return;
    }
    if let Some(win) = app.get_webview_window(OVERLAY_LABEL) {
        #[cfg(windows)]
        {
            if !is_hwnd_visible(&win) {
                show_window_noactivate_win32(&win);
            }
        }
        #[cfg(not(windows))]
        {
            if !win.is_visible().unwrap_or(true) {
                let _ = win.show();
            }
        }
        raise_topmost(&win);
    }
    super::quickwheel::ensure_topmost_if_open(app);
}
