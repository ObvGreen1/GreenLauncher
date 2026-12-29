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
