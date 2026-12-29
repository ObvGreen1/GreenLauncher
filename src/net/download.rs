use super::*;

/// What a downloaded file must look like. Unknown properties are not checked.
#[derive(Default, Clone, Copy)]
pub struct Expected<'a> {
    pub size: Option<u64>,
    pub sha1: Option<&'a str>,
    pub sha256: Option<&'a str>,
}

impl Expected<'_> {
    /// Cheap check of a file already on disk: present, and the right size if that is known.
    pub fn present(&self, path: &Path) -> bool {
        fs::metadata(path).is_ok_and(|m| m.is_file() && self.size.is_none_or(|size| m.len() == size))
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// One attempt at fetching `url` into `tmp`.
pub(crate) fn download_once(url: &str, tmp: &Path, expected: &Expected, progress: &dyn Fn(f32)) -> std::result::Result<(), Failure> {
    let agent = slot().read().unwrap().clone();
    let response = agent.get(url).call().map_err(|e| Failure::from_ureq(e, url))?;
    let total: u64 = response.header("Content-Length").and_then(|v| v.parse().ok()).unwrap_or(0);
    let network = |e: std::io::Error| Failure::Transient(format!("{url}: {e}"));
    let disk = |e: std::io::Error| Failure::Permanent(format!("{}: {e}", tmp.display()));
    let mut reader = response.into_reader();
    let mut file = fs::File::create(tmp).map_err(disk)?;
    let (mut sha1, mut sha256) = (sha1::Sha1::new(), Sha256::new());
    let mut buf = vec![0u8; 64 * 1024];
    let mut done = 0u64;
    loop {
        let n = reader.read(&mut buf).map_err(network)?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(disk)?;
        if expected.sha1.is_some() {
            sha1.update(&buf[..n]);
        }
        if expected.sha256.is_some() {
            sha256.update(&buf[..n]);
        }
        done += n as u64;
        if total > 0 {
            progress(done as f32 / total as f32);
        }
    }
    let damaged = |what: &str| Err(Failure::Transient(format!("{url}: {what}")));
    if (total > 0 && done < total) || expected.size.is_some_and(|size| size != done) {
        return damaged("the download was cut short");
    }
    if expected.sha1.is_some_and(|want| !hex(&sha1.finalize()).eq_ignore_ascii_case(want))
        || expected.sha256.is_some_and(|want| !hex(&sha256.finalize()).eq_ignore_ascii_case(want))
    {
        return damaged("the download arrived damaged");
    }
    Ok(())
}

/// Downloads with retries to a temporary file, then renames, so a partial or damaged
/// file is never left in place.
pub fn download_checked(url: &str, target: &Path, expected: Expected, progress: &dyn Fn(f32)) -> Result<()> {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let parent = target.parent().ok_or("Download target has no parent")?;
    fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let tmp = target.with_extension(format!("part{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed)));
    let result = retry(|| download_once(url, &tmp, &expected, progress)).and_then(|()| {
        fs::rename(&tmp, target).or_else(|e| {
            // Another download of the same file may have finished first and be in use.
            if expected.size.is_some() && expected.present(target) {
                Ok(())
            } else {
                Err(format!("Cannot write {}: {e}", target.display()))
            }
        })
    });
    let _ = fs::remove_file(&tmp);
    result
}

pub fn download(url: &str, target: &Path, progress: &dyn Fn(f32)) -> Result<()> {
    download_checked(url, target, Expected::default(), progress)
}
