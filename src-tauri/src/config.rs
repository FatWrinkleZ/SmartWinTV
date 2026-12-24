//! Persistent launcher config, stored as JSON in the app config dir
//! (%APPDATA%\com.smartwintv.app\config.json on Windows).

use serde::{Deserialize, Serialize};
use std::{collections::HashSet, fs, path::PathBuf};
use tauri::{AppHandle, Manager};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AppEntry {
    pub name: String,
    /// .exe, .lnk, .url, folder, or a URI such as steam://rungameid/123
    pub path: String,
    /// Optional cover image (absolute path or https URL).
    pub icon: String,
    /// Optional full-screen background shown on the home screen while the app
    /// is focused (absolute path or https URL); falls back to a blurred icon.
    pub hero: String,
    pub category: String,
    /// Optional command-line arguments (only used for .exe targets).
    pub args: String,
    /// Per-app exceptions, applied while this app (or anything it opens) is in front.
    /// Never act as a mouse/keyboard, e.g. for ES-DE or RetroArch.
    pub disable_controller_mouse: bool,
    /// Let the app have the home shortcuts (Guide button, hold Back+Start)
    /// instead of returning to the launcher.
    pub disable_guide_home: bool,
    /// Keep the controller mouse on in this app's windows, fullscreen ones too,
    /// without having to tap Back + Start (e.g. for a fullscreen browser or player).
    pub cursor_always_active: bool,
    /// Don't turn the D-pad into arrow keys in mouse mode, for apps that read
    /// the controller's D-pad themselves (otherwise every press arrives twice).
    pub disable_dpad_arrows: bool,
    /// Keep the display (and so the TV) on while this app is open, even with
    /// no input, e.g. for Spotify, where the screen turning off cuts the sound.
    pub no_sleep_when_inactive: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Exceptions {
    pub no_controller_mouse: bool,
    pub no_guide_home: bool,
    pub always_mouse: bool,
    pub no_dpad_arrows: bool,
    pub keep_awake: bool,
}

impl AppEntry {
    pub fn exceptions(&self) -> Exceptions {
        Exceptions {
            no_controller_mouse: self.disable_controller_mouse,
            no_guide_home: self.disable_guide_home,
            always_mouse: self.cursor_always_active,
            no_dpad_arrows: self.disable_dpad_arrows,
            keep_awake: self.no_sleep_when_inactive,
        }
    }
}

impl Config {
    /// Exceptions for the app entry with this exact path, if it exists.
    pub fn exceptions_for(&self, path: &str) -> Exceptions {
        self.apps.iter().find(|a| a.path == path).map(AppEntry::exceptions).unwrap_or_default()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub show_clock: bool,
    pub fullscreen: bool,
    /// Optional wallpaper image path; empty = animated gradient.
    pub wallpaper: String,
    /// Drive windowed apps with the controller (mouse + on-screen keyboard).
    pub controller_mouse: bool,
    /// Controller cursor sensitivity, 1..=9 (5 = middle).
    pub mouse_speed: u8,
    /// COM port of the ESP32 IR transmitter that turns the TV on and off
    /// (see `tv`), e.g. "COM5"; empty = no TV control.
    pub tv_port: String,
    /// Sounds for navigating the launcher and its Xbox button menu.
    pub ui_sounds: bool,
    /// Text size of the menus and pop-ups: "small" (default), "medium" or
    /// "large". The home screen keeps its size.
    pub text_size: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            show_clock: true,
            fullscreen: true,
            wallpaper: String::new(),
            controller_mouse: true,
            mouse_speed: 5,
            tv_port: String::new(),
            ui_sounds: true,
            text_size: "small".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub apps: Vec<AppEntry>,
    pub categories: Vec<String>,
    pub settings: Settings,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            apps: Vec::new(),
            categories: ["Games", "Media", "Programs", "Other"].map(String::from).to_vec(),
            settings: Settings::default(),
        }
    }
}

