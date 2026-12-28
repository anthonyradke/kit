//! Profiles, macros and settings, persisted as JSON in the app config dir.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub const DPI_MIN: u16 = 100;
pub const DPI_MAX: u16 = 25600;
pub const DPI_STEP: u16 = 50;
pub const MAX_STAGES: usize = 5;
pub const RATES: [u16; 4] = [125, 250, 500, 1000];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    pub active: String,
    #[serde(default)]
    pub profiles: Vec<Profile>,
    pub macros: Vec<Macro>,
    pub settings: Settings,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub next_profile_hotkey: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Profile {
    // Leave a missing id empty until load can track the repair.
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub dpi_stages: Vec<u16>,
    /// Stage used when the profile is activated.
    pub dpi_index: usize,
    pub report_rate: u16,
    pub back: Action,
    pub forward: Action,
    pub hotkey: Option<String>,
}

/// What a side button does.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Action {
    /// Normal Back / Forward behaviour.
    #[default]
    Default,
    Disabled,
    /// Hold a key combination while the button is held.
    Keys { keys: Vec<KeyRef> },
    Macro { id: String },
    /// Temporarily switch to this DPI while held (sniper button).
    DpiShift { dpi: u16 },
    DpiCycle,
    NextProfile,
    Profile { id: String },
    /// The NK65's profiles (kit-run keys on the board).
    NextKeyProfile,
    KeyProfile { id: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyRef {
    pub vk: u16,
    pub scan: u16,
    pub ext: bool,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Step {
    Key { key: KeyRef, down: bool },
    Mouse { button: MouseButton, down: bool },
    Delay { ms: u32 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PlayMode {
    /// Play `repeat` times per press.
    #[default]
    Once,
    /// Loop while the button is held.
    WhileHeld,
    /// Press to start looping, press again to stop.
    Toggle,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Macro {
    pub id: String,
    pub name: String,
    pub mode: PlayMode,
    pub repeat: u32,
    pub steps: Vec<Step>,
}

impl Default for Macro {
    fn default() -> Self {
        Self { id: new_id(), name: "New macro".into(), mode: PlayMode::Once, repeat: 1, steps: vec![] }
    }
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            id: new_id(),
            name: "Default".into(),
            dpi_stages: vec![400, 800, 1600],
            dpi_index: 1,
            report_rate: 1000,
            back: Action::Default,
            forward: Action::Default,
            hotkey: None,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        let profile = Profile::default();
        Self { active: profile.id.clone(), profiles: vec![profile], macros: vec![], settings: Settings::default() }
    }
}

pub fn new_id() -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("{:x}{:x}", nanos, COUNTER.fetch_add(1, Ordering::Relaxed))
}

/// Append what `list` doesn't have yet. An item it has is one with the same id,
/// or the same contents under another id (the presets every install starts
/// with). A new item that shares a name with one here gets told apart.
/// Returns, for each item left out that has a different id here, its id in
/// the file and the id of the one here, so references to it can follow.
pub fn add_items<T: PartialEq>(
    list: &mut Vec<T>,
    mut new: Vec<T>,
    keys: impl Fn(&T) -> (&String, &String),
    edit: impl Fn(&mut T) -> (&mut String, &mut String),
) -> HashMap<String, String> {
    let mut renamed = HashMap::new();
    if new.is_empty() {
        return renamed;
    }

    // Most names occur once. Allocate a list of further matches only on a collision.
    struct Matches<'a, T> {
        first: (usize, &'a T),
        rest: Vec<(usize, &'a T)>,
    }

    let local = list.len();
    let mut by_id = HashMap::with_capacity(local + new.len());
    let mut by_name: HashMap<_, Matches<'_, T>> = HashMap::with_capacity(local + new.len());

    // Both indexes borrow the items. Defer moving the accepted ones until the end.
    let mut keep = vec![false; new.len()];
    'items: for (i, item) in list.iter_mut().chain(&mut new).enumerate() {
        if i >= local {
            let (id, name) = keys(item);
            let same_id = by_id.get(id).copied();
            let same_name = by_name.get(name);
            if let Some(group) = same_name {
                let original = std::mem::take(edit(item).0);
                for &(pos, have) in std::iter::once(&group.first).chain(&group.rest) {
                    // An earlier content match wins even over an exact id match.
                    if same_id.is_some_and(|first| first <= pos) {
                        break;
                    }
                    // Compare every field except the id without copying steps or keymaps.
                    edit(item).0.clone_from(keys(have).0);
                    if item == have {
                        renamed.insert(original, std::mem::take(edit(item).0));
                        continue 'items;
                    }
                }
                *edit(item).0 = original;
            }
            if same_id.is_some() {
                continue;
            }
            if same_name.is_some() {
                edit(item).1.push_str(" (imported)");
            }
            keep[i - local] = true;
        }
        let (id, name) = keys(item);
        by_id.entry(id).or_insert(i);
        let entry = (i, &*item);
        by_name
            .entry(name)
            .and_modify(|group| group.rest.push(entry))
            .or_insert(Matches { first: entry, rest: Vec::new() });
    }
    list.extend(new.into_iter().zip(keep).filter_map(|(item, take)| take.then_some(item)));
    renamed
}

pub fn clamp_dpi(dpi: u16) -> u16 {
    let dpi = dpi.clamp(DPI_MIN, DPI_MAX);
    (dpi + DPI_STEP / 2) / DPI_STEP * DPI_STEP
}

impl Config {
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
    /// Returns true if a profile received a new id.
    pub fn normalize(&mut self) -> bool {
        let mut generated = self.profiles.is_empty();
        if self.profiles.is_empty() {
            self.profiles.push(Profile::default());
        }
        let mut profile_ids = HashSet::with_capacity(self.profiles.len());
        let mut bindings = Vec::new();
        for p in &mut self.profiles {
            if !crate::store::valid_id(&p.id) {
                p.id = new_id();
                generated = true;
            }
            profile_ids.insert(p.id.as_str());
            p.dpi_stages.truncate(MAX_STAGES);
            p.dpi_stages.iter_mut().for_each(|d| *d = clamp_dpi(*d));
            if p.dpi_stages.is_empty() {
                p.dpi_stages.push(800);
            }
            p.dpi_index = p.dpi_index.min(p.dpi_stages.len() - 1);
            if !RATES.contains(&p.report_rate) {
                p.report_rate = 1000;
            }
            for action in [&mut p.back, &mut p.forward] {
                match action {
                    Action::DpiShift { dpi } => *dpi = clamp_dpi(*dpi),
                    Action::Profile { .. } | Action::Macro { .. } => bindings.push(action),
                    _ => {}
                }
            }
            if p.hotkey.as_deref().is_some_and(str::is_empty) {
                p.hotkey = None;
            }
        }
        let mut macro_ids = HashSet::with_capacity(self.macros.len());
        for m in &mut self.macros {
            if !crate::store::valid_id(&m.id) {
                m.id = new_id();
            }
            macro_ids.insert(m.id.as_str());
            m.repeat = m.repeat.clamp(1, 1000);
        }
        // Bindings to a deleted profile or macro would silently do nothing.
        // (An empty macro id is "Macro" chosen before any macro exists.)
        for action in bindings {
            let stale = match action {
                Action::Profile { id } => !profile_ids.contains(id.as_str()),
                Action::Macro { id } => !id.is_empty() && !macro_ids.contains(id.as_str()),
                _ => false,
            };
            if stale {
                *action = Action::Default;
            }
        }
        if !profile_ids.contains(self.active.as_str()) {
            self.active = self.profiles[0].id.clone();
        }
        generated
    }

    /// Add the profiles and macros of `other` that this config lacks, without
    /// their shortcuts: someone else's would clash with the ones here. A
    /// macro or profile that is already here under another id stays out, and
    /// what the new profiles bind to it points at the one here instead.
    pub fn add_from(&mut self, mut other: Config) {
        let macros = add_items(&mut self.macros, other.macros, |m| (&m.id, &m.name), |m| (&mut m.id, &mut m.name));
        let follow = |id: &mut String, map: &HashMap<String, String>| {
            if let Some(here) = map.get(id) {
                id.clone_from(here);
            }
        };
        for p in &mut other.profiles {
            p.hotkey = None;
            for action in [&mut p.back, &mut p.forward] {
                if let Action::Macro { id } = action {
                    follow(id, &macros);
                }
            }
        }
        let first_new = self.profiles.len();
        let profiles = add_items(&mut self.profiles, other.profiles, |p| (&p.id, &p.name), |p| (&mut p.id, &mut p.name));
        // A skipped item can share an id with a local profile. Never rebind it.
        for p in &mut self.profiles[first_new..] {
            for action in [&mut p.back, &mut p.forward] {
                if let Action::Profile { id } = action {
                    follow(id, &profiles);
                }
            }
        }
    }

    pub fn active_profile(&self) -> &Profile {
        self.profiles.iter().find(|p| p.id == self.active).unwrap_or(&self.profiles[0])
    }

    pub fn profile(&self, id: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    pub fn macro_by_id(&self, id: &str) -> Option<&Macro> {
        self.macros.iter().find(|m| m.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stage_profile(id: &str, name: &str, dpi: u16) -> Profile {
        Profile { id: id.into(), name: name.into(), dpi_stages: vec![dpi], hotkey: None, ..Profile::default() }
    }

    fn add(list: &mut Vec<Profile>, new: Vec<Profile>) -> HashMap<String, String> {
        add_items(list, new, |p| (&p.id, &p.name), |p| (&mut p.id, &mut p.name))
    }

    #[test]
    fn adding_skips_what_is_already_here() {
        let mut list = vec![stage_profile("a", "Default", 800)];
        // The same id wins even if its settings moved on; this is the same profile.
        add(&mut list, vec![stage_profile("a", "Renamed", 1600)]);
        // Another install's untouched default.
        add(&mut list, vec![stage_profile("b", "Default", 800)]);
        assert_eq!(list, vec![stage_profile("a", "Default", 800)]);
    }

    #[test]
    fn adding_uses_the_first_match_by_id_or_contents_in_list_order() {
        let content = stage_profile("local", "Default", 800);
        let same_id = stage_profile("shared", "Edited", 1600);
        let incoming = stage_profile("shared", "Default", 800);
        let mut list = vec![content.clone(), same_id.clone()];
        let map = add(&mut list, vec![incoming.clone()]);
        assert_eq!(map, HashMap::from([("shared".into(), "local".into())]));
        assert_eq!(list, [content.clone(), same_id.clone()]);

        list.reverse();
        assert!(add(&mut list, vec![incoming]).is_empty());
        assert_eq!(list, [same_id, content]);
    }

    #[test]
    fn adding_indexes_accepted_items_by_their_final_names() {
        let mut list = vec![stage_profile("a", "Default", 800)];
        let map = add(&mut list, vec![
            stage_profile("b", "Default", 1600),
            stage_profile("b", "Other", 400),
            stage_profile("c", "Default", 1600),
            stage_profile("d", "Default (imported)", 1600),
            stage_profile("e", "Default (imported)", 400),
        ]);
        assert_eq!(map, HashMap::from([("d".into(), "b".into())]));
        assert_eq!(list, [
            stage_profile("a", "Default", 800),
            stage_profile("b", "Default (imported)", 1600),
            stage_profile("c", "Default (imported)", 1600),
            stage_profile("e", "Default (imported) (imported)", 400),
        ]);
    }

    #[test]
    fn adding_tells_a_new_item_with_a_taken_name_apart() {
        let mut list = vec![stage_profile("a", "Default", 800)];
        add(&mut list, vec![stage_profile("b", "Default", 1600), stage_profile("c", "Wiz", 400)]);
        let names: Vec<_> = list.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Default", "Default (imported)", "Wiz"]);
        assert_eq!(list[1].id, "b");
    }

    #[test]
    fn added_profiles_follow_a_macro_that_is_already_here() {
        let steps = vec![Step::Delay { ms: 10 }];
        let mut mine = Config::default();
        mine.macros.push(Macro { id: "a".into(), name: "e spam".into(), steps: steps.clone(), ..Macro::default() });
        let mut theirs = Config::default();
        theirs.macros.push(Macro { id: "b".into(), name: "e spam".into(), steps, ..Macro::default() });
        theirs.profiles = vec![
            Profile { back: Action::Macro { id: "b".into() }, forward: Action::Profile { id: "q".into() }, ..stage_profile("p", "Theirs", 800) },
            mine.profiles[0].clone(),
        ];
        theirs.profiles[1].id = "q".into();
        mine.add_from(theirs);
        mine.normalize();
        assert_eq!(mine.macros.len(), 1);
        let added = mine.profile("p").unwrap();
        assert_eq!(added.back, Action::Macro { id: "a".into() });
        // "q" is the same as the profile here, so it points there.
        assert_eq!(added.forward, Action::Profile { id: mine.profiles[0].id.clone() });
    }

    #[test]
    fn only_added_profiles_follow_remapped_ids_of_the_right_kind() {
        let mut mine = Config {
            active: "keep".into(),
            profiles: vec![
                stage_profile("local", "Default", 800),
                stage_profile("shared", "Edited", 1600),
                Profile { back: Action::Profile { id: "shared".into() }, ..stage_profile("keep", "Keep", 400) },
            ],
            macros: vec![Macro { id: "local-macro".into(), ..Macro::default() }],
            ..Config::default()
        };
        let before = mine.profiles.clone();
        let theirs = Config {
            profiles: vec![
                stage_profile("keep", "Other", 800),
                Profile {
                    back: Action::Profile { id: "shared".into() },
                    forward: Action::Macro { id: "shared".into() },
                    ..stage_profile("new", "New", 800)
                },
                stage_profile("shared", "Default", 800),
            ],
            macros: vec![Macro { id: "shared".into(), ..Macro::default() }],
            ..Config::default()
        };
        mine.add_from(theirs);
        assert_eq!(mine.profiles[..before.len()], before);
        assert_eq!(mine.profiles.len(), before.len() + 1);
        let added = mine.profile("new").unwrap();
        assert_eq!(added.back, Action::Profile { id: "local".into() });
        assert_eq!(added.forward, Action::Macro { id: "local-macro".into() });
    }

    #[test]
    fn normalization_checks_bindings_after_all_ids_are_known() {
        let mut config = Config {
            active: "missing".into(),
            profiles: vec![
                Profile {
                    back: Action::Profile { id: "later".into() },
                    forward: Action::Macro { id: "exists".into() },
                    ..stage_profile("first", "First", 800)
                },
                Profile {
                    back: Action::Profile { id: "exists".into() },
                    forward: Action::Macro { id: "first".into() },
                    ..stage_profile("later", "Later", 1600)
                },
                Profile {
                    back: Action::Macro { id: String::new() },
                    forward: Action::DpiShift { dpi: 327 },
                    ..stage_profile("last", "Last", 400)
                },
            ],
            macros: vec![Macro { id: "exists".into(), repeat: 0, ..Macro::default() }],
            ..Config::default()
        };
        config.normalize();
        assert_eq!(config.active, "first");
        assert_eq!(config.profiles[0].back, Action::Profile { id: "later".into() });
        assert_eq!(config.profiles[0].forward, Action::Macro { id: "exists".into() });
        assert_eq!(config.profiles[1].back, Action::Default);
        assert_eq!(config.profiles[1].forward, Action::Default);
        assert_eq!(config.profiles[2].back, Action::Macro { id: String::new() });
        assert_eq!(config.profiles[2].forward, Action::DpiShift { dpi: 350 });
        assert_eq!(config.macros[0].repeat, 1);
    }

    #[test]
    fn added_profiles_keep_their_macros_but_not_their_shortcuts() {
        let mut mine = Config::default();
        let mut theirs = Config::default();
        theirs.macros.push(Macro { id: "m".into(), name: "e spam".into(), ..Macro::default() });
        theirs.profiles = vec![Profile {
            back: Action::Macro { id: "m".into() },
            hotkey: Some("Ctrl+1".into()),
            ..stage_profile("p", "Theirs", 800)
        }];
        mine.add_from(theirs);
        mine.normalize();
        let added = mine.profile("p").unwrap();
        assert_eq!(added.back, Action::Macro { id: "m".into() });
        assert_eq!(added.hotkey, None);
    }

    // The original scan, kept here to check both results and timings against it.
    fn old_add_macros(list: &mut Vec<Macro>, new: Vec<Macro>) -> HashMap<String, String> {
        let mut renamed = HashMap::new();
        for mut item in new {
            let new_id = item.id.clone();
            let known = list.iter().find_map(|have| {
                let mut have = have.clone();
                let have_id = have.id.clone();
                if have_id == new_id {
                    return Some(have_id);
                }
                have.id = new_id.clone();
                (have == item).then_some(have_id)
            });
            if let Some(have_id) = known {
                if have_id != new_id {
                    renamed.insert(new_id, have_id);
                }
                continue;
            }
            let new_name = item.name.clone();
            if list.iter().any(|have| have.clone().name == new_name) {
                item.name = format!("{new_name} (imported)");
            }
            list.push(item);
        }
        renamed
    }

    fn recorded_macro(i: u32) -> Macro {
        let mut steps = Vec::new();
        for (vk, scan, name) in [(0x57, 0x11, "W"), (0x44, 0x20, "D"), (0x53, 0x1f, "S"), (0x41, 0x1e, "A")] {
            let key = KeyRef { vk, scan, name: name.into(), ext: false };
            steps.extend([
                Step::Key { key: key.clone(), down: true },
                Step::Delay { ms: 40 + i % 75 },
                Step::Key { key, down: false },
                Step::Delay { ms: 20 },
            ]);
        }
        steps.extend([
            Step::Mouse { button: MouseButton::Left, down: true },
            Step::Delay { ms: 60 },
            Step::Mouse { button: MouseButton::Left, down: false },
        ]);
        Macro { id: format!("a{i:016x}"), name: format!("Sequence {i}"), mode: PlayMode::Once, repeat: 1, steps }
    }

    // cargo test -p kit --release benchmark_macro_import -- --ignored --nocapture
    #[test]
    #[ignore = "times the previous quadratic scan alongside the indexed merge"]
    fn benchmark_macro_import() {
        use std::time::{Duration, Instant};

        for count in [100, 1000] {
            let local: Vec<_> = (0..count).map(recorded_macro).collect();
            let mut incoming = local.clone();
            // Equal parts same id, same content, name collision and entirely new.
            for (i, m) in incoming.iter_mut().enumerate() {
                if i % 4 != 0 {
                    m.id = format!("b{i:016x}");
                }
                match i % 4 {
                    0 => m.repeat = 2,
                    1 => {}
                    2 => m.steps.push(Step::Delay { ms: 50 }),
                    _ => m.name = format!("Extra {i}"),
                }
            }
            let mut old = [Duration::ZERO; 5];
            let mut indexed = old;
            for run in 0..old.len() {
                let (mut a, mut b) = (local.clone(), local.clone());
                let (file_a, file_b) = (incoming.clone(), incoming.clone());
                let start = Instant::now();
                let expected = old_add_macros(&mut a, file_a);
                old[run] = start.elapsed();
                let start = Instant::now();
                let actual = add_items(&mut b, file_b, |m| (&m.id, &m.name), |m| (&mut m.id, &mut m.name));
                indexed[run] = start.elapsed();
                assert_eq!(a, b);
                assert_eq!(expected, actual);
            }
            old.sort();
            indexed.sort();
            let median = old.len() / 2;
            let speedup = old[median].as_secs_f64() / indexed[median].as_secs_f64();
            eprintln!("{count} local + {count} incoming macros, median of 5: {:?} -> {:?} ({speedup:.1}x)", old[median], indexed[median]);
        }
    }
}
