mod config;
#[cfg_attr(not(windows), path = "desktop_stub.rs")]
mod desktop;
mod files;
mod firmware;
mod launcher;
mod paths;
mod scanner;
mod tv;
mod updater;
mod volume;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            config::migrate_legacy_dir(app.handle());
            files::ensure_media_dirs(app.handle());
            tv::init(app.handle());
            updater::init(app.handle());
            let (enabled, speed) = config::read_config(app.handle())
                .map(|c| (c.settings.controller_mouse, c.settings.mouse_speed))
                .unwrap_or((true, 5));
            desktop::start(app.handle().clone(), enabled, speed);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            config::get_config,
            config::save_config,
            config::reload_config,
            config::import_tvlauncher_config,
            files::list_dir,
            files::media_dir,
            scanner::scan_programs,
            launcher::launch_app,
            launcher::power_action,
            paths::get_path_vars,
            tv::list_com_ports,
            tv::set_tv_port,
            tv::tv_status,
            tv::set_tv_brand,
            firmware::check_firmware,
            firmware::install_firmware,
            volume::get_volume,
            volume::set_volume,
            updater::get_update,
            updater::check_update,
            updater::install_update,
            desktop::set_controller_mouse,
            desktop::set_mouse_speed,
            desktop::show_desktop,
            desktop::osk_type,
            desktop::osk_key,
            desktop::session::get_session,
            desktop::session::session_focus,
            desktop::session::session_close,
            desktop::session::session_forget,
        ])
        .run(tauri::generate_context!())
        .expect("error while running SmartWinTV");
}
