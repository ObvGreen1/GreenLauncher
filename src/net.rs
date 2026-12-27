//! HTTP with caching, honouring the proxy settings.
//!
//! Small API and icon responses are kept in memory and on disk under the launcher's
//! cache folder, with ETag/Last-Modified revalidation once a TTL expires. Large files
//! (game jars, assets, runtimes) are not cached here: their destination on disk is
//! already the cache.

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

fn builder() -> ureq::AgentBuilder {
    ureq::AgentBuilder::new()
        .user_agent(UA)
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(60))
}

/// Proxy value used to detect when cached answers must be thrown away.
fn proxy_key(p: &ProxySettings) -> String {
    format!("{:?}|{}|{}|{}|{}", p.kind, p.address, p.port, p.username, p.password)
}

/// Rebuilds the client; call whenever proxy settings change.
pub fn configure(p: &ProxySettings) {
    static LAST: OnceLock<RwLock<Option<String>>> = OnceLock::new();
    let last = LAST.get_or_init(|| RwLock::new(None));
    let key = proxy_key(p);
    let previous = last.read().unwrap().clone();
    if previous.as_deref() == Some(key.as_str()) {
        return;
    }
    let url = match p.kind {
        ProxyType::None => None,
        ProxyType::System => system_proxy(),
        ProxyType::Http | ProxyType::Socks5 => {
            let scheme = if p.kind == ProxyType::Http { "http" } else { "socks5" };
            let auth = if p.username.is_empty() { String::new() } else { format!("{}:{}@", p.username, p.password) };
            (!p.address.is_empty()).then(|| format!("{scheme}://{auth}{}:{}", p.address, p.port))
        }
    };
    let mut b = builder();
    if let Some(proxy) = url.and_then(|u| ureq::Proxy::new(u).ok()) {
        b = b.proxy(proxy);
    }
    *slot().write().unwrap() = b.build();
    *last.write().unwrap() = Some(key);
    // Keep the on-disk cache across launches; only drop it when the proxy changes.
    if previous.is_some() {
        clear_cache();
    }
}

/// Drops cached responses (e.g. after the data folder or proxy changes).
pub fn clear_cache() {
    cache_map().write().unwrap().clear();
    cache::clear_http();
}

#[cfg(windows)]
fn system_proxy() -> Option<String> {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings")
        .ok()?;
    if key.get_value::<u32, _>("ProxyEnable").ok()? == 0 {
        return None;
    }
    parse_proxy_server(&key.get_value::<String, _>("ProxyServer").ok()?)
}

#[cfg(not(windows))]
fn system_proxy() -> Option<String> {
    std::env::var("HTTPS_PROXY").ok()
}

