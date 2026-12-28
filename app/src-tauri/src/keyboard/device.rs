//! Background thread that owns the keyboard: the NK65 over VIA's raw HID
//! interface, or the PRO X TKL over HID++.
//!
//! The NK65 keeps its keymap, macros and lighting in its own EEPROM, so on
//! connect the worker reads them and only writes lighting values that differ.
//! It holds one keymap: kit saves the rest as profiles and switching writes
//! the keys that differ.
//! kit's own NK65 effects (`anim`) stream color and brightness over a solid
//! base that is what gets stored. While nobody is at the PC its lights go out
//! with values that aren't stored either, so a power cut can't leave it dark.
//! The PRO X TKL's lighting is driven by kit while it runs: kit takes the LEDs
//! from the onboard profile, paints them, turns them off when the keyboard
//! reports idle (it runs on a battery) and hands them back on Quit.

use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use super::anim::{self, Anim};
use super::config::{parse_color, to_hue_sat, translate_keycode, Config, Model, Preset};
use crate::mouse::input;
use super::state::Shared;

pub enum Cmd {
    /// The keyboard chosen in setup (or none).
    Model(Option<Model>),
    /// Lighting to show; `save` stores it on an NK65 (not while dragging a slider).
    Apply { preset: Box<Preset>, idle_off: u16, save: bool },
    /// NK65: the active profile's keymap changed, bring the board in line.
    SyncKeymap,
    /// NK65: imported profiles came in; fit them to the board and bring it in line.
    TakeInKeymap,
    /// NK65: lights out (true) or back. Answers once the board has it.
    LightsOut(bool, std::sync::mpsc::Sender<()>),
    /// Onboard macro slots kit owns, already encoded. Other slots are kept.
    Macros(BTreeMap<u8, Vec<u8>>),
    /// kit is quitting: give the PRO X TKL's lights back to its onboard profile.
    Release(std::sync::mpsc::Sender<()>),
    /// NK65: put the keymap and macros from before a firmware change back (true) or forget them (false).
    Restore(bool),
    /// NK65: restart into the bootloader for flashing.
    Bootloader,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub present: bool,
    pub connected: bool,
    pub name: Option<String>,
    pub battery: Option<u8>,
    pub charging: bool,
    /// "wilba", "rgbMatrix" (NK65) or "lightsync" (PRO X TKL).
    pub lighting: Option<&'static str>,
    /// NK65 on kit's firmware: its version, first kit effect number and how many there are.
    pub kit_firmware: Option<u8>,
    pub kit_effects: [u8; 2],
    /// NK65 on kit's firmware 2+: the PCB revision, once a key on the pins that differ was pressed.
    pub pcb: Option<&'static str>,
    /// NK65: a keymap backup from before flashing (its VIA protocol) that can be put back.
    pub restore: Option<u16>,
    /// NK65: the board was asked to restart into its bootloader.
    pub flashing: bool,
    /// NK65: VIA protocol, layers, matrix and every keycode (layer, row, col order).
    pub protocol: Option<u16>,
    pub layers: u8,
    pub rows: u8,
    pub cols: u8,
    pub keymap: Vec<u16>,
    /// NK65: the onboard macros as they are on the board.
    pub macros: Vec<Vec<MacroStep>>,
    pub macro_space: usize,
    /// A retry can clear this without hiding a lighting or firmware error.
    pub macro_error: Option<String>,
    /// PRO X TKL: per-key zone ids and the effect ids it offers.
    pub zones: Vec<u8>,
    pub effects: Vec<u16>,
    /// The lights are off because the keyboard is idle.
    pub lights_asleep: bool,
    pub error: Option<String>,
}

impl Status {
    pub fn firmware_pending(&self) -> bool {
        self.flashing || self.restore.is_some()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum MacroStep {
    Text { text: String },
    Tap { code: u16 },
    Down { code: u16 },
    Up { code: u16 },
    Delay { ms: u32 },
}

impl From<via::macros::Action> for MacroStep {
    fn from(a: via::macros::Action) -> Self {
        use via::macros::Action as A;
        match a {
            A::Text(text) => MacroStep::Text { text },
            A::Tap(code) => MacroStep::Tap { code },
            A::Down(code) => MacroStep::Down { code },
            A::Up(code) => MacroStep::Up { code },
            A::Delay(ms) => MacroStep::Delay { ms },
        }
    }
}

const OPEN_RETRY: Duration = Duration::from_secs(2);
const VIA_POLL: Duration = Duration::from_secs(2);
const BATTERY_EVERY: Duration = Duration::from_secs(60);
const APPLY_RETRY: Duration = Duration::from_secs(2);
/// How often to look for all keys being up, and how long to wait for it.
const KEYS_UP_POLL: Duration = Duration::from_millis(20);
const KEYS_UP_WAIT: Duration = Duration::from_secs(5);
const KEYMAP_PAUSED: &str = "Can't save keyboard settings. Key changes are paused until the file can be saved.";
const EVENT_WAIT_MS: i32 = 20;
const EVENT_WAIT_ASLEEP_MS: i32 = 100;
/// The default output can change; the sound meter is reopened this often.
const METER_REOPEN: Duration = Duration::from_secs(5);

/// The NK65's keymap and macros as last read, so they survive a firmware
/// flash (which wipes the board's EEPROM).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Backup {
    protocol: u16,
    kit_firmware: Option<u8>,
    // Reinstalling the same firmware can reset EEPROM too.
    before_flash: bool,
    layers: u8,
    rows: u8,
    cols: u8,
    keymap: Vec<u16>,
    macros: Vec<u8>,
}

impl Backup {
    fn save_current(path: &std::path::Path, s: &Status, sync: MacroSync, macros: &[u8], before_flash: bool) -> std::io::Result<bool> {
        let Some(protocol) = s.protocol else { return Ok(false) };
        let size = usize::from(s.layers) * usize::from(s.rows) * usize::from(s.cols);
        if s.restore.is_some() || size == 0 || s.keymap.len() != size || !sync.readable() || macros.is_empty() {
            return Ok(false);
        }
        let backup = Self {
            protocol, kit_firmware: s.kit_firmware, before_flash, layers: s.layers, rows: s.rows, cols: s.cols,
            keymap: s.keymap.clone(), macros: macros.to_vec(),
        };
        crate::store::save(path, &backup)?;
        Ok(true)
    }

    fn needs_restore(&self, s: &Status, macros: &[u8]) -> bool {
        Some(self.protocol) != s.protocol || self.kit_firmware != s.kit_firmware
            || (self.before_flash && (self.keymap != s.keymap || self.macros != macros))
    }

    /// Validate the entire source and destination before the first EEPROM write.
    fn keymap_for(&self, s: &Status) -> Option<Vec<u16>> {
        let protocol = s.protocol?;
        let layer = usize::from(s.rows) * usize::from(s.cols);
        if self.protocol == 0 || self.rows != s.rows || self.cols != s.cols || layer == 0 || self.layers == 0 || s.layers == 0
            || self.keymap.len() != layer * usize::from(self.layers) || s.keymap.len() != layer * usize::from(s.layers)
            || self.keymap.iter().skip(s.keymap.len()).any(|&code| code > 1)
        {
            return None;
        }
        Some(self.keymap.iter().zip(&s.keymap).map(|(&code, &default)| {
            translate_keycode(code, self.protocol, protocol).unwrap_or(default)
        }).collect())
    }
}

pub fn spawn(app: AppHandle, rx: Receiver<Cmd>, model: Option<Model>) {
    std::thread::Builder::new()
        .name("keyboard".into())
        .spawn(move || Worker::new(app, rx, model).run())
        .expect("spawn keyboard thread");
}

struct Logi {
    dev: hidpp::Device,
    zones: Vec<hidpp::RgbZone>,
    rgb_index: Option<u8>,
    wireless_index: Option<u8>,
}

enum Dev {
    Via(via::Board),
    Logi(Box<Logi>),
}

/// Only a complete read may be used to merge edits or replace the backup.
/// A failed read can recover even while a firmware restore is being offered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MacroSync {
    Unavailable,
    Read(Instant),
    Ready,
    Write(Instant),
    /// VIA marks the whole buffer incomplete before its first write.
    /// Rebuild it from the last verified bytes even if the edit is undone.
    Repair(Instant),
}

