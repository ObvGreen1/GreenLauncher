//! Mojang metadata, game downloads, Java runtimes and mod loaders.

mod libraries;
pub(crate) use libraries::*;
mod assets;
mod shared;
pub(crate) use assets::*;
mod java;
pub(crate) use java::*;
mod loaders;
pub(crate) use loaders::*;

pub use crate::forge::install_forge;
use crate::data::{self, Instance, Settings};
use crate::net::{self, Expected, Result};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, RwLock};
use std::time::UNIX_EPOCH;

const MANIFEST: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";

/// Progress callback, 0.0..=1.0.
pub type Progress<'a> = &'a (dyn Fn(f32) + Sync);

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

/// Stops a console window flashing up for child processes on Windows.
pub fn hide_window(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

#[derive(Clone, Debug)]
pub struct VersionEntry {
    pub id: String,
    pub kind: String,
    pub url: String,
}

pub fn manifest() -> Result<Vec<VersionEntry>> {
    static CACHE: OnceLock<Vec<VersionEntry>> = OnceLock::new();
    if let Some(v) = CACHE.get() {
        return Ok(v.clone());
    }
    let root = net::get_json(MANIFEST)?;
    let text = |v: &Value, k: &str| v[k].as_str().unwrap_or_default().to_string();
    let list: Vec<VersionEntry> = root["versions"]
        .as_array()
        .ok_or("Version manifest has no versions")?
        .iter()
        .map(|v| VersionEntry { id: text(v, "id"), kind: text(v, "type"), url: text(v, "url") })
        .collect();
    Ok(CACHE.get_or_init(|| list).clone())
}

pub(crate) fn version_json_path(inst: &Instance, id: &str) -> PathBuf {
    inst.versions_dir().join(id).join(format!("{id}.json"))
}

fn parse_file(path: &Path) -> Result<Value> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

#[derive(Clone)]
struct CachedVersion {
    stamp: (u64, u64),
    json: Value,
}

fn version_cache() -> &'static RwLock<HashMap<PathBuf, CachedVersion>> {
    static CACHE: OnceLock<RwLock<HashMap<PathBuf, CachedVersion>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn file_stamp(path: &Path) -> Option<(u64, u64)> {
    let m = fs::metadata(path).ok()?;
    Some((m.len(), m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64))
}

/// Writes through a temporary file, so a crash cannot leave half a file behind.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    fs::create_dir_all(path.parent().ok_or("File has no folder")?).map_err(err)?;
    // Shared files are often already right, and may be open in a running game.
    if fs::read(path).is_ok_and(|old| old == bytes) {
        return Ok(());
    }
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let tmp = path.with_extension(format!("tmp{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed)));
    fs::write(&tmp, bytes).and_then(|()| fs::rename(&tmp, path)).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })
}

/// Size and hash as Mojang's metadata lists them.
pub(crate) fn expected(info: &Value) -> Expected<'_> {
    Expected { size: info["size"].as_u64().filter(|s| *s > 0), sha1: info["sha1"].as_str().filter(|s| s.len() == 40), sha256: None }
}

/// Downloads `url` unless a file of the expected size is already there.
pub(crate) fn ensure_file(url: &str, target: &Path, expected: Expected, progress: &dyn Fn(f32)) -> Result<()> {
    if expected.present(target) {
        return Ok(());
    }
    net::download_checked(url, target, expected, progress)
}

/// Reads a version json from the instance, fetching it from Mojang if it is missing.
/// Parsed files are kept in memory until their size or modification time changes.
pub fn load_version(inst: &Instance, id: &str) -> Result<Value> {
    let path = version_json_path(inst, id);
    if let Some(stamp) = file_stamp(&path) {
        if let Some(cached) = version_cache().read().unwrap().get(&path).filter(|c| c.stamp == stamp) {
            return Ok(cached.json.clone());
        }
    }
    // A damaged file is fetched again if Mojang publishes it.
    let readable = if path.exists() { parse_file(&path) } else { Err(format!("Unknown Minecraft version: {id}")) };
    let json = match readable {
        Ok(json) => json,
        Err(problem) => {
            let Some(entry) = manifest()?.into_iter().find(|e| e.id == id) else { return Err(problem) };
            let body = net::get_string(&entry.url)?;
            let json = serde_json::from_str(&body).map_err(err)?;
            write_atomic(&path, body.as_bytes())?;
            json
        }
    };    if let Some(stamp) = file_stamp(&path) {
        version_cache().write().unwrap().insert(path, CachedVersion { stamp, json: json.clone() });
    }
    Ok(json)
}

/// The inheritsFrom chain, vanilla root first.
pub fn chain(inst: &Instance, version: &Value) -> Result<Vec<Value>> {
    let mut out = vec![version.clone()];
    while let Some(parent) = out[0]["inheritsFrom"].as_str().map(str::to_string) {
        if out.len() > 8 {
            return Err("Version inheritance loop".into());
        }
        out.insert(0, load_version(inst, &parent)?);
    }
    Ok(out)
}

pub fn ensure_vanilla(inst: &Instance, progress: Progress) -> Result<()> {
    let json = load_version(inst, &inst.mc_version)?;
    let jar = inst.versions_dir().join(&inst.mc_version).join(format!("{}.jar", inst.mc_version));
    let client = &json["downloads"]["client"];
    if let Some(url) = client["url"].as_str() {
        ensure_file(url, &jar, expected(client), progress)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
