//! Launcher folders, settings, accounts and instances. JSON layout matches the Java launcher.

pub use crate::location::launcher_dir;
use crate::location::{is_same, rewrite_tree};
use md5::{Digest, Md5};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub fn instances_dir() -> PathBuf {
    launcher_dir().join("instances")
}

pub fn runtimes_dir() -> PathBuf {
    launcher_dir().join("runtimes")
}

pub fn ensure_dirs() {
    let _ = fs::create_dir_all(instances_dir());
    let _ = fs::create_dir_all(runtimes_dir());
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(value)?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text)?;
    fs::rename(tmp, path)
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "UPPERCASE")]
pub enum ProxyType {
    #[default]
    System,
    None,
    Socks5,
    Http,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct ProxySettings {
    #[serde(rename = "type")]
    pub kind: ProxyType,
    pub address: String,
    pub port: u16,
    pub username: String,
    pub password: String,
}

impl Default for ProxySettings {
    fn default() -> Self {
        Self {
            kind: ProxyType::System,
            address: String::new(),
            port: 1080,
            username: String::new(),
            password: String::new(),
        }
    }
}

/// Size of the game window. Minecraft decides unless `custom` or `fullscreen` is set.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(default)]
pub struct GameWindow {
    pub custom: bool,
    pub width: u32,
    pub height: u32,
    pub fullscreen: bool,
}

impl Default for GameWindow {
    fn default() -> Self {
        Self { custom: false, width: 854, height: 480, fullscreen: false }
    }
}

/// Commands run around the game.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Commands {
    pub pre_launch: String,
    /// Program that starts Java, such as a performance overlay.
    pub wrapper: String,
    pub post_exit: String,
}

/// What the launcher does around a game session.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Behaviour {
    pub minimize_on_launch: bool,
    pub close_on_quit: bool,
    pub show_console_on_launch: bool,
    pub show_console_on_crash: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Memory {
    pub min: u32,
    pub max: u32,
}

/// Per-instance replacements for global settings; `None` means use the global value.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Overrides {
    pub memory: Option<Memory>,
    pub java_args: Option<String>,
    pub window: Option<GameWindow>,
    pub behaviour: Option<Behaviour>,
    pub commands: Option<Commands>,
    pub env_vars: Option<String>,
    /// Username to play with; empty uses the default account.
    pub account: String,
    /// Server to join as soon as the game starts.
    pub join_server: String,
}

/// Order of instances inside each group.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub enum SortBy {
    #[default]
    Name,
    LastPlayed,
    Playtime,
}

/// How the toolbar and sidebar icons are drawn.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub enum IconStyle {
    #[default]
    Outline,
    Tiles,
    Mono,
}

/// Size of the squares in the instance grid.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub enum TileSize {
    Small,
    #[default]
    Medium,
    Large,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub theme: String,
    pub start_minimized: bool,
    pub close_on_quit: bool,
    pub show_console_on_launch: bool,
    pub show_console_on_crash: bool,
    pub proxy: ProxySettings,
    #[serde(rename = "memoryMB")]
    pub memory_mb: u32,
    pub custom_java_args: String,
    pub default_java_path: String,
    #[serde(rename = "minMemoryMB")]
    pub min_memory_mb: u32,
    pub minimize_on_launch: bool,
    pub window: GameWindow,
    pub commands: Commands,
    /// One NAME=value pair per line.
    pub env_vars: String,
    pub check_updates: bool,
    /// A version the user chose not to be asked about again.
    pub skipped_version: String,
    pub sort_by: SortBy,
    /// Zoom of the whole interface; 1.0 is normal.
    pub ui_scale: f32,
    pub show_playtime: bool,
    pub default_loader: Loader,
    /// `#rrggbb`, or empty for the theme's own colour.
    pub accent: String,
    pub background: String,
    pub icon_style: IconStyle,
    pub tile_size: TileSize,
    /// Icon of instances that have none of their own.
    pub default_icon: String,
}

