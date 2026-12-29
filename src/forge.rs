//! Installs Forge from its installer jar without running the installer's own interface.
//!
//! There are two formats. Old installers (up to about Minecraft 1.12) carry the version
//! json and the Forge jar, to be copied into place. Newer ones list "processors": Java
//! tools that build the patched game on this computer. Many of those installers have no
//! command line option for a client install, so the steps are carried out here.

use crate::data::{self, Instance, Settings};
use crate::game::{self, Progress};
use crate::net::{self, Expected, Result};
use serde_json::Value;
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

const MAVEN: &str = "https://maven.minecraftforge.net";

type Jar = zip::ZipArchive<fs::File>;

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

fn open(path: &Path) -> Result<Jar> {
    zip::ZipArchive::new(fs::File::open(path).map_err(err)?).map_err(|e| format!("{}: {e}", path.display()))
}

/// A relative path from inside an archive that cannot leave the folder it is put in.
fn safe(path: &str) -> Result<&Path> {
    let path = Path::new(path.trim_start_matches('/'));
    let plain = path.components().all(|c| matches!(c, Component::Normal(_)));
    (plain && !path.as_os_str().is_empty()).then_some(path).ok_or(format!("Unsafe path in the installer: {}", path.display()))
}

fn extract(jar: &mut Jar, name: &str, target: &Path) -> Result<()> {
    let mut entry = jar.by_name(name.trim_start_matches('/')).map_err(|e| format!("The installer has no {name}: {e}"))?;
    fs::create_dir_all(target.parent().ok_or("File has no folder")?).map_err(err)?;
    let mut out = fs::File::create(target).map_err(|e| format!("{}: {e}", target.display()))?;
    std::io::copy(&mut entry, &mut out).map_err(err)?;
    Ok(())
}

fn read_json(jar: &mut Jar, name: &str) -> Result<Value> {
    let mut text = String::new();
    let entry = jar.by_name(name.trim_start_matches('/')).map_err(|e| format!("The installer has no {name}: {e}"))?;
    entry.take(16 << 20).read_to_string(&mut text).map_err(err)?;
    serde_json::from_str(&text).map_err(|e| format!("Bad {name} in the installer: {e}"))
}

fn sha1_of(path: &Path) -> Option<String> {
    let mut file = fs::File::open(path).ok()?;
    let (mut hash, mut buf) = (Sha1::new(), vec![0u8; 64 * 1024]);
    loop {
        match file.read(&mut buf).ok()? {
            0 => return Some(hash.finalize().iter().map(|b| format!("{b:02x}")).collect()),
            n => hash.update(&buf[..n]),
        }
    }
}

fn library(inst: &Instance, coordinate: &str) -> Result<PathBuf> {
    Ok(inst.libraries_dir().join(game::maven_path(coordinate, None)?))
}

/// The entry point a jar's manifest names.
fn main_class(path: &Path) -> Result<String> {
    let mut manifest = String::new();
    open(path)?.by_name("META-INF/MANIFEST.MF").map_err(err)?.read_to_string(&mut manifest).map_err(err)?;
    // Long lines are folded onto the next, which then starts with a space.
    let unfolded = manifest.replace("\r\n", "\n").replace("\n ", "");
    let found = unfolded.lines().find_map(|l| l.strip_prefix("Main-Class:"));
    found.map(|c| c.trim().to_string()).ok_or(format!("{} has no main class", path.display()))
}

/// Replaces `{KEY}`, `[maven:coordinate]` and `'literal'` as installer profiles write them.
fn resolve(inst: &Instance, raw: &str, data: &HashMap<String, String>) -> Result<String> {
    if let Some(coordinate) = raw.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
        return Ok(library(inst, coordinate)?.to_string_lossy().into_owned());
    }
    if let Some(literal) = raw.strip_prefix('\'').and_then(|r| r.strip_suffix('\'')) {
        return Ok(literal.into());
    }
    Ok(data.iter().fold(raw.to_string(), |text, (key, value)| text.replace(&format!("{{{key}}}"), value)))
}

