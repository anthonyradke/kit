//! App-wide state and the operations that change it.

use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use super::config::{Action, Config};
use super::{device, exec, hotkeys, input};
use crate::store::Update;
use crate::tray;

pub struct Shared {
    pub core: Mutex<Core>,
    pub status: Mutex<device::Status>,
    pub device_tx: Sender<device::Cmd>,
    pub exec_tx: Sender<exec::Msg>,
    pub config_path: PathBuf,
    pub hotkey_errors: Mutex<Vec<String>>,
}

pub struct Core {
    pub config: Config,
    /// DPI stage currently in use (changed by DPI cycle buttons).
    pub dpi_stage: usize,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UiState {
    pub config: Config,
    pub dpi_stage: usize,
    pub device: device::Status,
    pub hotkey_errors: Vec<String>,
    pub config_path: String,
}

pub fn init(app: &AppHandle) -> tauri::Result<()> {
    let config_path = app.path().app_config_dir()?.join("mouse.json");
    let config = Config::load(&config_path);
    let dpi_stage = config.active_profile().dpi_index;
    // Threads are started after `manage` so they can always reach the state.
    let (device_tx, device_rx) = std::sync::mpsc::channel();
    let (exec_tx, exec_rx) = std::sync::mpsc::channel();
    app.manage(Shared {
        core: Mutex::new(Core { config, dpi_stage }),
        status: Mutex::new(device::Status::default()),
        device_tx,
        exec_tx: exec_tx.clone(),
        config_path,
        hotkey_errors: Mutex::new(vec![]),
    });
    device::spawn(app.clone(), device_rx);
    exec::spawn(app.clone(), exec_rx);
    input::start(exec_tx);
    apply_active(app);
    hotkeys::register(app);
    Ok(())
}

pub fn ui_state(app: &AppHandle) -> UiState {
    let shared = app.state::<Shared>();
    let (config, dpi_stage) = {
        let core = shared.core.lock().unwrap();
        (core.config.clone(), core.dpi_stage)
    };
    let device = shared.status.lock().unwrap().clone();
    let hotkey_errors = shared.hotkey_errors.lock().unwrap().clone();
    UiState { config, dpi_stage, device, hotkey_errors, config_path: shared.config_path.display().to_string() }
}

pub fn emit_state(app: &AppHandle) {
    if app.get_webview_window("main").is_some() {
        let _ = app.emit("mouse-state", ui_state(app));
    }
}

pub fn selection_changed(app: &AppHandle) {
    exec::cancel_all(app);
    apply_active(app);
}

/// Push the active profile's settings to the mouse and the input hook.
fn apply_active(app: &AppHandle) {
    let shared = app.state::<Shared>();
    if !crate::setup::devices(app).mouse {
        input::set_intercept(false, false);
        let _ = shared.device_tx.send(device::Cmd::Disable);
        return;
    }
    let core = shared.core.lock().unwrap();
    let p = core.config.active_profile();
    let dpi = p.dpi_stages[core.dpi_stage.min(p.dpi_stages.len() - 1)];
    let _ = shared.device_tx.send(device::Cmd::Apply { dpi, rate: p.report_rate });
    input::set_intercept(p.back != Action::Default, p.forward != Action::Default);
}

pub fn activate(app: &AppHandle, id: &str) {
    if let Err(err) = select_profile(app, id) {
        log::warn!("couldn't switch mouse profile: {err}");
    }
    tray::refresh(app);
}

/// A loadout refreshes the menu once after all of its devices have switched.
pub fn select_profile(app: &AppHandle, id: &str) -> Result<(), String> {
    {
        let shared = app.state::<Shared>();
        let mut core = shared.core.lock().unwrap();
        let index = core.config.profile(id).ok_or("The mouse profile is missing.")?.dpi_index;
        let previous = std::mem::replace(&mut core.config.active, id.to_string());
        if let Err(err) = core.config.save(&shared.config_path) {
            core.config.active = previous;
            return Err(format!("Mouse settings: {err}"));
        }
        core.dpi_stage = index;
        let _ = shared.exec_tx.send(exec::Msg::CancelAll);
    }
    apply_active(app);
    emit_state(app);
    Ok(())
}

pub fn next_profile(app: &AppHandle) {
    let next = {
        let shared = app.state::<Shared>();
        let core = shared.core.lock().unwrap();
        let profiles = &core.config.profiles;
        let i = profiles.iter().position(|p| p.id == core.config.active).unwrap_or(0);
        profiles[(i + 1) % profiles.len()].id.clone()
    };
    activate(app, &next);
}

pub fn cycle_dpi(app: &AppHandle) {
    {
        let shared = app.state::<Shared>();
        let mut core = shared.core.lock().unwrap();
        let len = core.config.active_profile().dpi_stages.len();
        core.dpi_stage = (core.dpi_stage + 1) % len;
    }
    apply_active(app);
    emit_state(app);
}

/// A temporary stage, like cycling with a side button. Ignore a stale selection
/// if a hotkey or tray action has already switched the profile.
pub fn select_stage(app: &AppHandle, profile: &str, stage: usize) -> Result<(), String> {
    {
        let shared = app.state::<Shared>();
        let mut core = shared.core.lock().unwrap();
        if core.config.active != profile || stage >= core.config.active_profile().dpi_stages.len() {
            return Err("The active profile changed. Pick a DPI stage again.".into());
        }
        core.dpi_stage = stage;
    }
    apply_active(app);
    emit_state(app);
    Ok(())
}

/// Replace the whole config (the UI saves this way) and apply what changed.
pub fn update_config(app: &AppHandle, config: Config) -> Result<(), String> {
    commit_config(app, config, Update::Edit)
}

fn prepare_config(current: &Config, mut config: Config, update: Update) -> Config {
    match update {
        // A save sent just before a hotkey or side button switched must not switch back.
        Update::Edit => config.active.clone_from(&current.active),
        Update::Add => {
            let mut merged = current.clone();
            merged.add_from(config);
            config = merged;
        }
        Update::Replace => {}
    }
    config.normalize();
    config
}

fn commit_config(app: &AppHandle, config: Config, update: Update) -> Result<(), String> {
    let (menu_changed, macros_changed, apply, shortcuts) = {
        let shared = app.state::<Shared>();
        let mut core = shared.core.lock().unwrap();
        let config = prepare_config(&core.config, config, update);
        config.save(&shared.config_path).map_err(|e| format!("Mouse settings: {e}"))?;
        let menu_changed = tray_entries(&core.config) != tray_entries(&config);
        let old = core.config.active_profile();
        let new = config.active_profile();
        let stages = update == Update::Replace || old.id != new.id || old.dpi_stages != new.dpi_stages || old.dpi_index != new.dpi_index;
        let apply = stages || old.report_rate != new.report_rate || old.back != new.back || old.forward != new.forward;
        let shortcuts = menu_changed || core.config.settings.next_profile_hotkey != config.settings.next_profile_hotkey
            || core.config.profiles.iter().map(|p| &p.hotkey).ne(config.profiles.iter().map(|p| &p.hotkey));
        let macros_changed = core.config.macros != config.macros;
        // A looping macro whose button now does something else couldn't be
        // stopped by that button any more.
        let bindings_changed = core.config.profiles.len() != config.profiles.len()
            || core.config.profiles.iter().zip(&config.profiles).any(|(a, b)| a.id != b.id || a.back != b.back || a.forward != b.forward);
        if macros_changed || bindings_changed || update == Update::Replace {
            let _ = shared.exec_tx.send(exec::Msg::CancelAll);
        }
        if stages {
            core.dpi_stage = new.dpi_index;
        }
        core.config = config;
        (menu_changed, macros_changed, apply, shortcuts)
    };
    if apply {
        apply_active(app);
    }
    if shortcuts {
        hotkeys::register(app);
    }
    if menu_changed {
        tray::refresh(app);
    }
    // Keyboards bind and store these macros too.
    if macros_changed {
        crate::keyboard::state::macros_changed(app);
    }
    Ok(())
}

/// Take in a settings file: its config, or what it adds to the one here.
pub fn import(app: &AppHandle, config: Config, replace: bool) -> Result<(), String> {
    commit_config(app, config, if replace { Update::Replace } else { Update::Add })?;
    emit_state(app);
    Ok(())
}

/// What the tray menu shows: the active profile and every profile's name.
fn tray_entries(config: &Config) -> (&str, Vec<(&str, &str)>) {
    (&config.active, config.profiles.iter().map(|p| (p.id.as_str(), p.name.as_str())).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_replacement_import_changes_the_saved_selection() {
        let mut here = Config::default();
        here.profiles.push(Default::default());
        let mut file = here.clone();
        file.active = file.profiles[1].id.clone();
        assert_eq!(prepare_config(&here, file.clone(), Update::Edit).active, here.active);
        assert_eq!(prepare_config(&here, file.clone(), Update::Add).active, here.active);
        assert_eq!(prepare_config(&here, file.clone(), Update::Replace).active, file.active);
    }
}
