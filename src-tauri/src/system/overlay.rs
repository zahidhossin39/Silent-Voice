use crate::AppState;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

#[cfg(windows)]
use std::sync::atomic::AtomicIsize;

/// Monotonic milliseconds since first overlay call (for blur grace windows).
fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// True while the circular Petal Iris quick-menu is expanded. Keeps the
/// `Moved` listener from overwriting the user's saved pill position with the
/// clamped radial position, and enables blur-to-dismiss.
static RADIAL_OPEN: AtomicBool = AtomicBool::new(false);
/// True during the ~25ms atomic hide -> reshape -> reveal transition so the
/// 2s keep-alive loop doesn't prematurely show an un-painted frame.
static RESHAPING: AtomicBool = AtomicBool::new(false);
static REVEAL_GEN: AtomicU64 = AtomicU64::new(0);
/// Ignore `Focused(false)` until this monotonic timestamp so the Win32
/// `SW_HIDE -> SW_SHOW -> set_focus` sequence never bounce-closes the wheel.
static BLUR_GRACE_UNTIL: AtomicU64 = AtomicU64::new(0);
/// The pill's physical center right before expanding into the radial wheel,
/// restored on close so edge-clamping never makes the pill drift.
static SAVED_PILL_CENTER: Mutex<Option<(i32, i32)>> = Mutex::new(None);
#[cfg(windows)]
static PREV_FOREGROUND: AtomicIsize = AtomicIsize::new(0);

pub const OVERLAY_LABEL: &str = "overlay";
// OPAQUE pill window. Opaque is the reliability choice: a transparent
// always-on-top WebView2 window gets occlusion-blanked (vanishes) on Windows,
// and the documented occlusion-disable browser arg breaks rendering here. The
// window is a FIXED size for idle/recording/processing — WebView2 window
// resizing is inherently janky/flickery on Windows (tauri#4236, #6322), so all
// state transitions are CSS animations INSIDE the window instead. Only the
// right-click menu changes the window size (a discrete popup, snapped
// instantly). Shadow is OFF — the drop shadow inflated size measurements and
// made the pill drift downward each resize. Win11 corners are rounded via DWM
// so it still looks like a pill.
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
                    // Use the window's REAL size, not OVERLAY_W×scale: at
                    // creation the scale factor can still be wrong, and the
                    // saved center comes from the actual outer size — any
                    // mismatch shifts the center a fixed amount per restart,
                    // making the pill "walk" across the screen.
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
    win.on_window_event(move |event| match event {
        tauri::WindowEvent::Moved(_) => {
            if RADIAL_OPEN.load(Ordering::Relaxed) {
                return;
            }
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
        tauri::WindowEvent::Focused(false) => {
            if RADIAL_OPEN.load(Ordering::Relaxed)
                && !RESHAPING.load(Ordering::Relaxed)
                && now_ms() >= BLUR_GRACE_UNTIL.load(Ordering::Relaxed)
            {
                let _ = win_clone.emit("overlay://blur", ());
            }
        }
        _ => {}
    });

    let _ = win.show();
    Ok(())
}

/// Round the window corners at the given PHYSICAL size. Windows 11 does it
/// via DWM (which keeps rounding through resizes). On Windows 10 that
/// attribute doesn't exist — DWM rejects it and the opaque pill shows square
/// corners — so fall back to a classic rounded window region. The region is
/// fixed to one size, so apply_size re-invokes this after every resize.
#[cfg(windows)]
pub(crate) fn round_corners(win: &tauri::WebviewWindow, w: i32, h: i32) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    };
    use windows::Win32::Graphics::Gdi::{CreateRoundRectRgn, SetWindowRgn};

    let Ok(handle) = win.hwnd() else { return };
    let hwnd = HWND(handle.0 as *mut core::ffi::c_void);
    // Attempt DWM every call (cheap, idempotent, and correct even if the
    // window is ever recreated) — only fall back when it's unsupported.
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
    // ~8px logical corner radius, matching Win11's DWM rounding. Region edges
    // are 1-bit (slightly jagged) but far better than square corners.
    let scale = win.scale_factor().unwrap_or(1.0);
    let d = ((16.0 * scale) as i32).min(h);
    unsafe {
        // Exclusive right/bottom bounds: (0,0,w,h) covers pixels 0..w-1 —
        // exactly the window rect.
        let rgn = CreateRoundRectRgn(0, 0, w, h, d, d);
        let _ = SetWindowRgn(hwnd, rgn, true); // SetWindowRgn owns rgn
    }
}

