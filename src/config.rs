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
    pub apps: Vec<AppEntry>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            max_columns: 6,
            launch_at_login: false,
            check_updates: true,
            prerelease_updates: false,
            apps: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Drawer,
    Radial,
}

impl Surface {
    fn shows(self, app: &AppEntry) -> bool {
        self == Self::Drawer || app.pinned
    }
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
        changed
    }

    pub fn slots(&self, surface: Surface) -> Vec<Slot> {
        let mut slots: Vec<Slot> = Vec::new();
        for (i, app) in self.apps.iter().enumerate() {
            if !surface.shows(app) {
                continue;
            }
            match &app.folder {
                None => slots.push(Slot::App(i)),
                Some(name) => {
                    let name = name.as_str();
                    if !slots
                        .iter()
                        .any(|s| matches!(s, Slot::Folder(n) if n == name))
                    {
                        slots.push(Slot::Folder(name.to_string()));
                    }
                }
            }
        }
        slots
    }

    pub fn radial_target(&self, slot: Option<usize>, fan_child: Option<usize>) -> Option<usize> {
        match self.slots(Surface::Radial).get(slot?)? {
            Slot::App(i) => Some(*i),
            Slot::Folder(name) => self.members(name, Surface::Radial).get(fan_child?).copied(),
        }
    }

    pub fn members(&self, folder: &str, surface: Surface) -> Vec<usize> {
        (0..self.apps.len())
            .filter(|&i| {
                let app = &self.apps[i];
                app.in_folder(folder) && surface.shows(app)
            })
            .collect()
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
}

impl ConfigFile {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            mtime: None,
            broken: false,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn stale(&self) -> bool {
        modified(&self.path) != self.mtime
    }

    pub fn load(&mut self) -> Result<Config, String> {
        let loaded = load(&self.path);
        self.mtime = modified(&self.path);
        self.broken = loaded.is_err();
        loaded
    }

    pub fn save(&mut self, config: &Config) -> io::Result<()> {
        if self.broken || self.stale() {
            return Err(io::Error::other(
                "config.toml changed on disk or does not parse",
            ));
        }
        save(&self.path, config)?;
        self.mtime = modified(&self.path);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("popit-test-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Self(dir)
        }

        fn file(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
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
        assert_eq!(c.members("Work", Surface::Drawer), [0, 2]);
        c.apps[2].pinned = true;
        c.apps[3].pinned = true;
        assert_eq!(
            c.slots(Surface::Radial),
            [Slot::Folder("Work".into()), Slot::App(3)]
        );
        assert_eq!(c.members("Work", Surface::Radial), [2]);
        assert_eq!(c.radial_target(Some(1), None), Some(3));
        assert_eq!(
            c.radial_target(Some(0), None),
            None,
            "a folder alone launches nothing"
        );
        assert_eq!(c.radial_target(Some(0), Some(0)), Some(2));
        assert_eq!(c.radial_target(Some(0), Some(1)), None);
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
            assert!(c.toggle_pin(i));
        }
        assert_eq!(c.slots(Surface::Radial).len(), 1);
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

    fn touch(path: &Path) {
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
        assert!(file.save(&config).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "max_columns = 3\n");
        config = file.load().unwrap();
        assert_eq!(config.max_columns, 3, "the edit was taken in");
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
