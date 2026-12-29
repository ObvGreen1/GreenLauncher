//! HTTP with caching, honouring the proxy settings.
//!
//! Small API and icon responses are kept in memory and on disk under the launcher's
//! cache folder, with ETag/Last-Modified revalidation once a TTL expires. Large files
//! (game jars, assets, runtimes) are not cached here: their destination on disk is
//! already the cache.

mod retry;
pub(crate) use retry::*;
mod proxy;
pub(crate) use proxy::*;
mod download;
pub(crate) use download::*;

use crate::cache;
use crate::data::{ProxySettings, ProxyType};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, RwLock};
use std::time::Duration;

const UA: &str = "GreenLauncher/1.0 (me.obvgreen)";
const MAX_TEXT: u64 = 8 * 1024 * 1024;
/// Two files per entry (body + metadata).
const MAX_CACHE_FILES: usize = 400;

pub type Result<T> = std::result::Result<T, String>;

#[derive(Clone)]
struct Entry {
    body: Vec<u8>,
    etag: Option<String>,
    last_modified: Option<String>,
    expires: u64,
}

#[derive(Serialize, Deserialize)]
struct Meta {
    etag: Option<String>,
    last_modified: Option<String>,
    expires: u64,
}

fn cache_map() -> &'static RwLock<HashMap<String, Entry>> {
    static CACHE: OnceLock<RwLock<HashMap<String, Entry>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Serialises disk cache writes and reads so concurrent icon downloads cannot
/// observe a half-written entry.
fn disk_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn slot() -> &'static RwLock<ureq::Agent> {
    static AGENT: OnceLock<RwLock<ureq::Agent>> = OnceLock::new();
    AGENT.get_or_init(|| RwLock::new(builder().build()))
}

/// How long an answer can be reused before asking the server again.
fn ttl(url: &str, icon: bool) -> Duration {
    let minutes = if icon {
        7 * 24 * 60
    } else if url.starts_with("https://api.github.com/") {
        10
    } else if url.contains("version_manifest_v2.json") {
        30
    } else if url.starts_with("https://api.adoptium.net/")
        || url.starts_with("https://meta.fabricmc.net/")
        || url.contains("maven-metadata.xml")
    {
        60
    } else if url.starts_with("https://api.modrinth.com/v2/search") {
        5
    } else if url.contains("/version_files") {
        7 * 24 * 60
    } else if url.starts_with("https://api.modrinth.com/") {
        30
    } else {
        10
    };
    Duration::from_secs(minutes * 60)
}

fn paths(url: &str) -> (PathBuf, PathBuf) {
    let hash = Sha256::digest(url.as_bytes());
    let name: String = hash.iter().take(16).map(|b| format!("{b:02x}")).collect();
    let folder = cache::dir().join("http");
    (folder.join(format!("{name}.body")), folder.join(format!("{name}.meta")))
}

fn stored(url: &str) -> Option<Entry> {
    if let Some(entry) = cache_map().read().unwrap().get(url).cloned() {
        return Some(entry);
    }
    let entry = {
        let _guard = disk_lock().lock().unwrap_or_else(|e| e.into_inner());
        let (body, meta) = paths(url);
        let meta: Meta = serde_json::from_str(&fs::read_to_string(meta).ok()?).ok()?;
        Entry { body: fs::read(body).ok()?, etag: meta.etag, last_modified: meta.last_modified, expires: meta.expires }
    };
    cache_map().write().unwrap().insert(url.to_string(), entry.clone());
    Some(entry)
}

fn remember(url: &str, entry: Entry) {
    let disk_ok = {
        let _guard = disk_lock().lock().unwrap_or_else(|e| e.into_inner());
        let (body, meta) = paths(url);
        let meta_text = serde_json::to_string(&Meta {
            etag: entry.etag.clone(),
            last_modified: entry.last_modified.clone(),
            expires: entry.expires,
        });
        let folder = body.parent().unwrap();
        if meta_text.is_err() || fs::create_dir_all(folder).is_err() {
            false
        } else {
            let ok = fs::write(&body, &entry.body).is_ok() && fs::write(&meta, meta_text.unwrap()).is_ok();
            if ok {
                cache::prune(folder, MAX_CACHE_FILES);
            } else {
                let _ = fs::remove_file(&body);
                let _ = fs::remove_file(&meta);
            }
            ok
        }
    };
    if disk_ok {
        cache_map().write().unwrap().insert(url.to_string(), entry);
    }
}

fn no_store(response: &ureq::Response) -> bool {
    response.header("Cache-Control").is_some_and(|v| {
        v.split(',').any(|d| d.trim().eq_ignore_ascii_case("no-store") || d.trim().eq_ignore_ascii_case("no-cache"))
    })
}

