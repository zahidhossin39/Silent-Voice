// Foreground-application detection for per-app profiles (Windows only).
// Returns the focused window's executable basename, lowercased — e.g.
// "code.exe", "chrome.exe". Captured when recording STARTS, since that's the
// window the user is dictating into.

#[cfg(windows)]
pub fn foreground_app() -> Option<String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId,
    };

    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return None;
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(handle);
        ok.ok()?;

        let full = String::from_utf16_lossy(&buf[..len as usize]);
        let base = full.rsplit(['\\', '/']).next().unwrap_or(&full);
        Some(base.to_lowercase())
    }
}

#[cfg(target_os = "macos")]
pub fn foreground_app() -> Option<String> {
    run_cmd(
        "osascript",
        &[
            "-e",
            "tell application \"System Events\" to get name of first process whose frontmost is true",
        ],
    )
    .filter(|s| !s.is_empty())
    .map(|s| s.to_lowercase())
}

#[cfg(any(target_os = "linux", test))]
#[derive(Debug, PartialEq, Eq)]
struct LinuxWindowInfo {
    app: Option<String>,
    hwnd: isize,
}

#[cfg(any(target_os = "linux", test))]
fn parse_hex_window_id(raw: &str) -> Option<isize> {
    let hex = raw
        .trim()
        .strip_prefix("0x")
        .or_else(|| raw.trim().strip_prefix("0X"))
        .unwrap_or(raw.trim());
    let val = u64::from_str_radix(hex, 16).ok()?;
    if val == 0 {
        None
    } else {
        Some(val as isize)
    }
}

#[cfg(any(target_os = "linux", test))]
fn parse_xprop_active_window_token(output: &str) -> Option<&str> {
    output.split_whitespace().last()
}

#[cfg(any(target_os = "linux", test))]
fn parse_xprop_wm_class(output: &str) -> Option<String> {
    let trimmed = output.trim_end();
    let without_end_quote = trimmed.strip_suffix('"')?;
    let start = without_end_quote.rfind('"')?;
    let class = &without_end_quote[start + 1..];
    if class.is_empty() {
        None
    } else {
        Some(class.to_lowercase())
    }
}

/// Parse `hyprctl activewindow -j` JSON output.
/// Returns `None` on invalid JSON or an empty `{}` (no active window).
#[cfg(any(target_os = "linux", test))]
fn parse_hyprland_active_window(json: &str) -> Option<LinuxWindowInfo> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let obj = v.as_object()?;
    if obj.is_empty() {
        return None;
    }
    let app = obj
        .get("class")
        .and_then(|c| c.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            obj.get("initialClass")
                .and_then(|c| c.as_str())
                .filter(|s| !s.is_empty())
        })
        .map(|s| s.to_lowercase());
    let hwnd = obj
        .get("address")
        .and_then(|a| a.as_str())
        .and_then(parse_hex_window_id)
        .unwrap_or(0);
    if app.is_none() && hwnd == 0 {
        return None;
    }
    Some(LinuxWindowInfo { app, hwnd })
}

/// Walk a `swaymsg -t get_tree` JSON tree and extract the focused window's
/// app name (`app_id` for native Wayland, `window_properties.class` for
/// XWayland) and numeric `id`.
#[cfg(any(target_os = "linux", test))]
fn parse_sway_focused_node(json: &str) -> Option<LinuxWindowInfo> {
    fn find_focused(node: &serde_json::Value) -> Option<&serde_json::Value> {
        for key in ["nodes", "floating_nodes"] {
            if let Some(children) = node.get(key).and_then(|v| v.as_array()) {
                for child in children {
                    if let Some(found) = find_focused(child) {
                        return Some(found);
                    }
                }
            }
        }
        if node.get("focused").and_then(|v| v.as_bool()) == Some(true) {
            Some(node)
        } else {
            None
        }
    }

    let root: serde_json::Value = serde_json::from_str(json).ok()?;
    let focused = find_focused(&root)?;
    let app = focused
        .get("app_id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            focused
                .get("window_properties")
                .and_then(|wp| wp.get("class"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
        })
        .map(|s| s.to_lowercase());
    let node_type = focused.get("type").and_then(|v| v.as_str());
    if app.is_none() && matches!(node_type, Some("root" | "output" | "workspace")) {
        return None;
    }
    let hwnd = focused
        .get("id")
        .and_then(|v| v.as_i64())
        .map(|v| v as isize)
        .unwrap_or(0);
    if app.is_none() && hwnd == 0 {
        return None;
    }
    Some(LinuxWindowInfo { app, hwnd })
}

#[cfg(target_os = "linux")]
fn is_wayland_session() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
}

