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
/// What the launcher can start: programs, shortcuts and scripts. On Linux,
/// any file marked executable counts too (programs there have no extension).
#[cfg(windows)]
const APP_EXTS: &[&str] = &["exe", "lnk", "url", "bat", "cmd"];
#[cfg(not(windows))]
const APP_EXTS: &[&str] = &["desktop", "sh", "appimage"];

#[cfg(not(windows))]
fn is_executable(p: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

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

fn dir_entry(name: impl Into<String>, path: &std::path::Path) -> Entry {
    Entry { name: name.into(), path: path.to_string_lossy().into_owned(), is_dir: true }
}

/// The common user folders inside `home` that exist.
fn user_folders(home: &str) -> Vec<Entry> {
    ["Pictures", "Desktop", "Downloads", "Documents"]
        .iter()
        .map(|name| (name, PathBuf::from(home).join(name)))
        .filter(|(_, p)| p.is_dir())
        .map(|(name, p)| dir_entry(*name, &p))
        .collect()
}

/// Places shown at the top level: common user folders, then every drive.
#[cfg(windows)]
fn top_level() -> Vec<Entry> {
    let mut entries = std::env::var("USERPROFILE").map(|home| user_folders(&home)).unwrap_or_default();
    for letter in b'A'..=b'Z' {
        let root = format!("{}:\\", letter as char);
        if PathBuf::from(&root).is_dir() {
            entries.push(Entry { name: format!("Drive {}:", letter as char), path: root, is_dir: true });
        }
    }
    entries
}

/// Places shown at the top level: home and its common folders, the whole
/// file system, then mounted drives (USB sticks, other disks).
#[cfg(not(windows))]
fn top_level() -> Vec<Entry> {
    let mut entries = Vec::new();
    if let Ok(home) = std::env::var("HOME") {
        entries.push(dir_entry("Home", std::path::Path::new(&home)));
        entries.extend(user_folders(&home));
    }
    entries.push(dir_entry("File system", std::path::Path::new("/")));
    let user = std::env::var("USER").unwrap_or_default();
    for base in [format!("/media/{user}"), format!("/run/media/{user}"), "/mnt".into()] {
        let Ok(read) = fs::read_dir(&base) else { continue };
        let mut mounts: Vec<_> = read.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.is_dir()).collect();
        mounts.sort();
        for p in mounts {
            let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
            entries.push(dir_entry(format!("Drive {name}"), &p));
        }
    }
    entries
}

/// Lists `path` (the top level when empty): folders, plus the files of `kind`,
/// "apps" or (by default) images.
#[tauri::command]
pub async fn list_dir(path: String, kind: Option<String>) -> Result<Listing, String> {
    let apps = kind.as_deref() == Some("apps");
    let exts = if apps { APP_EXTS } else { IMAGE_EXTS };
    if path.is_empty() {
        return Ok(Listing { path, parent: None, entries: top_level() });
    }
    let dir = PathBuf::from(&path);
    let read = fs::read_dir(&dir).map_err(|e| format!("Can't open {path}: {e}"))?;

    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for entry in read.filter_map(Result::ok) {
        #[allow(unused_mut)] // only Linux renames entries
        let mut name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name.starts_with('$') {
            continue;
        }
        let p = entry.path();
        let is_dir = p.is_dir();
        if !is_dir {
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            #[cfg(not(windows))]
            let listed = exts.contains(&ext.as_str()) || (apps && is_executable(&p));
            #[cfg(windows)]
            let listed = exts.contains(&ext.as_str());
            if !listed {
                continue;
            }
            // A .desktop file is shown (and added) under its app's name, e.g.
            // "Firefox" rather than "org.mozilla.firefox.desktop".
            #[cfg(not(windows))]
            if apps && ext == "desktop" {
                if let Some(app_name) = fs::read_to_string(&p).ok().and_then(|t| crate::scanner::desktop_entry_name(&t)) {
                    name = app_name;
                }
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
