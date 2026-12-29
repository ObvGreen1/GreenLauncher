use super::*;

/// The asset index of a version, downloaded again if it is damaged.
pub(crate) fn asset_index(inst: &Instance, info: &Value) -> Result<Value> {
    let id = info["id"].as_str().ok_or("Asset index without an id")?;
    let file = inst.assets_dir().join("indexes").join(format!("{id}.json"));
    if expected(info).present(&file) {
        if let Ok(index) = parse_file(&file) {
            return Ok(index);
        }
    }
    let url = info["url"].as_str().ok_or("Asset index without a url")?;
    net::download_checked(url, &file, expected(info), &|_| {})?;
    parse_file(&file)
}

/// Versions before 1.7.3 read sounds by file name instead of from the hashed store.
pub fn legacy_assets_dir(inst: &Instance, version: &Value) -> Option<PathBuf> {
    let chain = chain(inst, version).ok()?;
    let info = chain.iter().find_map(|v| v.get("assetIndex"))?;
    let index = asset_index(inst, info).ok()?;
    if index["map_to_resources"] == true {
        Some(inst.minecraft_dir().join("resources"))
    } else if index["virtual"] == true {
        Some(inst.assets_dir().join("virtual").join(info["id"].as_str()?))
    } else {
        None
    }
}

/// Lays the hashed objects out under their real names.
pub(crate) fn copy_legacy_assets(index: &Value, objects: &Path, dir: &Path) -> Result<()> {
    for (name, object) in index["objects"].as_object().into_iter().flatten() {
        let safe = Path::new(name).components().all(|c| matches!(c, std::path::Component::Normal(_)));
        let Some(hash) = object["hash"].as_str().filter(|h| h.len() == 40 && safe) else { continue };
        let target = dir.join(name);
        let size = object["size"].as_u64();
        if !(Expected { size, ..Default::default() }).present(&target) {
            fs::create_dir_all(target.parent().ok_or("Asset without a folder")?).map_err(err)?;
            // Copied aside first: other instances read this folder too.
            let staged = target.with_extension(format!("copying{}", std::process::id()));
            fs::copy(objects.join(&hash[..2]).join(hash), &staged)
                .and_then(|_| fs::rename(&staged, &target))
                .map_err(|e| format!("{name}: {e}"))?;
        }
    }
    Ok(())
}

pub fn ensure_assets(inst: &Instance, version: &Value, progress: Progress) -> Result<()> {
    let chain_list = chain(inst, version)?;
    let info = chain_list.iter().find_map(|v| v.get("assetIndex")).ok_or("No assetIndex found")?;
    // Reuse what instances downloaded for themselves before assets were shared.
    for other in crate::data::load_instances() {
        shared::adopt_assets(&other.minecraft_dir().join("assets"), &inst.assets_dir());
    }
    let index = asset_index(inst, info)?;
    let objects_dir = inst.assets_dir().join("objects");
    let path_of = |hash: &str| objects_dir.join(&hash[..2]).join(hash);
    let missing: Vec<(String, u64)> = index["objects"]
        .as_object()
        .ok_or("Asset index without objects")?
        .values()
        .filter_map(|o| Some((o["hash"].as_str()?, o["size"].as_u64()?)))
        .filter(|(h, _)| h.len() == 40 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        .filter(|(h, size)| !Expected { size: Some(*size), ..Default::default() }.present(&path_of(h)))
        .map(|(h, size)| (h.to_string(), size))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();

    // One bad file must not stop the rest; only a dead connection ends the run early.
    const GIVE_UP: usize = 20;
    let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let failures: Mutex<Vec<String>> = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= missing.len() || failures.lock().unwrap().len() >= GIVE_UP {
                    break;
                }
                let (hash, size) = &missing[i];
                let url = format!("https://resources.download.minecraft.net/{}/{hash}", &hash[..2]);
                let want = Expected { size: Some(*size), sha1: Some(hash), sha256: None };
                if let Err(e) = net::download_checked(&url, &path_of(hash), want, &|_| {}) {
                    failures.lock().unwrap().push(e);
                }
                let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                progress(n as f32 / missing.len() as f32);
            });
        }
    });
    let failures = failures.into_inner().unwrap();
    if let Some(first) = failures.first() {
        return Err(format!(
            "{} game file(s) could not be downloaded. Check your connection and launch again; finished files are kept.\n\n{first}",
            failures.len()
        ));
    }
    if let Some(dir) = legacy_assets_dir(inst, version) {
        copy_legacy_assets(&index, &objects_dir, &dir)?;
    }
    Ok(())
}

/// Plain text output, which the console can show, instead of Mojang's XML events.
pub(crate) fn readable_log_config(xml: &str) -> String {
    let plain = r#"<PatternLayout pattern="[%d{HH:mm:ss}] [%t/%level]: %msg{nolookups}%n"/>"#;
    ["<XMLLayout />", "<XMLLayout/>", "<LegacyXMLLayout />", "<LegacyXMLLayout/>"].iter().fold(xml.to_string(), |x, tag| x.replace(tag, plain))
}

/// Mojang's logging setup, which closes the Log4Shell hole in old versions.
/// Returns the Java argument that selects it, or None for versions without one.
pub fn log_config(inst: &Instance, root: &Value) -> Result<Option<String>> {
    let client = &root["logging"]["client"];
    let file = &client["file"];
    let (Some(argument), Some(url), Some(id)) = (client["argument"].as_str(), file["url"].as_str(), file["id"].as_str()) else {
        return Ok(None);
    };
    if id.contains(['/', '\\']) || id.contains("..") {
        return Err(format!("Bad log config name: {id}"));
    }
    let dir = inst.assets_dir().join("log_configs");
    let original = dir.join(id);
    ensure_file(url, &original, expected(file), &|_| {})?;
    let adjusted = dir.join(format!("greenlauncher-{id}"));
    write_atomic(&adjusted, readable_log_config(&fs::read_to_string(&original).map_err(err)?).as_bytes())?;
    Ok(Some(argument.replace("${path}", &adjusted.to_string_lossy())))
}
