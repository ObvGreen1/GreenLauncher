use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp(name: &str) -> PathBuf {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("greenlauncher-test-{name}-{stamp}"));
    fs::create_dir_all(&dir).unwrap();
    dir
}

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn fixture(root: &Path) -> PathBuf {
    let from = root.join("old");
    fs::create_dir_all(from.join("instances/My Instance/minecraft/versions/1.21")).unwrap();
    fs::create_dir_all(from.join("runtimes/java-21/bin")).unwrap();
    fs::create_dir_all(from.join("logs")).unwrap();
    fs::create_dir_all(from.join("cache")).unwrap();
    fs::write(from.join("instances/My Instance/instance.json"),
        r#"{"id":"abc","name":"My Instance","javaPathOverride":"OLD\\runtimes\\java-21\\bin\\java.exe"}"#.replace("OLD", &from.to_string_lossy().replace('\\', "\\\\"))).unwrap();
    let mc = from.join("instances").join("My Instance").join("minecraft");
    fs::write(mc.join("launcher_profiles.json"),
        format!(r#"{{"profiles":{{"last":"{}"}}}}"#, mc.to_string_lossy().replace('\\', "\\\\"))).unwrap();
    fs::write(from.join("instances/My Instance/minecraft/versions/1.21/1.21.json"), r#"{"id":"1.21"}"#).unwrap();
    fs::write(from.join("runtimes/java-21/bin/java.exe"), b"fake java").unwrap();
    fs::write(from.join("accounts.json"), r#"[{"type":"offline"}]"#).unwrap();
    let java = from.join("runtimes").join("java-21").join("bin").join("java.exe");
    fs::write(from.join("settings.json"),
        format!(r#"{{"defaultJavaPath":"{}"}}"#, java.to_string_lossy().replace('\\', "\\\\"))).unwrap();
    fs::write(from.join("logs/game.log"), format!("java: {}\n", from.display())).unwrap();
    fs::write(from.join("cache/forge-installer.jar"), b"cache").unwrap();
    fs::write(root.join("location.json"), r#"{"path":"OLD"}"#.replace("OLD", &from.to_string_lossy().replace('\\', "\\\\"))).unwrap();
    from
}

#[test]
fn pointer_roundtrip() {
    let t = Temp(temp("pointer"));
    let target = t.0.join("Games\\GreenLauncher");
    assert_eq!(read_pointer(&t.0).unwrap(), None);
    write_pointer(&t.0, &target).unwrap();
    assert_eq!(read_pointer(&t.0).unwrap(), Some(target.clone()));
    remove_pointer(&t.0).unwrap();
    assert_eq!(read_pointer(&t.0).unwrap(), None);
}

#[test]
fn refuses_bad_targets() {
    let t = Temp(temp("validate"));
    let from = fixture(&t.0);
    let to = t.0.join("new");
    assert!(validate_target(&from, &from, true, false).is_err());
    assert!(validate_target(&from, &to, true, true).is_err());
    assert!(validate_target(&from, &from.join("nested"), true, false).is_err());
    assert!(validate_target(&from.join("nested"), &from, true, false).is_err());
    fs::create_dir_all(to.join("instances")).unwrap();
    assert!(validate_target(&from, &to, true, false).is_err());
    assert!(validate_target(&from, &to, false, false).is_ok());
}

#[test]
fn moves_data_across_roots_and_rewrites_paths() {
    let t = Temp(temp("move"));
    let from = fixture(&t.0);
    let to = t.0.join("new");
    fs::create_dir_all(&to).unwrap();
    fs::write(to.join("my notes.txt"), b"user file").unwrap();

    assert!(move_data(&from, &to).unwrap().is_empty());

    assert!(to.join("instances/My Instance/instance.json").is_file());
    assert!(to.join("runtimes/java-21/bin/java.exe").is_file());
    assert!(to.join("accounts.json").is_file());
    assert!(to.join("settings.json").is_file());
    assert!(to.join("logs/game.log").is_file());
    assert_eq!(fs::read_to_string(to.join("my notes.txt")).unwrap(), "user file");
    assert!(t.0.join("location.json").is_file()); // pointer in default folder is untouched

    for item in OWN_ITEMS {
        assert!(!from.join(item).exists(), "{item} should have been removed");
    }
    assert!(from.join("cache/forge-installer.jar").is_file()); // unrelated launcher item left alone

    let escaped = |p: &Path| p.to_string_lossy().replace('\\', "/").replace('/', "\\\\");
    let java = to.join("runtimes").join("java-21").join("bin").join("java.exe");
    let settings = fs::read_to_string(to.join("settings.json")).unwrap();
    assert!(settings.contains(&escaped(&java)), "{settings}");
    assert!(!settings.contains(&escaped(&from)));
    let inst = fs::read_to_string(to.join("instances/My Instance/instance.json")).unwrap();
    assert!(inst.contains(&escaped(&java)), "{inst}");
    let profiles = fs::read_to_string(to.join("instances/My Instance/minecraft/launcher_profiles.json")).unwrap();
    assert!(profiles.contains(&escaped(&to.join("instances").join("My Instance").join("minecraft"))), "{profiles}");
    let log = fs::read_to_string(to.join("logs/game.log")).unwrap();
    assert!(log.contains(&to.display().to_string()));
}

#[test]
fn failed_copy_keeps_old_data_and_cleans_target() {
    let t = Temp(temp("failcopy"));
    let from = fixture(&t.0);
    let to = t.0.join("new");
    fs::create_dir_all(&to).unwrap();
    // A file where a launcher folder should go makes copying fail partway through.
    fs::write(to.join("runtimes"), b"blocker").unwrap();
    // move_data refuses this up front as a conflicting target.
    assert!(move_data(&from, &to).is_err());
    assert!(from.join("instances/My Instance/instance.json").is_file());
    assert_eq!(fs::read(to.join("runtimes")).unwrap(), b"blocker");

    let before = fs::read_to_string(from.join("settings.json")).unwrap();
    assert!(copy_all(&from, &to).is_err());
    assert_eq!(fs::read_to_string(from.join("settings.json")).unwrap(), before);
    assert!(from.join("instances/My Instance/instance.json").is_file());
    assert!(from.join("runtimes/java-21/bin/java.exe").is_file());
    // Every recorded item, including the one that failed partway, is cleaned up.
    assert!(!to.join("instances").exists());
    assert!(!to.join("runtimes").exists());
}

#[test]
fn partial_item_copy_is_cleaned_up() {
    let t = Temp(temp("partial"));
    let from = fixture(&t.0);
    let to = t.0.join("new");
    fs::create_dir_all(&to).unwrap();
    // Copying `instances` starts successfully, then hits a conflicting file deep inside.
    fs::create_dir_all(to.join("instances/My Instance/minecraft")).unwrap();
    fs::write(to.join("instances/My Instance/minecraft/versions"), b"blocker").unwrap();

    assert!(copy_all(&from, &to).is_err());
    assert!(!to.join("instances").exists());
    assert!(from.join("instances/My Instance/instance.json").is_file());
    assert_eq!(read_pointer(&t.0).unwrap(), Some(from.clone()));
}

#[test]
fn failed_old_item_removal_keeps_new_data() {
    let t = Temp(temp("locked"));
    let from = fixture(&t.0);
    let to = t.0.join("new");
    fs::create_dir_all(&to).unwrap();
    let copied = copy_all(&from, &to).unwrap();

    let leftovers = delete_items_with(&from, &copied, |p| {
        if p.file_name().is_some_and(|n| n == "runtimes") {
            Err(io::Error::new(io::ErrorKind::PermissionDenied, "locked file"))
        } else {
            remove_tree(p)
        }
    });
    assert_eq!(leftovers, ["runtimes"]);
    // New data is never deleted, and the old item that could not be removed stays intact.
    assert!(to.join("runtimes/java-21/bin/java.exe").is_file());
    assert!(to.join("instances/My Instance/instance.json").is_file());
    assert!(from.join("runtimes/java-21/bin/java.exe").is_file());
    assert!(!from.join("instances").exists());
    assert!(!from.join("settings.json").exists());
}

#[test]
fn pointer_write_failure_cleans_copies_and_keeps_old_data() {
    let t = Temp(temp("ptrfail"));
    let from = fixture(&t.0);
    let to = t.0.join("new");
    // Make write_pointer fail by blocking its temporary file with a directory.
    fs::create_dir_all(t.0.join("location.json.tmp")).unwrap();
    let before = fs::read_to_string(from.join("settings.json")).unwrap();

    let err = change_location_in(&t.0, &from, Some(to.clone()), true, false, false).unwrap_err();
    assert!(err.contains("pointer"), "{err}");
    assert_eq!(fs::read_to_string(from.join("settings.json")).unwrap(), before);
    assert!(from.join("instances/My Instance/instance.json").is_file());
    assert!(!to.join("instances").exists());
    assert!(!to.join("settings.json").exists());
    assert_eq!(read_pointer(&t.0).unwrap(), Some(from.clone()));
}

#[test]
fn switches_back_to_folder_with_existing_data() {
    let t = Temp(temp("switchback"));
    let default = t.0.join("default");
    let custom = t.0.join("custom");
    fs::create_dir_all(default.join("instances/Old")).unwrap();
    fs::write(default.join("settings.json"), r#"{"memoryMB":2048}"#).unwrap();
    fs::create_dir_all(custom.join("instances/Custom")).unwrap();
    fs::write(custom.join("settings.json"), r#"{"memoryMB":4096}"#).unwrap();
    write_pointer(&default, &custom).unwrap();

    assert!(has_conflicts(&default));
    assert!(validate_target(&custom, &default, true, false).is_err());
    assert!(validate_target(&custom, &default, false, false).is_ok());

    let (active, leftovers) = change_location_in(&default, &custom, None, false, false, false).unwrap();
    assert!(leftovers.is_empty());
    assert_eq!(active, default);
    assert_eq!(read_pointer(&default).unwrap(), None);
    assert!(default.join("instances/Old").is_dir());
    assert!(custom.join("instances/Custom").is_dir());

    let (active, _) = change_location_in(&default, &default, Some(custom.clone()), false, false, false).unwrap();
    assert_eq!(active, custom);
    assert_eq!(read_pointer(&default).unwrap(), Some(custom));
}

#[test]
fn pointer_is_written_before_deleting_old_items() {
    let t = Temp(temp("order"));
    let from = fixture(&t.0);
    let to = t.0.join("new");
    // The pointer is written before old items are removed; leftovers are warnings only.
    let (active, leftovers) = change_location_in(&t.0, &from, Some(to.clone()), true, false, false).unwrap();
    assert!(leftovers.is_empty());
    assert_eq!(active, to);
    assert_eq!(read_pointer(&t.0).unwrap(), Some(to.clone()));
    assert!(to.join("instances/My Instance/instance.json").is_file());
    for item in OWN_ITEMS {
        assert!(!from.join(item).exists(), "{item} should have been removed");
    }
}

#[test]
fn moving_data_leaves_chosen_folders_where_they_are() {
    let tmp = Temp(temp("linked"));
    let (from, to, shared) = (tmp.0.join("from"), tmp.0.join("to"), tmp.0.join("shared"));
    fs::create_dir_all(from.join("instances/a/minecraft")).unwrap();
    fs::create_dir_all(&shared).unwrap();
    fs::create_dir_all(&to).unwrap();
    fs::write(shared.join("keep.jar"), b"keep").unwrap();
    let mut inst: crate::data::Instance = serde_json::from_str(r#"{"id":"a","name":"a"}"#).unwrap();
    inst.path = from.join("instances/a");
    inst.save().unwrap();
    crate::folders::choose(&mut inst, "mods", &shared).unwrap();

    let copied = copy_all(&from, &to).unwrap();
    assert!(delete_old_items(&from, &copied).is_empty());
    assert!(shared.join("keep.jar").is_file());
    assert!(!to.join("instances/a/minecraft/mods").exists());
    inst.path = to.join("instances/a");
    crate::folders::ensure_links(&inst).unwrap();
    assert!(to.join("instances/a/minecraft/mods/keep.jar").is_file());
}

#[test]
fn path_replacement_respects_boundaries() {
    let old = Path::new(r"C:\Users\Me\GreenLauncher");
    let new = Path::new(r"D:\Games\GreenLauncher");
    let input = r#"{"a":"C:\\Users\\Me\\GreenLauncher\\runtimes","b":"C:\\Users\\Me\\GreenLauncher2","c":"C:/Users/Me/GreenLauncher/logs"}"#;
    let out = replace_path_prefixes(input, old, new);
    assert!(out.contains(r"D:\\Games\\GreenLauncher\\runtimes"));
    assert!(out.contains(r"C:\\Users\\Me\\GreenLauncher2"));
    assert!(out.contains("D:/Games/GreenLauncher/logs"));
}
