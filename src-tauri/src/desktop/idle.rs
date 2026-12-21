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
//!   doesn't also launch or click something.

use super::sim;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Power::{
    PowerSettingRegisterNotification, SetThreadExecutionState, DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS,
    ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, POWERBROADCAST_SETTING,
};
use windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
use windows::Win32::UI::WindowsAndMessaging::{DEVICE_NOTIFY_CALLBACK, PBT_POWERSETTINGCHANGE};

/// How often held input resets Windows' idle timers (they count in seconds).
const RESET_EVERY: Duration = Duration::from_secs(1);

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
    if let Some(app) = APP.get() {
        let _ = app.emit_to("main", "display", serde_json::json!({ "on": !off }));
    }
    // TV hook: turn the TV off here when `off`, and on again otherwise
    // (Samsung network API, Wake-on-LAN or the ESP32 CEC bridge).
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

/// Per-tick controller bookkeeping, owned by the controller thread.
#[derive(Default)]
pub struct Idle {
    last_reset: Option<Instant>,
    /// The current press woke the display; ignore the pad until it is let go.
    waking: bool,
}

impl Idle {
    /// Call every controller tick with whether any button, trigger or stick is in use.
    /// Returns false while the pad must be ignored (the press that woke the screen).
    pub fn on_pad(&mut self, engaged: bool, now: Instant) -> bool {
        if !engaged {
            self.waking = false;
            return true;
        }
        if display_off() && !self.waking {
            self.waking = true;
            wake_display();
            self.last_reset = Some(now);
        }
        if self.last_reset.is_none_or(|t| now - t >= RESET_EVERY) {
            self.last_reset = Some(now);
            reset_idle_timers();
        }
        !self.waking
    }
}
