use super::*;

/// Proxy value used to detect when cached answers must be thrown away.
pub(crate) fn proxy_key(p: &ProxySettings) -> String {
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
pub(crate) fn system_proxy() -> Option<String> {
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
pub(crate) fn system_proxy() -> Option<String> {
    std::env::var("HTTPS_PROXY").ok()
}

/// "host:port" or "http=h:p;https=h:p;socks=h:p".
pub(crate) fn parse_proxy_server(value: &str) -> Option<String> {
    if !value.contains('=') {
        return (!value.is_empty()).then(|| if value.contains("://") { value.into() } else { format!("http://{value}") });
    }
    let find = |name: &str| value.split(';').find_map(|p| p.trim().strip_prefix(name));
    if let Some(h) = find("https=").or_else(|| find("http=")) {
        return Some(format!("http://{h}"));
    }
    find("socks=").map(|h| format!("socks5://{h}"))
}
