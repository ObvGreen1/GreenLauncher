//! Launcher folders, settings, accounts and instances. JSON layout matches the Java launcher.

use md5::{Digest, Md5};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub fn launcher_dir() -> PathBuf {
    // GREENLAUNCHER_DIR lets tests and portable setups use another data folder.
    if let Some(dir) = std::env::var_os("GREENLAUNCHER_DIR") {
        return PathBuf::from(dir);
    }
    let base = std::env::var_os("APPDATA")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("GreenLauncher")
}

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

#[derive(Serialize, Deserialize, Clone, Debug)]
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

#[derive(Serialize, Deserialize, Clone, Debug)]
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
}

impl Instance {
    pub fn new() -> Self {
        Self { id: uuid::Uuid::new_v4().to_string(), name: "New Instance".into(), ..Default::default() }
    }
    pub fn dir(&self) -> PathBuf {
        instances_dir().join(&self.id)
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
        self.minecraft_dir().join("saves")
    }

    pub fn save(&self) -> io::Result<()> {
        write_json(&self.dir().join("instance.json"), self)
    }

    pub fn delete(&self) -> io::Result<()> {
        // An empty id would point at the whole instances folder.
        if self.id.is_empty() || self.id.contains(['/', '\\']) || self.id.contains("..") {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid instance id"));
        }
        match fs::remove_dir_all(self.dir()) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

pub fn load_instances() -> Vec<Instance> {
    let Ok(entries) = fs::read_dir(instances_dir()) else { return Vec::new() };
    let mut out: Vec<Instance> = entries
        .flatten()
        .filter_map(|e| read_json::<Instance>(&e.path().join("instance.json")))
        .filter(|i| !i.id.is_empty())
        .collect();
    out.sort_by_key(|i| i.name.to_lowercase());
    out
}

pub fn format_time(seconds: u64) -> String {
    format!("{}h {:02}m {:02}s", seconds / 3600, seconds % 3600 / 60, seconds % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
