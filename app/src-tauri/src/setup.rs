//! Which devices this PC has and their colors, chosen in the first-run setup
//! and changeable in Settings. Devices that aren't picked stay out of the
//! window and the tray.

use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::keyboard::config::Model;
use crate::loadout::Loadout;
use crate::{headset, keyboard, mouse, tray};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AppConfig {
    pub setup_done: bool,
    pub mouse: Option<Product>,
    pub keyboard: Option<KeyboardProduct>,
    pub headset: Option<Product>,
    /// No battery levels on the taskbar (see `taskbar.rs`).
    pub hide_taskbar_battery: bool,
    /// Saved combinations of this PC's profiles and presets.
    pub loadouts: Vec<Loadout>,
}

/// The workers only need the selected devices. Don't clone every saved
/// loadout just to check a battery level or handle a reconnect.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Devices {
    pub mouse: bool,
    pub keyboard: Option<Model>,
    pub headset: bool,
    pub taskbar: bool,
}

impl AppConfig {
    /// Only newly referenced ids need a device write. A device with unreadable
    /// settings must not prevent an unrelated app change or loadout removal.
    fn new_references(&self, before: &Self) -> (bool, bool, bool) {
        if self.loadouts == before.loadouts {
            return (false, false, false);
        }
        let added = |field: fn(&Loadout) -> Option<&str>| {
            let known: std::collections::HashSet<_> = before.loadouts.iter().filter_map(field).collect();
            self.loadouts.iter().filter_map(field).any(|id| !known.contains(id))
        };
        let mouse = added(|l| l.mouse.as_deref());
        let keyboard = added(|l| l.keys.as_deref()) || added(|l| l.lighting.as_deref());
        let headset = added(|l| l.headset.as_deref());
        (mouse, keyboard, headset)
    }

