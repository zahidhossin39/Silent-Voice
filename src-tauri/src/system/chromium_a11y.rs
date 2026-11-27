// Wake Chromium's accessibility tree in one window instead of system-wide.
//
// Chromium, Electron and WebView2 apps (Chrome, Edge, Slack, Discord, VS Code,
// WhatsApp) build no accessibility tree until they think a screen reader is
// running, so their text fields have no TextPattern. We used to turn on the
// system-wide screen-reader flag (SPI_SETSCREENREADER), which wakes EVERY
// Chromium app on the PC and slows them all. Instead, send the window's
// render widget `WM_GETOBJECT` with object id 1: Chromium treats that custom
// id as "a screen reader is here" and enables accessibility for that browser
// process only. (Grammarly does the same; see docs/grammar-vs-grammarly.md.)

use windows::Win32::Foundation::{BOOL, HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GetClassNameW, PostMessageW, SendMessageTimeoutW, SMTO_ABORTIFHUNG,
    WM_GETOBJECT,
};

/// Chromium's "screen reader detected" object id (kIdCustom).
const SCREEN_READER_PROBE: isize = 1;
const RENDER_WIDGET: &str = "Chrome_RenderWidgetHostHWND";

fn class_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// Is this a Chromium render widget? (EVENT_SYSTEM_ALERT probes come from it.)
pub fn is_render_widget(hwnd: HWND) -> bool {
    class_of(hwnd) == RENDER_WIDGET
}

/// Ping every Chromium render widget inside this top-level window. Cross-
/// process children (a WebView2 inside a WinUI app) are found too. Returns
/// how many widgets were pinged.
pub fn wake(top: HWND) -> usize {
    unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> BOOL {
        // Visually hosted WebView2 (WinUI 3 apps such as WhatsApp) has no
        // render widget, only a Chrome_WidgetWin_* window; Chromium answers
        // the same probe there.
        if is_render_widget(hwnd) || class_of(hwnd).starts_with("Chrome_WidgetWin") {
            // A hung app must not stall the watcher: give up after 100 ms.
            let _ = SendMessageTimeoutW(
                hwnd,
                WM_GETOBJECT,
                WPARAM(0),
                LPARAM(SCREEN_READER_PROBE),
                SMTO_ABORTIFHUNG,
                100,
                None,
            );
            *(lp.0 as *mut usize) += 1;
        }
        true.into()
    }
    let mut n = 0usize;
    unsafe {
        let _ = EnumChildWindows(top, Some(each), LPARAM(&mut n as *mut usize as isize));
    }
    n
}

/// Answer a Chromium EVENT_SYSTEM_ALERT probe without blocking the hook thread.
pub fn answer_probe(hwnd: HWND) {
    unsafe {
        let _ = PostMessageW(hwnd, WM_GETOBJECT, WPARAM(0), LPARAM(SCREEN_READER_PROBE));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
    use windows::core::VARIANT;
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationTextPattern, TreeScope_Descendants,
        UIA_ControlTypePropertyId, UIA_EditControlTypeId, UIA_TextPatternId,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, IsWindowVisible, SystemParametersInfoW,
        SPI_GETSCREENREADER, SPI_SETSCREENREADER, SPIF_SENDCHANGE, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };

    fn window_of(pid: u32) -> Option<HWND> {
        unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
            let want = &mut *(lp.0 as *mut (u32, HWND));
            let mut p = 0u32;
            GetWindowThreadProcessId(h, Some(&mut p));
            if p == want.0 && IsWindowVisible(h).as_bool() && class_of(h).starts_with("Chrome_WidgetWin") {
                want.1 = h;
                return false.into();
            }
            true.into()
        }
        let mut want = (pid, HWND::default());
        unsafe {
            let _ = EnumWindows(Some(each), LPARAM(&mut want as *mut _ as isize));
        }
        (!want.1.is_invalid()).then_some(want.1)
    }

    /// Text of the page's own text box (not the address bar, whose browser UI
    /// is always readable), if the page's tree is awake.
    fn edit_text(uia: &IUIAutomation, top: HWND) -> Option<String> {
        unsafe {
            let root = uia.ElementFromHandle(top).ok()?;
            let cond = uia
                .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_EditControlTypeId.0))
                .ok()?;
            let all = root.FindAll(TreeScope_Descendants, &cond).ok()?;
            for i in 0..all.Length().ok()? {
                let Ok(el) = all.GetElement(i) else { continue };
                let Some(tp) = el
                    .GetCurrentPattern(UIA_TextPatternId)
                    .ok()
                    .and_then(|p| p.cast::<IUIAutomationTextPattern>().ok())
                else {
                    continue;
                };
                let text = tp.DocumentRange().ok()?.GetText(200).ok()?.to_string();
                if !text.starts_with("data:") {
                    return Some(text);
                }
            }
            None
        }
    }
    use windows::core::Interface;

    /// Run by hand: `cargo test --lib chromium_a11y -- --ignored --nocapture`.
    /// Starts a fresh Edge with the screen-reader flag off and checks that
    /// waking ONE window makes its text box readable.
    #[test]
    #[ignore]
    fn waking_one_window_makes_its_text_box_readable() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let mut flag = 0i32;
            let _ = SystemParametersInfoW(SPI_GETSCREENREADER, 0, Some(&mut flag as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
            if flag != 0 {
                let _ = SystemParametersInfoW(SPI_SETSCREENREADER, 0, None, SPIF_SENDCHANGE);
            }
            let profile = std::env::temp_dir().join(format!("sv-a11y-test-{}", std::process::id()));
            let mut edge = std::process::Command::new(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe")
                .arg(format!("--user-data-dir={}", profile.display()))
                .args(["--no-first-run", "--no-default-browser-check", "--new-window"])
                .arg("data:text/html,<textarea autofocus>I has teh apple</textarea>")
                .spawn()
                .expect("start Edge");
            let deadline = Instant::now() + Duration::from_secs(15);
            let top = loop {
                if let Some(h) = window_of(edge.id()) {
                    break h;
                }
                assert!(Instant::now() < deadline, "no Edge window");
                std::thread::sleep(Duration::from_millis(200));
            };
            std::thread::sleep(Duration::from_secs(3)); // let the page load
            let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
            let before = edit_text(&uia, top);
            let pinged = wake(top);
            let mut after = None;
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                after = edit_text(&uia, top);
                if after.is_some() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            println!("flag was {flag}; before wake: {before:?}; pinged {pinged}; after: {after:?}");
            let _ = edge.kill();
            // Edge hands the launch to another process; kill by profile folder.
            let script = format!(
                "Get-CimInstance Win32_Process -Filter \"name='msedge.exe'\" | Where-Object {{ $_.CommandLine -like '*{}*' }} | ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force }}",
                profile.file_name().unwrap().to_string_lossy()
            );
            let _ = std::process::Command::new("powershell").args(["-NoProfile", "-Command", &script]).output();
            std::thread::sleep(Duration::from_millis(500));
            if flag != 0 {
                let _ = SystemParametersInfoW(SPI_SETSCREENREADER, 1, None, SPIF_SENDCHANGE);
            }
            let _ = std::fs::remove_dir_all(&profile);
            assert!(pinged > 0, "found no render widget");
            assert_eq!(after.as_deref(), Some("I has teh apple"));
        }
    }
}
