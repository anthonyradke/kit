//! App-wide keyboard state and the operations that change it.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use super::config::{from_hue_sat, Config, Model, Preset, KIT_KEYS, NEXT_PROFILE};
use super::device::{self, Cmd};
use crate::mouse::config::{Action, Macro, PlayMode, Step};
use crate::mouse::{hotkeys, input};
use crate::tray;

/// Windows gives sleep notifications about two seconds.
const LIGHTS_OUT_WAIT: Duration = Duration::from_secs(1);

pub struct Shared {
    pub core: Mutex<Config>,
    pub status: Mutex<device::Status>,
    /// The keyboard chosen in setup.
    pub model: Mutex<Option<Model>>,
    pub tx: Sender<Cmd>,
    previewing: AtomicBool,
    pub config_path: PathBuf,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UiState {
    pub config: Config,
    pub status: device::Status,
    pub config_path: String,
}

pub fn init(app: &AppHandle, model: Option<Model>) -> tauri::Result<()> {
    let config_path = app.path().app_config_dir()?.join("keyboard.json");
    let mut config = Config::load(&config_path);
    if let Some(m) = model {
        if m != config.model {
            config = config.with_model(m);
            crate::store::generated_ids(&config_path);
        }
    }
    let (tx, rx) = std::sync::mpsc::channel();
    app.manage(Shared {
        core: Mutex::new(config),
        status: Mutex::new(device::Status::default()),
        model: Mutex::new(model),
        tx,
        previewing: AtomicBool::new(false),
        config_path,
    });
    device::spawn(app.clone(), rx, model);
    apply(app, false);
    sync_hook(app);
    sync_macros(app);
    hotkeys::register(app);
    Ok(())
}

pub fn ui_state(app: &AppHandle) -> UiState {
    let shared = app.state::<Shared>();
    let config = shared.core.lock().unwrap().clone();
    let status = shared.status.lock().unwrap().clone();
    UiState { config, status, config_path: shared.config_path.display().to_string() }
}

pub fn emit_state(app: &AppHandle) {
    if app.get_webview_window("main").is_some() {
        let _ = app.emit("keyboard-state", ui_state(app));
    }
}

pub fn model(app: &AppHandle) -> Option<Model> {
    *app.state::<Shared>().model.lock().unwrap()
}

fn save(shared: &Shared, config: &Config) {
    if let Err(e) = config.save(&shared.config_path) {
        log::error!("failed to save keyboard.json: {e}");
    }
}

/// Send the active lighting to the keyboard.
fn apply(app: &AppHandle, store: bool) {
    let shared = app.state::<Shared>();
    let (preset, idle_off) = {
        let config = shared.core.lock().unwrap();
        (config.active_preset().clone(), config.idle_off)
    };
    let _ = shared.tx.send(Cmd::Apply { preset: Box::new(preset), idle_off, save: store });
    shared.previewing.store(false, Ordering::Relaxed);
}

/// Show `preset` without storing it (slider drags on the NK65).
pub fn preview(app: &AppHandle, preset: Preset) {
    let shared = app.state::<Shared>();
    let config = shared.core.lock().unwrap();
    if preset.id != config.active {
        return;
    }
    let _ = shared.tx.send(Cmd::Apply { preset: Box::new(preset), idle_off: config.idle_off, save: false });
    shared.previewing.store(true, Ordering::Relaxed);
}

pub fn end_preview(app: &AppHandle) {
    if app.state::<Shared>().previewing.load(Ordering::Relaxed) {
        apply(app, false);
    }
}

pub fn activate(app: &AppHandle, id: &str) {
    if let Err(err) = select(app, None, Some(id)) {
        log::warn!("couldn't switch lighting: {err}");
    }
    tray::refresh(app);
}

pub fn activate_profile(app: &AppHandle, id: &str) {
    if let Err(err) = select(app, Some(id), None) {
        log::warn!("couldn't switch key profile: {err}");
    }
    tray::refresh(app);
}

/// A loadout can change both selections in one write and one window event.
pub fn select(app: &AppHandle, keys: Option<&str>, lighting: Option<&str>) -> Result<(), String> {
    let shared = app.state::<Shared>();
    if shared.status.lock().unwrap().firmware_pending() {
        return Err("Finish the keyboard firmware update or restore first.".into());
    }
    {
        let mut config = shared.core.lock().unwrap();
        if keys.is_some_and(|id| !config.profiles.iter().any(|p| p.id == id)) {
            return Err("The keyboard profile is missing.".into());
        }
        if lighting.is_some_and(|id| !config.presets.iter().any(|p| p.id == id)) {
            return Err("The lighting preset is missing.".into());
        }
        let old_keys = config.active_profile.clone();
        let old_lighting = config.active.clone();
        if let Some(id) = keys {
            config.active_profile = id.into();
        }
        if let Some(id) = lighting {
            config.active = id.into();
        }
        if let Err(err) = config.save(&shared.config_path) {
            config.active_profile = old_keys;
            config.active = old_lighting;
            return Err(format!("Keyboard settings: {err}"));
        }
        if config.active_profile != old_keys {
            // A toggle might lose the only key that can stop it.
            crate::mouse::exec::cancel_all(app);
            let _ = shared.tx.send(Cmd::SyncKeymap);
        }
    }
    if lighting.is_some() {
        apply(app, true);
    }
    emit_state(app);
    Ok(())
}

pub fn next_profile(app: &AppHandle) {
    let next = {
        let shared = app.state::<Shared>();
        let config = shared.core.lock().unwrap();
        let i = config.profiles.iter().position(|p| p.id == config.active_profile).unwrap_or(0);
        config.profiles[(i + 1) % config.profiles.len()].id.clone()
    };
    activate_profile(app, &next);
}

/// Nobody's at the PC (or they're back): the NK65's lights follow, if that's
/// turned on. Waits for the board, because Windows is about to sleep.
pub fn pc_away(app: &AppHandle, away: bool) {
    let shared = app.state::<Shared>();
    let out = away && shared.core.lock().unwrap().sleep_off;
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    if shared.tx.send(Cmd::LightsOut(out, done_tx)).is_ok() {
        let _ = done_rx.recv_timeout(LIGHTS_OUT_WAIT);
    }
}

/// Setup picked a different keyboard (or none).
pub fn set_model(app: &AppHandle, model: Option<Model>) {
    crate::mouse::exec::cancel_all(app);
    {
        let shared = app.state::<Shared>();
        *shared.model.lock().unwrap() = model;
        if let Some(m) = model {
            let mut config = shared.core.lock().unwrap();
            if config.model != m {
                *config = config.with_model(m);
                crate::store::generated_ids(&shared.config_path);
                save(&shared, &config);
            }
        }
        let _ = shared.tx.send(Cmd::Model(model));
    }
    apply(app, true);
    sync_hook(app);
    sync_macros(app);
    hotkeys::register(app);
    tray::refresh(app);
    emit_state(app);
}

/// Replace the whole config (the UI saves this way) and apply what changed.
pub fn update_config(app: &AppHandle, mut config: Config) -> Result<(), String> {
    if config.uses_macros() {
        let ids = macro_ids(app);
        config.drop_missing_macros(|id| ids.contains(id));
    }
    let (lighting_changed, menu_changed, bindings_changed, onboard_changed, shortcuts_changed) = {
        let shared = app.state::<Shared>();
        let mut core = shared.core.lock().unwrap();
        // Only `activate` switches presets, so a save racing a tray click can't undo it.
        config.active = core.active.clone();
        config.active_profile = core.active_profile.clone();
        config.on_board = core.on_board.clone();
        config.keymap_protocol = core.keymap_protocol;
        config.model = core.model;
        config.adopted = core.adopted;
        // Keymaps change through `set_keys`; this copy may predate a key write.
        let keymaps: std::collections::HashMap<_, _> = core.profiles.iter().map(|p| (&p.id, &p.keymap)).collect();
        for p in &mut config.profiles {
            if let Some(old) = keymaps.get(&p.id) {
                p.keymap.clone_from(old);
            }
        }
        config.normalize();
        config.save(&shared.config_path).map_err(|e| format!("Keyboard settings: {e}"))?;
        let keymap_changed = core.active_key_profile().keymap != config.active_key_profile().keymap;
        if keymap_changed {
            let _ = shared.tx.send(Cmd::SyncKeymap);
        }
        // An intermediate preview can be on the board even when the slider
        // ends up back at its starting value.
        let lighting_changed = shared.previewing.load(Ordering::Relaxed)
            || core.active_preset() != config.active_preset() || core.idle_off != config.idle_off;
        let menu_changed = tray_entries(&core) != tray_entries(&config);
        let bindings_changed = core.bindings != config.bindings || core.kit_keys != config.kit_keys || core.switch_keys != config.switch_keys;
        let onboard_changed = core.onboard != config.onboard;
        let shortcuts_changed = menu_changed || core.next_profile_hotkey != config.next_profile_hotkey
            || core.profiles.iter().map(|p| &p.hotkey).ne(config.profiles.iter().map(|p| &p.hotkey));
        if bindings_changed || keymap_changed {
            crate::mouse::exec::cancel_all(app);
        }
        *core = config;
        (lighting_changed, menu_changed, bindings_changed, onboard_changed, shortcuts_changed)
    };
    if lighting_changed {
        apply(app, true);
    }
    if bindings_changed {
        sync_hook(app);
    }
    if onboard_changed {
        sync_macros(app);
    }
    if shortcuts_changed {
        hotkeys::register(app);
    }
    if menu_changed {
        tray::refresh(app);
    }
    Ok(())
}

/// Take in a settings file made for this keyboard: its config, or what it adds
/// to the one here. Unlike a UI save this does bring keymaps in.
pub fn import(app: &AppHandle, mut config: Config, replace: bool) -> Result<(), String> {
    let ids = macro_ids(app);
    {
        let shared = app.state::<Shared>();
        let mut core = shared.core.lock().unwrap();
        if replace {
            // The board still holds the old keymap: reading it back mustn't undo this.
            config.on_board.clear();
            config.adopted |= core.adopted;
        } else {
            let mut merged = core.clone();
            merged.add_from(config);
            config = merged;
        }
        config.normalize();
        config.drop_missing_macros(|id| ids.contains(id));
        config.save(&shared.config_path).map_err(|e| format!("Keyboard settings: {e}"))?;
        if replace {
            crate::mouse::exec::cancel_all(app);
        }
        *core = config;
        // Through a board read: the file may be from before a firmware change.
        let _ = shared.tx.send(Cmd::TakeInKeymap);
    }
    apply(app, true);
    sync_hook(app);
    sync_macros(app);
    hotkeys::register(app);
    tray::refresh(app);
    emit_state(app);
    Ok(())
}

/// The first time kit sees an NK65, keep the lighting it already has (set in
/// VIA) as a preset and make it the active one. Returns true if it did.
pub fn adopt_board_lighting(app: &AppHandle, kind: via::Lighting, values: &BTreeMap<u8, [u8; 2]>) -> bool {
    use via::Value;
    let get = |v: Value| values.get(&(v as u8)).copied();
    {
        let shared = app.state::<Shared>();
        let mut config = shared.core.lock().unwrap();
        if config.adopted {
            return false;
        }
        config.adopted = true;
        let (Some(b), Some(e), Some(sp), Some(c1)) = (get(Value::Brightness), get(Value::Effect), get(Value::Speed), get(Value::Color1)) else {
            save(&shared, &config);
            return false;
        };
        let speed_max = if kind == via::Lighting::Wilba { 3 } else { 255 };
        let mut p = Preset {
            name: "From the keyboard".into(),
            effect: e[0] as u16,
            brightness: ((b[0] as u16 * 100 + 127) / 255) as u8,
            speed: ((sp[0] as u16 * 100 + speed_max / 2) / speed_max).min(100) as u8,
            color1: from_hue_sat(c1),
            color2: get(Value::Color2).map(from_hue_sat).unwrap_or_else(|| from_hue_sat(c1)),
            ..Preset::default()
        };
        let slots = [(Value::CapsOn, Value::CapsColor), (Value::Layer1On, Value::Layer1Color), (Value::Layer2On, Value::Layer2Color), (Value::Layer3On, Value::Layer3Color)];
        for (i, (on, color)) in slots.into_iter().enumerate() {
            if get(on).is_some_and(|v| v[0] != 255) {
                p.indicators[i] = get(color).map(from_hue_sat);
            }
        }
        config.active = p.id.clone();
        config.presets.insert(0, p);
        save(&shared, &config);
    }
    apply(app, false);
    tray::refresh(app);
    emit_state(app);
    true
}

pub fn send(app: &AppHandle, cmd: Cmd) {
    let _ = app.state::<Shared>().tx.send(cmd);
}

/// Change keys of a profile, by keymap index. The active one goes on the board too.
pub fn set_keys(app: &AppHandle, profile: &str, keys: &[(usize, u16)]) -> Result<(), String> {
    let shared = app.state::<Shared>();
    if *shared.model.lock().unwrap() != Some(Model::Nk65) || shared.status.lock().unwrap().firmware_pending() {
        return Err("The keyboard isn't ready for key changes.".into());
    }
    let mut config = shared.core.lock().unwrap();
    let index = config.profiles.iter().position(|p| p.id == profile).ok_or("The key profile is missing.")?;
    let map = &mut config.profiles[index].keymap;
    if keys.iter().any(|&(i, _)| i >= map.len()) {
        return Err("The keyboard layout has changed.".into());
    }
    let previous = map.clone();
    for &(i, code) in keys {
        map[i] = code;
    }
    if *map == previous {
        return Ok(());
    }
    // The board's copy is older now, so reading it back mustn't undo this.
    let on_board = config.on_board.clone();
    if config.on_board == profile {
        config.on_board.clear();
    }
    if let Err(err) = config.save(&shared.config_path) {
        config.on_board = on_board;
        config.profiles[index].keymap = previous;
        return Err(format!("Keyboard settings: {err}"));
    }
    if config.active_profile == profile {
        crate::mouse::exec::cancel_all(app);
        let _ = shared.tx.send(Cmd::SyncKeymap);
    }
    Ok(())
}

/// Take in the keymap the worker just read from the board.
pub fn board_read(app: &AppHandle, keymap: &[u16], protocol: u16) {
    let changed = {
        let shared = app.state::<Shared>();
        let mut config = shared.core.lock().unwrap();
        let before = config.clone();
        config.board_read(keymap, protocol);
        let changed = *config != before;
        if changed {
            save(&shared, &config);
        }
        changed
    };
    if changed {
        emit_state(app);
    }
}

/// The profile the board should hold: its id and keymap.
pub fn active_keymap(app: &AppHandle) -> (String, Vec<u16>) {
    let shared = app.state::<Shared>();
    let config = shared.core.lock().unwrap();
    let p = config.active_key_profile();
    (p.id.clone(), p.keymap.clone())
}

/// Do not let a partial hardware write look like an intentional edit to
/// the old profile on the next startup. Persist the marker first.
pub fn set_on_board(app: &AppHandle, id: &str) -> std::io::Result<()> {
    let shared = app.state::<Shared>();
    let mut config = shared.core.lock().unwrap();
    save_board_marker(&mut config, &shared.config_path, id)
}

fn save_board_marker(config: &mut Config, path: &std::path::Path, id: &str) -> std::io::Result<()> {
    if config.on_board != id {
        let previous = std::mem::replace(&mut config.on_board, id.to_string());
        if let Err(error) = config.save(path) {
            config.on_board = previous;
            return Err(error);
        }
    }
    Ok(())
}

#[test]
fn a_rejected_hardware_write_marker_keeps_the_last_complete_profile() {
    let mut config = Config { on_board: "old".into(), ..Default::default() };
    let path = std::env::temp_dir().join(format!("kit-marker-{}.json", crate::mouse::config::new_id()));
    config.save(&path).unwrap();
    assert!(save_board_marker(&mut config, &path.join("bad.json"), "").is_err());
    assert_eq!(config.on_board, "old");
    assert_eq!(Config::load(&path).on_board, "old");
    save_board_marker(&mut config, &path, "").unwrap();
    assert_eq!(Config::load(&path).on_board, "");
    std::fs::remove_file(path).unwrap();
}

pub fn keymap_written(app: &AppHandle, id: &str, keymap: &[u16]) {
    let shared = app.state::<Shared>();
    let mut config = shared.core.lock().unwrap();
    if config.mark_written(id, keymap) {
        save(&shared, &config);
    }
}

/// The hotkeys of the NK65's profiles, as (shortcut, profile id or None for next, name).
pub fn hotkeys(app: &AppHandle) -> Vec<(String, Option<String>, String)> {
    let Some(shared) = app.try_state::<Shared>() else { return vec![] };
    if *shared.model.lock().unwrap() != Some(Model::Nk65) {
        return vec![];
    }
    let config = shared.core.lock().unwrap();
    let mut v: Vec<_> =
        config.profiles.iter().filter_map(|p| p.hotkey.clone().map(|h| (h, Some(p.id.clone()), format!("{} (keyboard)", p.name)))).collect();
    if let Some(h) = config.next_profile_hotkey.clone() {
        v.push((h, None, "Next keyboard profile".into()));
    }
    v
}

/// Mouse macros were edited or deleted: drop stale bindings, rewrite onboard copies.
pub fn macros_changed(app: &AppHandle) {
    let shared = app.state::<Shared>();
    if !shared.core.lock().unwrap().uses_macros() {
        return;
    }
    let ids = macro_ids(app);
    let (changed, sync) = {
        let mut config = shared.core.lock().unwrap();
        let sync = !config.onboard.is_empty();
        let changed = config.drop_missing_macros(|id| ids.contains(id));
        if changed {
            save(&shared, &config);
        }
        (changed, sync)
    };
    if sync {
        sync_macros(app);
    }
    if changed {
        sync_hook(app);
        emit_state(app);
    }
}

fn macro_ids(app: &AppHandle) -> HashSet<String> {
    let shared = app.state::<crate::mouse::state::Shared>();
    let core = shared.core.lock().unwrap();
    core.config.macros.iter().map(|m| m.id.clone()).collect()
}

/// Tell the input hook which physical keys kit handles.
fn sync_hook(app: &AppHandle) {
    let keys: Vec<(u16, bool)> = {
        let shared = app.state::<Shared>();
        let config = shared.core.lock().unwrap();
        let model = *shared.model.lock().unwrap();
        match model {
            Some(Model::ProXTkl) => config.bindings.iter().filter_map(|b| via::usage::to_scan(b.usage)).collect(),
            Some(Model::Nk65) => (0..KIT_KEYS)
                .filter(|&i| config.kit_keys[i].is_some() || config.switch_keys[i].is_some())
                .filter_map(|i| via::usage::to_scan(via::usage::F13 + i as u8))
                .collect(),
            None => vec![],
        }
    };
    input::set_key_bindings(&keys);
}

/// What a key the hook caught should do.
pub fn key_action(app: &AppHandle, scan: u16, ext: bool) -> Option<Action> {
    let usage = via::usage::from_scan(scan, ext)?;
    let shared = app.state::<Shared>();
    let config = shared.core.lock().unwrap();
    let model = *shared.model.lock().unwrap();
    match model {
        Some(Model::ProXTkl) => config.bindings.iter().find(|b| b.usage == usage).map(|b| b.action.clone()),
        Some(Model::Nk65) => {
            let i = usage.checked_sub(via::usage::F13)? as usize;
            if let Some(target) = config.switch_keys.get(i)? {
                return Some(if target == NEXT_PROFILE { Action::NextKeyProfile } else { Action::KeyProfile { id: target.clone() } });
            }
            let id = config.kit_keys.get(i)?.clone()?;
            Some(Action::Macro { id })
        }
        None => None,
    }
}

/// Write the macros kit keeps in the NK65's onboard slots.
fn sync_macros(app: &AppHandle) {
    let shared = app.state::<Shared>();
    if *shared.model.lock().unwrap() != Some(Model::Nk65) {
        return;
    }
    let slots = shared.core.lock().unwrap().onboard.clone();
    if slots.is_empty() {
        // The worker may still be holding a write for a disconnected board.
        let _ = shared.tx.send(Cmd::Macros(BTreeMap::new()));
        return;
    }
    let owned: BTreeMap<u8, Vec<u8>> = {
        let mouse = app.state::<crate::mouse::state::Shared>();
        let core = mouse.core.lock().unwrap();
        slots.into_iter()
            .filter_map(|(slot, id)| core.config.macro_by_id(&id).map(|m| (slot, encode_onboard(m))))
            .collect()
    };
    let _ = shared.tx.send(Cmd::Macros(owned));
}

/// A kit macro as an onboard macro: keys and waits only (the board can't
/// click), played `repeat` times per press.
pub fn encode_onboard(m: &Macro) -> Vec<u8> {
    use via::macros::Action as A;
    let once: Vec<A> = m
        .steps
        .iter()
        .filter_map(|s| match s {
            Step::Key { key, down } => {
                let usage = via::usage::from_scan(key.scan, key.ext)? as u16;
                Some(if *down { A::Down(usage) } else { A::Up(usage) })
            }
            Step::Delay { ms } => Some(A::Delay(*ms)),
            Step::Mouse { .. } => None,
        })
        .collect();
    let times = if m.mode == PlayMode::Once { m.repeat.clamp(1, 50) } else { 1 };
    let mut all = Vec::new();
    for _ in 0..times {
        all.extend(once.iter().cloned());
    }
    // Plain typing goes back in as text, a sixth of the size.
    via::macros::encode(&via::macros::as_text(&all))
}

/// Hand the PRO X TKL's lights back before kit exits.
pub fn release(app: &AppHandle) {
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    if app.state::<Shared>().tx.send(Cmd::Release(done_tx)).is_ok() {
        let _ = done_rx.recv_timeout(Duration::from_secs(2));
    }
}

/// What the tray menu shows: the active preset and profile, and every one's name.
fn tray_entries(config: &Config) -> (&str, &str, Vec<(&str, &str)>) {
    let presets = config.presets.iter().map(|p| (p.id.as_str(), p.name.as_str()));
    let profiles = config.profiles.iter().map(|p| (p.id.as_str(), p.name.as_str()));
    (&config.active, &config.active_profile, presets.chain(profiles).collect())
}
