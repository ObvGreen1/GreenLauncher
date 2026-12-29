//! Choosing, validating and moving the launcher data folder.
//!
//! The chosen folder is remembered in `location.json` inside the default folder
//! (`%APPDATA%\GreenLauncher`), which is never moved or deleted. `GREENLAUNCHER_DIR`
//! overrides everything, so the pointer is ignored when that variable is set.

mod pointer;
pub use pointer::*;
mod transfer;
pub(crate) use transfer::*;
mod rewrite;
pub(crate) use rewrite::*;

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::{OnceLock, RwLock};

pub const POINTER_FILE: &str = "location.json";
/// The only items moved between data folders. Anything else in the target folder is left alone.
pub const OWN_ITEMS: &[&str] = &["instances", "runtimes", "game-assets", "accounts.json", "settings.json", "logs"];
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

#[cfg(test)]
mod tests;
