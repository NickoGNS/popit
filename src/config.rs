use crate::layout::{MAX_COLUMNS, max_wedges};
use crate::target::Target;
use serde::{Deserialize, Deserializer, Serialize};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub max_columns: u8,
    pub launch_at_login: bool,
    pub check_updates: bool,
    pub prerelease_updates: bool,
    // Plain values stay above `apps`: TOML wants them before the `[[apps]]` tables.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pinned_folders: Vec<String>,
    /// Radial wedge order as `slot_key`s; wedges not listed follow in drawer order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub radial_order: Vec<String>,
    pub apps: Vec<AppEntry>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            max_columns: 6,
            launch_at_login: false,
            check_updates: true,
            prerelease_updates: false,
            pinned_folders: Vec::new(),
            radial_order: Vec::new(),
            apps: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Drawer,
    Radial,
}

impl Config {
    fn normalised(mut self) -> Self {
        self.max_columns = self.max_columns.clamp(1, MAX_COLUMNS);
        self
    }

    #[must_use = "false: nothing changed, so nothing to save"]
    pub fn move_up(&mut self, i: usize) -> bool {
        let ok = i > 0 && i < self.apps.len();
        if ok {
            self.apps.swap(i - 1, i);
        }
        ok
    }

    #[must_use = "false: nothing changed, so nothing to save"]
    pub fn move_down(&mut self, i: usize) -> bool {
        let ok = i + 1 < self.apps.len();
        if ok {
            self.apps.swap(i, i + 1);
        }
        ok
    }

    #[must_use = "false: nothing changed, so nothing to save"]
    pub fn remove_app(&mut self, i: usize) -> bool {
        let ok = i < self.apps.len();
        if ok {
            self.apps.remove(i);
            self.prune_folders();
        }
        ok
    }

    #[must_use = "false: nothing changed, so nothing to save"]
    pub fn rename_app(&mut self, i: usize, name: &str) -> bool {
        let name = name.trim();
        match self.apps.get_mut(i) {
            Some(app) if !name.is_empty() => {
                app.name = name.to_string();
                true
            }
            _ => false,
        }
    }

    #[must_use = "false: nothing changed, so nothing to save"]
    pub fn toggle_pin(&mut self, i: usize) -> bool {
        let Some(app) = self.apps.get_mut(i) else {
            return false;
        };
        app.pinned = !app.pinned;
        if app.pinned && self.slots(Surface::Radial).len() > max_wedges() {
            self.apps[i].pinned = false;
            return false;
        }
        true
    }

    #[must_use = "false: nothing changed, so nothing to save"]
    pub fn add_apps(&mut self, entries: impl IntoIterator<Item = AppEntry>) -> bool {
        let before = self.apps.len();
        for e in entries {
            if !self.apps.iter().any(|a| a.target.same_as(&e.target)) {
                self.apps.push(e);
            }
        }
        self.apps.len() != before
    }

    pub fn import_pins(
        &mut self,
        pins: &[PathBuf],
        resolve: impl Fn(&Path) -> Option<PathBuf>,
    ) -> usize {
        let exe = |p: &Path| resolve(p).map(|p| Target::Path(p.to_string_lossy().into_owned()));
        let mut exes: Vec<Target> = self
            .apps
            .iter()
            .filter_map(|a| match &a.target {
                Target::Path(p) if is_lnk(Path::new(p)) => exe(Path::new(p)),
                _ => None,
            })
            .collect();
        let mut added = 0;
        for pin in pins {
            let resolved = exe(pin);
            if let Some(e) = &resolved
                && (exes.iter().any(|k| k.same_as(e))
                    || self.apps.iter().any(|a| a.target.same_as(e)))
            {
                continue;
            }
            if self.add_apps([AppEntry::from_path(pin)]) {
                added += 1;
                exes.extend(resolved);
            }
        }
        added
    }

    #[must_use = "false: nothing changed, so nothing to save"]
    pub fn set_folder(&mut self, i: usize, name: &str) -> bool {
        let Some(app) = self.apps.get_mut(i) else {
            return false;
        };
        let next = FolderName::new(name);
        let changed = app.folder != next;
        app.folder = next;
        self.prune_folders();
        changed
    }

    /// A folder with no apps left forgets its pin, so a new folder of that name starts unpinned.
    fn prune_folders(&mut self) {
        let apps = &self.apps;
        self.pinned_folders
            .retain(|f| apps.iter().any(|a| a.in_folder(f)));
    }