/// Downloads the installer, checked against Forge's published hash.
fn download_installer(mc: &str, loader: &str, progress: Progress) -> Result<PathBuf> {
    let mut last = String::new();
    // A few old releases repeat the Minecraft version at the end of their name.
    for coordinate in [format!("{mc}-{loader}"), format!("{mc}-{loader}-{mc}")] {
        let url = format!("{MAVEN}/net/minecraftforge/forge/{coordinate}/forge-{coordinate}-installer.jar");
        let target = data::launcher_dir().join("cache").join(format!("forge-{coordinate}-installer.jar"));
        let published = net::get_string(&format!("{url}.sha1")).ok();
        let sha1 = published.as_deref().map(str::trim).filter(|s| s.len() == 40);
        if target.is_file() && sha1.is_some_and(|want| sha1_of(&target).is_some_and(|have| have.eq_ignore_ascii_case(want))) {
            return Ok(target);
        }
        match net::download_checked(&url, &target, Expected { sha1, ..Default::default() }, progress) {
            Ok(()) => return Ok(target),
            Err(e) => last = e,
        }
    }
    Err(format!("Could not download Forge {loader} for Minecraft {mc}: {last}"))
}

fn check_id(json: &Value) -> Result<String> {
    let id = json["id"].as_str().ok_or("The Forge version has no id")?;
    safe(id)?;
    if id.contains(['/', '\\']) {
        return Err(format!("Bad Forge version id: {id}"));
    }
    Ok(id.to_string())
}

fn save_version(inst: &Instance, id: &str, json: &Value) -> Result<()> {
    let path = inst.versions_dir().join(id).join(format!("{id}.json"));
    fs::create_dir_all(path.parent().ok_or("No version folder")?).map_err(err)?;
    fs::write(path, serde_json::to_vec_pretty(json).map_err(err)?).map_err(err)
}

/// Old format: copy the Forge jar into the libraries and write its version json.
fn install_legacy(inst: &Instance, jar: &mut Jar, profile: &Value) -> Result<String> {
    let install = &profile["install"];
    let coordinate = install["path"].as_str().ok_or("Installer profile without a path")?;
    let file = install["filePath"].as_str().ok_or("Installer profile without a file")?;
    extract(jar, file, &library(inst, coordinate)?)?;

    let mut version = profile["versionInfo"].clone();
    if version["inheritsFrom"].as_str().is_none() {
        version["inheritsFrom"] = inst.mc_version.clone().into();
    }
    if let Some(libraries) = version["libraries"].as_array_mut() {
        // Server-only libraries are marked as not needed by the client.
        libraries.retain(|l| l["clientreq"] != false);
        for lib in libraries {
            if let Some(url) = lib["url"].as_str() {
                let url = url.replace("http://files.minecraftforge.net/maven", MAVEN).replace("http://", "https://");
                lib["url"] = url.into();
            }
        }
    }
    let id = check_id(&version)?;
    save_version(inst, &id, &version)?;
    Ok(id)
}

/// New format: fetch the libraries, then run the tools that build the patched game.
fn install_modern(inst: &Instance, jar: &mut Jar, installer: &Path, profile: &Value, java: &Path, progress: Progress) -> Result<String> {
    let version = read_json(jar, profile["json"].as_str().unwrap_or("version.json"))?;
    let id = check_id(&version)?;

    // Files the installer ships itself.
    let bundled: Vec<String> = jar.file_names().filter(|n| n.starts_with("maven/") && !n.ends_with('/')).map(str::to_string).collect();
    for name in bundled {
        let target = inst.libraries_dir().join(safe(&name["maven/".len()..])?);
        extract(jar, &name, &target)?;
    }
    let libraries = [&profile["libraries"], &version["libraries"]];
    for lib in libraries.iter().filter_map(|l| l.as_array()).flatten() {
        let artifact = &lib["downloads"]["artifact"];
        let Some(url) = artifact["url"].as_str().filter(|u| !u.is_empty()) else { continue };
        let target = match artifact["path"].as_str() {
            Some(path) => inst.libraries_dir().join(safe(path)?),
            None => library(inst, lib["name"].as_str().ok_or("Library without a name")?)?,
        };
        game::ensure_file(url, &target, game::expected(artifact), &|_| {})?;
    }

    let work = data::launcher_dir().join("cache").join(format!("forge-work-{}", uuid::Uuid::new_v4().simple()));
    fs::create_dir_all(&work).map_err(err)?;
    let result = run_processors(inst, jar, installer, profile, java, &work, progress);
    let _ = fs::remove_dir_all(&work);
    result?;
    // Written last, so an interrupted install is never taken for a finished one.
    save_version(inst, &id, &version)?;
    Ok(id)
}

