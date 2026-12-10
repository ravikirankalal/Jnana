//! Persistence of connection profiles and preferences as JSON files in the OS
//! config directory (`<config_dir>/jnana/`), overridable with `JNANA_CONFIG_DIR`.
//!
//! Connection passwords live in the OS keychain (macOS Keychain, Secret Service
//! on Linux, Windows Credential Manager) in **one** item: a JSON map keyed by
//! profile id (see [`vault`]). macOS asks once per item whenever the app's
//! binary changes, so one item means at most one prompt per update, however
//! many connections are saved. The item is read once per process and cached.
//! `connections.json` stores the passwords empty. Without a usable keychain
//! (e.g. a headless Linux box without a Secret Service) they stay in the file,
//! which [`Store::password_storage`] reports so the UI can say so.
//! [`PasswordSource::AskEachTime`] profiles store no password anywhere.
//!
//! Files are written atomically (temp file + rename) and, on Unix, with mode
//! 0600 because they may contain passwords.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, anyhow};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use super::{ConnectionProfile, ObjectKind, PasswordSource};

pub use vault::{SecretStore, Vault};

const CONNECTIONS_FILE: &str = "connections.json";
const RECENT_HOSTS_FILE: &str = "recent-hosts.json";
/// Keychain service name. The vault is the account [`vault::VAULT_ACCOUNT`];
/// before phase 3 each profile had its own item, the account being its id.
const KEYCHAIN_SERVICE: &str = "dev.jnana.connections";
const PREFERENCES_FILE: &str = "preferences.json";
pub(crate) const HISTORY_FILE: &str = "history.jsonl";
const COLUMN_PINS_FILE: &str = "column-pins.json";
const HINT_USES_FILE: &str = "hint-uses.json";
/// Pin sets kept; beyond this the least recently changed ones are dropped.
const COLUMN_PINS_MAX: usize = 500;
const FAVORITES_FILE: &str = "favorites.json";
/// Kept-both pairs and merge aliases (phase 15a).
const LINKS_FILE: &str = "connection-links.json";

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
    /// What History keeps (phase 7); apply a change with
    /// [`crate::History::set_limits`].
    pub history: crate::history::HistoryLimits,
    /// What a new terminal tab starts with, per engine
    /// ([`crate::console::Console::new_with`]).
    pub terminal: crate::console::TerminalDefaults,
    /// What AI agents may do over MCP (docs/AGENTS.md); off by default.
    pub agents: crate::agents::AgentPrefs,
    /// Query names (phase 12, Preferences › Editor › Query names).
    pub names: NamePrefs,
    /// Autocomplete (phase 13, Preferences › Editor › Suggestions).
    pub suggestions: SuggestPrefs,
    /// Reopen a connection's tabs when it connects again (phase 14l,
    /// Preferences › General). On by default; an older file loads with it on.
    pub reopen_tabs: bool,
}

/// What the editors suggest while you type (phase 13). All on by default; a
/// preferences file from before phase 13 loads with these defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SuggestPrefs {
    /// Grey text after the caret: the one best next step.
    pub grey: bool,
    /// The list's Words group: keywords, tables, columns.
    pub words: bool,
    /// Suggestions from this connection's History (continuations and
    /// whole recent queries).
    pub history: bool,
    /// "Show keys next to suggestions": keycaps and their hairline marks.
    pub key_hints: bool,
    /// Suggest at the terminal prompt too.
    pub terminal: bool,
}

impl Default for SuggestPrefs {
    fn default() -> Self {
        Self { grey: true, words: true, history: true, key_hints: true, terminal: true }
    }
}

/// How often each suggestion key was used (phase 13): after ten uses a key's
/// keycap shortens to a hairline mark. Kept in its own file, not in
/// Preferences, so a Preferences save from a window holding an older copy
/// never sets the counts back.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HintUses {
    /// Tab took a grey word.
    pub tab: u32,
    /// → at a line's end, or ⌘→ / Ctrl+→, took all the grey text.
    pub take_all: u32,
}

/// Which suggestion key was used, for [`Store::bump_hint_use`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HintKey {
    Tab,
    TakeAll,
}

impl HintUses {
    /// Uses after which a key's keycap becomes a hairline mark.
    pub const SHORTEN_AFTER: u32 = 10;

    pub fn get(&self, key: HintKey) -> u32 {
        match key {
            HintKey::Tab => self.tab,
            HintKey::TakeAll => self.take_all,
        }
    }

    /// Whether `key`'s hint is drawn as a mark rather than a keycap.
    pub fn shortened(&self, key: HintKey) -> bool {
        self.get(key) >= Self::SHORTEN_AFTER
    }
}

/// When Jnana names queries (phase 12). All on by default; a preferences
/// file from before phase 12 loads with these defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NamePrefs {
    /// Name a query without a name when it runs.
    pub on_run: bool,
    /// Rewrite a Jnana name when the query changed since it was named.
    pub rename_on_change: bool,
    /// Name queries in .sql files too, not only query and scratch tabs.
    pub in_files: bool,
    /// Name terminal runs (kept in History).
    pub in_terminal: bool,
}

impl Default for NamePrefs {
    fn default() -> Self {
        Self { on_run: true, rename_on_change: true, in_files: true, in_terminal: true }
    }
}

/// The sidebar's Group and sort menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SidebarPrefs {
    pub group_by: SidebarGroup,
    pub sort_by: SidebarSort,
}

impl Default for SidebarPrefs {
    fn default() -> Self {
        Self { group_by: SidebarGroup::Schema, sort_by: SidebarSort::Name }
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
            editor_font_size: 13.0,
            show_internal_activity: true,
            confirm_unbounded_writes: true,
            show_column_types: false,
            sidebar: SidebarPrefs::default(),
            history: crate::history::HistoryLimits::default(),
            terminal: crate::console::TerminalDefaults::default(),
            agents: crate::agents::AgentPrefs::default(),
            names: NamePrefs::default(),
            suggestions: SuggestPrefs::default(),
            reopen_tabs: true,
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

    /// The keys in stored order, most recent first.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.sets.iter().map(|s| s.key.as_str())
    }

