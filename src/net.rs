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
    let builder = ureq::AgentBuilder::new()
        .user_agent(UA)
        // One per download thread; the default of 1 means a new TLS handshake for most files.
        .max_idle_connections_per_host(16)
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(60));
    // Windows' own TLS, as browsers use: it trusts the certificates that antivirus and
    // filtering software install, and tolerates servers that hang up without a TLS goodbye.
    // Every download is length and hash checked, so a cut connection is still noticed.
    #[cfg(windows)]
    if let Ok(tls) = native_tls::TlsConnector::new() {
        return builder.tls_connector(std::sync::Arc::new(tls));
    }
    builder
}

const ATTEMPTS: u32 = 5;

/// Whether asking again could help.
enum Failure {
    Permanent(String),
    Transient(String),
}

impl Failure {
    fn from_ureq(error: ureq::Error, url: &str) -> Self {
        match error {
            ureq::Error::Status(code, _) => {
                let message = format!("HTTP {code} for {url}");
                if code == 408 || code == 429 || code >= 500 {
                    Failure::Transient(message)
                } else {
                    Failure::Permanent(message)
                }
            }
            other => Failure::Transient(other.to_string()),
        }
    }
}

/// Runs `work` again after a short pause while the failure looks temporary.
fn retry<T>(mut work: impl FnMut() -> std::result::Result<T, Failure>) -> Result<T> {
    let mut pause = Duration::from_millis(400);
    let mut attempt = 1;
    loop {
        match work() {
            Ok(value) => return Ok(value),
            Err(Failure::Permanent(e)) => return Err(e),
            Err(Failure::Transient(e)) if attempt == ATTEMPTS => return Err(format!("{e} (tried {ATTEMPTS} times)")),
            Err(Failure::Transient(_)) => {
                std::thread::sleep(pause);
                pause *= 2;
                attempt += 1;
            }
        }
    }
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

/// What a downloaded file must look like. Unknown properties are not checked.
#[derive(Default, Clone, Copy)]
pub struct Expected<'a> {
    pub size: Option<u64>,
    pub sha1: Option<&'a str>,
    pub sha256: Option<&'a str>,
}

impl Expected<'_> {
    /// Cheap check of a file already on disk: present, and the right size if that is known.
    pub fn present(&self, path: &Path) -> bool {
        fs::metadata(path).is_ok_and(|m| m.is_file() && self.size.is_none_or(|size| m.len() == size))
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// One attempt at fetching `url` into `tmp`.
fn download_once(url: &str, tmp: &Path, expected: &Expected, progress: &dyn Fn(f32)) -> std::result::Result<(), Failure> {
    let agent = slot().read().unwrap().clone();
    let response = agent.get(url).call().map_err(|e| Failure::from_ureq(e, url))?;
    let total: u64 = response.header("Content-Length").and_then(|v| v.parse().ok()).unwrap_or(0);
    let network = |e: std::io::Error| Failure::Transient(format!("{url}: {e}"));
    let disk = |e: std::io::Error| Failure::Permanent(format!("{}: {e}", tmp.display()));
    let mut reader = response.into_reader();
    let mut file = fs::File::create(tmp).map_err(disk)?;
    let (mut sha1, mut sha256) = (sha1::Sha1::new(), Sha256::new());
    let mut buf = vec![0u8; 64 * 1024];
    let mut done = 0u64;
    loop {
        let n = reader.read(&mut buf).map_err(network)?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(disk)?;
        if expected.sha1.is_some() {
            sha1.update(&buf[..n]);
        }
        if expected.sha256.is_some() {
            sha256.update(&buf[..n]);
        }
        done += n as u64;
        if total > 0 {
            progress(done as f32 / total as f32);
        }
    }
    let damaged = |what: &str| Err(Failure::Transient(format!("{url}: {what}")));
    if (total > 0 && done < total) || expected.size.is_some_and(|size| size != done) {
        return damaged("the download was cut short");
    }
    if expected.sha1.is_some_and(|want| !hex(&sha1.finalize()).eq_ignore_ascii_case(want))
        || expected.sha256.is_some_and(|want| !hex(&sha256.finalize()).eq_ignore_ascii_case(want))
    {
        return damaged("the download arrived damaged");
    }
    Ok(())
}

/// Downloads with retries to a temporary file, then renames, so a partial or damaged
/// file is never left in place.
pub fn download_checked(url: &str, target: &Path, expected: Expected, progress: &dyn Fn(f32)) -> Result<()> {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let parent = target.parent().ok_or("Download target has no parent")?;
    fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let tmp = target.with_extension(format!("part{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed)));
    let result = retry(|| download_once(url, &tmp, &expected, progress)).and_then(|()| {
        fs::rename(&tmp, target).or_else(|e| {
            // Another download of the same file may have finished first and be in use.
            if expected.size.is_some() && expected.present(target) {
                Ok(())
            } else {
                Err(format!("Cannot write {}: {e}", target.display()))
            }
        })
    });
    let _ = fs::remove_file(&tmp);
    result
}

pub fn download(url: &str, target: &Path, progress: &dyn Fn(f32)) -> Result<()> {
    download_checked(url, target, Expected::default(), progress)
}
#[cfg(test)]
mod tests {
    use super::{cache_map, download_checked, parse_proxy_server, paths, remember, stored, ttl, Entry, Expected};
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

    /// A local server that hangs up part way through its first `broken` answers.
    fn flaky_server(broken: usize) -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for (i, stream) in listener.incoming().flatten().enumerate() {
                let mut stream = stream;
                let _ = stream.read(&mut [0u8; 2048]);
                let body: &[u8] = if i < broken { b"hel" } else { b"hello" };
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\n");
                let _ = stream.write_all(body);
            }
        });
        url
    }

    #[test]
    fn retries_dropped_downloads_and_rejects_damaged_files() {
        let dir = std::env::temp_dir().join(format!("greenlauncher-net-{}", uuid::Uuid::new_v4().simple()));
        let target = dir.join("file");
        let good = Expected { size: Some(5), sha1: Some("aaf4c61ddcc5e8a2dabede0f3b482cd9aea9434d"), sha256: None };
        download_checked(&flaky_server(2), &target, good, &|_| {}).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"hello");

        std::fs::remove_file(&target).unwrap();
        let wrong = Expected { sha1: Some("0000000000000000000000000000000000000000"), ..good };
        assert!(download_checked(&flaky_server(0), &target, wrong, &|_| {}).unwrap_err().contains("damaged"));
        assert!(std::fs::read_dir(&dir).unwrap().next().is_none(), "nothing may be left behind");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn parses_windows_proxy_values() {
        assert_eq!(parse_proxy_server("127.0.0.1:8080").as_deref(), Some("http://127.0.0.1:8080"));
        assert_eq!(parse_proxy_server("socks=127.0.0.1:1080").as_deref(), Some("socks5://127.0.0.1:1080"));
        assert_eq!(parse_proxy_server("").as_deref(), None);
    }
}
