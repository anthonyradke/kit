//! App-wide state and the operations that change it.

use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use super::config::{Band, Config, Preset, Tone};
use super::{audio, device, mic_test};
use crate::store::Update;
use crate::tray;

pub struct Shared {
    pub core: Mutex<Config>,
    pub headset: Mutex<device::Status>,
    pub audio: Mutex<audio::Status>,
    pub mic_test: mic_test::MicTest,
    pub headset_tx: Sender<device::Cmd>,
    pub audio_tx: Sender<audio::Cmd>,
    effects: Mutex<Effects>,
    pub config_path: PathBuf,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UiState {
    pub config: Config,
    pub headset: device::Status,
    pub audio: audio::Status,
    pub effect_error: Option<String>,
    pub config_path: String,
}

pub fn init(app: &AppHandle) -> tauri::Result<()> {
    let config_path = app.path().app_config_dir()?.join("headset.json");
    let config = Config::load(&config_path);
    // Threads are started after `manage` so they can always reach the state.
    let (headset_tx, headset_rx) = std::sync::mpsc::channel();
    let (audio_tx, audio_rx) = std::sync::mpsc::channel();
    app.manage(Shared {
        core: Mutex::new(config),
        headset: Mutex::new(device::Status::default()),
        audio: Mutex::new(audio::Status::default()),
        mic_test: mic_test::MicTest::default(),
        headset_tx,
        audio_tx,
        effects: Mutex::default(),
        config_path,
    });
    device::spawn(app.clone(), headset_rx);
    // The audio worker scans on startup. Avoid queuing a second scan.
    apply_changes(app, Changes { hardware: true, eq: true, mic: true, ..Default::default() });
    audio::spawn(app.clone(), audio_rx);
    Ok(())
}

pub fn ui_state(app: &AppHandle) -> UiState {
    let shared = app.state::<Shared>();
    let config = shared.core.lock().unwrap().clone();
    let headset = shared.headset.lock().unwrap().clone();
    let audio = shared.audio.lock().unwrap().clone();
    let effect_error = shared.effects.lock().unwrap().error();
    UiState { config, headset, audio, effect_error, config_path: shared.config_path.display().to_string() }
}

pub fn emit_state(app: &AppHandle) {
    if app.get_webview_window("main").is_some() {
        let _ = app.emit("headset-state", ui_state(app));
    }
}

#[derive(Debug, Default, PartialEq)]
struct Changes {
    hardware: bool,
    eq: bool,
    mic: bool,
    finish_preview: bool,
}

impl Changes {
    fn between(old: &Config, new: &Config) -> Self {
        let (a, b) = (&old.headset, &new.headset);
        let (before, after) = (old.active_preset(), new.active_preset());
        Self {
            hardware: a.mic_led != b.mic_led || a.mic_volume != b.mic_volume || a.sidetone != b.sidetone
                || a.volume_limiter != b.volume_limiter || a.auto_off != b.auto_off,
            eq: a.preamp != b.preamp || before.bands != after.bands || before.tone != after.tone,
            mic: old.mic != new.mic,
            finish_preview: false,
        }
    }
}

// Saving the file and updating Windows can fail independently. Remember
// which effect still needs its settings even after the file is up to date.
#[derive(Default)]
struct EffectWrite {
    retry: bool,
    error: Option<String>,
}

impl EffectWrite {
    fn apply(&mut self, name: &str, installed: Option<bool>, write: impl FnOnce() -> sysaudio::Result<()>) {
        match write() {
            Ok(()) => *self = Self::default(),
            Err(e) => {
                // A missing registry key is normal without the effects.
                // On startup the first endpoint scan is still in flight.
                self.retry = installed != Some(false);
                if installed == Some(true) {
                    let message = format!("Couldn't apply {name} in Windows. Your settings are saved. {e}");
                    crate::logging::set_error(&mut self.error, "headset", message);
                } else {
                    self.error = None;
                }
            }
        }
    }
}

#[derive(Default)]
struct Effects {
    eq: EffectWrite,
    mic: EffectWrite,
    previewing: bool,
}

impl Effects {
    fn error(&self) -> Option<String> {
        self.eq.error.as_ref().or(self.mic.error.as_ref()).cloned()
    }

