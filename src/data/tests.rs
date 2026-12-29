use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

struct Temp(PathBuf);
fn temp(name: &str) -> Temp {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("greenlauncher-data-{name}-{stamp}"));
    fs::create_dir_all(&dir).unwrap();
    Temp(dir)
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_instance(dir: &Path, name: &str) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    let inst = Instance { id: id.clone(), name: name.into(), ..Default::default() };
    fs::create_dir_all(dir).unwrap();
    write_json(&dir.join("instance.json"), &inst).unwrap();
    id
}

#[test]
fn offline_uuid_matches_java() {
    // Known vanilla offline UUID for "Notch".
    assert_eq!(offline_uuid("Notch"), "b50ad385829d3141a2167e7d7539ba7f");
}

#[test]
fn rejects_bad_usernames() {
    let mut accounts = Vec::new();
    assert!(add_offline(&mut accounts, "  ").is_err());
    assert!(add_offline(&mut accounts, "ThisNameIsWayTooLong").is_err());
    assert!(accounts.is_empty());
}

#[test]
fn reads_java_json() {
    let i: Instance = serde_json::from_str(r#"{"id":"a","mcVersion":"1.20.1","loader":"FABRIC","playtimeSeconds":5}"#).unwrap();
    assert_eq!((i.mc_version.as_str(), i.loader, i.playtime_seconds), ("1.20.1", Loader::Fabric, 5));
    let s: Settings = serde_json::from_str(r#"{"memoryMB":2048,"proxy":{"type":"SOCKS5","port":9}}"#).unwrap();
    assert_eq!((s.memory_mb, s.proxy.kind, s.proxy.port), (2048, ProxyType::Socks5, 9));
}

#[test]
fn instance_overrides_replace_only_what_they_set() {
    let global = Settings { memory_mb: 4096, custom_java_args: "-Dglobal".into(), ..Default::default() };
    let mut o = Overrides { memory: Some(Memory { min: 1024, max: 8192 }), ..Default::default() };
    let s = global.for_instance(&o);
    assert_eq!((s.min_memory_mb, s.memory_mb, s.custom_java_args.as_str()), (1024, 8192, "-Dglobal"));

    o.behaviour = Some(Behaviour { close_on_quit: true, ..global.behaviour() });
    let back: Overrides = serde_json::from_str(&serde_json::to_string(&o).unwrap()).unwrap();
    assert_eq!(back, o);
    // instance.json files written before overrides existed still load.
    let old: Instance = serde_json::from_str(r#"{"id":"a","name":"b"}"#).unwrap();
    assert_eq!(old.overrides, Overrides::default());
}

#[test]
fn sanitizes_windows_folder_names() {
    assert_eq!(sanitize_folder_name("26.3"), "26.3");
    assert_eq!(sanitize_folder_name("A<B>:C\"D/E\\F|G?H*I;J!K"), "A_B__C_D_E_F_G_H_I_J_K");
    assert_eq!(sanitize_folder_name("  My Instance.  "), "My Instance");
    assert_eq!(sanitize_folder_name("..."), "Instance");
    assert_eq!(sanitize_folder_name(""), "Instance");
    assert_eq!(sanitize_folder_name("CON"), "_CON");
    assert_eq!(sanitize_folder_name("nul.txt"), "_nul.txt");
    assert_eq!(sanitize_folder_name("com1"), "_com1");
    assert_eq!(sanitize_folder_name("LPT9"), "_LPT9");
    assert_eq!(sanitize_folder_name("COM¹"), "_COM¹");
    assert_eq!(sanitize_folder_name("ordinary"), "ordinary");
    assert!(sanitize_folder_name(&"x".repeat(500)).chars().count() <= MAX_FOLDER_NAME);
    assert_eq!(sanitize_folder_name(&format!("{}.", "a".repeat(MAX_FOLDER_NAME + 3))).len(), MAX_FOLDER_NAME);
    assert!(!sanitize_folder_name("a\0b\nc").contains(['\0', '\n']));
}

#[test]
fn avoids_case_insensitive_duplicates() {
    let t = temp("duplicates");
    let dir = &t.0;
    assert_eq!(unique_folder_name(dir, "My Instance"), "My Instance");
    fs::create_dir_all(dir.join("My Instance")).unwrap();
    assert_eq!(unique_folder_name(dir, "my instance"), "My Instance (2)");
    fs::create_dir_all(dir.join("MY INSTANCE (2)")).unwrap();
    assert_eq!(unique_folder_name(dir, "My Instance"), "My Instance (3)");
    let dir2 = allocate_instance_dir(dir, "My Instance").unwrap();
    assert_eq!(dir2.file_name().unwrap(), "My Instance (3)");
}

#[test]
fn migrates_uuid_folders_idempotently() {
    let t = temp("migrate");
    let dir = &t.0;
    let uuid = uuid::Uuid::new_v4().to_string();
    let old = dir.join(&uuid);
    let id = write_instance(&old, "Survival: 1.21!");
    fs::create_dir_all(old.join("minecraft")).unwrap();
    fs::write(old.join("minecraft/launcher_profiles.json"),
        format!(r#"{{"gameDir":"{}"}}"#, old.join("minecraft").to_string_lossy().replace('\\', "\\\\"))).unwrap();

    migrate_uuid_folders(dir);

    let expected = dir.join("Survival_ 1.21_");
    assert!(expected.is_dir());
    assert!(!old.exists());
    let loaded = load_instances_in(dir);
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].id, id);
    assert_eq!(loaded[0].dir(), expected);
    let profiles = fs::read_to_string(expected.join("minecraft/launcher_profiles.json")).unwrap();
    assert!(profiles.contains(&expected.join("minecraft").to_string_lossy().replace('\\', "\\\\")));

    // Second run changes nothing.
    migrate_uuid_folders(dir);
    assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
    assert!(expected.is_dir());
}

#[test]
fn duplicate_names_stay_separate_on_migration() {
    let t = temp("migrate-dup");
    let dir = &t.0;
    let id1 = write_instance(&dir.join(uuid::Uuid::new_v4().to_string()), "Same");
    let id2 = write_instance(&dir.join(uuid::Uuid::new_v4().to_string()), "same");
    migrate_uuid_folders(dir);
    let loaded = load_instances_in(dir);
    assert_eq!(loaded.len(), 2);
    let mut names: Vec<String> = loaded.iter().map(|i| i.dir().file_name().unwrap().to_string_lossy().to_lowercase()).collect();
    names.sort();
    assert_eq!(names, ["same", "same (2)"]);
    assert!(loaded.iter().any(|i| i.id == id1));
    assert!(loaded.iter().any(|i| i.id == id2));
    migrate_uuid_folders(dir);
    assert_eq!(load_instances_in(dir).len(), 2);
}

#[test]
fn renaming_moves_the_folder_without_clashing() {
    let tmp = temp("rename");
    let root: &Path = &tmp.0;
    write_instance(&root.join("A"), "A");
    write_instance(&root.join("Taken"), "Taken");
    let mut a = load_instances_in(root).into_iter().find(|i| i.name == "A").unwrap();
    let id = a.id.clone();
    a.rename("a").unwrap();
    assert_eq!(a.path.file_name().unwrap(), "a");
    a.rename("taken").unwrap();
    assert_eq!((a.name.as_str(), a.id.as_str()), ("taken", id.as_str()));
    assert!(a.path.join("instance.json").is_file() && a.path != root.join("Taken"));
    assert!(a.rename("  ").is_err());
}

#[test]
fn delete_only_removes_its_own_folder() {
    let t = temp("delete");
    let dir = &t.0;
    let folder = allocate_instance_dir(dir, "My Instance").unwrap();
    let id = write_instance(&folder, "My Instance");
    fs::write(dir.join("unrelated.txt"), b"keep").unwrap();
    fs::create_dir_all(dir.join("Other Instance")).unwrap();

    let loaded = load_instances_in(dir).into_iter().find(|i| i.id == id).unwrap();
    loaded.delete_from(dir).unwrap();
    assert!(!folder.exists());
    assert!(dir.join("Other Instance").is_dir());
    assert!(dir.join("unrelated.txt").is_file());

    // A forged path pointing at another instance's folder is refused.
    let mut forged = loaded.clone();
    forged.path = dir.join("Other Instance");
    assert!(forged.delete_from(dir).is_err());
    assert!(dir.join("Other Instance").is_dir());
    // An empty path never deletes a folder guessed from the id.
    let mut no_path = loaded.clone();
    no_path.path.clear();
    assert!(no_path.delete_from(dir).is_err());
}

#[test]
fn failed_create_removes_only_its_own_allocated_folder() {
    let t = temp("failed-create");
    let dir = &t.0;
    let mut inst = Instance::new();
    inst.name = "26.3".into();
    inst.path = allocate_instance_dir(dir, &inst.name).unwrap();
    fs::create_dir_all(inst.path.join("minecraft/versions")).unwrap();
    fs::write(inst.path.join("minecraft/versions/26.3.jar"), b"partial download").unwrap();
    write_instance(&dir.join("Existing"), "Existing");
    fs::write(dir.join("unrelated.txt"), b"keep").unwrap();

    // delete() refuses because instance.json was never saved, but remove_allocated_from works.
    assert!(inst.delete_from(dir).is_err());
    inst.remove_allocated_from(dir).unwrap();
    assert!(!inst.path.exists());
    assert!(dir.join("Existing/instance.json").is_file());
    assert!(dir.join("unrelated.txt").is_file());

    // A forged path outside the instances folder is refused.
    let mut forged = inst.clone();
    forged.path = dir.join("Existing");
    assert!(forged.remove_allocated_from(dir).is_err());
    assert!(dir.join("Existing").is_dir());
}
