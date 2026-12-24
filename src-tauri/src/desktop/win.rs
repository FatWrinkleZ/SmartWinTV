//! Window helpers: foreground detection and the non-activating overlay.

use std::collections::HashSet;
use windows::core::BOOL;
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Windows' own UI (Task View, Start, search, the lock screen, the touch
/// keyboard) and PowerToys: full-screen at times, but never a game, so the
/// controller mouse stays on over them.
const SHELL_PROCESSES: &[&str] = &[
    "explorer.exe",
    "startmenuexperiencehost.exe",
    "searchhost.exe",
    "searchapp.exe",
    "shellexperiencehost.exe",
    "shellhost.exe",
    "textinputhost.exe",
    "lockapp.exe",
];

pub fn hwnd(raw: isize) -> HWND {
    HWND(raw as *mut _)
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Foreground {
    pub hwnd: isize,
    /// The window belongs to this launcher process.
    pub ours: bool,
    /// Covers its whole monitor (a game or fullscreen video). Not for
    /// maximised windows (with an auto-hidden taskbar they cover it too) or
    /// Windows' own UI.
    pub fullscreen: bool,
    /// The desktop or taskbar rather than an app window.
    pub shell: bool,
    pub monitor_height: i32,
}

impl Foreground {
    /// Stand-in when Windows reports no foreground window (during a switch, or
    /// after a minimise with nothing else to activate) or it can't be read:
    /// treated as the desktop, so the controller falls back to mouse mode
    /// rather than keep a stale "the launcher is in front".
    pub fn desktop() -> Self {
        let height = unsafe { GetSystemMetrics(SM_CYSCREEN) };
        Foreground { hwnd: 0, ours: false, fullscreen: false, shell: true, monitor_height: height.max(1) }
    }
}

fn monitor_info(h: HWND) -> Option<MONITORINFO> {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe { GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut info) }
        .as_bool()
        .then_some(info)
}

/// The file name of a process's program, lowercased ("explorer.exe").
fn process_name(pid: u32) -> Option<String> {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) }.is_ok();
    unsafe {
        let _ = CloseHandle(process);
    }
    let path = String::from_utf16_lossy(&buf[..len as usize]);
    ok.then(|| path.rsplit('\\').next().unwrap_or(&path).to_lowercase())
}

fn is_shell_process(pid: u32) -> bool {
    process_name(pid).is_some_and(|name| SHELL_PROCESSES.contains(&name.as_str()) || name.starts_with("powertoys"))
}

fn class_name(h: HWND) -> String {
    let mut buf = [0u16; 64];
    let len = unsafe { GetClassNameW(h, &mut buf) }.max(0) as usize;
    String::from_utf16_lossy(&buf[..len])
}

pub fn foreground() -> Option<Foreground> {
    let h = unsafe { GetForegroundWindow() };
    if h.0.is_null() {
        return None;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    let info = monitor_info(h)?;
    let mut rect = RECT::default();
    unsafe { GetWindowRect(h, &mut rect) }.ok()?;
    let m = info.rcMonitor;
    let covers = rect.left <= m.left && rect.top <= m.top && rect.right >= m.right && rect.bottom >= m.bottom;
    // The desktop and taskbar also "cover" the screen but should get a mouse.
    // A minimised window can stay "foreground" when there's nothing else to
    // activate (e.g. the launcher minimised to show the desktop): that's the
    // desktop as far as the controller is concerned.
    let minimised = unsafe { IsIconic(h) }.as_bool();
    let shell = minimised || matches!(class_name(h).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd");
    // Only looked up for windows that cover the screen.
    let fullscreen = covers && !shell && !unsafe { IsZoomed(h) }.as_bool() && !is_shell_process(pid);
    Some(Foreground {
        hwnd: h.0 as isize,
        ours: pid == std::process::id() && !minimised,
        fullscreen,
        shell,
        monitor_height: m.bottom - m.top,
    })
}

fn is_cloaked(h: HWND) -> bool {
    let mut cloaked = 0u32;
    unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, 4) }.is_ok() && cloaked != 0
}

/// The window still exists and is shown (minimised counts as shown;
/// hidden-to-tray and cloaked UWP frames do not).
pub fn window_alive(raw: isize) -> bool {
    let h = hwnd(raw);
    let shown = unsafe { IsWindow(Some(h)).as_bool() && IsWindowVisible(h).as_bool() };
    shown && !is_cloaked(h)
}

/// Every visible top-level window right now.
pub fn visible_windows() -> HashSet<isize> {
    unsafe extern "system" fn collect(h: HWND, out: LPARAM) -> BOOL {
        let set = unsafe { &mut *(out.0 as *mut HashSet<isize>) };
        if unsafe { IsWindowVisible(h) }.as_bool() {
            set.insert(h.0 as isize);
        }
        BOOL(1)
    }
    let mut set = HashSet::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut set as *mut _ as isize));
    }
    set
}

/// Restores (if minimised) and focuses a window. Only works while one of
/// our windows is in the foreground, which is the case when called from the launcher.
pub fn bring_to_front(raw: isize) {
    let h = hwnd(raw);
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        let _ = SetForegroundWindow(h);
    }
}

/// Makes a window the foreground window even while another program is in
/// front (a plain SetForegroundWindow is refused then): attaching to the
/// foreground thread's input for the call lifts that lock. Works on our
/// non-activating overlay too; that style only stops clicks activating it.
pub fn force_foreground(raw: isize) -> bool {
    let h = hwnd(raw);
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        let fg = GetForegroundWindow();
        let fg_thread = if fg.0.is_null() { 0 } else { GetWindowThreadProcessId(fg, None) };
        let me = GetCurrentThreadId();
        let attach = fg_thread != 0 && fg_thread != me;
        if attach {
            let _ = AttachThreadInput(me, fg_thread, true);
        }
        let ok = SetForegroundWindow(h).as_bool();
        if attach {
            let _ = AttachThreadInput(me, fg_thread, false);
        }
        ok
    }
}

/// Makes the desktop the foreground window, so keyboard input (and the
/// controller's mouse mode) goes there, e.g. after minimising the launcher.
pub fn activate_desktop() {
    let shell = unsafe { GetShellWindow() };
    if !shell.0.is_null() {
        unsafe {
            let _ = SetForegroundWindow(shell);
        }
    }
}

/// Asks a window to close, as if its X button was clicked.
pub fn close_window(raw: isize) {
    unsafe {
        let _ = PostMessageW(Some(hwnd(raw)), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

/// Makes a window click-through-safe: it never activates or takes focus,
/// so keystrokes keep going to the app underneath.
pub fn make_non_activating(raw: isize) {
    let h = hwnd(raw);
    unsafe {
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        SetWindowLongPtrW(h, GWL_EXSTYLE, ex | (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0) as isize);
    }
}

/// Shows the overlay over the work area of the monitor `near` is on, without activating it.
pub fn show_overlay(overlay: isize, near: isize) {
    let Some(info) = monitor_info(hwnd(near)) else { return };
    let r = info.rcWork;
    unsafe {
        let _ = SetWindowPos(
            hwnd(overlay),
            Some(HWND_TOPMOST),
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
}

pub fn hide_overlay(overlay: isize) {
    unsafe {
        let _ = ShowWindow(hwnd(overlay), SW_HIDE);
    }
}
