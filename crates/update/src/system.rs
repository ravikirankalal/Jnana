//! The system tools an update goes through, behind a trait so the rest of
//! the crate can be tested off a Mac.
//!
//! Not here: what is fetched or checked (release.rs, stage.rs) or where the
//! new bundle is put (install.rs).

use std::io;
use std::path::Path;
use std::process::{Command, Stdio};

pub trait System: Send + Sync {
    /// Downloads `url` to `dest` over HTTPS.
    fn fetch(&self, url: &str, dest: &Path) -> io::Result<()>;
    /// Unpacks `zip` into the folder `into`.
    fn unzip(&self, zip: &Path, into: &Path) -> io::Result<()>;
    /// Fails unless the bundle's code signature holds.
    fn verify_signature(&self, app: &Path) -> io::Result<()>;
    /// Copies a whole bundle to `to`, which does not exist yet.
    fn copy_bundle(&self, from: &Path, to: &Path) -> io::Result<()>;
    /// Opens `app` once the process `pid` has ended.
    fn open_after_exit(&self, pid: u32, app: &Path) -> io::Result<()>;
}

/// `curl`, `ditto`, `codesign` and `open`, as `script/install-macos.sh` uses
/// them. A file fetched with `curl` is not quarantined.
pub struct MacSystem;

fn run(command: &mut Command) -> io::Result<()> {
    let out = command.output()?;
    if out.status.success() {
        return Ok(());
    }
    let program = command.get_program().to_string_lossy().into_owned();
    let said = String::from_utf8_lossy(&out.stderr).trim().to_string();
    Err(io::Error::other(format!("{program}: {said}")))
}

impl System for MacSystem {
    fn fetch(&self, url: &str, dest: &Path) -> io::Result<()> {
        run(Command::new("/usr/bin/curl")
            .args(["-fsSL", "--proto", "=https", "--proto-redir", "=https"])
            .args(["--connect-timeout", "15", "--max-time", "900", "-A", "Jnana", "-o"])
            .arg(dest)
            .arg(url))
    }

    fn unzip(&self, zip: &Path, into: &Path) -> io::Result<()> {
        run(Command::new("/usr/bin/ditto").args(["-x", "-k"]).arg(zip).arg(into))
    }

    fn verify_signature(&self, app: &Path) -> io::Result<()> {
        run(Command::new("/usr/bin/codesign").args(["--verify", "--deep", "--strict"]).arg(app))
    }

    fn copy_bundle(&self, from: &Path, to: &Path) -> io::Result<()> {
        run(Command::new("/usr/bin/ditto").arg(from).arg(to))
    }

    fn open_after_exit(&self, pid: u32, app: &Path) -> io::Result<()> {
        // The pid and path are arguments, never part of the script's text.
        Command::new("/bin/sh")
            .args(["-c", "while kill -0 \"$1\" 2>/dev/null; do sleep 0.2; done; exec /usr/bin/open -n \"$2\"", "sh"])
            .arg(pid.to_string())
            .arg(app)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(drop)
    }
}