#[cfg(not(windows))]
pub(crate) fn round_corners(_win: &tauri::WebviewWindow, _w: i32, _h: i32) {}

/// Clip an opaque overlay window to a crisp circle on Windows using a Win32
/// elliptic region (keeps `transparent(false)` so WebView2 never occlusion-blanks,
/// while removing the square window corners around the circular Petal Iris dial).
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
        // Exclusive right/bottom bounds (0..w, 0..h) match the exact client circle.
        let rgn = CreateEllipticRgn(0, 0, w, h);
        let _ = SetWindowRgn(hwnd, rgn, true);
    }
}

#[cfg(not(windows))]
fn apply_circular_region(_win: &tauri::WebviewWindow, _w: i32, _h: i32) {}

#[cfg(windows)]
fn clear_window_region(win: &tauri::WebviewWindow) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{SetWindowRgn, HRGN};

    let Ok(handle) = win.hwnd() else { return };
    let hwnd = HWND(handle.0 as *mut core::ffi::c_void);
    unsafe {
        let _ = SetWindowRgn(hwnd, HRGN::default(), true);
    }
}

#[cfg(not(windows))]
fn clear_window_region(_win: &tauri::WebviewWindow) {}

#[cfg(windows)]
fn capture_prev_foreground(win: &tauri::WebviewWindow) {
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    let Ok(handle) = win.hwnd() else { return };
    let self_raw = handle.0 as isize;
    let fg = unsafe { GetForegroundWindow().0 as isize };
    if fg != 0 && fg != self_raw {
        PREV_FOREGROUND.store(fg, Ordering::SeqCst);
    }
}

#[cfg(not(windows))]
fn capture_prev_foreground(_win: &tauri::WebviewWindow) {}

#[cfg(windows)]
fn restore_prev_foreground() {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{IsWindow, SetForegroundWindow};
    let raw = PREV_FOREGROUND.swap(0, Ordering::SeqCst);
    if raw == 0 {
        return;
    }
    let hwnd = HWND(raw as *mut core::ffi::c_void);
    unsafe {
        if IsWindow(hwnd).as_bool() {
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

#[cfg(not(windows))]
fn restore_prev_foreground() {}

/// Clamp a top-left physical position so a (w × h) popup stays fully inside
/// the monitor work area containing `center`.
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

/// Position the window at bottom-center of the primary monitor (bottom edge
/// fixed, so growing for the menu extends upward).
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
    // Linux: drop the old min/max pin, resize, then pin to the new size.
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
    // Windows 10 rounds via a size-specific window region — refresh it.
    round_corners(win, new_w, new_h);
}

#[cfg(windows)]
fn hide_window_now(win: &tauri::WebviewWindow) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};
    let Ok(handle) = win.hwnd() else { return };
    unsafe {
        let _ = ShowWindow(HWND(handle.0 as *mut core::ffi::c_void), SW_HIDE);
    }
}

#[cfg(not(windows))]
fn hide_window_now(win: &tauri::WebviewWindow) {
    let _ = win.hide();
}

#[cfg(windows)]
fn show_window_noactivate(win: &tauri::WebviewWindow) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_SHOWNOACTIVATE};
    let Ok(handle) = win.hwnd() else { return };
    unsafe {
        let _ = ShowWindow(HWND(handle.0 as *mut core::ffi::c_void), SW_SHOWNOACTIVATE);
    }
}

#[cfg(not(windows))]
fn show_window_noactivate(win: &tauri::WebviewWindow) {
    let _ = win.show();
}

#[cfg(windows)]
fn show_window_active(win: &tauri::WebviewWindow) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{SetForegroundWindow, ShowWindow, SW_SHOW};
    let Ok(handle) = win.hwnd() else { return };
    let hwnd = HWND(handle.0 as *mut core::ffi::c_void);
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

#[cfg(not(windows))]
fn show_window_active(win: &tauri::WebviewWindow) {
    let _ = win.show();
    let _ = win.set_focus();
}