    /// Moves the set under `from` to `to`, keeping its place in the order
    /// (a connection merge, phase 15g). When `to` already has a set, that one
    /// wins and `from`'s is dropped; an absent `from` changes nothing.
    pub fn rename(&mut self, from: &str, to: &str) {
        if from == to {
            return;
        }
        if self.sets.iter().any(|s| s.key == to) {
            self.sets.retain(|s| s.key != from);
        } else if let Some(s) = self.sets.iter_mut().find(|s| s.key == from) {
            s.key = to.to_string();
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
#[derive(Clone)]
pub struct Store {
    dir: PathBuf,
    /// Where passwords go, once decided ([`Store::password_storage`]);
    /// shared by the store's clones.
    passwords: std::sync::Arc<parking_lot::Mutex<Option<Resolved>>>,
    /// The single keychain item; the OS one is shared by every `Store` of the
    /// process, so it is read at most once.
    vault: std::sync::Arc<Vault>,
    /// The secrets come from [`Store::with_secret_store`]: `JNANA_NO_KEYCHAIN`
    /// (which tests set for their whole process) does not apply to them.
    explicit_secrets: bool,
}

/// Whether `JNANA_NO_KEYCHAIN=1` asks for File storage. Tests can say so
/// for their own thread instead of setting the process's environment.
fn no_keychain_env() -> bool {
    #[cfg(test)]
    if NO_KEYCHAIN_FOR_TEST.with(|v| v.get()) {
        return true;
    }
    std::env::var_os("JNANA_NO_KEYCHAIN").is_some_and(|v| v == "1")
}

#[cfg(test)]
thread_local! {
    /// Test-only: `JNANA_NO_KEYCHAIN=1` for this thread.
    static NO_KEYCHAIN_FOR_TEST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store").field("dir", &self.dir).field("passwords", &*self.passwords.lock()).finish()
    }
}

/// Where a store's passwords go, and whether the keychain was asked to
/// decide it (false when File was chosen on purpose: `JNANA_NO_KEYCHAIN`,
/// [`Store::with_password_storage`]).
#[derive(Debug, Clone, Copy)]
struct Resolved {
    storage: PasswordStorage,
    asked: bool,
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
        Self { dir: dir.into(), passwords: Default::default(), vault: Vault::os(), explicit_secrets: false }
    }

    /// Forces where passwords go instead of probing the keychain (tests, or a
    /// user preference). `JNANA_NO_KEYCHAIN=1` forces [`PasswordStorage::File`].
    pub fn with_password_storage(self, storage: PasswordStorage) -> Self {
        let passwords = Some(Resolved { storage, asked: false });
        Self { passwords: std::sync::Arc::new(parking_lot::Mutex::new(passwords)), ..self }
    }

    /// Uses `secrets` instead of the OS keychain (tests). Such a store
    /// always asks `secrets`, whatever `JNANA_NO_KEYCHAIN` says.
    pub fn with_secret_store(self, secrets: std::sync::Arc<dyn SecretStore>) -> Self {
        Self { vault: std::sync::Arc::new(Vault::new(secrets)), passwords: Default::default(), explicit_secrets: true, ..self }
    }

    /// Where passwords are kept. The first call reads the keychain item (the
    /// only keychain read of the process); a keychain that does not answer
    /// means [`PasswordStorage::File`].
    pub fn password_storage(&self) -> PasswordStorage {
        let mut passwords = self.passwords.lock();
        if let Some(r) = *passwords {
            return r.storage;
        }
        // A store given its own secret store always asks it.
        let r = if !self.explicit_secrets && no_keychain_env() {
            Resolved { storage: PasswordStorage::File, asked: false }
        } else if self.vault.load() {
            Resolved { storage: PasswordStorage::Keychain, asked: true }
        } else {
            Resolved { storage: PasswordStorage::File, asked: true }
        };
        *passwords = Some(r);
        r.storage
    }

    /// Why passwords fell back to File: the keychain was asked and did not
    /// answer (access denied, the item unreadable), with its error. `None`
    /// when the keychain answered, was not asked yet, or File was chosen on
    /// purpose (`JNANA_NO_KEYCHAIN`, [`Store::with_password_storage`]).
    pub fn keychain_error(&self) -> Option<String> {
        match *self.passwords.lock() {
            Some(Resolved { storage: PasswordStorage::File, asked: true }) => self.vault.error(),
            _ => None,
        }
    }

    /// After [`Store::keychain_error`]: forgets the failure so the next
    /// [`Store::password_storage`] (or profile load) asks the keychain
    /// again. False when there was no failure to forget.
    pub fn retry_keychain(&self) -> bool {
        let mut passwords = self.passwords.lock();
        if !matches!(*passwords, Some(Resolved { storage: PasswordStorage::File, asked: true })) {
            return false;
        }
        if !self.vault.reset_unavailable() {
            return false;
        }
        *passwords = None;
        true
    }

    /// The saved password of profile `id`, from the cached keychain item.
    pub fn password(&self, id: uuid::Uuid) -> Option<String> {
        (self.password_storage() == PasswordStorage::Keychain).then(|| self.vault.get(&id.to_string())).flatten()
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

    /// `history.db` (phase 7; `history.jsonl` before it, imported once).
    pub fn history_path(&self) -> PathBuf {
        self.dir.join(crate::history::HISTORY_DB)
    }

    /// Opens the query history in this store's directory, with the limits
    /// saved in Preferences (defaults when none are saved).
    pub fn open_history(&self) -> Result<std::sync::Arc<crate::History>> {
        let limits = self.load_preferences().map(|p| p.history).unwrap_or_default();
        crate::History::open(&self.dir, limits).map(std::sync::Arc::new)
    }

    /// All saved profiles; empty when the file does not exist yet. A file that
    /// exists but cannot be parsed is an error, so it is never silently overwritten.
    ///
    /// With the keychain, passwords (and SSH secrets) are filled in from the
    /// cached keychain item. The first time, the per-connection items of older
    /// versions are moved into it and deleted. Plaintext passwords still in the
    /// file (older versions, or saved while no keychain was available) are
    /// moved into the item and removed from the file.
    pub fn load_profiles(&self) -> Result<Vec<ConnectionProfile>> {
        let mut profiles: Vec<ConnectionProfile> = read_json(&self.connections_path())?.unwrap_or_default();
        // Profiles imported before the DBeaver import split a port typed into
        // the Host box ("10.0.0.5:1521") dial "[10.0.0.5:1521]:1521"; repair
        // them here. The file is rewritten on the next save.
        for p in &mut profiles {
            if let Some((host, port)) = crate::connect::split_port_from_host(&p.host) {
                p.host = host;
                p.port = port;
            }
        }
        if self.password_storage() == PasswordStorage::Keychain {
            if self.vault.needs_migration() {
                let ids: Vec<uuid::Uuid> = profiles.iter().map(|p| p.id).collect();
                self.vault.migrate_legacy(&ids);
            }
            let mut rewrite = false;
            for p in &mut profiles {
                if p.password_source == PasswordSource::AskEachTime {
                    rewrite |= !p.password.is_empty();
                    p.password.clear();
                } else if p.password.is_empty() {
                    if let Some(pw) = self.vault.get(&p.id.to_string()) {
                        p.password = pw;
                    }
                } else {
                    rewrite = true;
                }
                let id = p.id;
                if let Some(ssh) = &mut p.ssh {
                    for (hop, secret) in ssh.secrets_mut() {
                        if secret.is_empty() {
                            if let Some(s) = self.vault.get(&ssh_key(id, &hop)) {
                                *secret = s;
                            }
                        } else {
                            rewrite = true;
                        }
                    }
                }
            }
            if rewrite {
                // Best effort: on failure the passwords simply stay in the file.
                let _ = self.save_profiles(&profiles);
            }
        } else {
            for p in profiles.iter_mut().filter(|p| p.password_source == PasswordSource::AskEachTime) {
                p.password.clear();
            }
        }
        Ok(profiles)
    }

    /// Writes all profiles. With the keychain, the passwords and SSH secrets go
    /// into the one keychain item (written only when something changed) and
    /// the file gets them empty; if the keychain refuses, they stay in the
    /// file. "Ask each time" profiles store no password at all.
    ///
    /// An empty password or SSH secret in `profiles` keeps the saved one: a
    /// list read before a password was saved (another process, a merge) must
    /// never erase it. Only "ask each time" removes a saved password here;
    /// anything else the user removed goes through
    /// [`Store::save_profiles_clearing`].
    pub fn save_profiles(&self, profiles: &[ConnectionProfile]) -> Result<()> {
        self.save_profiles_clearing(profiles, &[])
    }

    /// [`Store::save_profiles`], also removing the saved secrets the user
    /// removed: an emptied password, a removed SSH hop or tunnel.
    pub fn save_profiles_clearing(&self, profiles: &[ConnectionProfile], cleared: &[SecretClear]) -> Result<()> {
        let mut stored: Vec<ConnectionProfile> = profiles.to_vec();
        for p in &mut stored {
            if p.password_source == PasswordSource::AskEachTime {
                p.password.clear();
            }
        }
        if self.password_storage() == PasswordStorage::File {
            return write_json(&self.dir, CONNECTIONS_FILE, &stored);
        }
        let in_keychain = self.vault.update(|map| {
            for clear in cleared {
                match clear {
                    SecretClear::Password(id) => {
                        map.remove(&id.to_string());
                    }
                    SecretClear::Ssh(id, hop) => {
                        map.remove(&ssh_key(*id, hop));
                    }
                    SecretClear::AllSsh(id) => {
                        let prefix = format!("{id}/ssh/");
                        map.retain(|k, _| !k.starts_with(&prefix));
                    }
                }
            }
            for p in &mut stored {
                let id = p.id.to_string();
                if p.password_source == PasswordSource::AskEachTime {
                    map.remove(&id);
                } else if !p.password.is_empty() {
                    map.insert(id, p.password.clone());
                }
                let pid = p.id;
                if let Some(ssh) = &mut p.ssh {
                    for (hop, secret) in ssh.secrets_mut() {
                        if !secret.is_empty() {
                            map.insert(ssh_key(pid, &hop), secret.clone());
                        }
                    }
                }
            }
        });
        if in_keychain {
            for p in &mut stored {
                p.password.clear();
                if let Some(ssh) = &mut p.ssh {
                    for (_, secret) in ssh.secrets_mut() {
                        secret.clear();
                    }
                }
            }
        }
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

    /// Removes the profile with `id` (no-op if absent) and its saved secrets.
    /// Returns the updated list.
    pub fn delete_profile(&self, id: uuid::Uuid) -> Result<Vec<ConnectionProfile>> {
        let mut all = self.load_profiles()?;
        let before = all.len();
        all.retain(|p| p.id != id);
        if all.len() != before {
            self.save_profiles(&all)?;
        }
        if self.password_storage() == PasswordStorage::Keychain {
            let key = id.to_string();
            let prefix = format!("{key}/");
            self.vault.update(|map| map.retain(|k, _| *k != key && !k.starts_with(&prefix)));
        }
        Ok(all)
    }

    pub fn recent_hosts_path(&self) -> PathBuf {
        self.dir.join(RECENT_HOSTS_FILE)
    }

    /// Hosts used recently, most recent first (see [`RecentHosts`]).
    pub fn load_recent_hosts(&self) -> Result<RecentHosts> {
        Ok(read_json(&self.recent_hosts_path())?.unwrap_or_default())
    }

    /// Records that `profile` connected (or was saved): its host moves to the
    /// top of the recent hosts. Returns the updated list.
    pub fn note_recent_host(&self, profile: &ConnectionProfile) -> Result<RecentHosts> {
        let mut recent = self.load_recent_hosts().unwrap_or_default();
        recent.note(profile);
        write_json(&self.dir, RECENT_HOSTS_FILE, &recent)?;
        Ok(recent)
    }

    /// Saved preferences, or defaults when none are saved. Unknown or missing
    /// fields fall back to their defaults.
    pub fn load_preferences(&self) -> Result<Preferences> {
        Ok(read_json(&self.preferences_path())?.unwrap_or_default())
    }

    pub fn save_preferences(&self, prefs: &Preferences) -> Result<()> {
        write_json(&self.dir, PREFERENCES_FILE, prefs)
    }

    pub fn hint_uses_path(&self) -> PathBuf {
        self.dir.join(HINT_USES_FILE)
    }

    /// How often each suggestion key was used; zeros when nothing is saved
    /// or the file can't be read (the counts only shorten hints).
    pub fn hint_uses(&self) -> HintUses {
        read_json(&self.hint_uses_path()).ok().flatten().unwrap_or_default()
    }

    /// Counts one use of `key` and returns the new counts. Counting stops
    /// once the hint is shortened, so the file is not rewritten on every
    /// keystroke after that.
    pub fn bump_hint_use(&self, key: HintKey) -> Result<HintUses> {
        // Read-modify-write under one lock: two windows may bump at once.
        static LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());
        let _guard = LOCK.lock();
        let mut uses = self.hint_uses();
        if uses.shortened(key) {
            return Ok(uses);
        }
        match key {
            HintKey::Tab => uses.tab += 1,
            HintKey::TakeAll => uses.take_all += 1,
        }
        write_json(&self.dir, HINT_USES_FILE, &uses)?;
        Ok(uses)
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

    pub fn links_path(&self) -> PathBuf {
        self.dir.join(LINKS_FILE)
    }

    /// The kept-both pairs and merge aliases (phase 15a); empty when none
    /// are saved yet. A file that cannot be parsed is an error, so it is
    /// never silently overwritten.
    pub fn load_links(&self) -> Result<ConnectionLinks> {
        Ok(read_json(&self.links_path())?.unwrap_or_default())
    }

    pub fn save_links(&self, links: &ConnectionLinks) -> Result<()> {
        write_json(&self.dir, LINKS_FILE, links)
    }

    /// Reads the links, applies `f` and saves them when they changed.
    pub fn update_links<R>(&self, f: impl FnOnce(&mut ConnectionLinks) -> R) -> Result<R> {
        let mut links = self.load_links()?;
        let before = links.clone();
        let r = f(&mut links);
        if links != before {
            self.save_links(&links)?;
        }
        Ok(r)
    }
}

/// How saved connections relate beyond their own profiles (phase 15a), in
/// `connection-links.json` beside `connections.json` (which stays a plain
/// list, so an older Jnana still reads it):
/// - pairs of connections to the same target the user chose to keep both
///   ("Keep both", "Save anyway", Duplicate…), which are never merged by
///   themselves;
/// - merge aliases: a dropped id and the kept id it went into, so agent
///   sessions, remembered tabs and anything else holding an old id still
///   find their connection. Removed on Undo.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectionLinks {
    kept_both: std::collections::BTreeSet<(uuid::Uuid, uuid::Uuid)>,
    merged_into: std::collections::BTreeMap<uuid::Uuid, uuid::Uuid>,
}

impl ConnectionLinks {
    fn pair(a: uuid::Uuid, b: uuid::Uuid) -> (uuid::Uuid, uuid::Uuid) {
        if a <= b { (a, b) } else { (b, a) }
    }

    /// The kept-both pairs, each with the smaller id first.
    pub fn kept_both(&self) -> &std::collections::BTreeSet<(uuid::Uuid, uuid::Uuid)> {
        &self.kept_both
    }

    /// Whether the user chose to keep `a` and `b` both (in either order).
    pub fn is_kept_both(&self, a: uuid::Uuid, b: uuid::Uuid) -> bool {
        self.kept_both.contains(&Self::pair(a, b))
    }

    /// Records the pair; false when it already was one (or `a == b`).
    pub fn keep_both(&mut self, a: uuid::Uuid, b: uuid::Uuid) -> bool {
        a != b && self.kept_both.insert(Self::pair(a, b))
    }

    /// Forgets the pair ("Merge with…" on a kept-both pair); false when it
    /// was not one.
    pub fn forget_kept_both(&mut self, a: uuid::Uuid, b: uuid::Uuid) -> bool {
        self.kept_both.remove(&Self::pair(a, b))
    }

    /// Dropped id → the kept id it was merged into.
    pub fn merged_into(&self) -> &std::collections::BTreeMap<uuid::Uuid, uuid::Uuid> {
        &self.merged_into
    }

    /// Records that `dropped` was merged into `kept`. Older aliases that
    /// pointed at `dropped` now point at `kept`, so every old id resolves in
    /// one step.
    pub fn add_merged(&mut self, dropped: uuid::Uuid, kept: uuid::Uuid) {
        if dropped == kept {
            return;
        }
        for to in self.merged_into.values_mut() {
            if *to == dropped {
                *to = kept;
            }
        }
        self.merged_into.remove(&kept);
        self.merged_into.insert(dropped, kept);
    }

    /// Undo of a merge: forgets the alias of `dropped`; the id it pointed at.
    pub fn remove_merged(&mut self, dropped: uuid::Uuid) -> Option<uuid::Uuid> {
        self.merged_into.remove(&dropped)
    }

    /// The id `id` now goes by: through the aliases (chains followed, a
    /// cycle stops), else `id` itself.
    pub fn resolve(&self, id: uuid::Uuid) -> uuid::Uuid {
        let mut at = id;
        for _ in 0..=self.merged_into.len() {
            match self.merged_into.get(&at) {
                Some(next) if *next != id => at = *next,
                _ => break,
            }
        }
        at
    }
}

/// What [`FavoriteTables::move_connection`] changed, for its undo.
#[derive(Debug, Clone, PartialEq)]
pub struct MovedFavorites {
    from: uuid::Uuid,
    to: uuid::Uuid,
    /// (schema, name) of the favorites now under `to` that were `from`'s.
    moved: Vec<(String, String)>,
    /// `from`'s favorites `to` already had, with their places in the list.
    dropped: Vec<(usize, FavoriteTable)>,
}

impl FavoriteTables {
    /// A connection merge (phase 15a): `from`'s favorites become `to`'s, in
    /// place; one both had stays once (`to`'s).
    pub fn move_connection(&mut self, from: uuid::Uuid, to: uuid::Uuid) -> MovedFavorites {
        let mut moved = MovedFavorites { from, to, moved: Vec::new(), dropped: Vec::new() };
        if from == to {
            return moved;
        }
        let theirs: std::collections::HashSet<(String, String)> =
            self.of(to).map(|f| (f.schema.clone(), f.name.clone())).collect();
        let mut kept = Vec::with_capacity(self.favorites.len());
        for (i, f) in std::mem::take(&mut self.favorites).into_iter().enumerate() {
            if f.connection != from {
                kept.push(f);
            } else if theirs.contains(&(f.schema.clone(), f.name.clone())) {
                moved.dropped.push((i, f));
            } else {
                moved.moved.push((f.schema.clone(), f.name.clone()));
                kept.push(FavoriteTable { connection: to, ..f });
            }
        }
        self.favorites = kept;
        moved
    }

    /// Splits a [`FavoriteTables::move_connection`] back: the moved ones are
    /// `from`'s again and the dropped ones return to their places.
    pub fn undo_move(&mut self, moved: &MovedFavorites) {
        for f in self.favorites.iter_mut() {
            if f.connection == moved.to && moved.moved.iter().any(|(s, n)| *s == f.schema && *n == f.name) {
                f.connection = moved.from;
            }
        }
        for (i, f) in &moved.dropped {
            if !self.contains(f.connection, &f.schema, &f.name) {
                let at = (*i).min(self.favorites.len());
                self.favorites.insert(at, f.clone());
            }
        }
    }
}

/// A saved secret the user removed, for [`Store::save_profiles_clearing`]
/// (a plain save never removes one).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretClear {
    /// The user emptied the profile's password.
    Password(uuid::Uuid),
    /// The SSH secret of one hop, by [`crate::SshHop::label`].
    Ssh(uuid::Uuid, String),
    /// Every SSH secret of the profile (its tunnel was removed).
    AllSsh(uuid::Uuid),
}

fn ssh_key(id: uuid::Uuid, hop: &str) -> String {
    format!("{id}/ssh/{hop}")
}

/// The hosts the user connected to recently, for the host field's dropdown:
/// each with the names of the connections that use it, most recent first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecentHosts {
    hosts: Vec<RecentHost>,
}

