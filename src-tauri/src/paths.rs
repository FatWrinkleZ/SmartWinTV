//! `%VAR%` expansion for paths in config.json, e.g.
//! `%APPDATA%\com.mycustomtvlauncher.app\AppIcons\Plex.png` or the shorter
//! `%LAUNCHER%\AppIcons\Plex.png` (%LAUNCHER% = this launcher's data folder).

use std::collections::HashMap;
use tauri::{AppHandle, Manager};

/// All environment variables (upper-cased, as Windows treats them
/// case-insensitively) plus LAUNCHER.
pub fn vars(app: &AppHandle) -> HashMap<String, String> {
    let mut vars: HashMap<String, String> = std::env::vars().map(|(k, v)| (k.to_uppercase(), v)).collect();
    if let Ok(dir) = app.path().app_config_dir() {
        vars.insert("LAUNCHER".into(), dir.to_string_lossy().into_owned());
    }
    vars
}

/// Replaces `%NAME%` with its value; unknown names are left as they are.
pub fn expand(s: &str, vars: &HashMap<String, String>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 => match vars.get(&after[..end].to_uppercase()) {
                Some(value) => {
                    out.push_str(value);
                    rest = &after[end + 1..];
                }
                None => {
                    out.push('%');
                    rest = after;
                }
            },
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[tauri::command]
pub fn get_path_vars(app: AppHandle) -> HashMap<String, String> {
    vars(&app)
}

#[cfg(test)]
mod tests {
    use super::expand;
    use std::collections::HashMap;

    #[test]
    fn expands_known_vars_only() {
        let vars = HashMap::from([("APPDATA".to_string(), r"C:\Users\me\AppData\Roaming".to_string())]);
        assert_eq!(expand(r"%AppData%\x\y.png", &vars), r"C:\Users\me\AppData\Roaming\x\y.png");
        assert_eq!(expand("100% %NOPE% done%", &vars), "100% %NOPE% done%");
        assert_eq!(expand("plain", &vars), "plain");
    }
}
