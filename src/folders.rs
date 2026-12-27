//! Instance folders that can live elsewhere (mods, packs, worlds, screenshots), and importing
//! into them. A chosen folder is linked into `.minecraft` with a directory junction, so the game
//! reads it too. Nothing here ever deletes files: an instance's own folder is set aside instead.

use crate::data::{launcher_dir, Instance};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub const NAMES: [&str; 5] = ["mods", "resourcepacks", "shaderpacks", "saves", "screenshots"];

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

/// True for a junction or symbolic link, whether or not its target exists.
pub fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

/// Whether `path` is a link this launcher made for a chosen folder.
pub fn is_managed_link(path: &Path) -> bool {
    let check = || {
        let name = path.file_name()?.to_str()?;
        let minecraft = path.parent()?;
        if !NAMES.contains(&name) || minecraft.file_name()? != "minecraft" {
            return None;
        }
        let raw = fs::read(minecraft.parent()?.join("instance.json")).ok()?;
        let inst: Instance = serde_json::from_slice(&raw).ok()?;
        inst.content_dirs.contains_key(name).then_some(())
    };
    is_link(path) && check().is_some()
}

/// The real location of a path, following links.
fn resolve(path: &Path) -> io::Result<PathBuf> {
    fs::canonicalize(path)
}

/// Refuses folders that would make the instance contain itself.
fn check_outside(instance: &Path, folder: &Path) -> io::Result<()> {
    let inside_as_written = folder.starts_with(instance);
    let (instance, folder) = (resolve(instance)?, resolve(folder)?);
    if inside_as_written || folder.starts_with(&instance) || instance.starts_with(&folder) {
        return Err(invalid("Choose a folder outside this instance, not one that contains it."));
    }
    // Moving the data folder would move such a folder out from under the setting.
    if resolve(&launcher_dir()).is_ok_and(|data| folder.starts_with(data)) {
        return Err(invalid("Choose a folder outside the launcher's data folder."));
    }
    Ok(())
}

fn own_copy(default: &Path) -> PathBuf {
    let mut name = default.as_os_str().to_owned();
    name.push(".own");
    name.into()
}

#[cfg(windows)]
fn make_link(target: &Path, link: &Path) -> io::Result<()> {
    // Junctions need no administrator rights, unlike symbolic links.
    junction::create(target, link)
}