/// Resolve Wayland foreground info from native compositor output first.
/// When Hyprland or Sway is active and its CLI succeeded, trust its answer
/// even if `None` (empty workspace) instead of falling through to stale X11
/// `xprop` windows from another workspace.
#[cfg(any(target_os = "linux", test))]
fn resolve_wayland_foreground(
    hyprland_out: Option<&str>,
    sway_out: Option<&str>,
    xprop_fallback: impl FnOnce() -> Option<LinuxWindowInfo>,
) -> Option<LinuxWindowInfo> {
    if let Some(out) = hyprland_out {
        return parse_hyprland_active_window(out);
    }
    if let Some(out) = sway_out {
        return parse_sway_focused_node(out);
    }
    xprop_fallback()
}

/// On Wayland, query the active compositor natively (Hyprland, Sway) before
/// touching `xprop`. If neither compositor is active, only accept an `xprop`
/// result when `WM_CLASS` is actually present — rejecting XWayland's stuck
/// dummy window ID (`0x200000` / `2097152`) that has no `WM_CLASS`.
#[cfg(target_os = "linux")]
fn wayland_foreground() -> Option<LinuxWindowInfo> {
    let hyprland_out = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")
        .is_some_and(|v| !v.is_empty())
        .then(|| run_cmd("hyprctl", &["activewindow", "-j"]))
        .flatten();
    let sway_out = if hyprland_out.is_none()
        && std::env::var_os("SWAYSOCK").is_some_and(|v| !v.is_empty())
    {
        run_cmd("swaymsg", &["-t", "get_tree"])
    } else {
        None
    };
    resolve_wayland_foreground(hyprland_out.as_deref(), sway_out.as_deref(), || {
        let active_win = run_cmd("xprop", &["-root", "_NET_ACTIVE_WINDOW"])?;
        let win_id = parse_xprop_active_window_token(&active_win)?;
        let wm_class = run_cmd("xprop", &["-id", win_id, "WM_CLASS"])?;
        let app = parse_xprop_wm_class(&wm_class)?;
        let hwnd = parse_hex_window_id(win_id).unwrap_or(0);
        Some(LinuxWindowInfo {
            app: Some(app),
            hwnd,
        })
    })
}

