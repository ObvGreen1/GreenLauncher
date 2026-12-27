//! Modrinth v2 browsing and installing, plus the list of files already in an instance.

use crate::cache;
use crate::data::Instance;
use crate::net::{self, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};
use std::time::UNIX_EPOCH;

const API: &str = "https://api.modrinth.com/v2";
pub const PAGE_SIZE: usize = 25;
const DISABLED: &str = ".disabled";
const MAX_CACHE_ENTRIES: usize = 4000;
const CONTENT_TTL: u64 = 7 * 24 * 60 * 60 * 1000;

/// Metadata derived from local files and Modrinth hashes, so reopening a content
/// page needs neither SHA-1 hashing nor network requests for unchanged files.
#[derive(Serialize, Deserialize, Default)]
struct ContentCache {
    files: HashMap<String, CachedFile>,
    hashes: HashMap<String, CachedHash>,
}

#[derive(Serialize, Deserialize, Clone)]
struct CachedFile {
    title: String,
    version: String,
    inner_icon: String,
    hash: String,
    touched: u64,
}

#[derive(Serialize, Deserialize, Clone)]
struct CachedHash {
    project_id: String,
    version: String,
    title: String,
    slug: String,
    icon_url: String,
    touched: u64,
}

fn content_cache() -> &'static RwLock<ContentCache> {
    static CACHE: OnceLock<RwLock<ContentCache>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(cache::read("content.json")))
}

fn prune_map<T>(map: &mut HashMap<String, T>, touched: impl Fn(&T) -> u64) {
    if map.len() <= MAX_CACHE_ENTRIES {
        return;
    }
    let mut oldest: Vec<_> = map.iter().map(|(key, v)| (touched(v), key.clone())).collect();
    oldest.sort_unstable_by_key(|(time, _)| *time);
    let drop = oldest.len() - MAX_CACHE_ENTRIES * 3 / 4;
    for (_, key) in oldest.drain(..drop) {
        map.remove(&key);
    }
}

fn save_content_cache() {
    let mut cache = content_cache().write().unwrap();
    prune_map(&mut cache.files, |c| c.touched);
    prune_map(&mut cache.hashes, |c| c.touched);
    cache::write("content.json", &*cache);
}

fn file_key(path: &Path, len: u64, modified_ms: u64) -> String {
    format!("{}|{len}|{modified_ms}", path.display())
}

fn stat(path: &Path) -> Option<(u64, u64)> {
    let m = fs::metadata(path).ok()?;
    let modified_ms = m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64;
    Some((m.len(), modified_ms))
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Mod,
    ResourcePack,
    Shader,
}

impl Kind {
    pub fn project_type(self) -> &'static str {
        match self {
            Kind::Mod => "mod",
            Kind::ResourcePack => "resourcepack",
            Kind::Shader => "shader",
        }
    }
    pub fn dir_name(self) -> &'static str {
        match self {
            Kind::Mod => "mods",
            Kind::ResourcePack => "resourcepacks",
            Kind::Shader => "shaderpacks",
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            Kind::Mod => "Mods",
            Kind::ResourcePack => "Resource packs",
            Kind::Shader => "Shader packs",
        }
    }
    pub fn dir(self, inst: &Instance) -> PathBuf {
        inst.minecraft_dir().join(self.dir_name())
    }
}

/// What a project must be compatible with.
#[derive(Clone, Debug)]
pub struct Target {
    pub mc_version: String,
    /// Only set for mods; packs do not depend on the mod loader.
    pub loader: Option<&'static str>,
}

impl Target {
    pub fn new(inst: &Instance, kind: Kind) -> Self {
        Self {
            mc_version: inst.mc_version.clone(),
            loader: inst.loader.modrinth().filter(|_| kind == Kind::Mod),
        }
    }
}

pub const SORTS: [(&str, &str); 5] = [
    ("Relevance", "relevance"),
    ("Downloads", "downloads"),
    ("Followers", "follows"),
    ("Newest", "newest"),
    ("Recently updated", "updated"),
];

#[derive(Clone, Debug, Default)]
pub struct Hit {
    pub project_id: String,
    pub title: String,
    pub description: String,
    pub author: String,
    pub downloads: u64,
    pub icon_url: String,
}

#[derive(Clone, Debug, Default)]
pub struct Version {
    pub id: String,
    pub project_id: String,
    pub number: String,
    pub channel: String,
    pub date: String,
    pub file_name: String,
    pub url: String,
    pub sha1: String,
    /// Project ids this version cannot run without.
    pub requires: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Project {
    pub id: String,
    pub slug: String,
    pub title: String,
    pub icon_url: String,
    pub body: String,
}

fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().to_string()
}

