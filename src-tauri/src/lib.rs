mod config;
#[cfg_attr(not(windows), path = "desktop_stub.rs")]
mod desktop;
mod launcher;
mod paths;
mod scanner;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let enabled = config::read_config(app.handle())
                .map(|c| c.settings.controller_mouse)
                .unwrap_or(true);
            desktop::start(app.handle().clone(), enabled);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            config::get_config,
            config::save_config,
            config::import_tvlauncher_config,
            scanner::scan_programs,
            launcher::launch_app,
            launcher::power_action,
            paths::get_path_vars,
            desktop::set_controller_mouse,
            desktop::osk_type,
            desktop::osk_key,
            desktop::session::get_session,
            desktop::session::session_focus,
            desktop::session::session_close,
            desktop::session::session_forget,
        ])
        .run(tauri::generate_context!())
        .expect("error while running MyCustomTvLauncher");
}
