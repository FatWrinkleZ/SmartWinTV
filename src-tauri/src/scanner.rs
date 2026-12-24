//! Finds installed programs: the Start Menu shortcuts on Windows, the
//! `.desktop` entries (the Linux equivalent) everywhere else.

use serde::Serialize;
use std::{collections::HashSet, path::PathBuf};
use walkdir::WalkDir;

#[derive(Debug, Serialize)]
pub struct ScannedApp {
    pub name: String,
    pub path: String,
}

/// Shortcuts whose name contains any of these are almost never what you want on a TV.
const SKIP_WORDS: &[&str] = &[
    "uninstall", "readme", "read me", "help", "documentation", "manual", "license",
    "release notes", "changelog", "website", "web site", "setup", "installer",
    "updater", "update", "repair", "debug", "safe mode", "support", "faq",
];

#[cfg(windows)]
fn start_menu_dirs() -> Vec<PathBuf> {
    ["ProgramData", "APPDATA"]
        .iter()
        .filter_map(|var| std::env::var(var).ok())
        .map(|base| PathBuf::from(base).join(r"Microsoft\Windows\Start Menu\Programs"))
        .filter(|p| p.is_dir())
        .collect()
}

#[cfg(windows)]
#[tauri::command]
pub async fn scan_programs() -> Vec<ScannedApp> {
    let mut seen = HashSet::new();
    let mut apps: Vec<ScannedApp> = start_menu_dirs()
        .into_iter()
        .flat_map(|dir| WalkDir::new(dir).max_depth(4).into_iter().filter_map(Result::ok))
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| {
            let path = e.path();
            let ext = path.extension()?.to_str()?.to_ascii_lowercase();
            if ext != "lnk" && ext != "url" {
                return None;
            }
            let name = path.file_stem()?.to_str()?.trim().to_string();
            let lower = name.to_lowercase();
            if SKIP_WORDS.iter().any(|w| lower.contains(w)) || !seen.insert(lower) {
                return None;
            }
            Some(ScannedApp { name, path: path.to_string_lossy().into_owned() })
        })
        .collect();
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps
}

/// Folders with `.desktop` entries, most specific first (a user's own entry
/// overrides the system one with the same file name): the XDG data dirs plus
/// the Flatpak and Snap export folders, in case XDG_DATA_DIRS lacks them.
#[cfg(not(windows))]
fn desktop_entry_dirs() -> Vec<PathBuf> {
    let home = std::env::var("HOME").unwrap_or_default();
    let data_home = std::env::var("XDG_DATA_HOME")
        .ok()
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| format!("{home}/.local/share"));
    let data_dirs = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let mut dirs: Vec<PathBuf> = std::iter::once(data_home.as_str())
        .chain(data_dirs.split(':'))
        .map(|d| PathBuf::from(d).join("applications"))
        .collect();
    for extra in [
        format!("{home}/.local/share/flatpak/exports/share/applications"),
        "/var/lib/flatpak/exports/share/applications".into(),
        "/var/lib/snapd/desktop/applications".into(),
    ] {
        let extra = PathBuf::from(extra);
        if !dirs.contains(&extra) {
            dirs.push(extra);
        }
    }
    dirs.retain(|d| d.is_dir());
    dirs
}

#[cfg(not(windows))]
#[tauri::command]
pub async fn scan_programs() -> Vec<ScannedApp> {
    let mut ids = HashSet::new(); // desktop file names: the first one found wins
    let mut names = HashSet::new();
    let mut apps = Vec::new();
    for dir in desktop_entry_dirs() {
        for e in WalkDir::new(dir).max_depth(3).into_iter().filter_map(Result::ok) {
            let path = e.path();
            if !e.file_type().is_file() || path.extension().and_then(|x| x.to_str()) != Some("desktop") {
                continue;
            }
            let id = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if !ids.insert(id) {
                continue;
            }
            let Some(name) = std::fs::read_to_string(path).ok().and_then(|text| desktop_entry_name(&text)) else {
                continue;
            };
            let lower = name.to_lowercase();
            if SKIP_WORDS.iter().any(|w| lower.contains(w)) || !names.insert(lower) {
                continue;
            }
            apps.push(ScannedApp { name, path: path.to_string_lossy().into_owned() });
        }
    }
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps
}

/// The name of a `.desktop` entry worth showing on a TV: a visible graphical
/// application. None for hidden entries (NoDisplay / Hidden), terminal apps,
/// and links or folders rather than applications. (Only Linux uses it; it's
/// built everywhere so its tests run on Windows too.)
#[cfg_attr(windows, allow(dead_code))]
pub fn desktop_entry_name(text: &str) -> Option<String> {
    let mut in_entry = false;
    let (mut name, mut is_app) = (None, false);
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            // Only the main group counts; "[Desktop Action ...]" groups have their own Name.
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        match (key.trim(), value.trim()) {
            ("Name", v) if !v.is_empty() => name = Some(v.to_string()),
            ("Type", v) => is_app = v == "Application",
            ("NoDisplay" | "Hidden" | "Terminal", "true") => return None,
            _ => {}
        }
    }
    name.filter(|_| is_app)
}

#[cfg(test)]
mod tests {
    use super::desktop_entry_name;

    #[test]
    fn reads_visible_apps_only() {
        let firefox = "[Desktop Entry]\nName=Firefox\nName[de]=Firefox-Browser\nType=Application\nExec=firefox %u\n\n[Desktop Action new-window]\nName=New Window\n";
        assert_eq!(desktop_entry_name(firefox).as_deref(), Some("Firefox"));
        assert_eq!(desktop_entry_name("[Desktop Entry]\nName=Helper\nType=Application\nNoDisplay=true\n"), None);
        assert_eq!(desktop_entry_name("[Desktop Entry]\nName=htop\nType=Application\nTerminal=true\n"), None);
        assert_eq!(desktop_entry_name("[Desktop Entry]\nName=Docs\nType=Link\nURL=https://x\n"), None);
    }
}