/// One recent host: `host` (with `:port` when it is not the engine's default)
/// and the names of the saved connections that use it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentHost {
    pub host: String,
    pub connections: Vec<String>,
}

impl RecentHosts {
    /// Hosts kept.
    pub const MAX: usize = 12;

    /// Most recent first.
    pub fn hosts(&self) -> &[RecentHost] {
        &self.hosts
    }

    /// Moves the profile's host to the top and adds its name to the host's
    /// connections.
    pub fn note(&mut self, p: &ConnectionProfile) {
        let host = p.host.trim();
        if host.is_empty() {
            return;
        }
        let host = if p.port == p.engine.default_port() { host.to_string() } else { format!("{host}:{}", p.port) };
        let mut entry = match self.hosts.iter().position(|h| h.host == host) {
            Some(i) => self.hosts.remove(i),
            None => RecentHost { host, connections: Vec::new() },
        };
        let name = p.display_name();
        if !entry.connections.contains(&name) {
            entry.connections.push(name);
        }
        self.hosts.insert(0, entry);
        self.hosts.truncate(Self::MAX);
    }

    /// Recent hosts as `(host, connection names)`, the latter joined with
    /// ", ", optionally rebuilt from `profiles` so renamed or deleted
    /// connections do not linger: a host no saved profile uses any more keeps
    /// its old names.
    pub fn list(&self, profiles: &[ConnectionProfile]) -> Vec<(String, String)> {
        self.hosts
            .iter()
            .map(|h| {
                let mut names: Vec<String> = profiles
                    .iter()
                    .filter(|p| {
                        let label = if p.port == p.engine.default_port() { p.host.clone() } else { format!("{}:{}", p.host, p.port) };
                        label == h.host
                    })
                    .map(|p| p.display_name())
                    .collect();
                if names.is_empty() {
                    names = h.connections.clone();
                }
                (h.host.clone(), names.join(", "))
            })
            .collect()
    }
}