impl MacroSync {
    fn after_read(read: &via::Result<(u8, Vec<u8>)>, now: Instant) -> Self {
        match read {
            // Each slot, including an empty one, has its own terminator.
            Ok((count, buffer)) if *count > 0 && buffer.last() == Some(&0) && buffer.iter().filter(|&&b| b == 0).count() >= usize::from(*count) => {
                Self::Ready
            }
            Err(via::Error::Timeout) => Self::Read(now + APPLY_RETRY),
            // No slots, no space, an interrupted write or unsupported firmware.
            // Probe again on the next connection.
            _ => Self::Unavailable,
        }
    }

    fn readable(self) -> bool {
        matches!(self, Self::Ready | Self::Write(_))
    }

    fn queue_write(&mut self, now: Instant) {
        // Later edits replace the payload without bypassing a retry delay.
        if *self == Self::Ready {
            *self = Self::Write(now);
        }
    }

    fn assignments_changed(&mut self, owned: bool, now: Instant) {
        if owned {
            self.queue_write(now);
        } else if matches!(self, Self::Write(_)) {
            *self = Self::Ready;
        }
    }

    fn next_buffer(self, current: &[u8], count: usize, owned: Option<&BTreeMap<u8, Vec<u8>>>) -> Result<Option<Vec<u8>>, &'static str> {
        let mut slots = via::macros::split(current, count);
        let mut changed = false;
        for (&slot, bytes) in owned.into_iter().flatten() {
            if let Some(s) = slots.get_mut(slot as usize) {
                if s != bytes {
                    s.clone_from(bytes);
                    changed = true;
                }
            }
        }
        if !changed {
            return Ok(matches!(self, Self::Repair(_)).then(|| current.to_vec()));
        }
        via::macros::join(&slots, current.len()).map(Some).ok_or("Those macros don't fit in the keyboard's macro memory.")
    }

    fn deadline(self, restoring: bool) -> Option<Instant> {
        match self {
            Self::Read(at) => Some(at),
            Self::Write(at) | Self::Repair(at) if !restoring => Some(at),
            _ => None,
        }
    }
}

/// The last request drives the display. An NK65 save belongs to the exact
/// preset that requested it, even if another slider event arrives first.
#[derive(Default)]
struct Lighting {
    desired: Option<(Preset, u16)>,
    pending_save: Option<Preset>,
    /// Losing the HID handle doesn't always cut power. The live values may
    /// still be a preview even if they match the next preset exactly.
    unsaved_base: bool,
    unsaved_colors: bool,
}

impl Lighting {
    fn set(&mut self, preset: Preset, idle_off: u16, save: bool) {
        if save {
            self.pending_save = Some(preset.clone());
        }
        self.desired = Some((preset, idle_off));
    }

    fn reconnect(&mut self, active: &Preset, idle_off: u16) {
        self.pending_save = Some(active.clone());
        self.desired.get_or_insert_with(|| (active.clone(), idle_off));
    }

    /// Take a save once, even if every value already matches the board.
    fn via_plan(&mut self, asleep: bool) -> Option<(Preset, Option<Preset>)> {
        let (p, _) = self.desired.as_ref()?;
        if asleep {
            Some((lights_out(p.clone()), None))
        } else {
            Some((p.clone(), self.pending_save.take()))
        }
    }

    fn channels_to_save(&self, p: &Preset, supports_colors: bool) -> (bool, bool) {
        // A streamed effect's base may match while EEPROM holds another preset.
        let kit = anim::is_kit(p.effect);
        (self.unsaved_base || kit, supports_colors && (self.unsaved_colors || kit))
    }
}

struct Worker {
    app: AppHandle,
    rx: Receiver<Cmd>,
    model: Option<Model>,
    dev: Option<Dev>,
    lighting: Lighting,
    /// The desired lighting still has to be sent.
    dirty: bool,
    /// NK65: the lights stay out, whatever the desired lighting is.
    lights_out: bool,
    /// NK65: lighting values last read from or written to the board.
    via_values: BTreeMap<u8, [u8; 2]>,
    /// NK65 on kit's firmware 4+: second color and background level, as on the board.
    kit_colors: Option<[u8; 3]>,
    /// NK65: the board has to take the active profile's keymap, by this time
    /// at the latest. A key remapped while held would stick (it's released as
    /// its new keycode), so this waits for every key to be up.
    keymap_due: Option<Instant>,
    /// NK65: no keymap write before this time (a failed one backs off).
    keymap_retry: Instant,
    /// NK65: the raw macro buffer and the next read or write, if any.
    macro_buffer: Vec<u8>,
    macro_sync: MacroSync,
    /// NK65: keep the latest edits across disconnects and failed reads.
    owned_macros: Option<BTreeMap<u8, Vec<u8>>>,
    /// NK65: a kit effect playing, the key press count it last saw and the
    /// sound meter (Music).
    anim: Option<Anim>,
    presses: u32,
    meter: Option<sysaudio::PeakMeter>,
    next_meter: Instant,
    next_frame: Instant,
    next_open: Instant,
    next_poll: Instant,
    next_battery: Instant,
    next_apply: Instant,
    status: Status,
}

impl Worker {
    fn new(app: AppHandle, rx: Receiver<Cmd>, model: Option<Model>) -> Self {
        let now = Instant::now();
        Worker {
            app,
            rx,
            model,
            dev: None,
            lighting: Lighting::default(),
            dirty: false,
            lights_out: false,
            via_values: BTreeMap::new(),
            kit_colors: None,
            keymap_due: None,
            keymap_retry: now,
            macro_buffer: vec![],
            macro_sync: MacroSync::Unavailable,
            owned_macros: None,
            anim: None,
            presses: 0,
            meter: None,
            next_meter: now,
            next_frame: now,
            next_open: now,
            next_poll: now,
            next_battery: now,
            next_apply: now,
            status: Status::default(),
        }
    }

    fn run(mut self) {
        let mut shown = self.status.clone();
        loop {
            loop {
                match self.rx.try_recv() {
                    Ok(cmd) => self.handle(cmd),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return,
                }
            }
            if self.dev.is_none() && self.model.is_some() && Instant::now() >= self.next_open {
                self.open();
            }
            if self.dirty && Instant::now() >= self.next_apply {
                self.apply();
            }
            if self.macro_sync.deadline(self.status.restore.is_some()).is_some_and(|at| Instant::now() >= at) {
                if matches!(self.macro_sync, MacroSync::Read(_)) {
                    self.load_macros();
                    self.save_backup(false);
                } else {
                    self.write_macros();
                }
            }
            if Instant::now() >= self.keymap_retry && self.keymap_due.is_some_and(|by| Instant::now() >= by || input::keys_up()) {
                self.write_keymap();
            }
            if self.status != shown {
                self.publish();
                shown = self.status.clone();
            }
            match &self.dev {
                Some(Dev::Logi(_)) => self.service_logi(),
                Some(Dev::Via(_)) => {
                    if Instant::now() >= self.next_poll {
                        self.poll_via();
                    }
                    if self.anim.is_some() {
                        if Instant::now() >= self.next_frame {
                            self.animate();
                        }
                        self.wait(self.next_poll.min(self.next_frame));
                    } else {
                        self.wait(self.next_poll);
                    }
                }
                None => self.wait(self.next_open),
            }
        }
    }

