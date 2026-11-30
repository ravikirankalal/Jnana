//! Persistence of connection profiles and preferences as JSON files in the OS
//! config directory (`<config_dir>/jnana/`), overridable with `JNANA_CONFIG_DIR`.
//!
//! Connection passwords live in the OS keychain (macOS Keychain, Secret Service
//! on Linux, Windows Credential Manager), keyed by profile id, and
//! `connections.json` stores them empty. Without a usable keychain (e.g. a
//! headless Linux box without a Secret Service) they stay in the file, which
//! [`Store::password_storage`] reports so the UI can say so.
//!
//! Files are written atomically (temp file + rename) and, on Unix, with mode
//! 0600 because they may contain passwords.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, anyhow};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use super::{ConnectionProfile, ObjectKind};

const CONNECTIONS_FILE: &str = "connections.json";
/// Keychain service name; the account is the profile id.
const KEYCHAIN_SERVICE: &str = "dev.jnana.connections";
const PREFERENCES_FILE: &str = "preferences.json";
pub(crate) const HISTORY_FILE: &str = "history.jsonl";
const COLUMN_PINS_FILE: &str = "column-pins.json";
/// Pin sets kept; beyond this the least recently changed ones are dropped.
const COLUMN_PINS_MAX: usize = 500;
const FAVORITES_FILE: &str = "favorites.json";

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
    /// Show each result column's server type under its name. Off by default:
    /// the header's tooltip has it.
    pub show_column_types: bool,
    /// How the sidebar groups and sorts the schema tree.
    pub sidebar: SidebarPrefs,
}

/// The sidebar's Group and sort menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SidebarPrefs {
    pub group_by: SidebarGroup,
    pub sort_by: SidebarSort,
    /// Show the Recent section (this connection's last statements).
    pub show_recent: bool,
}

impl Default for SidebarPrefs {
    fn default() -> Self {
        Self { group_by: SidebarGroup::Schema, sort_by: SidebarSort::Name, show_recent: true }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarGroup {
    #[default]
    Schema,
    ObjectType,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarSort {
    #[default]
    Name,
    /// Largest first.
    Size,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            row_limit: 10_000,
            theme: ThemeMode::System,
            editor_font_size: 14.0,
            show_internal_activity: true,
            confirm_unbounded_writes: true,
            show_column_types: false,
            sidebar: SidebarPrefs::default(),
        }
    }
}

/// The result-grid columns the user pinned, one set per result shape, most
/// recently changed first. The key is opaque here; the query crate derives it
/// (source table or column names). Column names are kept in pin order.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColumnPins {
    sets: Vec<PinnedSet>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct PinnedSet {
    key: String,
    columns: Vec<String>,
}

impl ColumnPins {
    /// The pinned column names remembered under `key`, in pin order.
    pub fn get(&self, key: &str) -> &[String] {
        self.sets.iter().find(|s| s.key == key).map(|s| s.columns.as_slice()).unwrap_or_default()
    }

    /// Remembers `columns` under `key` as the most recent set; no columns
    /// forgets the key.
    pub fn set(&mut self, key: &str, columns: Vec<String>) {
        self.sets.retain(|s| s.key != key);
        if !columns.is_empty() {
            self.sets.insert(0, PinnedSet { key: key.to_string(), columns });
            self.sets.truncate(COLUMN_PINS_MAX);
        }
    }

    pub fn len(&self) -> usize {
        self.sets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sets.is_empty()
    }
}

/// The tables and views the user marked as favorites, per connection profile,
/// in the order they were added. An object is identified by its schema and
/// name; its kind is kept so an object that is not loaded (or no longer
/// exists) can still be drawn and opened. Favorites of a removed profile stay
/// in the file, unused.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FavoriteTables {
    favorites: Vec<FavoriteTable>,
}

/// One favorite: a table, view or materialized view of one connection profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FavoriteTable {
    connection: uuid::Uuid,
    schema: String,
    name: String,
    kind: ObjectKind,
}