    fn needs_eq(&self, changes: &Changes) -> bool {
        changes.eq || if self.previewing { changes.finish_preview } else { self.eq.retry }
    }
}

// Startup and audio repair must reapply everything even if the preferences
// didn't change. Editing a preset name shouldn't touch any audio endpoint.
pub fn apply(app: &AppHandle) {
    apply_changes(app, Changes { hardware: true, eq: true, mic: true, ..Default::default() });
    let _ = app.state::<Shared>().audio_tx.send(audio::Cmd::Refresh);
}

fn apply_changes(app: &AppHandle, changes: Changes) {
    let shared = app.state::<Shared>();
    if !crate::setup::devices(app).headset {
        let _ = shared.headset_tx.send(device::Cmd::Disable);
        return;
    }
    let mut effects = shared.effects.lock().unwrap();
    let eq = effects.needs_eq(&changes);
    let (hardware, mic, preset) = {
        let c = shared.core.lock().unwrap();
        (
            changes.hardware.then(|| c.headset.clone()),
            (changes.mic || effects.mic.retry).then(|| c.mic.clone()),
            eq.then(|| (c.active_preset().clone(), c.headset.preamp)),
        )
    };
    if let Some(settings) = hardware {
        let _ = shared.headset_tx.send(device::Cmd::Apply(settings));
    }
    if preset.is_none() && mic.is_none() {
        return;
    }
    let before = effects.error();
    let (eq_installed, mic_installed) = {
        let s = shared.audio.lock().unwrap();
        (s.scanned.then_some(s.eq_apo_installed), s.scanned.then_some(s.apo_installed))
    };
    // A drag can end back at its starting point. Restore the saved curve
    // even then, since the last preview may have been different.
    if let Some((p, preamp)) = preset {
        effects.eq.apply("the EQ", eq_installed, || sysaudio::apo::set_headset_eq(true, &p.to_curve(preamp).to_string()));
        effects.previewing = false;
    }
    if let Some(m) = mic {
        effects.mic.apply("noise suppression", mic_installed, || sysaudio::apo::set_mic_settings(m.denoise, m.strength as u32));
    }
    let error = effects.error();
    drop(effects);
    if error != before {
        let _ = app.emit("audio-write-error", error);
    }
}

pub fn retry_effects(app: &AppHandle) {
    let shared = app.state::<Shared>();
    let effects = shared.effects.lock().unwrap();
    if effects.eq.retry || effects.mic.retry {
        drop(effects);
        apply_changes(app, Changes::default());
    }
}

pub fn end_preview(app: &AppHandle) {
    if app.state::<Shared>().effects.lock().unwrap().previewing {
        apply_changes(app, Changes { finish_preview: true, ..Default::default() });
    }
}

pub fn activate(app: &AppHandle, id: &str) {
    if let Err(err) = select_preset(app, id) {
        log::warn!("couldn't switch EQ: {err}");
    }
    tray::refresh(app);
}

pub fn select_preset(app: &AppHandle, id: &str) -> Result<(), String> {
    {
        let shared = app.state::<Shared>();
        let mut config = shared.core.lock().unwrap();
        if !config.presets.iter().any(|p| p.id == id) {
            return Err("The EQ preset is missing.".into());
        }
        let previous = std::mem::replace(&mut config.active, id.to_string());
        if let Err(err) = config.save(&shared.config_path) {
            config.active = previous;
            return Err(format!("Headset settings: {err}"));
        }
    }
    apply_changes(app, Changes { eq: true, ..Default::default() });
    emit_state(app);
    Ok(())
}

pub fn set_denoise(app: &AppHandle, on: bool) {
    if !crate::setup::devices(app).headset {
        return;
    }
    let shared = app.state::<Shared>();
    {
        let mut config = shared.core.lock().unwrap();
        let old = std::mem::replace(&mut config.mic.denoise, on);
        if let Err(err) = config.save(&shared.config_path) {
            config.mic.denoise = old;
            drop(config);
            log::error!("failed to save headset.json: {err}");
            tray::refresh(app);
            return;
        }
    }
    apply_changes(app, Changes { mic: true, ..Default::default() });
    tray::refresh(app);
    // This is the only external action that should replace an unsaved mic toggle.
    let _ = app.emit("noise-suppression", on);
}

/// Replace the whole config (the UI saves this way) and apply what changed.
pub fn update_config(app: &AppHandle, config: Config) -> Result<(), String> {
    commit_config(app, config, Update::Edit)
}

fn prepare_config(current: &Config, mut config: Config, update: Update) -> Config {
    match update {
        Update::Edit => {
            // An editor save racing a tray click must not undo the switch.
            config.active.clone_from(&current.active);
            config.seeds = current.seeds;
        }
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
    let (menu_changed, keep_default_on, changes) = {
        let shared = app.state::<Shared>();
        let mut core = shared.core.lock().unwrap();
        let config = prepare_config(&core, config, update);
        let menu_changed = tray_entries(&core) != tray_entries(&config)
            || core.mic.denoise != config.mic.denoise;
        let keep_default_on = config.keep_default && !core.keep_default;
        config.save(&shared.config_path).map_err(|e| format!("Headset settings: {e}"))?;
        let changes = Changes::between(&core, &config);
        *core = config;
        (menu_changed, keep_default_on, changes)
    };
    apply_changes(app, Changes { finish_preview: true, ..changes });
    if keep_default_on {
        let _ = app.state::<Shared>().audio_tx.send(audio::Cmd::UseHeadset);
    }
    if menu_changed {
        crate::mouse::hotkeys::register(app);
        tray::refresh(app);
    }
    Ok(())
}

/// Take in a settings file: its config, or what it adds to the one here.
pub fn import(app: &AppHandle, config: Config, replace: bool) -> Result<(), String> {
    commit_config(app, config, if replace { Update::Replace } else { Update::Add })?;
    emit_state(app);
    Ok(())
}

/// Play an EQ without saving it (live preview while dragging) in kit's EQ.
pub fn preview_eq(app: &AppHandle, id: &str, bands: Vec<Band>, tone: Tone) {
    if !crate::setup::devices(app).headset {
        return;
    }
    let shared = app.state::<Shared>();
    let mut effects = shared.effects.lock().unwrap();
    let preamp = {
        let config = shared.core.lock().unwrap();
        if config.active != id {
            return;
        }
        config.headset.preamp
    };
    let preset = Preset::preview(bands, tone);
    let _ = sysaudio::apo::set_headset_eq(true, &preset.to_curve(preamp).to_string());
    effects.previewing = true;
}

/// What the tray menu shows: the active preset and every preset's name.
fn tray_entries(config: &Config) -> (&str, Vec<(&str, &str)>) {
    (&config.active, config.presets.iter().map(|p| (p.id.as_str(), p.name.as_str())).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_replacement_import_changes_the_saved_selection() {
        let here = Config::default();
        let mut file = here.clone();
        file.active = file.presets[0].id.clone();
        assert_ne!(here.active, file.active);
        assert_eq!(prepare_config(&here, file.clone(), Update::Edit).active, here.active);
        assert_eq!(prepare_config(&here, file.clone(), Update::Add).active, here.active);
        assert_eq!(prepare_config(&here, file.clone(), Update::Replace).active, file.active);
    }

    #[test]
    fn a_mic_toggle_or_retry_never_overwrites_a_live_preview() {
        let mut effects = Effects { previewing: true, ..Default::default() };
        effects.eq.retry = true;
        assert!(!effects.needs_eq(&Changes::default()));
        assert!(!effects.needs_eq(&Changes { mic: true, ..Default::default() }));
        assert!(effects.needs_eq(&Changes { finish_preview: true, ..Default::default() }));
        assert!(effects.needs_eq(&Changes { eq: true, ..Default::default() }));
        effects.previewing = false;
        assert!(effects.needs_eq(&Changes::default()));
    }

    #[test]
    fn effect_errors_survive_a_file_save_until_the_failed_write_succeeds() {
        let mut effects = Effects::default();
        effects.eq.apply("EQ", None, || Err(sysaudio::Error::Msg("not ready".into())));
        assert!(effects.eq.retry);
        assert_eq!(effects.error(), None);
        effects.eq.apply("EQ", Some(true), || Err(sysaudio::Error::Msg("busy".into())));
        effects.mic.apply("mic", Some(true), || Ok(()));
        assert!(effects.eq.retry && !effects.mic.retry);
        assert!(effects.error().unwrap().contains("busy"));
        effects.eq.apply("EQ", Some(true), || Ok(()));
        assert!(!effects.eq.retry);
        assert_eq!(effects.error(), None);
        effects.eq.apply("EQ", Some(false), || Err(sysaudio::Error::Msg("missing".into())));
        assert!(!effects.eq.retry);
        assert_eq!(effects.error(), None);
    }

    #[test]
    fn edits_only_reach_their_own_device_or_effect() {
        let current = Config::default();
        let mut edit = current.clone();
        edit.presets[1].name.push('!');
        edit.presets[0].bands[0].gain = 3.0;
        edit.keep_default = !edit.keep_default;
        assert_eq!(Changes::between(&current, &edit), Changes::default());
        edit.mic.denoise = !edit.mic.denoise;
        assert_eq!(Changes::between(&current, &edit), Changes { mic: true, ..Default::default() });
        edit = current.clone();
        edit.headset.sidetone += 1;
        assert_eq!(Changes::between(&current, &edit), Changes { hardware: true, ..Default::default() });
        edit = current.clone();
        edit.headset.preamp = super::super::config::Preamp::Off;
        assert_eq!(Changes::between(&current, &edit), Changes { eq: true, ..Default::default() });
        edit = current.clone();
        edit.presets[1].bands[0].gain += 1.0;
        assert_eq!(Changes::between(&current, &edit), Changes { eq: true, ..Default::default() });
    }
}
