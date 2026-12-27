//! Choosing, validating and moving the launcher data folder.
//!
//! The chosen folder is remembered in `location.json` inside the default folder
//! (`%APPDATA%\GreenLauncher`), which is never moved or deleted. `GREENLAUNCHER_DIR`
//! overrides everything, so the pointer is ignored when that variable is set.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::{OnceLock, RwLock};

pub const POINTER_FILE: &str = "location.json";
/// The only items moved between data folders. Anything else in the target folder is left alone.
pub const OWN_ITEMS: &[&str] = &["instances", "runtimes", "accounts.json", "settings.json", "logs"];
const TEXT_EXTS: &[&str] = &["json", "log", "txt"];

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pointer {
    path: String,
}

struct State {
    current: PathBuf,
    env_override: bool,
    /// Set when the saved custom folder cannot be used (e.g. its drive was unplugged).
    error: Option<String>,
}

static STATE: OnceLock<RwLock<State>> = OnceLock::new();

fn state() -> &'static RwLock<State> {
    STATE.get_or_init(|| RwLock::new(State {
        current: env_or_default(),
        env_override: env_dir().is_some(),
        error: None,
    }))
}

/// `%APPDATA%\GreenLauncher`, or `~/.GreenLauncher` style fallback on other platforms.
pub fn default_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("GreenLauncher")
}

pub fn env_dir() -> Option<PathBuf> {
    std::env::var_os("GREENLAUNCHER_DIR").filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn env_or_default() -> PathBuf {
    env_dir().unwrap_or_else(default_dir)
}

/// Case-insensitive lexical key for comparing Windows paths without requiring them to exist.
fn norm_key(path: &Path) -> String {
    let mut parts = Vec::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop();
            }
            c => parts.push(c.as_os_str().to_string_lossy().to_lowercase()),
        }
    }
    parts.join("\u{1f}")
}

fn is_inside(path: &Path, parent: &Path) -> bool {
    let p = norm_key(path);
    let base = norm_key(parent);
    p == base || p.starts_with(&format!("{base}\u{1f}"))
}

pub fn is_same(a: &Path, b: &Path) -> bool {
    norm_key(a) == norm_key(b)
}

pub fn is_related(a: &Path, b: &Path) -> bool {
    is_inside(a, b) || is_inside(b, a)
}

/// Reads `location.json` from the default folder. `Ok(None)` means use the default folder.
pub fn read_pointer(default: &Path) -> Result<Option<PathBuf>, String> {
    let path = default.join(POINTER_FILE);
    let text = match fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Cannot read {}: {e}", path.display())),
    };
    let text = text.trim_start_matches('\u{feff}').trim();
    if text.is_empty() {
        return Ok(None);
    }
    let ptr: Pointer = serde_json::from_str(text).map_err(|e| format!("{} is invalid: {e}", path.display()))?;
    let dir = PathBuf::from(ptr.path.trim());
    if dir.as_os_str().is_empty() {
        return Err(format!("{} has an empty path", path.display()));
    }
    Ok(Some(dir))
}

pub fn write_pointer(default: &Path, target: &Path) -> io::Result<()> {
    fs::create_dir_all(default)?;
    let path = default.join(POINTER_FILE);
    let tmp = default.join("location.json.tmp");
    let text = serde_json::to_string_pretty(&Pointer { path: target.to_string_lossy().into_owned() })?;
    fs::write(&tmp, text)?;
    fs::rename(tmp, path)
}

