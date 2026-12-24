//! Tracks the window of the app the launcher started, so the launcher can
//! refuse a second launch and come back to the front when that window closes.
//!
//! Tracking the *window* rather than the process is deliberate: shortcuts,
//! Steam URLs and single-instance apps often hand off to another process, so
//! the process we spawn is frequently gone long before the app is.

use super::win;
use crate::config::{Config, Exceptions};
use serde::Serialize;
use std::collections::HashSet;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

const POLL: Duration = Duration::from_millis(250);
const POLL_IDLE: Duration = Duration::from_secs(2);
/// How long a launch may take to show a window before we give up tracking it.
const WAIT_FOR_WINDOW: Duration = Duration::from_secs(45);
/// After the tracked window closes, how long to wait for a follow-up window
/// (e.g. a game opening after its launcher/splash) before returning home.
const CLOSE_GRACE: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub name: String,
    pub path: String,
    /// False while we are still waiting for the app's window to appear.
    pub running: bool,
}

#[derive(Clone, Copy)]
enum Phase {
    Waiting { since: Instant },
    Tracking(isize),
    Closing { since: Instant },
}

struct Session {
    info: SessionInfo,
    phase: Phase,
    /// Windows that were already open when the app was launched.
    before: HashSet<isize>,
    exceptions: Exceptions,
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);

fn lock() -> std::sync::MutexGuard<'static, Option<Session>> {
    SESSION.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn current() -> Option<SessionInfo> {
    lock().as_ref().map(|s| s.info.clone())
}

fn tracked_window() -> Option<isize> {
    match lock().as_ref()?.phase {
        Phase::Tracking(h) => Some(h),
        _ => None,
    }
}

fn notify(app: &AppHandle) {
    let _ = app.emit_to("main", "session", current());
}

pub fn begin(app: &AppHandle, name: String, path: String, exceptions: Exceptions) {
    *lock() = Some(Session {
        info: SessionInfo { name, path, running: false },
        phase: Phase::Waiting { since: Instant::now() },
        before: win::visible_windows(),
        exceptions,
    });
    notify(app);
}

/// The launched app's name and exceptions while it is open.
pub fn exceptions() -> Option<(String, Exceptions)> {
    lock().as_ref().map(|s| (s.info.name.clone(), s.exceptions))
}

/// Re-reads the running app's exceptions after the config was edited.
pub fn refresh_exceptions(config: &Config) {
    if let Some(s) = lock().as_mut() {
        s.exceptions = config.exceptions_for(&s.info.path);
    }
}

/// Asks the tracked app's window to close. Returns false if there is no window yet.
pub fn close() -> bool {
    tracked_window().map(win::close_window).is_some()
}

/// Brings the tracked app back to the front. Returns false if there is no window yet.
pub fn focus() -> bool {
    tracked_window().map(win::bring_to_front).is_some()
}

enum Change {
    Updated,
    Ended { go_home: bool },
}

fn step() -> Option<Change> {
    let mut guard = lock();
    let session = guard.as_mut()?;
    let now = Instant::now();
    // A foreground app window that isn't ours; `only_new` skips windows that
    // were already open at launch time.
    let candidate = |only_new: bool| {
        win::foreground()
            .filter(|f| !f.ours && !f.shell && !(only_new && session.before.contains(&f.hwnd)))
            .map(|f| f.hwnd)
    };

    match session.phase {
        Phase::Waiting { since } => {
            // The launcher was in front when we launched, so the next app window to
            // come forward is the launched app (even if it was already running).
            if let Some(h) = candidate(false) {
                session.phase = Phase::Tracking(h);
                session.info.running = true;
                return Some(Change::Updated);
            }
            if now - since > WAIT_FOR_WINDOW {
                *guard = None;
                return Some(Change::Ended { go_home: false });
            }
        }
        Phase::Tracking(h) => {
            if !win::window_alive(h) {
                session.phase = Phase::Closing { since: now };
            }
        }
        Phase::Closing { since } => {
            if let Some(h) = candidate(true) {
                session.phase = Phase::Tracking(h);
            } else if now - since > CLOSE_GRACE {
                *guard = None;
                return Some(Change::Ended { go_home: true });
            }
        }
    }
    None
}

pub fn watch(app: AppHandle) {
    thread::Builder::new()
        .name("session".into())
        .spawn(move || {
            let mut keep_awake = false;
            loop {
                thread::sleep(if super::idle::display_off() { POLL_IDLE } else { POLL });
                // "No sleep when inactive": held while that app is open, in front or
                // not (e.g. Spotify playing behind the launcher).
                let want = exceptions().is_some_and(|(_, e)| e.keep_awake);
                if want != keep_awake {
                    keep_awake = want;
                    super::idle::set_keep_awake(want);
                }
                match step() {
                    Some(Change::Updated) => notify(&app),
                    Some(Change::Ended { go_home }) => {
                        if go_home {
                            if let Some(w) = app.get_webview_window("main") {
                                let _ = w.unminimize();
                                let _ = w.show();
                                let _ = w.set_focus();
                            }
                        }
                        notify(&app);
                    }
                    None => {}
                }
            }
        })
        .expect("failed to start session thread");
}

#[tauri::command]
pub fn get_session() -> Option<SessionInfo> {
    current()
}

#[tauri::command]
pub fn session_focus() -> Result<(), String> {
    if focus() {
        Ok(())
    } else {
        Err("The app hasn't opened a window yet".into())
    }
}

#[tauri::command]
pub fn session_close() -> Result<(), String> {
    let h = tracked_window().ok_or("The app hasn't opened a window yet")?;
    win::close_window(h);
    Ok(())
}

/// Stops tracking (e.g. if detection got confused), allowing other launches.
#[tauri::command]
pub fn session_forget(app: AppHandle) {
    *lock() = None;
    notify(&app);
}