impl Settings {
    /// The interface scale, kept within a usable range even if the file was edited.
    pub fn zoom(&self) -> f32 {
        if self.ui_scale.is_finite() { self.ui_scale.clamp(0.8, 1.5) } else { 1.0 }
    }

    pub fn behaviour(&self) -> Behaviour {
        Behaviour {
            minimize_on_launch: self.minimize_on_launch,
            close_on_quit: self.close_on_quit,
            show_console_on_launch: self.show_console_on_launch,
            show_console_on_crash: self.show_console_on_crash,
        }
    }

    /// The settings an instance actually launches with.
    pub fn for_instance(&self, o: &Overrides) -> Settings {
        let mut s = self.clone();
        if let Some(m) = o.memory {
            (s.min_memory_mb, s.memory_mb) = (m.min, m.max);
        }
        if let Some(args) = &o.java_args {
            s.custom_java_args = args.clone();
        }
        if let Some(window) = o.window {
            s.window = window;
        }
        if let Some(b) = o.behaviour {
            s.minimize_on_launch = b.minimize_on_launch;
            s.close_on_quit = b.close_on_quit;
            s.show_console_on_launch = b.show_console_on_launch;
            s.show_console_on_crash = b.show_console_on_crash;
        }
        if let Some(commands) = &o.commands {
            s.commands = commands.clone();
        }
        if let Some(env) = &o.env_vars {
            s.env_vars = env.clone();
        }
        s
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "dark".into(),
            start_minimized: false,
            close_on_quit: false,
            show_console_on_launch: false,
            show_console_on_crash: true,
            proxy: ProxySettings::default(),
            memory_mb: 4096,
            custom_java_args: String::new(),
            default_java_path: String::new(),
            min_memory_mb: 512,
            minimize_on_launch: false,
            window: GameWindow::default(),
            commands: Commands::default(),
            env_vars: String::new(),
            check_updates: true,
            skipped_version: String::new(),
            sort_by: SortBy::Name,
            ui_scale: 1.0,
            show_playtime: true,
            default_loader: Loader::None,
            accent: String::new(),
            background: String::new(),
            icon_style: IconStyle::Outline,
            tile_size: TileSize::Medium,
            default_icon: "grass".into(),
        }
    }
}

pub fn load_settings() -> Settings {
    read_json(&launcher_dir().join("settings.json")).unwrap_or_default()
}

pub fn save_settings(settings: &Settings) -> io::Result<()> {
    write_json(&launcher_dir().join("settings.json"), settings)
}

/// Only offline accounts for now, as in the Java launcher.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Account {
    #[serde(rename = "type")]
    pub kind: String,
    pub username: String,
    pub uuid: String,
}

/// Same value as Java's UUID.nameUUIDFromBytes("OfflinePlayer:<name>"), without dashes.
pub fn offline_uuid(username: &str) -> String {
    let mut hash: [u8; 16] = Md5::digest(format!("OfflinePlayer:{username}").as_bytes()).into();
    hash[6] = (hash[6] & 0x0f) | 0x30;
    hash[8] = (hash[8] & 0x3f) | 0x80;
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn load_accounts() -> Vec<Account> {
    read_json(&launcher_dir().join("accounts.json")).unwrap_or_default()
}

pub fn save_accounts(accounts: &[Account]) -> io::Result<()> {
    write_json(&launcher_dir().join("accounts.json"), &accounts)
}

pub fn add_offline(accounts: &mut Vec<Account>, username: &str) -> Result<(), String> {
    let name = username.trim();
    if name.is_empty() {
        return Err("Username cannot be empty".into());
    }
    if name.chars().count() > 16 {
        return Err("Username must be 16 characters or fewer".into());
    }
    if accounts.iter().any(|a| a.username.eq_ignore_ascii_case(name)) {
        return Ok(());
    }
    accounts.push(Account { kind: "offline".into(), username: name.into(), uuid: offline_uuid(name) });
    save_accounts(accounts).map_err(|e| e.to_string())
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "UPPERCASE")]
pub enum Loader {
    #[default]
    None,
    Fabric,
    Forge,
}