    #[must_use = "false: nothing changed, so nothing to save"]
    pub fn toggle_folder_pin(&mut self, name: &str) -> bool {
        if let Some(k) = self.pinned_folders.iter().position(|f| f == name) {
            self.pinned_folders.remove(k);
            return true;
        }
        if self.members(name).is_empty() {
            return false;
        }
        self.pinned_folders.push(name.to_string());
        if self.slots(Surface::Radial).len() > max_wedges() {
            self.pinned_folders.pop();
            return false;
        }
        true
    }

    pub fn folder_pinned(&self, name: &str) -> bool {
        self.pinned_folders.iter().any(|f| f == name)
    }

    pub fn slots(&self, surface: Surface) -> Vec<Slot> {
        let mut slots: Vec<Slot> = Vec::new();
        let mut add = |slot: Slot| {
            if !slots.contains(&slot) {
                slots.push(slot);
            }
        };
        for (i, app) in self.apps.iter().enumerate() {
            let folder = app.folder.as_ref().map(FolderName::as_str);
            match surface {
                Surface::Drawer => add(match folder {
                    None => Slot::App(i),
                    Some(f) => Slot::Folder(f.to_string()),
                }),
                // A pinned app is its own wedge even inside a folder; a pinned folder is one wedge.
                Surface::Radial => {
                    if app.pinned {
                        add(Slot::App(i));
                    }
                    if let Some(f) = folder.filter(|f| self.folder_pinned(f)) {
                        add(Slot::Folder(f.to_string()));
                    }
                }
            }
        }
        if surface == Surface::Radial {
            let place = |f: &dyn Fn(&str) -> bool| self.radial_order.iter().position(|k| f(k));
            let owned: Vec<String> = (0..self.apps.len())
                .map(|i| self.slot_key(&Slot::App(i)))
                .collect();
            slots.sort_by_key(|s| {
                let key = self.slot_key(s);
                let target = key.split('|').next();
                place(&|k| k == key)
                    // `args` changed by hand: the old key is one that no app has now.
                    .or_else(|| {
                        place(&|k| k.split('|').next() == target && !owned.iter().any(|o| o == k))
                    })
                    // Orders saved by 0.1.5 hold the bare target.
                    .or_else(|| place(&|k| Some(k) == target))
                    .unwrap_or(usize::MAX)
            });
        }
        slots
    }

    /// Identity of a wedge in `radial_order`; no real target starts with `folder:`.
    // shortcut: two entries with the same target and args still share a key; give entries an id if that bites.
    pub fn slot_key(&self, slot: &Slot) -> String {
        match slot {
            Slot::App(i) => {
                let app = &self.apps[*i];
                match &app.args {
                    Some(args) => format!("{}|{args}", app.target.as_str()),
                    None => app.target.as_str().to_string(),
                }
            }
            Slot::Folder(name) => format!("folder:{name}"),
        }
    }

    pub fn radial_target(&self, slot: Option<usize>, fan_child: Option<usize>) -> Option<usize> {
        match self.slots(Surface::Radial).get(slot?)? {
            Slot::App(i) => Some(*i),
            Slot::Folder(name) => self.members(name).get(fan_child?).copied(),
        }
    }

    pub fn members(&self, folder: &str) -> Vec<usize> {
        (0..self.apps.len())
            .filter(|&i| self.apps[i].in_folder(folder))
            .collect()
    }

    /// Drawer drop: an app takes the target app's place and folder, or joins the target folder;
    /// a folder moves all its apps next to the target.
    #[must_use = "false: nothing changed, so nothing to save"]
    pub fn move_slot(&mut self, from: &Slot, onto: &Slot) -> bool {
        let len = self.apps.len();
        match (from, onto) {
            (Slot::App(i), Slot::Folder(g)) => *i < len && self.set_folder(*i, g),
            (Slot::App(i), Slot::App(j)) => {
                if i == j || *i >= len || *j >= len {
                    return false;
                }
                let folder = self.apps[*j].folder.clone();
                let mut app = self.apps.remove(*i);
                app.folder = folder;
                self.apps.insert(*j, app);
                self.prune_folders();
                true
            }
            (Slot::Folder(f), _) => {
                let region = match onto {
                    Slot::App(j) => match self.apps.get(*j).and_then(|a| a.folder.clone()) {
                        Some(g) => self.members(g.as_str()),
                        None => vec![*j],
                    },
                    Slot::Folder(g) => self.members(g),
                };
                let members = self.members(f);
                if members.is_empty()
                    || region.iter().any(|r| *r >= len || members.contains(r))
                    || region.is_empty()
                {
                    return false;
                }
                let (first, last) = (region[0], region[region.len() - 1]);
                let at = if members[0] < first {
                    last + 1 - members.iter().filter(|&&m| m <= last).count()
                } else {
                    first - members.iter().filter(|&&m| m < first).count()
                };
                let moved: Vec<AppEntry> = members.iter().map(|&m| self.apps[m].clone()).collect();
                for &m in members.iter().rev() {
                    self.apps.remove(m);
                }
                self.apps.splice(at..at, moved);
                true
            }
        }
    }