/// An empty query lists everything compatible, so there is always something to browse.
pub fn search(target: &Target, kind: Kind, query: &str, sort: &str, offset: usize) -> Result<(Vec<Hit>, usize)> {
    let mut facets = vec![vec![format!("project_type:{}", kind.project_type())], vec![format!("versions:{}", target.mc_version)]];
    if let Some(loader) = target.loader {
        facets.push(vec![format!("categories:{loader}")]);
    }
    let facets = serde_json::to_string(&facets).map_err(|e| e.to_string())?;
    let root = net::get_json(&format!(
        "{API}/search?limit={PAGE_SIZE}&offset={offset}&index={sort}&query={}&facets={}",
        encode(query),
        encode(&facets)
    ))?;
    let hits = root["hits"]
        .as_array()
        .ok_or("Unexpected search response")?
        .iter()
        .map(|h| Hit {
            project_id: text(h, "project_id"),
            title: text(h, "title"),
            description: text(h, "description"),
            author: text(h, "author"),
            downloads: h["downloads"].as_u64().unwrap_or(0),
            icon_url: text(h, "icon_url"),
        })
        .collect();
    Ok((hits, root["total_hits"].as_u64().unwrap_or(0) as usize))
}

fn parse_project(v: &Value) -> Project {
    Project { id: text(v, "id"), slug: text(v, "slug"), title: text(v, "title"), icon_url: text(v, "icon_url"), body: text(v, "body") }
}

pub fn project(id: &str) -> Result<Project> {
    Ok(parse_project(&net::get_json(&format!("{API}/project/{}", encode(id)))?))
}

fn parse_version(v: &Value) -> Option<Version> {
    let files = v["files"].as_array()?;
    let file = files.iter().find(|f| f["primary"] == true).or_else(|| files.first())?;
    // Keep only the file name so a response can never write outside the folder.
    let file_name = Path::new(file["filename"].as_str()?).file_name()?.to_string_lossy().into_owned();
    Some(Version {
        id: text(v, "id"),
        project_id: text(v, "project_id"),
        number: text(v, "version_number"),
        channel: text(v, "version_type"),
        date: text(v, "date_published").chars().take(10).collect(),
        file_name,
        url: file["url"].as_str()?.to_string(),
        sha1: text(&file["hashes"], "sha1"),
        requires: v["dependencies"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|d| d["dependency_type"] == "required")
            .filter_map(|d| d["project_id"].as_str().map(str::to_string))
            .collect(),
    })
}

/// Versions of a project that fit the instance, newest first.
pub fn versions(target: &Target, project: &str) -> Result<Vec<Version>> {
    let mut url = format!(
        "{API}/project/{}/version?game_versions={}",
        encode(project),
        encode(&format!("[\"{}\"]", target.mc_version))
    );
    if let Some(loader) = target.loader {
        url += &format!("&loaders={}", encode(&format!("[\"{loader}\"]")));
    }
    let root = net::get_json(&url)?;
    Ok(root.as_array().ok_or("Unexpected version response")?.iter().filter_map(parse_version).collect())
}

/// Newest release if there is one, otherwise the newest of anything.
pub fn preferred(list: &[Version]) -> Option<&Version> {
    list.iter().find(|v| v.channel == "release").or_else(|| list.first())
}

fn sha1_of(path: &Path) -> std::io::Result<String> {
    let mut file = fs::File::open(path)?;
    let (mut hash, mut buf) = (Sha1::new(), vec![0u8; 64 * 1024]);
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            return Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect());
        }
        hash.update(&buf[..n]);
    }
}

/// Downloads `version` into `dir`. `replaces` is removed only after the new file has arrived.
pub fn install(dir: &Path, version: &Version, replaces: Option<&Path>) -> Result<PathBuf> {
    if !version.url.starts_with("https://") {
        return Err("Refusing a download that is not HTTPS".into());
    }
    let disabled = replaces.is_some_and(|p| !is_enabled(p));
    let name = if disabled { format!("{}{DISABLED}", version.file_name) } else { version.file_name.clone() };
    let target = dir.join(name);
    let staging = dir.join(format!("{}.download", version.file_name));
    net::download(&version.url, &staging, &|_| {})?;
    let ok = version.sha1.is_empty() || sha1_of(&staging).is_ok_and(|h| h.eq_ignore_ascii_case(&version.sha1));
    if !ok {
        let _ = fs::remove_file(&staging);
        return Err(format!("{} arrived damaged; nothing was changed", version.file_name));
    }
    fs::rename(&staging, &target).map_err(|e| e.to_string())?;
    if let Some(old) = replaces.filter(|old| *old != target && old.exists()) {
        fs::remove_file(old).map_err(|e| format!("Could not remove {}: {e}", old.display()))?;
    }
    Ok(target)
}

