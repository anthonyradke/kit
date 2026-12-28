//! System tray icon: switch mouse and keyboard profiles, keyboard lighting and
//! headset presets, toggle noise suppression, without opening the window. Only
//! the devices picked in setup are listed. A device running low on battery
//! marks the icon instead of showing a popup.

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};

use crate::{badge, headset, keyboard, loadout, mouse, setup, taskbar, update};

const TRAY_ID: &str = "main";
/// The same level the window turns a battery red at.
const LOW_BATTERY: u8 = taskbar::LOW;
/// A mark stays until here, so a reading that wobbles around 15% doesn't flicker the icon.
const LOW_BATTERY_CLEARS: u8 = 20;
const PROFILE_PREFIX: &str = "profile:";
const PRESET_PREFIX: &str = "preset:";
const LIGHTING_PREFIX: &str = "light:";
const KEY_PROFILE_PREFIX: &str = "keys:";
const LOADOUT_PREFIX: &str = "loadout:";

/// The icon has the low-battery mark.
static MARKED: AtomicBool = AtomicBool::new(false);

// A closed window has no pending edits. Once the editor is listening it must
// finish any drag, recording or debounced save before the process can exit.
static EDITOR_READY: AtomicBool = AtomicBool::new(false);

#[tauri::command]
pub fn editor_ready() {
    EDITOR_READY.store(true, Ordering::Release);
}

pub fn editor_closed() {
    EDITOR_READY.store(false, Ordering::Release);
}

#[tauri::command]
pub fn quit(app: AppHandle) {
    app.exit(0);
}

fn request_exit(app: &AppHandle, action: &str) {
    if EDITOR_READY.load(Ordering::Acquire) && app.get_webview_window("main").is_some() {
        if let Err(e) = app.emit_to("main", "tray-action", action) {
            log::warn!("could not ask the editor to save: {e}");
            crate::show_window(app);
        }
    } else if action == "quit" {
        app.exit(0);
    } else {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let _ = update::install(&app).await;
        });
    }
}

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    TrayIconBuilder::with_id(TRAY_ID)
        .icon(app.default_window_icon().cloned().expect("app icon"))
        .tooltip("kit")
        .menu(&build_menu(app)?)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => crate::show_window(app),
            "stop-macros" => {
                mouse::exec::cancel_all(app);
                let _ = app.emit("stop-macros", ());
            }
            action @ ("quit" | "update") => request_exit(app, action),
            "denoise" => {
                let on = app.state::<headset::state::Shared>().core.lock().unwrap().mic.denoise;
                headset::state::set_denoise(app, !on);
            }
            "default" => {
                let _ = app.state::<headset::state::Shared>().audio_tx.send(headset::audio::Cmd::UseHeadset);
            }
            id => {
                if let Some(profile) = id.strip_prefix(PROFILE_PREFIX) {
                    mouse::state::activate(app, profile);
                } else if let Some(preset) = id.strip_prefix(PRESET_PREFIX) {
                    headset::state::activate(app, preset);
                } else if let Some(preset) = id.strip_prefix(LIGHTING_PREFIX) {
                    keyboard::state::activate(app, preset);
                } else if let Some(profile) = id.strip_prefix(KEY_PROFILE_PREFIX) {
                    keyboard::state::activate_profile(app, profile);
                } else if let Some(id) = id.strip_prefix(LOADOUT_PREFIX) {
                    // The menu may have been open while a profile was deleted.
                    if let Err(err) = loadout::activate(app, id) {
                        log::warn!("couldn't apply loadout: {err}");
                        refresh(app);
                    }
                }
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                crate::show_window(tray.app_handle());
            }
        })
        .build(app)?;
    refresh_status(app);
    Ok(())
}

fn build_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let menu = Menu::new(app)?;
    let now = loadout::Snapshot::read(app);
    let devices = &now.devices;
    // Before setup, show everything rather than an empty menu.
    let all = !devices.setup_done;
    let nk65 = devices.keyboard.as_ref().is_some_and(|k| k.model == keyboard::config::Model::Nk65);

    if !devices.loadouts.is_empty() {
        let submenu = Submenu::new(app, "Loadouts", true)?;
        for loadout in &devices.loadouts {
            let changes = loadout.changes(&now);
            let checked = changes == Ok(loadout::Changes::default());
            let enabled = changes.is_ok() && !checked;
            let id = format!("{LOADOUT_PREFIX}{}", loadout.id);
            let mut label = loadout.name.replace('&', "&&");
            if let Some(shortcut) = &loadout.hotkey {
                label.push_str("  ·  ");
                label.push_str(&shortcut.replace('&', "&&"));
            }
            submenu.append(&CheckMenuItem::with_id(app, id, label, enabled, checked, None::<&str>)?)?;
        }
        menu.append(&submenu)?;
        menu.append(&PredefinedMenuItem::separator(app)?)?;
    }
    let append = |header, label, prefix, choices: &loadout::Choices| -> tauri::Result<()> {
        menu.append(&MenuItem::with_id(app, header, label, false, None::<&str>)?)?;
        for (id, name) in &choices.items {
            let checked = *id == choices.active;
            menu.append(&CheckMenuItem::with_id(app, format!("{prefix}{id}"), name.replace('&', "&&"), true, checked, None::<&str>)?)?;
        }
        Ok(())
    };
    if all || devices.mouse.is_some() {
        append("h-mouse", "Mouse profile", PROFILE_PREFIX, &now.mouse)?;
        menu.append(&PredefinedMenuItem::separator(app)?)?;
    }
    if nk65 {
        append("h-keys", "Keyboard profile", KEY_PROFILE_PREFIX, &now.keys)?;
        menu.append(&PredefinedMenuItem::separator(app)?)?;
    }
    if devices.keyboard.is_some() {
        append("h-keyboard", "Keyboard lighting", LIGHTING_PREFIX, &now.lighting)?;
        menu.append(&PredefinedMenuItem::separator(app)?)?;
    }
    if all || devices.headset.is_some() {
        append("h-headset", "Headset EQ", PRESET_PREFIX, &now.headset)?;
        menu.append(&CheckMenuItem::with_id(app, "denoise", "Mic noise suppression", true, now.denoise, None::<&str>)?)?;
        menu.append(&MenuItem::with_id(app, "default", "Use headset as default device", true, None::<&str>)?)?;
        menu.append(&PredefinedMenuItem::separator(app)?)?;
    }
    if let Some(version) = app.try_state::<update::Shared>().and_then(|_| update::status(app).available) {
        menu.append(&MenuItem::with_id(app, "update", format!("Update to kit {version}"), true, None::<&str>)?)?;
    }
    if all || devices.mouse.is_some() || devices.keyboard.is_some() {
        menu.append(&MenuItem::with_id(app, "stop-macros", "Stop all macros", true, None::<&str>)?)?;
    }
    menu.append(&MenuItem::with_id(app, "open", "Open kit", true, None::<&str>)?)?;
    menu.append(&MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?)?;
    Ok(menu)
}