/// The single keychain item holding every saved secret, and its in-memory cache.
pub mod vault {
    use std::collections::BTreeMap;
    use std::sync::{Arc, OnceLock};

    use parking_lot::Mutex;
    use serde::{Deserialize, Serialize};

    /// The keychain account of the one item.
    pub const VAULT_ACCOUNT: &str = "saved-passwords";

    /// A keychain-like store of named secrets. `get` returns `Ok(None)` when
    /// there is no such item; errors mean the store did not answer.
    pub trait SecretStore: Send + Sync {
        fn get(&self, account: &str) -> Result<Option<String>, String>;
        fn set(&self, account: &str, secret: &str) -> Result<(), String>;
        /// Removing a missing item is not an error.
        fn delete(&self, account: &str) -> Result<(), String>;
    }

    /// The item's content.
    #[derive(Default, Serialize, Deserialize)]
    struct Contents {
        version: u32,
        /// Profile id → password; `<id>/ssh/<user@host:port>` → SSH secret.
        secrets: BTreeMap<String, String>,
    }

    enum State {
        Unread,
        /// Read (or found missing); `migrate` is set when there was no item,
        /// so the old per-connection items may still exist.
        Loaded { secrets: BTreeMap<String, String>, migrate: bool },
        /// The store did not answer (its error), or its item could not be
        /// read: nothing is read or written again until
        /// [`Vault::reset_unavailable`].
        Unavailable(String),
    }

    /// The error kept for a vault item that is there but cannot be parsed.
    pub const UNREADABLE_ITEM: &str = "the keychain item couldn't be read";

    /// The cached keychain item. Read once, on first use; every later read is
    /// served from memory, and writes replace the whole item.
    pub struct Vault {
        store: Arc<dyn SecretStore>,
        state: Mutex<State>,
    }

    impl Vault {
        pub fn new(store: Arc<dyn SecretStore>) -> Self {
            Self { store, state: Mutex::new(State::Unread) }
        }

        /// The process-wide vault on the OS keychain.
        pub fn os() -> Arc<Vault> {
            static OS: OnceLock<Arc<Vault>> = OnceLock::new();
            OS.get_or_init(|| Arc::new(Vault::new(Arc::new(super::keychain::Os)))).clone()
        }

        /// Reads the item if not read yet. False when the store does not answer.
        pub fn load(&self) -> bool {
            let mut state = self.state.lock();
            if let State::Unread = *state {
                *state = match self.store.get(VAULT_ACCOUNT) {
                    Ok(Some(json)) => match serde_json::from_str::<Contents>(&json) {
                        Ok(c) => State::Loaded { secrets: c.secrets, migrate: false },
                        // An item we cannot read is never overwritten.
                        Err(_) => State::Unavailable(UNREADABLE_ITEM.to_string()),
                    },
                    Ok(None) => State::Loaded { secrets: BTreeMap::new(), migrate: true },
                    Err(e) => State::Unavailable(e),
                };
            }
            matches!(*state, State::Loaded { .. })
        }