enum Fetch {
    Response(ureq::Response),
    NotModified,
}

fn fetch(url: &str, cached: Option<&Entry>) -> std::result::Result<Fetch, Failure> {
    let agent = slot().read().unwrap().clone();
    let mut request = agent.get(url);
    if let Some(entry) = cached {
        if let Some(etag) = &entry.etag {
            request = request.set("If-None-Match", etag);
        }
        if let Some(date) = &entry.last_modified {
            request = request.set("If-Modified-Since", date);
        }
    }
    match request.call() {
        Ok(response) => Ok(Fetch::Response(response)),
        Err(ureq::Error::Status(304, _)) if cached.is_some() => Ok(Fetch::NotModified),
        Err(other) => Err(Failure::from_ureq(other, url)),
    }
}

fn read_body(response: ureq::Response, limit: u64, url: &str) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    response.into_reader().take(limit + 1).read_to_end(&mut out).map_err(|e| e.to_string())?;
    if out.len() as u64 > limit {
        return Err(format!("{url} is too large"));
    }
    Ok(out)
}

/// Cached GET of a small response, capped at `limit` bytes.
fn cached_bytes(url: &str, limit: u64, fresh: bool, icon: bool) -> Result<Vec<u8>> {
    if !url.starts_with("https://") {
        return Err(format!("Refusing a request that is not HTTPS: {url}"));
    }
    let now = cache::millis();
    let lifetime = ttl(url, icon).as_millis() as u64;
    let entry = if fresh { None } else { stored(url) };
    let not_modified = entry.as_ref().is_some_and(|e| e.expires > now);
    if not_modified {
        let body = entry.unwrap().body;
        if body.len() as u64 > limit {
            return Err(format!("{url} is too large"));
        }
        return Ok(body);
    }
    // The body is read inside the retry, since connections often drop part way.
    let answer = retry(|| match fetch(url, entry.as_ref())? {
        Fetch::NotModified => Ok(None),
        Fetch::Response(response) => {
            let headers = (
                response.header("ETag").map(str::to_string),
                response.header("Last-Modified").map(str::to_string),
                no_store(&response),
            );
            let body = read_body(response, limit, url).map_err(Failure::Transient)?;
            Ok(Some((headers, body)))
        }
    });
    let (headers, body) = match answer {
        Ok(Some(found)) => found,
        Ok(None) => {
            let mut entry = entry.ok_or(format!("Unexpected 'not modified' for {url}"))?;
            entry.expires = now + lifetime;
            remember(url, entry.clone());
            if entry.body.len() as u64 > limit {
                return Err(format!("{url} is too large"));
            }
            return Ok(entry.body);
        }
        // An old answer is better than none when the network is down.
        Err(e) => return entry.map(|old| old.body).filter(|b| b.len() as u64 <= limit).ok_or(e),
    };
    if !headers.2 {
        remember(url, Entry {
            body: body.clone(),
            etag: headers.0,
            last_modified: headers.1,
            expires: now + lifetime,
        });
    }
    Ok(body)
}
pub fn get_string(url: &str) -> Result<String> {
    String::from_utf8(cached_bytes(url, MAX_TEXT, false, false)?).map_err(|e| format!("Bad text from {url}: {e}"))
}

pub fn get_json(url: &str) -> Result<serde_json::Value> {
    serde_json::from_slice(&cached_bytes(url, MAX_TEXT, false, false)?).map_err(|e| format!("Bad JSON from {url}: {e}"))
}

/// Ignores the cache, useful for explicit "check now" actions.
pub fn get_json_fresh(url: &str) -> Result<serde_json::Value> {
    serde_json::from_slice(&cached_bytes(url, MAX_TEXT, true, false)?).map_err(|e| format!("Bad JSON from {url}: {e}"))
}

/// A small binary file such as an icon, refused if larger than `limit`.
pub fn get_bytes(url: &str, limit: u64) -> Result<Vec<u8>> {
    cached_bytes(url, limit, false, true)
}

pub fn post_json(url: &str, body: &serde_json::Value) -> Result<serde_json::Value> {
    let agent = slot().read().unwrap().clone();
    let text = retry(|| {
        let response = agent
            .post(url)
            .set("Content-Type", "application/json")
            .send_string(&body.to_string())
            .map_err(|e| Failure::from_ureq(e, url))?;
        response.into_string().map_err(|e| Failure::Transient(e.to_string()))
    })?;
    serde_json::from_str(&text).map_err(|e| format!("Bad JSON from {url}: {e}"))
}
pub fn post_form(url: &str, fields: &[(&str, &str)]) -> Result<String> {
    let agent = slot().read().unwrap().clone();
    agent.post(url).send_form(fields).map_err(|e| e.to_string())?.into_string().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests;