    /// Sleep until `until` or the next command.
    fn wait(&mut self, until: Instant) {
        if self.model.is_none() {
            if let Ok(cmd) = self.rx.recv() {
                self.handle(cmd);
            }
            return;
        }
        // Pending lighting only matters once a keyboard is open (opening re-sends it).
        let until = if self.dirty && self.dev.is_some() { until.min(self.next_apply) } else { until };
        let until = self.macro_sync.deadline(self.status.restore.is_some()).map_or(until, |at| until.min(at));
        let until = if self.keymap_due.is_some() { until.min(self.keymap_retry.max(Instant::now() + KEYS_UP_POLL)) } else { until };
        let wait = until.saturating_duration_since(Instant::now());
        match self.rx.recv_timeout(wait) {
            Ok(cmd) => self.handle(cmd),
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {}
        }
    }

    fn handle(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Model(model) => {
                if model != self.model {
                    self.release();
                    self.drop_dev(None);
                    self.lighting = Lighting::default();
                    self.owned_macros = None;
                    self.model = model;
                    self.next_open = Instant::now();
                }
            }
            Cmd::Apply { preset, idle_off, save } => {
                self.lighting.set(*preset, idle_off, save && self.model == Some(Model::Nk65));
                self.dirty = true;
                self.next_apply = Instant::now();
            }
            Cmd::SyncKeymap => {
                if matches!(self.dev, Some(Dev::Via(_))) {
                    self.keymap_due = Some(Instant::now() + KEYS_UP_WAIT);
                }
            }
            Cmd::TakeInKeymap => {
                if matches!(self.dev, Some(Dev::Via(_))) {
                    self.take_in_keymap();
                }
            }
            Cmd::LightsOut(out, done) => {
                self.set_lights_out(out);
                let _ = done.send(());
            }
            Cmd::Macros(owned) => {
                self.owned_macros = (!owned.is_empty()).then_some(owned);
                self.macro_sync.assignments_changed(self.owned_macros.is_some(), Instant::now());
            }
            Cmd::Release(done) => {
                self.release();
                let _ = done.send(());
            }
            Cmd::Restore(apply) => {
                if self.status.restore.is_none() {
                    return;
                }
                if apply {
                    self.restore_backup();
                } else {
                    // The defaults go into the active profile, not the one the board last held.
                    if let Err(e) = super::state::set_on_board(&self.app, &super::state::active_keymap(&self.app).0) {
                        crate::logging::set_error(&mut self.status.error, "keyboard", format!("Couldn't save the current keys. {e}"));
                        return;
                    }
                    self.status.restore = None;
                    self.status.error = None;
                    self.save_backup(false);
                }
                self.take_in_keymap();
            }
            Cmd::Bootloader => {
                if self.keymap_due.is_some() || self.macro_sync != MacroSync::Ready || !self.save_backup(true) {
                    crate::logging::set_error(&mut self.status.error, "keyboard",
                        "Flash mode cancelled. kit needs a complete, saved backup of your keys and macros. Check the keyboard connection and try again.".into());
                    return;
                }
                if self.with_via(|b| b.enter_bootloader()).is_ok() {
                    self.drop_dev(None);
                    self.status.flashing = true;
                    // Give the flash tool time before looking for the board again.
                    self.next_open = Instant::now() + Duration::from_secs(5);
                }
            }
        }
    }

    fn open(&mut self) {
        match self.model {
            Some(Model::Nk65) => self.open_via(),
            Some(Model::ProXTkl) => self.open_logi(),
            None => {}
        }
        if self.dev.is_none() {
            self.next_open = Instant::now() + OPEN_RETRY;
        }
    }

    fn drop_dev(&mut self, error: Option<String>) {
        self.set_anim(None);
        self.dev = None;
        self.keymap_due = None;
        self.via_values.clear();
        self.kit_colors = None;
        self.macro_buffer.clear();
        self.macro_sync = MacroSync::Unavailable;
        self.status = Status { error, ..Status::default() };
        self.next_open = Instant::now() + OPEN_RETRY;
        if self.lighting.desired.is_some() {
            self.dirty = true;
        }
    }

    fn publish(&self) {
        let shared = self.app.state::<Shared>();
        let firmware_changed = {
            let mut status = shared.status.lock().unwrap();
            let changed = status.firmware_pending() != self.status.firmware_pending();
            *status = self.status.clone();
            changed
        };
        let _ = self.app.emit("keyboard", &self.status);
        if firmware_changed {
            // Loadouts that change this keyboard become available again after restore.
            crate::tray::refresh(&self.app);
        } else {
            crate::tray::refresh_status(&self.app);
        }
    }

    fn apply(&mut self) {
        match &self.dev {
            Some(Dev::Via(_)) => self.apply_via(),
            Some(Dev::Logi(_)) => self.apply_logi(),
            None => {}
        }
    }

    // ---------- NK65 ----------

    fn backup_path(&self) -> Option<std::path::PathBuf> {
        Some(self.app.path().app_config_dir().ok()?.join("nk65-backup.json"))
    }

    fn load_backup(&self) -> Option<Backup> {
        let text = std::fs::read_to_string(self.backup_path()?).ok()?;
        serde_json::from_str(&text).ok()
    }

    /// Keep what is on the board now as the backup.
    fn save_backup(&self, before_flash: bool) -> bool {
        let Some(path) = self.backup_path() else { return false };
        match Backup::save_current(&path, &self.status, self.macro_sync, &self.macro_buffer, before_flash) {
            Ok(saved) => saved,
            Err(e) => {
                log::error!("failed to save the NK65 backup: {e}");
                false
            }
        }
    }

    /// After a flash the board comes back with the firmware's default keymap:
    /// offer the backup instead of overwriting it.
    fn check_backup(&mut self) {
        match self.load_backup() {
            Some(b) if b.needs_restore(&self.status, &self.macro_buffer) => {
                self.status.restore = Some(b.protocol);
            }
            _ => { self.save_backup(false); }
        }
    }

    fn restore_backup(&mut self) {
        let Some(b) = self.load_backup() else {
            crate::logging::set_error(&mut self.status.error, "keyboard", "Can't read the saved keyboard backup.".into());
            return;
        };
        let Some(keymap) = b.keymap_for(&self.status) else {
            crate::logging::set_error(&mut self.status.error, "keyboard", "The backed-up keymap doesn't fit this keyboard layout.".into());
            return;
        };
        // Check the destination before changing any keys. A failed read or
        // firmware without macro storage must not turn a restore into a wipe.
        let macros = if b.macros.is_empty() {
            None
        } else {
            if !self.macro_sync.readable() && !matches!(self.macro_sync, MacroSync::Repair(_)) {
                crate::logging::set_error(&mut self.status.macro_error, "keyboard", "Can't restore until the keyboard's macro memory can be read.".into());
                return;
            }
            let Some(buffer) = restore_macros(&b.macros, self.status.macros.len(), self.macro_buffer.len()) else {
                crate::logging::set_error(&mut self.status.error, "keyboard", "The backed-up macros don't fit in this firmware's macro memory.".into());
                return;
            };
            Some(buffer)
        };
        let (rows, cols) = (self.status.rows as usize, self.status.cols as usize);
        for (i, code) in keymap.into_iter().enumerate() {
            if code == self.status.keymap[i] {
                continue;
            }
            let (layer, row, col) = ((i / (rows * cols)) as u8, ((i / cols) % rows) as u8, (i % cols) as u8);
            if self.with_via(|board| board.set_keycode(layer, row, col, code)).is_err() {
                return;
            }
            self.status.keymap[i] = code;
        }
        if let Some(buffer) = macros {
            // Keep the offer and backup until the board confirms the write.
            if (buffer != self.macro_buffer || matches!(self.macro_sync, MacroSync::Repair(_))) && !self.store_macros(&buffer) {
                return;
            }
            if self.owned_macros.is_some() {
                self.macro_sync.queue_write(Instant::now());
            }
        }
        self.status.restore = None;
        self.status.error = None;
        self.save_backup(false);
    }

    /// The board's keymap goes into the profiles, then the active profile on
    /// the board. Waits while the board has a backup to offer: until that's
    /// answered it holds firmware defaults, not a profile.
    fn take_in_keymap(&mut self) {
        if self.status.restore.is_some() || self.status.keymap.is_empty() {
            return;
        }
        super::state::board_read(&self.app, &self.status.keymap, self.status.protocol.unwrap_or(0));
        self.keymap_due = Some(Instant::now() + KEYS_UP_WAIT);
    }

    fn write_keymap(&mut self) {
        self.keymap_due = None;
        if self.status.restore.is_some() {
            return;
        }
        let (rows, cols) = (self.status.rows as usize, self.status.cols as usize);
        let (id, keymap) = super::state::active_keymap(&self.app);
        if rows * cols == 0 || keymap.len() != self.status.keymap.len() {
            return;
        }
        let changes = Config::keymap_changes(&self.status.keymap, &keymap);
        if !changes.is_empty() && super::state::set_on_board(&self.app, "").is_err() {
            crate::logging::set_error(&mut self.status.error, "keyboard", KEYMAP_PAUSED.into());
            self.keymap_due = Some(Instant::now());
            self.keymap_retry = Instant::now() + APPLY_RETRY;
            return;
        }
        if self.status.error.as_deref() == Some(KEYMAP_PAUSED) {
            self.status.error = None;
        }
        for &(i, code) in &changes {
            let (layer, row, col) = ((i / (rows * cols)) as u8, ((i / cols) % rows) as u8, (i % cols) as u8);
            if self.with_via(|board| board.set_keycode(layer, row, col, code)).is_err() {
                // A lost board reconnects and comes back here; anything else tries again.
                if self.dev.is_some() {
                    self.keymap_due = Some(Instant::now());
                    self.keymap_retry = Instant::now() + APPLY_RETRY;
                }
                return;
            }
            self.status.keymap[i] = code;
        }
        super::state::keymap_written(&self.app, &id, &keymap);
        if !changes.is_empty() {
            self.save_backup(false);
        }
    }

    fn open_via(&mut self) {
        let mut board = match via::Board::open() {
            Ok(b) => b,
            Err(e) => {
                // Still waiting for a flash to finish: keep saying so.
                self.status = Status { error: Some(e.to_string()), flashing: self.status.flashing, ..Status::default() };
                return;
            }
        };
        let info = board.info;
        let read = (|| -> via::Result<_> {
            let layers = board.layer_count()?;
            let keymap = board.keymap(layers)?;
            Ok((layers, keymap))
        })();
        let (layers, keymap) = match read {
            Ok(v) => v,
            Err(e) => {
                self.status = Status { present: true, error: Some(e.to_string()), ..Status::default() };
                return;
            }
        };
        self.status = Status {
            present: true,
            connected: true,
            name: Some(info.name.to_string()),
            lighting: Some(match board.lighting {
                via::Lighting::Wilba => "wilba",
                via::Lighting::RgbMatrix => "rgbMatrix",
            }),
            kit_firmware: board.kit.map(|k| k.version),
            kit_effects: board.kit.map(|k| [k.first_effect, k.effects]).unwrap_or_default(),
            protocol: Some(board.protocol),
            layers,
            rows: info.rows,
            cols: info.cols,
            keymap,
            ..Status::default()
        };
        let kind = board.lighting;
        self.dev = Some(Dev::Via(board));
        self.load_macros();
        if self.dev.is_none() {
            return;
        }
        self.check_backup();
        self.take_in_keymap();
        self.next_poll = Instant::now() + VIA_POLL;
        // Only first-time adoption needs a separate read. A save reads the
        // current values itself, including changes made with the Fn keys.
        let shared = self.app.state::<Shared>();
        let adopted = shared.core.lock().unwrap().adopted;
        if !adopted {
            if let Err(e) = self.read_via_lighting() {
                // Never paint the startup defaults over lighting we couldn't adopt.
                self.dirty = false;
                if matches!(e, via::Error::Timeout) {
                    self.drop_dev(Some(e.to_string()));
                }
                return;
            }
            if super::state::adopt_board_lighting(&self.app, kind, &self.via_values) {
                self.lighting = Lighting::default();
            }
        } else {
            // State sends both startup and previews without a save flag.
            // The config is authoritative for what survives a power cycle.
            let config = shared.core.lock().unwrap();
            self.lighting.reconnect(config.active_preset(), config.idle_off);
        }
        self.dirty = self.lighting.desired.is_some();
        self.next_apply = Instant::now();
    }

    fn with_via<T>(&mut self, f: impl FnOnce(&mut via::Board) -> via::Result<T>) -> via::Result<T> {
        self.via_request(f, |s| &mut s.error)
    }

    fn via_request<T>(&mut self, f: impl FnOnce(&mut via::Board) -> via::Result<T>, error: fn(&mut Status) -> &mut Option<String>) -> via::Result<T> {
        let Some(Dev::Via(board)) = self.dev.as_mut() else { return Err(via::Error::NotFound) };
        let result = f(board);
        match &result {
            Err(via::Error::Hid(e)) => self.drop_dev(Some(e.to_string())),
            Err(e) => crate::logging::set_error(error(&mut self.status), "keyboard", e.to_string()),
            Ok(_) => {}
        }
        result
    }

    /// A cheap request so an unplugged board is noticed.
    fn poll_via(&mut self) {
        self.next_poll = Instant::now() + VIA_POLL;
        let want_pcb = self.status.pcb.is_none() && self.status.kit_firmware.is_some_and(|v| v >= 2);
        if let Some(Dev::Via(board)) = self.dev.as_mut() {
            // Both keep the connection checked; the PCB question stops once answered.
            let r = if want_pcb { board.kit_pcb() } else { board.layer_count() };
            match r {
                Ok(seen) if want_pcb => {
                    let pcb = match seen {
                        1 => Some("v1"),
                        2 => Some("v1.4"),
                        _ => None,
                    };
                    if pcb.is_some() {
                        self.status.pcb = pcb;
                        self.publish();
                    }
                }
                Ok(_) => {}
                Err(via::Error::Hid(e)) => self.drop_dev(Some(e.to_string())),
                Err(via::Error::Timeout) => self.drop_dev(Some("the keyboard stopped answering".into())),
                Err(_) => {}
            }
        }
    }

    fn load_macros(&mut self) {
        self.read_macros();
        if self.owned_macros.is_some() {
            self.macro_sync.queue_write(Instant::now());
        }
    }

    fn read_macros(&mut self) {
        let read = self.via_request(|b| {
            let count = b.macro_count()?;
            Ok((count, if count == 0 { vec![] } else { b.macro_buffer()? }))
        }, |s| &mut s.macro_error);
        self.macro_sync = MacroSync::after_read(&read, Instant::now());
        if !self.macro_sync.readable() {
            if matches!(read, Ok((1.., _))) {
                crate::logging::set_error(&mut self.status.macro_error, "keyboard",
                    "The keyboard returned incomplete macro memory. The saved backup has been kept.".into());
            }
            self.status.macro_space = 0;
            self.status.macros.clear();
            self.macro_buffer.clear();
            return;
        }
        let Ok((count, buffer)) = read else { return };
        self.status.macro_error = None;
        self.status.macro_space = buffer.len();
        self.status.macros =
            via::macros::split(&buffer, count as usize).iter().map(|m| via::macros::decode(m).into_iter().map(Into::into).collect()).collect();
        self.macro_buffer = buffer;
    }

    /// Put the macros kit owns into their onboard slots, keeping the others.
    /// Tried again later if the board can't take them now.
    fn write_macros(&mut self) {
        let sync = std::mem::replace(&mut self.macro_sync, MacroSync::Ready);
        let (buffer, warning) = match sync.next_buffer(&self.macro_buffer, self.status.macros.len(), self.owned_macros.as_ref()) {
            Ok(Some(buffer)) => (buffer, None),
            Ok(None) => {
                self.status.macro_error = None;
                return;
            }
            Err(error) => {
                crate::logging::set_error(&mut self.status.macro_error, "keyboard", error.into());
                if !matches!(sync, MacroSync::Repair(_)) {
                    return;
                }
                // Even an oversized replacement must leave the previous
                // macros usable after an interrupted EEPROM write.
                (self.macro_buffer.clone(), Some(error.to_string()))
            }
        };
        if self.store_macros(&buffer) {
            self.status.macro_error = warning;
            self.save_backup(false);
        }
    }

    fn store_macros(&mut self, buffer: &[u8]) -> bool {
        match self.via_request(|b| b.set_macro_buffer(buffer), |s| &mut s.macro_error) {
            Ok(()) => {
                self.read_macros();
                if self.macro_sync.readable() && self.macro_buffer != buffer {
                    crate::logging::set_error(&mut self.status.macro_error, "keyboard", "The keyboard didn't confirm the macro write.".into());
                    self.macro_sync.queue_write(Instant::now() + APPLY_RETRY);
                    return false;
                }
                self.macro_sync.readable()
            }
            Err(via::Error::Timeout) => {
                // Retry edits from the last complete buffer. Restore stays
                // an explicit choice and never runs from the timer.
                self.macro_sync = MacroSync::Repair(Instant::now() + APPLY_RETRY);
                false
            }
            Err(_) => {
                self.macro_sync = MacroSync::Unavailable;
                false
            }
        }
    }

    fn lighting_kind(&self) -> Option<via::Lighting> {
        match &self.dev {
            Some(Dev::Via(b)) => Some(b.lighting),
            _ => None,
        }
    }

    fn read_via_lighting(&mut self) -> via::Result<()> {
        let kind = self.lighting_kind().ok_or(via::Error::NotFound)?;
        for value in via_values(kind) {
            let v = self.with_via(|b| b.get_value(value))?;
            self.via_values.insert(value as u8, v);
        }
        if self.kit_colors_supported() {
            self.kit_colors = Some(self.with_via(|b| b.kit_colors())?);
        }
        Ok(())
    }

    fn kit_colors_supported(&self) -> bool {
        self.status.kit_firmware.is_some_and(|v| v >= KIT_COLORS_FROM) && self.lighting_kind() == Some(via::Lighting::RgbMatrix)
    }

    fn apply_via(&mut self) {
        self.dirty = false;
        let Some((p, save)) = self.lighting.via_plan(self.lights_out) else { return };
        if self.lights_out {
            self.set_anim(None);
            let _ = self.write_via(&p);
            return;
        }
        if let Some(committed) = &save {
            if let Err(e) = self.save_via(committed) {
                if matches!(e, via::Error::Timeout) {
                    self.lighting.pending_save = save;
                    self.dirty = true;
                    self.next_apply = Instant::now() + APPLY_RETRY;
                }
                return;
            }
        }
        // Put a later preview on top only after the commit is complete.
        if save.as_ref() != Some(&p) && self.show_via(&p).is_err() {
            return;
        }
        self.set_anim(anim::is_kit(p.effect).then(|| Anim::new(&p, Instant::now())));
    }

    fn show_via(&mut self, p: &Preset) -> via::Result<()> {
        self.write_via(p)?;
        self.write_kit_colors(p)
    }

    fn save_via(&mut self, p: &Preset) -> via::Result<()> {
        self.read_via_lighting()?;
        self.show_via(p)?;
        let (base, colors) = self.lighting.channels_to_save(p, self.kit_colors_supported());
        if base {
            self.with_via(|b| b.save_lighting())?;
            self.lighting.unsaved_base = false;
        }
        if colors {
            self.with_via(|b| b.save_kit_colors())?;
            self.lighting.unsaved_colors = false;
        }
        Ok(())
    }

    fn set_lights_out(&mut self, out: bool) {
        if out == self.lights_out {
            return;
        }
        self.lights_out = out;
        if matches!(self.dev, Some(Dev::Via(_))) {
            self.apply_via();
            if !out {
                // Just after sleep the board may still be coming back, and nothing
                // else would notice a lost write. Only what's missing gets sent.
                self.dirty = true;
                self.next_apply = Instant::now() + APPLY_RETRY;
            }
        }
    }

    /// Write just the values that differ. A timed-out write may have reached
    /// the board, so keep the channel dirty until a save is acknowledged.
    fn write_via(&mut self, p: &Preset) -> via::Result<()> {
        let kind = self.lighting_kind().ok_or(via::Error::NotFound)?;
        let kit_first = self.status.kit_firmware.map(|_| self.status.kit_effects[0]);
        for (value, data) in via_target(kind, p, kit_first) {
            if self.via_values.get(&(value as u8)) == Some(&data) {
                continue;
            }
            // Single-byte values only take the first byte.
            let len = if matches!(value, via::Value::Brightness | via::Value::Effect | via::Value::Speed) { 1 } else { 2 };
            self.lighting.unsaved_base = true;
            self.with_via(|b| b.set_value(value, &data[..len]))?;
            self.via_values.insert(value as u8, data);
        }
        Ok(())
    }

    /// kit's firmware 4+: the second color and background level its effects use.
    fn write_kit_colors(&mut self, p: &Preset) -> via::Result<()> {
        if !self.kit_colors_supported() {
            return Ok(());
        }
        let [h, s] = to_hue_sat(parse_color(&p.color2).unwrap_or([255, 255, 255]));
        let want = [h, s, (p.background.min(100) as u16 * 255 / 100) as u8];
        if self.kit_colors == Some(want) {
            return Ok(());
        }
        self.lighting.unsaved_colors = true;
        self.with_via(|b| b.set_kit_colors(want))?;
        self.kit_colors = Some(want);
        Ok(())
    }

    /// Start or stop a kit effect, with the key counting and sound meter it needs.
    fn set_anim(&mut self, next: Option<Anim>) {
        let effect = next.as_ref().map(|a| a.effect);
        let keys = effect.is_some_and(anim::wants_keys);
        input::set_key_watch(keys);
        self.presses = input::key_presses();
        if !effect.is_some_and(anim::wants_sound) {
            self.meter = None;
        }
        self.anim = next;
        self.next_frame = Instant::now();
    }

    /// One frame of the kit effect: only values that changed go to the board.
    fn animate(&mut self) {
        let now = Instant::now();
        self.next_frame = now + anim::FRAME;
        let Some(effect) = self.anim.as_ref().map(|a| a.effect) else { return };
        let count = input::key_presses();
        let presses = count.wrapping_sub(self.presses);
        self.presses = count;
        let mut peak = 0.0;
        if anim::wants_sound(effect) {
            if now >= self.next_meter {
                self.next_meter = now + METER_REOPEN;
                self.meter = sysaudio::PeakMeter::open().ok();
            }
            peak = self.meter.as_ref().and_then(|m| m.peak().ok()).unwrap_or(0.0);
        }
        let Some(a) = self.anim.as_mut() else { return };
        let frame = a.frame(now, presses, peak);
        for (value, data) in [(via::Value::Brightness, [frame.brightness, 0]), (via::Value::Color1, frame.hue_sat)] {
            if self.via_values.get(&(value as u8)) == Some(&data) {
                continue;
            }
            let len = if value == via::Value::Brightness { 1 } else { 2 };
            self.lighting.unsaved_base = true;
            if self.with_via(|b| b.set_value(value, &data[..len])).is_err() {
                return;
            }
            self.via_values.insert(value as u8, data);
        }
    }

    // ---------- PRO X TKL ----------

    fn open_logi(&mut self) {
        let dev = match hidpp::Device::open(hidpp::Kind::Keyboard) {
            Ok(d) => d,
            Err(e) => {
                let present = !matches!(e, hidpp::Error::NoInterface);
                self.status = Status { present, error: Some(e.to_string()), ..Status::default() };
                return;
            }
        };
        let mut logi = Box::new(Logi { dev, zones: vec![], rgb_index: None, wireless_index: None });
        logi.wireless_index = logi.dev.feature_index(hidpp::feature::WIRELESS_STATUS).ok();
        logi.rgb_index = logi.dev.feature_index(hidpp::feature::RGB_EFFECTS).ok();
        let name = logi.dev.name().ok();
        self.status = Status { present: true, connected: true, name, lighting: Some("lightsync"), ..Status::default() };
        self.dev = Some(Dev::Logi(logi));
        self.on_wake();
    }

    /// The keyboard (re)connected: take the lights and paint them again.
    fn on_wake(&mut self) {
        let Some(Dev::Logi(l)) = self.dev.as_mut() else { return };
        if l.zones.is_empty() {
            if let Ok(zones) = l.dev.rgb_zones() {
                l.zones = zones;
            }
            let mut effects: Vec<u16> = l.zones.iter().flat_map(|z| z.effects.iter().map(|e| e.id)).collect();
            effects.sort_unstable();
            effects.dedup();
            self.status.effects = effects;
            if let Ok(zones) = l.dev.per_key_zones() {
                self.status.zones = zones;
            }
        }
        self.status.lights_asleep = false;
        self.dirty = self.lighting.desired.is_some();
        self.next_apply = Instant::now();
        self.next_battery = Instant::now();
    }

    fn with_logi<T>(&mut self, f: impl FnOnce(&mut Logi) -> hidpp::Result<T>) -> Option<T> {
        let Some(Dev::Logi(l)) = self.dev.as_mut() else { return None };
        match f(l) {
            Ok(v) => {
                if !self.status.connected {
                    self.status.connected = true;
                    self.on_wake();
                }
                self.status.error = None;
                Some(v)
            }
            Err(hidpp::Error::Hid(e)) => {
                self.drop_dev(Some(e.to_string()));
                None
            }
            Err(e @ hidpp::Error::Timeout) => {
                self.status.connected = false;
                crate::logging::set_error(&mut self.status.error, "keyboard", e.to_string());
                None
            }
            Err(e) => {
                crate::logging::set_error(&mut self.status.error, "keyboard", e.to_string());
                None
            }
        }
    }

    fn service_logi(&mut self) {
        // Also while it seems gone: a wireless-status event may never come (or the feature may be
        // missing), and an answer here is what brings it back (`with_logi` calls `on_wake`).
        if Instant::now() >= self.next_battery {
            self.next_battery = Instant::now() + BATTERY_EVERY;
            if let Some((pct, charging)) = self.with_logi(|l| l.dev.battery()) {
                self.status.battery = Some(pct);
                self.status.charging = charging;
            }
        }
        let wait = if self.status.connected { EVENT_WAIT_MS } else { EVENT_WAIT_ASLEEP_MS };
        let Some(Dev::Logi(l)) = self.dev.as_mut() else { return };
        let (rgb, wireless) = (l.rgb_index, l.wireless_index);
        match l.dev.read_event(wait) {
            Ok(Some((index, function, params))) if Some(index) == rgb && function >> 4 == 1 => {
                // onUserActivity: 0 = idle, anything else = typing again.
                self.set_lights_awake(params[0] != 0);
            }
            Ok(Some((index, _, _))) if Some(index) == wireless => {
                self.status.connected = true;
                self.on_wake();
            }
            Ok(_) => {}
            Err(e) => self.drop_dev(Some(e.to_string())),
        }
        // Commands are drained at the top of the loop.
        std::thread::yield_now();
    }

    fn set_lights_awake(&mut self, awake: bool) {
        if awake == !self.status.lights_asleep {
            return;
        }
        if awake {
            self.status.lights_asleep = false;
            let _ = self.with_logi(|l| {
                l.dev.set_rgb_power(true)?;
                l.dev.set_sw_control(hidpp::sw_control::ACTIVE)
            });
            self.dirty = true;
            self.next_apply = Instant::now();
        } else {
            self.status.lights_asleep = true;
            let _ = self.with_logi(|l| {
                l.dev.set_sw_control(hidpp::sw_control::IDLE)?;
                l.dev.set_rgb_power(false)
            });
        }
    }

    fn apply_logi(&mut self) {
        self.dirty = false;
        if self.status.lights_asleep || !self.status.connected {
            // Painted again on wake.
            self.dirty = !self.status.connected;
            self.next_apply = Instant::now() + APPLY_RETRY;
            return;
        }
        let Some((p, idle_off)) = self.lighting.desired.clone() else { return };
        let per_key = self.status.zones.clone();
        let result = self.with_logi(|l| {
            let _ = l.dev.ensure_host_mode();
            l.dev.set_sw_control(hidpp::sw_control::ACTIVE)?;
            let _ = l.dev.set_rgb_timeouts(idle_off, idle_off);
            let base = scaled(&p.color1, p.brightness);
            let wanted = if p.brightness == 0 { 0 } else { p.effect };
            for zone in &l.zones {
                let (index, id) = pick_effect(zone, wanted);
                l.dev.set_rgb_effect(zone.index, index, logi_params(id, &p, base))?;
            }
            if wanted == 1 && !p.keys.is_empty() && !per_key.is_empty() {
                let keys: Vec<(u8, [u8; 3])> = per_key
                    .iter()
                    .map(|&z| (z, p.keys.get(&z).map(|c| scaled(c, p.brightness)).unwrap_or(base)))
                    .collect();
                l.dev.set_per_key(&keys)?;
            }
            Ok(())
        });
        if result.is_none() {
            self.dirty = true;
            self.next_apply = Instant::now() + APPLY_RETRY;
        }
    }

    fn release(&mut self) {
        if let Some(Dev::Via(_)) = self.dev {
            // Leave the board on the stored base, not wherever the effect was.
            if self.anim.is_some() || self.lights_out {
                self.set_anim(None);
                if let Some((p, _)) = self.lighting.desired.clone() {
                    let _ = self.write_via(&p);
                }
            }
            return;
        }
        if !matches!(self.dev, Some(Dev::Logi(_))) {
            return;
        }
        let _ = self.with_logi(|l| {
            l.dev.set_sw_control(hidpp::sw_control::RELEASE)?;
            // Back to the onboard profile, which owns the lights from here.
            let f = l.dev.feature_index(hidpp::feature::ONBOARD_PROFILES)?;
            l.dev.request(f, 1, &[0x01])?;
            Ok(())
        });
    }
}

