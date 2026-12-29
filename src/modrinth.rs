//! Modrinth v2 browsing and installing, plus the list of files already in an instance.

mod api;
pub(crate) use api::*;
mod local;
pub(crate) use local::*;
mod markdown;
pub(crate) use markdown::*;

use crate::cache;
use crate::data::Instance;
use crate::net::{self, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};
use std::time::UNIX_EPOCH;

const API: &str = "https://api.modrinth.com/v2";
pub const PAGE_SIZE: usize = 25;
const DISABLED: &str = ".disabled";
const MAX_CACHE_ENTRIES: usize = 4000;
const CONTENT_TTL: u64 = 7 * 24 * 60 * 60 * 1000;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Mod,
    ResourcePack,
    Shader,
}

impl Kind {
    pub fn project_type(self) -> &'static str {
        match self {
            Kind::Mod => "mod",
            Kind::ResourcePack => "resourcepack",
            Kind::Shader => "shader",
        }
    }
    pub fn dir_name(self) -> &'static str {
        match self {
            Kind::Mod => "mods",
            Kind::ResourcePack => "resourcepacks",
            Kind::Shader => "shaderpacks",
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            Kind::Mod => "Mods",
            Kind::ResourcePack => "Resource packs",
            Kind::Shader => "Shader packs",
        }
    }
    pub fn dir(self, inst: &Instance) -> PathBuf {
        inst.folder(self.dir_name())
    }
}

/// What a project must be compatible with.
#[derive(Clone, Debug)]
pub struct Target {
    pub mc_version: String,
    /// Only set for mods; packs do not depend on the mod loader.
    pub loader: Option<&'static str>,
}

impl Target {
    pub fn new(inst: &Instance, kind: Kind) -> Self {
        Self {
            mc_version: inst.mc_version.clone(),
            loader: inst.loader.modrinth().filter(|_| kind == Kind::Mod),
        }
    }
}

pub const SORTS: [(&str, &str); 5] = [
    ("Relevance", "relevance"),
    ("Downloads", "downloads"),
    ("Followers", "follows"),
    ("Newest", "newest"),
    ("Recently updated", "updated"),
];

#[derive(Clone, Debug, Default)]
pub struct Hit {
    pub project_id: String,
    pub title: String,
    pub description: String,
    pub author: String,
    pub downloads: u64,
    pub icon_url: String,
}

#[derive(Clone, Debug, Default)]
pub struct Version {
    pub id: String,
    pub project_id: String,
    pub number: String,
    pub channel: String,
    pub date: String,
    pub file_name: String,
    pub url: String,
    pub sha1: String,
    /// Project ids this version cannot run without.
    pub requires: Vec<String>,
}

fn sha1_of(path: &Path) -> std::io::Result<String> {
    let mut file = fs::File::open(path)?;
    let (mut hash, mut buf) = (Sha1::new(), vec![0u8; 64 * 1024]);
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            return Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect());
        }
        hash.update(&buf[..n]);
    }
}

/// Downloads `version` into `dir`. `replaces` is removed only after the new file has arrived.
pub fn install(dir: &Path, version: &Version, replaces: Option<&Path>) -> Result<PathBuf> {
    if !version.url.starts_with("https://") {
        return Err("Refusing a download that is not HTTPS".into());
    }
    let disabled = replaces.is_some_and(|p| !is_enabled(p));
    let name = if disabled { format!("{}{DISABLED}", version.file_name) } else { version.file_name.clone() };
    let target = dir.join(name);
    let staging = dir.join(format!("{}.download", version.file_name));
    net::download(&version.url, &staging, &|_| {})?;
    let ok = version.sha1.is_empty() || sha1_of(&staging).is_ok_and(|h| h.eq_ignore_ascii_case(&version.sha1));
    if !ok {
        let _ = fs::remove_file(&staging);
        return Err(format!("{} arrived damaged; nothing was changed", version.file_name));
    }
    fs::rename(&staging, &target).map_err(|e| e.to_string())?;
    if let Some(old) = replaces.filter(|old| *old != target && old.exists()) {
        fs::remove_file(old).map_err(|e| format!("Could not remove {}: {e}", old.display()))?;
    }
    Ok(target)
}

#[cfg(test)]
mod tests;
