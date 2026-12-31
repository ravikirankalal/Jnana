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
//! which [`Store::password_storage`] reports so the UI can say so. An entry of
//! it that can't be read is never dropped by a save (`connections_file`).
//! [`PasswordSource::AskEachTime`] profiles store no password anywhere.
//!
//! Files are written atomically (temp file + rename) and, on Unix, with mode
//! 0600 because they may contain passwords.
//!
//! This file holds [`Store`] (the directory, where passwords go, the paths),
//! the file helpers every saved file goes through, the keychain probe and the
//! tests. What each file holds lives in a child, re-exported here so
//! `crate::store::X` paths do not change:
//! - `preferences`: the preferences types and the suggestion-key counts.
//! - `pins_favorites`: the pinned result columns and the favourite tables.
//! - `profiles`: the saved connections, their secrets, recent hosts and links.
//! - `connections_file`: how `connections.json` is read and written.
//! - [`vault`] (inline below): the one keychain item that holds every secret.
//!
//! Not here: what the connections do once loaded (`connect.rs`), the history
//! database (`history/`).

mod connections_file;
mod pins_favorites;
mod preferences;
mod profiles;

pub use connections_file::{ConnectionsTrouble, FileWhy};
pub use pins_favorites::*;
pub use preferences::*;
pub use profiles::*;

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

/// Where connection passwords are kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordStorage {
    /// The OS keychain; `connections.json` holds no passwords.
    Keychain,
    /// `connections.json` itself (mode 0600 on Unix): no keychain available.
    File,
    /// In memory until Jnana quits, never in a file: the macOS Keychain
    /// refused, is locked or isn't there.
    ThisRun,
}

impl PasswordStorage {
    pub fn label(self) -> &'static str {
        match self {
            PasswordStorage::Keychain => keychain::NAME,
            PasswordStorage::File => "the settings file",
            PasswordStorage::ThisRun => "memory, until you quit",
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
    /// What could not be read of `connections.json`; shared by the clones.
    file: std::sync::Arc<parking_lot::Mutex<connections_file::FileState>>,
    /// Whether a refusing keychain means [`PasswordStorage::ThisRun`] rather
    /// than the file (macOS).
    run_only: bool,
    /// The secrets the keychain didn't take, for this run; keys as in the
    /// keychain item.
    held: std::sync::Arc<parking_lot::Mutex<std::collections::BTreeMap<String, String>>>,
    /// The keychain answered at first and refused a later save.
    refused: std::sync::Arc<parking_lot::Mutex<Option<String>>>,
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
        Self {
            dir: dir.into(),
            passwords: Default::default(),
            vault: Vault::os(),
            explicit_secrets: false,
            file: Default::default(),
            run_only: cfg!(target_os = "macos"),
            held: Default::default(),
            refused: Default::default(),
        }
    }

    /// Whether secrets a keychain refuses are kept for this run only, never
    /// in the file (the default on macOS).
    pub fn keeping_refused_for_the_run(self, run_only: bool) -> Self {
        Self { run_only, ..self }
    }

    /// Forces where passwords go instead of probing the keychain (tests, or a
    /// user preference). `JNANA_NO_KEYCHAIN=1` forces [`PasswordStorage::File`].
    pub fn with_password_storage(self, storage: PasswordStorage) -> Self {
        let passwords = Some(Resolved { storage, asked: false });
        Self { passwords: std::sync::Arc::new(parking_lot::Mutex::new(passwords)), ..self }
    }

    /// Uses `secrets` instead of the OS keychain (tests). Such a store
    /// always asks `secrets`, whatever `JNANA_NO_KEYCHAIN` says; it falls
    /// back to the file unless [`Store::keeping_refused_for_the_run`].
    pub fn with_secret_store(self, secrets: std::sync::Arc<dyn SecretStore>) -> Self {
        Self {
            vault: std::sync::Arc::new(Vault::new(secrets)),
            passwords: Default::default(),
            explicit_secrets: true,
            run_only: false,
            ..self
        }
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
            let storage = if self.run_only { PasswordStorage::ThisRun } else { PasswordStorage::File };
            Resolved { storage, asked: true }
        };
        *passwords = Some(r);
        r.storage
    }

    /// Why passwords aren't in the keychain: it was asked and did not answer
    /// (access denied, the item unreadable), or refused a later save, with
    /// its error. `None` when the keychain answered, was not asked yet, or
    /// File was chosen on purpose (`JNANA_NO_KEYCHAIN`,
    /// [`Store::with_password_storage`]).
    pub fn keychain_error(&self) -> Option<String> {
        match *self.passwords.lock() {
            Some(Resolved { storage: PasswordStorage::File | PasswordStorage::ThisRun, asked: true }) => self.vault.error(),
            _ => self.refused.lock().clone(),
        }
    }

    /// After [`Store::keychain_error`]: forgets the failure so the next
    /// [`Store::password_storage`] (or profile load) asks the keychain
    /// again. False when there was no failure to forget.
    pub fn retry_keychain(&self) -> bool {
        // A refused save is tried again by the next load.
        let refused = self.refused.lock().take().is_some();
        let mut passwords = self.passwords.lock();
        if !matches!(*passwords, Some(Resolved { storage: PasswordStorage::File | PasswordStorage::ThisRun, asked: true })) {
            return refused;
        }
        if !self.vault.reset_unavailable() {
            return false;
        }
        *passwords = None;
        true
    }

    /// The saved password of profile `id`, from the cached keychain item.
    pub fn password(&self, id: uuid::Uuid) -> Option<String> {
        let held = || self.held.lock().get(&id.to_string()).cloned();
        match self.password_storage() {
            PasswordStorage::Keychain => held().or_else(|| self.vault.get(&id.to_string())),
            PasswordStorage::ThisRun => held(),
            PasswordStorage::File => None,
        }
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

        /// Reads the item again, for what another program changed in it. A
        /// read that fails or can't be parsed leaves what is held.
        pub fn read_again(&self) {
            self.load();
            let before = match &*self.state.lock() {
                State::Loaded { secrets, .. } => secrets.clone(),
                _ => return,
            };
            // Read with nothing held: the keychain may be asking the person,
            // and other reads of the cache don't wait for that.
            let Ok(Some(json)) = self.store.get(VAULT_ACCOUNT) else { return };
            let Ok(contents) = serde_json::from_str::<Contents>(&json) else { return };
            // Not over a save made meanwhile.
            if let State::Loaded { secrets, .. } = &mut *self.state.lock()
                && *secrets == before
            {
                *secrets = contents.secrets;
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
        /// writes it, then deletes the old items. Nothing found writes nothing:
        /// there is no item before there is a password. Each old item may cost
        /// one prompt, once.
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
                !found.is_empty()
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

/// The entries of a settings file that can be read ([`crate::files`]); `None`
/// without a file.
fn read_by_entry<T: Serialize + DeserializeOwned + Default>(path: &Path) -> Result<Option<T>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            crate::files::note_read(path, false);
            return Err(e).with_context(|| format!("reading {}", path.display()));
        }
    };
    let read = crate::files::salvage::<T>(&bytes);
    crate::files::note_read(path, read.as_ref().is_some_and(|(_, whole)| *whole));
    match read {
        Some((value, _)) => Ok(Some(value)),
        None => Err(anyhow!("{} couldn't be read: it is not valid JSON", path.display())),
    }
}

