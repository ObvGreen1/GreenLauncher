//! Mojang metadata, game downloads, Java runtimes and mod loaders.

use crate::data::{self, Instance, Settings};
use crate::net::{self, Result};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, RwLock};
use std::time::UNIX_EPOCH;

const MANIFEST: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";

/// Progress callback, 0.0..=1.0.
pub type Progress<'a> = &'a (dyn Fn(f32) + Sync);

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

/// Stops a console window flashing up for child processes on Windows.
pub fn hide_window(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

#[derive(Clone, Debug)]
pub struct VersionEntry {
    pub id: String,
    pub kind: String,
    pub url: String,
}

pub fn manifest() -> Result<Vec<VersionEntry>> {
    static CACHE: OnceLock<Vec<VersionEntry>> = OnceLock::new();
    if let Some(v) = CACHE.get() {
        return Ok(v.clone());
    }
    let root = net::get_json(MANIFEST)?;
    let text = |v: &Value, k: &str| v[k].as_str().unwrap_or_default().to_string();
    let list: Vec<VersionEntry> = root["versions"]
        .as_array()
        .ok_or("Version manifest has no versions")?
        .iter()
        .map(|v| VersionEntry { id: text(v, "id"), kind: text(v, "type"), url: text(v, "url") })
        .collect();
    Ok(CACHE.get_or_init(|| list).clone())
}

fn version_json_path(inst: &Instance, id: &str) -> PathBuf {
    inst.versions_dir().join(id).join(format!("{id}.json"))
}

fn parse_file(path: &Path) -> Result<Value> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

#[derive(Clone)]
struct CachedVersion {
    stamp: (u64, u64),
    json: Value,
}

fn version_cache() -> &'static RwLock<HashMap<PathBuf, CachedVersion>> {
    static CACHE: OnceLock<RwLock<HashMap<PathBuf, CachedVersion>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn file_stamp(path: &Path) -> Option<(u64, u64)> {
    let m = fs::metadata(path).ok()?;
    Some((m.len(), m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64))
}

/// Reads a version json from the instance, fetching it from Mojang if it is missing.
/// Parsed files are kept in memory until their size or modification time changes.
pub fn load_version(inst: &Instance, id: &str) -> Result<Value> {
    let path = version_json_path(inst, id);
    if let Some(stamp) = file_stamp(&path) {
        if let Some(cached) = version_cache().read().unwrap().get(&path).filter(|c| c.stamp == stamp) {
            return Ok(cached.json.clone());
        }
    }
    let json = if path.exists() {
        parse_file(&path)?
    } else {
        let entry = manifest()?.into_iter().find(|e| e.id == id).ok_or(format!("Unknown Minecraft version: {id}"))?;
        let body = net::get_string(&entry.url)?;
        fs::create_dir_all(path.parent().unwrap()).map_err(err)?;
        fs::write(&path, &body).map_err(err)?;
        serde_json::from_str(&body).map_err(err)?
    };
    if let Some(stamp) = file_stamp(&path) {
        version_cache().write().unwrap().insert(path, CachedVersion { stamp, json: json.clone() });
    }
    Ok(json)
}

/// The inheritsFrom chain, vanilla root first.
pub fn chain(inst: &Instance, version: &Value) -> Result<Vec<Value>> {
    let mut out = vec![version.clone()];
    while let Some(parent) = out[0]["inheritsFrom"].as_str().map(str::to_string) {
        if out.len() > 8 {
            return Err("Version inheritance loop".into());
        }
        out.insert(0, load_version(inst, &parent)?);
    }
    Ok(out)
}

pub fn ensure_vanilla(inst: &Instance, progress: Progress) -> Result<()> {
    let json = load_version(inst, &inst.mc_version)?;
    let jar = inst.versions_dir().join(&inst.mc_version).join(format!("{}.jar", inst.mc_version));
    if let Some(url) = json["downloads"]["client"]["url"].as_str() {
        if !jar.exists() {
            net::download(url, &jar, progress)?;
        }
    }
    Ok(())
}

/// Windows x64 evaluation of Mojang "rules" on a library or argument.
pub fn rules_allow(item: &Value) -> bool {
    let Some(rules) = item["rules"].as_array() else { return true };
    let mut allowed = false;
    for rule in rules {
        // Feature-gated rules (demo mode, quick play) only apply when requested, which we never do.
        let mut applies = rule.get("features").is_none();
        if let Some(os) = rule.get("os") {
            if let Some(name) = os["name"].as_str() {
                applies &= name == "windows";
            }
            if let Some(arch) = os["arch"].as_str() {
                applies &= arch == "x86_64" || arch == "amd64";
            }
        }
        if applies {
            allowed = rule["action"] == "allow";
        }
    }
    allowed
}

pub fn classifier(coord: &str) -> Option<&str> {
    coord.split('@').next()?.split(':').nth(3)
}

/// "group:artifact:version[:classifier][@ext]" to a relative repository path.
pub fn maven_path(coord: &str, extra: Option<&str>) -> Result<String> {
    let (coord, ext) = coord.split_once('@').unwrap_or((coord, "jar"));
    let parts: Vec<&str> = coord.split(':').collect();
    if parts.len() < 3 || parts.iter().any(|p| p.contains("..") || p.contains(['/', '\\'])) {
        return Err(format!("Bad library name: {coord}"));
    }
    let (group, artifact, version) = (parts[0].replace('.', "/"), parts[1], parts[2]);
    let suffix = extra.or(parts.get(3).copied()).map(|c| format!("-{c}")).unwrap_or_default();
    Ok(format!("{group}/{artifact}/{version}/{artifact}-{version}{suffix}.{ext}"))
}

/// Download url of a library's main jar. None when there is nothing to download.
fn library_url(lib: &Value, path: &str) -> Option<String> {
    if let Some(downloads) = lib.get("downloads") {
        // No artifact: natives only. Empty url: produced locally by the Forge installer.
        return downloads["artifact"]["url"].as_str().filter(|u| !u.is_empty()).map(str::to_string);
    }
    let base = lib["url"].as_str().unwrap_or("https://libraries.minecraft.net/");
    Some(format!("{}/{path}", base.trim_end_matches('/')))
}

fn natives_classifier(lib: &Value) -> Option<String> {
    Some(lib["natives"]["windows"].as_str()?.replace("${arch}", "64"))
}

fn extract_natives(jar: &Path, dir: &Path) -> Result<()> {
    let mut zip = zip::ZipArchive::new(fs::File::open(jar).map_err(err)?).map_err(err)?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(err)?;
        let name = entry.name().replace('\\', "/");
        let file = name.rsplit('/').next().unwrap_or_default().to_string();
        if entry.is_dir() || !file.ends_with(".dll") {
            continue;
        }
        let target = dir.join(file);
        match fs::File::create(&target) {
            Ok(mut out) => {
                io::copy(&mut entry, &mut out).map_err(err)?;
            }
            // The file is locked while the same instance is already running.
            Err(_) if target.exists() => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}

pub fn ensure_libraries(inst: &Instance, version: &Value, progress: Progress) -> Result<()> {
    fs::create_dir_all(inst.natives_dir()).map_err(err)?;
    for v in chain(inst, version)? {
        let libs = v["libraries"].as_array().cloned().unwrap_or_default();
        for (i, lib) in libs.iter().enumerate() {
            progress(i as f32 / libs.len() as f32);
            if !rules_allow(lib) {
                continue;
            }
            let name = lib["name"].as_str().ok_or("Library without a name")?;
            let path = maven_path(name, None)?;
            let target = inst.libraries_dir().join(&path);
            if !target.exists() {
                if let Some(url) = library_url(lib, &path) {
                    net::download(&url, &target, &|_| {})?;
                }
            }
            if let Some(cls) = natives_classifier(lib) {
                // Old style: a separate natives jar listed on the library.
                let path = maven_path(name, Some(&cls))?;
                let jar = inst.libraries_dir().join(&path);
                if !jar.exists() {
                    let url = lib["downloads"]["classifiers"][cls.as_str()]["url"]
                        .as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("https://libraries.minecraft.net/{path}"));
                    net::download(&url, &jar, &|_| {})?;
                }
                extract_natives(&jar, &inst.natives_dir())?;
            } else if classifier(name) == Some("natives-windows") && target.exists() {
                // New style (1.19+): the library itself is the x64 natives jar.
                extract_natives(&target, &inst.natives_dir())?;
            }
        }
    }
    Ok(())
}

pub fn ensure_assets(inst: &Instance, version: &Value, progress: Progress) -> Result<()> {
    let chain = chain(inst, version)?;
    let asset_index = chain.iter().find_map(|v| v.get("assetIndex")).ok_or("No assetIndex found")?;
    let id = asset_index["id"].as_str().ok_or("Asset index without an id")?;
    let index_file = inst.assets_dir().join("indexes").join(format!("{id}.json"));
    if !index_file.exists() {
        let url = asset_index["url"].as_str().ok_or("Asset index without a url")?;
        net::download(url, &index_file, &|_| {})?;
    }
    let index = parse_file(&index_file)?;
    let objects_dir = inst.assets_dir().join("objects");
    let missing: Vec<String> = index["objects"]
        .as_object()
        .ok_or("Asset index without objects")?
        .values()
        .filter_map(|o| o["hash"].as_str())
        .filter(|h| h.len() == 40 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        .filter(|h| !objects_dir.join(&h[..2]).join(h).exists())
        .map(str::to_string)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();

    let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let failure: Mutex<Option<String>> = Mutex::new(None);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= missing.len() || failure.lock().unwrap().is_some() {
                    break;
                }
                let h = &missing[i];
                let url = format!("https://resources.download.minecraft.net/{}/{h}", &h[..2]);
                if let Err(e) = net::download(&url, &objects_dir.join(&h[..2]).join(h), &|_| {}) {
                    *failure.lock().unwrap() = Some(e);
                }
                let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                progress(n as f32 / missing.len() as f32);
            });
        }
    });
    match failure.into_inner().unwrap() {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// Library jars (loader versions override vanilla ones) followed by the client jar.
pub fn classpath(inst: &Instance, version: &Value) -> Result<String> {
    let chain = chain(inst, version)?;
    let mut entries: Vec<String> = Vec::new();
    let mut claimed: HashSet<String> = HashSet::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    for v in chain.iter().rev() {
        let mut mine = Vec::new();
        for lib in v["libraries"].as_array().into_iter().flatten() {
            if !rules_allow(lib) {
                continue;
            }
            let name = lib["name"].as_str().ok_or("Library without a name")?;
            let mut parts = name.split(':');
            let key = format!("{}:{}:{:?}", parts.next().unwrap_or(""), parts.next().unwrap_or(""), classifier(name));
            if claimed.contains(&key) {
                continue;
            }
            mine.push(key);
            let target = inst.libraries_dir().join(maven_path(name, None)?);
            if target.exists() && seen.insert(target.clone()) {
                entries.push(target.to_string_lossy().into_owned());
            }
        }
        claimed.extend(mine);
    }

    // Loader versions run the vanilla jar under their own name (Forge's ignoreList relies on it).
    let id = version["id"].as_str().ok_or("Version without an id")?;
    let mut jar = inst.versions_dir().join(id).join(format!("{id}.jar"));
    let vanilla = inst.versions_dir().join(&inst.mc_version).join(format!("{}.jar", inst.mc_version));
    if !jar.exists() && vanilla.exists() {
        fs::create_dir_all(jar.parent().unwrap()).map_err(err)?;
        if fs::copy(&vanilla, &jar).is_err() {
            jar = vanilla;
        }
    }
    if jar.exists() {
        entries.push(jar.to_string_lossy().into_owned());
    }
    Ok(entries.join(";"))
}

pub fn required_major(root: Option<&Value>, mc_version: &str) -> u32 {
    if let Some(major) = root.and_then(|r| r["javaVersion"]["majorVersion"].as_u64()) {
        return major as u32;
    }
    let mut parts = mc_version.split('.').skip(1).map(|p| p.split('-').next().unwrap_or("").parse::<u32>());
    let Some(Ok(minor)) = parts.next() else { return 21 };
    let patch = parts.next().and_then(|p| p.ok()).unwrap_or(0);
    match minor {
        m if m > 20 => 21,
        20 if patch >= 5 => 21,
        18..=20 => 17,
        17 => 16,
        _ => 8,
    }
}

fn find_java(dir: &Path) -> Option<PathBuf> {
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_java(&path) {
                return Some(found);
            }
        } else if entry.file_name() == "java.exe" && dir.file_name().is_some_and(|n| n == "bin") {
            return Some(path);
        }
    }
    None
}

