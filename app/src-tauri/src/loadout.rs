//! A loadout remembers selections, so editing or renaming a profile updates
//! every loadout using it. Missing profiles stay missing until the user edits
//! the loadout. Never substitute another profile with the same name.

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::keyboard::config::Model;
use crate::{headset, keyboard, mouse, setup};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Loadout {
    pub id: String,
    pub name: String,
    pub mouse: Option<String>,
    pub keyboard: Option<Model>,
    pub keys: Option<String>,
    pub lighting: Option<String>,
    pub headset: Option<String>,
}

#[derive(Default)]
pub struct Choices {
    pub items: Vec<(String, String)>,
    pub active: String,
}

impl Choices {
    fn change<'a>(&self, target: &'a Option<String>, missing: &str) -> Result<Option<&'a str>, String> {
        let Some(id) = target.as_deref() else { return Ok(None) };
        if !self.items.iter().any(|(key, _)| key == id) {
            return Err(format!("The {missing} is missing. Update this loadout on Home."));
        }
        Ok((self.active != id).then_some(id))
    }
}

/// The tray and the activation command use the same snapshot. Copy only the
/// menu data, releasing each device lock before reading the next.
#[derive(Default)]
pub struct Snapshot {
    pub devices: setup::AppConfig,
    pub mouse: Choices,
    pub keys: Choices,
    pub lighting: Choices,
    pub headset: Choices,
    pub denoise: bool,
    keyboard_busy: bool,
}

impl Snapshot {
    pub fn read(app: &AppHandle) -> Self {
        let devices = setup::get(app);
        let mouse = {
            let shared = app.state::<mouse::state::Shared>();
            let core = shared.core.lock().unwrap();
            Choices {
                items: core.config.profiles.iter().map(|p| (p.id.clone(), p.name.clone())).collect(),
                active: core.config.active.clone(),
            }
        };
        let (headset, denoise) = {
            let shared = app.state::<headset::state::Shared>();
            let config = shared.core.lock().unwrap();
            let items = config.presets.iter().map(|p| (p.id.clone(), p.name.clone())).collect();
            (Choices { items, active: config.active.clone() }, config.mic.denoise)
        };
        let shared = app.state::<keyboard::state::Shared>();
        let (keys, lighting) = {
            let config = shared.core.lock().unwrap();
            let keys = config.profiles.iter().map(|p| (p.id.clone(), p.name.clone())).collect();
            let lights = config.presets.iter().map(|p| (p.id.clone(), p.name.clone())).collect();
            (Choices { items: keys, active: config.active_profile.clone() }, Choices { items: lights, active: config.active.clone() })
        };
        let keyboard_busy = shared.status.lock().unwrap().firmware_pending();
        Self { devices, mouse, keys, lighting, headset, denoise, keyboard_busy }
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct Changes<'a> {
    mouse: Option<&'a str>,
    keys: Option<&'a str>,
    lighting: Option<&'a str>,
    headset: Option<&'a str>,
}

impl Loadout {
    /// Check the entire combination before changing even the first device.
    /// Sleeping devices can take their selections when they wake.
    pub fn changes(&self, now: &Snapshot) -> Result<Changes<'_>, String> {
        if self.mouse.is_none() && self.headset.is_none() && self.keys.is_none() && self.lighting.is_none() {
            return Err("This loadout has no profiles or presets.".into());
        }
        if self.mouse.is_some() && now.devices.mouse.is_none() {
            return Err("The mouse is disabled in Settings.".into());
        }
        if self.headset.is_some() && now.devices.headset.is_none() {
            return Err("The headset is disabled in Settings.".into());
        }
        if self.keys.is_some() || self.lighting.is_some() {
            if self.keyboard.is_none() || self.keyboard != now.devices.keyboard.as_ref().map(|k| k.model) {
                return Err("This loadout needs a different keyboard in Settings.".into());
            }
            if self.keys.is_some() && self.keyboard != Some(Model::Nk65) {
                return Err("Only the NK65 supports key profiles.".into());
            }
        }
        let changes = Changes {
            mouse: now.mouse.change(&self.mouse, "mouse profile")?,
            keys: now.keys.change(&self.keys, "keyboard profile")?,
            lighting: now.lighting.change(&self.lighting, "lighting preset")?,
            headset: now.headset.change(&self.headset, "EQ preset")?,
        };
        if now.keyboard_busy && (changes.keys.is_some() || changes.lighting.is_some()) {
            return Err("Finish the keyboard firmware update or restore before switching loadouts.".into());
        }
        Ok(changes)
    }
}

