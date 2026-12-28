//! Export and import: every device's settings in one JSON file, to carry them
//! to a new Windows install or share them. Importing either replaces a device's
//! settings or adds what the file has that this PC doesn't. `app.json` stays
//! out of it: which devices this PC has isn't something to copy.

use std::path::{Path, PathBuf};

use rfd::FileDialog;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::{headset, keyboard, mouse, setup};

/// Bump when an older kit could no longer read the file.
const FORMAT: u64 = 1;
const NOT_A_BACKUP: &str = "That isn't a kit settings file.";
const NEWER_FILE: &str = "This file is from a newer kit. Update kit, then import it again.";
/// What's here is kept as before-import-<time>.json, in kit's config folder,
/// before an import. The newest few are kept.
const BEFORE_IMPORT: &str = "before-import";
const KEEP_BEFORE_IMPORT: usize = 5;

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Bundle {
    kit_settings: u64,
    version: String,
    mouse: Option<mouse::config::Config>,
    keyboard: Option<keyboard::config::Config>,
    headset: Option<headset::config::Config>,
}

impl Bundle {
    fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim_start_matches('\u{feff}').trim_start();
        if !text.starts_with('{') {
            return Err(NOT_A_BACKUP.into());
        }
        // Parse steps and keymaps straight into their final representation.
        // A future format may have changed shape, so still check its header.
        let mut bundle: Bundle = serde_json::from_str(text).map_err(|_| {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Header { kit_settings: u64 }
            if serde_json::from_str::<Header>(text).is_ok_and(|h| h.kit_settings > FORMAT) { NEWER_FILE } else { NOT_A_BACKUP }
        })?;
        if bundle.kit_settings > FORMAT {
            return Err(NEWER_FILE.into());
        }
        if let Some(c) = &mut bundle.mouse {
            c.normalize();
        }
        if let Some(c) = &mut bundle.keyboard {
            c.normalize();
        }
        if let Some(c) = &mut bundle.headset {
            c.normalize();
            c.upgrade_presets();
        }
        Ok(bundle)
    }

    fn read(path: &Path) -> Result<Self, String> {
        Self::parse(&std::fs::read_to_string(path).map_err(|e| e.to_string())?)
    }

    fn write(&self, path: &Path) -> Result<(), String> {
        crate::store::save(path, self).map_err(|e| e.to_string())
    }

    /// The settings kit is running with now.
    fn current(app: &AppHandle) -> Self {
        let mouse = app.state::<mouse::state::Shared>().core.lock().unwrap().config.clone();
        let keyboard = app.state::<keyboard::state::Shared>().core.lock().unwrap().clone();
        let headset = app.state::<headset::state::Shared>().core.lock().unwrap().clone();
        Bundle {
            kit_settings: FORMAT,
            version: app.package_info().version.to_string(),
            mouse: Some(mouse),
            keyboard: Some(keyboard),
            headset: Some(headset),
        }
    }
}

/// Show a file dialog for kit settings files over kit's window.
fn dialog(app: &AppHandle, show: impl FnOnce(FileDialog) -> Option<PathBuf> + Send + 'static) -> Option<PathBuf> {
    file_dialog(app, ("kit settings", "json"), show)
}

/// Show a file dialog over kit's window, for files of one kind (a name and
/// an extension). It gets its own thread because it blocks until closed and
/// sets up COM its own way.
pub fn file_dialog(app: &AppHandle, kind: (&'static str, &'static str), show: impl FnOnce(FileDialog) -> Option<PathBuf> + Send + 'static) -> Option<PathBuf> {
    let window = app.get_webview_window("main");
    let thread = std::thread::spawn(move || {
        let mut dialog = FileDialog::new().add_filter(kind.0, &[kind.1]);
        if let Some(window) = &window {
            dialog = dialog.set_parent(window);
        }
        show(dialog)
    });
    thread.join().ok().flatten()
}