/// Reveal the overlay after an atomic reshape once the frontend has swapped its
/// DOM for the new size. Safe to call multiple times (idempotent).
pub fn reveal_overlay(app: &AppHandle, focus: bool) {
    REVEAL_GEN.fetch_add(1, Ordering::SeqCst);
    let hidden = app
        .try_state::<AppState>()
        .map(|s| s.overlay_hidden.load(Ordering::Relaxed))
        .unwrap_or(false);
    if hidden {
        RESHAPING.store(false, Ordering::SeqCst);
        return;
    }
    let Some(win) = app.get_webview_window(OVERLAY_LABEL) else {
        RESHAPING.store(false, Ordering::SeqCst);
        return;
    };
    if focus {
        // Grant a short blur-ignore grace window BEFORE clearing RESHAPING so
        // any stale WM_ACTIVATE(WA_INACTIVE) from the SW_HIDE step can never
        // bounce-close the freshly opened wheel.
        BLUR_GRACE_UNTIL.store(now_ms() + 300, Ordering::SeqCst);
        show_window_active(&win);
        let _ = win.show();
        raise_topmost(&win);
        let _ = win.set_focus();
    } else {
        show_window_noactivate(&win);
        raise_topmost(&win);
    }
    RESHAPING.store(false, Ordering::SeqCst);
}

/// Safety fallback so a hidden reshaping window can never stay invisible if JS
/// fails to call `reveal_overlay`.
fn schedule_reveal_fallback(app: &AppHandle, my_gen: u64, focus: bool) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(90)).await;
        if REVEAL_GEN.load(Ordering::SeqCst) == my_gen {
            let app2 = app.clone();
            let _ = app.run_on_main_thread(move || {
                if REVEAL_GEN.load(Ordering::SeqCst) == my_gen {
                    reveal_overlay(&app2, focus);
                }
            });
        }
    });
}

/// Resize the overlay window and switch between the rectangular/pill shape and
/// the circular Petal Iris quick-menu shape, preserving the user's saved pill
/// center with zero drift and zero intermediate square-frame flashes on Windows.
pub fn set_shape_and_size(app: &AppHandle, target_w: f64, target_h: f64, circular: bool) {
    // Bump the generation so any legacy in-flight tween exits immediately.
    if let Some(state) = app.try_state::<AppState>() {
        state.overlay_resize_gen.fetch_add(1, Ordering::SeqCst);
    }
    let Some(win) = app.get_webview_window(OVERLAY_LABEL) else {
        return;
    };

    if circular {
        let was_open = RADIAL_OPEN.swap(true, Ordering::SeqCst);
        if !was_open {
            if let Some(c) = current_center(&win) {
                if let Ok(mut saved) = SAVED_PILL_CENTER.lock() {
                    *saved = Some(c);
                }
            }
            capture_prev_foreground(&win);
        }
        let center = SAVED_PILL_CENTER
            .lock()
            .ok()
            .and_then(|g| *g)
            .or_else(|| current_center(&win))
            .unwrap_or((400, 400));

        let scale = win.scale_factor().unwrap_or(1.0);
        let new_w = (target_w * scale).round() as i32;
        let new_h = (target_h * scale).round() as i32;
        let size = tauri::LogicalSize::new(target_w, target_h);

        // Hide BEFORE resizing + clipping so DWM never composites an unclipped
        // square frame or a stretched pill frame while transitioning.
        let my_gen = REVEAL_GEN.fetch_add(1, Ordering::SeqCst) + 1;
        RESHAPING.store(true, Ordering::SeqCst);
        hide_window_now(&win);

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
        let (x, y) = clamp_to_monitor(&win, center, new_w, new_h);
        let _ = win.set_position(tauri::PhysicalPosition::new(x, y));
        apply_circular_region(&win, new_w, new_h);

        // Frontend calls `reveal_overlay(true)` once React mounts the wheel;
        // this 90ms safety net guarantees it can never stay hidden.
        schedule_reveal_fallback(app, my_gen, true);
        return;
    }

    let was_open = RADIAL_OPEN.swap(false, Ordering::SeqCst);
    let center = if was_open {
        SAVED_PILL_CENTER
            .lock()
            .ok()
            .and_then(|mut g| g.take())
            .or_else(|| current_center(&win))
    } else {
        current_center(&win)
    };
    let Some(center) = center else {
        return;
    };

    let (sw, sh) = current_logical_size(&win);
    if !was_open && (sw - target_w).abs() < 1.0 && (sh - target_h).abs() < 1.0 {
        return;
    }

    if was_open {
        // Hide FIRST while still clipped as a circle — eliminates BOTH the
        // black square-corners frame (clear_window_region before shrink) AND
        // the giant 456×456 pill frame while React swaps back to RecordingOverlay!
        let my_gen = REVEAL_GEN.fetch_add(1, Ordering::SeqCst) + 1;
        RESHAPING.store(true, Ordering::SeqCst);
        hide_window_now(&win);
        clear_window_region(&win);
        apply_size(&win, target_w, target_h, center);
        restore_prev_foreground();
        schedule_reveal_fallback(app, my_gen, false);
    } else {
        apply_size(&win, target_w, target_h, center);
    }
}

