//! Disk-backed caches. Everything in here is disposable: it can be rebuilt from
//! the launcher's data folder or from the network, so deleting it is always safe.

use crate::data;
use serde::{de::DeserializeOwned, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn millis() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

pub fn dir() -> PathBuf {
    // Tests must never read or write the real launcher folder.
    if cfg!(test) {
        return std::env::temp_dir().join(format!("greenlauncher-test-cache-{}", std::process::id()));
    }
    data::launcher_dir().join("cache")
}

pub fn read<T: DeserializeOwned + Default>(name: &str) -> T {
    fs::read_to_string(dir().join(name))
        .ok()
        .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_default()
}

pub fn write<T: Serialize>(name: &str, value: &T) {
    let folder = dir();
    let path = folder.join(name);
    if fs::create_dir_all(&folder).is_err() {
        return;
    }
    let Ok(text) = serde_json::to_string(value) else { return };
    let tmp = folder.join(format!("{name}.tmp"));
    if fs::write(&tmp, text).is_ok() {
        let _ = fs::rename(tmp, path);
    }
}

/// Removes cached HTTP responses; called when the proxy or data folder changes.
pub fn clear_http() {
    let _ = fs::remove_dir_all(dir().join("http"));
}

/// Keeps at most `max` files in `folder`, dropping the oldest by modification time.
pub fn prune(folder: &Path, max: usize) {
    let Ok(entries) = fs::read_dir(folder) else { return };
    let mut files: Vec<_> = entries
        .flatten()
        .filter(|e| e.path().is_file())
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    if files.len() <= max {
        return;
    }
    files.sort_unstable_by_key(|(time, _)| *time);
    for (_, path) in files.drain(..files.len() - max) {
        let _ = fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_and_writes_json() {
        let value = json!({"a": 1});
        write("cache-test.json", &value);
        assert_eq!(read::<serde_json::Value>("cache-test.json"), value);
        let _ = fs::remove_file(dir().join("cache-test.json"));
    }
}
