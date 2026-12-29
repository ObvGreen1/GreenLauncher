use super::*;

pub fn load_instances_in(instances: &Path) -> Vec<Instance> {
    let Ok(entries) = fs::read_dir(instances) else { return Vec::new() };
    let mut out: Vec<Instance> = entries
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let mut inst = read_json::<Instance>(&e.path().join("instance.json"))?;
            inst.path = e.path();
            Some(inst)
        })
        .filter(|i| !i.id.is_empty())
        .collect();
    out.sort_by_key(|i| i.name.to_lowercase());
    out
}

pub fn load_instances() -> Vec<Instance> {
    load_instances_in(&instances_dir())
}

/// Renames old UUID-named instance folders to their sanitized instance names.
/// Non-UUID folders are never touched, so running this twice changes nothing and
/// a folder that cannot be renamed (e.g. in use) keeps working under its old name.
pub fn migrate_uuid_folders(instances: &Path) {
    let Ok(entries) = fs::read_dir(instances) else { return };
    let paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    for path in paths {
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
        if uuid::Uuid::parse_str(name).is_err() {
            continue;
        }
        let Some(inst) = read_json::<Instance>(&path.join("instance.json")) else { continue };
        let target_name = unique_folder_name(instances, &inst.name);
        if name.eq_ignore_ascii_case(&target_name) {
            continue;
        }
        let target = instances.join(target_name);
        if fs::rename(&path, &target).is_ok() {
            let _ = rewrite_tree(&target, &path, &target);
        }
    }
}

pub fn migrate_instance_folders() {
    migrate_uuid_folders(&instances_dir());
}