/// "host:port" or "http=h:p;https=h:p;socks=h:p".
fn parse_proxy_server(value: &str) -> Option<String> {
    if !value.contains('=') {
        return (!value.is_empty()).then(|| if value.contains("://") { value.into() } else { format!("http://{value}") });
    }
    let find = |name: &str| value.split(';').find_map(|p| p.trim().strip_prefix(name));
    if let Some(h) = find("https=").or_else(|| find("http=")) {
        return Some(format!("http://{h}"));
    }
    find("socks=").map(|h| format!("socks5://{h}"))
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

fn fetch(url: &str, cached: Option<&Entry>) -> Result<Fetch> {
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
        Err(ureq::Error::Status(code, _)) => Err(format!("HTTP {code} for {url}")),
        Err(other) => Err(other.to_string()),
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
    let response = match fetch(url, entry.as_ref())? {
        Fetch::NotModified => {
            let mut entry = entry.unwrap();
            entry.expires = now + lifetime;
            remember(url, entry.clone());
            if entry.body.len() as u64 > limit {
                return Err(format!("{url} is too large"));
            }
            return Ok(entry.body);
        }
        Fetch::Response(response) => response,
    };
    let headers = (
        response.header("ETag").map(str::to_string),
        response.header("Last-Modified").map(str::to_string),
        no_store(&response),
    );
    let body = read_body(response, limit, url)?;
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

fn get(url: &str) -> Result<ureq::Response> {
    let agent = slot().read().unwrap().clone();
    agent.get(url).call().map_err(|e| match e {
        ureq::Error::Status(code, _) => format!("HTTP {code} for {url}"),
        other => other.to_string(),
    })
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
    let response = agent.post(url).set("Content-Type", "application/json").send_string(&body.to_string()).map_err(|e| e.to_string())?;
    let text = response.into_string().map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| format!("Bad JSON from {url}: {e}"))
}

pub fn post_form(url: &str, fields: &[(&str, &str)]) -> Result<String> {
    let agent = slot().read().unwrap().clone();
    agent.post(url).send_form(fields).map_err(|e| e.to_string())?.into_string().map_err(|e| e.to_string())
}

/// Downloads to a unique temporary file, then renames, so a partial file is never left in place.
pub fn download(url: &str, target: &Path, progress: &dyn Fn(f32)) -> Result<()> {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let parent = target.parent().ok_or("Download target has no parent")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let response = get(url)?;
    let total: u64 = response.header("Content-Length").and_then(|v| v.parse().ok()).unwrap_or(0);
    let tmp = target.with_extension(format!("part{}", COUNTER.fetch_add(1, Ordering::Relaxed)));
    let copy = || -> std::io::Result<()> {
        let mut reader = response.into_reader();
        let mut file = fs::File::create(&tmp)?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut done = 0u64;
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n])?;
            done += n as u64;
            if total > 0 {
                progress(done as f32 / total as f32);
            }
        }
        if total > 0 && done < total {
            return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "download was cut short"));
        }
        drop(file);
        fs::rename(&tmp, target)
    };
    copy().map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("{url}: {e}")
    })
}

#[cfg(test)]
mod tests {
    use super::{cache_map, parse_proxy_server, paths, remember, stored, ttl, Entry};
    use crate::cache;
    use std::time::Duration;

    #[test]
    fn remembers_and_reads_entries_from_disk() {
        let url = "https://example.invalid/cache-roundtrip";
        let entry = Entry {
            body: b"hello".to_vec(),
            etag: Some("\"abc\"".into()),
            last_modified: None,
            expires: cache::millis() + 60_000,
        };
        remember(url, entry);
        cache_map().write().unwrap().remove(url);
        let found = stored(url).unwrap();
        assert_eq!(found.body, b"hello");
        assert_eq!(found.etag.as_deref(), Some("\"abc\""));
    }

    #[test]
    fn cache_ttls_and_paths() {
        assert_eq!(ttl("https://api.github.com/repos/a/b/releases/latest", false), Duration::from_secs(600));
        assert_eq!(ttl("https://api.modrinth.com/v2/version_files", false), Duration::from_secs(7 * 24 * 3600));
        assert_eq!(ttl("https://api.modrinth.com/v2/search?query=a", false), Duration::from_secs(300));
        assert_eq!(ttl("https://example.com/icon.png", true), Duration::from_secs(7 * 24 * 3600));
        let (a, b) = paths("https://example.com/one");
        let (c, d) = paths("https://example.com/two");
        assert_ne!(a, c);
        assert_ne!(b, d);
        assert_eq!(a.extension().unwrap(), "body");
        assert_eq!(b.extension().unwrap(), "meta");
    }

    #[test]
    fn parses_windows_proxy_values() {
        assert_eq!(parse_proxy_server("127.0.0.1:8080").as_deref(), Some("http://127.0.0.1:8080"));
        assert_eq!(parse_proxy_server("socks=127.0.0.1:1080").as_deref(), Some("socks5://127.0.0.1:1080"));
        assert_eq!(parse_proxy_server("").as_deref(), None);
    }
}