/// Rebuild the menu after profiles, presets or noise suppression change.
pub fn refresh(app: &AppHandle) {
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        if let Ok(menu) = build_menu(app) {
            let _ = tray.set_menu(Some(menu));
        }
    }
    refresh_status(app);
}

/// Bring the tooltip and the low-battery mark up to date.
pub fn refresh_status(app: &AppHandle) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else { return };
    // Every device's worker calls this; any may run before the others' state exists.
    let (Some(m), Some(h), Some(k), Some(_)) = (
        app.try_state::<mouse::state::Shared>(),
        app.try_state::<headset::state::Shared>(),
        app.try_state::<keyboard::state::Shared>(),
        app.try_state::<setup::Shared>(),
    ) else {
        return;
    };
    let devices = setup::devices(app);
    let mouse = m.status.lock().unwrap().clone();
    let (kb_connected, kb_battery, kb_charging) = {
        let kb = k.status.lock().unwrap();
        (kb.connected, kb.battery, kb.charging)
    };
    let headset = h.headset.lock().unwrap().clone();

    // A sleeping mouse or keyboard keeps its last reading; only a headset that's off has none.
    let limit = if MARKED.load(Ordering::Relaxed) { LOW_BATTERY_CLEARS } else { LOW_BATTERY };
    let mut low = vec![];
    let mut check = |picked: bool, name: &str, battery: Option<u8>, charging: bool| {
        if let Some(b) = battery.filter(|&b| picked && b <= limit && !charging) {
            low.push(format!("{name} {b}%"));
        }
    };
    check(devices.mouse, "mouse", mouse.battery, mouse.charging);
    check(devices.keyboard.is_some(), "keyboard", kb_battery, kb_charging);
    check(devices.headset, "headset", headset.battery, headset.charging);

    let mut text = if low.is_empty() { String::from("kit") } else { format!("Low battery: {}", low.join(", ")) };

    if devices.mouse {
        let profile = m.core.lock().unwrap().config.active_profile().name.clone();
        text.push_str(&format!("\nMouse · {profile}"));
        if mouse.connected {
            if let Some(dpi) = mouse.dpi {
                text.push_str(&format!(" · {dpi} DPI"));
            }
            if let Some(b) = mouse.battery {
                text.push_str(&format!(" · {b}%"));
            }
        } else {
            text.push_str(" · not connected");
        }
    }

    if devices.keyboard.is_some() {
        let (keys, light) = {
            let config = k.core.lock().unwrap();
            (config.active_key_profile().name.clone(), config.active_preset().name.clone())
        };
        if devices.keyboard == Some(keyboard::config::Model::Nk65) {
            text.push_str(&format!("\nKeyboard · {keys} · {light}"));
        } else {
            text.push_str(&format!("\nKeyboard · {light}"));
        }
        match (kb_connected, kb_battery) {
            (true, Some(b)) => text.push_str(&format!(" · {b}%")),
            (true, None) => {}
            (false, _) => text.push_str(" · not connected"),
        }
    }

    if devices.headset {
        let preset = h.core.lock().unwrap().active_preset().name.clone();
        text.push_str(&format!("\nHeadset · {preset}"));
        if headset.connected {
            if let Some(b) = headset.battery {
                text.push_str(&format!(" · {b}%"));
            }
        } else if headset.present {
            text.push_str(" · off");
        } else {
            text.push_str(" · not found");
        }
    }
    let _ = tray.set_tooltip(Some(text));

    // The same readings on the taskbar.
    let mut readings = vec![];
    if devices.headset {
        let away = !headset.connected;
        readings.push(taskbar::Reading { kind: taskbar::Kind::Headset, battery: headset.battery, charging: headset.charging, away });
    }
    if devices.mouse {
        let away = !mouse.connected;
        readings.push(taskbar::Reading { kind: taskbar::Kind::Mouse, battery: mouse.battery, charging: mouse.charging, away });
    }
    taskbar::update(app, devices.taskbar, &readings);

    let mark = !low.is_empty();
    if MARKED.swap(mark, Ordering::Relaxed) != mark {
        if let Some(icon) = app.default_window_icon() {
            let (w, h) = (icon.width(), icon.height());
            let image = if mark { Image::new_owned(badge::low_battery(icon.rgba(), w, h), w, h) } else { icon.clone() };
            let _ = tray.set_icon(Some(image));
        }
    }
}
