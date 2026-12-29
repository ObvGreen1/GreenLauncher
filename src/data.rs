//! Launcher folders, settings, accounts and instances. JSON layout matches the Java launcher.

mod settings;
pub(crate) use settings::*;
mod accounts;
pub(crate) use accounts::*;
mod naming;
pub(crate) use naming::*;
mod loading;
pub(crate) use loading::*;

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
    /// Shared by every instance, so game files are only downloaded once.
    pub fn assets_dir(&self) -> PathBuf {
        launcher_dir().join("game-assets")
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

#[cfg(test)]
mod tests;
