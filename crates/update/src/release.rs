//! Which published release is newer than the running app and has every file
//! an update needs.
//!
//! Not here: downloading and verifying it (stage.rs).

use std::fmt;
use std::fs;
use std::path::Path;

use semver::Version;
use serde::Deserialize;

use crate::System;

const RELEASES: &str = "https://api.github.com/repos/ravikirankalal/Jnana/releases?per_page=20";

/// A newer release that can be installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    /// Its page, with the notes.
    pub page: String,
    pub zip_url: String,
    /// The zip's size in bytes, as the release lists it; `None` when it
    /// doesn't say. For showing progress only, never for trusting the file.
    pub zip_size: Option<u64>,
    pub manifest_url: String,
    pub signature_url: String,
}

#[derive(Debug)]
pub enum CheckError {
    /// The list could not be fetched.
    Unreachable(String),
    /// It was fetched and is not the list of releases.
    Unreadable(String),
    /// Jnana's own folder could not be written or read.
    Local(String),
}

impl fmt::Display for CheckError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreachable(why) => write!(f, "Could not reach GitHub: {why}"),
            Self::Unreadable(why) => write!(f, "GitHub's answer could not be read: {why}"),
            Self::Local(why) => write!(f, "Jnana's update folder could not be used: {why}"),
        }
    }
}

#[derive(Deserialize)]
struct Listed {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: Option<u64>,
}

/// The newest release above `current` for `arch` with its zip, manifest and
/// signature; `None` when there is none. `work` is a folder of Jnana's own.
pub fn check(system: &dyn System, current: &Version, arch: &str, work: &Path) -> Result<Option<Release>, CheckError> {
    let local = |e: std::io::Error| CheckError::Local(e.to_string());
    fs::create_dir_all(work).map_err(local)?;
    let file = work.join("releases.json");
    system.fetch(RELEASES, &file).map_err(|e| CheckError::Unreachable(e.to_string()))?;
    let text = fs::read_to_string(&file).map_err(local)?;
    let listed: Vec<Listed> = serde_json::from_str(&text).map_err(|e| CheckError::Unreadable(e.to_string()))?;
    Ok(listed
        .into_iter()
        .filter(|r| !r.draft)
        .filter_map(|r| {
            let version = Version::parse(r.tag_name.strip_prefix('v')?).ok()?;
            let zip = format!("Jnana-{version}-macos-{arch}.zip");
            let manifest = format!("Jnana-{version}-macos-{arch}.update");
            let url = |name: &str| {
                r.assets.iter().find(|a| a.name == name).map(|a| a.browser_download_url.clone())
            };
            Some(Release {
                zip_url: url(&zip)?,
                zip_size: r.assets.iter().find(|a| a.name == zip).and_then(|a| a.size).filter(|s| *s > 0),
                manifest_url: url(&manifest)?,
                signature_url: url(&format!("{manifest}.sig"))?,
                page: r.html_url.clone(),
                version,
            })
        })
        .filter(|r| r.version > *current)
        .max_by(|a, b| a.version.cmp(&b.version)))
}