        /// Why the store did not answer when it was read (the store's own
        /// error, or [`UNREADABLE_ITEM`]); `None` when it answered or was
        /// not read yet.
        pub fn error(&self) -> Option<String> {
            match &*self.state.lock() {
                State::Unavailable(e) => Some(e.clone()),
                _ => None,
            }
        }

        /// Back to unread after a failure, so the next use asks the store
        /// again (a retry after the user allowed access). True when it was
        /// unavailable.
        pub fn reset_unavailable(&self) -> bool {
            let mut state = self.state.lock();
            if matches!(*state, State::Unavailable(_)) {
                *state = State::Unread;
                true
            } else {
                false
            }
        }

        pub fn get(&self, key: &str) -> Option<String> {
            self.load();
            match &*self.state.lock() {
                State::Loaded { secrets, .. } => secrets.get(key).cloned(),
                _ => None,
            }
        }

        /// Whether the item did not exist when it was read.
        pub(crate) fn needs_migration(&self) -> bool {
            self.load();
            matches!(*self.state.lock(), State::Loaded { migrate: true, .. })
        }

        /// Moves the pre-phase-3 per-connection items of `ids` into the vault,
        /// writes it (also when nothing was found, so this runs once), then
        /// deletes the old items. Each old item may cost one prompt, once.
        pub(crate) fn migrate_legacy(&self, ids: &[uuid::Uuid]) {
            let found: Vec<(String, String)> = ids
                .iter()
                .filter_map(|id| {
                    let account = id.to_string();
                    self.store.get(&account).ok().flatten().map(|pw| (account, pw))
                })
                .collect();
            let written = self.write_with(|secrets| {
                for (k, v) in &found {
                    secrets.entry(k.clone()).or_insert_with(|| v.clone());
                }
                true
            });
            if written {
                if let State::Loaded { migrate, .. } = &mut *self.state.lock() {
                    *migrate = false;
                }
                for (account, _) in &found {
                    let _ = self.store.delete(account);
                }
            }
        }

        /// Applies `change` and writes the item if it changed anything. True
        /// when the secrets are in the keychain afterwards.
        pub fn update(&self, change: impl FnOnce(&mut BTreeMap<String, String>)) -> bool {
            self.write_with(|secrets| {
                let before = secrets.clone();
                change(secrets);
                *secrets != before
            })
        }

        /// `change` returns whether to write.
        ///
        /// Another process (a second window, the `--mcp` relay) may have
        /// written the item since this one read it, so a write re-reads the
        /// item and applies only what `change` changed against this cache:
        /// writing the whole cached copy back would erase that process's
        /// newer passwords.
        fn write_with(&self, change: impl FnOnce(&mut BTreeMap<String, String>) -> bool) -> bool {
            self.load();
            let mut state = self.state.lock();
            let State::Loaded { secrets, migrate } = &mut *state else { return false };
            let mut next = secrets.clone();
            if !change(&mut next) {
                return true;
            }
            let mut latest = match self.store.get(VAULT_ACCOUNT) {
                Ok(Some(json)) => match serde_json::from_str::<Contents>(&json) {
                    Ok(c) => c.secrets,
                    // An item we cannot read is never overwritten.
                    Err(_) => return false,
                },
                Ok(None) => BTreeMap::new(),
                Err(_) => return false,
            };
            apply_delta(&mut latest, secrets, &next);
            let json = match serde_json::to_string(&Contents { version: 1, secrets: latest.clone() }) {
                Ok(j) => j,
                Err(_) => return false,
            };
            match self.store.set(VAULT_ACCOUNT, &json) {
                Ok(()) => {
                    *secrets = latest;
                    *migrate = false;
                    true
                }
                Err(_) => false,
            }
        }
    }

    /// Applies to `latest` what changed from `before` to `after`: the keys
    /// added, changed or removed. Keys `after` left alone keep `latest`'s value.
    pub(super) fn apply_delta(latest: &mut BTreeMap<String, String>, before: &BTreeMap<String, String>, after: &BTreeMap<String, String>) {
        for (k, v) in after {
            if before.get(k) != Some(v) {
                latest.insert(k.clone(), v.clone());
            }
        }
        for k in before.keys() {
            if !after.contains_key(k) {
                latest.remove(k);
            }
        }
    }
}

/// The OS keychain through the `keyring` crate.
#[cfg(any(unix, windows))]
mod keychain {
    use super::KEYCHAIN_SERVICE;

    #[cfg(target_os = "macos")]
    pub const NAME: &str = "the macOS Keychain";
    #[cfg(windows)]
    pub const NAME: &str = "Windows Credential Manager";
    #[cfg(all(unix, not(target_os = "macos")))]
    pub const NAME: &str = "the Secret Service keyring";

    pub struct Os;

    fn entry(account: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new(KEYCHAIN_SERVICE, account).map_err(|e| e.to_string())
    }

    impl super::SecretStore for Os {
        fn get(&self, account: &str) -> Result<Option<String>, String> {
            match entry(account)?.get_password() {
                Ok(s) => Ok(Some(s)),
                Err(keyring::Error::NoEntry) => Ok(None),
                Err(e) => Err(e.to_string()),
            }
        }

        fn set(&self, account: &str, secret: &str) -> Result<(), String> {
            entry(account)?.set_password(secret).map_err(|e| e.to_string())
        }

        fn delete(&self, account: &str) -> Result<(), String> {
            match entry(account)?.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(e) => Err(e.to_string()),
            }
        }
    }
}