pub fn activate(app: &AppHandle, id: &str) -> Result<(), String> {
    let now = Snapshot::read(app);
    let loadout = now.devices.loadouts.iter().find(|l| l.id == id).ok_or("This loadout no longer exists.")?;
    let changes = loadout.changes(&now)?;
    // Reapplying the same mouse profile would cancel running macros and
    // reset a temporary DPI stage. Avoid needless writes to the board too.
    if let Some(id) = changes.mouse {
        mouse::state::activate(app, id);
    }
    if let Some(id) = changes.keys {
        keyboard::state::activate_profile(app, id);
    }
    if let Some(id) = changes.lighting {
        keyboard::state::activate(app, id);
    }
    if let Some(id) = changes.headset {
        headset::state::activate(app, id);
    }
    Ok(())
}

#[tauri::command]
pub fn activate_loadout(app: AppHandle, id: String) -> Result<(), String> {
    activate(&app, &id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> (Loadout, Snapshot) {
        let choices = || Choices { items: vec![("a".into(), "First".into()), ("b".into(), "Second".into())], active: "a".into() };
        let now = Snapshot {
            devices: setup::AppConfig {
                setup_done: true,
                mouse: Some(setup::Product::default()),
                headset: Some(setup::Product::default()),
                keyboard: Some(setup::KeyboardProduct::default()),
                ..Default::default()
            },
            mouse: choices(),
            keys: choices(),
            lighting: choices(),
            headset: choices(),
            ..Default::default()
        };
        let loadout = Loadout {
            id: "one".into(),
            name: "Games".into(),
            mouse: Some("a".into()),
            keyboard: Some(Model::Nk65),
            keys: Some("b".into()),
            lighting: Some("b".into()),
            headset: Some("a".into()),
        };
        (loadout, now)
    }

    #[test]
    fn old_settings_start_empty_and_selections_round_trip() {
        let mut config: setup::AppConfig = serde_json::from_str(r#"{"setupDone":true,"mouse":{"color":"black"}}"#).unwrap();
        assert!(config.setup_done && config.loadouts.is_empty());
        config.loadouts.push(example().0);
        let json = serde_json::to_value(&config).unwrap();
        assert_eq!(json["loadouts"][0]["keyboard"], "nk65");
        assert_eq!(serde_json::from_value::<setup::AppConfig>(json).unwrap(), config);
    }

    #[test]
    fn only_changed_targets_are_applied() {
        let (loadout, mut now) = example();
        assert_eq!(loadout.changes(&now).unwrap(), Changes { keys: Some("b"), lighting: Some("b"), ..Default::default() });
        now.keys.active = "b".into();
        now.lighting.active = "b".into();
        now.mouse.items[0].1 = "Renamed".into();
        assert_eq!(loadout.changes(&now).unwrap(), Changes::default());
    }

    #[test]
    fn disabled_devices_and_stale_targets_reject_the_whole_loadout() {
        let (mut loadout, mut now) = example();
        now.devices.headset = None;
        assert!(loadout.changes(&now).is_err());
        loadout.headset = None;
        now.lighting.items.pop();
        assert!(loadout.changes(&now).is_err());
        loadout.lighting = None;
        assert!(loadout.changes(&now).is_ok());
        now.devices.mouse = None;
        assert!(loadout.changes(&now).is_err());
        assert!(Loadout::default().changes(&now).is_err());
    }

    #[test]
    fn keyboard_model_guards_both_selections() {
        let (mut loadout, mut now) = example();
        now.devices.keyboard.as_mut().unwrap().model = Model::ProXTkl;
        assert!(loadout.changes(&now).is_err());
        loadout.keyboard = Some(Model::ProXTkl);
        assert!(loadout.changes(&now).is_err());
        loadout.keys = None;
        assert!(loadout.changes(&now).is_ok());
        loadout.keyboard = Some(Model::Nk65);
        assert!(loadout.changes(&now).is_err());
        loadout.keyboard = None;
        assert!(loadout.changes(&now).is_err());
    }

    #[test]
    fn firmware_work_blocks_keyboard_changes_only() {
        let (mut loadout, mut now) = example();
        now.keyboard_busy = true;
        assert!(loadout.changes(&now).is_err());
        loadout.keys = None;
        assert!(loadout.changes(&now).is_err());
        let mouse_only = Loadout { mouse: Some("b".into()), ..Default::default() };
        assert_eq!(mouse_only.changes(&now).unwrap(), Changes { mouse: Some("b"), ..Default::default() });
    }
}