impl Loader {
    pub fn label(self) -> &'static str {
        match self {
            Loader::None => "Vanilla",
            Loader::Fabric => "Fabric",
            Loader::Forge => "Forge",
        }
    }

    /// Name used by Modrinth filters.
    pub fn modrinth(self) -> Option<&'static str> {
        match self {
            Loader::None => None,
            Loader::Fabric => Some("fabric"),
            Loader::Forge => Some("forge"),
        }
    }
}

/// Maximum number of characters in an instance folder name (leaves room for suffixes).
pub const MAX_FOLDER_NAME: usize = 100;

fn is_reserved_device(stem: &str) -> bool {
    let upper = stem.to_ascii_uppercase();
    if matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") {
        return true;
    }
    if let Some(rest) = upper.strip_prefix("COM").or_else(|| upper.strip_prefix("LPT")) {
        return matches!(rest, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³");
    }
    false
}

/// Turns an instance name into a safe single Windows folder name.
/// `;` and `!` are also replaced because they break Java classpaths.
pub fn sanitize_folder_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars() {
        let bad = matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | ';' | '!')
            || (c as u32) < 0x20
            || c == '\u{7f}';
        out.push(if bad { '_' } else { c });
    }
    let out: String = out.trim_matches(|c| c == '.' || c == ' ').chars().take(MAX_FOLDER_NAME).collect();
    let mut out = out.trim_end_matches(|c| c == '.' || c == ' ').to_string();
    if out.is_empty() {
        return "Instance".into();
    }
    // Windows device names are reserved even with an extension (CON.txt, NUL.foo).
    if is_reserved_device(out.split('.').next().unwrap_or("")) {
        if out.chars().count() >= MAX_FOLDER_NAME {
            out.pop();
            out = out.trim_end_matches(|c| c == '.' || c == ' ').to_string();
        }
        out.insert(0, '_');
    }
    out
}

/// Picks a folder name that does not collide (case-insensitively) with an existing folder.
pub fn unique_folder_name(instances: &Path, name: &str) -> String {
    let base = sanitize_folder_name(name);
    let entries: Vec<String> = fs::read_dir(instances)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .collect();
    let existing: HashSet<String> = entries.iter().map(|s| s.to_lowercase()).collect();
    if !existing.contains(&base.to_lowercase()) {
        return base;
    }
    // Reuse the casing of the existing folder when adding a numeric suffix.
    let base = entries.iter().find(|e| e.to_lowercase() == base.to_lowercase()).cloned().unwrap_or(base);
    for n in 2..=9999 {
        let candidate = format!("{base} ({n})");
        if !existing.contains(&candidate.to_lowercase()) {
            return candidate;
        }
    }
    format!("{base} ({})", uuid::Uuid::new_v4().simple())
}