    /// Radial drop, by wedge index: reorder, or an app dropped on a folder wedge joins that folder.
    #[must_use = "false: nothing changed, so nothing to save"]
    pub fn move_radial(&mut self, from: usize, to: usize) -> bool {
        let slots = self.slots(Surface::Radial);
        if from == to || from >= slots.len() || to >= slots.len() {
            return false;
        }
        if let (Slot::App(i), Slot::Folder(g)) = (&slots[from], &slots[to])
            && !self.apps[*i].in_folder(g)
        {
            self.apps[*i].pinned = false;
            return self.set_folder(*i, g);
        }
        self.reorder_radial(from, to)
    }

    /// Moves a wedge to another wedge's place and remembers the order.
    #[must_use = "false: nothing changed, so nothing to save"]
    pub fn reorder_radial(&mut self, from: usize, to: usize) -> bool {
        let slots = self.slots(Surface::Radial);
        if from == to || from >= slots.len() || to >= slots.len() {
            return false;
        }
        let mut keys: Vec<String> = slots.iter().map(|s| self.slot_key(s)).collect();
        let key = keys.remove(from);
        keys.insert(to, key);
        self.radial_order = keys;
        true
    }

    #[must_use = "false: nothing changed, so nothing to save"]
    pub fn step_columns(&mut self, more: bool) -> bool {
        let next = if more {
            self.max_columns.saturating_add(1).min(MAX_COLUMNS)
        } else {
            self.max_columns.saturating_sub(1).max(1)
        };
        let ok = next != self.max_columns;
        self.max_columns = next;
        ok
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AppEntry {
    pub name: String,
    pub target: Target,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "blank_is_no_folder"
    )]
    pub folder: Option<FolderName>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct FolderName(String);

impl FolderName {
    pub fn new(name: &str) -> Option<Self> {
        let name = name.trim();
        (!name.is_empty()).then(|| Self(name.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn blank_is_no_folder<'de, D: Deserializer<'de>>(d: D) -> Result<Option<FolderName>, D::Error> {
    Ok(Option::<String>::deserialize(d)?.and_then(|name| FolderName::new(&name)))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Slot {
    App(usize),
    Folder(String),
}

impl AppEntry {
    pub fn in_folder(&self, name: &str) -> bool {
        self.folder.as_ref().is_some_and(|f| f.as_str() == name)
    }

    pub fn from_path(path: &Path) -> Self {
        let name = path
            .file_stem()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned();
        Self {
            name,
            target: Target::Path(path.to_string_lossy().into_owned()),
            args: None,
            pinned: false,
            folder: None,
        }
    }
}

pub fn pins_dir() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA").filter(|v| !v.is_empty())?;
    Some(
        PathBuf::from(appdata)
            .join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"),
    )
}

pub fn scan_pins(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let read = std::fs::read_dir(dir).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => "No taskbar pins folder found".to_string(),
        _ => format!("Could not read the taskbar pins folder ({e})"),
    })?;
    let mut pins: Vec<PathBuf> = read
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .filter(|p| is_lnk(p))
        .collect();
    pins.sort();
    Ok(pins)
}

fn is_lnk(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
}

pub fn default_path() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA").filter(|v| !v.is_empty())?;
    Some(PathBuf::from(appdata).join("Popit").join("config.toml"))
}

pub fn load(path: &Path) -> Result<Config, String> {
    match std::fs::read_to_string(path) {
        Ok(text) if text.trim().is_empty() => Err(format!(
            "{}: the file is empty, delete it to start over",
            path.display()
        )),
        Ok(text) => toml::from_str(&text)
            .map(Config::normalised)
            .map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let config = Config::default();
            save(path, &config).map_err(|e| format!("{}: {e}", path.display()))?;
            Ok(config)
        }
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

pub fn save(path: &Path, config: &Config) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let text = toml::to_string_pretty(config).map_err(io::Error::other)?;
    let tmp = path.with_extension("toml.tmp");
    let mut file = std::fs::File::create(&tmp)?;
    file.write_all(text.as_bytes())?;
    // Without this a power cut can keep the rename but lose the data.
    file.sync_all()?;
    drop(file);
    std::fs::rename(&tmp, path)
}

pub fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

pub struct ConfigFile {
    path: PathBuf,
    mtime: Option<SystemTime>,
    broken: bool,
    behind: bool,
}

impl ConfigFile {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            mtime: None,
            broken: false,
            behind: false,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn stale(&self) -> bool {
        modified(&self.path) != self.mtime
    }

