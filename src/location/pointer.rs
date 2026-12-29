use super::*;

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

pub(crate) fn env_or_default() -> PathBuf {
    env_dir().unwrap_or_else(default_dir)
}

/// Case-insensitive lexical key for comparing Windows paths without requiring them to exist.
pub(crate) fn norm_key(path: &Path) -> String {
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

pub(crate) fn is_inside(path: &Path, parent: &Path) -> bool {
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

pub(crate) fn available(path: &Path) -> Result<(), String> {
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

pub(crate) fn set_current(path: PathBuf, error: Option<String>) {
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