impl FavoriteTable {
    pub fn new(connection: uuid::Uuid, schema: impl Into<String>, name: impl Into<String>, kind: ObjectKind) -> Self {
        Self { connection, schema: schema.into(), name: name.into(), kind }
    }

    /// The connection profile's id.
    pub fn connection(&self) -> uuid::Uuid {
        self.connection
    }

    pub fn schema(&self) -> &str {
        &self.schema
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The kind the object had when it was last marked or seen.
    pub fn kind(&self) -> ObjectKind {
        self.kind
    }

    fn is(&self, connection: uuid::Uuid, schema: &str, name: &str) -> bool {
        self.connection == connection && self.schema == schema && self.name == name
    }
}

impl FavoriteTables {
    /// The favorites of `connection`, in the order they were added.
    pub fn of(&self, connection: uuid::Uuid) -> impl Iterator<Item = &FavoriteTable> {
        self.favorites.iter().filter(move |f| f.connection == connection)
    }

    pub fn contains(&self, connection: uuid::Uuid, schema: &str, name: &str) -> bool {
        self.favorites.iter().any(|f| f.is(connection, schema, name))
    }

    /// Adds `favorite` after the others. Returns false when it already was
    /// one; its kind is updated and it keeps its place.
    pub fn add(&mut self, favorite: FavoriteTable) -> bool {
        match self.favorites.iter_mut().find(|f| f.is(favorite.connection, &favorite.schema, &favorite.name)) {
            Some(existing) => {
                existing.kind = favorite.kind;
                false
            }
            None => {
                self.favorites.push(favorite);
                true
            }
        }
    }

    /// Removes a favorite. Returns false when it was not one.
    pub fn remove(&mut self, connection: uuid::Uuid, schema: &str, name: &str) -> bool {
        let before = self.favorites.len();
        self.favorites.retain(|f| !f.is(connection, schema, name));
        self.favorites.len() != before
    }

    /// Adds `favorite`, or removes it when it already is one. Returns whether
    /// it is a favorite now.
    pub fn toggle(&mut self, favorite: FavoriteTable) -> bool {
        if self.remove(favorite.connection, &favorite.schema, &favorite.name) {
            false
        } else {
            self.favorites.push(favorite);
            true
        }
    }

    pub fn len(&self) -> usize {
        self.favorites.len()
    }

    pub fn is_empty(&self) -> bool {
        self.favorites.is_empty()
    }
}

/// Where connection passwords are kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordStorage {
    /// The OS keychain; `connections.json` holds no passwords.
    Keychain,
    /// `connections.json` itself (mode 0600 on Unix): no keychain available.
    File,
}

impl PasswordStorage {
    pub fn label(self) -> &'static str {
        match self {
            PasswordStorage::Keychain => keychain::NAME,
            PasswordStorage::File => "the settings file",
        }
    }
}