/// Resize the overlay window, center-anchored, in ONE step. Window resizing
/// on Windows/WebView2 repaints so slowly that any multi-step tween reads as
/// flicker (tauri#4236, #6322) — smooth state transitions are done with CSS
/// inside the fixed-size pill instead; this only fires for the right-click
/// menu, where an instant snap looks like a popup opening.
pub fn animate_resize(app: &AppHandle, target_w: f64, target_h: f64) {
    set_shape_and_size(app, target_w, target_h, false);
}

/// Show the overlay and clear the user-hidden flag.
pub fn show_overlay(app: &AppHandle) {
    if let Some(state) = app.try_state::<AppState>() {
        state.overlay_hidden.store(false, Ordering::Relaxed);
    }
    if let Some(win) = app.get_webview_window(OVERLAY_LABEL) {
        let _ = win.show();
        raise_topmost(&win);
    }
}

/// Put the pill at the top of the always-on-top band. tao's
/// `set_always_on_top(true)` only calls SetWindowPos when the flag CHANGES, so
/// once set it's a no-op — any topmost window opened later (Task Manager, a
/// video pop-out, another app's overlay) stayed above the pill for good.
/// scripts/pill_zorder_check.py reproduces that.
#[cfg(windows)]
fn raise_topmost(win: &tauri::WebviewWindow) {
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
fn raise_topmost(win: &tauri::WebviewWindow) {
    let _ = win.set_always_on_top(true);
}

/// Hide the overlay and set the user-hidden flag (so keep-alive leaves it).
pub fn hide_overlay(app: &AppHandle) {
    if let Some(state) = app.try_state::<AppState>() {
        state.overlay_hidden.store(true, Ordering::Relaxed);
    }
    if let Some(win) = app.get_webview_window(OVERLAY_LABEL) {
        let _ = win.hide();
    }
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
/// call to `mark_active` (a fresh recording, or a later idle transition)
/// superseded this one in the meantime.
pub fn schedule_autohide(app: &AppHandle) {
    let auto_hide = app
        .try_state::<AppState>()
        .and_then(|s| s.config.lock().ok().map(|c| c.pill_auto_hide))
        .unwrap_or(false);
    if !auto_hide {
        return;
    }
    let my_gen = mark_active(app);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(5)).await;
        let still_current = app
            .try_state::<AppState>()
            .map(|s| s.pill_activity_gen.load(Ordering::SeqCst) == my_gen)
            .unwrap_or(false);
        if still_current {
            hide_overlay(&app);
        }
    });
}

/// Keep-alive: ensure the pill stays shown + topmost (unless the user hid it).
/// With an opaque window this just guards against another window stealing the
/// topmost slot — it can no longer go invisible.
pub fn ensure_visible(app: &AppHandle) {
    if RESHAPING.load(Ordering::Relaxed) {
        return;
    }
    let hidden = app
        .try_state::<AppState>()
        .map(|s| s.overlay_hidden.load(Ordering::Relaxed))
        .unwrap_or(false);
    if hidden {
        return;
    }
    if let Some(win) = app.get_webview_window(OVERLAY_LABEL) {
        if !win.is_visible().unwrap_or(true) {
            let _ = win.show();
        }
        raise_topmost(&win);
    }
}
