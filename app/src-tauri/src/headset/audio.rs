//! Background thread watching Windows audio endpoints.
//!
//! When the Nova 5's endpoints appear (startup, dongle plugged in, endpoint
//! recreated by a driver update) and "keep default" is on, they become the
//! default output and input for every role. They are not forced back if you
//! later pick another device yourself.

use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sysaudio::{Endpoint, EndpointChange, EndpointNotifications, Flow};
use tauri::{AppHandle, Emitter, Manager};

use super::state::Shared;

pub enum Cmd {
    /// Make the headset the default now.
    UseHeadset,
    /// Re-check right away (after installing the APO, toggling keep-default).
    Refresh,
    /// From Core Audio. Several callbacks can describe one change.
    Endpoint(EndpointChange),
    /// Wake the health reader when the window is recreated from the tray.
    WindowOpened,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub output: Option<String>,
    pub input: Option<String>,
    pub default_output: Option<String>,
    pub default_input: Option<String>,
    /// The headset is the default for both directions and all roles.
    pub headset_is_default: bool,
    /// Noise suppression APO installed on the headset mic.
    pub apo_installed: bool,
    /// Installed, but an older DLL than the one this version of kit ships.
    pub apo_outdated: bool,
    /// kit's EQ APO installed on the headset output.
    pub eq_apo_installed: bool,
    pub eq_apo_outdated: bool,
    /// What kit's APOs in the audio engine say about themselves, when one
    /// has loaded since the audio service started.
    pub apo_health: Option<ApoHealth>,
    pub error: Option<String>,
    /// A scan has finished (the window doesn't need this).
    #[serde(skip)]
    pub scanned: bool,
}

impl Status {
    fn health_visible(&self, app: &AppHandle) -> bool {
        (self.apo_installed || self.eq_apo_installed) && app.get_webview_window("main").is_some()
    }
}

/// `kit_apo::health`'s report, read back from the registry.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ApoHealth {
    /// The audiodg process that wrote it.
    pub pid: u32,
    pub mic: MicHealth,
    pub eq: EqHealth,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MicHealth {
    /// Mic streams open now, and how many of them run the denoiser.
    pub streams: u32,
    pub denoising: u32,
    /// A mic stream at another rate than 48 kHz (passed through), if any.
    pub other_rate: u32,
    /// "notLoaded", "loading", "loaded" or "failed".
    pub model: String,
    pub model_ms: u32,
    /// Times the denoiser fell behind since the audio service started.
    pub underruns: u32,
    /// It hit an error and passes the mic through until the service restarts.
    pub failed: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EqHealth {
    pub streams: u32,
    pub rate: u32,
    pub on: bool,
    pub curve_error: bool,
    pub failed: bool,
}

/// The APOs' report, if the audio engine process that wrote it still runs
/// (a report from before the service restarted says nothing about now).
pub fn apo_health() -> Option<ApoHealth> {
    read_health(None)
}

fn read_health(previous: Option<&ApoHealth>) -> Option<ApoHealth> {
    let health: ApoHealth = serde_json::from_str(&sysaudio::apo::health()?).ok()?;
    if health.pid == 0 {
        return None;
    }
    // A protected audio engine may deny even a limited query. Check its name
    // via a snapshot on first sight and on full scans, not every health tick.
    let alive = audio_engine(health.pid).unwrap_or_else(|| {
        previous.is_some_and(|h| h.pid == health.pid)
            || crate::setup::processes().iter().any(|(pid, name)| *pid == health.pid && name == "audiodg.exe")
    });
    alive.then_some(health)
}

/// A missing PID, an exited process or PID reuse invalidates a stale report.
/// None means Windows wouldn't let us inspect the process.
fn audio_engine(pid: u32) -> Option<bool> {
    use windows::core::{Owned, HRESULT, PWSTR};
    use windows::Win32::Foundation::{ERROR_INVALID_PARAMETER, MAX_PATH, STILL_ACTIVE};
    use windows::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    unsafe {
        let process = match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(handle) => Owned::new(handle),
            Err(e) if e.code() == HRESULT::from_win32(ERROR_INVALID_PARAMETER.0) => return Some(false),
            Err(_) => return None,
        };
        let mut code = 0;
        GetExitCodeProcess(*process, &mut code).ok()?;
        if code != STILL_ACTIVE.0 as u32 {
            return Some(false);
        }
        let mut path = [0; MAX_PATH as usize];
        let mut len = path.len() as u32;
        QueryFullProcessImageNameW(*process, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut len).ok()?;
        let name = path[..len as usize].rsplit(|&c| c == b'\\' as u16).next()?;
        Some(String::from_utf16_lossy(name).eq_ignore_ascii_case("audiodg.exe"))
    }
}

