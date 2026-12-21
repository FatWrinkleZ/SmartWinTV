//! Folder listing for the in-launcher file browser: picking cover images, and
//! picking a program to add as an app.

use serde::Serialize;
use std::{fs, path::PathBuf};
use tauri::{AppHandle, Manager};

/// Folders inside the launcher's data folder (%LAUNCHER%) that the image
/// pickers open in: (kind, folder name).
const MEDIA_DIRS: &[(&str, &str)] = &[("icons", "AppIcons"), ("heroes", "HeroImages")];

/// Creates every media folder that's missing. Called once at startup.
pub fn ensure_media_dirs(app: &AppHandle) {
    for (kind, _) in MEDIA_DIRS {
        if let Err(e) = media_dir(app.clone(), kind.to_string()) {
            eprintln!("{e}");
        }
    }
}

/// The folder for `kind` ("icons" or "heroes"), created if it doesn't exist.
#[tauri::command]
pub fn media_dir(app: AppHandle, kind: String) -> Result<String, String> {
    let name = MEDIA_DIRS
        .iter()
        .find(|(k, _)| *k == kind)
        .map(|(_, name)| *name)
        .ok_or_else(|| format!("Unknown media folder: {kind}"))?;
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?.join(name);
    fs::create_dir_all(&dir).map_err(|e| format!("Can't create {}: {e}", dir.display()))?;
    Ok(dir.to_string_lossy().into_owned())
}

const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "webp", "gif", "bmp", "avif", "ico", "svg"];
/// What the launcher can start: programs, shortcuts and scripts.
const APP_EXTS: &[&str] = &["exe", "lnk", "url", "bat", "cmd"];

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    /// The folder listed; empty for the top level ("This PC").
    pub path: String,
    /// Folder that Back goes to; None at the top level.
    pub parent: Option<String>,
    /// Folders first, then matching files, each sorted by name.
    pub entries: Vec<Entry>,
}

/// Places shown at the top level: common user folders, then every drive.
fn top_level() -> Vec<Entry> {
    let mut entries = Vec::new();
    if let Ok(home) = std::env::var("USERPROFILE") {
        for name in ["Pictures", "Desktop", "Downloads", "Documents"] {
            let p = PathBuf::from(&home).join(name);
            if p.is_dir() {
                entries.push(Entry { name: name.into(), path: p.to_string_lossy().into_owned(), is_dir: true });
            }
        }
    }
    for letter in b'A'..=b'Z' {
        let root = format!("{}:\\", letter as char);
        if PathBuf::from(&root).is_dir() {
            entries.push(Entry { name: format!("Drive {}:", letter as char), path: root, is_dir: true });
        }
    }
    entries
}

/// Lists `path` (the top level when empty): folders, plus the files of `kind`,
/// "apps" or (by default) images.
#[tauri::command]
pub async fn list_dir(path: String, kind: Option<String>) -> Result<Listing, String> {
    let exts = if kind.as_deref() == Some("apps") { APP_EXTS } else { IMAGE_EXTS };
    if path.is_empty() {
        return Ok(Listing { path, parent: None, entries: top_level() });
    }
    let dir = PathBuf::from(&path);
    let read = fs::read_dir(&dir).map_err(|e| format!("Can't open {path}: {e}"))?;

    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for entry in read.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name.starts_with('$') {
            continue;
        }
        let p = entry.path();
        let is_dir = p.is_dir();
        if !is_dir {
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            if !exts.contains(&ext.as_str()) {
                continue;
            }
        }
        let e = Entry { name, path: p.to_string_lossy().into_owned(), is_dir };
        if is_dir { dirs.push(e) } else { files.push(e) }
    }
    dirs.sort_by_key(|e| e.name.to_lowercase());
    files.sort_by_key(|e| e.name.to_lowercase());
    dirs.extend(files);

    // A drive root's parent is the top level.
    let parent = Some(dir.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default());
    Ok(Listing { path: dir.to_string_lossy().into_owned(), parent, entries: dirs })
}