    /// The last save failed, so the file lacks an edit.
    pub fn behind(&self) -> bool {
        self.behind
    }

    pub fn load(&mut self) -> Result<Config, String> {
        let loaded = load(&self.path);
        self.mtime = modified(&self.path);
        self.broken = loaded.is_err();
        self.behind = false;
        loaded
    }

    pub fn save(&mut self, config: &Config) -> io::Result<()> {
        self.behind = true;
        if self.broken || self.stale() {
            return Err(io::Error::other(
                "config.toml changed on disk or does not parse",
            ));
        }
        save(&self.path, config)?;
        self.mtime = modified(&self.path);
        self.behind = false;
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) struct Scratch(pub(crate) PathBuf);

    impl Scratch {
        pub(crate) fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("popit-test-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Self(dir)
        }

        pub(crate) fn file(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_saved_wedge_order_prefers_the_key_with_args_and_falls_back_to_the_target() {
        let chrome = |args: Option<&str>| {
            let mut a = AppEntry::from_path(Path::new(r"C:\chrome.exe"));
            a.args = args.map(Into::into);
            a.pinned = true;
            a
        };
        let mut config = Config {
            apps: vec![chrome(None), chrome(Some("--x"))],
            radial_order: vec![r"C:\chrome.exe|--x".into(), r"C:\chrome.exe".into()],
            ..Config::default()
        };
        assert_eq!(config.slots(Surface::Radial), [Slot::App(1), Slot::App(0)]);

        let mut tool = AppEntry::from_path(Path::new(r"C:\tool.exe"));
        tool.pinned = true;
        config.apps = vec![tool.clone(), chrome(Some("--x"))];
        config.radial_order = vec![r"C:\chrome.exe".into(), r"C:\tool.exe".into()];
        assert_eq!(
            config.slots(Surface::Radial),
            [Slot::App(1), Slot::App(0)],
            "an order saved without args still places the entry"
        );
        config.radial_order[0] = r"C:\chrome.exe|--old".into();
        assert_eq!(
            config.slots(Surface::Radial),
            [Slot::App(1), Slot::App(0)],
            "args changed by hand keep the place"
        );

        config.apps = vec![chrome(Some("a")), tool.clone(), chrome(Some("c"))];
        config.radial_order = [r"C:\chrome.exe|a", r"C:\tool.exe", r"C:\chrome.exe|b"]
            .map(String::from)
            .to_vec();
        assert_eq!(
            config.slots(Surface::Radial),
            [Slot::App(0), Slot::App(1), Slot::App(2)],
            "also when the exe is listed twice"
        );
        config.apps[0].pinned = false;
        assert_eq!(
            config.slots(Surface::Radial),
            [Slot::App(1), Slot::App(2)],
            "an unpinned entry still owns its key"
        );

        config.apps = vec![chrome(Some("new")), chrome(Some("a")), tool.clone()];
        config.radial_order.pop();
        config.radial_order.insert(0, r"C:\gone.exe".into());
        assert_eq!(
            config.slots(Surface::Radial),
            [Slot::App(1), Slot::App(2), Slot::App(0)],
            "an entry the order does not know goes last"
        );

        config.apps = vec![tool, chrome(None), chrome(Some("a"))];
        config.radial_order = vec![r"C:\chrome.exe".into(), r"C:\tool.exe".into()];
        assert_eq!(
            config.slots(Surface::Radial),
            [Slot::App(1), Slot::App(2), Slot::App(0)],
            "an order saved by 0.1.5 places both"
        );
        config.radial_order.push(r"C:\chrome.exe|old".into());
        assert_eq!(
            config.slots(Surface::Radial),
            [Slot::App(1), Slot::App(0), Slot::App(2)],
            "an entry's own old key comes before the bare target"
        );
    }

    #[test]
    fn roundtrip() {
        let dir = Scratch::new("roundtrip");
        let path = dir.file("config.toml");
        let config = Config {
            max_columns: 4,
            launch_at_login: true,
            check_updates: false,
            prerelease_updates: true,
            pinned_folders: vec!["Work".into()],
            radial_order: vec!["folder:Work".into(), r"C:\Apps\Tool.lnk".into()],
            apps: vec![
                AppEntry {
                    name: "Notepad".into(),
                    target: Target::parse(r"C:\Windows\notepad.exe"),
                    args: Some("--x \"y z\"".into()),
                    pinned: true,
                    folder: FolderName::new("Work"),
                },
                AppEntry::from_path(Path::new(r"C:\Apps\Tool.lnk")),
            ],
        };
        save(&path, &config).unwrap();
        assert_eq!(load(&path).unwrap(), config);
        assert_eq!(config.apps[1].name, "Tool");
    }

    #[test]
    fn folders_group_members_at_their_first_slot() {
        let mut c = Config {
            apps: ["a", "b", "c", "d"]
                .map(|n| AppEntry::from_path(Path::new(n)))
                .to_vec(),
            ..Config::default()
        };
        assert!(c.set_folder(0, " Work "));
        assert!(c.set_folder(2, "Work"));
        assert!(!c.set_folder(2, "Work"), "no change");
        assert!(!c.set_folder(9, "Work"), "stale index");
        assert_eq!(
            c.slots(Surface::Drawer),
            [Slot::Folder("Work".into()), Slot::App(1), Slot::App(3)]
        );
        assert_eq!(c.members("Work"), [0, 2]);
        assert!(c.toggle_folder_pin("Work"));
        c.apps[3].pinned = true;
        assert_eq!(
            c.slots(Surface::Radial),
            [Slot::Folder("Work".into()), Slot::App(3)]
        );
        assert_eq!(c.radial_target(Some(1), None), Some(3));
        assert_eq!(
            c.radial_target(Some(0), None),
            None,
            "a folder alone launches nothing"
        );
        assert_eq!(
            c.radial_target(Some(0), Some(1)),
            Some(2),
            "the whole folder fans out"
        );
        assert_eq!(c.radial_target(Some(0), Some(2)), None);
        assert_eq!(c.radial_target(None, None), None);
        assert!(c.set_folder(0, ""));
        assert!(c.set_folder(2, ""));
        assert_eq!(c.slots(Surface::Drawer).len(), 4, "an empty folder is gone");
    }

    #[test]
    fn missing_fields_take_defaults() {
        let config: Config =
            toml::from_str("[[apps]]\nname = \"a\"\ntarget = \"a.exe\"\n").unwrap();
        assert_eq!(config.max_columns, 6);
        assert!(!config.launch_at_login);
        assert!(config.check_updates && !config.prerelease_updates);
        assert_eq!(config.apps[0].args, None);
    }

    #[test]
    fn an_outside_edit_changes_the_modified_time() {
        let dir = Scratch::new("modified");
        let path = dir.file("config.toml");
        save(&path, &Config::default()).unwrap();
        let before = modified(&path).unwrap();
        touch(&path);
        assert_ne!(modified(&path), Some(before));
        assert_eq!(modified(&path.with_extension("none")), None);
    }

    #[test]
    fn missing_file_is_created() {
        let dir = Scratch::new("missing");
        let path = dir.file("config.toml");
        assert_eq!(load(&path).unwrap(), Config::default());
        assert!(path.exists());
    }

    #[test]
    fn bad_file_is_untouched() {
        let dir = Scratch::new("bad");
        std::fs::create_dir_all(&dir.0).unwrap();
        let path = dir.file("config.toml");
        let text = "max_columns = \"six\"\n[[apps]\n";
        std::fs::write(&path, text).unwrap();
        assert!(load(&path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    }

    fn app(name: &str) -> AppEntry {
        AppEntry::from_path(Path::new(name))
    }

    fn names(c: &Config) -> Vec<&str> {
        c.apps.iter().map(|a| a.name.as_str()).collect()
    }

    fn three() -> Config {
        Config {
            apps: vec![app("a"), app("b"), app("c")],
            ..Config::default()
        }
    }

    #[test]
    fn apps_move_within_bounds_only() {
        let mut c = three();
        assert!(c.move_up(2));
        assert_eq!(names(&c), ["a", "c", "b"]);
        assert!(c.move_down(0));
        assert_eq!(names(&c), ["c", "a", "b"]);
        assert!(!c.move_up(0) && !c.move_down(2), "ends stay put");
        assert!(!c.move_up(9) && !c.move_down(9), "stale index");
        assert_eq!(names(&c), ["c", "a", "b"]);
    }

    #[test]
    fn remove_ignores_a_stale_index() {
        let mut c = three();
        assert!(c.remove_app(1));
        assert_eq!(names(&c), ["a", "c"]);
        assert!(!c.remove_app(2));
        assert_eq!(names(&c), ["a", "c"]);
    }

    #[test]
    fn rename_trims_and_refuses_empty() {
        let mut c = three();
        assert!(c.rename_app(0, "  Notes  "));
        assert_eq!(c.apps[0].name, "Notes");
        assert!(!c.rename_app(0, "   "));
        assert!(!c.rename_app(5, "x"));
        assert_eq!(c.apps[0].name, "Notes");
    }

    #[test]
    fn pin_toggles_and_ignores_a_stale_index() {
        let mut c = three();
        assert!(c.toggle_pin(1) && c.apps[1].pinned);
        assert!(c.toggle_pin(1) && !c.apps[1].pinned);
        assert!(!c.toggle_pin(3));
    }

    fn many(n: usize) -> Config {
        Config {
            apps: (0..n).map(|i| app(&format!("a{i}"))).collect(),
            ..Config::default()
        }
    }

    #[test]
    fn pins_stop_at_the_radial_limit_but_unpinning_still_works() {
        let limit = max_wedges();
        let mut c = many(limit + 1);
        for i in 0..limit {
            assert!(c.toggle_pin(i));
        }
        assert!(!c.toggle_pin(limit), "one wedge too many");
        assert!(!c.apps[limit].pinned, "the refused pin is undone");
        assert!(c.toggle_pin(0) && c.toggle_pin(limit));
        let mut edited = many(limit + 2);
        edited.apps.iter_mut().for_each(|a| a.pinned = true);
        assert!(
            edited.toggle_pin(0),
            "a file edited past the limit can still unpin"
        );
    }

    #[test]
    fn the_pin_limit_counts_wedges_so_a_folder_holds_any_number() {
        let mut c = many(3 * max_wedges());
        for i in 0..c.apps.len() {
            assert!(c.set_folder(i, "All"));
        }
        assert!(c.toggle_folder_pin("All"));
        assert_eq!(c.slots(Surface::Radial).len(), 1);
        assert_eq!(c.members("All").len(), 3 * max_wedges());
    }

    #[test]
    fn a_pinned_app_in_a_folder_is_its_own_wedge_and_a_pinned_folder_is_one() {
        let mut c = three();
        assert!(c.set_folder(0, "Dev") && c.set_folder(1, "Dev"));
        assert!(c.toggle_pin(1));
        assert_eq!(c.slots(Surface::Radial), [Slot::App(1)]);
        assert!(c.toggle_folder_pin("Dev"));
        assert!(!c.toggle_folder_pin("Nope"), "no such folder");
        assert_eq!(
            c.slots(Surface::Radial),
            [Slot::Folder("Dev".into()), Slot::App(1)],
            "both wedges, in drawer order"
        );
        assert!(c.toggle_folder_pin("Dev"), "unpin");
        assert_eq!(c.slots(Surface::Radial), [Slot::App(1)]);
    }

    #[test]
    fn an_emptied_folder_forgets_its_pin() {
        let mut c = three();
        assert!(c.set_folder(0, "Dev"));
        assert!(c.toggle_folder_pin("Dev"));
        assert!(c.set_folder(0, ""));
        assert!(c.pinned_folders.is_empty());
        assert!(c.set_folder(0, "Dev"));
        assert!(c.slots(Surface::Radial).is_empty());
    }

    #[test]
    fn dragging_in_the_drawer_reorders_and_files_apps() {
        let mut c = three();
        assert!(c.set_folder(1, "Dev"));
        // a onto the Dev folder tile: joins it
        assert!(c.move_slot(&Slot::App(0), &Slot::Folder("Dev".into())));
        assert_eq!(c.members("Dev"), [0, 1]);
        assert!(
            !c.move_slot(&Slot::App(0), &Slot::Folder("Dev".into())),
            "already in"
        );
        // c onto b (in the open panel): takes b's place and folder
        assert!(c.move_slot(&Slot::App(2), &Slot::App(1)));
        assert_eq!(names(&c), ["a", "c", "b"]);
        assert_eq!(c.members("Dev"), [0, 1, 2]);
        // b onto nothing-in-folder: a loose app would need one; add one
        assert!(c.add_apps([app("d")]));
        assert!(c.move_slot(&Slot::App(2), &Slot::App(3)));
        assert_eq!(names(&c), ["a", "c", "d", "b"]);
        assert!(
            c.apps[3].folder.is_none(),
            "dropped on a loose app: leaves the folder"
        );
        assert!(!c.move_slot(&Slot::App(3), &Slot::App(3)));
        assert!(!c.move_slot(&Slot::App(9), &Slot::App(0)), "stale index");
    }

    #[test]
    fn dragging_a_folder_moves_all_its_apps_as_a_block() {
        let mut c = three();
        assert!(c.add_apps([app("d")]));
        assert!(c.set_folder(0, "Dev") && c.set_folder(2, "Dev"));
        // forward: Dev (a,c) lands after d
        assert!(c.move_slot(&Slot::Folder("Dev".into()), &Slot::App(3)));
        assert_eq!(names(&c), ["b", "d", "a", "c"]);
        // backward: onto b
        assert!(c.move_slot(&Slot::Folder("Dev".into()), &Slot::App(0)));
        assert_eq!(names(&c), ["a", "c", "b", "d"]);
        assert!(
            !c.move_slot(&Slot::Folder("Dev".into()), &Slot::Folder("Dev".into())),
            "onto itself"
        );
        assert!(!c.move_slot(&Slot::Folder("Nope".into()), &Slot::App(0)));
    }

    #[test]
    fn dragging_in_the_radial_reorders_and_an_app_dropped_on_a_folder_joins_it() {
        let mut c = three();
        for app in &mut c.apps {
            app.pinned = true;
        }
        assert!(c.move_radial(2, 0));
        assert_eq!(
            c.slots(Surface::Radial),
            [Slot::App(2), Slot::App(0), Slot::App(1)]
        );
        assert!(!c.move_radial(1, 1) && !c.move_radial(0, 9));
        assert!(c.set_folder(0, "Dev"));
        assert!(c.toggle_folder_pin("Dev"));
        let slots = c.slots(Surface::Radial);
        let app_b = slots.iter().position(|s| *s == Slot::App(1)).unwrap();
        let dev = slots
            .iter()
            .position(|s| matches!(s, Slot::Folder(_)))
            .unwrap();
        assert!(c.move_radial(app_b, dev));
        assert!(c.apps[1].in_folder("Dev") && !c.apps[1].pinned);
    }

    #[test]
    fn adding_a_known_target_is_a_no_op() {
        let mut c = three();
        assert!(!c.add_apps([app("b")]));
        assert!(!c.add_apps([app("B")]), "paths ignore case on Windows");
        assert!(c.add_apps([app("b"), app("d")]));
        assert_eq!(names(&c), ["a", "b", "c", "d"]);
    }

    #[test]
    fn scanning_pins_takes_only_lnk_files_directly_in_the_folder() {
        let dir = Scratch::new("pins");
        std::fs::create_dir_all(dir.file("Tombstones")).unwrap();
        for f in ["B.lnk", "a.LNK", "notes.txt", "Tombstones/Old.lnk"] {
            std::fs::write(dir.file(f), "").unwrap();
        }
        std::fs::create_dir_all(dir.file("Folder.lnk")).unwrap();
        assert_eq!(
            scan_pins(&dir.0).unwrap(),
            [dir.file("B.lnk"), dir.file("a.LNK")]
        );
    }

    #[test]
    fn scanning_a_missing_pins_folder_is_an_error() {
        assert!(scan_pins(&Scratch::new("nopins").file("x")).is_err());
    }

    fn fake_resolve(p: &Path) -> Option<PathBuf> {
        let name = p.file_stem()?.to_str()?;
        (name != "Store").then(|| PathBuf::from(format!(r"C:\Apps\{name}.exe")))
    }

    #[test]
    fn importing_pins_skips_apps_already_in_the_drawer_as_exe_or_lnk() {
        let mut c = Config {
            apps: vec![
                app(r"C:\Apps\Disc.exe"),
                app(r"C:\Links\Chat.lnk"),
                app(r"C:\Pins\Mail.lnk"),
            ],
            ..Config::default()
        };
        let mut pins: Vec<PathBuf> = ["Disc", "Chat", "Mail", "Code", "Code2", "Store"]
            .map(|n| PathBuf::from(format!(r"C:\Pins\{n}.lnk")))
            .into();
        pins.push(PathBuf::from(r"C:\Other\Code.lnk"));
        assert_eq!(c.import_pins(&pins, fake_resolve), 3);
        assert_eq!(c.apps.len(), 6);
        assert_eq!(c.import_pins(&pins, fake_resolve), 0);
    }

    pub(crate) fn touch(path: &Path) {
        let before = modified(path).unwrap();
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(before + std::time::Duration::from_secs(5))
            .unwrap();
    }

    #[test]
    fn a_file_edited_behind_our_back_or_broken_is_never_saved_over() {
        let dir = Scratch::new("guard");
        let path = dir.file("config.toml");
        let mut file = ConfigFile::new(path.clone());
        let mut config = file.load().unwrap();
        assert!(file.save(&config).is_ok(), "a fresh copy saves");

        std::fs::write(&path, "max_columns = 3\n").unwrap();
        touch(&path);
        assert!(file.stale());
        assert!(file.save(&config).is_err() && file.behind());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "max_columns = 3\n");
        config = file.load().unwrap();
        assert_eq!(config.max_columns, 3, "the edit was taken in");
        assert!(!file.behind());
        assert!(file.save(&config).is_ok());

        std::fs::write(&path, "[[apps]\n").unwrap();
        touch(&path);
        assert!(file.load().is_err());
        assert!(!file.stale(), "read, but broken");
        assert!(file.save(&config).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[[apps]\n");
    }

    #[test]
    fn columns_are_clamped_when_the_file_loads_and_stepped_within_limits() {
        let dir = Scratch::new("columns");
        std::fs::create_dir_all(&dir.0).unwrap();
        let path = dir.file("config.toml");
        for (written, loaded) in [(50, MAX_COLUMNS), (0, 1), (3, 3)] {
            std::fs::write(&path, format!("max_columns = {written}\n")).unwrap();
            assert_eq!(load(&path).unwrap().max_columns, loaded);
        }
        let mut c = Config {
            max_columns: 1,
            ..Config::default()
        };
        assert!(!c.step_columns(false));
        assert!(c.step_columns(true) && c.max_columns == 2);
        c.max_columns = MAX_COLUMNS;
        assert!(!c.step_columns(true));
        assert!(c.step_columns(false) && c.max_columns == MAX_COLUMNS - 1);
    }

    #[test]
    fn an_empty_file_is_an_error_naming_the_path_and_is_left_alone() {
        let dir = Scratch::new("empty");
        std::fs::create_dir_all(&dir.0).unwrap();
        let path = dir.file("config.toml");
        for text in ["", " \r\n\t\n"] {
            std::fs::write(&path, text).unwrap();
            let error = load(&path).unwrap_err();
            assert!(error.contains(&path.display().to_string()) && error.contains("empty"));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        }
        let mut file = ConfigFile::new(path.clone());
        assert!(file.load().is_err());
        assert!(file.save(&Config::default()).is_err(), "never saved over");
    }

    #[test]
    fn a_folder_name_is_trimmed_and_never_blank() {
        assert_eq!(FolderName::new("  Work ").unwrap().as_str(), "Work");
        assert_eq!(FolderName::new(""), None);
        assert_eq!(FolderName::new(" \t"), None);
        let config: Config = toml::from_str(
            "[[apps]]\nname = \"a\"\ntarget = \"a.exe\"\nfolder = \"  \"\n\
             [[apps]]\nname = \"b\"\ntarget = \"b.exe\"\nfolder = \" Work \"\n",
        )
        .unwrap();
        assert_eq!(config.apps[0].folder, None);
        assert_eq!(config.apps[1].folder, FolderName::new("Work"));
        assert!(
            toml::to_string(&config)
                .unwrap()
                .contains("folder = \"Work\"")
        );
    }

    #[test]
    fn the_config_lives_under_appdata() {
        let path = default_path().expect("a Windows session has %APPDATA%");
        assert!(path.is_absolute() && path.ends_with(r"Popit\config.toml"));
    }
}
