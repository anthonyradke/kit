//! Global keyboard shortcuts for switching profiles and loadouts.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use tauri::plugin::TauriPlugin;
use tauri::{AppHandle, Manager, Wry};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

use super::state::{self, Shared};
use crate::{keyboard, loadout};

#[derive(Clone, PartialEq)]
enum Target {
    Profile(String),
    Next,
    KeyProfile(String),
    NextKeyProfile,
    Loadout(String),
}

static BINDINGS: Mutex<Option<HashMap<u32, Target>>> = Mutex::new(None);
/// What was last registered, so saves that don't touch hotkeys skip the work.
static REGISTERED: Mutex<Option<Vec<(String, Target, String)>>> = Mutex::new(None);
/// While the UI captures a new shortcut, every hotkey is off so pressing one
/// that is already in use is captured instead of switching profiles.
static PAUSED: AtomicBool = AtomicBool::new(false);

pub fn plugin() -> TauriPlugin<Wry> {
    tauri_plugin_global_shortcut::Builder::new()
        .with_handler(|app, shortcut, event| {
            if event.state() != ShortcutState::Pressed {
                return;
            }
            let target = BINDINGS.lock().unwrap().as_ref().and_then(|b| b.get(&shortcut.id()).cloned());
            match target {
                Some(Target::Profile(id)) => state::activate(app, &id),
                Some(Target::Next) => state::next_profile(app),
                Some(Target::KeyProfile(id)) => keyboard::state::activate_profile(app, &id),
                Some(Target::NextKeyProfile) => keyboard::state::next_profile(app),
                Some(Target::Loadout(id)) => {
                    if let Err(err) = loadout::activate(app, &id) {
                        log::warn!("couldn't apply loadout: {err}");
                    }
                }
                None => {}
            }
        })
        .build()
}

pub fn pause(app: &AppHandle) {
    PAUSED.store(true, Ordering::SeqCst);
    let _ = app.global_shortcut().unregister_all();
    *REGISTERED.lock().unwrap() = None;
}

pub fn resume(app: &AppHandle) {
    PAUSED.store(false, Ordering::SeqCst);
    register(app);
}

/// Re-register every hotkey from the current config, recording failures
/// (bad syntax, already taken by another app) for the UI.
///
/// Always on the main thread (inline when already there). The plugin hands each call to the
/// main thread and waits, so a caller elsewhere (settings import is an async command) holding
/// `REGISTERED` would deadlock against a save on the main thread waiting for that lock.
pub fn register(app: &AppHandle) {
    let handle = app.clone();
    if let Err(e) = app.run_on_main_thread(move || register_now(&handle)) {
        log::warn!("hotkeys: can't reach the main thread: {e}");
    }
}

// Settings files bypass the editor. A global shortcut must never take
// an ordinary unmodified key away from every other application.
fn allowed(shortcut: &Shortcut) -> bool {
    use Code::*;
    !shortcut.mods.is_empty() || matches!(shortcut.key,
        F1 | F2 | F3 | F4 | F5 | F6 | F7 | F8 | F9 | F10 | F11 | F12 |
        F13 | F14 | F15 | F16 | F17 | F18 | F19 | F20 | F21 | F22 | F23 | F24)
}

// Use parsed keys, so aliases in an imported file follow the editor's rules.
fn reserved(shortcut: &Shortcut) -> bool {
    use Code::*;
    let mods = shortcut.mods;
    (mods.is_empty() && shortcut.key == F11)
        || (mods == Modifiers::CONTROL && matches!(shortcut.key, KeyK | KeyG | KeyZ | KeyY))
        || (mods == Modifiers::CONTROL | Modifiers::SHIFT && matches!(shortcut.key, KeyZ | KeyY))
}

fn register_now(app: &AppHandle) {
    if PAUSED.load(Ordering::SeqCst) {
        return;
    }
    let shared = app.state::<Shared>();
    let wanted: Vec<(String, Target, String)> = if crate::setup::devices(app).mouse {
        let core = shared.core.lock().unwrap();
        let mut v: Vec<_> = core
            .config
            .profiles
            .iter()
            .filter_map(|p| p.hotkey.clone().map(|h| (h, Target::Profile(p.id.clone()), p.name.clone())))
            .collect();
        if let Some(h) = core.config.settings.next_profile_hotkey.clone() {
            v.push((h, Target::Next, "Next profile".into()));
        }
        v
    } else {
        Vec::new()
    };
    let keyboard = keyboard::state::hotkeys(app).into_iter().map(|(h, id, name)| {
        let target = id.map_or(Target::NextKeyProfile, Target::KeyProfile);
        (h, target, name)
    });
    let loadouts = loadout::hotkeys(app).into_iter().map(|(h, id, name)| (h, Target::Loadout(id), name));
    let wanted: Vec<_> = wanted.into_iter().chain(keyboard).chain(loadouts).collect();
    let mut registered = REGISTERED.lock().unwrap();
    if registered.as_ref() == Some(&wanted) {
        return;
    }
    *registered = Some(wanted.clone());

    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    let mut bindings = HashMap::new();
    let mut errors = Vec::new();
    for (text, target, owner) in wanted {
        let shortcut = match text.parse::<Shortcut>() {
            Ok(s) if reserved(&s) => {
                errors.push(format!("{owner}: {text} is reserved by the kit window"));
                continue;
            }
            Ok(s) if allowed(&s) => s,
            Ok(_) => {
                errors.push(format!("{owner}: add Ctrl, Alt, Shift or Win to {text}"));
                continue;
            }
            Err(_) => {
                errors.push(format!("{owner}: \"{text}\" is not a valid shortcut"));
                continue;
            }
        };
        if bindings.contains_key(&shortcut.id()) {
            errors.push(format!("{owner}: {text} is already used in kit"));
            continue;
        }
        match gs.register(shortcut) {
            Ok(()) => {
                bindings.insert(shortcut.id(), target);
            }
            Err(_) => errors.push(format!("{owner}: {text} is taken by another app")),
        }
    }
    *BINDINGS.lock().unwrap() = Some(bindings);
    let changed = *shared.hotkey_errors.lock().unwrap() != errors;
    *shared.hotkey_errors.lock().unwrap() = errors;
    // A keyboard save doesn't answer with the mouse state that carries these.
    if changed {
        state::emit_state(app);
    }
}

#[test]
fn imported_shortcuts_follow_the_same_rules_as_the_editor() {
    for key in ["KeyA", "Space", "Digit1", "Enter"] {
        assert!(!allowed(&key.parse().unwrap()), "{key}");
    }
    for key in ["F11", "Ctrl+KeyG", "Control+K", "Ctrl+KeyZ", "Ctrl+Shift+KeyZ", "Ctrl+KeyY"] {
        assert!(reserved(&key.parse().unwrap()), "{key}");
    }
    for key in ["F8", "F24", "Ctrl+KeyA", "Shift+Space", "Ctrl+Alt+KeyG"] {
        let chord = key.parse().unwrap();
        assert!(allowed(&chord) && !reserved(&chord), "{key}");
    }
}