fn unzip(archive: &Path, dir: &Path) -> Result<()> {
    let mut zip = zip::ZipArchive::new(fs::File::open(archive).map_err(err)?).map_err(err)?;
    zip.extract(dir).map_err(err)
}

/// java.exe from the override path, or a JRE downloaded from Adoptium.
pub fn resolve_java(inst: &Instance, settings: &Settings, major: u32, progress: Progress) -> Result<PathBuf> {
    let custom = if inst.java_path_override.trim().is_empty() {
        settings.default_java_path.trim()
    } else {
        inst.java_path_override.trim()
    };
    if !custom.is_empty() {
        let in_home = Path::new(custom).join("bin").join("java.exe");
        if in_home.is_file() {
            return Ok(in_home);
        }
        if Path::new(custom).is_file() {
            return Ok(custom.into());
        }
        return Err(format!("Java override path invalid: {custom}"));
    }

    static LOCK: Mutex<()> = Mutex::new(());
    static FOUND: OnceLock<RwLock<HashMap<PathBuf, PathBuf>>> = OnceLock::new();
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // Adoptium has no Java 16 JRE; 17 runs those versions.
    let major = if major == 16 { 17 } else { major };
    let dir = data::runtimes_dir().join(format!("java-{major}"));
    let marker = dir.join(".complete");
    let ready = marker.exists() || !dir.join("jre.zip").exists();
    if ready {
        if let Some(exe) = FOUND.get_or_init(|| RwLock::new(HashMap::new())).read().unwrap().get(&dir).filter(|p| p.is_file()).cloned() {
            return Ok(exe);
        }
        if let Some(exe) = find_java(&dir) {
            FOUND.get_or_init(|| RwLock::new(HashMap::new())).write().unwrap().insert(dir.clone(), exe.clone());
            return Ok(exe);
        }
    }
    let meta = net::get_json(&format!(
        "https://api.adoptium.net/v3/assets/latest/{major}/hotspot?os=windows&architecture=x64&image_type=jre"
    ))?;
    let link = meta[0]["binary"]["package"]["link"].as_str().ok_or(format!("No Adoptium JRE found for Java {major}"))?;
    let archive = dir.join("jre.zip");
    net::download(link, &archive, progress)?;
    unzip(&archive, &dir)?;
    fs::write(&marker, "").map_err(err)?;
    let _ = fs::remove_file(&archive);
    let exe = find_java(&dir).ok_or("JRE extraction failed - no java.exe found")?;
    FOUND.get_or_init(|| RwLock::new(HashMap::new())).write().unwrap().insert(dir, exe.clone());
    Ok(exe)
}