    fn devices(&self) -> Devices {
        if !self.setup_done {
            return Devices::default();
        }
        Devices {
            mouse: self.mouse.is_some(),
            keyboard: self.keyboard.as_ref().map(|k| k.model),
            headset: self.headset.is_some(),
            taskbar: !self.hide_taskbar_battery,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Product {
    /// "white" or "black": picks the product photos.
    pub color: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct KeyboardProduct {
    pub model: Model,
    pub color: String,
}

impl Default for Product {
    fn default() -> Self {
        Product { color: "white".into() }
    }
}

impl Default for KeyboardProduct {
    fn default() -> Self {
        KeyboardProduct { model: Model::Nk65, color: "white".into() }
    }
}

pub struct Shared {
    config: Mutex<AppConfig>,
    path: PathBuf,
}

pub fn init(app: &AppHandle) -> tauri::Result<()> {
    let dir = app.path().app_config_dir()?;
    let path = dir.join("app.json");
    let config = if path.exists() {
        crate::store::load(&path)
    } else {
        // Before setup existed kit was the white mouse and headset; offer those.
        AppConfig {
            mouse: dir.join("mouse.json").exists().then(Product::default),
            headset: dir.join("headset.json").exists().then(Product::default),
            ..AppConfig::default()
        }
    };
    app.manage(Shared { config: Mutex::new(normalized(config)), path });
    Ok(())
}

fn normalized(mut c: AppConfig) -> AppConfig {
    let fix = |color: &mut String| {
        if color != "black" {
            *color = "white".into();
        }
    };
    if let Some(p) = c.mouse.as_mut() {
        fix(&mut p.color);
    }
    if let Some(p) = c.headset.as_mut() {
        fix(&mut p.color);
    }
    if let Some(k) = c.keyboard.as_mut() {
        // Each keyboard comes in the color of its photo.
        k.color = match k.model {
            Model::Nk65 => "white".into(),
            Model::ProXTkl => "black".into(),
        };
    }
    let mut ids = std::collections::HashSet::new();
    for loadout in &mut c.loadouts {
        if !crate::store::valid_id(&loadout.id) || !ids.insert(loadout.id.clone()) {
            loadout.id = mouse::config::new_id();
            ids.insert(loadout.id.clone());
        }
        loadout.name.retain(|c| !c.is_control());
        if loadout.hotkey.as_ref().is_some_and(|h| h.trim().is_empty()) {
            loadout.hotkey = None;
        }
        if loadout.name.trim().is_empty() {
            loadout.name = "Untitled".into();
        }
    }
    c
}

pub fn get(app: &AppHandle) -> AppConfig {
    app.state::<Shared>().config.lock().unwrap().clone()
}

pub fn has_loadout_hotkeys(app: &AppHandle) -> bool {
    app.state::<Shared>().config.lock().unwrap().loadouts.iter().any(|item| item.hotkey.is_some())
}

pub fn keyboard_model(app: &AppHandle) -> Option<Model> {
    devices(app).keyboard
}

pub fn devices(app: &AppHandle) -> Devices {
    app.state::<Shared>().config.lock().unwrap().devices()
}

#[tauri::command]
pub fn app_config(app: AppHandle) -> AppConfig {
    get(&app)
}

#[tauri::command]
pub fn app_save(app: AppHandle, config: AppConfig) -> Result<AppConfig, String> {
    let config = normalized(config);
    // Never hold an app settings lock while acquiring a device lock.
    let (mouse, keyboard, headset) = config.new_references(&app.state::<Shared>().config.lock().unwrap());
    if mouse {
        let mouse = app.state::<mouse::state::Shared>();
        crate::store::persist_ids(&mouse.config_path, &mouse.core.lock().unwrap().config)
            .map_err(|e| format!("Mouse settings: {e}"))?;
    }
    if keyboard {
        let keyboard = app.state::<keyboard::state::Shared>();
        crate::store::persist_ids(&keyboard.config_path, &*keyboard.core.lock().unwrap())
            .map_err(|e| format!("Keyboard settings: {e}"))?;
    }
    if headset {
        let headset = app.state::<headset::state::Shared>();
        crate::store::persist_ids(&headset.config_path, &*headset.core.lock().unwrap())
            .map_err(|e| format!("Headset settings: {e}"))?;
    }
    let old = {
        let shared = app.state::<Shared>();
        let mut current = shared.config.lock().unwrap();
        crate::store::save(&shared.path, &config).map_err(|e| e.to_string())?;
        std::mem::replace(&mut *current, config.clone())
    };
    let before = old.devices();
    let after = config.devices();
    if before.mouse != after.mouse {
        mouse::state::selection_changed(&app);
    }
    if before.headset != after.headset {
        headset::state::apply(&app);
    }
    if before.keyboard != after.keyboard {
        keyboard::state::set_model(&app, after.keyboard);
    }
    mouse::hotkeys::register(&app);
    tray::refresh(&app);
    Ok(config)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Detected {
    /// A Logitech receiver (or cabled mouse) answers.
    pub mouse: bool,
    pub headset: bool,
    pub keyboard: Option<Model>,
}

/// What is plugged in right now, for the setup screen. Probing a Logitech
/// keyboard can take a few seconds, so this runs off the main thread.
#[tauri::command(async)]
pub fn detect_devices(app: AppHandle) -> Detected {
    let m = app.state::<mouse::state::Shared>().status.lock().unwrap().clone();
    let h = app.state::<headset::state::Shared>().headset.lock().unwrap().clone();
    let keyboard_present = app.state::<keyboard::state::Shared>().status.lock().unwrap().present;
    let keyboard = if via::find().is_some() {
        Some(Model::Nk65)
    } else if keyboard_present && keyboard::state::model(&app) == Some(Model::ProXTkl) {
        Some(Model::ProXTkl)
    } else {
        hidpp::Device::open(hidpp::Kind::Keyboard).ok().map(|_| Model::ProXTkl)
    };
    // A disabled worker sleeps without a HID handle. Probe on demand in setup
    // without applying a profile or changing the Windows audio defaults.
    let enabled = devices(&app);
    let headset = h.present || (!enabled.headset && arctis::Headset::open().is_ok());
    let mouse = m.present || (!enabled.mouse && hidpp::Device::open(hidpp::Kind::Mouse).is_ok());
    Detected { mouse, headset, keyboard }
}

/// Vendor apps that fight kit for the devices, if any are running.
#[tauri::command]
pub fn vendor_apps() -> Vec<&'static str> {
    let names = process_names();
    let mut out = vec![];
    if names.iter().any(|n| n.starts_with("lghub")) {
        out.push("Logitech G HUB");
    }
    if names.iter().any(|n| n.starts_with("steelseriesgg") || n.starts_with("steelseriesengine") || n.starts_with("steelseriessonar")) {
        out.push("SteelSeries GG");
    }
    out
}

/// Lowercase executable names of every running process.
fn process_names() -> Vec<String> {
    processes().into_iter().map(|(_, name)| name).collect()
}

/// Every running process: its id and lowercase executable name.
pub fn processes() -> Vec<(u32, String)> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    let mut out = vec![];
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut entry) != 0;
        while ok {
            let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
            out.push((entry.th32ProcessID, String::from_utf16_lossy(&entry.szExeFile[..len]).to_lowercase()));
            ok = Process32NextW(snap, &mut entry) != 0;
        }
        CloseHandle(snap);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_new_loadout_targets_need_device_saves() {
        let mut config = AppConfig::default();
        config.loadouts.push(Loadout {
            mouse: Some("a".into()), keys: Some("b".into()), headset: Some("c".into()), ..Default::default()
        });
        let before = config.clone();
        assert_eq!(config.new_references(&AppConfig::default()), (true, true, true));
        config.hide_taskbar_battery = true;
        assert_eq!(config.new_references(&before), (false, false, false));
        config.loadouts[0].hotkey = Some("Ctrl+Alt+KeyM".into());
        assert_eq!(config.new_references(&before), (false, false, false));
        config.loadouts[0].lighting = Some("a".into());
        assert_eq!(config.new_references(&before), (false, true, false));
        config.loadouts.clear();
        assert_eq!(config.new_references(&before), (false, false, false));
    }

    #[test]
    fn workers_follow_only_the_completed_device_selection() {
        let mut config = AppConfig { mouse: Some(Product::default()), ..Default::default() };
        assert_eq!(config.devices(), Devices::default());
        config.setup_done = true;
        assert_eq!(config.devices(), Devices { mouse: true, taskbar: true, ..Default::default() });
        config.hide_taskbar_battery = true;
        config.mouse = None;
        config.headset = Some(Product::default());
        assert_eq!(config.devices(), Devices { headset: true, ..Default::default() });
    }
}