pub fn remove_pointer(default: &Path) -> io::Result<()> {
    match fs::remove_file(default.join(POINTER_FILE)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn available(path: &Path) -> Result<(), String> {
    let meta = fs::metadata(path).map_err(|e| format!("{} is unavailable: {e}", path.display()))?;
    if !meta.is_dir() {
        return Err(format!("{} is not a folder", path.display()));
    }
    fs::read_dir(path).map_err(|e| format!("{} cannot be read: {e}", path.display()))?;
    Ok(())
}

/// Resolves the data folder once at startup. Does not create any folders when the
/// saved custom folder is unavailable, so nothing is silently written elsewhere.
pub fn init() -> Result<(), String> {
    let default = default_dir();
    let current;
    let error;
    let env_override = env_dir().is_some();
    if let Some(dir) = env_dir() {
        current = dir;
        error = None;
    } else {
        match read_pointer(&default) {
            Ok(Some(custom)) if !is_same(&custom, &default) => match available(&custom) {
                Ok(()) => {
                    current = custom;
                    error = None;
                }
                Err(e) => {
                    current = custom;
                    error = Some(format!("Saved data folder is unavailable: {e}\n\nRetry once the drive is connected, pick another folder, or use the default folder."));
                }
            },
            Ok(_) => {
                current = default;
                error = None;
            }
            Err(e) => {
                current = default;
                error = Some(format!("{e}\n\nPick another folder or use the default folder to continue."));
            }
        }
    }
    *state().write().unwrap() = State { current, env_override, error };
    Ok(())
}

/// The active data folder. Call `init()` first in the application.
pub fn launcher_dir() -> PathBuf {
    state().read().unwrap().current.clone()
}

pub fn location_error() -> Option<String> {
    state().read().unwrap().error.clone()
}

pub fn env_override() -> bool {
    state().read().unwrap().env_override
}

pub fn is_custom() -> bool {
    let s = state().read().unwrap();
    !s.env_override && !is_same(&s.current, &default_dir())
}

/// Re-checks the saved custom folder after the user reconnects a drive.
pub fn recheck() -> Result<(), String> {
    if let Err(e) = init() {
        return Err(e);
    }
    if let Some(err) = location_error() {
        return Err(err);
    }
    Ok(())
}

fn set_current(path: PathBuf, error: Option<String>) {
    let mut s = state().write().unwrap();
    s.current = path;
    s.error = error;
}

/// Switches to the default folder without moving anything (used for error recovery).
pub fn use_default() -> Result<(), String> {
    let default = default_dir();
    if env_dir().is_some() {
        return Err("GREENLAUNCHER_DIR overrides the data folder; unset it to change folders.".into());
    }
    remove_pointer(&default).map_err(|e| e.to_string())?;
    fs::create_dir_all(&default).map_err(|e| e.to_string())?;
    set_current(default, None);
    Ok(())
}

/// Switches to a newly chosen folder during error recovery (the old custom folder is unavailable).
pub fn recover_to(target: &Path) -> Result<(), String> {
    if env_dir().is_some() {
        return Err("GREENLAUNCHER_DIR overrides the data folder; unset it to change folders.".into());
    }
    let default = default_dir();
    validate_target(&default, target, false, false)?;
    fs::create_dir_all(target).map_err(|e| format!("Cannot create {}: {e}", target.display()))?;
    write_pointer(&default, target).map_err(|e| e.to_string())?;
    set_current(target.to_path_buf(), None);
    Ok(())
}

/// Checks the rules for changing the data folder.
pub fn validate_target(from: &Path, to: &Path, moving: bool, busy: bool) -> Result<(), String> {
    if busy {
        return Err("Wait for running games, downloads and installs to finish before changing the data folder.".into());
    }
    if is_same(from, to) {
        return Err("The chosen folder is already the data folder.".into());
    }
    if is_related(from, to) {
        return Err("The chosen folder cannot be inside the current data folder, or contain it.".into());
    }
    if moving && has_conflicts(to) {
        return Err(format!(
            "{} already contains launcher data. Choose an empty folder, or switch without moving.",
            to.display()
        ));
    }
    Ok(())
}

pub fn has_conflicts(dir: &Path) -> bool {
    OWN_ITEMS.iter().any(|item| fs::symlink_metadata(dir.join(item)).is_ok())
}

fn remove_tree(path: &Path) -> io::Result<()> {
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

fn copy_tree(src: &Path, dst: &Path) -> io::Result<()> {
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

fn same_bytes(a: &Path, b: &Path) -> Result<(), String> {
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

fn verify_tree(src: &Path, dst: &Path) -> Result<(), String> {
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

fn cleanup_copied(copied: &[(&'static str, PathBuf)]) {
    for (_, dst) in copied {
        let _ = remove_tree(dst);
    }
}

type CopiedItems = Vec<(&'static str, PathBuf)>;

/// Copies and verifies all own items and rewrites stored paths in the copies.
/// Each item is recorded *before* copying so a partially copied item is cleaned up too.
/// Cleans up all of its own copies on any failure.
fn copy_all(from: &Path, to: &Path) -> Result<CopiedItems, String> {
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

fn delete_items_with(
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
fn move_data(from: &Path, to: &Path) -> Result<Vec<&'static str>, String> {
    validate_target(from, to, true, false)?;
    fs::create_dir_all(to).map_err(|e| format!("Cannot create {}: {e}", to.display()))?;
    let copied = copy_all(from, to).map_err(|e| format!("{e}. Nothing was moved; your existing data is unchanged."))?;
    Ok(delete_old_items(from, &copied))
}

/// Crash-safe order: copy/verify/rewrite, write (or remove) the pointer, THEN delete
/// old items. If the pointer write fails, the new copies are removed and the old data
/// is left untouched (nothing is ever moved back).
fn change_location_in(
    default: &Path,
    current: &Path,
    target: Option<PathBuf>,
    move_existing: bool,
    busy: bool,
    was_error: bool,
) -> Result<(PathBuf, Vec<String>), String> {
    let to = target.unwrap_or_else(|| default.to_path_buf());
    // When recovering from an unavailable folder, there is no readable `from` to move.
    let moving = move_existing && !was_error;
    let from = if was_error { default.to_path_buf() } else { current.to_path_buf() };
    validate_target(&from, &to, moving, busy)?;

    let created_to = !to.exists();
    fs::create_dir_all(&to).map_err(|e| format!("Cannot create {}: {e}", to.display()))?;

    let copied: Option<CopiedItems> = if moving {
        Some(copy_all(&from, &to).map_err(|e| format!("{e}. Nothing was moved; your existing data is unchanged."))?)
    } else {
        None
    };

    let pointer_result = if is_same(&to, default) {
        remove_pointer(default)
    } else {
        write_pointer(default, &to)
    };
    if let Err(e) = pointer_result {
        if let Some(items) = &copied {
            cleanup_copied(items);
        }
        if created_to {
            let _ = fs::remove_dir(&to);
        }
        return Err(format!("Could not save the data folder pointer: {e}. The data folder was not changed."));
    }

    // The pointer now agrees with the new copies; only now remove old items.
    let leftovers: Vec<String> = match &copied {
        Some(items) => delete_old_items(&from, items).into_iter().map(str::to_string).collect(),
        None => Vec::new(),
    };
    Ok((to, leftovers))
}

/// Applies a change chosen in Settings, including the pointer file and runtime state.
/// `target = None` means the default folder. Returns names of old items left behind.
pub fn change_location(target: Option<PathBuf>, move_existing: bool, busy: bool) -> Result<Vec<String>, String> {
    if env_dir().is_some() {
        return Err("GREENLAUNCHER_DIR overrides the data folder; unset it to change folders.".into());
    }
    let (current, was_error) = {
        let s = state().read().unwrap();
        (s.current.clone(), s.error.is_some())
    };
    let (active, leftovers) = change_location_in(&default_dir(), &current, target, move_existing, busy, was_error)?;
    set_current(active, None);
    Ok(leftovers)
}

/// Replaces old absolute path prefixes in text files (both raw and JSON-escaped forms).
pub fn rewrite_stored_paths(root: &Path, old: &Path, new: &Path) -> io::Result<()> {
    for name in ["settings.json", "accounts.json"] {
        let path = root.join(name);
        if path.is_file() {
            rewrite_file(&path, old, new)?;
        }
    }
    for dir in ["instances", "logs", "runtimes"] {
        let path = root.join(dir);
        if path.is_dir() {
            rewrite_tree(&path, old, new)?;
        }
    }
    Ok(())
}

/// Rewrites text files under any folder (used after migrating a UUID instance folder).
pub fn rewrite_tree(dir: &Path, old: &Path, new: &Path) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.is_dir() {
            rewrite_tree(&path, old, new)?;
        } else if meta.is_file() && path.extension().is_some_and(|e| TEXT_EXTS.iter().any(|x| e.eq_ignore_ascii_case(x))) {
            rewrite_file(&path, old, new)?;
        }
    }
    Ok(())
}

fn rewrite_file(path: &Path, old: &Path, new: &Path) -> io::Result<()> {
    let Ok(text) = fs::read_to_string(path) else { return Ok(()) };
    let updated = replace_path_prefixes(&text, old, new);
    if updated != text {
        fs::write(path, updated)?;
    }
    Ok(())
}

fn variants(path: &Path) -> (String, String) {
    let base = path.to_string_lossy().replace('\\', "/");
    (base.replace('/', "\\"), base)
}

/// Replaces occurrences of `old` with `new` in all separator and JSON-escaping styles,
/// requiring a path boundary so `C:\Old` never corrupts `C:\Old2`.
pub fn replace_path_prefixes(text: &str, old: &Path, new: &Path) -> String {
    let (old_back, old_fwd) = variants(old);
    let (new_back, new_fwd) = variants(new);
    let pairs = [
        (old_back.replace('\\', "\\\\"), new_back.replace('\\', "\\\\")),
        (old_back, new_back),
        (old_fwd, new_fwd),
    ];
    let mut out = text.to_string();
    for (needle, repl) in pairs {
        out = replace_ci_once(&out, &needle, &repl);
    }
    out
}

fn find_ci(haystack: &str, needle: &str) -> Option<usize> {
    let (h, n) = (haystack.as_bytes(), needle.as_bytes());
    (0..=h.len().checked_sub(n.len())?).find(|&i| h[i..i + n.len()].eq_ignore_ascii_case(n))
}

fn replace_ci_once(text: &str, needle: &str, replacement: &str) -> String {
    if needle.is_empty() || needle.eq_ignore_ascii_case(replacement) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(idx) = find_ci(rest, needle) {
        out.push_str(&rest[..idx]);
        let end = idx + needle.len();
        let after = rest[end..].chars().next();
        let boundary = after.is_none()
            || matches!(after, Some(c) if c == '/' || c == '\\' || c == '"' || c == '\'' || c.is_whitespace()
                || matches!(c, ',' | ';' | ')' | '}' | ']'));
        if boundary {
            out.push_str(replacement);
        } else {
            out.push_str(&rest[..end]);
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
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
}
