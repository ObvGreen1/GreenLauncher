use super::*;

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

pub(crate) fn rewrite_file(path: &Path, old: &Path, new: &Path) -> io::Result<()> {
    let Ok(text) = fs::read_to_string(path) else { return Ok(()) };
    let updated = replace_path_prefixes(&text, old, new);
    if updated != text {
        fs::write(path, updated)?;
    }
    Ok(())
}

pub(crate) fn variants(path: &Path) -> (String, String) {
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

pub(crate) fn find_ci(haystack: &str, needle: &str) -> Option<usize> {
    let (h, n) = (haystack.as_bytes(), needle.as_bytes());
    (0..=h.len().checked_sub(n.len())?).find(|&i| h[i..i + n.len()].eq_ignore_ascii_case(n))
}

pub(crate) fn replace_ci_once(text: &str, needle: &str, replacement: &str) -> String {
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