/// A file in an instance's mods, resource pack or shader folder.
#[derive(Clone, Debug, Default)]
pub struct Local {
    pub path: PathBuf,
    pub enabled: bool,
    pub modified_ms: u64,
    pub title: String,
    pub version: String,
    /// Empty when Modrinth does not know the file.
    pub project_id: String,
    pub slug: String,
    pub icon_url: String,
    /// Icon packed inside the file, used when there is no online one.
    pub inner_icon: String,
}

impl Local {
    pub fn provider(&self) -> &'static str {
        if self.project_id.is_empty() { "Unknown" } else { "Modrinth" }
    }
    pub fn file_name(&self) -> String {
        self.path.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }
}

pub fn is_enabled(path: &Path) -> bool {
    !path.to_string_lossy().to_lowercase().ends_with(DISABLED)
}

fn is_content(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    let name = name.strip_suffix(DISABLED).unwrap_or(&name);
    name.ends_with(".jar") || name.ends_with(".zip")
}

/// Switches a file on or off by adding or removing the `.disabled` suffix.
pub fn set_enabled(path: &Path, enabled: bool) -> Result<PathBuf> {
    if is_enabled(path) == enabled {
        return Ok(path.to_path_buf());
    }
    let name = path.file_name().ok_or("Not a file")?.to_string_lossy().into_owned();
    let new_name = if enabled { name[..name.len() - DISABLED.len()].to_string() } else { format!("{name}{DISABLED}") };
    let target = path.with_file_name(new_name);
    if target.exists() {
        return Err(format!("{} already exists", target.display()));
    }
    fs::rename(path, &target).map_err(|e| e.to_string())?;
    Ok(target)
}

/// Name, version and icon a Fabric mod declares about itself.
fn read_fabric_info(path: &Path, item: &mut Local) {
    let Ok(file) = fs::File::open(path) else { return };
    let Ok(mut zip) = zip::ZipArchive::new(file) else { return };
    let Ok(entry) = zip.by_name("fabric.mod.json") else { return };
    let mut raw = String::new();
    if entry.take(1 << 20).read_to_string(&mut raw).is_err() {
        return;
    }
    let Ok(json) = serde_json::from_str::<Value>(&raw) else { return };
    if let Some(name) = json["name"].as_str() {
        item.title = name.into();
    }
    item.version = text(&json, "version");
    item.inner_icon = text(&json, "icon");
}

/// Reads the folder without touching the network; unchanged files come from the cache.
pub fn scan(dir: &Path) -> Vec<Local> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    let now = cache::millis();
    let mut cache = content_cache().write().unwrap();
    let mut out: Vec<Local> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && is_content(p))
        .map(|path| {
            let (len, modified_ms) = stat(&path).unwrap_or((0, 0));
            let key = file_key(&path, len, modified_ms);
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let name = name.strip_suffix(DISABLED).unwrap_or(&name);
            let fallback = name.rsplit_once('.').map_or(name, |(stem, _)| stem).to_string();
            let cached = cache.files.get(&key);
            let mut item = Local {
                enabled: is_enabled(&path),
                modified_ms,
                title: cached.map_or_else(|| fallback.clone(), |c| c.title.clone()),
                version: cached.map_or_else(String::new, |c| c.version.clone()),
                inner_icon: cached.map_or_else(String::new, |c| c.inner_icon.clone()),
                path: path.clone(),
                ..Default::default()
            };
            if cached.is_none() {
                read_fabric_info(&path, &mut item);
                cache.files.insert(key, CachedFile {
                    title: item.title.clone(),
                    version: item.version.clone(),
                    inner_icon: item.inner_icon.clone(),
                    hash: String::new(),
                    touched: now,
                });
            }
            item
        })
        .collect();
    out.sort_by_key(|l| l.title.to_lowercase());
    drop(cache);
    save_content_cache();
    out
}

