//! Finds installed programs by walking the Start Menu shortcuts.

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

fn start_menu_dirs() -> Vec<PathBuf> {
    ["ProgramData", "APPDATA"]
        .iter()
        .filter_map(|var| std::env::var(var).ok())
        .map(|base| PathBuf::from(base).join(r"Microsoft\Windows\Start Menu\Programs"))
        .filter(|p| p.is_dir())
        .collect()
}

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