const SAFETY_SCAN: Duration = Duration::from_secs(300);
const RETRY: Duration = Duration::from_secs(2);
const HEALTH_EVERY: Duration = Duration::from_secs(2);
const SETTLE: Duration = Duration::from_millis(200);

struct Schedule {
    scan_at: Instant,
    health_at: Option<Instant>,
    force: bool,
    seen: [Option<String>; 2],
    retry: [bool; 2],
    keep_default: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Work {
    Scan,
    Health,
    Wait(Duration),
}

impl Schedule {
    fn new(now: Instant) -> Self {
        Self { scan_at: now, health_at: None, force: false, seen: [None, None], retry: [false; 2], keep_default: false }
    }

    fn request(&mut self, now: Instant, cmd: Cmd) {
        let delay = match cmd {
            Cmd::UseHeadset => {
                self.force = true;
                Duration::ZERO
            }
            Cmd::Refresh => Duration::ZERO,
            Cmd::WindowOpened => {
                self.health_at = Some(now);
                return;
            }
            Cmd::Endpoint(change) => {
                if let EndpointChange::Unavailable(id) = change {
                    // A quick unplug/replug can leave the same ids in both scans.
                    for seen in &mut self.seen {
                        if seen.as_ref() == Some(&id) {
                            *seen = None;
                        }
                    }
                }
                SETTLE
            }
        };
        // A burst of notifications can't postpone the first one or a user command.
        self.scan_at = self.scan_at.min(now + delay);
    }

    fn next(&mut self, now: Instant) -> Work {
        let health = self.health_at.unwrap_or(self.scan_at);
        if now >= self.scan_at {
            Work::Scan
        } else if now >= health {
            self.health_at = Some(now + HEALTH_EVERY);
            Work::Health
        } else {
            Work::Wait(self.scan_at.min(health) - now)
        }
    }

    fn targets(&mut self, eps: &Endpoints, keep_default: bool) -> [bool; 2] {
        let ids = [&eps.output, &eps.input].map(|e| e.as_ref().map(|e| e.id.clone()));
        let force = std::mem::take(&mut self.force);
        let retry = std::mem::take(&mut self.retry);
        let targets = std::array::from_fn(|i| {
            let appeared = ids[i] != self.seen[i];
            let failed = retry[i] && !appeared && self.keep_default == keep_default;
            ids[i].is_some() && (force || (keep_default && appeared) || failed)
        });
        self.seen = ids;
        self.keep_default = keep_default;
        targets
    }

    // Retry only the endpoint that failed. Changing the default for the
    // other direction in Windows between attempts must still stick.
    fn apply_defaults<E: std::fmt::Display>(
        &mut self, eps: &Endpoints, keep_default: bool, mut set: impl FnMut(&str) -> Result<(), E>,
    ) -> Option<String> {
        let targets = self.targets(eps, keep_default);
        let mut error = None;
        for (i, ep) in [&eps.output, &eps.input].into_iter().enumerate() {
            let Some(ep) = ep.as_ref().filter(|_| targets[i]) else { continue };
            if let Err(e) = set(&ep.id) {
                self.retry[i] = true;
                error = Some(format!("Couldn't set {}: {e}", ep.name));
            }
        }
        error
    }