/// The app was first called MyCustomTvLauncher (identifier com.mycustomtvlauncher.app).
/// Moves that data folder (config.json, AppIcons, ...) to the current one, once.
pub(crate) fn migrate_legacy_dir(app: &AppHandle) {
    let Ok(dir) = app.path().app_config_dir() else { return };
    let Some(old) = dir.parent().map(|p| p.join("com.mycustomtvlauncher.app")) else { return };
    if dir.exists() || !old.is_dir() {
        return;
    }
    match fs::rename(&old, &dir) {
        Ok(()) => eprintln!("Moved data folder {} -> {}", old.display(), dir.display()),
        Err(e) => eprintln!("Could not move old data folder {}: {e}", old.display()),
    }
}

fn config_path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    Ok(dir.join("config.json"))
}

pub(crate) fn read_config(app: &AppHandle) -> Result<Config, String> {
    let path = config_path(app)?;
    if !path.exists() {
        return Ok(Config::default());
    }
    let text = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    match serde_json::from_str(&text) {
        Ok(cfg) => Ok(cfg),
        Err(e) => {
            // Keep the broken file so nothing is lost, then start fresh.
            let _ = fs::copy(&path, path.with_extension("json.bak"));
            eprintln!("config.json is invalid ({e}); backed up to config.json.bak");
            Ok(Config::default())
        }
    }
}

pub(crate) fn write_config(app: &AppHandle, config: &Config) -> Result<(), String> {
    let path = config_path(app)?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(config).map_err(|e| e.to_string())?;
    // Write to a temp file then rename, so a crash never leaves a half-written config.
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_config(app: AppHandle) -> Result<Config, String> {
    read_config(&app)
}

#[tauri::command]
pub fn save_config(app: AppHandle, config: Config) -> Result<(), String> {
    write_config(&app, &config)?;
    // Exceptions edited while the app is open take effect right away.
    crate::desktop::session::refresh_exceptions(&config);
    Ok(())
}

/// Menu → Reload: re-reads config.json (e.g. after editing it by hand) and
/// applies the settings the backend keeps. Unlike startup, a file with a
/// mistake is an error rather than a fresh default config, so a typo can't
/// lead to the file being overwritten on the next save.
#[tauri::command]
pub fn reload_config(app: AppHandle) -> Result<Config, String> {
    let path = config_path(&app)?;
    let config: Config = if path.exists() {
        let text = fs::read_to_string(&path).map_err(|e| format!("Can't read config.json: {e}"))?;
        serde_json::from_str(&text).map_err(|e| format!("config.json has a mistake: {e}"))?
    } else {
        Config::default()
    };
    crate::desktop::session::refresh_exceptions(&config);
    crate::desktop::set_controller_mouse(config.settings.controller_mouse);
    crate::desktop::set_mouse_speed(config.settings.mouse_speed);
    crate::tv::use_port(&config.settings.tv_port);
    Ok(config)
}

/// Merges apps from the original Python TvLauncher
/// (%APPDATA%\TVLauncher\launcher_apps.json) into this launcher's config.
/// Returns the updated config and how many apps were added.
#[tauri::command]
pub fn import_tvlauncher_config(app: AppHandle) -> Result<(Config, usize), String> {
    let appdata = std::env::var("APPDATA").map_err(|_| "APPDATA is not set".to_string())?;
    let old_path = PathBuf::from(appdata).join("TVLauncher").join("launcher_apps.json");
    let text = fs::read_to_string(&old_path)
        .map_err(|_| format!("No TvLauncher config found at {}", old_path.display()))?;
    let old: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;

    let mut config = read_config(&app)?;
    let mut existing: HashSet<String> = config.apps.iter().map(|a| a.name.to_lowercase()).collect();
    let mut added = 0;

    for item in old.get("apps").and_then(|v| v.as_array()).into_iter().flatten() {
        let field = |k: &str| item.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        let (name, path) = (field("name"), field("path"));
        if name.is_empty() || path.is_empty() || !existing.insert(name.to_lowercase()) {
            continue;
        }
        // TvLauncher used the exe itself as "icon" when it had no cover art.
        let icon = field("icon");
        let icon = if icon == path || icon.to_lowercase().ends_with(".exe") { String::new() } else { icon };
        let category = Some(field("category")).filter(|c| !c.is_empty()).unwrap_or_else(|| "Other".into());
        if !config.categories.contains(&category) {
            config.categories.push(category.clone());
        }
        config.apps.push(AppEntry { name, path, icon, category, args: field("args"), ..Default::default() });
        added += 1;
    }

    write_config(&app, &config)?;
    Ok((config, added))
}