/// Write every setting to a file the user picks. Its path, or nothing if they cancelled.
#[tauri::command(async)]
pub fn settings_export(app: AppHandle, file_name: String) -> Result<Option<String>, String> {
    let Some(path) = dialog(&app, move |d| d.set_file_name(file_name).save_file()) else { return Ok(None) };
    Bundle::current(&app).write(&path)?;
    Ok(Some(path.display().to_string()))
}

/// Let the user pick a file and say what's in it, or nothing if they cancelled.
#[tauri::command(async)]
pub fn settings_open(app: AppHandle) -> Result<Option<Value>, String> {
    let Some(path) = dialog(&app, |d| d.pick_file()) else { return Ok(None) };
    let bundle = Bundle::read(&path)?;
    let model = setup::keyboard_model(&app);
    Ok(Some(json!({
        "path": path.display().to_string(),
        "version": bundle.version,
        "mouse": bundle.mouse.map(|c| json!({ "profiles": c.profiles.len(), "macros": c.macros.len() })),
        "keyboard": bundle.keyboard.map(|c| json!({
            "model": c.model,
            "fits": Some(c.model) == model,
            "canAddKeymaps": app.state::<keyboard::state::Shared>().core.lock().unwrap().can_add_keymaps(&c),
            "profiles": c.profiles.len(),
            "presets": c.presets.len(),
        })),
        "headset": bundle.headset.map(|c| json!({ "presets": c.presets.len() })),
    })))
}

/// Bring in the picked parts of the file at `path`. The mouse goes first:
/// keyboards bind its macros.
#[tauri::command(async)]
pub fn settings_import(app: AppHandle, path: String, mouse: bool, keyboard: bool, headset: bool, replace: bool) -> Result<(), String> {
    static IMPORTING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = IMPORTING.try_lock().map_err(|_| "A settings import is already in progress.")?;
    let bundle = Bundle::read(Path::new(&path))?;
    // Check every selected keymap before changing even the first device.
    let board = bundle.keyboard.filter(|c| keyboard && Some(c.model) == setup::keyboard_model(&app));
    if let Some(config) = &board {
        let shared = app.state::<keyboard::state::Shared>();
        if shared.status.lock().unwrap().firmware_pending() {
            return Err("Finish the keyboard firmware update before importing settings.".into());
        }
        if !replace {
            shared.core.lock().unwrap().check_add(config)?;
        }
    }
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    keep_current(&Bundle::current(&app), &dir, &crate::logging::file_stamp())?;
    if let Some(config) = bundle.mouse.filter(|_| mouse) {
        mouse::state::import(&app, config, replace)?;
    }
    // Lighting effects and keymaps only mean something on the keyboard they were made for.
    if let Some(config) = board {
        keyboard::state::import(&app, config, replace)?;
    }
    if let Some(config) = bundle.headset.filter(|_| headset) {
        headset::state::import(&app, config, replace)?;
    }
    Ok(())
}

/// Save the settings kit runs with now as a new before-import file, and drop
/// the oldest ones past the few kept.
fn keep_current(bundle: &Bundle, dir: &Path, stamp: &str) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut old: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(is_snapshot))
        .collect();
    // Two imports in one second must still leave two different snapshots.
    let prefix = format!("{BEFORE_IMPORT}-{stamp}");
    let last = old.iter().filter_map(|p| p.file_stem()?.to_str()?.strip_prefix(&prefix))
        .filter_map(|suffix| if suffix.is_empty() { Some(0) } else { suffix.strip_prefix('_')?.parse::<u64>().ok() })
        .max();
    let name = match last {
        Some(n) => format!("{prefix}_{:06}.json", n + 1),
        None => format!("{prefix}.json"),
    };
    bundle.write(&dir.join(name))?;
    // The original unnumbered before-import.json predates all stamped files.
    old.sort_by(|a, b| a.file_stem().cmp(&b.file_stem()));
    let extra = (old.len() + 1).saturating_sub(KEEP_BEFORE_IMPORT);
    for path in &old[..extra] {
        let _ = std::fs::remove_file(path);
    }
    Ok(())
}

