//! HTTP, honouring the proxy settings.

use crate::data::{ProxySettings, ProxyType};
use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{OnceLock, RwLock};
use std::time::Duration;

const UA: &str = "GreenLauncher/1.0 (me.obvgreen)";

pub type Result<T> = std::result::Result<T, String>;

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

/// Rebuilds the client; call whenever proxy settings change.
pub fn configure(p: &ProxySettings) {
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

fn get(url: &str) -> Result<ureq::Response> {
    let agent = slot().read().unwrap().clone();
    agent.get(url).call().map_err(|e| match e {
        ureq::Error::Status(code, _) => format!("HTTP {code} for {url}"),
        other => other.to_string(),
    })
}

pub fn get_string(url: &str) -> Result<String> {
    let mut out = String::new();
    get(url)?.into_reader().read_to_string(&mut out).map_err(|e| e.to_string())?;
    Ok(out)
}

pub fn get_json(url: &str) -> Result<serde_json::Value> {
    serde_json::from_str(&get_string(url)?).map_err(|e| format!("Bad JSON from {url}: {e}"))
}

/// A small binary file such as an icon, refused if larger than `limit`.
pub fn get_bytes(url: &str, limit: u64) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    get(url)?.into_reader().take(limit + 1).read_to_end(&mut out).map_err(|e| e.to_string())?;
    if out.len() as u64 > limit {
        return Err(format!("{url} is too large"));
    }
    Ok(out)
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
    use super::parse_proxy_server;

    #[test]
    fn parses_windows_proxy_values() {
        assert_eq!(parse_proxy_server("127.0.0.1:8080").as_deref(), Some("http://127.0.0.1:8080"));
        assert_eq!(parse_proxy_server("socks=127.0.0.1:1080").as_deref(), Some("socks5://127.0.0.1:1080"));
        assert_eq!(parse_proxy_server("").as_deref(), None);
    }
}