#[cfg(not(any(unix, windows)))]
mod keychain {
    pub const NAME: &str = "no keychain";
    pub struct Os;
    impl super::SecretStore for Os {
        fn get(&self, _: &str) -> Result<Option<String>, String> {
            Err("no keychain on this platform".into())
        }
        fn set(&self, _: &str, _: &str) -> Result<(), String> {
            Err("no keychain on this platform".into())
        }
        fn delete(&self, _: &str) -> Result<(), String> {
            Err("no keychain on this platform".into())
        }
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
    fn old_preferences_files_reopen_tabs() {
        let p: Preferences = serde_json::from_str(r#"{"row_limit": 500, "theme": "dark"}"#).unwrap();
        assert!(p.reopen_tabs, "a file from before phase 14l loads with it on");
        assert_eq!(p.row_limit, 500);
        assert!(Preferences::default().reopen_tabs);
        let p: Preferences = serde_json::from_str(r#"{"reopen_tabs": false}"#).unwrap();
        assert!(!p.reopen_tabs);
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
            sidebar: SidebarPrefs { group_by: SidebarGroup::ObjectType, sort_by: SidebarSort::Size },
            history: crate::history::HistoryLimits { max_result_rows: 50, ..Default::default() },
            terminal: crate::console::TerminalDefaults {
                oracle: crate::console::ConsoleDefaults { linesize: 200, ..Default::default() },
                ..Default::default()
            },
            agents: crate::agents::AgentPrefs { enabled: true, ..Default::default() },
            names: NamePrefs { in_files: false, ..Default::default() },
            suggestions: SuggestPrefs { words: false, ..Default::default() },
            reopen_tabs: false,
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
        fs::remove_dir_all(store.dir()).unwrap();
    }

    #[test]
    fn preferences_from_before_query_names_load() {
        let store = temp_store();
        // The store makes its folder on first save; this test writes the
        // file by hand, so it makes the folder itself.
        fs::create_dir_all(store.dir()).unwrap();
        // A file as phase 11 wrote it: no "names".
        fs::write(
            store.preferences_path(),
            r#"{"row_limit":500,"theme":"dark","editor_font_size":14.0,"show_internal_activity":true,"confirm_unbounded_writes":true,"show_column_types":false,"sidebar":{"group_by":"schema","sort_by":"name"}}"#,
        )
        .unwrap();
        let p = store.load_preferences().unwrap();
        assert_eq!((p.row_limit, p.theme), (500, ThemeMode::Dark));
        assert_eq!(p.names, NamePrefs { on_run: true, rename_on_change: true, in_files: true, in_terminal: true });
        // A partial "names" keeps the rest on.
        fs::write(store.preferences_path(), r#"{"names":{"in_terminal":false}}"#).unwrap();
        let p = store.load_preferences().unwrap();
        assert_eq!(p.names, NamePrefs { in_terminal: false, ..NamePrefs::default() });
        fs::remove_dir_all(store.dir()).unwrap();
    }

    #[test]
    fn preferences_from_before_suggestions_load() {
        let store = temp_store();
        fs::create_dir_all(store.dir()).unwrap();
        // A file as phase 12 wrote it: no "suggestions".
        fs::write(store.preferences_path(), r#"{"row_limit":500,"names":{"in_files":false}}"#).unwrap();
        let p = store.load_preferences().unwrap();
        assert_eq!(p.suggestions, SuggestPrefs { grey: true, words: true, history: true, key_hints: true, terminal: true });
        assert!(!p.names.in_files);
        // A partial "suggestions" keeps the rest on, and it round-trips.
        fs::write(store.preferences_path(), r#"{"suggestions":{"key_hints":false}}"#).unwrap();
        let mut p = store.load_preferences().unwrap();
        assert_eq!(p.suggestions, SuggestPrefs { key_hints: false, ..SuggestPrefs::default() });
        p.suggestions.terminal = false;
        store.save_preferences(&p).unwrap();
        assert_eq!(store.load_preferences().unwrap().suggestions, SuggestPrefs { key_hints: false, terminal: false, ..SuggestPrefs::default() });
        fs::remove_dir_all(store.dir()).unwrap();
    }

    #[test]
    fn hint_uses_count_up_to_shortening() {
        let store = temp_store();
        // Nothing saved yet: zeros, and nothing to shorten.
        assert_eq!(store.hint_uses(), HintUses::default());
        assert!(!store.hint_uses().shortened(HintKey::Tab));
        for n in 1..=HintUses::SHORTEN_AFTER {
            assert_eq!(store.bump_hint_use(HintKey::Tab).unwrap().tab, n);
        }
        let uses = store.hint_uses();
        assert_eq!((uses.tab, uses.take_all), (HintUses::SHORTEN_AFTER, 0));
        assert!(uses.shortened(HintKey::Tab) && !uses.shortened(HintKey::TakeAll));
        // Counting stops once shortened.
        assert_eq!(store.bump_hint_use(HintKey::Tab).unwrap().tab, HintUses::SHORTEN_AFTER);
        assert_eq!(store.bump_hint_use(HintKey::TakeAll).unwrap().take_all, 1);
        // Saving Preferences leaves the counts alone.
        store.save_preferences(&Preferences::default()).unwrap();
        assert_eq!(store.hint_uses().take_all, 1);
        // A damaged file reads as zeros.
        fs::write(store.hint_uses_path(), "not json").unwrap();
        assert_eq!(store.hint_uses(), HintUses::default());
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
    fn favorites_move_once_and_undo_splits_them_back() {
        let (from, to, other) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
        let mut favs = FavoriteTables::default();
        favs.add(FavoriteTable::new(from, "shop", "orders", ObjectKind::Table));
        favs.add(FavoriteTable::new(other, "shop", "orders", ObjectKind::Table));
        favs.add(FavoriteTable::new(from, "shop", "customers", ObjectKind::Table));
        favs.add(FavoriteTable::new(to, "shop", "customers", ObjectKind::View));
        let before = favs.clone();
        let moved = favs.move_connection(from, to);
        let names = |favs: &FavoriteTables, id| favs.of(id).map(|f| format!("{}.{}", f.schema(), f.name())).collect::<Vec<_>>();
        assert_eq!(names(&favs, from), Vec::<String>::new());
        assert_eq!(names(&favs, to), ["shop.orders", "shop.customers"], "both had customers: once, the kept one's");
        assert_eq!(favs.of(to).nth(1).unwrap().kind(), ObjectKind::View);
        assert_eq!(names(&favs, other), ["shop.orders"], "other connections untouched");
        favs.undo_move(&moved);
        assert_eq!(favs, before);
    }

    #[test]
    fn column_pins_rename_keeps_the_place_and_the_kept_set_wins() {
        let mut pins = ColumnPins::default();
        pins.set("a|t", vec!["x".into()]);
        pins.set("b|t", vec!["y".into()]);
        pins.set("c|t", vec!["z".into()]);
        assert_eq!(pins.keys().collect::<Vec<_>>(), ["c|t", "b|t", "a|t"]);
        pins.rename("b|t", "d|t");
        assert_eq!(pins.keys().collect::<Vec<_>>(), ["c|t", "d|t", "a|t"]);
        pins.rename("a|t", "c|t");
        assert_eq!(pins.keys().collect::<Vec<_>>(), ["c|t", "d|t"]);
        assert_eq!(pins.get("c|t"), ["z"]);
        pins.rename("missing", "e|t");
        assert_eq!(pins.len(), 2);
    }

    #[test]
    fn links_round_trip_and_an_old_store_has_none() {
        let store = temp_store();
        assert_eq!(store.load_links().unwrap(), ConnectionLinks::default());
        let (a, b, c) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
        assert!(store.update_links(|l| l.keep_both(b, a)).unwrap());
        assert!(!store.update_links(|l| l.keep_both(a, b)).unwrap(), "unordered");
        let links = store.load_links().unwrap();
        assert!(links.is_kept_both(a, b) && links.is_kept_both(b, a));
        assert_eq!(links.kept_both().len(), 1);
        assert!(store.update_links(|l| l.forget_kept_both(a, b)).unwrap());
        assert!(store.load_links().unwrap().kept_both().is_empty());

        // Aliases: c went into b, then b into a; both resolve to a.
        store.update_links(|l| l.add_merged(c, b)).unwrap();
        store.update_links(|l| l.add_merged(b, a)).unwrap();
        let links = store.load_links().unwrap();
        assert_eq!((links.resolve(c), links.resolve(b), links.resolve(a)), (a, a, a));
        assert_eq!(links.merged_into().len(), 2);
        // Undo of the second merge.
        assert_eq!(store.update_links(|l| l.remove_merged(b)).unwrap(), Some(a));
        assert_eq!(store.load_links().unwrap().resolve(b), b);
        // A cycle written by hand stops.
        let mut cyc = ConnectionLinks::default();
        cyc.merged_into.insert(a, b);
        cyc.merged_into.insert(b, a);
        let _ = cyc.resolve(a);
        // connections.json stays a plain list.
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.id = a;
        store.upsert_profile(p).unwrap();
        let raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(store.connections_path()).unwrap()).unwrap();
        assert!(raw.is_array());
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

    /// The only test that reaches the real OS keychain: never in the normal
    /// suite. On macOS every new test binary has a new code signature, so
    /// the read shows a keychain prompt and the test waits for an answer
    /// (it hung a `tests` run for 26 minutes). The mock-keychain tests below
    /// cover the logic. Run it by hand, at a machine where someone can
    /// answer a prompt:
    /// `cargo test -p jnana-db --lib store::tests::keychain_probe_never_panics -- --ignored`
    #[test]
    #[ignore = "reads the real OS keychain (a macOS prompt blocks the run); run by hand with --ignored"]
    fn keychain_probe_never_panics() {
        // Headless CI has no keychain; either answer is fine, it must not panic.
        let s = Store::at(std::env::temp_dir()).password_storage();
        assert!(matches!(s, PasswordStorage::Keychain | PasswordStorage::File));
    }

    /// An in-memory keychain that counts reads, like macOS prompts would.
    #[derive(Default)]
    struct MockKeychain {
        items: parking_lot::Mutex<std::collections::HashMap<String, String>>,
        reads: std::sync::atomic::AtomicUsize,
        writes: std::sync::atomic::AtomicUsize,
        broken: bool,
    }

    impl SecretStore for MockKeychain {
        fn get(&self, account: &str) -> Result<Option<String>, String> {
            self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if self.broken {
                return Err("denied".into());
            }
            Ok(self.items.lock().get(account).cloned())
        }
        fn set(&self, account: &str, secret: &str) -> Result<(), String> {
            if self.broken {
                return Err("denied".into());
            }
            self.writes.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.items.lock().insert(account.into(), secret.into());
            Ok(())
        }
        fn delete(&self, account: &str) -> Result<(), String> {
            self.items.lock().remove(account);
            Ok(())
        }
    }

    impl MockKeychain {
        fn reads(&self) -> usize {
            self.reads.load(std::sync::atomic::Ordering::SeqCst)
        }
        fn writes(&self) -> usize {
            self.writes.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    fn keychain_store(dir: &Path, kc: &std::sync::Arc<MockKeychain>) -> Store {
        Store::at(dir).with_secret_store(kc.clone())
    }

    #[test]
    fn one_keychain_item_read_once_and_migrated() {
        let dir = std::env::temp_dir().join(format!("jnana-vault-test-{}", uuid::Uuid::new_v4().simple()));
        let kc = std::sync::Arc::new(MockKeychain::default());
        // Three profiles saved by an older version: one item each.
        let profiles: Vec<ConnectionProfile> = (0..3)
            .map(|i| {
                let mut p = ConnectionProfile::new(Engine::Postgres);
                p.name = format!("c{i}");
                kc.items.lock().insert(p.id.to_string(), format!("pw{i}"));
                p
            })
            .collect();
        write_json(&dir, CONNECTIONS_FILE, &profiles).unwrap();

        // First start of the new version: one vault read, then the old items once.
        let store = keychain_store(&dir, &kc);
        let loaded = store.load_profiles().unwrap();
        assert_eq!(loaded.iter().map(|p| p.password.as_str()).collect::<Vec<_>>(), ["pw0", "pw1", "pw2"]);
        // The vault, the three old items, and the vault again just before
        // writing it (another process may have written it meanwhile).
        assert_eq!(kc.reads(), 1 + 3 + 1);
        let items = kc.items.lock().clone();
        assert_eq!(items.len(), 1, "old items deleted, only the vault is left: {:?}", items.keys());
        assert!(items.contains_key(vault::VAULT_ACCOUNT));

        // Everything else this session comes from memory.
        for _ in 0..5 {
            store.load_profiles().unwrap();
            store.upsert_profile(loaded[0].clone()).unwrap();
        }
        assert_eq!(store.password(loaded[1].id).as_deref(), Some("pw1"));
        assert_eq!(kc.reads(), 5, "no further keychain reads");

        // The next start (an update) reads exactly one item.
        let kc_reads = kc.reads();
        let store2 = keychain_store(&dir, &kc);
        assert_eq!(store2.password_storage(), PasswordStorage::Keychain);
        let again = store2.load_profiles().unwrap();
        assert_eq!(again[2].password, "pw2");
        assert_eq!(kc.reads() - kc_reads, 1);

        // The file holds no password.
        let text = fs::read_to_string(store.connections_path()).unwrap();
        assert!(!text.contains("pw0") && !text.contains("pw2"), "{text}");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn ask_each_time_and_ssh_secrets() {
        let dir = std::env::temp_dir().join(format!("jnana-vault-test-{}", uuid::Uuid::new_v4().simple()));
        let kc = std::sync::Arc::new(MockKeychain::default());
        let store = keychain_store(&dir, &kc);
        let mut p = ConnectionProfile::new(Engine::MySql);
        p.password = "dbpw".into();
        let mut ssh = crate::SshTunnel::new("bastion", "deploy");
        ssh.auth = crate::SshAuth::Password;
        ssh.secret = "sshpw".into();
        p.ssh = Some(ssh);
        store.upsert_profile(p.clone()).unwrap();
        let text = fs::read_to_string(store.connections_path()).unwrap();
        assert!(!text.contains("dbpw") && !text.contains("sshpw"), "{text}");
        let loaded = store.load_profiles().unwrap();
        assert_eq!(loaded[0].password, "dbpw");
        assert_eq!(loaded[0].ssh.as_ref().unwrap().secret, "sshpw");

        // Saving the same thing again writes nothing.
        let writes = kc.writes();
        store.save_profiles(&loaded).unwrap();
        assert_eq!(kc.writes(), writes);

        // Ask each time: the password leaves the keychain and never lands in the file.
        p.password_source = PasswordSource::AskEachTime;
        store.upsert_profile(p.clone()).unwrap();
        assert_eq!(store.password(p.id), None);
        let text = fs::read_to_string(store.connections_path()).unwrap();
        assert!(!text.contains("dbpw"), "{text}");
        assert_eq!(store.load_profiles().unwrap()[0].password, "");

        // Deleting the profile drops its secrets.
        store.delete_profile(p.id).unwrap();
        let vault = kc.items.lock().get(vault::VAULT_ACCOUNT).cloned().unwrap();
        assert!(!vault.contains("sshpw") && !vault.contains(&p.id.to_string()), "{vault}");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_empty_password_in_memory_keeps_the_saved_one() {
        let dir = std::env::temp_dir().join(format!("jnana-vault-test-{}", uuid::Uuid::new_v4().simple()));
        let kc = std::sync::Arc::new(MockKeychain::default());
        let store = keychain_store(&dir, &kc);
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.password = "dbpw".into();
        let mut ssh = crate::SshTunnel::new("bastion", "deploy");
        ssh.auth = crate::SshAuth::Password;
        ssh.secret = "sshpw".into();
        p.ssh = Some(ssh);
        store.upsert_profile(p.clone()).unwrap();
        let hop = p.ssh.as_mut().unwrap().secrets_mut().pop().unwrap().0;

        // A list without the secrets (read elsewhere, or a merge) keeps them.
        let mut bare = p.clone();
        bare.password.clear();
        bare.ssh.as_mut().unwrap().secret.clear();
        store.save_profiles(std::slice::from_ref(&bare)).unwrap();
        assert_eq!(store.password(p.id).as_deref(), Some("dbpw"));
        assert_eq!(store.load_profiles().unwrap()[0].ssh.as_ref().unwrap().secret, "sshpw");

        // The user cleared them: they go.
        store.save_profiles_clearing(std::slice::from_ref(&bare), &[SecretClear::Password(p.id), SecretClear::Ssh(p.id, hop)]).unwrap();
        assert_eq!(store.password(p.id), None);
        let loaded = store.load_profiles().unwrap();
        assert_eq!((loaded[0].password.as_str(), loaded[0].ssh.as_ref().unwrap().secret.as_str()), ("", ""));

        // A removed tunnel takes its secrets with it.
        store.upsert_profile(p.clone()).unwrap();
        let mut no_tunnel = p.clone();
        no_tunnel.ssh = None;
        store.save_profiles_clearing(std::slice::from_ref(&no_tunnel), &[SecretClear::AllSsh(p.id)]).unwrap();
        let item = kc.items.lock().get(vault::VAULT_ACCOUNT).cloned().unwrap();
        assert!(!item.contains("sshpw") && item.contains("dbpw"), "{item}");

        // Ask each time removes the saved password on a plain save.
        let mut ask = p.clone();
        ask.ssh = None;
        ask.password_source = PasswordSource::AskEachTime;
        store.save_profiles(std::slice::from_ref(&ask)).unwrap();
        assert_eq!(store.password(p.id), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_stale_process_never_erases_a_newer_password() {
        let dir = std::env::temp_dir().join(format!("jnana-vault-test-{}", uuid::Uuid::new_v4().simple()));
        let kc = std::sync::Arc::new(MockKeychain::default());
        let mut a = ConnectionProfile::new(Engine::Postgres);
        a.name = "a".into();
        let mut b = ConnectionProfile::new(Engine::MySql);
        b.name = "b".into();
        write_json(&dir, CONNECTIONS_FILE, &[a.clone(), b.clone()]).unwrap();
        // Two processes, each with its own cached copy of the item.
        let first = keychain_store(&dir, &kc);
        let second = keychain_store(&dir, &kc);
        let stale = first.load_profiles().unwrap();
        second.load_profiles().unwrap();
        b.password = "b-pw".into();
        second.upsert_profile(b.clone()).unwrap();
        // The first saves a's password from its older list.
        let mut list = stale.clone();
        list[0].password = "a-pw".into();
        first.save_profiles(&list).unwrap();
        let fresh = keychain_store(&dir, &kc);
        assert_eq!(fresh.password(a.id).as_deref(), Some("a-pw"));
        assert_eq!(fresh.password(b.id).as_deref(), Some("b-pw"), "the other process's password survives");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn unreadable_keychain_falls_back_to_the_file() {
        let dir = std::env::temp_dir().join(format!("jnana-vault-test-{}", uuid::Uuid::new_v4().simple()));
        let kc = std::sync::Arc::new(MockKeychain { broken: true, ..Default::default() });
        let store = keychain_store(&dir, &kc);
        assert_eq!(store.password_storage(), PasswordStorage::File);
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.password = "pw".into();
        store.upsert_profile(p).unwrap();
        assert_eq!(store.load_profiles().unwrap()[0].password, "pw");
        assert_eq!(kc.reads(), 1, "asked once, never again");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn recent_hosts() {
        let mut recent = RecentHosts::default();
        let mut a = ConnectionProfile::new(Engine::Postgres);
        a.name = "shop".into();
        let mut b = a.clone();
        b.name = "analytics".into();
        let mut c = ConnectionProfile::new(Engine::MySql);
        c.host = "10.0.4.12".into();
        c.port = 3307;
        c.name = "legacy-mysql".into();
        recent.note(&a);
        recent.note(&c);
        recent.note(&b);
        assert_eq!(recent.list(&[]), [
            ("localhost".to_string(), "shop, analytics".to_string()),
            ("10.0.4.12:3307".to_string(), "legacy-mysql".to_string())
        ]);
        // With the saved profiles, names follow renames.
        b.name = "bi".into();
        assert_eq!(recent.list(&[a.clone(), b.clone()])[0].1, "shop, bi");
        for i in 0..20 {
            let mut p = a.clone();
            p.host = format!("h{i}");
            recent.note(&p);
        }
        assert_eq!(recent.hosts().len(), RecentHosts::MAX);
        assert_eq!(recent.hosts()[0].host, "h19");

        let store = temp_store();
        store.note_recent_host(&a).unwrap();
        assert_eq!(store.load_recent_hosts().unwrap().hosts()[0].host, "localhost");
        fs::remove_dir_all(store.dir()).unwrap();
    }

    /// A keychain that refuses with Security's error until it is allowed.
    struct DenyingKeychain {
        denied: std::sync::atomic::AtomicBool,
        items: parking_lot::Mutex<std::collections::HashMap<String, String>>,
    }

    const DENIED: &str = "User interaction is not allowed. (errSecInteractionNotAllowed -25308)";

    impl DenyingKeychain {
        fn new() -> std::sync::Arc<Self> {
            std::sync::Arc::new(Self { denied: true.into(), items: Default::default() })
        }
        fn allow(&self) {
            self.denied.store(false, std::sync::atomic::Ordering::SeqCst);
        }
        fn is_denied(&self) -> bool {
            self.denied.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    impl SecretStore for DenyingKeychain {
        fn get(&self, account: &str) -> Result<Option<String>, String> {
            if self.is_denied() {
                return Err(DENIED.into());
            }
            Ok(self.items.lock().get(account).cloned())
        }
        fn set(&self, account: &str, secret: &str) -> Result<(), String> {
            if self.is_denied() {
                return Err(DENIED.into());
            }
            self.items.lock().insert(account.into(), secret.into());
            Ok(())
        }
        fn delete(&self, account: &str) -> Result<(), String> {
            self.items.lock().remove(account);
            Ok(())
        }
    }

    #[test]
    fn a_denied_secret_store_keeps_its_error_and_can_be_retried() {
        let kc = DenyingKeychain::new();
        let dir = std::env::temp_dir().join(format!("jnana-store-test-{}", uuid::Uuid::new_v4().simple()));
        let store = Store::at(&dir).with_secret_store(kc.clone());
        assert_eq!(store.keychain_error(), None, "not asked yet");
        assert_eq!(store.password_storage(), PasswordStorage::File);
        assert_eq!(store.keychain_error().as_deref(), Some(DENIED));
        assert_eq!(store.clone().keychain_error().as_deref(), Some(DENIED), "clones share it");

        // Vault level: the error kept, reset to unread.
        let vault = Vault::new(kc.clone());
        assert_eq!(vault.error(), None);
        assert!(!vault.load());
        assert_eq!(vault.error().as_deref(), Some(DENIED));
        assert!(vault.reset_unavailable());
        assert_eq!(vault.error(), None, "unread again");
        assert!(!vault.reset_unavailable(), "nothing to reset");

        // Still denied: the retry asks again and fails again.
        assert!(store.retry_keychain());
        assert_eq!(store.keychain_error(), None, "not asked since the reset");
        assert_eq!(store.password_storage(), PasswordStorage::File);
        assert_eq!(store.keychain_error().as_deref(), Some(DENIED));

        // Allowed: the retry reaches the keychain.
        kc.allow();
        assert!(store.retry_keychain());
        assert_eq!(store.password_storage(), PasswordStorage::Keychain);
        assert_eq!(store.keychain_error(), None);
        assert!(!store.retry_keychain(), "nothing failed");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unreadable_vault_item_says_so() {
        let kc = DenyingKeychain::new();
        kc.allow();
        kc.items.lock().insert(vault::VAULT_ACCOUNT.into(), "{not json".into());
        let vault = Vault::new(kc.clone());
        assert!(!vault.load());
        assert_eq!(vault.error().as_deref(), Some(vault::UNREADABLE_ITEM));
        let store = Store::at(std::env::temp_dir()).with_secret_store(kc);
        assert_eq!(store.password_storage(), PasswordStorage::File);
        assert_eq!(store.keychain_error().as_deref(), Some("the keychain item couldn't be read"));
    }

    #[test]
    // Names avoid "keychain": the build service runs tests with `--skip keychain`.
    fn a_given_secret_store_is_asked_even_with_the_no_vault_variable_set() {
        // As JNANA_NO_KEYCHAIN=1 for this thread only (other tests run in
        // parallel in this process).
        NO_KEYCHAIN_FOR_TEST.with(|v| v.set(true));
        let kc = DenyingKeychain::new();
        kc.allow();
        let store = Store::at(std::env::temp_dir()).with_secret_store(kc.clone());
        assert_eq!(store.password_storage(), PasswordStorage::Keychain, "the fake was asked");
        // A store on the OS keychain still honours it (and never reaches it).
        let os = Store::at(std::env::temp_dir());
        assert_eq!(os.password_storage(), PasswordStorage::File);
        assert_eq!(os.keychain_error(), None, "File on purpose");
        NO_KEYCHAIN_FOR_TEST.with(|v| v.set(false));
    }

    #[test]
    fn file_storage_chosen_on_purpose_has_no_secret_store_error() {
        let kc = DenyingKeychain::new();
        let store = Store::at(std::env::temp_dir()).with_secret_store(kc).with_password_storage(PasswordStorage::File);
        assert_eq!(store.password_storage(), PasswordStorage::File);
        assert_eq!(store.keychain_error(), None, "the keychain was never asked");
        assert!(!store.retry_keychain());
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
