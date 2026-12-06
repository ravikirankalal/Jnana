//! Scripts brought over from another tool (phase 11d: DBeaver): copied into
//! the connection's Jnana folder under a subfolder named after the tool,
//! keeping their path relative to the tool's Scripts folder.

use std::io;
use std::path::{Path, PathBuf};

/// The subfolder of a connection's Jnana folder that DBeaver's scripts go to.
pub const DBEAVER_FOLDER: &str = "DBeaver";

/// Copies `from` to `<into>/<relative>`. The same file already there (same
/// bytes) is left alone and `Ok(None)` comes back; a different file of that
/// name keeps its place and the copy takes the next free name. Returns the
/// path written, which the import's Undo removes.
pub fn copy_script(from: &Path, relative: &Path, into: &Path) -> io::Result<Option<PathBuf>> {
    let bytes = std::fs::read(from)?;
    // Never let a relative path climb out of the folder.
    let relative: PathBuf = relative
        .components()
        .filter(|c| matches!(c, std::path::Component::Normal(_)))
        .collect();
    let relative = if relative.as_os_str().is_empty() {
        PathBuf::from(from.file_name().unwrap_or_default())
    } else {
        relative
    };
    let mut target = into.join(&relative);
    if let Ok(existing) = std::fs::read(&target) {
        if existing == bytes {
            return Ok(None);
        }
        target = crate::paths::duplicate_path(&target, |p| p.exists());
    }
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir)?;
    }
    crate::fsio::write_atomic(&target, &bytes)?;
    Ok(Some(target))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_keep_their_relative_path_and_never_overwrite() {
        let root = std::env::temp_dir().join(format!("jnana-import-{}", uuid::Uuid::new_v4()));
        let src = root.join("src");
        std::fs::create_dir_all(src.join("reports")).unwrap();
        std::fs::write(src.join("reports/monthly.sql"), "select 1;").unwrap();
        let into = root.join("shop").join(DBEAVER_FOLDER);
        let first = copy_script(&src.join("reports/monthly.sql"), Path::new("reports/monthly.sql"), &into).unwrap();
        assert_eq!(first, Some(into.join("reports/monthly.sql")));
        // The same file again: nothing new.
        assert_eq!(copy_script(&src.join("reports/monthly.sql"), Path::new("reports/monthly.sql"), &into).unwrap(), None);
        // Another file of that name: a copy beside it.
        std::fs::write(src.join("reports/monthly.sql"), "select 2;").unwrap();
        let second = copy_script(&src.join("reports/monthly.sql"), Path::new("reports/monthly.sql"), &into).unwrap();
        assert!(second.is_some_and(|p| p != into.join("reports/monthly.sql")));
        // A path that climbs out stays inside.
        let out = copy_script(&src.join("reports/monthly.sql"), Path::new("../../evil.sql"), &into).unwrap();
        assert!(out.is_some_and(|p| p.starts_with(&into)));
    }
}
