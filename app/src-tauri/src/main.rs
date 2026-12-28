#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod backup;
mod badge;
mod diagnostics;
mod headset;
mod keyboard;
mod loadout;
mod logging;
mod mouse;
mod session;
mod setup;
mod store;
mod taskbar;
mod tray;
mod update;

use tauri::{AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};

const HIDDEN_ARG: &str = "--minimized";

/// Show the settings window, creating it if it was closed. Closing destroys
/// the webview so only the small tray process stays resident.
pub fn show_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    let _ = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("kit")
        .inner_size(1240.0, 800.0)
        .min_inner_size(1000.0, 660.0)
        // Frameless: the UI draws its own title bar (drag region + minimize/maximize/close).
        .decorations(false)
        .shadow(true)
        .theme(Some(tauri::Theme::Dark))
        .background_color(tauri::window::Color(14, 14, 13, 255))
        .build();
}

/// kit replaced two apps, lightswitch (mouse) and headroom (headset). Carry
/// their settings over the first time it runs.
fn migrate_configs(app: &AppHandle) {
    let (Ok(roaming), Ok(dir)) = (app.path().config_dir(), app.path().app_config_dir()) else { return };
    for (old_app, new_file) in [("com.anthonyradke.lightswitch", "mouse.json"), ("com.anthonyradke.headroom", "headset.json")] {
        let old = roaming.join(old_app).join("config.json");
        let new = dir.join(new_file);
        if !new.exists() && old.exists() {
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::copy(&old, &new);
        }
    }
}

/// Undo what kit does to the PC while it runs: let go of keys a macro or
/// button holds, give a Logitech keyboard its own lighting back and make the
/// headset the default device again. Runs once, on Quit or just before an
/// update's installer starts (which ends kit without `RunEvent::Exit`).
pub fn before_exit(app: &AppHandle) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static DONE: AtomicBool = AtomicBool::new(false);
    if DONE.swap(true, Ordering::SeqCst) {
        return;
    }
    log::info!("exiting");
    mouse::exec::release_all(app);
    keyboard::state::release(app);
}

#[tauri::command]
fn get_autostart(app: AppHandle) -> bool {
    app.autolaunch().is_enabled().unwrap_or(false)
}

#[tauri::command]
fn set_autostart(app: AppHandle, enabled: bool) -> Result<bool, String> {
    let launcher = app.autolaunch();
    let result = if enabled { launcher.enable() } else { launcher.disable() };
    result.map_err(|e| e.to_string())?;
    Ok(launcher.is_enabled().unwrap_or(false))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(code) = headset::elevate::helper_main(&args) {
        std::process::exit(code);
    }
    let start_hidden = args.iter().any(|a| a == HIDDEN_ARG);
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_window(app)))
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, Some(vec![HIDDEN_ARG])))
        .plugin(mouse::hotkeys_plugin())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(move |app| {
            let handle = app.handle();
            if let Ok(dir) = handle.path().app_log_dir() {
                logging::init(&dir, &handle.package_info().version.to_string());
            }
            migrate_configs(handle);
            setup::init(handle)?;
            mouse::init(handle)?;
            headset::init(handle)?;
            keyboard::init(handle, setup::keyboard_model(handle))?;
            session::start(handle);
            update::init(handle);
            tray::create(handle)?;
            if !start_hidden {
                show_window(handle);
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::Destroyed = event {
                tray::editor_closed();
                mouse::on_window_destroyed(window.app_handle());
                keyboard::state::end_preview(window.app_handle());
                headset::on_window_destroyed(window.app_handle());
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_autostart,
            set_autostart,
            tray::editor_ready,
            tray::quit,
            setup::app_config,
            setup::app_save,
            loadout::activate_loadout,
            setup::detect_devices,
            setup::vendor_apps,
            mouse::mouse_state,
            mouse::mouse_save,
            mouse::activate_profile,
            mouse::select_dpi_stage,
            mouse::test_macro,
            mouse::start_recording,
            mouse::stop_recording,
            mouse::capture_keys,
            mouse::ui_key,
            mouse::cancel_capture,
            mouse::pause_hotkeys,
            mouse::resume_hotkeys,
            headset::headset_state,
            headset::headset_save,
            headset::activate_preset,
            headset::preview_eq,
            headset::use_headset,
            headset::set_apo_installed,
            headset::set_eq_apo_installed,
            headset::set_mic_test,
            headset::apo_log,
            headset::repair_audio_effects,
            keyboard::keyboard_state,
            keyboard::keyboard_save,
            keyboard::activate_lighting,
            keyboard::preview_lighting,
            keyboard::activate_key_profile,
            keyboard::keyboard_set_keys,
            keyboard::keyboard_restore,
            keyboard::keyboard_bootloader,
            keyboard::keyboard_firmware_page,
            backup::settings_export,
            backup::settings_open,
            backup::settings_import,
            backup::settings_problems,
            diagnostics::diagnostics_export,
            diagnostics::open_log_folder,
            update::update_state,
            update::check_update,
            update::install_update,
        ])
        .build(tauri::generate_context!())
        .expect("failed to build kit")
        .run(|app, event| match event {
            // Keep running in the tray when the last window closes; only Quit exits.
            RunEvent::ExitRequested { code: None, api, .. } => api.prevent_exit(),
            RunEvent::Exit => before_exit(app),
            _ => {}
        });
}