/// Rebuild complete slots for the new firmware. A smaller slot count or
/// buffer must never silently discard part of a backup.
fn restore_macros(backup: &[u8], count: usize, size: usize) -> Option<Vec<u8>> {
    if count == 0 || backup.last() != Some(&0) || backup.split(|&b| b == 0).skip(count).any(|s| !s.is_empty()) {
        return None;
    }
    via::macros::join(&via::macros::split(backup, count), size)
}

/// `p` with every light off. Effect 0 turns the whole board off on both
/// firmwares; the rest of `p` stays, so coming back only rewrites what this changes.
fn lights_out(p: Preset) -> Preset {
    Preset { effect: 0, brightness: 0, indicators: Default::default(), ..p }
}

fn via_values(kind: via::Lighting) -> Vec<via::Value> {
    use via::Value::*;
    match kind {
        via::Lighting::Wilba => vec![Brightness, Effect, Speed, Color1, Color2, CapsOn, CapsColor, Layer1On, Layer1Color, Layer2On, Layer2Color, Layer3On, Layer3Color],
        via::Lighting::RgbMatrix => vec![Brightness, Effect, Speed, Color1],
    }
}

/// The values an NK65 should hold for `p`. `kit_first` is the first kit effect
/// number when the board runs kit's firmware.
fn via_target(kind: via::Lighting, p: &Preset, kit_first: Option<u8>) -> Vec<(via::Value, [u8; 2])> {
    use via::Value::*;
    let hs = |c: &str| to_hue_sat(parse_color(c).unwrap_or([255, 255, 255]));
    let brightness = (p.brightness as u16 * 255 / 100) as u8;
    // kit's own effects play over Solid (effect 1 on both firmwares).
    let effect = if anim::is_kit(p.effect) { 1 } else { p.effect.min(255) as u8 };
    let mut color1 = hs(&p.color1);
    let mut speed = (p.speed as u16 * 255 / 100) as u8;
    if kind == via::Lighting::RgbMatrix {
        // Rainbow effects take only the saturation from the color, so a white or
        // pale pick would wash them out: they get full color instead.
        if rgb_matrix_rainbow(effect, kit_first) {
            color1[1] = 255;
        }
        // Alphas / mods turns the modifier keys `speed` steps around the hue wheel.
        if effect == ALPHAS_MODS {
            speed = hs(&p.color2)[0].wrapping_sub(color1[0]);
        }
    }
    let mut out = vec![(Brightness, [brightness, 0]), (Effect, [effect, 0]), (Color1, color1)];
    match kind {
        via::Lighting::Wilba => {
            out.push((Speed, [(p.speed as u16 * 3 / 100) as u8, 0]));
            out.push((Color2, hs(&p.color2)));
            let slots = [(CapsOn, CapsColor), (Layer1On, Layer1Color), (Layer2On, Layer2Color), (Layer3On, Layer3Color)];
            for (i, (on, color)) in slots.into_iter().enumerate() {
                match &p.indicators[i] {
                    Some(c) => {
                        out.push((on, [254, 0]));
                        out.push((color, hs(c)));
                    }
                    None => out.push((on, [255, 0])),
                }
            }
        }
        via::Lighting::RgbMatrix => out.push((Speed, [speed, 0])),
    }
    out
}

