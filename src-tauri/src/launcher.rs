//! Starting apps and system power actions.

use std::{path::Path, process::Command};
use tauri::AppHandle;
use tauri_plugin_opener::OpenerExt;

use crate::desktop::session;

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Launches an app, unless one launched earlier still has its window open:
/// launching that same app again just switches to it, anything else is refused.
#[tauri::command]
pub fn launch_app(app: AppHandle, name: String, path: String, args: String) -> Result<(), String> {
    if let Some(running) = session::current() {
        if running.path == path {
            session::focus();
            return Ok(());
        }
        return Err(format!("{} is still open. Close it first, or switch to it from the menu.", running.name));
    }

    // Config paths may use %APPDATA%, %LAUNCHER% etc. Keep `path` as written for
    // session matching; launch the expanded one.
    let vars = crate::paths::vars(&app);
    let expanded = crate::paths::expand(&path, &vars);
    let args = crate::paths::expand(&args, &vars);
    let target = Path::new(&expanded);
    let ext = target.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    // Programs: .exe on Windows; on Linux any file marked executable
    // (binaries, scripts, AppImages), which are started the same way.
    #[cfg(windows)]
    let is_exe = ext == "exe";
    #[cfg(not(windows))]
    let is_exe = ext != "desktop" && is_executable(target);

    if !cfg!(windows) && ext == "desktop" {
        #[cfg(not(windows))]
        launch_desktop_entry(target)?;
    } else if is_exe {
        let mut cmd = Command::new(target);
        cmd.args(split_args(&args));
        if let Some(dir) = target.parent() {
            cmd.current_dir(dir);
        }
        cmd.spawn().map_err(|e| format!("Could not start {path}: {e}"))?;
    } else if expanded.contains("://") {
        // steam://, com.epicgames.launcher://, https:// ...
        app.opener().open_url(&expanded, None::<&str>).map_err(|e| e.to_string())?;
    } else {
        // .lnk, .url, folders, documents: let the shell decide.
        app.opener().open_path(&expanded, None::<&str>).map_err(|e| e.to_string())?;
    }
    let exceptions = crate::config::read_config(&app)
        .map(|c| c.exceptions_for(&path))
        .unwrap_or_default();
    session::begin(&app, name, path, exceptions);
    Ok(())
}

#[cfg(not(windows))]
fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Starts a Linux `.desktop` entry the way the desktop environment would:
/// `gio launch` takes the file itself; `gtk-launch` (older systems) takes its
/// name and finds it in the usual applications folders.
#[cfg(not(windows))]
fn launch_desktop_entry(file: &Path) -> Result<(), String> {
    if Command::new("gio").arg("launch").arg(file).spawn().is_ok() {
        return Ok(());
    }
    let id = file.file_name().unwrap_or_default();
    Command::new("gtk-launch")
        .arg(id)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not start {}: neither gio nor gtk-launch is available ({e})", file.display()))
}

#[tauri::command]
pub fn power_action(app: AppHandle, action: String) -> Result<(), String> {
    if action == "quit" {
        app.exit(0);
        return Ok(());
    }
    if action == "sleep" {
        // Fake sleep: screen and TV off, PC awake so any controller button wakes it.
        crate::tv::off();
        crate::desktop::fake_sleep();
        return Ok(());
    }
    #[cfg(windows)]
    {
        let (exe, args): (&str, &[&str]) = match action.as_str() {
            "shutdown" => ("shutdown", &["/s", "/t", "0"]),
            "restart" => ("shutdown", &["/r", "/t", "0"]),
            other => return Err(format!("Unknown power action: {other}")),
        };
        Command::new(exe)
            .args(args)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(not(windows))]
    Err(format!("Power action '{action}' is only implemented on Windows"))
}

/// Splits a command line into arguments, honouring double quotes.
fn split_args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let (mut in_quotes, mut has_token) = (false, false);
    for c in s.chars() {
        match c {
            '"' => {
                in_quotes = !in_quotes;
                has_token = true;
            }
            c if c.is_whitespace() && !in_quotes => {
                if has_token {
                    out.push(std::mem::take(&mut cur));
                    has_token = false;
                }
            }
            c => {
                cur.push(c);
                has_token = true;
            }
        }
    }
    if has_token {
        out.push(cur);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::split_args;

    #[test]
    fn splits_plain_and_quoted_args() {
        assert_eq!(split_args(""), Vec::<String>::new());
        assert_eq!(split_args("  -a   -b "), vec!["-a", "-b"]);
        assert_eq!(
            split_args(r#"--app="https://x.com" "C:\My Dir\f.txt" """#),
            vec!["--app=https://x.com", r"C:\My Dir\f.txt", ""]
        );
    }
}
