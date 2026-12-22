//! Whether the running copy can be replaced, and the replacement itself.
//!
//! Not here: what is put there (stage.rs) or quitting the app
//! (`crates/app`); the relaunch is `System::open_after_exit`.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::{Staged, System};

/// Why this copy cannot update itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Blocked {
    /// Not running from an `.app` bundle (a `cargo` build).
    NotBundled,
    /// macOS is running it from a read-only copy: it was opened where it was
    /// downloaded, without being moved.
    Translocated,
    /// The folder the app is in cannot be written to.
    NotWritable(PathBuf),
}

/// The bundle that `exe` runs from, if it can be replaced.
pub fn locate(exe: &Path) -> Result<PathBuf, Blocked> {
    let app = exe
        .parent()
        .filter(|p| p.ends_with("Contents/MacOS"))
        .and_then(|p| p.parent()?.parent())
        .filter(|p| p.extension().is_some_and(|e| e == "app"))
        .ok_or(Blocked::NotBundled)?;
    if app.components().any(|c| c.as_os_str() == "AppTranslocation") {
        return Err(Blocked::Translocated);
    }
    let folder = app.parent().ok_or(Blocked::NotBundled)?;
    let probe = folder.join(format!(".jnana-write-test-{}", std::process::id()));
    match fs::create_dir(&probe) {
        Ok(()) => {
            // An empty folder of our own; left behind it harms nothing.
            let _ = fs::remove_dir(&probe);
            Ok(app.to_path_buf())
        }
        Err(_) => Err(Blocked::NotWritable(folder.to_path_buf())),
    }
}

/// The swap failed; the app that was installed is still there.
#[derive(Debug)]
pub struct InstallError(pub String);

impl fmt::Display for InstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "The update could not be installed: {}", self.0)
    }
}

/// Puts `staged` where `app` is. The new bundle is copied beside it and
/// checked again first, then swapped in by rename; the old one is deleted
/// only once the new one is in place.
pub fn install(system: &dyn System, staged: &Staged, app: &Path) -> Result<(), InstallError> {
    let failed = |e: io::Error| InstallError(e.to_string());
    let folder = app.parent().ok_or_else(|| InstallError("the app has no folder".into()))?;
    let new = folder.join(".Jnana.app.new");
    let old = folder.join(".Jnana.app.old");
    for leftover in [&new, &old] {
        match fs::remove_dir_all(leftover) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(failed(e)),
            _ => {}
        }
    }
    let copied = system.copy_bundle(&staged.app, &new).and_then(|()| system.verify_signature(&new));
    if let Err(e) = copied {
        let _ = fs::remove_dir_all(&new);
        return Err(failed(e));
    }
    fs::rename(app, &old).map_err(failed)?;
    if let Err(e) = fs::rename(&new, app) {
        return match fs::rename(&old, app) {
            Ok(()) => Err(failed(e)),
            Err(back) => Err(InstallError(format!("{e}; the previous app is at {} ({back})", old.display()))),
        };
    }
    // The update is in; a leftover old copy is removed next time.
    let _ = fs::remove_dir_all(&old);
    Ok(())
}