/// [`write_json`], keeping a copy of a file not all of which could be read.
fn save_json<T: Serialize + DeserializeOwned>(dir: &Path, name: &str, value: &T) -> Result<()> {
    crate::files::save_keeping_fields::<T>(&dir.join(name), || write_json(dir, name, value))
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
            editor_size_moved: true,
            show_internal_activity: false,
            confirm_unbounded_writes: false,
            show_column_types: true,
            sidebar: SidebarPrefs { group_by: SidebarGroup::ObjectType, sort_by: SidebarSort::Size },
            history: crate::history::HistoryLimits { max_runs: 50, ..Default::default() },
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

    /// SQL is 12.5 px; a 13 saved while 13 was the default follows once, and
    /// a 13 chosen after that stays.
    #[test]
    fn a_saved_13_moves_to_todays_size_once() {
        let store = temp_store();
        assert_eq!(store.load_preferences().unwrap().editor_font_size, 12.5);
        fs::create_dir_all(store.dir()).unwrap();
        fs::write(store.preferences_path(), r#"{"editor_font_size":13.0}"#).unwrap();
        let mut p = store.load_preferences().unwrap();
        assert_eq!(p.editor_font_size, 12.5);
        p.editor_font_size = 13.0;
        store.save_preferences(&p).unwrap();
        assert_eq!(store.load_preferences().unwrap().editor_font_size, 13.0);
        fs::write(store.preferences_path(), r#"{"editor_font_size":15.0}"#).unwrap();
        assert_eq!(store.load_preferences().unwrap().editor_font_size, 15.0, "a chosen size stays");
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
    fn pinned_columns_keep_their_order_move_with_a_merge_and_old_files_read() {
        let (from, to) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
        let mut kept: FavoriteTables = serde_json::from_str("{\"favorites\": []}").unwrap();
        assert!(kept.toggle_column(from, "shop", "orders", "status"));
        assert!(kept.toggle_column(from, "shop", "orders", "id"));
        assert!(kept.toggle_column(to, "shop", "orders", "id"));
        let of = |kept: &FavoriteTables, id| kept.pinned_columns(id, "shop", "orders").map(str::to_string).collect::<Vec<_>>();
        assert_eq!(of(&kept, from), ["status", "id"]);
        let moved = kept.move_connection(from, to);
        assert_eq!((of(&kept, from), of(&kept, to)), (vec![], vec!["status".to_string(), "id".to_string()]), "once each");
        kept.undo_move(&moved);
        assert_eq!((of(&kept, from).len(), of(&kept, to)), (2, vec!["id".to_string()]));
        assert!(!kept.toggle_column(to, "shop", "orders", "id"), "unpinned");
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

    /// A password another program changed in the keychain is read when the
    /// person asks for the connection again.
    #[test]
    fn a_secret_changed_in_the_keychain_is_read_again() {
        let dir = std::env::temp_dir().join(format!("jnana-vault-test-{}", uuid::Uuid::new_v4().simple()));
        let kc = std::sync::Arc::new(MockKeychain::default());
        let store = keychain_store(&dir, &kc);
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.password = "old-pw".into();
        store.upsert_profile(p.clone()).unwrap();
        let mut loaded = store.load_profiles().unwrap().remove(0);
        {
            let mut items = kc.items.lock();
            let changed = items[vault::VAULT_ACCOUNT].replace("old-pw", "new-pw");
            items.insert(vault::VAULT_ACCOUNT.into(), changed);
        }
        assert_eq!(store.password(p.id).as_deref(), Some("old-pw"), "held until asked");
        store.read_secrets_again(&mut loaded);
        assert_eq!(loaded.password, "new-pw");
        assert_eq!(store.password(p.id).as_deref(), Some("new-pw"));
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