pub fn latest_fabric() -> Result<String> {
    let list = net::get_json("https://meta.fabricmc.net/v2/versions/loader")?;
    let list = list.as_array().ok_or("Fabric meta returned no loader versions")?;
    list.iter()
        .find(|v| v["stable"] == true)
        .or_else(|| list.first())
        .and_then(|v| v["version"].as_str())
        .map(str::to_string)
        .ok_or("Fabric meta returned no usable loader version".into())
}

/// Installs Fabric and returns the version id to launch.
pub fn install_fabric(inst: &Instance, wanted: &str, progress: Progress) -> Result<String> {
    ensure_vanilla(inst, progress)?;
    let loader = if wanted.trim().is_empty() { latest_fabric()? } else { wanted.trim().to_string() };
    let profile = net::get_json(&format!(
        "https://meta.fabricmc.net/v2/versions/loader/{}/{loader}/profile/json",
        inst.mc_version
    ))?;
    let id = profile["id"].as_str().ok_or("Fabric profile without an id")?.to_string();
    let path = version_json_path(inst, &id);
    fs::create_dir_all(path.parent().unwrap()).map_err(err)?;
    fs::write(&path, profile.to_string()).map_err(err)?;
    ensure_libraries(inst, &profile, progress)?;
    Ok(id)
}

