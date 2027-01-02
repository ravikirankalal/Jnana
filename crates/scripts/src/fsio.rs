//! Small file-system helpers shared by the settings file and the autosaver.

use std::fs;
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};

/// Replaces `path` with `bytes` atomically: a temp file beside it, fsync,
/// then rename. Missing parent folders are created. An existing file keeps
/// its permissions, and a symlink keeps pointing at its (updated) target.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let target = resolve_symlink(path);
    let dir = target.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = dir.join(format!(".{name}.{}.jnana-tmp", uuid::Uuid::new_v4().simple()));
    let result = (|| {
        let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        if let Ok(meta) = fs::metadata(&target) {
            let _ = fs::set_permissions(&tmp, meta.permissions());
        }
        fs::rename(&tmp, &target)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// The one spelling of the file at `path`, links followed, to tell whether
/// two paths are one file. What isn't there yet is named under the nearest
/// folder that is, so the answer is the same before and after it is made.
pub fn canonical(path: &Path) -> PathBuf {
    let normal = crate::paths::normalize(path);
    normal
        .ancestors()
        .find_map(|there| {
            let found = fs::canonicalize(there).ok()?;
            let rest = normal.strip_prefix(there).ok()?;
            Some(if rest.as_os_str().is_empty() { found } else { found.join(rest) })
        })
        .unwrap_or(normal)
}

/// The file a symlink points at (followed to the end), else `path` itself.
fn resolve_symlink(path: &Path) -> PathBuf {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()),
        _ => path.to_path_buf(),
    }
}

/// Whether a file name is one Jnana's own atomic writes leave behind briefly.
pub fn is_temp_name(name: &str) -> bool {
    name.starts_with('.') && name.ends_with(".jnana-tmp")
}

/// The first `limit` bytes of a file, as text (lossy).
pub fn read_head(path: &Path, limit: usize) -> io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut buf = Vec::with_capacity(limit);
    std::io::Read::take(&mut file, limit as u64).read_to_end(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// A stable fingerprint of file contents, to tell Jnana's own writes from
/// changes made elsewhere.
pub fn fingerprint(bytes: &[u8]) -> u64 {
    // FNV-1a: stable across runs and builds, unlike `DefaultHasher`'s keys.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash ^ (bytes.len() as u64).rotate_left(32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_atomically_and_keeps_permissions() {
        let dir = std::env::temp_dir().join(format!("jnana-scripts-fsio-{}", uuid::Uuid::new_v4()));
        let path = dir.join("nested/a.sql");
        write_atomic(&path, b"one").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "one");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
            write_atomic(&path, b"two").unwrap();
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o640);
            // A symlink stays a symlink.
            let link = dir.join("link.sql");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            write_atomic(&link, b"three").unwrap();
            assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
            assert_eq!(fs::read_to_string(&path).unwrap(), "three");
        }
        let leftovers: Vec<_> = fs::read_dir(dir.join("nested"))
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| is_temp_name(&e.file_name().to_string_lossy()))
            .collect();
        assert!(leftovers.is_empty());
        assert_eq!(read_head(&path, 2).unwrap(), fs::read_to_string(&path).unwrap()[..2]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fingerprints_differ_by_content() {
        assert_eq!(fingerprint(b"abc"), fingerprint(b"abc"));
        assert_ne!(fingerprint(b"abc"), fingerprint(b"abd"));
        assert_ne!(fingerprint(b""), fingerprint(b"\0"));
    }
}
