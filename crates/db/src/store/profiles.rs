//! The saved connections: loading and saving the profiles (their passwords
//! and SSH secrets going to the keychain item), the secrets a user removed
//! ([`SecretClear`]), the recent hosts, and how connections relate beyond
//! their profiles ([`ConnectionLinks`]: kept-both pairs and merge aliases).
//!
//! Not here: the keychain item and where passwords go (`store.rs`,
//! [`super::vault`]), the preferences ([`super::preferences`]), the
//! favourites and pins ([`super::pins_favorites`]).

use super::*;

impl Store {
    /// All saved profiles; empty when the file does not exist yet. An entry
    /// that can't be read is left out and kept in the file; a file that can't
    /// be read as a list is an error (see [`Store::connections_notice`]).
    ///
    /// With the keychain, passwords (and SSH secrets) are filled in from the
    /// cached keychain item. The first time, the per-connection items of older
    /// versions are moved into it and deleted. Plaintext passwords still in the
    /// file (older versions, or saved while no keychain was available) are
    /// moved into the item and removed from the file.
    pub fn load_profiles(&self) -> Result<Vec<ConnectionProfile>> {
        let mut profiles = self.listed_profiles()?;
        let storage = self.password_storage();
        // What the keychain didn't take is what counts.
        if storage != PasswordStorage::File {
            let held = self.held.lock();
            for p in &mut profiles {
                if let Some(pw) = held.get(&p.id.to_string()) {
                    p.password = pw.clone();
                }
                let id = p.id;
                if let Some(ssh) = &mut p.ssh {
                    for (hop, secret) in ssh.secrets_mut() {
                        if let Some(s) = held.get(&ssh_key(id, &hop)) {
                            *secret = s.clone();
                        }
                    }
                }
            }
        }
        if storage == PasswordStorage::Keychain {
            if self.vault.needs_migration() {
                // An unread entry's old item moves too: this runs only once.
                let mut ids: Vec<uuid::Uuid> = profiles.iter().map(|p| p.id).collect();
                ids.extend(self.unread_ids());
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

    /// Puts `profile`'s saved secrets on it as the keychain has them now:
    /// another program may have changed them since they were read. Blocks,
    /// and the keychain may ask the person: never on the main thread.
    /// Secrets kept for this run only, typed ones and "ask each time" stay.
    pub fn read_secrets_again(&self, profile: &mut ConnectionProfile) {
        if self.password_storage() != PasswordStorage::Keychain {
            return;
        }
        self.vault.read_again();
        let held = self.held.lock();
        let id = profile.id;
        let saved = |key: String| if held.contains_key(&key) { None } else { self.vault.get(&key) };
        if profile.password_source != PasswordSource::AskEachTime
            && let Some(password) = saved(id.to_string())
        {
            profile.password = password;
        }
        if let Some(ssh) = &mut profile.ssh {
            for (hop, secret) in ssh.secrets_mut() {
                if let Some(saved) = saved(ssh_key(id, &hop)) {
                    *secret = saved;
                }
            }
        }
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
    ///
    /// What the file holds and this version can't read is written back with
    /// the list, as the file has it now.
    pub fn save_profiles(&self, profiles: &[ConnectionProfile]) -> Result<()> {
        self.save_profiles_clearing(profiles, &[])
    }

    /// [`Store::save_profiles`], also removing the saved secrets the user
    /// removed: an emptied password, a removed SSH hop or tunnel.
    pub fn save_profiles_clearing(&self, profiles: &[ConnectionProfile], cleared: &[SecretClear]) -> Result<()> {
        self.write_list(profiles, cleared, None)
    }

    /// [`Store::save_profiles_clearing`] for a list that may not hold all of
    /// the file's connections (the window's, after a read that failed): one
    /// that is neither in `profiles` nor in `removed` stays in the file.
    pub fn save_profiles_keeping(
        &self,
        profiles: &[ConnectionProfile],
        cleared: &[SecretClear],
        removed: &std::collections::BTreeSet<uuid::Uuid>,
    ) -> Result<()> {
        self.write_list(profiles, cleared, Some(removed))
    }

    fn write_list(
        &self,
        profiles: &[ConnectionProfile],
        cleared: &[SecretClear],
        removed: Option<&std::collections::BTreeSet<uuid::Uuid>>,
    ) -> Result<()> {
        // First: when the old file can't be kept, nothing is written anywhere.
        let keeping = self.keeping(profiles, removed)?;
        let mut stored: Vec<ConnectionProfile> = profiles.iter().filter(|p| !keeping.held.contains(&p.id)).cloned().collect();
        for p in &mut stored {
            if p.password_source == PasswordSource::AskEachTime {
                p.password.clear();
            }
        }
        match self.password_storage() {
            PasswordStorage::File => return self.write_keeping(&stored, &keeping),
            PasswordStorage::ThisRun => {
                self.keep_for_the_run(&mut stored, cleared)?;
                return self.write_keeping(&stored, &keeping);
            }
            PasswordStorage::Keychain => {}
        }
        let in_keychain = self.vault.update(|map| {
            let kept = |id: &uuid::Uuid| !keeping.held.contains(id);
            for clear in cleared.iter().filter(|c| kept(c.id())) {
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
            self.held.lock().clear();
            *self.refused.lock() = None;
            for p in &mut stored {
                p.password.clear();
                if let Some(ssh) = &mut p.ssh {
                    for (_, secret) in ssh.secrets_mut() {
                        secret.clear();
                    }
                }
            }
        } else if self.run_only {
            *self.refused.lock() = Some("the keychain didn't save them".into());
            self.keep_for_the_run(&mut stored, cleared)?;
        }
        self.write_keeping(&stored, &keeping)
    }

    /// The keychain takes nothing now: new and changed secrets are held in
    /// memory, and `stored` gets for the file only what the file already had
    /// (an older version's, kept until the keychain takes it), less what was
    /// removed or replaced.
    fn keep_for_the_run(&self, stored: &mut [ConnectionProfile], cleared: &[SecretClear]) -> Result<()> {
        let mut file = self.listed_profiles()?;
        let mut held = self.held.lock();
        for clear in cleared {
            let id = *clear.id();
            let was = file.iter_mut().find(|p| p.id == id);
            match clear {
                SecretClear::Password(_) => {
                    held.remove(&id.to_string());
                    if let Some(p) = was {
                        p.password.clear();
                    }
                }
                SecretClear::Ssh(_, hop) => {
                    held.remove(&ssh_key(id, hop));
                    if let Some(ssh) = was.and_then(|p| p.ssh.as_mut()) {
                        for (h, secret) in ssh.secrets_mut() {
                            if ssh_key(id, &h) == ssh_key(id, hop) {
                                secret.clear();
                            }
                        }
                    }
                }
                SecretClear::AllSsh(_) => {
                    let prefix = format!("{id}/ssh/");
                    held.retain(|k, _| !k.starts_with(&prefix));
                    if let Some(ssh) = was.and_then(|p| p.ssh.as_mut()) {
                        for (_, secret) in ssh.secrets_mut() {
                            secret.clear();
                        }
                    }
                }
            }
        }
        for p in stored {
            let id = p.id;
            let mut was = file.iter().find(|f| f.id == id).cloned();
            let old = was.as_ref().map(|f| f.password.clone()).unwrap_or_default();
            if p.password_source == PasswordSource::AskEachTime {
                held.remove(&id.to_string());
            } else if p.password.is_empty() {
                p.password = old;
            } else if p.password != old {
                held.insert(id.to_string(), std::mem::take(&mut p.password));
            }
            let Some(ssh) = &mut p.ssh else { continue };
            let olds: Vec<(String, String)> = was
                .as_mut()
                .and_then(|f| f.ssh.as_mut())
                .map(|s| s.secrets_mut().into_iter().map(|(hop, secret)| (ssh_key(id, &hop), secret.clone())).collect())
                .unwrap_or_default();
            for (hop, secret) in ssh.secrets_mut() {
                let key = ssh_key(id, &hop);
                let old = olds.iter().find(|(k, _)| *k == key).map(|(_, s)| s.clone()).unwrap_or_default();
                if secret.is_empty() {
                    *secret = old;
                } else if *secret != old {
                    held.insert(key, std::mem::take(secret));
                }
            }
        }
        Ok(())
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
        let gone = id.to_string();
        self.held.lock().retain(|k, _| *k != gone && !k.starts_with(&format!("{gone}/")));
        // An entry the file still holds unread keeps its secrets.
        if self.password_storage() == PasswordStorage::Keychain && !self.unread_ids().contains(&id) {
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
        Ok(read_by_entry(&self.recent_hosts_path())?.unwrap_or_default())
    }

    /// Records that `profile` connected (or was saved): its host moves to the
    /// top of the recent hosts. Returns the updated list.
    pub fn note_recent_host(&self, profile: &ConnectionProfile) -> Result<RecentHosts> {
        let mut recent = self.load_recent_hosts().unwrap_or_default();
        recent.note(profile);
        save_json(&self.dir, RECENT_HOSTS_FILE, &recent)?;
        Ok(recent)
    }

    pub fn links_path(&self) -> PathBuf {
        self.dir.join(LINKS_FILE)
    }

    /// The kept-both pairs and merge aliases (phase 15a); empty when none
    /// are saved yet: every one that can be read. A file that is not JSON is
    /// an error; a save keeps a copy of what couldn't be read first.
    pub fn load_links(&self) -> Result<ConnectionLinks> {
        Ok(read_by_entry(&self.links_path())?.unwrap_or_default())
    }

    pub fn save_links(&self, links: &ConnectionLinks) -> Result<()> {
        save_json(&self.dir, LINKS_FILE, links)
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
    pub(super) merged_into: std::collections::BTreeMap<uuid::Uuid, uuid::Uuid>,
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

impl SecretClear {
    /// The profile whose secret it is.
    fn id(&self) -> &uuid::Uuid {
        match self {
            SecretClear::Password(id) | SecretClear::Ssh(id, _) | SecretClear::AllSsh(id) => id,
        }
    }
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