/// Reserves a fresh folder with `create_dir` (never merging into an existing one).
pub fn allocate_instance_dir(instances: &Path, name: &str) -> io::Result<PathBuf> {
    fs::create_dir_all(instances)?;
    let entries: Vec<String> = fs::read_dir(instances)?
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .collect();
    let existing: HashSet<String> = entries.iter().map(|s| s.to_lowercase()).collect();
    let base = sanitize_folder_name(name);
    let base = if existing.contains(&base.to_lowercase()) {
        entries.iter().find(|e| e.to_lowercase() == base.to_lowercase()).cloned().unwrap_or(base)
    } else {
        base
    };

    let mut candidates: Vec<String> = Vec::new();
    if !existing.contains(&base.to_lowercase()) {
        candidates.push(base.clone());
    }
    for n in 2..=9999 {
        candidates.push(format!("{base} ({n})"));
    }
    for candidate in candidates {
        let dir = instances.join(candidate);
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    let dir = instances.join(format!("{base} ({})", uuid::Uuid::new_v4().simple()));
    fs::create_dir(&dir)?;
    Ok(dir)
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Instance {
    pub id: String,
    pub name: String,
    pub group: String,
    pub mc_version: String,
    pub loader: Loader,
    pub loader_version: String,
    pub version_id: String,
    pub java_path_override: String,
    pub playtime_seconds: u64,
    pub last_played: u64,
    pub overrides: Overrides,
    pub notes: String,
    /// A built-in icon name, `letter`, `file:<name>` in the instance folder, or empty.
    pub icon: String,
    /// Chosen locations for folders such as `mods` or `saves`, keyed by folder name.
    pub content_dirs: std::collections::BTreeMap<String, String>,
    /// Where this instance was loaded from; not stored in instance.json.
    #[serde(skip)]
    pub path: PathBuf,
}

impl Instance {
    pub fn new() -> Self {
        Self { id: uuid::Uuid::new_v4().to_string(), name: "New Instance".into(), ..Default::default() }
    }

    /// Resolves the folder from where the instance was loaded, never from its id.
    pub fn dir(&self) -> PathBuf {
        if !self.path.as_os_str().is_empty() {
            return self.path.clone();
        }
        let instances = instances_dir();
        instances.join(unique_folder_name(&instances, &self.name))
    }

    /// Changes the name and moves the folder to match. The id, and so shortcuts, stay.
    pub fn rename(&mut self, name: &str) -> io::Result<()> {
        let name = name.trim();
        if name.is_empty() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "The name cannot be empty"));
        }
        let old = self.path.clone();
        let parent = old.parent().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Instance has no folder"))?;
        let wanted = sanitize_folder_name(name);
        let current = old.file_name().unwrap_or_default().to_string_lossy().into_owned();
        // A change of capitals only must not count as a clash with itself.
        let folder = if wanted.to_lowercase() == current.to_lowercase() { wanted } else { unique_folder_name(parent, name) };
        let target = parent.join(folder);
        if target != old {
            fs::rename(&old, &target)?;
        }
        let previous = std::mem::replace(&mut self.name, name.to_string());
        self.path = target.clone();
        if let Err(e) = self.save() {
            self.name = previous;
            if target != old && fs::rename(&target, &old).is_ok() {
                self.path = old;
            }
            return Err(e);
        }
        Ok(())
    }

    /// Reserves a fresh folder for a new instance before saving or downloading.
    pub fn allocate_dir(&mut self) -> io::Result<()> {
        self.path = allocate_instance_dir(&instances_dir(), &self.name)?;
        Ok(())
    }

    /// Removes the folder just allocated for a failed create (no instance.json exists yet).
    /// Refuses to touch anything outside this instance's own freshly allocated folder.
    pub fn remove_allocated_dir(&self) -> io::Result<()> {
        self.remove_allocated_from(&instances_dir())
    }

    pub(crate) fn remove_allocated_from(&self, instances: &Path) -> io::Result<()> {
        let allocated_name = self.path.file_name().and_then(|n| n.to_str());
        let base = sanitize_folder_name(&self.name);
        let name_matches = allocated_name.is_some_and(|n| {
            n.strip_prefix(&base).is_some_and(|rest| rest.is_empty() || rest.starts_with(" ("))
        });
        if self.path.as_os_str().is_empty()
            || !self.path.parent().is_some_and(|p| is_same(p, instances))
            || !name_matches
        {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "no allocated instance folder"));
        }
        match fs::remove_dir_all(&self.path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    pub fn minecraft_dir(&self) -> PathBuf {
        self.dir().join("minecraft")
    }
    pub fn versions_dir(&self) -> PathBuf {
        self.minecraft_dir().join("versions")
    }
    pub fn libraries_dir(&self) -> PathBuf {
        self.minecraft_dir().join("libraries")
    }
    pub fn assets_dir(&self) -> PathBuf {
        self.minecraft_dir().join("assets")
    }
    pub fn natives_dir(&self) -> PathBuf {
        self.minecraft_dir().join("natives")
    }
    pub fn saves_dir(&self) -> PathBuf {
        self.folder("saves")
    }

    /// The chosen location of a folder, if the instance does not use its own.
    pub fn content_dir(&self, name: &str) -> Option<PathBuf> {
        self.content_dirs.get(name).filter(|p| !p.is_empty()).map(PathBuf::from)
    }

    /// Where `mods`, `saves` and the like are read from.
    pub fn folder(&self, name: &str) -> PathBuf {
        self.content_dir(name).unwrap_or_else(|| self.minecraft_dir().join(name))
    }

    pub fn save(&self) -> io::Result<()> {
        write_json(&self.dir().join("instance.json"), self)
    }

    /// Only ever deletes this instance's own folder, verified by its instance.json id.
    pub fn delete(&self) -> io::Result<()> {
        self.delete_from(&instances_dir())
    }

    pub(crate) fn delete_from(&self, instances: &Path) -> io::Result<()> {
        if self.id.is_empty() || self.id.contains(['/', '\\']) || self.id.contains("..") {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid instance id"));
        }
        let dir = self.dir();
        let belongs = dir.parent().is_some_and(|p| is_same(p, instances))
            && dir.file_name().is_some()
            && read_json::<Instance>(&dir.join("instance.json")).is_some_and(|i| i.id == self.id);
        if !belongs {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "instance folder does not belong to this instance"));
        }
        match fs::remove_dir_all(dir) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