const ALPHAS_MODS: u8 = 2;

/// kit's firmware version that has a second color and background level.
const KIT_COLORS_FROM: u8 = 4;

/// RGB matrix effects that run through the rainbow by themselves: the cycles,
/// beacons and pinwheels (12-22), Typing heatmap (31), Splash and Multi-splash
/// (41, 42), and kit's Prism ripple (the second kit effect).
fn rgb_matrix_rainbow(effect: u8, kit_first: Option<u8>) -> bool {
    matches!(effect, 12..=22 | 31 | 41 | 42) || kit_first.is_some_and(|f| effect == f.wrapping_add(1))
}

fn scaled(color: &str, brightness: u8) -> [u8; 3] {
    parse_color(color).unwrap_or([255, 255, 255]).map(|c| (c as u16 * brightness as u16 / 100) as u8)
}

/// The zone's effect closest to `wanted` (cycle, wave and ripple come in two
/// generations), falling back to static. Returns (index, id).
fn pick_effect(zone: &hidpp::RgbZone, wanted: u16) -> (u8, u16) {
    let family: &[u16] = match wanted {
        0 => &[0x00],
        3 => &[0x03, 0x15],
        4 => &[0x04, 0x16],
        10 => &[0x0A, 0x02],
        11 => &[0x0B, 0x17],
        _ => &[0x01],
    };
    family
        .iter()
        .find_map(|id| zone.effects.iter().find(|e| e.id == *id))
        .or_else(|| zone.effects.iter().find(|e| e.id == 0x01))
        .map(|e| (e.index, e.id))
        .unwrap_or((0, 0x01))
}

