//! Updates from GitHub Releases, through tauri-plugin-updater.
//!
//! A background thread checks the `latest.json` of the newest release (see
//! `plugins.updater` in tauri.conf.json) shortly after startup and then twice a
//! day, since the launcher runs for weeks on a PC that never sleeps. A newer
//! version is announced to the page with an "update" event; it shows a toast
//! and an "Update to …" item in the menu. Nothing is installed until that item
//! is chosen. The installer's signature is checked against the public key in
//! tauri.conf.json before it runs; on Windows the launcher then exits, and the
//! installer replaces it and starts the new version.

use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use tauri_plugin_updater::{Update, UpdaterExt};

/// Give the network a moment after boot before the first check.
const FIRST_CHECK: Duration = Duration::from_secs(30);
const CHECK_EVERY: Duration = Duration::from_secs(12 * 60 * 60);

#[derive(Clone, Serialize)]
pub struct UpdateInfo {
    version: String,
    notes: Option<String>,
}

/// The newest release found, if newer than this one. A static rather than
/// Tauri-managed state: the page can call `get_update` while the windows are
/// still being created, before `setup` (and so `init`) has run.
static PENDING: Mutex<Option<Update>> = Mutex::new(None);

static INSTALLING: AtomicBool = AtomicBool::new(false);

pub fn init(app: &AppHandle) {
    let app = app.clone();
    thread::Builder::new()
        .name("updater".into())
        .spawn(move || {
            thread::sleep(FIRST_CHECK);
            loop {
                if let Err(e) = tauri::async_runtime::block_on(check(&app, true)) {
                    eprintln!("Update check failed: {e}");
                }
                thread::sleep(CHECK_EVERY);
            }
        })
        .expect("failed to start updater thread");
}

/// Looks for a newer release and remembers it. With `announce`, a version not
/// seen before is also sent to the page as an "update" event.
async fn check(app: &AppHandle, announce: bool) -> Result<Option<UpdateInfo>, String> {
    let update = app.updater().map_err(|e| e.to_string())?.check().await.map_err(|e| e.to_string())?;
    let Some(update) = update else { return Ok(None) };
    let found = info(&update);
    let mut slot = PENDING.lock().unwrap();
    // Announce each new version once, not on every check.
    let new = slot.as_ref().is_none_or(|u| u.version != update.version);
    if announce && new {
        let _ = app.emit_to("main", "update", found.clone());
    }
    *slot = Some(update);
    Ok(Some(found))
}

/// "Check for updates" in the menu: checks now; the newer release, if any.
#[tauri::command]
pub async fn check_update(app: AppHandle) -> Result<Option<UpdateInfo>, String> {
    check(&app, false).await.map_err(|e| format!("Couldn't check for updates: {e}"))
}

fn info(update: &Update) -> UpdateInfo {
    UpdateInfo { version: update.version.clone(), notes: update.body.clone() }
}

/// The update found so far, if any (for a page that loaded after the event).
#[tauri::command]
pub fn get_update() -> Option<UpdateInfo> {
    PENDING.lock().unwrap().as_ref().map(info)
}

/// Downloads and installs the pending update. Sends "update-progress" events
/// with the percentage downloaded; on Windows the launcher exits when the
/// installer starts, so this only returns on failure.
#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    let update = PENDING.lock().unwrap().clone().ok_or("There is no update to install")?;
    if INSTALLING.swap(true, Ordering::SeqCst) {
        return Err("The update is already downloading".into());
    }
    let mut done = 0u64;
    let mut shown = 0u64;
    let progress = app.clone();
    let result = update
        .download_and_install(
            move |chunk, total| {
                done += chunk as u64;
                let Some(total) = total.filter(|t| *t > 0) else { return };
                let percent = done * 100 / total;
                // An event per 10%, not per chunk.
                if percent / 10 != shown / 10 {
                    shown = percent;
                    let _ = progress.emit_to("main", "update-progress", percent);
                }
            },
            || {},
        )
        .await;
    INSTALLING.store(false, Ordering::SeqCst);
    result.map_err(|e| e.to_string())
}