/// Fills in titles, icons and versions for the files Modrinth recognises.
pub fn identify(items: &mut [Local]) -> Result<()> {
    let now = cache::millis();
    let mut keys = Vec::with_capacity(items.len());
    let mut hashes: Vec<Option<String>> = Vec::with_capacity(items.len());
    {
        let mut cache = content_cache().write().unwrap();
        for item in items.iter() {
            let key = stat(&item.path).map_or_else(String::new, |(len, m)| file_key(&item.path, len, m));
            let hash = if !key.is_empty() {
                cache.files.get(&key).map(|c| c.hash.clone()).filter(|h| !h.is_empty())
            } else {
                None
            };
            let hash = hash.or_else(|| sha1_of(&item.path).ok());
            if let (Some(c), Some(h)) = (cache.files.get_mut(&key), &hash) {
                c.hash = h.clone();
                c.touched = now;
            }
            keys.push(key);
            hashes.push(hash);
        }
    }
    let unknown: Vec<&String> = {
        let cache = content_cache().read().unwrap();
        hashes.iter().flatten().filter(|h| cache.hashes.get(h.as_str()).map_or(true, |c| now.saturating_sub(c.touched) > CONTENT_TTL)).collect()
    };
    let result = (|| -> Result<()> {
        if !unknown.is_empty() {
            let by_hash = net::post_json(&format!("{API}/version_files"), &serde_json::json!({ "hashes": unknown, "algorithm": "sha1" }))?;
            let mut cache = content_cache().write().unwrap();
            for (hash, found) in by_hash.as_object().into_iter().flatten() {
                let project_id = text(found, "project_id");
                if !project_id.is_empty() {
                    cache.hashes.insert(hash.clone(), CachedHash {
                        project_id,
                        version: text(found, "version_number"),
                        title: String::new(),
                        slug: String::new(),
                        icon_url: String::new(),
                        touched: now,
                    });
                }
            }
        }
        let ids: Vec<String> = {
            let cache = content_cache().read().unwrap();
            let mut ids: Vec<String> = hashes
                .iter()
                .flatten()
                .filter_map(|h| cache.hashes.get(h))
                .filter(|c| c.title.is_empty())
                .map(|c| c.project_id.clone())
                .collect();
            ids.sort_unstable();
            ids.dedup();
            ids
        };
        if !ids.is_empty() {
            let encoded = serde_json::to_string(&ids).map_err(|e| e.to_string())?;
            let projects: HashMap<String, Project> = net::get_json(&format!("{API}/projects?ids={}", encode(&encoded)))?
                .as_array()
                .into_iter()
                .flatten()
                .map(parse_project)
                .map(|p| (p.id.clone(), p))
                .collect();
            let mut cache = content_cache().write().unwrap();
            for info in cache.hashes.values_mut() {
                if info.title.is_empty() {
                    if let Some(p) = projects.get(&info.project_id) {
                        info.title = p.title.clone();
                        info.slug = p.slug.clone();
                        info.icon_url = p.icon_url.clone();
                        info.touched = now;
                    }
                }
            }
        }
        let mut cache = content_cache().write().unwrap();
        for (item, (key, hash)) in items.iter_mut().zip(keys.iter().zip(hashes.iter())) {
            let Some(info) = hash.as_ref().and_then(|h| cache.hashes.get(h)) else { continue };
            item.project_id = info.project_id.clone();
            item.version = info.version.clone();
            if !info.title.is_empty() {
                item.title = info.title.clone();
                item.slug = info.slug.clone();
                item.icon_url = info.icon_url.clone();
            }
            if let Some(file) = cache.files.get_mut(key) {
                file.title = item.title.clone();
                file.version = item.version.clone();
                file.touched = now;
            }
        }
        Ok(())
    })();
    save_content_cache();
    items.sort_by_key(|l| l.title.to_lowercase());
    result
}

/// Replaces a file with the newest compatible version. Returns false if it was already current.
pub fn update(target: &Target, item: &Local) -> Result<bool> {
    if item.project_id.is_empty() {
        return Ok(false);
    }
    let list = versions(target, &item.project_id)?;
    let Some(latest) = preferred(&list) else { return Ok(false) };
    let current = item.file_name();
    if current.strip_suffix(DISABLED).unwrap_or(&current) == latest.file_name {
        return Ok(false);
    }
    let dir = item.path.parent().ok_or("File has no folder")?;
    install(dir, latest, Some(&item.path))?;
    Ok(true)
}

/// Reduces a project's Markdown/HTML description to readable plain text.
pub fn plain_text(markdown: &str) -> String {
    let mut no_tags = String::new();
    let mut in_tag = false;
    let mut chars = markdown.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '<' if chars.peek().is_some_and(|n| n.is_ascii_alphabetic() || *n == '/' || *n == '!') => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => no_tags.push(c),
            _ => {}
        }
    }
    let mut out = String::new();
    let mut blank = true;
    for line in no_tags.lines() {
        let line = strip_links(line);
        let line = line.trim().trim_start_matches(['#', '>']).trim().replace("**", "").replace('`', "");
        let rule = !line.is_empty() && line.chars().all(|c| "-=*_| :".contains(c));
        if line.is_empty() || rule {
            if !blank {
                out.push('\n');
                blank = true;
            }
            continue;
        }
        out.push_str(&line);
        out.push('\n');
        blank = false;
    }
    out.trim().to_string()
}

/// Drops images and turns `[label](url)` into `label`.
fn strip_links(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(start) = rest.find('[') {
        let image = rest[..start].ends_with('!');
        let Some(mid) = rest[start..].find("](").map(|i| start + i) else { break };
        let Some(end) = rest[mid..].find(')').map(|i| mid + i) else { break };
        out.push_str(&rest[..start - usize::from(image)]);
        if !image {
            out.push_str(&rest[start + 1..mid]);
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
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
}