#[cfg(target_os = "linux")]
pub fn foreground_app() -> Option<String> {
    if is_wayland_session() {
        return wayland_foreground().and_then(|info| info.app);
    }
    let active_win = run_cmd("xprop", &["-root", "_NET_ACTIVE_WINDOW"])?;
    let win_id = parse_xprop_active_window_token(&active_win)?;
    let wm_class = run_cmd("xprop", &["-id", win_id, "WM_CLASS"])?;
    parse_xprop_wm_class(&wm_class)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn run_cmd(cmd: &str, args: &[&str]) -> Option<String> {
    std::process::Command::new(cmd)
        .args(args)
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .map(|s| s.trim().to_string())
}

/// Raw handle (as isize) of the current foreground window, 0 if none. Captured
/// when recording starts and compared at paste time so text is never typed into
/// a window that stole focus mid-processing.
#[cfg(windows)]
pub fn foreground_hwnd() -> isize {
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    unsafe { GetForegroundWindow().0 as isize }
}

/// Bring the window the dictation started in back to the front, so the text
/// still lands there when something stole focus mid-processing. True only if
/// it really is in front afterwards.
#[cfg(windows)]
pub fn refocus(hwnd: isize) -> bool {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, IsIconic, IsWindow,
        IsWindowVisible, SetForegroundWindow, ShowWindow, SW_RESTORE,
    };
    let h = HWND(hwnd as *mut _);
    unsafe {
        if hwnd == 0 || !IsWindow(h).as_bool() || !IsWindowVisible(h).as_bool() {
            return false;
        }
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        if !SetForegroundWindow(h).as_bool() {
            // Windows blocks background apps from taking the foreground. Sharing
            // input with the current foreground thread for a moment lifts that.
            let fg_thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
            let me = GetCurrentThreadId();
            let attached = fg_thread != 0 && fg_thread != me && AttachThreadInput(me, fg_thread, true).as_bool();
            let _ = BringWindowToTop(h);
            let _ = SetForegroundWindow(h);
            if attached {
                let _ = AttachThreadInput(me, fg_thread, false);
            }
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(80));
    foreground_hwnd() == hwnd
}

/// Opens two real windows, so it's opt-in:
/// `cargo test --lib refocus_brings_window_back -- --ignored`
#[cfg(all(test, windows))]
#[test]
#[ignore]
fn refocus_brings_window_back() {
    use windows::core::w;
    use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
    let form = |title: &str| {
        std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", &format!(
                "Add-Type -A System.Windows.Forms; $f=New-Object Windows.Forms.Form; $f.Text='{title}'; $f.Add_Shown({{$f.Activate()}}); [void]$f.ShowDialog()"
            )])
            .spawn()
            .unwrap()
    };
    let mut a = form("SVRefocusA");
    std::thread::sleep(std::time::Duration::from_secs(4));
    let mut b = form("SVRefocusB");
    std::thread::sleep(std::time::Duration::from_secs(4));
    let ha = unsafe { FindWindowW(None, w!("SVRefocusA")) }.unwrap().0 as isize;
    let hb = unsafe { FindWindowW(None, w!("SVRefocusB")) }.unwrap().0 as isize;
    let b_was_front = foreground_hwnd() == hb;
    let ok = refocus(ha);
    let _ = a.kill();
    let _ = b.kill();
    assert!(b_was_front, "setup: B should have been in front");
    assert!(ok, "A did not come back to the front");
}

#[cfg(not(windows))]
pub fn refocus(_hwnd: isize) -> bool {
    false
}

#[cfg(target_os = "macos")]
pub fn foreground_hwnd() -> isize {
    // Provides app-level, not window-level, granularity on macOS.
    use std::hash::{Hash, Hasher};
    foreground_app()
        .map(|app| {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            app.hash(&mut hasher);
            hasher.finish() as isize
        })
        .unwrap_or(0)
}

