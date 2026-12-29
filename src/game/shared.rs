//! Game assets are named after their contents, so all instances share one copy.

use super::*;

/// Moves `from`'s files into `to`. A file already there with the same size is a duplicate
/// and is removed; one that differs is left where it was. Nothing is followed through links.
fn merge_files(from: &Path, to: &Path) {
    let Ok(entries) = fs::read_dir(from) else { return };
    for entry in entries.flatten() {
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            merge_files(&source, &target);
            // Succeeds only once everything inside has been moved out.
            let _ = fs::remove_dir(&source);
        } else if kind.is_file() {
            match fs::metadata(&target) {
                Err(_) => {
                    if fs::create_dir_all(to).is_ok() {
                        // A file in use stays behind and is simply downloaded again.
                        let _ = fs::rename(&source, &target);
                    }
                }
                Ok(there) => {
                    if entry.metadata().is_ok_and(|here| here.len() == there.len()) {
                        let _ = fs::remove_file(&source);
                    }
                }
            }
        }
    }
}

/// Moves the assets an instance kept for itself (before they were shared) into `shared`.
pub(crate) fn adopt_assets(own: &Path, shared: &Path) {
    if fs::symlink_metadata(own).map_or(true, |m| m.file_type().is_symlink()) {
        return;
    }
    for part in ["objects", "indexes", "log_configs"] {
        let from = own.join(part);
        if fs::symlink_metadata(&from).is_ok_and(|m| m.is_dir()) {
            merge_files(&from, &shared.join(part));
            let _ = fs::remove_dir(&from);
        }
    }
    let _ = fs::remove_dir(own);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adopts_instance_assets_without_losing_any() {
        let root = std::env::temp_dir().join(format!("greenlauncher-shared-{}", uuid::Uuid::new_v4().simple()));
        let (own, shared) = (root.join("own"), root.join("shared"));
        let put = |base: &Path, name: &str, body: &str| {
            fs::create_dir_all(base.join(name).parent().unwrap()).unwrap();
            fs::write(base.join(name), body).unwrap();
        };
        put(&own, "objects/aa/new", "new");
        put(&own, "objects/aa/same", "same");
        put(&own, "objects/bb/differs", "long version");
        put(&own, "indexes/17.json", "{}");
        put(&own, "skins/keep", "skin");
        put(&shared, "objects/aa/same", "same");
        put(&shared, "objects/bb/differs", "short");

        adopt_assets(&own, &shared);
        assert_eq!(fs::read_to_string(shared.join("objects/aa/new")).unwrap(), "new");
        assert!(shared.join("indexes/17.json").is_file() && !own.join("indexes").exists());
        assert!(!own.join("objects/aa").exists(), "moved and duplicate files are gone");
        assert!(own.join("objects/bb/differs").is_file() && own.join("skins/keep").is_file());
        assert_eq!(fs::read_to_string(shared.join("objects/bb/differs")).unwrap(), "short");
        fs::remove_dir_all(root).unwrap();
    }
}