fn run_processors(inst: &Instance, jar: &mut Jar, installer: &Path, profile: &Value, java: &Path, work: &Path, progress: Progress) -> Result<()> {
    let mc = &inst.mc_version;
    let text = |p: &Path| p.to_string_lossy().into_owned();
    let mut data = HashMap::new();
    for (key, sides) in profile["data"].as_object().into_iter().flatten() {
        let raw = sides["client"].as_str().unwrap_or_default();
        let value = if raw.starts_with('/') {
            // A file inside the installer.
            let target = work.join(safe(raw)?);
            extract(jar, raw, &target)?;
            text(&target)
        } else {
            resolve(inst, raw, &HashMap::new())?
        };
        data.insert(key.clone(), value);
    }
    data.insert("SIDE".into(), "client".into());
    data.insert("MINECRAFT_JAR".into(), text(&inst.versions_dir().join(mc).join(format!("{mc}.jar"))));
    data.insert("MINECRAFT_VERSION".into(), mc.clone());
    data.insert("ROOT".into(), text(&inst.minecraft_dir()));
    data.insert("INSTALLER".into(), text(installer));
    data.insert("LIBRARY_DIR".into(), text(&inst.libraries_dir()));

    let processors = profile["processors"].as_array().cloned().unwrap_or_default();
    for (i, processor) in processors.iter().enumerate() {
        progress(i as f32 / processors.len() as f32);
        let for_client = processor["sides"].as_array().is_none_or(|s| s.iter().any(|v| v == "client"));
        if !for_client {
            continue;
        }
        let outputs: Vec<(PathBuf, String)> = processor["outputs"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(file, hash)| Ok((PathBuf::from(resolve(inst, file, &data)?), resolve(inst, hash.as_str().unwrap_or_default(), &data)?)))
            .collect::<Result<_>>()?;
        let built = |(file, hash): &(PathBuf, String)| sha1_of(file).is_some_and(|have| have.eq_ignore_ascii_case(hash));
        if !outputs.is_empty() && outputs.iter().all(built) {
            continue;
        }

        let main = library(inst, processor["jar"].as_str().ok_or("Processor without a jar")?)?;
        let mut classpath = vec![text(&main)];
        for coordinate in processor["classpath"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            classpath.push(text(&library(inst, coordinate)?));
        }
        let mut cmd = Command::new(java);
        cmd.arg("-cp").arg(classpath.join(if cfg!(windows) { ";" } else { ":" })).arg(main_class(&main)?).current_dir(work);
        for arg in processor["args"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            cmd.arg(resolve(inst, arg, &data)?);
        }
        // Some steps download files and give up at the first network hiccup.
        const ATTEMPTS: u64 = 4;
        for attempt in 1..=ATTEMPTS {
            let out = game::hide_window(&mut cmd).output().map_err(|e| format!("Could not run Java for Forge: {e}"))?;
            if out.status.success() && outputs.iter().all(built) {
                break;
            }
            if attempt == ATTEMPTS {
                let log = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
                let start = log.char_indices().rev().nth(2500).map_or(0, |(i, _)| i);
                return Err(format!("Forge setup step {} of {} failed ({}).\n{}", i + 1, processors.len(), out.status, &log[start..]));
            }
            std::thread::sleep(std::time::Duration::from_secs(attempt * 3));
        }
    }
    Ok(())
}

