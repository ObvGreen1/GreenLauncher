use super::*;

pub fn required_major(root: Option<&Value>, mc_version: &str) -> u32 {
    if let Some(major) = root.and_then(|r| r["javaVersion"]["majorVersion"].as_u64()) {
        return major as u32;
    }
    let first = mc_version.split(['.', '-', 'w']).next().and_then(|p| p.parse::<u32>().ok());
    if let Some(year) = first.filter(|first| *first > 1) {
        return if year >= 26 { 25 } else { 21 };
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

pub(crate) fn find_java(dir: &Path) -> Option<PathBuf> {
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

pub(crate) fn unzip(archive: &Path, dir: &Path) -> Result<()> {
    let mut zip = zip::ZipArchive::new(fs::File::open(archive).map_err(err)?).map_err(err)?;
    zip.extract(dir).map_err(err)
}

/// java.exe from the override path, or a JRE downloaded from Adoptium.
/// The major version `java -version` reports: `"1.8.0_402"` is 8, `"17.0.2"` is 17.
pub(crate) fn java_version_of(output: &str) -> Option<u32> {
    let quoted = output.split("version \"").nth(1)?.split('"').next()?;
    let mut parts = quoted.split(['.', '_', '-', '+']).map(|p| p.parse::<u32>().ok());
    match parts.next()?? {
        1 => parts.next()?,
        major => Some(major),
    }
}

/// Explains a Java that cannot run this game, rather than letting the game crash on it.
pub(crate) fn check_java(java: PathBuf, major: u32) -> Result<PathBuf> {
    let mut cmd = Command::new(&java);
    cmd.arg("-version");
    let found = hide_window(&mut cmd).output().ok().and_then(|o| java_version_of(&String::from_utf8_lossy(&o.stderr)));
    match found {
        // Java 8 era games and their mod loaders break on newer Java.
        Some(found) if found < major || (major == 8 && found > 8) => Err(format!(
            "The chosen Java is version {found}, but this Minecraft needs Java {major}. Clear the Java path to have the right one downloaded."
        )),
        _ => Ok(java),
    }
}

pub fn resolve_java(inst: &Instance, settings: &Settings, major: u32, progress: Progress) -> Result<PathBuf> {
    let custom = if inst.java_path_override.trim().is_empty() {
        settings.default_java_path.trim()
    } else {
        inst.java_path_override.trim()
    };
    if !custom.is_empty() {
        let in_home = Path::new(custom).join("bin").join("java.exe");
        if in_home.is_file() {
            return check_java(in_home, major);
        }
        if Path::new(custom).is_file() {
            return check_java(custom.into(), major);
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
    let checksum = meta[0]["binary"]["package"]["checksum"].as_str();
    net::download_checked(link, &archive, Expected { sha256: checksum, ..Default::default() }, progress)?;
    unzip(&archive, &dir)?;
    fs::write(&marker, "").map_err(err)?;
    let _ = fs::remove_file(&archive);
    let exe = find_java(&dir).ok_or("JRE extraction failed - no java.exe found")?;
    FOUND.get_or_init(|| RwLock::new(HashMap::new())).write().unwrap().insert(dir, exe.clone());
    Ok(exe)
}
