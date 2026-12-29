use super::*;

pub fn has_conflicts(dir: &Path) -> bool {
    OWN_ITEMS.iter().any(|item| fs::symlink_metadata(dir.join(item)).is_ok())
}

pub(crate) fn remove_tree(path: &Path) -> io::Result<()> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if meta.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

pub(crate) fn copy_tree(src: &Path, dst: &Path) -> io::Result<()> {
    // Links to chosen folders are not data of ours; they are made again before a launch.
    if crate::folders::is_managed_link(src) {
        return Ok(());
    }
    let meta = fs::symlink_metadata(src)?;
    if meta.file_type().is_symlink() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("symlink not supported: {}", src.display())));
    }
    if meta.is_dir() {
        fs::create_dir_all(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            copy_tree(&entry.path(), &dst.join(entry.file_name()))?;
        }
        Ok(())
    } else if meta.is_file() {
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(src, dst)?;
        Ok(())
    } else {
        Err(io::Error::new(io::ErrorKind::InvalidInput, format!("unsupported file: {}", src.display())))
    }
}

pub(crate) fn same_bytes(a: &Path, b: &Path) -> Result<(), String> {
    let (mut left, mut right) = (
        fs::File::open(a).map_err(|e| format!("{}: {e}", a.display()))?,
        fs::File::open(b).map_err(|e| format!("{}: {e}", b.display()))?,
    );
    let (mut buf_a, mut buf_b) = (vec![0u8; 64 * 1024], vec![0u8; 64 * 1024]);
    loop {
        let n = left.read(&mut buf_a).map_err(|e| e.to_string())?;
        let m = right.read(&mut buf_b).map_err(|e| e.to_string())?;
        if n != m || buf_a[..n] != buf_b[..m] {
            return Err(format!("{} differs from {}", b.display(), a.display()));
        }
        if n == 0 {
            return Ok(());
        }
    }
}

pub(crate) fn verify_tree(src: &Path, dst: &Path) -> Result<(), String> {
    let a = fs::symlink_metadata(src).map_err(|e| format!("{}: {e}", src.display()))?;
    let b = fs::symlink_metadata(dst).map_err(|e| format!("{}: {e}", dst.display()))?;
    if a.is_dir() != b.is_dir() {
        return Err(format!("{} does not match {}", dst.display(), src.display()));
    }
    if a.is_dir() {
        let names = |dir: &Path| -> Result<BTreeSet<String>, String> {
            Ok(fs::read_dir(dir)
                .map_err(|e| format!("{}: {e}", dir.display()))?
                .flatten()
                .filter(|e| !crate::folders::is_managed_link(&e.path()))
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect())
        };
        let (left, right) = (names(src)?, names(dst)?);
        if left != right {
            return Err(format!("{} does not contain the same files as {}", dst.display(), src.display()));
        }
        for name in left {
            verify_tree(&src.join(&name), &dst.join(&name))?;
        }
        Ok(())
    } else {
        same_bytes(src, dst)
    }
}

pub(crate) fn cleanup_copied(copied: &[(&'static str, PathBuf)]) {
    for (_, dst) in copied {
        let _ = remove_tree(dst);
    }
}

pub(crate) type CopiedItems = Vec<(&'static str, PathBuf)>;

/// Copies and verifies all own items and rewrites stored paths in the copies.
/// Each item is recorded *before* copying so a partially copied item is cleaned up too.
/// Cleans up all of its own copies on any failure.
pub(crate) fn copy_all(from: &Path, to: &Path) -> Result<CopiedItems, String> {
    let mut copied: CopiedItems = Vec::new();
    let result = (|| -> Result<(), String> {
        for item in OWN_ITEMS {
            let src = from.join(item);
            if fs::symlink_metadata(&src).is_err() {
                continue;
            }
            let dst = to.join(item);
            // Targets were checked to be conflict-free, so anything created here is ours.
            copied.push((item, dst.clone()));
            copy_tree(&src, &dst).map_err(|e| format!("Copying {item} failed: {e}"))?;
            verify_tree(&src, &dst)?;
        }
        rewrite_stored_paths(to, from, to).map_err(|e| format!("Updating stored paths failed: {e}"))?;
        Ok(())
    })();
    if result.is_err() {
        cleanup_copied(&copied);
    }
    result.map(|()| copied)
}

pub(crate) fn delete_items_with(
    from: &Path,
    copied: &[(&'static str, PathBuf)],
    mut remove: impl FnMut(&Path) -> io::Result<()>,
) -> Vec<&'static str> {
    copied.iter().filter_map(|(item, _)| {
        let src = from.join(item);
        if fs::symlink_metadata(&src).is_err() {
            return None;
        }
        match remove(&src) {
            Ok(()) => None,
            Err(_) => Some(*item),
        }
    }).collect()
}

/// Removes the old copies of the items that were moved. Never copies anything back
/// or deletes the new copies; returns the names of old items that could not be removed.
pub fn delete_old_items(from: &Path, copied: &[(&'static str, PathBuf)]) -> Vec<&'static str> {
    delete_items_with(from, copied, remove_tree)
}

/// Copies the launcher's own items to `to` and verifies every byte, then removes the
/// old items. Returns old item names that could not be removed; the new data is kept.
#[cfg(test)]
pub(crate) fn move_data(from: &Path, to: &Path) -> Result<Vec<&'static str>, String> {
    validate_target(from, to, true, false)?;
    fs::create_dir_all(to).map_err(|e| format!("Cannot create {}: {e}", to.display()))?;
    let copied = copy_all(from, to).map_err(|e| format!("{e}. Nothing was moved; your existing data is unchanged."))?;
    Ok(delete_old_items(from, &copied))
}
