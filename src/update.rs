//! Finds newer releases on GitHub and replaces the running executable with one.

use crate::net::{self, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
const LATEST: &str = "https://api.github.com/repos/ObvGreen1/GreenLauncher/releases/latest";
const DOWNLOADS: &str = "https://github.com/ObvGreen1/GreenLauncher/releases/download/";
const ASSET: &str = "GreenLauncher.exe";

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    url: String,
    sha256: String,
}

/// "v1.2.3" as comparable numbers; anything else is not a release version.
fn parse(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.trim().trim_start_matches('v').split('.').map(|p| p.parse().ok());
    let out = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(out)
}

/// The release described by GitHub's answer, if it is newer than `current`.
fn newer(json: &Value, current: &str) -> Result<Option<Release>> {
    let tag = json["tag_name"].as_str().ok_or("The release has no version")?;
    let (Some(found), Some(mine)) = (parse(tag), parse(current)) else {
        return Err(format!("Unrecognised release version: {tag}"));
    };
    if found <= mine {
        return Ok(None);
    }
    let asset = json["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|a| a["name"] == ASSET))
        .ok_or("The newest release has no launcher download yet")?;
    let url = asset["browser_download_url"].as_str().filter(|u| u.starts_with(DOWNLOADS)).ok_or("Unexpected download address")?;
    let sha256 = asset["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).ok_or("The download has no checksum")?;
    Ok(Some(Release { version: tag.trim_start_matches('v').into(), url: url.into(), sha256: sha256.into() }))
}

pub fn check(manual: bool) -> Result<Option<Release>> {
    let json = if manual { net::get_json_fresh(LATEST)? } else { net::get_json(LATEST)? };
    newer(&json, CURRENT)
}

fn suffixed(exe: &Path, suffix: &str) -> PathBuf {
    let mut name = exe.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

fn sha256(path: &Path) -> std::io::Result<String> {
    let mut file = fs::File::open(path)?;
    let (mut hash, mut buf) = (Sha256::new(), vec![0u8; 64 * 1024]);
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            return Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect());
        }
        hash.update(&buf[..n]);
    }
}

/// Windows allows renaming a running program, so the old one steps aside for the new one.
fn swap(exe: &Path, new: &Path) -> Result<()> {
    let old = suffixed(exe, ".old");
    let _ = fs::remove_file(&old);
    fs::rename(exe, &old).map_err(|e| format!("Cannot replace {}: {e}", exe.display()))?;
    if let Err(e) = fs::rename(new, exe) {
        let _ = fs::rename(&old, exe);
        return Err(format!("Could not put the new version in place: {e}"));
    }
    Ok(())
}

/// Downloads `release`, verifies it and puts it where `exe` is. Nothing changes on failure.
pub fn install(release: &Release, exe: &Path, progress: &dyn Fn(f32)) -> Result<()> {
    let staged = suffixed(exe, ".update");
    let result = (|| {
        net::download(&release.url, &staged, progress)?;
        let hash = sha256(&staged).map_err(|e| e.to_string())?;
        if !hash.eq_ignore_ascii_case(&release.sha256) {
            return Err("The download does not match its checksum".to_string());
        }
        swap(exe, &staged)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&staged);
    }
    result
}

/// Removes what a previous update left behind, waiting for the old program to exit.
pub fn clean_up() {
    let Ok(exe) = std::env::current_exe() else { return };
    let old = suffixed(&exe, ".old");
    std::thread::spawn(move || {
        for _ in 0..20 {
            if !old.exists() || fs::remove_file(&old).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn release(tag: &str, url: &str) -> Value {
        json!({"tag_name": tag, "assets": [{"name": ASSET, "browser_download_url": url, "digest": "sha256:ab"}]})
    }

    #[test]
    fn offers_only_newer_versions_from_this_repository() {
        let url = format!("{DOWNLOADS}v1.10.0/{ASSET}");
        assert_eq!(newer(&release("v1.10.0", &url), "1.9.3").unwrap().unwrap().version, "1.10.0");
        assert!(newer(&release("v1.2.0", &url), "1.2.0").unwrap().is_none());
        assert!(newer(&release("v1.1.0", &url), "1.2.0").unwrap().is_none());
        assert!(newer(&release("v2.0.0", "https://example.com/x.exe"), "1.0.0").is_err());
        assert!(newer(&release("nightly", &url), "1.0.0").is_err());
    }

    #[test]
    fn swaps_in_the_new_file_and_keeps_the_old_on_failure() {
        let dir = std::env::temp_dir().join(format!("greenlauncher-update-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        let exe = dir.join(ASSET);
        fs::write(&exe, "old").unwrap();
        assert!(swap(&exe, &dir.join("missing")).is_err());
        assert_eq!(fs::read_to_string(&exe).unwrap(), "old");

        fs::write(dir.join("new"), "new").unwrap();
        swap(&exe, &dir.join("new")).unwrap();
        assert_eq!(fs::read_to_string(&exe).unwrap(), "new");
        assert_eq!(fs::read_to_string(suffixed(&exe, ".old")).unwrap(), "old");
        fs::remove_dir_all(dir).unwrap();
    }
}