#[cfg(not(windows))]
fn make_link(target: &Path, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

fn remove_link(link: &Path) -> io::Result<()> {
    // Removing a junction as a directory removes only the link, never the target's files.
    if cfg!(windows) {
        fs::remove_dir(link)
    } else {
        fs::remove_file(link)
    }
}

/// Puts a link to `custom` where `default` is, keeping `default`'s files beside it.
fn link(default: &Path, custom: &Path) -> io::Result<()> {
    if let Some(parent) = default.parent() {
        fs::create_dir_all(parent)?;
    }
    let previous = is_link(default).then(|| fs::read_link(default)).transpose()?;
    let own = own_copy(default);
    let mut set_aside = false;
    if previous.is_some() {
        remove_link(default)?;
    } else if default.is_dir() {
        // An empty folder has nothing to keep; a full one must not overwrite an earlier copy.
        if fs::remove_dir(default).is_err() {
            if own.exists() {
                return Err(invalid(format!("Both {} and {} hold files; sort them out first.", default.display(), own.display())));
            }
            fs::rename(default, &own)?;
            set_aside = true;
        }
    } else if default.exists() {
        return Err(invalid(format!("{} is not a folder", default.display())));
    }
    if let Err(e) = make_link(custom, default) {
        // Put things back the way they were.
        match previous {
            Some(target) => {
                let _ = make_link(&target, default);
            }
            None if set_aside => {
                let _ = fs::rename(&own, default);
            }
            None => {}
        }
        return Err(io::Error::new(e.kind(), format!("Could not link {}: {e}. It must be on a local drive.", custom.display())));
    }
    Ok(())
}

/// Makes `custom` the folder this instance uses for `name`, and saves that choice.
pub fn choose(inst: &mut Instance, name: &str, custom: &Path) -> io::Result<()> {
    if !custom.is_dir() {
        return Err(invalid(format!("{} is not a folder", custom.display())));
    }
    check_outside(&inst.dir(), custom)?;
    let default = inst.minecraft_dir().join(name);
    link(&default, custom)?;
    inst.content_dirs.insert(name.into(), custom.display().to_string());
    inst.save()
}

/// Goes back to the instance's own folder. The chosen folder is left as it is.
pub fn reset(inst: &mut Instance, name: &str) -> io::Result<()> {
    let default = inst.minecraft_dir().join(name);
    if is_link(&default) {
        remove_link(&default)?;
    }
    if !default.exists() {
        let own = own_copy(&default);
        if own.is_dir() {
            fs::rename(own, &default)?;
        } else {
            fs::create_dir_all(&default)?;
        }
    }
    inst.content_dirs.remove(name);
    inst.save()
}

/// Run before launching: every chosen folder must be there and linked.
pub fn ensure_links(inst: &Instance) -> Result<(), String> {
    for name in NAMES {
        let Some(custom) = inst.content_dir(name) else { continue };
        if !custom.is_dir() {
            return Err(format!("The {name} folder {} is missing. Reconnect it or use the default folder.", custom.display()));
        }
        let default = inst.minecraft_dir().join(name);
        let linked = is_link(&default) && resolve(&default).ok() == resolve(&custom).ok();
        if !linked {
            link(&default, &custom).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// `picked` itself, or the folder called `name` inside it or inside its game folder.
pub fn source_folder(picked: &Path, name: &str) -> PathBuf {
    ["", "minecraft", ".minecraft"].iter().map(|game| picked.join(game).join(name)).find(|p| p.is_dir()).unwrap_or_else(|| picked.to_path_buf())
}

/// The `config` folder that belongs to a `mods` folder.
pub fn config_beside(mods: &Path) -> Option<PathBuf> {
    let is_mods = mods.file_name().is_some_and(|n| n.eq_ignore_ascii_case("mods"));
    Some(mods.parent()?.join("config")).filter(|c| is_mods && c.is_dir())
}

/// Copies config files over, keeping existing ones unless `replace`, in which case the
/// whole folder is backed up first. Returns how many files were written.
pub fn import_config(from: &Path, to: &Path, replace: bool) -> io::Result<usize> {
    fn merge(from: &Path, to: &Path, replace: bool) -> io::Result<usize> {
        fs::create_dir_all(to)?;
        let mut written = 0;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            let (source, target) = (entry.path(), to.join(entry.file_name()));
            if is_link(&source) || is_link(&target) {
                continue;
            }
            if source.is_dir() {
                written += merge(&source, &target, replace)?;
            } else if replace || !target.exists() {
                fs::copy(&source, &target)?;
                written += 1;
            }
        }
        Ok(written)
    }
    fs::create_dir_all(to)?;
    let (source, target) = (resolve(from)?, resolve(to)?);
    if source.starts_with(&target) || target.starts_with(&source) {
        return Err(invalid("That config folder is this instance's own."));
    }
    if replace && fs::read_dir(to)?.next().is_some() {
        let mut backup = to.as_os_str().to_owned();
        backup.push(format!(".backup-{}", crate::cache::millis()));
        merge(to, Path::new(&backup), false)?;
    }
    merge(from, to, replace)
}

fn copy_entry(from: &Path, to: &Path) -> io::Result<()> {
    if is_link(from) {
        // Links could lead anywhere, including back into the folder being copied.
        return Ok(());
    }
    if !from.is_dir() {
        fs::copy(from, to)?;
        return Ok(());
    }
    fs::create_dir(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        copy_entry(&entry.path(), &to.join(entry.file_name()))?;
    }
    Ok(())
}

/// Copies everything in `from` into `to`. An item whose name is already there is skipped
/// whole, so two worlds or packs are never mixed. Returns `(added, skipped)`.
pub fn import(from: &Path, to: &Path) -> io::Result<(usize, usize)> {
    fs::create_dir_all(to)?;
    let (source, target) = (resolve(from)?, resolve(to)?);
    if source.starts_with(&target) || target.starts_with(&source) {
        return Err(invalid("Choose a folder that is separate from the destination."));
    }
    let (mut added, mut skipped) = (0, 0);
    for entry in fs::read_dir(&source)? {
        let entry = entry?;
        let destination = to.join(entry.file_name());
        if fs::symlink_metadata(&destination).is_ok() || is_link(&entry.path()) {
            skipped += 1;
            continue;
        }
        if let Err(e) = copy_entry(&entry.path(), &destination) {
            // Never leave half an item behind: it did not exist before.
            let _ = fs::remove_dir_all(&destination).or_else(|_| fs::remove_file(&destination));
            return Err(io::Error::new(e.kind(), format!("{}: {e}", entry.path().display())));
        }
        added += 1;
    }
    Ok((added, skipped))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A temp directory holding one instance and a folder outside it.
    fn setup(name: &str) -> (PathBuf, Instance, PathBuf) {
        let root = std::env::temp_dir().join(format!("greenlauncher-{name}-{}", uuid::Uuid::new_v4().simple()));
        let mut inst: Instance = serde_json::from_str(r#"{"id":"x","name":"x"}"#).unwrap();
        inst.path = root.join("instances").join("x");
        fs::create_dir_all(inst.minecraft_dir().join("mods")).unwrap();
        fs::write(inst.minecraft_dir().join("mods/own.jar"), b"own").unwrap();
        inst.save().unwrap();
        // Characters a shell would choke on.
        let shared = root.join("shared & (mods) %PATH%");
        fs::create_dir_all(&shared).unwrap();
        fs::write(shared.join("shared.jar"), b"shared").unwrap();
        (root, inst, shared)
    }

    #[test]
    fn choosing_and_resetting_never_loses_files() {
        let (root, mut inst, shared) = setup("choose");
        let default = inst.minecraft_dir().join("mods");
        choose(&mut inst, "mods", &shared).unwrap();
        assert!(is_link(&default) && is_managed_link(&default));
        // The game sees the chosen folder, which was not changed.
        assert!(default.join("shared.jar").is_file() && !default.join("own.jar").exists());
        assert!(!shared.join("own.jar").exists());
        ensure_links(&inst).unwrap();

        // Switching to a second folder, then back to the default.
        let other = root.join("other");
        fs::create_dir_all(&other).unwrap();
        choose(&mut inst, "mods", &other).unwrap();
        reset(&mut inst, "mods").unwrap();
        assert!(!is_link(&default) && default.join("own.jar").is_file());
        assert!(shared.join("shared.jar").is_file() && inst.content_dirs.is_empty());

        let inside = inst.minecraft_dir();
        assert!(choose(&mut inst, "mods", &inside).is_err());
        assert!(choose(&mut inst, "mods", &root).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn deleting_an_instance_spares_chosen_folders() {
        let (root, mut inst, shared) = setup("delete");
        choose(&mut inst, "mods", &shared).unwrap();
        fs::remove_dir_all(inst.dir()).unwrap();
        assert!(shared.join("shared.jar").is_file());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn missing_chosen_folder_stops_the_launch() {
        let (root, mut inst, shared) = setup("missing");
        choose(&mut inst, "mods", &shared).unwrap();
        fs::rename(&shared, root.join("unplugged")).unwrap();
        assert!(ensure_links(&inst).unwrap_err().contains("missing"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn config_comes_with_mods_without_losing_settings() {
        let (root, inst, shared) = setup("config");
        let other = shared.join("minecraft");
        fs::create_dir_all(other.join("mods")).unwrap();
        fs::create_dir_all(other.join("config/sodium")).unwrap();
        fs::write(other.join("config/sodium/a.json"), b"theirs").unwrap();
        fs::write(other.join("config/b.toml"), b"theirs").unwrap();
        let mods = source_folder(&shared, "mods");
        assert_eq!(mods, other.join("mods"));
        let config = config_beside(&mods).unwrap();
        let mine = inst.minecraft_dir().join("config");
        fs::create_dir_all(&mine).unwrap();
        fs::write(mine.join("b.toml"), b"mine").unwrap();

        assert_eq!(import_config(&config, &mine, false).unwrap(), 1);
        assert_eq!(fs::read(mine.join("b.toml")).unwrap(), b"mine");
        assert_eq!(import_config(&config, &mine, true).unwrap(), 2);
        assert_eq!(fs::read(mine.join("b.toml")).unwrap(), b"theirs");
        let backup = fs::read_dir(inst.minecraft_dir()).unwrap().flatten().find(|e| e.file_name().to_string_lossy().starts_with("config.backup-")).unwrap();
        assert_eq!(fs::read(backup.path().join("b.toml")).unwrap(), b"mine");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn import_copies_new_items_and_skips_whole_existing_ones() {
        let (root, inst, shared) = setup("import");
        fs::create_dir_all(shared.join("World/region")).unwrap();
        fs::write(shared.join("World/region/new.mca"), b"n").unwrap();
        fs::create_dir_all(shared.join("Mine")).unwrap();
        fs::write(shared.join("Mine/level.dat"), b"theirs").unwrap();
        let to = inst.minecraft_dir().join("saves");
        fs::create_dir_all(to.join("World")).unwrap();

        assert_eq!(import(&shared, &to).unwrap(), (2, 1));
        assert!(!to.join("World/region").exists(), "an existing world must not be merged into");
        assert_eq!(fs::read(to.join("Mine/level.dat")).unwrap(), b"theirs");
        assert!(import(&to, &to.join("World")).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
