//! Screen-off idle: the PC stays awake (no system sleep) but goes as quiet as
//! it can while the display is off.
//!
//! Windows decides *when* the display turns off: the power plan's "Turn off
//! display" timeout, which also honours video players that ask to keep the
//! screen on. This module
//! - makes controller input count as activity for that timeout (XInput alone
//!   doesn't, so browsing the launcher with the D-pad would otherwise let the
//!   screen turn off under you),
//! - tracks whether the display is on, so the polling loops can slow down and
//!   the web page can stop its gamepad loop while it is off,
//! - wakes the display on a controller press, swallowing that press so it
//!   doesn't also launch or click something, and ignores the controller for a
//!   moment after any wake, while the TV is still turning on,
//! - keeps the display on while an app with "No sleep when inactive" is open.

use super::sim;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use windows::Win32::Foundation::{HANDLE, LPARAM, WPARAM};
use windows::Win32::System::Power::{
    PowerSettingRegisterNotification, SetThreadExecutionState, DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS,
    ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, POWERBROADCAST_SETTING,
};
use windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
use windows::Win32::UI::WindowsAndMessaging::{
    PostMessageW, DEVICE_NOTIFY_CALLBACK, HWND_BROADCAST, PBT_POWERSETTINGCHANGE, SC_MONITORPOWER, WM_SYSCOMMAND,
};

/// How often held input resets Windows' idle timers (they count in seconds).
const RESET_EVERY: Duration = Duration::from_secs(1);
const FAKE_SLEEP_DELAY: Duration = Duration::from_millis(1500);
/// After the display turns back on, the controller is ignored this long (the
/// TV takes a few seconds to show a picture). The page waits as long:
/// WAKE_GRACE_MS in main.js.
const WAKE_GRACE: Duration = Duration::from_secs(3);

static DISPLAY_OFF: AtomicBool = AtomicBool::new(false);
static APP: OnceLock<AppHandle> = OnceLock::new();

/// True while Windows has the display turned off.
pub fn display_off() -> bool {
    DISPLAY_OFF.load(Ordering::Relaxed)
}

/// Starts listening for display on/off changes. Windows calls back on its own
/// thread, so no window or polling thread is needed.
pub fn watch(app: AppHandle) {
    let _ = APP.set(app);
    // Windows keeps a pointer to these for as long as the registration lives,
    // which is the life of the process.
    static PARAMS: OnceLock<SendParams> = OnceLock::new();
    let params = PARAMS.get_or_init(|| {
        SendParams(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS { Callback: Some(on_power_setting), Context: std::ptr::null_mut() })
    });
    let mut registration: *mut c_void = std::ptr::null_mut();
    let err = unsafe {
        PowerSettingRegisterNotification(
            &GUID_CONSOLE_DISPLAY_STATE,
            DEVICE_NOTIFY_CALLBACK,
            HANDLE(&params.0 as *const _ as *mut c_void),
            &mut registration,
        )
    };
    if err.0 != 0 {
        eprintln!("Couldn't watch the display state (error {}); screen-off idle disabled", err.0);
    }
}

struct SendParams(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS);
// Only ever read by Windows; the context pointer is null.
unsafe impl Send for SendParams {}
unsafe impl Sync for SendParams {}

unsafe extern "system" fn on_power_setting(_context: *const c_void, kind: u32, setting: *const c_void) -> u32 {
    if kind == PBT_POWERSETTINGCHANGE && !setting.is_null() {
        let setting = unsafe { &*(setting as *const POWERBROADCAST_SETTING) };
        if setting.PowerSetting == GUID_CONSOLE_DISPLAY_STATE && setting.DataLength >= 1 {
            // 0 = off, 1 = on, 2 = dimmed (still visible, so treated as on).
            set_display_off(setting.Data[0] == 0);
        }
    }
    0
}

fn set_display_off(off: bool) {
    if DISPLAY_OFF.swap(off, Ordering::Relaxed) == off {
        return; // Windows also reports the current state when we register.
    }
    crate::tv::log(if off { "Display off" } else { "Display on" });
    if let Some(app) = APP.get() {
        let _ = app.emit_to("main", "display", serde_json::json!({ "on": !off }));
    }
    crate::tv::display_changed(!off);
}

/// Asks Windows to keep the display and the system on (`on`), or drops that
/// request, the way video players do; the idle timeout doesn't count down while
/// it's held. The request belongs to the calling thread, so always call this
/// from the same long-lived thread (the session thread). An explicit display
/// off (the launcher's Sleep) still works while it's held.
pub fn set_keep_awake(on: bool) {
    let flags = if on { ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS };
    unsafe { SetThreadExecutionState(flags) };
    crate::tv::log(if on { "Keeping the display on (No sleep when inactive)" } else { "Display may sleep again" });
}

/// Resets Windows' display and sleep idle timers, as real mouse or keyboard input would.
fn reset_idle_timers() {
    unsafe { SetThreadExecutionState(ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED) };
}

/// Turns the display back on. Windows wakes it for real (injected) mouse
/// input; the cursor ends up where it was.
fn wake_display() {
    sim::move_by(1, 0);
    sim::move_by(-1, 0);
    reset_idle_timers();
}

/// "Sleep" from the menu: turns the display off but keeps the PC awake, so the
/// controller can wake it (real sleep would need the controller to wake the
/// PC, which XInput controllers usually can't). The display-off notification
/// then turns the TV off too.
pub fn fake_sleep() {
    thread::spawn(|| {
        // Give the button or key that picked Sleep time to be let go of,
        // or it would wake the display right away.
        thread::sleep(FAKE_SLEEP_DELAY);
        unsafe {
            let _ = PostMessageW(Some(HWND_BROADCAST), WM_SYSCOMMAND, WPARAM(SC_MONITORPOWER as usize), LPARAM(2));
        }
    });
}

/// Per-tick controller bookkeeping, owned by the controller thread.
#[derive(Default)]
pub struct Idle {
    last_reset: Option<Instant>,
    /// The current press woke the display (or came too soon after a wake);
    /// ignore the pad until it is let go.
    waking: bool,
    was_off: bool,
    /// The end of the quiet time after the display turned back on.
    quiet_until: Option<Instant>,
}

impl Idle {
    /// Call every controller tick with whether any button, trigger or stick is in use.
    /// Returns false while the pad must be ignored (the press that woke the screen).
    pub fn on_pad(&mut self, engaged: bool, now: Instant) -> bool {
        // However it woke (controller, keyboard, mouse), give the TV time to come on.
        let off = display_off();
        if self.was_off && !off {
            self.quiet_until = Some(now + WAKE_GRACE);
        }
        self.was_off = off;
        if !engaged {
            self.waking = false;
            return true;
        }
        if off && !self.waking {
            self.waking = true;
            wake_display();
            self.last_reset = Some(now);
        }
        // A press during the quiet time is ignored until it is let go, even
        // if it is still held when the quiet time ends.
        if self.quiet_until.is_some_and(|t| now < t) {
            self.waking = true;
        }
        if self.last_reset.is_none_or(|t| now - t >= RESET_EVERY) {
            self.last_reset = Some(now);
            reset_idle_timers();
        }
        !self.waking
    }
}
