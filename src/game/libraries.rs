use super::*;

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
pub(crate) fn library_url(lib: &Value, path: &str) -> Option<String> {
    if let Some(downloads) = lib.get("downloads") {
        // No artifact: natives only. Empty url: produced locally by the Forge installer.
        return downloads["artifact"]["url"].as_str().filter(|u| !u.is_empty()).map(str::to_string);
    }
    let base = lib["url"].as_str().unwrap_or("https://libraries.minecraft.net/");
    Some(format!("{}/{path}", base.trim_end_matches('/')))
}

pub(crate) fn natives_classifier(lib: &Value) -> Option<String> {
    Some(lib["natives"]["windows"].as_str()?.replace("${arch}", "64"))
}

pub(crate) fn extract_natives(jar: &Path, dir: &Path) -> Result<()> {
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
            if let Some(url) = library_url(lib, &path) {
                ensure_file(&url, &target, expected(&lib["downloads"]["artifact"]), &|_| {})?;
            }
            if let Some(cls) = natives_classifier(lib) {
                // Old style: a separate natives jar listed on the library.
                let path = maven_path(name, Some(&cls))?;
                let jar = inst.libraries_dir().join(&path);
                let info = &lib["downloads"]["classifiers"][cls.as_str()];
                let url = info["url"].as_str().map_or_else(|| format!("https://libraries.minecraft.net/{path}"), str::to_string);
                ensure_file(&url, &jar, expected(info), &|_| {})?;
                extract_natives(&jar, &inst.natives_dir())?;
            } else if classifier(name) == Some("natives-windows") && target.exists() {
                // New style (1.19+): the library itself is the x64 natives jar.
                extract_natives(&target, &inst.natives_dir())?;
            }
        }
    }
    Ok(())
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
        let staged = jar.with_extension("copying");
        if fs::copy(&vanilla, &staged).and_then(|_| fs::rename(&staged, &jar)).is_err() {
            jar = vanilla;
        }
    }
    if jar.exists() {
        entries.push(jar.to_string_lossy().into_owned());
    }
    Ok(entries.join(";"))
}