    fn scanned(&mut self, now: Instant, watching: bool, health_visible: bool) {
        self.scan_at = now + if watching { SAFETY_SCAN } else { RETRY };
        self.health_at = health_visible.then_some(now + HEALTH_EVERY);
    }
}

pub fn spawn(app: AppHandle, rx: Receiver<Cmd>) {
    std::thread::Builder::new()
        .name("audio".into())
        .spawn(move || run(app, rx))
        .expect("spawn audio thread");
}

fn run(app: AppHandle, rx: Receiver<Cmd>) {
    sysaudio::com_init();
    let mut status = Status::default();
    let mut notifications = None;
    let mut renew_at = Instant::now();
    let mut schedule = Schedule::new(renew_at);
    loop {
        if !crate::setup::devices(&app).headset {
            // No subscription, timer or default changes on PCs without the
            // headset selected. Setup sends Refresh when it is enabled again.
            notifications = None;
            if status != Status::default() {
                status = Status::default();
                *app.state::<Shared>().audio.lock().unwrap() = status.clone();
                let _ = app.emit("audio", &status);
            }
            let Ok(cmd) = rx.recv() else { break };
            let now = Instant::now();
            schedule = Schedule::new(now);
            schedule.request(now, cmd);
            continue;
        }
        let now = Instant::now();
        match schedule.next(now) {
            Work::Wait(wait) => {
                let cmd = match rx.recv_timeout(wait) {
                    Ok(cmd) => cmd,
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => break,
                };
                let now = Instant::now();
                for cmd in std::iter::once(cmd).chain(rx.try_iter().take(64)) {
                    schedule.request(now, cmd);
                }
                continue;
            }
            Work::Health => {
                // Closing the window destroys the webview. No health reader in the tray.
                if !status.health_visible(&app) {
                    schedule.health_at = None;
                    continue;
                }
                let health = read_health(status.apo_health.as_ref());
                if status.apo_health == health {
                    continue;
                }
                status.apo_health = health;
            }
            Work::Scan => {
                // Subscribe before scanning. Renew periodically in case a service
                // restart silently stopped notifications.
                if notifications.is_none() || now >= renew_at {
                    let tx = app.state::<Shared>().audio_tx.clone();
                    notifications = EndpointNotifications::register(move |change| {
                        let _ = tx.send(Cmd::Endpoint(change));
                    })
                    .ok();
                    renew_at = now + SAFETY_SCAN;
                }
                let next = match scan() {
                    Ok(eps) => {
                        if !crate::setup::devices(&app).headset {
                            continue;
                        }
                        let keep_default = app.state::<Shared>().core.lock().unwrap().keep_default;
                        let error = schedule.apply_defaults(&eps, keep_default, sysaudio::set_default);
                        describe(eps, error)
                    }
                    Err(e) => {
                        notifications = None;
                        Status { error: Some(e.to_string()), ..Status::default() }
                    }
                };
                let watching = notifications.is_some() && next.error.is_none();
                schedule.scanned(Instant::now(), watching, next.health_visible(&app));
                if next == status {
                    continue;
                }
                status = next;
            }
        }
        *app.state::<Shared>().audio.lock().unwrap() = status.clone();
        let _ = app.emit("audio", &status);
        if status.scanned {
            super::state::retry_effects(&app);
        }
    }
}

struct Endpoints {
    output: Option<Endpoint>,
    input: Option<Endpoint>,
}

fn scan() -> sysaudio::Result<Endpoints> {
    Ok(Endpoints { output: sysaudio::find_arctis(Flow::Output)?, input: sysaudio::find_arctis(Flow::Input)? })
}

fn describe(eps: Endpoints, error: Option<String>) -> Status {
    let Endpoints { output: out, input: inp } = eps;
    let defaults = |flow| [false, true].map(|comm| sysaudio::default_endpoint(flow, comm).ok().flatten());
    let [out_def, out_comm] = defaults(Flow::Output);
    let [in_def, in_comm] = defaults(Flow::Input);
    let is = |ep: &Option<Endpoint>, d: &Option<Endpoint>| matches!((ep, d), (Some(a), Some(b)) if a.id == b.id);
    let headset_is_default = out.is_some()
        && inp.is_some()
        && is(&out, &out_def)
        && is(&out, &out_comm)
        && is(&inp, &in_def)
        && is(&inp, &in_comm);
    let installed = |ep: &Option<Endpoint>, effect| {
        ep.as_ref().is_some_and(|ep| {
            let s = sysaudio::apo::status(ep, effect);
            s.registered && s.on_endpoint
        })
    };
    let apo_installed = installed(&inp, sysaudio::apo::Effect::MicDenoise);
    let eq_apo_installed = installed(&out, sysaudio::apo::Effect::HeadsetEq);
    let effects = apo_installed || eq_apo_installed;
    let outdated = effects && super::elevate::apo_dll().is_some_and(|dll| !sysaudio::apo::is_current(&dll));
    Status {
        apo_installed,
        apo_outdated: apo_installed && outdated,
        eq_apo_installed,
        eq_apo_outdated: eq_apo_installed && outdated,
        apo_health: effects.then(apo_health).flatten(),
        output: out.map(|e| e.name),
        input: inp.map(|e| e.name),
        default_output: out_def.map(|e| e.name),
        default_input: in_def.map(|e| e.name),
        headset_is_default,
        error,
        scanned: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headset(id: &str) -> Endpoints {
        let output = Endpoint { id: id.into(), flow: Flow::Output, name: "Headset".into(), device: "Arctis Nova 5".into() };
        Endpoints { output: Some(output), input: None }
    }

    #[test]
    fn scan_at_startup_then_sleep_until_safety_scan_or_retry() {
        let now = Instant::now();
        let mut schedule = Schedule::new(now);
        assert_eq!(schedule.next(now), Work::Scan);
        schedule.scanned(now, true, false);
        assert_eq!(schedule.next(now), Work::Wait(SAFETY_SCAN));
        assert_eq!(schedule.next(now + SAFETY_SCAN), Work::Scan);

        schedule.scanned(now, false, false);
        assert_eq!(schedule.next(now), Work::Wait(RETRY));
        assert_eq!(schedule.next(now + RETRY), Work::Scan);
    }

    #[test]
    fn health_checks_do_not_postpone_the_safety_scan() {
        let now = Instant::now();
        let mut schedule = Schedule::new(now);
        schedule.scanned(now, true, true);
        assert_eq!(schedule.next(now), Work::Wait(HEALTH_EVERY));
        assert_eq!(schedule.next(now + HEALTH_EVERY), Work::Health);
        assert_eq!(schedule.next(now + HEALTH_EVERY), Work::Wait(HEALTH_EVERY));
        assert_eq!(schedule.next(now + SAFETY_SCAN), Work::Scan);
    }

    #[test]
    fn reopening_from_the_tray_wakes_only_the_health_reader() {
        let now = Instant::now();
        let mut schedule = Schedule::new(now);
        schedule.scanned(now, true, false);
        let opened = now + Duration::from_secs(30);
        schedule.request(opened, Cmd::WindowOpened);
        assert_eq!(schedule.next(opened), Work::Health);
        assert_eq!(schedule.next(opened), Work::Wait(HEALTH_EVERY));
        assert_eq!(schedule.scan_at, now + SAFETY_SCAN);
    }

    #[test]
    fn bursts_have_a_fixed_deadline_and_cannot_cancel_use_headset() {
        let now = Instant::now();
        let mut schedule = Schedule::new(now);
        schedule.scanned(now, true, false);
        schedule.request(now, Cmd::Endpoint(EndpointChange::Changed));
        schedule.request(now + SETTLE / 2, Cmd::Endpoint(EndpointChange::Changed));
        assert_eq!(schedule.next(now + SETTLE / 2), Work::Wait(SETTLE / 2));
        assert_eq!(schedule.next(now + SETTLE), Work::Scan);

        let now = now + SETTLE;
        let eps = headset("out");
        assert_eq!(schedule.targets(&eps, false), [false, false]);
        schedule.scanned(now, true, false);
        schedule.request(now, Cmd::UseHeadset);
        schedule.request(now, Cmd::Refresh);
        schedule.request(now, Cmd::Endpoint(EndpointChange::Changed));
        assert_eq!(schedule.next(now), Work::Scan);
        assert_eq!(schedule.targets(&eps, false), [true, false]);
        assert_eq!(schedule.targets(&eps, false), [false, false]);
    }

    #[test]
    fn restore_only_on_a_headset_reconnect_or_a_new_endpoint() {
        let now = Instant::now();
        let mut schedule = Schedule::new(now);
        let eps = headset("out");
        assert_eq!(schedule.targets(&eps, true), [true, false]);
        // A manual change of default and an unrelated unplug leave it alone.
        schedule.request(now, Cmd::Endpoint(EndpointChange::Changed));
        schedule.request(now, Cmd::Endpoint(EndpointChange::Unavailable("speakers".into())));
        assert_eq!(schedule.targets(&eps, true), [false, false]);

        schedule.request(now, Cmd::Endpoint(EndpointChange::Unavailable("out".into())));
        schedule.request(now, Cmd::Endpoint(EndpointChange::Changed));
        assert_eq!(schedule.targets(&eps, true), [true, false]);
        assert_eq!(schedule.targets(&eps, true), [false, false]);
        assert_eq!(schedule.targets(&headset("new"), true), [true, false]);
    }

    #[test]
    fn retry_only_failed_defaults_until_success_or_cancellation() {
        let mut schedule = Schedule::new(Instant::now());
        let mut eps = headset("out");
        eps.input = Some(Endpoint { id: "in".into(), flow: Flow::Input, name: "Mic".into(), device: "Nova 5".into() });
        let mut calls = vec![];
        assert!(schedule.apply_defaults(&eps, true, |id| {
            calls.push(id.to_owned());
            if id == "in" { Err("busy") } else { Ok(()) }
        }).is_some());
        assert!(schedule.apply_defaults(&eps, true, |id| {
            calls.push(id.to_owned());
            Ok::<_, &str>(())
        }).is_none());
        assert_eq!(calls, ["out", "in", "in"]);
        assert_eq!(schedule.targets(&eps, true), [false, false]);
        schedule.request(Instant::now(), Cmd::UseHeadset);
        assert!(schedule.apply_defaults(&eps, true, |_| Err("busy")).is_some());
        assert_eq!(schedule.targets(&eps, false), [false, false]);
    }
}
