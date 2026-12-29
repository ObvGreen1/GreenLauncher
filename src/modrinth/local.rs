use super::*;

/// Metadata derived from local files and Modrinth hashes, so reopening a content
/// page needs neither SHA-1 hashing nor network requests for unchanged files.
#[derive(Serialize, Deserialize, Default)]
pub(crate) struct ContentCache {
    pub(crate) files: HashMap<String, CachedFile>,
    pub(crate) hashes: HashMap<String, CachedHash>,
}

#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct CachedFile {
    pub(crate) title: String,
    pub(crate) version: String,
    pub(crate) inner_icon: String,
    pub(crate) hash: String,
    pub(crate) touched: u64,
}

#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct CachedHash {
    pub(crate) project_id: String,
    pub(crate) version: String,
    pub(crate) title: String,
    pub(crate) slug: String,
    pub(crate) icon_url: String,
    pub(crate) touched: u64,
}

pub(crate) fn content_cache() -> &'static RwLock<ContentCache> {
    static CACHE: OnceLock<RwLock<ContentCache>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(cache::read("content.json")))
}

pub(crate) fn prune_map<T>(map: &mut HashMap<String, T>, touched: impl Fn(&T) -> u64) {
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

pub(crate) fn save_content_cache() {
    let mut cache = content_cache().write().unwrap();
    prune_map(&mut cache.files, |c| c.touched);
    prune_map(&mut cache.hashes, |c| c.touched);
    cache::write("content.json", &*cache);
}

pub(crate) fn file_key(path: &Path, len: u64, modified_ms: u64) -> String {
    format!("{}|{len}|{modified_ms}", path.display())
}

pub(crate) fn stat(path: &Path) -> Option<(u64, u64)> {
    let m = fs::metadata(path).ok()?;
    let modified_ms = m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64;
    Some((m.len(), modified_ms))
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

pub(crate) fn is_content(path: &Path) -> bool {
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
pub(crate) fn read_fabric_info(path: &Path, item: &mut Local) {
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
