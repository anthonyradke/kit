//! Lighting presets, key profiles and key bindings, persisted as JSON in the
//! app config dir.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::mouse::config::{add_items, new_id, Action};

/// Kit-run macros on the NK65 go out as F13..F24, which the input hook catches.
pub const KIT_KEYS: usize = 12;
/// A `switch_keys` entry that cycles through the profiles.
pub const NEXT_PROFILE: &str = "next";
/// VIA protocol 12 renumbered the keycodes past the basic ones.
const NEW_KEYCODES_FROM: u16 = 12;

/// Use the same translation for a firmware backup and the other saved profiles.
/// A key without an equivalent keeps the destination firmware's default.
pub(super) fn translate_keycode(code: u16, from: u16, to: u16) -> Option<u16> {
    match (from >= NEW_KEYCODES_FROM, to >= NEW_KEYCODES_FROM) {
        (false, true) if from != 0 => via::keycodes::upgrade(code),
        (true, false) if !matches!(code, 0x0000..=0x1FFF | 0x4000..=0x4FFF) => None,
        _ => Some(code),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Model {
    #[default]
    Nk65,
    ProXTkl,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    /// Which keyboard the presets were made for; they are reseeded on a change.
    pub model: Model,
    #[serde(default)]
    pub presets: Vec<Preset>,
    pub active: String,
    /// PRO X TKL: seconds without typing before the lights go off (battery).
    pub idle_off: u16,
    /// NK65: lights out while the PC is locked, asleep or has its displays off.
    pub sleep_off: bool,
    /// Keys handled by kit's input hook, by HID usage (PRO X TKL).
    pub bindings: Vec<Binding>,
    /// NK65: macro played by kit when the board sends F13 + index.
    pub kit_keys: Vec<Option<String>>,
    /// NK65: profile switched to on F13 + index (a profile id or `NEXT_PROFILE`).
    pub switch_keys: Vec<Option<String>>,
    /// NK65: every saved keymap. The board holds one at a time, the active one.
    #[serde(default)]
    pub profiles: Vec<KeyProfile>,
    pub active_profile: String,
    /// NK65: the profile whose keymap is all on the board, "" while a write is
    /// unfinished (and before kit first read the board).
    pub on_board: String,
    /// NK65: the VIA protocol the saved keymaps were written for.
    pub keymap_protocol: u16,
    pub next_profile_hotkey: Option<String>,
    /// NK65: onboard macro slots kit writes, slot -> macro id.
    pub onboard: BTreeMap<u8, String>,
    /// NK65: the lighting already on the board was taken in as a preset
    /// (done once, so kit's first run doesn't overwrite it).
    pub adopted: bool,
    /// Effects starred in the effect picker, by the picker's key ("q1", "k6", "a203", ...).
    pub favorites: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Preset {
    #[serde(default)]
    pub id: String,
    pub name: String,
    /// NK65: the firmware's effect number. PRO X TKL: the HID++ effect id
    /// (0 off, 1 static, 3 cycle, 4 wave, 10 breathe, 11 ripple).
    pub effect: u16,
    /// "#rrggbb"
    pub color1: String,
    pub color2: String,
    /// 0..=100
    pub speed: u8,
    /// 0..=100
    pub brightness: u8,
    /// NK65 kit effects (firmware 4 on): how lit the board stays between
    /// presses or in an effect's dark parts, 0..=100.
    pub background: u8,
    /// PRO X TKL per-key paint over Static, zone id -> "#rrggbb".
    pub keys: BTreeMap<u8, String>,
    /// NK65 (original PCB) indicator lights: caps lock, layers 1-3. `None` = off.
    pub indicators: [Option<String>; 4],
}

/// A whole keymap, every layer. Empty until kit has seen the board.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct KeyProfile {
    #[serde(default)]
    pub id: String,
    pub name: String,
    /// Every keycode, in the board's layer, row, col order.
    pub keymap: Vec<u16>,
    pub hotkey: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Binding {
    pub usage: u8,
    pub action: Action,
}

impl Default for Config {
    fn default() -> Self {
        Config::for_model(Model::Nk65)
    }
}

impl Default for Preset {
    fn default() -> Self {
        Preset {
            id: new_id(),
            name: "New lighting".into(),
            effect: 1,
            color1: "#ffffff".into(),
            color2: "#ffffff".into(),
            speed: 50,
            brightness: 80,
            background: 0,
            keys: BTreeMap::new(),
            indicators: Default::default(),
        }
    }
}

impl Default for KeyProfile {
    fn default() -> Self {
        KeyProfile { id: new_id(), name: "Default".into(), keymap: vec![], hotkey: None }
    }
}

fn preset(name: &str, effect: u16, color1: &str, color2: &str) -> Preset {
    Preset { name: name.into(), effect, color1: color1.into(), color2: color2.into(), ..Preset::default() }
}

impl Config {
    pub fn for_model(model: Model) -> Self {
        let presets = match model {
            // Effect numbers of the original NK65's firmware; on rev B they
            // name RGB-matrix modes (1 solid, 2 alphas/mods, 12 cycle all), close enough.
            Model::Nk65 => vec![
                preset("Milkshake", 2, "#ffb3d1", "#9fe8cf"),
                preset("Vanilla", 1, "#fff1dc", "#fff1dc"),
                preset("Rainbow", 5, "#ffffff", "#ffffff"),
                Preset { brightness: 0, ..preset("Dark", 0, "#ffffff", "#ffffff") },
            ],
            Model::ProXTkl => vec![
                preset("White", 1, "#ffffff", "#ffffff"),
                preset("Breathe", 10, "#4aa8ff", "#4aa8ff"),
                preset("Cycle", 3, "#ffffff", "#ffffff"),
                Preset { brightness: 0, ..preset("Dark", 0, "#ffffff", "#ffffff") },
            ],
        };
        let profile = KeyProfile::default();
        Config {
            model,
            active: presets[0].id.clone(),
            presets,
            idle_off: 300,
            sleep_off: true,
            bindings: vec![],
            kit_keys: vec![None; KIT_KEYS],
            switch_keys: vec![None; KIT_KEYS],
            active_profile: profile.id.clone(),
            profiles: vec![profile],
            on_board: String::new(),
            keymap_protocol: 0,
            next_profile_hotkey: None,
            onboard: BTreeMap::new(),
            adopted: false,
            favorites: vec![],
        }
    }

    /// Another keyboard was picked: the lighting starts over. The NK65's keymaps
    /// and what its keys run stay, because nothing but this file holds them.
    pub fn with_model(&self, model: Model) -> Self {
        Config {
            kit_keys: self.kit_keys.clone(),
            switch_keys: self.switch_keys.clone(),
            profiles: self.profiles.clone(),
            active_profile: self.active_profile.clone(),
            on_board: self.on_board.clone(),
            keymap_protocol: self.keymap_protocol,
            next_profile_hotkey: self.next_profile_hotkey.clone(),
            onboard: self.onboard.clone(),
            sleep_off: self.sleep_off,
            ..Config::for_model(model)
        }
    }

    fn can_adopt_protocol(&self) -> bool {
        self.keymap_protocol == 0 && self.profiles.iter().all(|p| p.keymap.is_empty())
    }

    pub fn can_add_keymaps(&self, other: &Config) -> bool {
        self.can_adopt_protocol() || (self.keymap_protocol >= NEW_KEYCODES_FROM) == (other.keymap_protocol >= NEW_KEYCODES_FROM)
    }

    /// Add keeps this PC's bindings. An imported keymap must never silently
    /// turn an ordinary key into a local macro or switch to the wrong profile.
    pub fn check_add(&self, other: &Config) -> Result<(), String> {
        if !self.can_add_keymaps(other) {
            return Ok(());
        }
        let ids: std::collections::HashSet<_> = self.profiles.iter().map(|p| &p.id).collect();
        let modern = other.keymap_protocol >= NEW_KEYCODES_FROM;
        let first_macro = if modern { 0x7700 } else { 0x5f12 };
        for p in other.profiles.iter().filter(|p| !ids.contains(&p.id)) {
            for &code in &p.keymap {
                let conflict = |key: String| {
                    format!("Can't add key profile “{}”. {key} has a different assignment on this PC. Leave Keyboard unchecked to add the other devices.", p.name)
                };
                // Modified, layer-tap and mod-tap keys all keep the usage
                // in the low byte. Mod-tap moved in VIA protocol 12.
                let usage = code & 0xff;
                let mod_tap = if modern { 0x2000..=0x3fff } else { 0x6000..=0x7fff };
                if (matches!(code, 0..=0x1fff | 0x4000..=0x4fff) || mod_tap.contains(&code)) && (0x68..=0x73).contains(&usage) {
                    let i = (usage - 0x68) as usize;
                    if self.kit_keys.get(i) != other.kit_keys.get(i) || self.switch_keys.get(i) != other.switch_keys.get(i) {
                        return Err(conflict(format!("F{}", 13 + i)));
                    }
                } else if (first_macro..first_macro + 32).contains(&code) {
                    let slot = (code - first_macro) as u8;
                    if self.onboard.get(&slot) != other.onboard.get(&slot) {
                        return Err(conflict(format!("Onboard macro M{slot}")));
                    }
                }
            }
        }
        Ok(())
    }

    /// Add the lighting presets and key profiles of `other` (the same keyboard)
    /// that this config lacks, without their shortcuts.
    pub fn add_from(&mut self, mut other: Config) {
        let compatible = self.can_add_keymaps(&other);
        add_items(&mut self.presets, other.presets, |p| (&p.id, &p.name), |p| (&mut p.id, &mut p.name));
        if compatible {
            // A new install may not have seen the board yet. Record the source
            // numbering so board_read can translate it on first connection.
            if self.can_adopt_protocol() {
                self.keymap_protocol = other.keymap_protocol;
            }
            other.profiles.iter_mut().for_each(|p| p.hotkey = None);
            add_items(&mut self.profiles, other.profiles, |p| (&p.id, &p.name), |p| (&mut p.id, &mut p.name));
        }
    }

    pub fn load(path: &Path) -> Self {
        let mut config: Config = crate::store::load(path);
        if config.normalize() {
            crate::store::generated_ids(path);
        }
        config
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        crate::store::save(path, self)
    }

    /// Repair anything the UI or a hand-edited file could get wrong.
    /// Returns true if a profile or preset received a new id.
    pub fn normalize(&mut self) -> bool {
        let mut generated = self.presets.is_empty() || self.profiles.is_empty();
        if self.presets.is_empty() {
            let fresh = Config::for_model(self.model);
            self.presets = fresh.presets;
        }
        for p in &mut self.presets {
            if !crate::store::valid_id(&p.id) {
                p.id = new_id();
                generated = true;
            }
            p.speed = p.speed.min(100);
            p.brightness = p.brightness.min(100);
            for c in [&mut p.color1, &mut p.color2] {
                if parse_color(c).is_none() {
                    *c = "#ffffff".into();
                }
            }
            p.keys.retain(|_, c| parse_color(c).is_some());
            for slot in &mut p.indicators {
                if slot.as_deref().is_some_and(|c| parse_color(c).is_none()) {
                    *slot = None;
                }
            }
        }
        if !self.presets.iter().any(|p| p.id == self.active) {
            self.active = self.presets[0].id.clone();
        }
        self.idle_off = self.idle_off.clamp(30, 3600);
        if self.profiles.is_empty() {
            self.profiles.push(KeyProfile::default());
        }
        for p in &mut self.profiles {
            if !crate::store::valid_id(&p.id) {
                p.id = new_id();
                generated = true;
            }
            if p.hotkey.as_deref().is_some_and(str::is_empty) {
                p.hotkey = None;
            }
        }
        if !self.profiles.iter().any(|p| p.id == self.active_profile) {
            self.active_profile = self.profiles[0].id.clone();
        }
        if self.next_profile_hotkey.as_deref().is_some_and(str::is_empty) {
            self.next_profile_hotkey = None;
        }
        self.kit_keys.resize(KIT_KEYS, None);
        self.switch_keys.resize(KIT_KEYS, None);
        // A key that switched to a deleted profile goes back to being a plain F13-F24.
        let ids: Vec<String> = self.profiles.iter().map(|p| p.id.clone()).collect();
        for key in &mut self.switch_keys {
            if key.as_ref().is_some_and(|k| k != NEXT_PROFILE && !ids.contains(k)) {
                *key = None;
            }
        }
        self.bindings.retain(|b| b.action != Action::Default);
        self.bindings.dedup_by_key(|b| b.usage);
        generated
    }

    pub fn uses_macros(&self) -> bool {
        !self.onboard.is_empty() || self.kit_keys.iter().any(Option::is_some)
            || self.bindings.iter().any(|b| matches!(&b.action, Action::Macro { id } if !id.is_empty()))
    }

    /// Forget deleted macros. Report whether the keyboard needs saving,
    /// without cloning its presets and keymaps for every edited macro.
    pub fn drop_missing_macros(&mut self, exists: impl Fn(&str) -> bool) -> bool {
        let before = self.onboard.len() + self.bindings.len();
        let mut changed = false;
        for k in &mut self.kit_keys {
            if k.as_deref().is_some_and(|id| !exists(id)) {
                *k = None;
                changed = true;
            }
        }
        self.onboard.retain(|_, id| exists(id));
        self.bindings.retain(|b| !matches!(&b.action, Action::Macro { id } if !id.is_empty() && !exists(id)));
        changed || self.onboard.len() + self.bindings.len() != before
    }

    pub fn active_preset(&self) -> &Preset {
        self.presets.iter().find(|p| p.id == self.active).unwrap_or(&self.presets[0])
    }

    pub fn active_key_profile(&self) -> &KeyProfile {
        self.profiles.iter().find(|p| p.id == self.active_profile).unwrap_or(&self.profiles[0])
    }

    /// Take in the keymap just read from the board: it may be on new firmware,
    /// and it's the newest copy of the profile it holds (VIA can edit it, and
    /// so can kit on another computer).
    pub fn board_read(&mut self, board: &[u16], protocol: u16) {
        let previous = self.keymap_protocol;
        self.keymap_protocol = protocol;
        for p in self.profiles.iter_mut().filter(|p| !p.keymap.is_empty()) {
            if previous != protocol {
                for (code, &default) in p.keymap.iter_mut().zip(board) {
                    *code = translate_keycode(*code, previous, protocol).unwrap_or(default);
                }
            }
            // Firmware can change the number of layers.
            p.keymap.truncate(board.len());
            let have = p.keymap.len();
            p.keymap.extend_from_slice(&board[have..]);
        }
        let on_board = self.on_board.clone();
        for p in &mut self.profiles {
            if p.id == on_board || p.keymap.is_empty() {
                p.keymap = board.to_vec();
            }
        }
    }

    /// A write can finish while an import or key edit is replacing the
    /// profile. Only a matching snapshot may make the board authoritative.
    pub fn mark_written(&mut self, id: &str, written: &[u16]) -> bool {
        if self.on_board == id || !self.profiles.iter().any(|p| p.id == id && p.keymap == written) {
            return false;
        }
        self.on_board = id.to_string();
        true
    }

    /// What has to change on a board holding `board` so it holds `keymap`.
    pub fn keymap_changes(board: &[u16], keymap: &[u16]) -> Vec<(usize, u16)> {
        if board.len() != keymap.len() {
            return vec![];
        }
        keymap.iter().zip(board).enumerate().filter(|(_, (new, old))| new != old).map(|(i, (new, _))| (i, *new)).collect()
    }
}

pub fn parse_color(s: &str) -> Option<[u8; 3]> {
    let hex = s.strip_prefix('#')?;
    if hex.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(hex, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

/// "#rrggbb" for a QMK hue and saturation at full value.
pub fn from_hue_sat([h, s]: [u8; 2]) -> String {
    let (h, s) = (h as f32 / 255.0 * 6.0, s as f32 / 255.0);
    let f = |n: f32| {
        let k = (n + h) % 6.0;
        1.0 - s * k.min(4.0 - k).clamp(0.0, 1.0)
    };
    let [r, g, b] = [f(5.0), f(3.0), f(1.0)].map(|v| (v * 255.0).round() as u8);
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// Hue and saturation on QMK's 0-255 scale (VIA colors carry no value).
pub fn to_hue_sat([r, g, b]: [u8; 3]) -> [u8; 2] {
    let (r, g, b) = (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let sat = if max > 0.0 { d / max } else { 0.0 };
    let hue = if d == 0.0 {
        0.0
    } else if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    } / 6.0;
    [(hue * 255.0).round() as u8, (sat * 255.0).round() as u8]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleep_off_defaults_on_and_survives_a_keyboard_change() {
        let old: Config = serde_json::from_str(r#"{"idleOff": 60}"#).unwrap();
        assert!(old.sleep_off);
        let off = Config { sleep_off: false, ..Config::default() };
        assert!(!off.with_model(Model::ProXTkl).sleep_off);
    }

    #[test]
    fn editing_a_macro_only_changes_bindings_when_a_target_disappears() {
        let mut config = Config::default();
        assert!(!config.uses_macros());
        config.kit_keys[1] = Some("keep".into());
        config.onboard.insert(3, "gone".into());
        config.bindings.push(Binding { usage: 4, action: Action::Macro { id: "gone".into() } });
        assert!(config.uses_macros());
        assert!(!config.drop_missing_macros(|_| true));
        assert!(config.drop_missing_macros(|id| id == "keep"));
        assert!(config.onboard.is_empty() && config.bindings.is_empty());
        assert_eq!(config.kit_keys[1].as_deref(), Some("keep"));
        assert!(config.drop_missing_macros(|_| false));
        assert!(!config.uses_macros());
    }

    #[test]
    fn adding_rejects_conflicting_bindings_only_for_keys_that_would_be_imported() {
        let mut here = Config { keymap_protocol: 13, ..Config::default() };
        here.kit_keys[0] = Some("local".into());
        here.switch_keys[11] = Some(NEXT_PROFILE.into());
        here.onboard.insert(1, "local".into());
        let mut file = Config { keymap_protocol: 13, ..Config::default() };
        file.profiles = vec![profile("new", &[4, 5, 6, 0x7700])];
        assert_eq!(here.check_add(&file), Ok(()));
        for (code, key) in [(0x68, "F13"), (0x0168, "F13"), (0x2268, "F13"), (0x4173, "F24"), (0x7701, "M1")] {
            file.profiles[0].keymap = vec![code];
            assert!(here.check_add(&file).unwrap_err().contains(key));
        }
        file.profiles[0].id = here.profiles[0].id.clone();
        assert!(here.check_add(&file).is_ok());
        file.profiles[0] = profile("new", &[0x5f13]);
        file.keymap_protocol = 9;
        assert!(here.check_add(&file).is_ok());
        here.keymap_protocol = 9;
        assert!(here.check_add(&file).unwrap_err().contains("M1"));
        file.onboard = here.onboard.clone();
        assert!(here.check_add(&file).is_ok());
        file.profiles[0].keymap = vec![0x6268];
        assert!(here.check_add(&file).unwrap_err().contains("F13"));
        file.profiles[0].keymap = vec![0x2268];
        assert!(here.check_add(&file).is_ok());
    }

    #[test]
    fn adding_to_an_unseen_board_keeps_the_source_numbering() {
        let mut fresh = Config::default();
        let mut file = Config { keymap_protocol: 13, ..with_profiles("b", "b", vec![profile("b", &[0x2268, 6])]) };
        file.kit_keys[0] = Some("remote".into());
        assert!(fresh.check_add(&file).unwrap_err().contains("F13"));
        file.profiles[0].keymap[0] = 0x5221;
        assert!(fresh.can_add_keymaps(&file));
        fresh.add_from(file);
        assert_eq!(fresh.keymap_protocol, 13);
        assert_eq!(keymap(&fresh, "b"), [0x5221, 6]);
        fresh.board_read(&[0x5101, 5], 9);
        assert_eq!(keymap(&fresh, "b"), [0x5101, 6]);
    }

    #[test]
    fn adding_keeps_what_is_here_and_skips_keymaps_in_other_numbering() {
        let mine = KeyProfile { hotkey: Some("Ctrl+1".into()), ..profile("a", &[1]) };
        let mut config = Config { keymap_protocol: 13, ..with_profiles("a", "a", vec![mine.clone()]) };
        let presets = config.presets.len();
        let theirs = KeyProfile { hotkey: Some("Ctrl+2".into()), ..profile("b", &[2]) };
        let mut other = Config { keymap_protocol: 13, ..with_profiles("b", "b", vec![theirs]) };
        other.presets.truncate(1);
        other.presets[0].name = "Theirs".into();

        let mut older = config.clone();
        let incompatible = Config { keymap_protocol: 9, ..other.clone() };
        assert!(!older.can_add_keymaps(&incompatible));
        older.add_from(incompatible);
        assert_eq!(older.profiles.len(), 1);

        config.add_from(other);
        assert_eq!(config.presets.len(), presets + 1);
        assert_eq!(config.profiles[0], mine);
        assert_eq!(config.profiles[1].id, "b");
        assert_eq!(config.profiles[1].hotkey, None);
    }

    fn profile(id: &str, keymap: &[u16]) -> KeyProfile {
        KeyProfile { id: id.into(), name: id.into(), keymap: keymap.to_vec(), hotkey: None }
    }

    fn with_profiles(on_board: &str, active: &str, profiles: Vec<KeyProfile>) -> Config {
        Config { profiles, active_profile: active.into(), on_board: on_board.into(), ..Config::default() }
    }

    fn keymap<'a>(c: &'a Config, id: &str) -> &'a [u16] {
        &c.profiles.iter().find(|p| p.id == id).unwrap().keymap
    }

    #[test]
    fn config_from_before_profiles_gets_one() {
        let c: Config = serde_json::from_str(r#"{"model":"nk65","kitKeys":["m1",null]}"#).unwrap();
        let mut c = c;
        c.normalize();
        assert_eq!(c.profiles.len(), 1);
        assert_eq!(c.active_profile, c.profiles[0].id);
        assert!(c.profiles[0].keymap.is_empty());
        assert_eq!(c.kit_keys.len(), KIT_KEYS);
        assert_eq!(c.switch_keys.len(), KIT_KEYS);
        assert_eq!(c.kit_keys[0].as_deref(), Some("m1"));
    }

    #[test]
    fn first_read_fills_empty_profiles() {
        let mut c = with_profiles("", "a", vec![profile("a", &[]), profile("b", &[]), profile("c", &[9, 9])]);
        c.board_read(&[1, 2], 13);
        assert_eq!(keymap(&c, "a"), [1, 2]);
        assert_eq!(keymap(&c, "b"), [1, 2]);
        assert_eq!(keymap(&c, "c"), [9, 9]);
        assert_eq!(c.keymap_protocol, 13);
    }

    #[test]
    fn an_old_write_cannot_make_a_replacement_profile_read_the_old_keys() {
        let mut config = with_profiles("", "a", vec![profile("a", &[4, 5])]);
        let written = config.active_key_profile().keymap.clone();
        config.profiles[0].keymap = vec![6, 7];
        assert!(!config.mark_written("a", &written));
        config.board_read(&written, 13);
        assert_eq!(config.active_key_profile().keymap, [6, 7]);
        assert!(config.mark_written("a", &[6, 7]));
        assert!(!config.mark_written("a", &[6, 7]));
        assert_eq!(config.on_board, "a");
    }

    #[test]
    fn board_edits_go_to_the_profile_it_holds() {
        let mut c = with_profiles("a", "a", vec![profile("a", &[1, 2]), profile("b", &[3, 4])]);
        c.board_read(&[1, 5], 13);
        assert_eq!(keymap(&c, "a"), [1, 5]);
        assert_eq!(keymap(&c, "b"), [3, 4]);
        // Switched while the board was unplugged: kit's copy of the new one stands.
        let mut c = with_profiles("a", "b", vec![profile("a", &[1, 2]), profile("b", &[3, 4])]);
        c.board_read(&[1, 5], 13);
        assert_eq!(keymap(&c, "a"), [1, 5]);
        assert_eq!(keymap(&c, "b"), [3, 4]);
        // A write that never finished left half of each on the board: keep both copies.
        let mut c = with_profiles("", "b", vec![profile("a", &[1, 2]), profile("b", &[3, 4])]);
        c.board_read(&[3, 2], 13);
        assert_eq!(keymap(&c, "a"), [1, 2]);
        assert_eq!(keymap(&c, "b"), [3, 4]);
    }

    #[test]
    fn new_firmware_translates_every_profile() {
        let (mo1_old, mo1_new) = (0x5101, 0x5221);
        let mut c = with_profiles("", "a", vec![profile("a", &[4, mo1_old]), profile("b", &[mo1_old, 5])]);
        c.keymap_protocol = 9;
        c.board_read(&[0x29, 0x2a], 13);
        assert_eq!(keymap(&c, "a"), [4, mo1_new]);
        assert_eq!(keymap(&c, "b"), [mo1_new, 5]);
        // Already translated: left alone.
        c.board_read(&[0x29, 0x2a], 13);
        assert_eq!(keymap(&c, "a"), [4, mo1_new]);
    }

    #[test]
    fn old_firmware_gets_no_new_keycodes() {
        let mut c = with_profiles("", "a", vec![profile("a", &[4, 0x5221]), profile("b", &[0x5221, 5])]);
        c.keymap_protocol = 13;
        c.board_read(&[0x29, 0x5101], 9);
        assert_eq!(keymap(&c, "a"), [4, 0x5101]);
        assert_eq!(keymap(&c, "b"), [0x29, 5]);
    }

    #[test]
    fn changing_keyboard_keeps_key_profiles() {
        let mut c = with_profiles("b", "b", vec![profile("a", &[1]), profile("b", &[2])]);
        c.switch_keys[0] = Some("a".into());
        c.kit_keys[1] = Some("m1".into());
        let tkl = c.with_model(Model::ProXTkl);
        assert_eq!(tkl.model, Model::ProXTkl);
        assert_ne!(tkl.presets, c.presets);
        let back = tkl.with_model(Model::Nk65);
        assert_eq!(back.profiles, c.profiles);
        assert_eq!(back.active_profile, "b");
        assert_eq!(back.on_board, "b");
        assert_eq!(back.switch_keys, c.switch_keys);
        assert_eq!(back.kit_keys, c.kit_keys);
    }

    #[test]
    fn layer_count_change_keeps_keymaps_usable() {
        let mut c = with_profiles("", "a", vec![profile("a", &[1, 2, 3, 4]), profile("b", &[1])]);
        c.board_read(&[7, 8, 9], 13);
        assert_eq!(keymap(&c, "a"), [1, 2, 3]);
        assert_eq!(keymap(&c, "b"), [1, 8, 9]);
    }

    #[test]
    fn only_differing_keys_are_written() {
        assert_eq!(Config::keymap_changes(&[1, 2, 3], &[1, 9, 3]), [(1, 9)]);
        assert!(Config::keymap_changes(&[1, 2], &[1, 2]).is_empty());
        assert!(Config::keymap_changes(&[1, 2], &[1]).is_empty());
    }

    #[test]
    fn switch_keys_drop_deleted_profiles() {
        let mut c = with_profiles("", "a", vec![profile("a", &[])]);
        c.switch_keys = vec![Some("gone".into()), Some(NEXT_PROFILE.into()), Some("a".into())];
        c.active_profile = "gone".into();
        c.normalize();
        assert_eq!(c.switch_keys[..3], [None, Some(NEXT_PROFILE.to_string()), Some("a".to_string())]);
        assert_eq!(c.active_profile, "a");
    }

    #[test]
    fn hue_sat() {
        assert_eq!(to_hue_sat([255, 0, 0]), [0, 255]);
        assert_eq!(to_hue_sat([0, 255, 0]), [85, 255]);
        assert_eq!(to_hue_sat([255, 255, 255]), [0, 0]);
        assert_eq!(parse_color("#ff8000"), Some([255, 128, 0]));
        assert_eq!(parse_color("ff8000"), None);
        assert_eq!(from_hue_sat([0, 255]), "#ff0000");
        assert_eq!(from_hue_sat([0, 0]), "#ffffff");
        for c in ["#ff0000", "#00ff00", "#ffb3d1", "#4a6cff"] {
            let back = from_hue_sat(to_hue_sat(parse_color(c).unwrap()));
            let [a, b] = [parse_color(c).unwrap(), parse_color(&back).unwrap()];
            // Only hue and saturation survive; a full-value color comes back close.
            assert!(a.iter().zip(b).all(|(x, y)| (*x as i16 - y as i16).abs() <= 3), "{c} -> {back}");
        }
    }
}