pub fn load_instances_in(instances: &Path) -> Vec<Instance> {
    let Ok(entries) = fs::read_dir(instances) else { return Vec::new() };
    let mut out: Vec<Instance> = entries
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let mut inst = read_json::<Instance>(&e.path().join("instance.json"))?;
            inst.path = e.path();
            Some(inst)
        })
        .filter(|i| !i.id.is_empty())
        .collect();
    out.sort_by_key(|i| i.name.to_lowercase());
    out
}

pub fn load_instances() -> Vec<Instance> {
    load_instances_in(&instances_dir())
}

/// Renames old UUID-named instance folders to their sanitized instance names.
/// Non-UUID folders are never touched, so running this twice changes nothing and
/// a folder that cannot be renamed (e.g. in use) keeps working under its old name.
pub fn migrate_uuid_folders(instances: &Path) {
    let Ok(entries) = fs::read_dir(instances) else { return };
    let paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    for path in paths {
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
        if uuid::Uuid::parse_str(name).is_err() {
            continue;
        }
        let Some(inst) = read_json::<Instance>(&path.join("instance.json")) else { continue };
        let target_name = unique_folder_name(instances, &inst.name);
        if name.eq_ignore_ascii_case(&target_name) {
            continue;
        }
        let target = instances.join(target_name);
        if fs::rename(&path, &target).is_ok() {
            let _ = rewrite_tree(&target, &path, &target);
        }
    }
}