/// The 10 parameter bytes of a 0x8071 effect (layouts from Solaar's LEDEffects).
fn logi_params(id: u16, p: &Preset, rgb: [u8; 3]) -> [u8; 10] {
    let mut b = [0u8; 10];
    // Slow (20 s) to fast (1 s) for animations that take a period in ms.
    let period = (20_000 - p.speed as u32 * 190) as u16;
    let [ph, pl] = period.to_be_bytes();
    let intensity = p.brightness;
    match id {
        0x00 => {}
        0x02 => {
            b[..3].copy_from_slice(&rgb);
            b[3] = 100 - p.speed.min(99);
        }
        0x03 => {
            b[5..7].copy_from_slice(&[ph, pl]);
            b[7] = intensity;
        }
        0x04 => {
            b[6..8].copy_from_slice(&[ph, pl]);
            b[9] = 1;
        }
        0x0A => {
            b[..3].copy_from_slice(&rgb);
            b[3..5].copy_from_slice(&[ph, pl]);
            b[6] = intensity;
        }
        0x0B | 0x17 => {
            b[..3].copy_from_slice(&rgb);
            let ripple = (200 - p.speed as u16 * 198 / 100).to_be_bytes();
            if id == 0x0B {
                b[4..6].copy_from_slice(&ripple);
            } else {
                b[3] = 255;
                b[6..8].copy_from_slice(&ripple);
            }
        }
        0x15 | 0x16 => {
            b[1] = 255;
            b[6..8].copy_from_slice(&[ph, pl]);
            b[8] = intensity;
            if id == 0x16 {
                b[9] = 1;
            }
        }
        _ => b[..3].copy_from_slice(&rgb),
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macro_timeouts_back_off_even_with_new_edits_or_a_pending_restore() {
        let now = Instant::now();
        let mut sync = MacroSync::after_read(&Err(via::Error::Timeout), now);
        sync.queue_write(now);
        let retry = sync.deadline(false).unwrap();
        assert!(retry > now);
        assert_eq!(sync.deadline(true), Some(retry));
        assert!(!sync.readable());

        sync = MacroSync::after_read(&Err(via::Error::Timeout), retry);
        assert_eq!(sync.deadline(false), Some(retry + APPLY_RETRY));
        sync = MacroSync::after_read(&Ok((2, vec![0; 8])), retry + APPLY_RETRY);
        assert!(sync.readable());
        assert_eq!(sync.deadline(false), None);
        sync.queue_write(retry + APPLY_RETRY);
        assert_eq!(sync.deadline(true), None);
        assert_eq!(sync.deadline(false), Some(retry + APPLY_RETRY));
    }

    #[test]
    fn unusable_macro_memory_never_arms_a_timer_or_allows_a_backup() {
        let now = Instant::now();
        for read in [
            Err(via::Error::Unsupported),
            Ok((0, vec![0; 8])),
            Ok((2, vec![])),
            Ok((2, vec![0])),
            Ok((2, b"xy\0".to_vec())),
            Ok((1, vec![0, 0xff])),
        ] {
            let mut sync = MacroSync::after_read(&read, now);
            sync.queue_write(now);
            assert!(!sync.readable());
            assert_eq!(sync.deadline(false), None);
            assert_eq!(sync.deadline(true), None);
        }
    }

    #[test]
    fn a_write_retry_waits_for_both_the_backoff_and_the_restore_decision() {
        let now = Instant::now();
        let mut sync = MacroSync::Write(now + APPLY_RETRY);
        sync.queue_write(now);
        assert_eq!(sync.deadline(false), Some(now + APPLY_RETRY));
        assert_eq!(sync.deadline(true), None);
    }

    #[test]
    fn an_interrupted_macro_write_must_finish_even_after_undo_or_unbinding() {
        let now = Instant::now();
        let good = b"x\0via\0\0\0";
        let undo = BTreeMap::from([(0, b"x".to_vec())]);
        let edit = BTreeMap::from([(0, b"y".to_vec())]);
        for owned in [None, Some(&undo), Some(&edit)] {
            let mut sync = MacroSync::Repair(now + APPLY_RETRY);
            sync.assignments_changed(owned.is_some(), now);
            assert_eq!(sync.deadline(false), Some(now + APPLY_RETRY));
            assert_eq!(sync.deadline(true), None);
            assert!(!sync.readable());
            let next = sync.next_buffer(good, 2, owned).unwrap().unwrap();
            assert_eq!(next, if owned == Some(&edit) { b"y\0via\0\0\0" } else { good });
        }
        assert_eq!(MacroSync::Ready.next_buffer(good, 2, Some(&undo)), Ok(None));
    }

    #[test]
    fn flash_backup_needs_a_complete_read_and_a_successful_save() {
        let file = std::env::temp_dir().join(format!("kit-nk65-backup-{}.json", std::process::id()));
        let status = Status { protocol: Some(13), rows: 1, cols: 2, layers: 1, keymap: vec![4, 5], ..Default::default() };
        let waiting = MacroSync::Read(Instant::now() + APPLY_RETRY);
        assert!(!Backup::save_current(&file, &status, waiting, &[], true).unwrap());
        assert!(Backup::save_current(&file, &status, MacroSync::Ready, b"abc\0", true).unwrap());
        assert!(Backup::save_current(&file.join("bad.json"), &status, MacroSync::Ready, b"x\0", true).is_err());
        assert!(!Backup::save_current(&file, &status, waiting, &[], false).unwrap());
        let snapshot: Backup = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(snapshot.macros, b"abc\0");
        assert_eq!(snapshot.keymap, status.keymap);
        assert!(!snapshot.needs_restore(&status, b"abc\0"));
        assert!(snapshot.needs_restore(&status, b"\0\0\0\0"));
        assert!(snapshot.needs_restore(&status, &[]));
        let reset = Status { keymap: vec![12, 13], ..status.clone() };
        assert!(snapshot.needs_restore(&reset, b"abc\0"));
        // A normal reconnect can contain legitimate edits from another PC.
        let regular = Backup { before_flash: false, ..snapshot };
        assert!(!regular.needs_restore(&reset, b"def\0"));
        assert!(regular.needs_restore(&Status { kit_firmware: Some(4), ..status }, b"abc\0"));
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn restore_translates_both_ways_and_rejects_incomplete_matrices() {
        let mut saved = Backup { protocol: 9, rows: 1, cols: 2, layers: 1, keymap: vec![0x5101, 6], ..Default::default() };
        let mut target = Status { protocol: Some(13), rows: 1, cols: 2, layers: 1, keymap: vec![4, 5], ..Default::default() };
        assert_eq!(saved.keymap_for(&target), Some(vec![0x5221, 6]));
        saved.protocol = 13;
        saved.keymap[0] = 0x5221;
        target.protocol = Some(9);
        assert_eq!(saved.keymap_for(&target), Some(vec![4, 6]));
        saved.layers = 2;
        assert!(saved.keymap_for(&target).is_none());
        saved.keymap.extend([1, 7]);
        assert!(saved.keymap_for(&target).is_none());
        saved.keymap[3] = 1;
        assert_eq!(saved.keymap_for(&target), Some(vec![4, 6]));
        target.keymap.pop();
        assert!(saved.keymap_for(&target).is_none());
        target.rows = 2;
        target.cols = 1;
        target.keymap.push(5);
        assert!(saved.keymap_for(&target).is_none());
    }

    #[test]
    fn restoring_requires_room_for_every_nonempty_macro() {
        let backup = b"a\0bc\0\0\0\0";
        assert_eq!(restore_macros(backup, 2, 5), Some(b"a\0bc\0".to_vec()));
        assert_eq!(restore_macros(backup, 2, 4), None);
        assert_eq!(restore_macros(backup, 1, 8), None);
        assert_eq!(restore_macros(backup, 0, 8), None);
        assert_eq!(restore_macros(b"a\0\xff", 2, 8), None);
    }

    #[test]
    fn matching_save_is_consumed_before_the_next_preview() {
        let mut lighting = Lighting::default();
        let active = Preset::default();
        lighting.set(active.clone(), 300, true);
        assert_eq!(lighting.via_plan(false), Some((active.clone(), Some(active.clone()))));
        let preview = Preset { brightness: 37, ..active };
        lighting.set(preview.clone(), 300, false);
        assert_eq!(lighting.via_plan(false), Some((preview, None)));
    }

    #[test]
    fn sleep_defers_the_exact_commit_and_never_stores_a_newer_preview() {
        let mut lighting = Lighting::default();
        let active = Preset::default();
        let preview = Preset { background: 65, ..active.clone() };
        lighting.set(active.clone(), 300, true);
        lighting.set(preview.clone(), 300, false);
        assert_eq!(lighting.via_plan(true), Some((lights_out(preview.clone()), None)));
        assert_eq!(lighting.via_plan(false), Some((preview.clone(), Some(active))));
        assert_eq!(lighting.via_plan(false), Some((preview, None)));
    }

    #[test]
    fn reconnect_saves_the_config_and_keeps_the_preview_temporary() {
        let mut lighting = Lighting::default();
        let active = Preset::default();
        let preview = Preset { brightness: 17, ..active.clone() };
        lighting.set(preview.clone(), 300, false);
        lighting.reconnect(&active, 300);
        assert_eq!(lighting.via_plan(false), Some((preview.clone(), Some(active))));
        assert_eq!(lighting.via_plan(false), Some((preview, None)));
    }

    #[test]
    fn a_powered_reconnect_keeps_each_preview_channel_until_committed() {
        let p = Preset::default();
        let mut lighting = Lighting { unsaved_base: true, unsaved_colors: true, ..Lighting::default() };
        lighting.reconnect(&p, 300);
        assert_eq!(lighting.channels_to_save(&p, true), (true, true));
        lighting.unsaved_base = false;
        assert_eq!(lighting.channels_to_save(&p, true), (false, true));
        assert_eq!(lighting.channels_to_save(&p, false), (false, false));
        lighting.unsaved_colors = false;
        assert_eq!(lighting.channels_to_save(&p, true), (false, false));
    }

    fn value(out: &[(via::Value, [u8; 2])], v: via::Value) -> [u8; 2] {
        out.iter().find(|(x, _)| *x == v).unwrap().1
    }

    #[test]
    fn lights_out_turns_everything_off() {
        let mut p = Preset { effect: 45, brightness: 80, ..Preset::default() };
        p.indicators[0] = Some("#ff0000".into());
        let out = via_target(via::Lighting::Wilba, &lights_out(p.clone()), None);
        assert_eq!(value(&out, via::Value::Brightness)[0], 0);
        assert_eq!(value(&out, via::Value::Effect)[0], 0);
        assert_eq!(value(&out, via::Value::CapsOn)[0], 255);
        // Whole-board kit effects run over Solid, so this has to beat that too.
        assert!(!anim::is_kit(lights_out(Preset { effect: 200, ..p }).effect));
    }

    #[test]
    fn rainbow_effects_get_full_color() {
        let p = Preset { effect: 12, color1: "#ffffff".into(), ..Preset::default() };
        assert_eq!(value(&via_target(via::Lighting::RgbMatrix, &p, None), via::Value::Color1)[1], 255);
        let solid = Preset { effect: 1, ..p.clone() };
        assert_eq!(value(&via_target(via::Lighting::RgbMatrix, &solid, None), via::Value::Color1)[1], 0);
        // Prism ripple, the second kit effect.
        let prism = Preset { effect: 46, ..p };
        assert_eq!(value(&via_target(via::Lighting::RgbMatrix, &prism, Some(45)), via::Value::Color1)[1], 255);
    }

    #[test]
    fn alphas_mods_speed_is_the_hue_step() {
        let p = Preset { effect: 2, color1: "#ff0000".into(), color2: "#0000ff".into(), speed: 10, ..Preset::default() };
        let out = via_target(via::Lighting::RgbMatrix, &p, None);
        assert_eq!(value(&out, via::Value::Speed)[0], to_hue_sat([0, 0, 255])[0]);
    }
}