pub fn install_forge(inst: &Instance, settings: &Settings, wanted: &str, progress: Progress) -> Result<String> {
    game::ensure_vanilla(inst, progress)?;
    let root = game::load_version(inst, &inst.mc_version)?;
    let java = game::resolve_java(inst, settings, game::required_major(Some(&root), &inst.mc_version), progress)?;
    let loader = if wanted.trim().is_empty() { game::latest_forge(&inst.mc_version)? } else { wanted.trim().to_string() };
    let installer = download_installer(&inst.mc_version, &loader, progress)?;
    let mut jar = open(&installer)?;
    let profile = read_json(&mut jar, "install_profile.json")?;
    let id = if profile["versionInfo"].is_object() {
        install_legacy(inst, &mut jar, &profile)?
    } else {
        install_modern(inst, &mut jar, &installer, &profile, &java, progress)?
    };
    let json = game::load_version(inst, &id)?;
    game::ensure_libraries(inst, &json, progress)?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    fn instance(name: &str) -> (PathBuf, Instance) {
        let root = std::env::temp_dir().join(format!("greenlauncher-forge-{name}-{}", uuid::Uuid::new_v4().simple()));
        let mut inst: Instance = serde_json::from_str(r#"{"id":"f","name":"f","mcVersion":"1.7.10"}"#).unwrap();
        inst.path = root.clone();
        fs::create_dir_all(&root).unwrap();
        (root, inst)
    }

    #[test]
    fn installs_the_old_format() {
        let (root, inst) = instance("legacy");
        let path = root.join("installer.jar");
        let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        zip.start_file("forge-universal.jar", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(b"forge").unwrap();
        zip.finish().unwrap();
        let profile = json!({
            "install": {"path": "net.minecraftforge:forge:1.7.10-x", "filePath": "forge-universal.jar"},
            "versionInfo": {"id": "1.7.10-Forge", "libraries": [
                {"name": "a:b:1", "url": "http://files.minecraftforge.net/maven/"},
                {"name": "a:server:1", "clientreq": false}
            ]}
        });
        let id = install_legacy(&inst, &mut open(&path).unwrap(), &profile).unwrap();
        assert_eq!(fs::read(library(&inst, "net.minecraftforge:forge:1.7.10-x").unwrap()).unwrap(), b"forge");
        let saved: Value = serde_json::from_slice(&fs::read(inst.versions_dir().join(&id).join(format!("{id}.json"))).unwrap()).unwrap();
        assert_eq!(saved["inheritsFrom"], "1.7.10");
        assert_eq!(saved["libraries"], json!([{"name": "a:b:1", "url": "https://maven.minecraftforge.net/"}]));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn resolves_profile_values_and_refuses_escaping_paths() {
        let (root, inst) = instance("resolve");
        let data = HashMap::from([("SIDE".to_string(), "client".to_string())]);
        assert_eq!(resolve(&inst, "--side={SIDE}", &data).unwrap(), "--side=client");
        assert_eq!(resolve(&inst, "'abc'", &data).unwrap(), "abc");
        assert!(resolve(&inst, "[g.h:a:1:c@txt]", &data).unwrap().ends_with("a-1-c.txt"));
        assert!(safe("../x").is_err() && safe("/data/client.lzma").is_ok());
        fs::remove_dir_all(root).unwrap();
    }

    /// Real installs of each installer generation. Downloads and runs Forge's build tools
    /// in a throwaway GREENLAUNCHER_DIR; the game itself is not started.
    #[test]
    #[ignore = "needs the network and a throwaway GREENLAUNCHER_DIR"]
    fn live_forge_installs() {
        let home = PathBuf::from(std::env::var("GREENLAUNCHER_DIR").expect("set GREENLAUNCHER_DIR to an empty folder"));
        for mc in ["1.7.10", "1.12.2", "1.20.1", "1.21.1"] {
            let mut inst: Instance = serde_json::from_str(&format!(r#"{{"id":"{mc}","name":"{mc}","mcVersion":"{mc}","versionId":"{mc}"}}"#)).unwrap();
            inst.path = home.join("instances").join(mc);
            inst.save().unwrap();
            let id = install_forge(&inst, &Settings::default(), "", &|_| {}).unwrap_or_else(|e| panic!("{mc}: {e}"));
            let version = game::load_version(&inst, &id).unwrap();
            for v in game::chain(&inst, &version).unwrap() {
                for lib in v["libraries"].as_array().into_iter().flatten().filter(|l| game::rules_allow(l)) {
                    let only_natives = lib["natives"].is_object() && lib["downloads"]["artifact"].is_null();
                    let file = library(&inst, lib["name"].as_str().unwrap()).unwrap();
                    assert!(only_natives || file.is_file(), "{mc}: missing {}", file.display());
                }
            }
            println!("{mc} installed as {id}");
        }
    }
}
