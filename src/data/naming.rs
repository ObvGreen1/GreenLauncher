use super::*;

/// Maximum number of characters in an instance folder name (leaves room for suffixes).
pub const MAX_FOLDER_NAME: usize = 100;

pub(crate) fn is_reserved_device(stem: &str) -> bool {
    let upper = stem.to_ascii_uppercase();
    if matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") {
        return true;
    }
    if let Some(rest) = upper.strip_prefix("COM").or_else(|| upper.strip_prefix("LPT")) {
        return matches!(rest, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³");
    }
    false
}

/// Turns an instance name into a safe single Windows folder name.
/// `;` and `!` are also replaced because they break Java classpaths.
pub fn sanitize_folder_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars() {
        let bad = matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | ';' | '!')
            || (c as u32) < 0x20
            || c == '\u{7f}';
        out.push(if bad { '_' } else { c });
    }
    let out: String = out.trim_matches(|c| c == '.' || c == ' ').chars().take(MAX_FOLDER_NAME).collect();
    let mut out = out.trim_end_matches(|c| c == '.' || c == ' ').to_string();
    if out.is_empty() {
        return "Instance".into();
    }
    // Windows device names are reserved even with an extension (CON.txt, NUL.foo).
    if is_reserved_device(out.split('.').next().unwrap_or("")) {
        if out.chars().count() >= MAX_FOLDER_NAME {
            out.pop();
            out = out.trim_end_matches(|c| c == '.' || c == ' ').to_string();
        }
        out.insert(0, '_');
    }
    out
}

/// Picks a folder name that does not collide (case-insensitively) with an existing folder.
pub fn unique_folder_name(instances: &Path, name: &str) -> String {
    let base = sanitize_folder_name(name);
    let entries: Vec<String> = fs::read_dir(instances)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .collect();
    let existing: HashSet<String> = entries.iter().map(|s| s.to_lowercase()).collect();
    if !existing.contains(&base.to_lowercase()) {
        return base;
    }
    // Reuse the casing of the existing folder when adding a numeric suffix.
    let base = entries.iter().find(|e| e.to_lowercase() == base.to_lowercase()).cloned().unwrap_or(base);
    for n in 2..=9999 {
        let candidate = format!("{base} ({n})");
        if !existing.contains(&candidate.to_lowercase()) {
            return candidate;
        }
    }
    format!("{base} ({})", uuid::Uuid::new_v4().simple())
}

/// Reserves a fresh folder with `create_dir` (never merging into an existing one).
pub fn allocate_instance_dir(instances: &Path, name: &str) -> io::Result<PathBuf> {
    fs::create_dir_all(instances)?;
    let entries: Vec<String> = fs::read_dir(instances)?
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .collect();
    let existing: HashSet<String> = entries.iter().map(|s| s.to_lowercase()).collect();
    let base = sanitize_folder_name(name);
    let base = if existing.contains(&base.to_lowercase()) {
        entries.iter().find(|e| e.to_lowercase() == base.to_lowercase()).cloned().unwrap_or(base)
    } else {
        base
    };

    let mut candidates: Vec<String> = Vec::new();
    if !existing.contains(&base.to_lowercase()) {
        candidates.push(base.clone());
    }
    for n in 2..=9999 {
        candidates.push(format!("{base} ({n})"));
    }
    for candidate in candidates {
        let dir = instances.join(candidate);
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    let dir = instances.join(format!("{base} ({})", uuid::Uuid::new_v4().simple()));
    fs::create_dir(&dir)?;
    Ok(dir)
}