/// A directory holding Jnana's settings files.
#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
    passwords: std::sync::OnceLock<PasswordStorage>,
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
        Self { dir: dir.into(), passwords: std::sync::OnceLock::new() }
    }

    /// Forces where passwords go instead of probing the keychain (tests, or a
    /// user preference). `JNANA_NO_KEYCHAIN=1` forces [`PasswordStorage::File`].
    pub fn with_password_storage(self, storage: PasswordStorage) -> Self {
        let passwords = std::sync::OnceLock::new();
        let _ = passwords.set(storage);
        Self { passwords, ..self }
    }

    /// Where passwords are kept, probing the keychain on first use.
    pub fn password_storage(&self) -> PasswordStorage {
        *self.passwords.get_or_init(|| {
            if std::env::var_os("JNANA_NO_KEYCHAIN").is_some_and(|v| v == "1") {
                PasswordStorage::File
            } else if keychain::available() {
                PasswordStorage::Keychain
            } else {
                PasswordStorage::File
            }
        })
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

    pub fn history_path(&self) -> PathBuf {
        self.dir.join(HISTORY_FILE)
    }

    /// Opens (and compacts) the query history in this store's directory.
    pub fn open_history(&self) -> Result<std::sync::Arc<crate::History>> {
        crate::History::open(&self.dir, crate::history::DEFAULT_CAP).map(std::sync::Arc::new)
    }

    /// All saved profiles; empty when the file does not exist yet. A file that
    /// exists but cannot be parsed is an error, so it is never silently overwritten.
    ///
    /// With the keychain, passwords are filled in from it; plaintext passwords
    /// still in the file (older versions, or saved while no keychain was
    /// available) are moved into the keychain and removed from the file.
    pub fn load_profiles(&self) -> Result<Vec<ConnectionProfile>> {
        let mut profiles: Vec<ConnectionProfile> = read_json(&self.connections_path())?.unwrap_or_default();
        if self.password_storage() == PasswordStorage::Keychain {
            let mut migrate = false;
            for p in &mut profiles {
                if p.password.is_empty() {
                    if let Some(pw) = keychain::get(p.id) {
                        p.password = pw;
                    }
                } else {
                    migrate = true;
                }
            }
            if migrate {
                // Best effort: on failure the passwords simply stay in the file.
                let _ = self.save_profiles(&profiles);
            }
        }
        Ok(profiles)
    }

    /// Writes all profiles. With the keychain, each password goes there and the
    /// file gets an empty one; a password the keychain refuses stays in the file.
    pub fn save_profiles(&self, profiles: &[ConnectionProfile]) -> Result<()> {
        if self.password_storage() == PasswordStorage::File {
            return write_json(&self.dir, CONNECTIONS_FILE, &profiles);
        }
        let stored: Vec<ConnectionProfile> = profiles
            .iter()
            .map(|p| {
                let mut p = p.clone();
                let in_keychain = if p.password.is_empty() { keychain::delete(p.id) } else { keychain::set(p.id, &p.password) };
                if in_keychain {
                    p.password.clear();
                }
                p
            })
            .collect();
        write_json(&self.dir, CONNECTIONS_FILE, &stored)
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
        if self.password_storage() == PasswordStorage::Keychain {
            keychain::delete(id);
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

    pub fn column_pins_path(&self) -> PathBuf {
        self.dir.join(COLUMN_PINS_FILE)
    }

    /// Remembered column pins, or none when nothing is saved yet.
    pub fn load_column_pins(&self) -> Result<ColumnPins> {
        Ok(read_json(&self.column_pins_path())?.unwrap_or_default())
    }

    pub fn save_column_pins(&self, pins: &ColumnPins) -> Result<()> {
        write_json(&self.dir, COLUMN_PINS_FILE, pins)
    }

    pub fn favorites_path(&self) -> PathBuf {
        self.dir.join(FAVORITES_FILE)
    }

    /// Favorite tables, or none when nothing is saved yet. A file that cannot
    /// be parsed is an error; callers treat it as no favorites.
    pub fn load_favorites(&self) -> Result<FavoriteTables> {
        Ok(read_json(&self.favorites_path())?.unwrap_or_default())
    }

    pub fn save_favorites(&self, favorites: &FavoriteTables) -> Result<()> {
        write_json(&self.dir, FAVORITES_FILE, favorites)
    }
}

/// Thin wrapper over the `keyring` crate; every failure means "not stored there".
#[cfg(any(unix, windows))]
mod keychain {
    use super::KEYCHAIN_SERVICE;

    #[cfg(target_os = "macos")]
    pub const NAME: &str = "the macOS Keychain";
    #[cfg(windows)]
    pub const NAME: &str = "Windows Credential Manager";
    #[cfg(all(unix, not(target_os = "macos")))]
    pub const NAME: &str = "the Secret Service keyring";

    fn entry(account: &str) -> Option<keyring::Entry> {
        keyring::Entry::new(KEYCHAIN_SERVICE, account).ok()
    }

    /// Whether the platform store answers at all (a missing entry is an answer).
    pub fn available() -> bool {
        match entry("availability-probe").map(|e| e.get_password()) {
            Some(Ok(_)) | Some(Err(keyring::Error::NoEntry)) => true,
            _ => false,
        }
    }

    pub fn get(id: uuid::Uuid) -> Option<String> {
        entry(&id.to_string())?.get_password().ok()
    }

    pub fn set(id: uuid::Uuid, password: &str) -> bool {
        entry(&id.to_string()).is_some_and(|e| e.set_password(password).is_ok())
    }

    /// True when no entry is left.
    pub fn delete(id: uuid::Uuid) -> bool {
        match entry(&id.to_string()).map(|e| e.delete_credential()) {
            Some(Ok(())) | Some(Err(keyring::Error::NoEntry)) => true,
            _ => false,
        }
    }
}

#[cfg(not(any(unix, windows)))]
mod keychain {
    pub const NAME: &str = "no keychain";
    pub fn available() -> bool {
        false
    }
    pub fn get(_: uuid::Uuid) -> Option<String> {
        None
    }
    pub fn set(_: uuid::Uuid, _: &str) -> bool {
        false
    }
    pub fn delete(_: uuid::Uuid) -> bool {
        false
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
    let mut json = serde_json::to_vec_pretty(value)?;
    json.push(b'\n');
    write_atomic(dir, name, &json)
}

/// Replaces `dir/name` with `bytes` atomically (temp file, fsync, rename),
/// creating it 0600 on Unix.
pub(crate) fn write_atomic(dir: &Path, name: &str, json: &[u8]) -> Result<()> {
    create_private_dir(dir)?;
    let path = dir.join(name);
    let tmp = dir.join(format!(".{name}.{}.tmp", uuid::Uuid::new_v4().simple()));
    let result = (|| -> Result<()> {
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp).with_context(|| format!("creating {}", tmp.display()))?;
        file.write_all(json)?;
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

pub(crate) fn create_private_dir(dir: &Path) -> Result<()> {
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
            .with_password_storage(PasswordStorage::File)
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
            show_column_types: true,
            sidebar: SidebarPrefs { group_by: SidebarGroup::ObjectType, sort_by: SidebarSort::Size, show_recent: false },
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
        assert_eq!(p.sidebar, SidebarPrefs::default());
        assert!(p.sidebar.show_recent);
        fs::remove_dir_all(store.dir()).unwrap();
    }

    #[test]
    fn file_fallback_keeps_passwords_in_the_file() {
        let store = temp_store();
        assert_eq!(store.password_storage(), PasswordStorage::File);
        let mut p = ConnectionProfile::new(Engine::MySql);
        p.password = "pw".into();
        store.upsert_profile(p.clone()).unwrap();
        let text = fs::read_to_string(store.connections_path()).unwrap();
        assert!(text.contains("\"password\": \"pw\""), "{text}");
        assert_eq!(store.load_profiles().unwrap()[0].password, "pw");
        store.delete_profile(p.id).unwrap();
        assert!(store.load_profiles().unwrap().is_empty());
        fs::remove_dir_all(store.dir()).unwrap();
    }

    #[test]
    fn column_pins_roundtrip() {
        let store = temp_store();
        assert!(store.load_column_pins().unwrap().is_empty());
        let mut pins = ColumnPins::default();
        pins.set("table:a", vec!["ID".into(), "NAME".into()]);
        pins.set("columns:b", vec!["x".into()]);
        store.save_column_pins(&pins).unwrap();
        let loaded = store.load_column_pins().unwrap();
        assert_eq!(loaded, pins);
        assert_eq!(loaded.get("table:a"), ["ID", "NAME"]);
        assert!(loaded.get("missing").is_empty());
        let text = fs::read_to_string(store.column_pins_path()).unwrap();
        assert!(text.contains("\"table:a\""), "{text}");
        fs::remove_dir_all(store.dir()).unwrap();
    }

    #[test]
    fn column_pins_keep_the_most_recent_sets() {
        let mut pins = ColumnPins::default();
        for i in 0..COLUMN_PINS_MAX + 5 {
            pins.set(&format!("k{i}"), vec!["c".into()]);
        }
        assert_eq!(pins.len(), COLUMN_PINS_MAX);
        assert!(pins.get("k0").is_empty());
        assert_eq!(pins.get(&format!("k{}", COLUMN_PINS_MAX + 4)), ["c"]);
        // Re-setting moves a key to the front; no columns forgets it.
        pins.set("k10", vec!["d".into()]);
        assert_eq!(pins.get("k10"), ["d"]);
        pins.set("k10", Vec::new());
        assert!(pins.get("k10").is_empty());
        assert_eq!(pins.len(), COLUMN_PINS_MAX - 1);
    }

    #[test]
    fn favorites_keep_their_order_per_connection() {
        let (a, b) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
        let mut favs = FavoriteTables::default();
        assert!(favs.add(FavoriteTable::new(a, "shop", "orders", ObjectKind::Table)));
        assert!(favs.add(FavoriteTable::new(b, "shop", "orders", ObjectKind::Table)));
        assert!(favs.add(FavoriteTable::new(a, "audit", "log", ObjectKind::View)));
        assert!(favs.add(FavoriteTable::new(a, "shop", "customers", ObjectKind::Table)));
        let names = |favs: &FavoriteTables, id| favs.of(id).map(|f| format!("{}.{}", f.schema(), f.name())).collect::<Vec<_>>();
        assert_eq!(names(&favs, a), ["shop.orders", "audit.log", "shop.customers"]);
        assert_eq!(names(&favs, b), ["shop.orders"]);
        assert!(favs.contains(a, "audit", "log") && !favs.contains(b, "audit", "log"));

        // Adding again keeps the place and refreshes the kind.
        assert!(!favs.add(FavoriteTable::new(a, "shop", "orders", ObjectKind::View)));
        assert_eq!(names(&favs, a)[0], "shop.orders");
        assert_eq!(favs.of(a).next().unwrap().kind(), ObjectKind::View);

        // Removing is per connection; a toggle re-adds at the end.
        assert!(favs.remove(a, "shop", "orders"));
        assert!(!favs.remove(a, "shop", "orders"));
        assert!(favs.contains(b, "shop", "orders"));
        assert!(favs.toggle(FavoriteTable::new(a, "shop", "orders", ObjectKind::Table)));
        assert_eq!(names(&favs, a), ["audit.log", "shop.customers", "shop.orders"]);
        assert!(!favs.toggle(FavoriteTable::new(a, "audit", "log", ObjectKind::View)));
        assert_eq!(favs.len(), 3);
        // Names are exact: Oracle's ORDERS is not Postgres's orders.
        assert!(!favs.contains(a, "SHOP", "ORDERS"));
    }

    #[test]
    fn favorites_roundtrip_and_corrupt_file() {
        let store = temp_store();
        assert!(store.load_favorites().unwrap().is_empty());
        let id = uuid::Uuid::new_v4();
        let mut favs = FavoriteTables::default();
        favs.add(FavoriteTable::new(id, "RKALAL", "ORDERS", ObjectKind::Table));
        favs.add(FavoriteTable::new(id, "RKALAL", "SALES_MV", ObjectKind::MaterializedView));
        store.save_favorites(&favs).unwrap();
        assert_eq!(store.load_favorites().unwrap(), favs);
        let text = fs::read_to_string(store.favorites_path()).unwrap();
        assert!(text.contains("\"materialized_view\"") && text.contains(&id.to_string()), "{text}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(store.favorites_path()).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        fs::write(store.favorites_path(), "{\"favorites\": [{\"connection\": 1").unwrap();
        assert!(store.load_favorites().is_err());
        fs::remove_dir_all(store.dir()).unwrap();
    }

    #[test]
    fn keychain_probe_never_panics() {
        // Headless CI has no keychain; either answer is fine, it must not hang or panic.
        let s = Store::at(std::env::temp_dir()).password_storage();
        assert!(matches!(s, PasswordStorage::Keychain | PasswordStorage::File));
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