pub fn migrate_instance_folders() {
    migrate_uuid_folders(&instances_dir());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct Temp(PathBuf);
    fn temp(name: &str) -> Temp {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("greenlauncher-data-{name}-{stamp}"));
        fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write_instance(dir: &Path, name: &str) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        let inst = Instance { id: id.clone(), name: name.into(), ..Default::default() };
        fs::create_dir_all(dir).unwrap();
        write_json(&dir.join("instance.json"), &inst).unwrap();
        id
    }

    #[test]
    fn offline_uuid_matches_java() {
        // Known vanilla offline UUID for "Notch".
        assert_eq!(offline_uuid("Notch"), "b50ad385829d3141a2167e7d7539ba7f");
    }

    #[test]
    fn rejects_bad_usernames() {
        let mut accounts = Vec::new();
        assert!(add_offline(&mut accounts, "  ").is_err());
        assert!(add_offline(&mut accounts, "ThisNameIsWayTooLong").is_err());
        assert!(accounts.is_empty());
    }

    #[test]
    fn reads_java_json() {
        let i: Instance = serde_json::from_str(r#"{"id":"a","mcVersion":"1.20.1","loader":"FABRIC","playtimeSeconds":5}"#).unwrap();
        assert_eq!((i.mc_version.as_str(), i.loader, i.playtime_seconds), ("1.20.1", Loader::Fabric, 5));
        let s: Settings = serde_json::from_str(r#"{"memoryMB":2048,"proxy":{"type":"SOCKS5","port":9}}"#).unwrap();
        assert_eq!((s.memory_mb, s.proxy.kind, s.proxy.port), (2048, ProxyType::Socks5, 9));
    }

    #[test]
    fn instance_overrides_replace_only_what_they_set() {
        let global = Settings { memory_mb: 4096, custom_java_args: "-Dglobal".into(), ..Default::default() };
        let mut o = Overrides { memory: Some(Memory { min: 1024, max: 8192 }), ..Default::default() };
        let s = global.for_instance(&o);
        assert_eq!((s.min_memory_mb, s.memory_mb, s.custom_java_args.as_str()), (1024, 8192, "-Dglobal"));

        o.behaviour = Some(Behaviour { close_on_quit: true, ..global.behaviour() });
        let back: Overrides = serde_json::from_str(&serde_json::to_string(&o).unwrap()).unwrap();
        assert_eq!(back, o);
        // instance.json files written before overrides existed still load.
        let old: Instance = serde_json::from_str(r#"{"id":"a","name":"b"}"#).unwrap();
        assert_eq!(old.overrides, Overrides::default());
    }

    #[test]
    fn sanitizes_windows_folder_names() {
        assert_eq!(sanitize_folder_name("26.3"), "26.3");
        assert_eq!(sanitize_folder_name("A<B>:C\"D/E\\F|G?H*I;J!K"), "A_B__C_D_E_F_G_H_I_J_K");
        assert_eq!(sanitize_folder_name("  My Instance.  "), "My Instance");
        assert_eq!(sanitize_folder_name("..."), "Instance");
        assert_eq!(sanitize_folder_name(""), "Instance");
        assert_eq!(sanitize_folder_name("CON"), "_CON");
        assert_eq!(sanitize_folder_name("nul.txt"), "_nul.txt");
        assert_eq!(sanitize_folder_name("com1"), "_com1");
        assert_eq!(sanitize_folder_name("LPT9"), "_LPT9");
        assert_eq!(sanitize_folder_name("COM¹"), "_COM¹");
        assert_eq!(sanitize_folder_name("ordinary"), "ordinary");
        assert!(sanitize_folder_name(&"x".repeat(500)).chars().count() <= MAX_FOLDER_NAME);
        assert_eq!(sanitize_folder_name(&format!("{}.", "a".repeat(MAX_FOLDER_NAME + 3))).len(), MAX_FOLDER_NAME);
        assert!(!sanitize_folder_name("a\0b\nc").contains(['\0', '\n']));
    }

    #[test]
    fn avoids_case_insensitive_duplicates() {
        let t = temp("duplicates");
        let dir = &t.0;
        assert_eq!(unique_folder_name(dir, "My Instance"), "My Instance");
        fs::create_dir_all(dir.join("My Instance")).unwrap();
        assert_eq!(unique_folder_name(dir, "my instance"), "My Instance (2)");
        fs::create_dir_all(dir.join("MY INSTANCE (2)")).unwrap();
        assert_eq!(unique_folder_name(dir, "My Instance"), "My Instance (3)");
        let dir2 = allocate_instance_dir(dir, "My Instance").unwrap();
        assert_eq!(dir2.file_name().unwrap(), "My Instance (3)");
    }

    #[test]
    fn migrates_uuid_folders_idempotently() {
        let t = temp("migrate");
        let dir = &t.0;
        let uuid = uuid::Uuid::new_v4().to_string();
        let old = dir.join(&uuid);
        let id = write_instance(&old, "Survival: 1.21!");
        fs::create_dir_all(old.join("minecraft")).unwrap();
        fs::write(old.join("minecraft/launcher_profiles.json"),
            format!(r#"{{"gameDir":"{}"}}"#, old.join("minecraft").to_string_lossy().replace('\\', "\\\\"))).unwrap();

        migrate_uuid_folders(dir);

        let expected = dir.join("Survival_ 1.21_");
        assert!(expected.is_dir());
        assert!(!old.exists());
        let loaded = load_instances_in(dir);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].id, id);
        assert_eq!(loaded[0].dir(), expected);
        let profiles = fs::read_to_string(expected.join("minecraft/launcher_profiles.json")).unwrap();
        assert!(profiles.contains(&expected.join("minecraft").to_string_lossy().replace('\\', "\\\\")));

        // Second run changes nothing.
        migrate_uuid_folders(dir);
        assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
        assert!(expected.is_dir());
    }

    #[test]
    fn duplicate_names_stay_separate_on_migration() {
        let t = temp("migrate-dup");
        let dir = &t.0;
        let id1 = write_instance(&dir.join(uuid::Uuid::new_v4().to_string()), "Same");
        let id2 = write_instance(&dir.join(uuid::Uuid::new_v4().to_string()), "same");
        migrate_uuid_folders(dir);
        let loaded = load_instances_in(dir);
        assert_eq!(loaded.len(), 2);
        let mut names: Vec<String> = loaded.iter().map(|i| i.dir().file_name().unwrap().to_string_lossy().to_lowercase()).collect();
        names.sort();
        assert_eq!(names, ["same", "same (2)"]);
        assert!(loaded.iter().any(|i| i.id == id1));
        assert!(loaded.iter().any(|i| i.id == id2));
        migrate_uuid_folders(dir);
        assert_eq!(load_instances_in(dir).len(), 2);
    }

    #[test]
    fn renaming_moves_the_folder_without_clashing() {
        let tmp = temp("rename");
        let root: &Path = &tmp.0;
        write_instance(&root.join("A"), "A");
        write_instance(&root.join("Taken"), "Taken");
        let mut a = load_instances_in(root).into_iter().find(|i| i.name == "A").unwrap();
        let id = a.id.clone();
        a.rename("a").unwrap();
        assert_eq!(a.path.file_name().unwrap(), "a");
        a.rename("taken").unwrap();
        assert_eq!((a.name.as_str(), a.id.as_str()), ("taken", id.as_str()));
        assert!(a.path.join("instance.json").is_file() && a.path != root.join("Taken"));
        assert!(a.rename("  ").is_err());
    }

    #[test]
    fn delete_only_removes_its_own_folder() {
        let t = temp("delete");
        let dir = &t.0;
        let folder = allocate_instance_dir(dir, "My Instance").unwrap();
        let id = write_instance(&folder, "My Instance");
        fs::write(dir.join("unrelated.txt"), b"keep").unwrap();
        fs::create_dir_all(dir.join("Other Instance")).unwrap();

        let loaded = load_instances_in(dir).into_iter().find(|i| i.id == id).unwrap();
        loaded.delete_from(dir).unwrap();
        assert!(!folder.exists());
        assert!(dir.join("Other Instance").is_dir());
        assert!(dir.join("unrelated.txt").is_file());

        // A forged path pointing at another instance's folder is refused.
        let mut forged = loaded.clone();
        forged.path = dir.join("Other Instance");
        assert!(forged.delete_from(dir).is_err());
        assert!(dir.join("Other Instance").is_dir());
        // An empty path never deletes a folder guessed from the id.
        let mut no_path = loaded.clone();
        no_path.path.clear();
        assert!(no_path.delete_from(dir).is_err());
    }

    #[test]
    fn failed_create_removes_only_its_own_allocated_folder() {
        let t = temp("failed-create");
        let dir = &t.0;
        let mut inst = Instance::new();
        inst.name = "26.3".into();
        inst.path = allocate_instance_dir(dir, &inst.name).unwrap();
        fs::create_dir_all(inst.path.join("minecraft/versions")).unwrap();
        fs::write(inst.path.join("minecraft/versions/26.3.jar"), b"partial download").unwrap();
        write_instance(&dir.join("Existing"), "Existing");
        fs::write(dir.join("unrelated.txt"), b"keep").unwrap();

        // delete() refuses because instance.json was never saved, but remove_allocated_from works.
        assert!(inst.delete_from(dir).is_err());
        inst.remove_allocated_from(dir).unwrap();
        assert!(!inst.path.exists());
        assert!(dir.join("Existing/instance.json").is_file());
        assert!(dir.join("unrelated.txt").is_file());

        // A forged path outside the instances folder is refused.
        let mut forged = inst.clone();
        forged.path = dir.join("Existing");
        assert!(forged.remove_allocated_from(dir).is_err());
        assert!(dir.join("Existing").is_dir());
    }
}
