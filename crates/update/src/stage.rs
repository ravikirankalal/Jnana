//! Downloads a release, proves it is genuine and unpacks it, ready to be
//! put in place.
//!
//! Not here: choosing the release (release.rs) or replacing the installed
//! app (install.rs).

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use ring::signature::{ED25519, UnparsedPublicKey};
use semver::Version;
use sha2::{Digest, Sha256};

use crate::{BUNDLE_ID, Release, System};

/// A verified, unpacked update.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Staged {
    pub version: Version,
    pub app: PathBuf,
}

/// The step that failed. Whatever it was, the installed app is untouched and
/// the download is deleted.
#[derive(Debug)]
pub enum StageError {
    Download(String),
    /// The manifest is not signed by Jnana's key.
    Signature,
    /// The signed manifest is for another version or architecture.
    Manifest,
    /// The zip is not the one the manifest names.
    Checksum,
    Unpack(String),
    /// What was unpacked is not this version of Jnana, or its code signature
    /// does not hold.
    Bundle(String),
}

impl fmt::Display for StageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Download(why) => write!(f, "The download failed: {why}"),
            Self::Signature => write!(f, "The release is not signed with Jnana's key"),
            Self::Manifest => write!(f, "The signed release details are for a different version"),
            Self::Checksum => write!(f, "The download does not match its signed checksum"),
            Self::Unpack(why) => write!(f, "The download could not be unpacked: {why}"),
            Self::Bundle(why) => write!(f, "The downloaded app failed its check: {why}"),
        }
    }
}

/// The zip's name inside a version's download folder.
const ZIP: &str = "Jnana.zip";

/// How many bytes of `version`'s zip are on disk so far (0 before the fetch
/// starts and after it is unpacked).
pub fn downloaded(updates: &Path, version: &Version) -> u64 {
    fs::metadata(updates.join(version.to_string()).join(ZIP)).map_or(0, |m| m.len())
}

/// Downloads `release` into `updates/<version>/` and verifies it against
/// `key`. The manifest's signature is checked before the zip is fetched.
/// `checking` is called once the zip is here and its checks begin.
pub fn stage(
    system: &dyn System,
    key: &[u8; 32],
    release: &Release,
    arch: &str,
    updates: &Path,
    checking: &dyn Fn(),
) -> Result<Staged, StageError> {
    let dir = updates.join(release.version.to_string());
    let staged = stage_in(system, key, release, arch, &dir, checking);
    if staged.is_err() {
        // Best effort: the next attempt clears the folder again.
        let _ = fs::remove_dir_all(&dir);
    }
    staged
}

fn stage_in(
    system: &dyn System,
    key: &[u8; 32],
    release: &Release,
    arch: &str,
    dir: &Path,
    checking: &dyn Fn(),
) -> Result<Staged, StageError> {
    let download = |e: io::Error| StageError::Download(e.to_string());
    match fs::remove_dir_all(dir) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(download(e)),
        _ => {}
    }
    fs::create_dir_all(dir).map_err(download)?;

    let (manifest, signature) = (dir.join("manifest"), dir.join("manifest.sig"));
    system.fetch(&release.manifest_url, &manifest).map_err(download)?;
    system.fetch(&release.signature_url, &signature).map_err(download)?;
    let manifest = fs::read(&manifest).map_err(download)?;
    let signature = fs::read(&signature).map_err(download)?;
    UnparsedPublicKey::new(&ED25519, key).verify(&manifest, &signature).map_err(|_| StageError::Signature)?;

    let manifest = String::from_utf8(manifest).map_err(|_| StageError::Manifest)?;
    let field = |name: &str| manifest.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix('='));
    if field("version") != Some(&release.version.to_string()) || field("arch") != Some(arch) {
        return Err(StageError::Manifest);
    }

    let zip = dir.join(ZIP);
    system.fetch(&release.zip_url, &zip).map_err(download)?;
    checking();
    let mut hasher = Sha256::new();
    io::copy(&mut fs::File::open(&zip).map_err(download)?, &mut hasher).map_err(download)?;
    let got: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if field("sha256") != Some(&got) {
        return Err(StageError::Checksum);
    }

    system.unzip(&zip, dir).map_err(|e| StageError::Unpack(e.to_string()))?;
    let app = dir.join("Jnana.app");
    let plist = fs::read_to_string(app.join("Contents/Info.plist"))
        .map_err(|e| StageError::Bundle(format!("no Info.plist: {e}")))?;
    if plist_value(&plist, "CFBundleIdentifier") != Some(BUNDLE_ID) {
        return Err(StageError::Bundle("it is not Jnana".into()));
    }
    if plist_value(&plist, "CFBundleVersion") != Some(&release.version.to_string()) {
        return Err(StageError::Bundle("its version is not the release's".into()));
    }
    system.verify_signature(&app).map_err(|e| StageError::Bundle(e.to_string()))?;
    // The zip is no longer needed; failing to delete it costs only disk.
    let _ = fs::remove_file(&zip);
    Ok(Staged { version: release.version.clone(), app })
}

/// The string after `<key>name</key>` in an XML plist, as bundle-macos.sh
/// writes it.
fn plist_value<'a>(plist: &'a str, name: &str) -> Option<&'a str> {
    let rest = plist.split_once(&format!("<key>{name}</key>"))?.1;
    let rest = rest.trim_start().strip_prefix("<string>")?;
    Some(rest.split_once("</string>")?.0)
}
