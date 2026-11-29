//! Persistence of connection profiles and preferences as JSON files in the OS
//! config directory (`<config_dir>/jnana/`), overridable with `JNANA_CONFIG_DIR`.
//!
//! Files are written atomically (temp file + rename) and, on Unix, with mode
//! 0600 because profiles may contain passwords.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, anyhow};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use super::ConnectionProfile;

const CONNECTIONS_FILE: &str = "connections.json";
const PREFERENCES_FILE: &str = "preferences.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// Maximum rows fetched per result set.
    pub row_limit: usize,
    pub theme: ThemeMode,
    /// Editor font size in points.
    pub editor_font_size: f32,
    /// Show statements Jnana issues itself (schema browsing, cancel, ...) in
    /// the activity view.
    pub show_internal_activity: bool,
    /// Ask before running UPDATE / DELETE without a WHERE clause.
    pub confirm_unbounded_writes: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            row_limit: 10_000,
            theme: ThemeMode::System,
            editor_font_size: 14.0,
            show_internal_activity: true,
            confirm_unbounded_writes: true,
        }
    }
}

/// A directory holding Jnana's settings files.
#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
}

impl Store {
    /// `$JNANA_CONFIG_DIR` if set, else `<OS config dir>/jnana`.
    pub fn default_dir() -> Result<PathBuf> {
        if let Some(dir) = std::env::var_os("JNANA_CONFIG_DIR").filter(|d| !d.is_empty()) {
            return Ok(PathBuf::from(dir));
        }
        dirs::config_dir().map(|d| d.join("jnana")).ok_or_else(|| anyhow!("no configuration directory on this system"))
    }

    /// The store at [`Store::default_dir`].
    pub fn open_default() -> Result<Self> {
        Ok(Self::at(Self::default_dir()?))
    }

    /// A store at an explicit directory (created on first save).
    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn connections_path(&self) -> PathBuf {
        self.dir.join(CONNECTIONS_FILE)
    }

    pub fn preferences_path(&self) -> PathBuf {
        self.dir.join(PREFERENCES_FILE)
    }

    /// All saved profiles; empty when the file does not exist yet. A file that
    /// exists but cannot be parsed is an error, so it is never silently overwritten.
    pub fn load_profiles(&self) -> Result<Vec<ConnectionProfile>> {
        Ok(read_json(&self.connections_path())?.unwrap_or_default())
    }

    pub fn save_profiles(&self, profiles: &[ConnectionProfile]) -> Result<()> {
        write_json(&self.dir, CONNECTIONS_FILE, &profiles)
    }

    /// Inserts `profile`, or replaces the saved profile with the same id in place.
    /// Returns the updated list.
    pub fn upsert_profile(&self, profile: ConnectionProfile) -> Result<Vec<ConnectionProfile>> {
        let mut all = self.load_profiles()?;
        match all.iter_mut().find(|p| p.id == profile.id) {
            Some(slot) => *slot = profile,
            None => all.push(profile),
        }
        self.save_profiles(&all)?;
        Ok(all)
    }

    /// Removes the profile with `id` (no-op if absent). Returns the updated list.
    pub fn delete_profile(&self, id: uuid::Uuid) -> Result<Vec<ConnectionProfile>> {
        let mut all = self.load_profiles()?;
        let before = all.len();
        all.retain(|p| p.id != id);
        if all.len() != before {
            self.save_profiles(&all)?;
        }
        Ok(all)
    }

    /// Saved preferences, or defaults when none are saved. Unknown or missing
    /// fields fall back to their defaults.
    pub fn load_preferences(&self) -> Result<Preferences> {
        Ok(read_json(&self.preferences_path())?.unwrap_or_default())
    }

    pub fn save_preferences(&self, prefs: &Preferences) -> Result<()> {
        write_json(&self.dir, PREFERENCES_FILE, prefs)
    }
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).with_context(|| format!("parsing {}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

fn write_json<T: Serialize + ?Sized>(dir: &Path, name: &str, value: &T) -> Result<()> {
    create_private_dir(dir)?;
    let path = dir.join(name);
    let tmp = dir.join(format!(".{name}.{}.tmp", uuid::Uuid::new_v4().simple()));
    let json = serde_json::to_vec_pretty(value)?;
    let result = (|| -> Result<()> {
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp).with_context(|| format!("creating {}", tmp.display()))?;
        file.write_all(&json)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, &path).with_context(|| format!("replacing {}", path.display()))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn create_private_dir(dir: &Path) -> Result<()> {
    if dir.is_dir() {
        return Ok(());
    }
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        builder.mode(0o700);
    }
    builder.create(dir).with_context(|| format!("creating {}", dir.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Engine;

    fn temp_store() -> Store {
        Store::at(std::env::temp_dir().join(format!("jnana-store-test-{}", uuid::Uuid::new_v4().simple())))
    }

    #[test]
    fn profiles_roundtrip() {
        let store = temp_store();
        assert!(store.load_profiles().unwrap().is_empty());

        let mut a = ConnectionProfile::new(Engine::Postgres);
        a.name = "local pg".into();
        a.password = "secret".into();
        let b = ConnectionProfile::new(Engine::Oracle);
        store.upsert_profile(a.clone()).unwrap();
        store.upsert_profile(b.clone()).unwrap();

        a.name = "renamed".into();
        let all = store.upsert_profile(a.clone()).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].name, "renamed");

        let loaded = store.load_profiles().unwrap();
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].password, "secret");
        assert_eq!(loaded[1].engine, Engine::Oracle);

        let all = store.delete_profile(a.id).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(store.load_profiles().unwrap()[0].id, b.id);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(store.connections_path()).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // No temp files left behind.
        let leftovers = fs::read_dir(store.dir()).unwrap().filter(|e| {
            e.as_ref().unwrap().file_name().to_string_lossy().ends_with(".tmp")
        });
        assert_eq!(leftovers.count(), 0);
        fs::remove_dir_all(store.dir()).unwrap();
    }

    #[test]
    fn preferences_defaults_and_roundtrip() {
        let store = temp_store();
        assert_eq!(store.load_preferences().unwrap(), Preferences::default());
        let prefs = Preferences {
            row_limit: 500,
            theme: ThemeMode::Dark,
            editor_font_size: 16.0,
            show_internal_activity: false,
            confirm_unbounded_writes: false,
        };
        store.save_preferences(&prefs).unwrap();
        assert_eq!(store.load_preferences().unwrap(), prefs);
        let text = fs::read_to_string(store.preferences_path()).unwrap();
        assert!(text.contains("\"dark\""));

        // Partial files keep defaults for missing fields.
        fs::write(store.preferences_path(), r#"{"theme":"light"}"#).unwrap();
        let p = store.load_preferences().unwrap();
        assert_eq!(p.theme, ThemeMode::Light);
        assert_eq!(p.row_limit, 10_000);
        assert!(p.show_internal_activity && p.confirm_unbounded_writes);
        fs::remove_dir_all(store.dir()).unwrap();
    }

    #[test]
    fn corrupt_file_is_an_error() {
        let store = temp_store();
        create_private_dir(store.dir()).unwrap();
        fs::write(store.connections_path(), "{not json").unwrap();
        assert!(store.load_profiles().is_err());
        fs::remove_dir_all(store.dir()).unwrap();
    }
}