pub fn latest_forge(mc_version: &str) -> Result<String> {
    let xml = net::get_string("https://maven.minecraftforge.net/net/minecraftforge/forge/maven-metadata.xml")?;
    let prefix = format!("{mc_version}-");
    let versions: Vec<&str> = xml
        .split("<version>")
        .skip(1)
        .filter_map(|s| s.split("</version>").next())
        .filter_map(|v| v.strip_prefix(&prefix))
        .collect();
    // Maven metadata order is not guaranteed, so compare the version numbers.
    let key = |v: &&str| v.split(['.', '-']).map(|p| p.parse::<u32>().unwrap_or(0)).collect::<Vec<_>>();
    versions.into_iter().max_by_key(key).map(str::to_string).ok_or(format!("No Forge version found for {mc_version}"))
}

/// Runs the official Forge installer headlessly and returns the version id to launch.
pub fn install_forge(inst: &Instance, settings: &Settings, wanted: &str, progress: Progress) -> Result<String> {
    ensure_vanilla(inst, progress)?;
    let root = load_version(inst, &inst.mc_version)?;
    let java = resolve_java(inst, settings, required_major(Some(&root), &inst.mc_version), progress)?;
    let loader = if wanted.trim().is_empty() { latest_forge(&inst.mc_version)? } else { wanted.trim().to_string() };
    let coord = format!("{}-{loader}", inst.mc_version);
    let installer = data::launcher_dir().join("cache").join(format!("forge-{coord}-installer.jar"));
    if !installer.exists() {
        let url = format!("https://maven.minecraftforge.net/net/minecraftforge/forge/{coord}/forge-{coord}-installer.jar");
        net::download(&url, &installer, progress)?;
    }
    // The installer refuses to run without a launcher profile file.
    let profiles = inst.minecraft_dir().join("launcher_profiles.json");
    if !profiles.exists() {
        fs::write(&profiles, r#"{"profiles":{}}"#).map_err(err)?;
    }
    let mut cmd = Command::new(java);
    cmd.arg("-jar").arg(&installer).arg("--installClient").arg(inst.minecraft_dir()).current_dir(inst.minecraft_dir());
    let out = hide_window(&mut cmd).output().map_err(err)?;
    let log = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    if !out.status.success() {
        return Err(format!("Forge installer failed ({}):\n{log}", out.status));
    }
    let mut id = format!("{}-forge-{loader}", inst.mc_version);
    if !version_json_path(inst, &id).exists() {
        // Older versions name the folder differently.
        id = fs::read_dir(inst.versions_dir())
            .map_err(err)?
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .find(|n| n.to_lowercase().contains("forge") && n.contains(&loader))
            .ok_or(format!("Forge install produced no version json:\n{log}"))?;
    }
    let json = load_version(inst, &id)?;
    ensure_libraries(inst, &json, progress)?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn maven_paths() {
        assert_eq!(maven_path("com.mojang:brigadier:1.0.18", None).unwrap(), "com/mojang/brigadier/1.0.18/brigadier-1.0.18.jar");
        assert_eq!(
            maven_path("org.lwjgl:lwjgl:3.3.1", Some("natives-windows")).unwrap(),
            "org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1-natives-windows.jar"
        );
        assert_eq!(maven_path("a:b:1:c@zip", None).unwrap(), "a/b/1/b-1-c.zip");
        assert_eq!(classifier("org.lwjgl:lwjgl:3.3.3:natives-windows"), Some("natives-windows"));
        assert_eq!(classifier("com.mojang:brigadier:1.3.10"), None);
    }

    #[test]
    fn rules() {
        assert!(rules_allow(&json!({"rules":[{"action":"allow","os":{"name":"windows"}}]})));
        assert!(!rules_allow(&json!({"rules":[{"action":"allow","os":{"name":"osx"}}]})));
        assert!(!rules_allow(&json!({"rules":[{"action":"allow","os":{"arch":"x86"}}]})));
        assert!(!rules_allow(&json!({"rules":[{"action":"allow","features":{"is_demo_user":true}}]})));
        assert!(rules_allow(&json!({})));
        assert_eq!(natives_classifier(&json!({"natives":{"windows":"natives-windows-${arch}"}})).unwrap(), "natives-windows-64");
    }

    #[test]
    fn java_majors() {
        for (v, major) in [("1.12.2", 8), ("1.16.5", 8), ("1.17", 16), ("1.18.2", 17), ("1.20.4", 17), ("1.20.5", 21), ("1.21", 21)] {
            assert_eq!(required_major(None, v), major, "{v}");
        }
        assert_eq!(required_major(Some(&json!({"javaVersion":{"majorVersion":17}})), "1.12.2"), 17);
    }
}
