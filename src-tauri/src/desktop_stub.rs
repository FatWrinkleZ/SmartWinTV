//! Controller mouse / on-screen keyboard are Windows-only for now.

pub fn start(_app: tauri::AppHandle, _enabled: bool, _speed: u8) {}

pub fn fake_sleep() {}

#[tauri::command]
pub fn set_controller_mouse(_enabled: bool) {}

#[tauri::command]
pub fn set_mouse_speed(_level: u8) {}

#[tauri::command]
pub fn show_desktop(app: tauri::AppHandle) -> Result<(), String> {
    use tauri::Manager;
    app.get_webview_window("main").ok_or("No launcher window")?.minimize().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn osk_type(_text: String) {}

#[tauri::command]
pub fn osk_key(_key: String) -> Result<(), String> {
    Err("The on-screen keyboard is only implemented on Windows".into())
}

pub mod session {
    #[derive(Debug, Clone, serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct SessionInfo {
        pub name: String,
        pub path: String,
        pub running: bool,
    }

    pub fn current() -> Option<SessionInfo> {
        None
    }
    pub fn begin(_app: &tauri::AppHandle, _name: String, _path: String, _exceptions: crate::config::Exceptions) {}
    pub fn refresh_exceptions(_config: &crate::config::Config) {}
    pub fn focus() -> bool {
        false
    }

    #[tauri::command]
    pub fn get_session() -> Option<SessionInfo> {
        None
    }
    #[tauri::command]
    pub fn session_focus() -> Result<(), String> {
        Err("Not supported on this platform".into())
    }
    #[tauri::command]
    pub fn session_close() -> Result<(), String> {
        Err("Not supported on this platform".into())
    }
    #[tauri::command]
    pub fn session_forget(_app: tauri::AppHandle) {}
}
