use super::*;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("greenlauncher-content-{name}-{}", uuid::Uuid::new_v4().simple()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn scans_and_toggles_files() {
    let dir = temp("toggle");
    fs::write(dir.join("Sodium.jar"), b"x").unwrap();
    fs::write(dir.join("old.zip.disabled"), b"x").unwrap();
    fs::write(dir.join("notes.txt"), b"x").unwrap();
    let list = scan(&dir);
    assert_eq!(list.iter().map(|l| (l.title.as_str(), l.enabled)).collect::<Vec<_>>(), [("old", false), ("Sodium", true)]);

    let off = set_enabled(&dir.join("Sodium.jar"), false).unwrap();
    assert!(off.ends_with("Sodium.jar.disabled") && off.exists());
    assert_eq!(set_enabled(&off, true).unwrap(), dir.join("Sodium.jar"));
    // Never overwrites a file that is already there.
    fs::write(dir.join("old.zip"), b"y").unwrap();
    assert!(set_enabled(&dir.join("old.zip.disabled"), true).is_err());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "talks to the real Modrinth API"]
fn live_browse_install_identify() {
    let target = Target { mc_version: "1.21.1".into(), loader: Some("fabric") };
    let (hits, total) = search(&target, Kind::Mod, "", "relevance", 0).unwrap();
    assert_eq!(hits.len(), PAGE_SIZE);
    assert!(total > PAGE_SIZE);
    let (next, _) = search(&target, Kind::Mod, "", "relevance", PAGE_SIZE).unwrap();
    assert_ne!(next[0].project_id, hits[0].project_id);

    let info = project("appleskin").unwrap();
    assert!(!info.body.is_empty() && !info.icon_url.is_empty());
    let list = versions(&target, &info.id).unwrap();
    let dir = temp("live");
    let oldest = list.last().unwrap();
    let file = install(&dir, oldest, None).unwrap();
    let off = set_enabled(&file, false).unwrap();

    let mut items = scan(&dir);
    identify(&mut items).unwrap();
    assert_eq!((items[0].title.as_str(), items[0].provider(), items[0].enabled), (info.title.as_str(), "Modrinth", false));
    assert_eq!(items[0].version, oldest.number);
    assert_eq!(items[0].path, off);

    assert!(update(&target, &items[0]).unwrap());
    let after = scan(&dir);
    assert_eq!(after.len(), 1);
    assert!(!after[0].enabled, "an update must not switch a disabled file back on");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn identify_uses_cached_metadata_without_network() {
    let dir = temp("cache");
    let file = dir.join("Sodium.jar");
    fs::write(&file, b"fake mod").unwrap();
    let hash = sha1_of(&file).unwrap();
    let mut items = scan(&dir);
    assert!(items[0].project_id.is_empty());

    let (_, modified_ms) = stat(&file).unwrap();
    let key = file_key(&file, 8, modified_ms);
    {
        let mut cache = content_cache().write().unwrap();
        if let Some(entry) = cache.files.get_mut(&key) {
            entry.hash = hash.clone();
        }
        cache.hashes.insert(hash, CachedHash {
            project_id: "AANobbMI".into(),
            version: "0.6.13".into(),
            title: "Sodium".into(),
            slug: "sodium".into(),
            icon_url: "https://cdn.modrinth.com/x.png".into(),
            touched: cache::millis(),
        });
    }
    identify(&mut items).unwrap();
    assert_eq!((items[0].title.as_str(), items[0].project_id.as_str(), items[0].version.as_str()), ("Sodium", "AANobbMI", "0.6.13"));
    assert_eq!(scan(&dir)[0].title, "Sodium");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn prefers_releases() {
    let v = |id: &str, channel: &str| Version { id: id.into(), channel: channel.into(), ..Default::default() };
    assert_eq!(preferred(&[v("b", "beta"), v("r", "release")]).unwrap().id, "r");
    assert_eq!(preferred(&[v("b", "beta")]).unwrap().id, "b");
    assert!(preferred(&[]).is_none());
}

#[test]
fn simplifies_descriptions() {
    let md = "# Title\n\n![banner](https://x/y.png)\n<p align=\"center\">Fast **mod**</p>\n---\nSee [the wiki](https://w) now. 2 < 3";
    assert_eq!(plain_text(md), "Title\n\nFast mod\n\nSee the wiki now. 2 < 3");
}