#[cfg(target_os = "linux")]
pub fn foreground_hwnd() -> isize {
    if is_wayland_session() {
        return wayland_foreground().map(|info| info.hwnd).unwrap_or(0);
    }
    run_cmd("xprop", &["-root", "_NET_ACTIVE_WINDOW"])
        .and_then(|out| parse_xprop_active_window_token(&out).and_then(parse_hex_window_id))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hyprland_parses_class_and_hex_address() {
        let json = r#"{
            "address": "0x55a1b2c3d4e0",
            "class": "Firefox",
            "initialClass": "firefox",
            "title": "Silent Voice"
        }"#;
        let info = parse_hyprland_active_window(json).expect("should parse active window");
        assert_eq!(info.app.as_deref(), Some("firefox"));
        assert_eq!(info.hwnd, 0x55a1_b2c3_d4e0_u64 as isize);
    }

    #[test]
    fn hyprland_falls_back_to_initial_class_and_rejects_empty() {
        let with_initial = r#"{"address": "0x1234", "class": "", "initialClass": "Alacritty"}"#;
        let info = parse_hyprland_active_window(with_initial).expect("should use initialClass");
        assert_eq!(info.app.as_deref(), Some("alacritty"));
        assert_eq!(info.hwnd, 0x1234);

        assert_eq!(parse_hyprland_active_window("{}"), None);
        assert_eq!(parse_hyprland_active_window("not json"), None);
    }

    #[test]
    fn sway_parses_native_wayland_focused_node() {
        let tree = r#"{
            "id": 1,
            "type": "root",
            "focused": false,
            "nodes": [
                {
                    "id": 2,
                    "type": "workspace",
                    "focused": false,
                    "nodes": [
                        {
                            "id": 42,
                            "type": "con",
                            "focused": true,
                            "app_id": "Org.Wezfurlong.Wezterm",
                            "nodes": [],
                            "floating_nodes": []
                        }
                    ],
                    "floating_nodes": []
                }
            ],
            "floating_nodes": []
        }"#;
        let info = parse_sway_focused_node(tree).expect("should find focused node");
        assert_eq!(info.app.as_deref(), Some("org.wezfurlong.wezterm"));
        assert_eq!(info.hwnd, 42);
    }

    #[test]
    fn sway_parses_floating_xwayland_node_and_ignores_empty_workspace() {
        let floating = r#"{
            "id": 1,
            "type": "root",
            "focused": false,
            "nodes": [],
            "floating_nodes": [
                {
                    "id": 99,
                    "type": "floating_con",
                    "focused": true,
                    "app_id": null,
                    "window_properties": { "class": "Code", "instance": "code" },
                    "nodes": [],
                    "floating_nodes": []
                }
            ]
        }"#;
        let info = parse_sway_focused_node(floating).expect("should find floating xwayland node");
        assert_eq!(info.app.as_deref(), Some("code"));
        assert_eq!(info.hwnd, 99);

        let empty_ws = r#"{
            "id": 1,
            "type": "root",
            "focused": false,
            "nodes": [
                { "id": 5, "type": "workspace", "focused": true, "nodes": [], "floating_nodes": [] }
            ],
            "floating_nodes": []
        }"#;
        assert_eq!(parse_sway_focused_node(empty_ws), None);
    }

    #[test]
    fn xprop_helpers_parse_valid_and_reject_dummy_without_wm_class() {
        let active = "_NET_ACTIVE_WINDOW(WINDOW): window id # 0x200000\n";
        let tok = parse_xprop_active_window_token(active).expect("token");
        assert_eq!(tok, "0x200000");
        assert_eq!(parse_hex_window_id(tok), Some(0x200000));
        assert_eq!(parse_hex_window_id("0x0"), None);

        assert_eq!(
            parse_xprop_wm_class("WM_CLASS(STRING) = \"code\", \"Code\"\n"),
            Some("code".to_string())
        );
        assert_eq!(parse_xprop_wm_class("WM_CLASS:  not found.\n"), None);
        assert_eq!(parse_xprop_wm_class("WM_CLASS(STRING) = \"\", \"\"\n"), None);
    }

    #[test]
    fn empty_hyprland_or_sway_workspace_does_not_fall_through_to_xprop() {
        let mut xprop_called = false;
        let res = resolve_wayland_foreground(Some("{}"), None, || {
            xprop_called = true;
            Some(LinuxWindowInfo { app: Some("code".into()), hwnd: 0x123 })
        });
        assert_eq!(res, None);
        assert!(!xprop_called, "Hyprland empty workspace should not fall through to xprop");

        let empty_sway = r#"{"id":1,"type":"root","focused":false,"nodes":[{"id":5,"type":"workspace","focused":true,"nodes":[],"floating_nodes":[]}],"floating_nodes":[]}"#;
        let res = resolve_wayland_foreground(None, Some(empty_sway), || {
            xprop_called = true;
            Some(LinuxWindowInfo { app: Some("code".into()), hwnd: 0x123 })
        });
        assert_eq!(res, None);
        assert!(!xprop_called, "Sway empty workspace should not fall through to xprop");
    }
}
