//! The scripts settings file, `scripts.json` in Jnana's settings directory:
//! where new scripts are saved, the Jnana folder root, and the folders each
//! connection lists.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::paths;

pub(crate) const SETTINGS_FILE: &str = "scripts.json";

/// Where a new regular tab's script goes when it is first edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SaveNewMode {
    /// Into the connection's Jnana folder, named after the tab (`Query 3.sql`).
    #[default]
    JnanaFolder,
    /// Nowhere until the first ⌘S, which asks where.
    Ask,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Settings {
    pub save_new: SaveNewMode,
    /// The Jnana folder root; `None` is [`paths::default_root`].
    pub root: Option<PathBuf>,
    /// The folders the user added, per connection, in the order added.
    pub folders: BTreeMap<Uuid, Vec<PathBuf>>,
    /// `Some(false)` from a first start until Jnana writes in
    /// [`paths::default_root`] or the person opens it: only then is that
    /// folder not read unasked. `None`: an earlier version's user.
    pub default_root_used: Option<bool>,
}

impl Settings {
    /// Every setting that can be read; an error when the file is not JSON.
    pub fn load(dir: &Path) -> Result<Self> {
        let path = dir.join(SETTINGS_FILE);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => {
                jnana_db::files::note_read(&path, false);
                return Err(e).with_context(|| format!("reading {}", path.display()));
            }
        };
        let read = jnana_db::files::salvage::<Self>(&bytes);
        jnana_db::files::note_read(&path, read.as_ref().is_some_and(|(_, whole)| *whole));
        read.map(|(settings, _)| settings).with_context(|| format!("parsing {}", path.display()))
    }

    pub fn save(&self, dir: &Path) -> Result<()> {
        let mut json = serde_json::to_vec_pretty(self)?;
        json.push(b'\n');
        let path = dir.join(SETTINGS_FILE);
        let reads_whole = |old: &[u8]| serde_json::from_slice::<Self>(old).is_ok();
        jnana_db::files::save(&path, reads_whole, || crate::fsio::write_atomic(&path, &json))
            .with_context(|| format!("writing {}", path.display()))
    }

    pub fn root(&self) -> PathBuf {
        self.root.clone().unwrap_or_else(paths::default_root)
    }

    pub fn folders(&self, conn: Uuid) -> &[PathBuf] {
        self.folders.get(&conn).map(Vec::as_slice).unwrap_or_default()
    }

    /// Adds `path` to the connection's list; `false` when it is already
    /// listed (or is `jnana_folder`, which is always listed first).
    pub fn add_folder(&mut self, conn: Uuid, path: PathBuf, jnana_folder: &Path) -> bool {
        let path = paths::normalize(&path);
        if paths::same_path(&path, jnana_folder) {
            return false;
        }
        let list = self.folders.entry(conn).or_default();
        if list.iter().any(|p| paths::same_path(p, &path)) {
            return false;
        }
        list.push(path);
        true
    }

    /// Unlists `path` for the connection; `false` when it was not listed.
    pub fn remove_folder(&mut self, conn: Uuid, path: &Path) -> bool {
        let Some(list) = self.folders.get_mut(&conn) else { return false };
        let before = list.len();
        list.retain(|p| !paths::same_path(p, path));
        let removed = list.len() != before;
        if list.is_empty() {
            self.folders.remove(&conn);
        }
        removed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        std::env::temp_dir().join(format!("jnana-scripts-settings-{}", Uuid::new_v4()))
    }

    #[test]
    fn folders_are_per_connection_and_persist() {
        let dir = temp_dir();
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let jnana = Path::new("/docs/Jnana/a");
        let mut s = Settings::default();
        assert!(s.add_folder(a, "/repos/reports".into(), jnana));
        assert!(s.add_folder(a, "/repos/recon".into(), jnana));
        assert!(!s.add_folder(a, "/repos/reports/".into(), jnana), "listed once");
        assert!(!s.add_folder(a, "/repos/x/../reports".into(), jnana), "listed once");
        assert!(!s.add_folder(a, jnana.into(), jnana), "the Jnana folder is always there");
        assert!(s.add_folder(b, "/repos/reports".into(), jnana), "never shared between connections");
        s.save_new = SaveNewMode::Ask;
        s.root = Some("/elsewhere".into());
        s.save(&dir).unwrap();

        let loaded = Settings::load(&dir).unwrap();
        assert_eq!(loaded, s);
        assert_eq!(loaded.folders(a), [PathBuf::from("/repos/reports"), PathBuf::from("/repos/recon")]);
        assert_eq!(loaded.root(), PathBuf::from("/elsewhere"));

        let mut s = loaded;
        assert!(s.remove_folder(a, Path::new("/repos/reports")));
        assert!(!s.remove_folder(a, Path::new("/repos/reports")));
        assert_eq!(s.folders(a), [PathBuf::from("/repos/recon")]);
        assert_eq!(s.folders(b), [PathBuf::from("/repos/reports")]);
        assert!(s.remove_folder(b, Path::new("/repos/reports")));
        assert!(!s.folders.contains_key(&b), "an empty list is dropped");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_file_is_the_defaults() {
        let s = Settings::load(&temp_dir()).unwrap();
        assert_eq!(s, Settings::default());
        assert_eq!(s.save_new, SaveNewMode::JnanaFolder);
        assert_eq!(s.root(), paths::default_root());
    }

    #[test]
    fn reads_older_or_partial_files() {
        let dir = temp_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(SETTINGS_FILE), r#"{"save_new":"ask","unknown":1}"#).unwrap();
        let s = Settings::load(&dir).unwrap();
        assert_eq!(s.save_new, SaveNewMode::Ask);
        assert!(s.folders.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