fn is_snapshot(name: &str) -> bool {
    if name == "before-import.json" {
        return true;
    }
    let Some(stem) = name.strip_prefix("before-import-").and_then(|s| s.strip_suffix(".json")) else { return false };
    let (stamp, index) = stem.split_once('_').map_or((stem, None), |(s, i)| (s, Some(i)));
    stamp.len() == 15 && stamp.bytes().enumerate().all(|(i, b)| if i == 8 { b == b'-' } else { b.is_ascii_digit() })
        && index.is_none_or(|n| n.len() == 6 && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Settings files kit couldn't use when it started, for the window to mention.
#[tauri::command]
pub fn settings_problems() -> Vec<String> {
    crate::store::problems()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_written_file_reads_back_the_same() {
        let mut mouse = mouse::config::Config::default();
        let mut keyboard = keyboard::config::Config::default();
        let mut headset = headset::config::Config::default();
        mouse.normalize();
        keyboard.normalize();
        headset.normalize();
        headset.upgrade_presets();
        let bundle = Bundle { kit_settings: FORMAT, version: "1.2.3".into(), mouse: Some(mouse), keyboard: Some(keyboard), headset: Some(headset) };
        assert_eq!(Bundle::parse(&serde_json::to_string(&bundle).unwrap()).unwrap(), bundle);
    }

    #[test]
    fn a_file_can_hold_only_some_devices() {
        let bundle = Bundle::parse(r#"{"kitSettings": 1, "version": "0.7.0", "headset": {}}"#).unwrap();
        assert!(bundle.mouse.is_none() && bundle.keyboard.is_none());
        assert!(!bundle.headset.unwrap().presets.is_empty());
    }

    #[test]
    fn other_files_are_refused() {
        for text in ["", "not json", "[]", r#"{"profiles": []}"#, r#"{"kitSettings": "1", "version": "0.7.0"}"#, r#"{"kitSettings": 1}"#] {
            assert_eq!(Bundle::parse(text).unwrap_err(), NOT_A_BACKUP, "{text}");
        }
    }

    #[test]
    fn newer_files_ask_for_an_update() {
        let text = format!(r#"{{"kitSettings": {}, "version": "9.0.0"}}"#, FORMAT + 1);
        assert!(Bundle::parse(&text).unwrap_err().contains("newer kit"));
        assert_eq!(Bundle::parse(r#"{"kitSettings":99,"mouse":"unknown format"}"#).unwrap_err(), NEWER_FILE);
    }

    #[test]
    fn quick_imports_keep_five_distinct_snapshots_and_leave_users_files_alone() {
        let dir = std::env::temp_dir().join(format!("kit-import-{}", mouse::config::new_id()));
        std::fs::create_dir(&dir).unwrap();
        let personal = dir.join("before-import-mine.json");
        std::fs::write(&personal, "mine").unwrap();
        let legacy = dir.join("before-import.json");
        std::fs::write(&legacy, "oldest").unwrap();
        for i in 0..8 {
            let bundle = Bundle { kit_settings: FORMAT, version: i.to_string(), mouse: None, keyboard: None, headset: None };
            keep_current(&bundle, &dir, "20261223-123456").unwrap();
        }
        assert_eq!(std::fs::read_to_string(&personal).unwrap(), "mine");
        assert!(!legacy.exists());
        let mut versions: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path())
            .filter(|p| p != &personal).map(|p| Bundle::read(&p).unwrap().version).collect();
        versions.sort();
        assert_eq!(versions, ["3", "4", "5", "6", "7"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_byte_order_mark_is_fine() {
        assert!(Bundle::parse("\u{feff}{\"kitSettings\": 1, \"version\": \"0.7.0\"}").is_ok());
    }
}
