//! `ProfileStore`: the saved connection profiles and the settings store they
//! live in (phase 4 step 7.1). Nothing here knows about live sessions; the
//! [`crate::ConnectionRegistry`] follows it through [`ProfileEvent`].
//!
//! Children: `list.rs` (the list and which profiles share a target),
//! `merging.rs` (twins, merge, keep both, undo), `trouble.rs` (what is wrong
//! with the saved file, Try again, Hide).
//!
//! Not here: live sessions (`crate::model`).

use std::collections::{HashMap, HashSet};

use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, Global, SharedString};
use jnana_db::{ConnectionProfile, Store};
use uuid::Uuid;

/// What [`ProfileStore`] announces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileEvent {
    /// A profile was added, changed or deleted.
    Changed,
    /// The user deleted a profile (after `Changed`), keeping its scratch
    /// file or not; [`ProfileStore::deleted_name`] has what it was called.
    Deleted { id: Uuid, keep_scratch: bool },
    /// A group was folded or unfolded (nothing saved changed).
    Folded,
    /// Phase 15: two copies of one database became one (after `Changed`):
    /// what was on `dropped` moves to `kept`.
    Merged { kept: Uuid, dropped: Uuid },
    /// Undo of a merge (after `Changed`): `dropped` is back.
    MergeUndone { kept: Uuid, dropped: Uuid },
    /// An automatic pass ended (launch, scan, import):
    /// [`ProfileStore::take_pass`] has what it merged (one toast) and the
    /// pairs that ask (the Start view notice).
    PassDone,
}

const GROUPS_FILE: &str = "groups.txt";

mod list;
mod merging;
mod trouble;
#[cfg(test)]
mod trouble_tests;
use list::List;
pub use merging::{OpenStateHook, PassOutcome};

/// Whether the launch merge pass is off: only in test builds, with
/// `JNANA_NO_LAUNCH_MERGE` (the UI tests' windows share one folder, and one
/// test's copies aren't another's to merge). A shipped binary always runs it.
#[cfg(any(test, feature = "test-support"))]
fn skip_launch_merge() -> bool {
    std::env::var_os("JNANA_NO_LAUNCH_MERGE").is_some()
}

#[cfg(not(any(test, feature = "test-support")))]
fn skip_launch_merge() -> bool {
    false
}

/// A group path as kept: segments trimmed, empty ones dropped, joined by
/// '/' ("prod / finance" is "prod/finance"). None when nothing is left.
pub fn normalize_group(path: &str) -> Option<String> {
    let parts: Vec<&str> = path.split('/').map(str::trim).filter(|s| !s.is_empty()).collect();
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// How a group path reads: "prod / finance".
pub fn group_label(path: &str) -> String {
    path.replace('/', " / ")
}

fn join(parent: &str, rest: &str) -> String {
    if rest.is_empty() { parent.to_string() } else { format!("{parent}/{rest}") }
}

fn read_groups(path: &std::path::Path) -> (Vec<String>, Vec<String>) {
    let (mut groups, mut folded) = (Vec::new(), Vec::new());
    let bytes = std::fs::read(path);
    let whole = match &bytes {
        Ok(bytes) => groups_whole(bytes),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    };
    jnana_db::files::note_read(path, whole);
    for line in String::from_utf8_lossy(&bytes.unwrap_or_default()).lines() {
        if let Some(g) = line.strip_prefix("group ").and_then(normalize_group) {
            if !groups.contains(&g) {
                groups.push(g);
            }
        } else if let Some(g) = line.strip_prefix("folded ").and_then(normalize_group) {
            folded.push(g);
        }
    }
    (groups, folded)
}

/// Whether every line of `groups.txt` is one this version reads.
fn groups_whole(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes)
        .is_ok_and(|text| text.lines().all(|l| l.trim().is_empty() || l.starts_with("group ") || l.starts_with("folded ")))
}

/// The saved connection profiles. One entity, stored as a global.
pub struct ProfileStore {
    profiles: List,
    store: Option<Store>,
    store_error: Option<SharedString>,
    /// What the profiles deleted this run were called.
    deleted: Vec<(Uuid, String)>,
    /// Connections the person has had a password box or a form of open this
    /// run ([`Self::take_up`]).
    in_hand: HashSet<Uuid>,
    /// Passwords typed for this run only (the sign-in prompt with "Save it
    /// in the keychain" unticked): used, never written.
    session_passwords: HashSet<Uuid>,
    /// When the user last changed each connection's password this run
    /// (Enter password…, Edit): an agent's reconnect after a refused
    /// password waits for a change made after the refusal.
    password_changed: HashMap<Uuid, std::time::SystemTime>,
    /// Profiles gone from the list (deleted, merged away, Undo import)
    /// whose saved secrets the next save removes, so "Jnana forgets its
    /// saved password" is true. A profile back by then (Undo) keeps them.
    forget_secrets: Vec<Uuid>,
    /// Secrets a save removed on purpose, for the next write.
    secret_clears: Vec<jnana_db::SecretClear>,
    /// Every group, in the order they were made ("prod/finance" nests),
    /// empty ones included; kept in `groups.txt` next to the profiles.
    groups: Vec<String>,
    /// Groups folded in the start view, the palette and the Connections page.
    folded: Vec<String>,
    /// `groups.txt` as last written: a save that changes no group (each one
    /// a scan makes) writes no file on the main thread.
    groups_written: Option<String>,
    /// Saves are held back, and whether one was made meanwhile.
    held: bool,
    held_changes: bool,
    /// The saved list as the file has it, while its secrets still load from
    /// the keychain off the main thread (`None` once loaded). A keychain read
    /// can wait on a macOS prompt; the window and the agent socket never do.
    loading: Option<Loading>,
    /// Why the saved passwords couldn't be read, once the load ended
    /// without them; connects that need one fail with it.
    load_error: Option<String>,
    /// Saves run off the main thread too (the keychain item is written);
    /// a save older than one already written is dropped.
    saves: std::sync::Arc<SaveOrder>,
    /// What is wrong with the files, and what the user hid of it.
    told: trouble::Told,
    /// Phase 15: pairs the user kept both of, and merged ids (dropped ->
    /// kept), in `connection-links.json`.
    links: jnana_db::store::ConnectionLinks,
    /// The merges of this run, newest last, for Undo until quit.
    undos: Vec<crate::merge::MergeUndo>,
    /// What the last automatic pass did, until the app takes it.
    pass: Option<merging::PassOutcome>,
    /// The pairs that ask (safety differs), as the last pass found them.
    asking: Vec<(Uuid, Uuid)>,
}

/// While the keychain loads: the list as read from the file (what changed
/// meanwhile is what differs from it).
#[derive(Default)]
struct Loading {
    plain: Vec<ConnectionProfile>,
}

/// Keeps background saves in order: each takes the next number, and one
/// whose number is below the last written is skipped (a newer save already
/// wrote the whole list).
#[derive(Default)]
struct SaveOrder {
    next: std::sync::atomic::AtomicU64,
    written: std::sync::Mutex<u64>,
}

impl SaveOrder {
    fn ticket(&self) -> u64 {
        self.next.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
    }

    /// Runs `save` for `ticket` unless a newer one was written; `None` when
    /// skipped.
    fn write<T>(&self, ticket: u64, save: impl FnOnce() -> T) -> Option<T> {
        let mut written = self.written.lock().unwrap_or_else(|e| e.into_inner());
        if *written > ticket {
            return None;
        }
        *written = ticket;
        Some(save())
    }

    /// Runs `read` while no save does.
    fn alone<T>(&self, read: impl FnOnce() -> T) -> T {
        let _written = self.written.lock().unwrap_or_else(|e| e.into_inner());
        read()
    }
}

/// What a connect needing a saved password says after the keychain
/// refused: `error` is the keychain's own words.
pub fn keychain_failure(error: &str) -> String {
    #[cfg(target_os = "macos")]
    let from = "the macOS keychain";
    #[cfg(not(target_os = "macos"))]
    let from = "the system keyring";
    format!("Couldn’t read saved passwords from {from}: {error}")
}

/// The secrets a save from `old` to `new` removes on purpose: a password
/// the user emptied, an SSH hop's secret emptied or the hop gone, the
/// tunnel gone. The store removes only these (an empty copy in memory
/// never removes a saved secret).
fn secret_clears(old: &ConnectionProfile, new: &ConnectionProfile) -> Vec<jnana_db::SecretClear> {
    use jnana_db::SecretClear;
    let mut out = Vec::new();
    if !old.password.is_empty() && new.password.is_empty() {
        out.push(SecretClear::Password(new.id));
    }
    match (&old.ssh, &new.ssh) {
        (Some(_), None) => out.push(SecretClear::AllSsh(new.id)),
        (Some(o), Some(n)) => {
            let kept = n.hops();
            for hop in o.hops().into_iter().filter(|h| !h.secret.is_empty()) {
                let label = hop.secret_key();
                if !kept.iter().any(|k| k.secret_key() == label && !k.secret.is_empty()) {
                    out.push(SecretClear::Ssh(new.id, label));
                }
            }
        }
        _ => {}
    }
    out
}

/// The saved profiles as the file has them, without the keychain (its
/// secrets come later, from [`Store::load_profiles`] off the main thread).
/// With passwords kept in the file they are already here. Empty when the file
/// can't be read, which the store keeps a copy of before it writes over it.
fn read_plain(store: &Store) -> Vec<ConnectionProfile> {
    store.listed_profiles().unwrap_or_default()
}

/// What the user should know about the saved file, for `store_error`.
fn file_notice(store: &Store) -> Option<SharedString> {
    store.connections_notice().map(SharedString::from)
}

/// The full list once the keychain answered: an untouched profile is the
/// loaded one; one changed while loading keeps the change, with the loaded
/// password and SSH secrets where the change left them as the file had them.
/// Profiles deleted meanwhile stay deleted.
fn merge_loaded(current: &mut [ConnectionProfile], loaded: &[ConnectionProfile], plain: &[ConnectionProfile]) {
    for p in current.iter_mut() {
        let Some(full) = loaded.iter().find(|l| l.id == p.id) else { continue };
        let Some(plain) = plain.iter().find(|l| l.id == p.id) else { continue };
        if p == plain {
            *p = full.clone();
            continue;
        }
        if p.password == plain.password {
            p.password = full.password.clone();
        }
        if p.ssh == plain.ssh {
            p.ssh = full.ssh.clone();
        }
    }
}

pub(crate) struct GlobalProfilesRef(pub(crate) Entity<ProfileStore>);
impl Global for GlobalProfilesRef {}

impl EventEmitter<ProfileEvent> for ProfileStore {}

/// Creates the global [`ProfileStore`] from `store` (none: nothing is read
/// or written).
///
/// The list comes from the file at once; the saved passwords and SSH
/// secrets come from the keychain off the main thread, and the list is
/// replaced (`Changed`) when they arrive. Never a keychain call on the main
/// thread: macOS may hold it on a prompt, which would keep the window and
/// the agent socket from coming up.
pub(crate) fn install(cx: &mut App, store: Option<Store>) -> Entity<ProfileStore> {
    let profiles = store.as_ref().map(read_plain).unwrap_or_default();
    let loading = store.as_ref().map(|_| Loading { plain: profiles.clone() });
    let (groups, folded) = store.as_ref().map(|s| read_groups(&s.dir().join(GROUPS_FILE))).unwrap_or_default();
    let links = store.as_ref().and_then(|s| s.load_links().ok()).unwrap_or_default();
    let mut this = ProfileStore {
        profiles: profiles.into(),
        store: store.clone(),
        store_error: None,
        told: Default::default(),
        deleted: Vec::new(),
        in_hand: HashSet::new(),
        groups,
        folded,
        groups_written: None,
        held: false,
        held_changes: false,
        loading,
        load_error: None,
        saves: Default::default(),
        links,
        undos: Vec::new(),
        pass: None,
        asking: Vec::new(),
        session_passwords: HashSet::new(),
        password_changed: HashMap::new(),
        forget_secrets: Vec::new(),
        secret_clears: Vec::new(),
    };
    this.sync_groups();
    this.settle();
    let entity = cx.new(|_| this);
    cx.set_global(GlobalProfilesRef(entity.clone()));
    entity.update(cx, |this, cx| this.start_load(cx));
    entity
}

impl ProfileStore {
    pub fn global(cx: &App) -> Entity<Self> {
        cx.global::<GlobalProfilesRef>().0.clone()
    }

    /// The store, when it is installed (some headless tests don't).
    pub fn try_global(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<GlobalProfilesRef>().map(|g| g.0.clone())
    }

    pub fn profiles(&self) -> &[ConnectionProfile] {
        &self.profiles
    }

    pub fn profile(&self, id: Uuid) -> Option<&ConnectionProfile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    /// Adds or replaces a profile and saves the list.
    pub fn save(&mut self, mut profile: ConnectionProfile, cx: &mut Context<Self>) {
        // An SSH secret that signed in before this profile had its hop.
        let id = profile.id;
        if let Some(ssh) = profile.ssh.as_mut()
            && let Some(asks) = crate::ssh_asks::SshAsks::try_global(cx)
        {
            asks.update(cx, |asks, _| {
                asks.hand_over(id, ssh);
                asks.saved(id);
            });
        }
        // A password other than this run's one is the user's to keep.
        if self.session_passwords.contains(&profile.id) && self.profile(profile.id).is_none_or(|p| p.password != profile.password) {
            self.session_passwords.remove(&profile.id);
        }
        if let Some(old) = self.profile(profile.id) {
            let clears = secret_clears(old, &profile);
            if old.password != profile.password || old.password_source != profile.password_source {
                self.password_changed.insert(profile.id, std::time::SystemTime::now());
            }
            self.secret_clears.extend(clears);
            // A found connection's target corrected: deleting it later must
            // not bring the original back.
            if old.origin.is_some() && jnana_db::found::key(old) != jnana_db::found::key(&profile) {
                let (id, was) = (old.id, jnana_db::found::deletion_note(old));
                cx.defer(move |cx| {
                    if let Some(d) = crate::Discovery::try_global(cx) {
                        d.update(cx, |d, _| d.corrected(id, was));
                    }
                });
            }
        }
        // An edit of a merged connection: its merge's Undo would undo the
        // edit too, so it is withdrawn (the toast's Undo then says so).
        self.withdraw_stale_undos(&profile);
        // Looked for first: taking the list mutably forgets its targets.
        match self.profiles.iter().position(|p| p.id == profile.id) {
            Some(at) => self.profiles[at] = profile,
            None => self.profiles.push(profile),
        }
        if self.held {
            self.held_changes = true;
            return;
        }
        self.announce(cx);
    }

    /// Writes what `save` changed and tells everyone.
    fn announce(&mut self, cx: &mut Context<Self>) {
        self.sync_groups();
        self.persist(cx);
        cx.emit(ProfileEvent::Changed);
        cx.notify();
    }

    /// Saves made until [`Self::release_saves`] are written and announced
    /// together, once. For a caller that makes many in one go and releases
    /// before it returns (a turn of the scan): every listener's work is for
    /// the whole list, so once per connection is too often.
    pub(crate) fn hold_saves(&mut self) {
        self.held = true;
    }

    pub(crate) fn release_saves(&mut self, cx: &mut Context<Self>) {
        self.held = false;
        if std::mem::take(&mut self.held_changes) {
            self.announce(cx);
        }
    }

    /// Ends the hold but leaves what was held for [`Self::release_saves`]
    /// (a scan writes its finds in batches; a save of the user's meanwhile
    /// is written at once, them with it). Whether anything waits.
    pub(crate) fn keep_saves(&mut self) -> bool {
        self.held = false;
        self.held_changes
    }

    /// Quitting while finds still wait: written here and now.
    pub(crate) fn save_waiting_now(&mut self) {
        if !std::mem::take(&mut self.held_changes) || self.loading.is_some() {
            return;
        }
        let Some(store) = self.store.clone() else { return };
        let mut profiles = self.profiles.to_vec();
        for p in profiles.iter_mut().filter(|p| self.session_passwords.contains(&p.id)) {
            p.password.clear();
        }
        let removed: std::collections::BTreeSet<Uuid> = self.told.removed.iter().filter(|id| self.profile(**id).is_none()).copied().collect();
        let ticket = self.saves.ticket();
        if let Some(Err(e)) = self.saves.write(ticket, || store.save_profiles_keeping(&profiles, &self.secret_clears, &removed)) {
            log::warn!("couldn't save the connections found: {e:#}");
        }
    }

    /// The first saved profile with `p`'s target (`found::same_target`).
    pub(crate) fn first_with_target(&self, p: &ConnectionProfile) -> Option<&ConnectionProfile> {
        self.profiles.with_target(&jnana_db::found::key(p)).first().and_then(|id| self.profile(*id))
    }

    /// The sign-in prompt with "Save it in the keychain" unticked: `id`
    /// uses `password` until Jnana quits; it is never written.
    pub fn use_password_this_session(&mut self, id: Uuid, password: String, cx: &mut Context<Self>) {
        let Some(p) = self.profiles.iter_mut().find(|p| p.id == id) else { return };
        p.password = password;
        self.session_passwords.insert(id);
        self.password_changed.insert(id, std::time::SystemTime::now());
        cx.emit(ProfileEvent::Changed);
        cx.notify();
    }

    /// The store, for reading a connection's saved secrets again off the
    /// main thread.
    pub(crate) fn secrets_reader(&self) -> Option<Store> {
        self.store.clone()
    }

    /// Puts the secrets `fresh` was read with from the keychain on `profile`
    /// and on the saved one: nothing is written, and a password typed for
    /// this run stays (what the keychain holds for it is an older one).
    pub fn take_secrets(&mut self, profile: &mut ConnectionProfile, fresh: &ConnectionProfile, cx: &mut Context<Self>) {
        let typed = self.session_passwords.contains(&fresh.id);
        let take = |p: &mut ConnectionProfile| {
            if !typed {
                p.password.clone_from(&fresh.password);
            }
            if let (Some(ssh), Some(from)) = (&mut p.ssh, &fresh.ssh) {
                ssh.take_secrets(from);
            }
        };
        take(profile);
        if let Some(p) = self.profiles.iter_mut().find(|p| p.id == fresh.id) {
            take(p);
            cx.emit(ProfileEvent::Changed);
            cx.notify();
        }
    }

    /// When the user last changed `id`'s password this run.
    pub fn password_changed_at(&self, id: Uuid) -> Option<std::time::SystemTime> {
        self.password_changed.get(&id).copied()
    }

    /// Turns Confirm commits on or off for connection `id` and saves (the
    /// terminal prompt's Autocommit checkbox is its opposite, 13 Dec).
    /// Production always confirms, whatever this says. Nothing when `id` is
    /// unknown or already so.
    pub fn set_confirm_commits(&mut self, id: Uuid, on: bool, cx: &mut Context<Self>) {
        let Some(profile) = self.profiles.iter_mut().find(|p| p.id == id) else { return };
        if profile.confirm_commits == on {
            return;
        }
        profile.confirm_commits = on;
        self.persist(cx);
        cx.emit(ProfileEvent::Changed);
        cx.notify();
    }

    /// Sets the schema connection `id` opens in (none or blank: the
    /// server's default) and saves; an open connection gets it on its next
    /// connect (open tabs keep theirs).
    pub fn set_opens_in(&mut self, id: Uuid, schema: Option<String>, cx: &mut Context<Self>) {
        let schema = schema.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        let Some(profile) = self.profiles.iter_mut().find(|p| p.id == id) else { return };
        if profile.opens_in == schema {
            return;
        }
        profile.opens_in = schema;
        self.persist(cx);
        cx.emit(ProfileEvent::Changed);
        cx.notify();
    }

    /// Remembers which MySQL-family server connection `id` is (its mark),
    /// from the version a connect reported; saved, nothing when unchanged.
    pub fn set_server_flavor(&mut self, id: Uuid, flavor: Option<jnana_db::Flavor>, cx: &mut Context<Self>) {
        let Some(profile) = self.profiles.iter_mut().find(|p| p.id == id) else { return };
        if flavor.is_none() || profile.server_flavor == flavor {
            return;
        }
        profile.server_flavor = flavor;
        self.persist(cx);
        cx.emit(ProfileEvent::Changed);
        cx.notify();
    }

    /// Notes that profile `id` was just opened (`last_used`), so saved
    /// connections list last used first. Saved; nothing when `id` is unknown.
    pub fn touch(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(profile) = self.profiles.iter_mut().find(|p| p.id == id) else { return };
        profile.touch();
        self.persist(cx);
        cx.emit(ProfileEvent::Changed);
        cx.notify();
    }

    /// Deletes a profile and saves the list (the registry disconnects it).
    /// Discovery forgets its key, so the next scan doesn't bring it back.
    pub fn delete(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if let Some(p) = self.profile(id) {
            let note = jnana_db::found::deletion_note(p);
            // Later: `delete` may run inside Discovery's own update.
            cx.defer(move |cx| {
                if let Some(d) = crate::Discovery::try_global(cx) {
                    d.update(cx, |d, _| d.remember_deleted(id, note));
                }
            });
        }
        self.take_back(id, cx);
    }

    /// Deletes a profile without Discovery forgetting it (Undo import: the
    /// next scan or import may bring it again).
    pub fn take_back(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if let Some(p) = self.profile(id) {
            self.deleted.push((id, p.display_name()));
        }
        self.profiles.retain(|p| p.id != id);
        self.session_passwords.remove(&id);
        self.forget_secrets.push(id);
        self.told.removed.insert(id);
        self.persist(cx);
        cx.emit(ProfileEvent::Changed);
        cx.notify();
    }

    /// Every group with how many connections are directly in it, in the
    /// order they were made. A nested group is its own entry ("prod/finance");
    /// empty groups are listed too.
    pub fn groups(&self) -> Vec<(String, usize)> {
        self.groups
            .iter()
            .map(|g| (g.clone(), self.profiles.iter().filter(|p| p.group.as_deref() == Some(g.as_str())).count()))
            .collect()
    }

    /// The connections in group `path` (none: those without a group), in
    /// list order.
    pub fn in_group(&self, path: Option<&str>) -> impl Iterator<Item = &ConnectionProfile> {
        self.profiles.iter().filter(move |p| p.group.as_deref() == path)
    }

    /// Makes an empty group `path` (New group); nothing if it exists.
    /// Returns the normalized path.
    pub fn add_group(&mut self, path: &str, cx: &mut Context<Self>) -> Option<String> {
        let path = normalize_group(path)?;
        if !self.groups.contains(&path) {
            self.groups.push(path.clone());
            self.persist_groups();
            cx.emit(ProfileEvent::Changed);
            cx.notify();
        }
        Some(path)
    }

    /// Moves connection `id` into `group` (none or blank: no group), making
    /// the group if it is new.
    pub fn set_group(&mut self, id: Uuid, group: Option<String>, cx: &mut Context<Self>) {
        let group = group.as_deref().and_then(normalize_group);
        let Some(profile) = self.profiles.iter_mut().find(|p| p.id == id) else { return };
        if profile.group == group {
            return;
        }
        profile.group = group;
        self.sync_groups();
        self.persist(cx);
        cx.emit(ProfileEvent::Changed);
        cx.notify();
    }

    /// Renames group `from` to `to`; its nested groups follow ("prod/x"
    /// becomes "live/x"). Nothing when `to` is blank or `from` unknown.
    pub fn rename_group(&mut self, from: &str, to: &str, cx: &mut Context<Self>) {
        let (Some(from), Some(to)) = (normalize_group(from), normalize_group(to)) else { return };
        if from == to {
            return;
        }
        self.repath(&from, |rest| Some(join(&to, rest)));
        self.changed_groups(cx);
    }

    /// Ungroup: group `path` goes; its connections and nested groups move
    /// up a level (to its parent, or to no group).
    pub fn ungroup(&mut self, path: &str, cx: &mut Context<Self>) {
        let Some(path) = normalize_group(path) else { return };
        let parent = path.rsplit_once('/').map(|(p, _)| p.to_string());
        self.repath(&path, |rest| match (&parent, rest) {
            (_, "") => parent.clone(),
            (Some(parent), rest) => Some(join(parent, rest)),
            (None, rest) => Some(rest.to_string()),
        });
        self.changed_groups(cx);
    }

    /// Delete group: `path` and its nested groups go; their connections are
    /// deleted when `delete_connections` (as Delete connection does, scripts
    /// kept), else they keep no group.
    pub fn delete_group(&mut self, path: &str, delete_connections: bool, cx: &mut Context<Self>) {
        let Some(path) = normalize_group(path) else { return };
        let inside = |g: &str| g == path || g.starts_with(&format!("{path}/"));
        let members: Vec<Uuid> = self.profiles.iter().filter(|p| p.group.as_deref().is_some_and(inside)).map(|p| p.id).collect();
        self.groups.retain(|g| !inside(g));
        self.folded.retain(|g| !inside(g));
        if delete_connections {
            self.persist_groups();
            for id in members {
                self.delete_by_user(id, true, cx);
            }
            cx.emit(ProfileEvent::Changed);
            cx.notify();
            return;
        }
        for p in self.profiles.iter_mut().filter(|p| p.group.as_deref().is_some_and(inside)) {
            p.group = None;
        }
        self.persist(cx);
        self.changed_groups(cx);
    }

    /// Whether group `path` is folded.
    pub fn is_folded(&self, path: &str) -> bool {
        self.folded.iter().any(|g| g == path)
    }

    /// Folds or unfolds group `path` (kept for the next launch).
    pub fn set_folded(&mut self, path: &str, folded: bool, cx: &mut Context<Self>) {
        if self.is_folded(path) == folded {
            return;
        }
        if folded {
            self.folded.push(path.to_string());
        } else {
            self.folded.retain(|g| g != path);
        }
        self.persist_groups();
        cx.emit(ProfileEvent::Folded);
        cx.notify();
    }

    /// Rewrites every group path under `path` (itself: `rest` is "") with
    /// `to(rest)`, in the group list, the folded list and the profiles.
    fn repath(&mut self, path: &str, to: impl Fn(&str) -> Option<String>) {
        let map = |g: &str| -> Option<Option<String>> {
            if g == path {
                Some(to(""))
            } else {
                g.strip_prefix(path).and_then(|r| r.strip_prefix('/')).map(&to)
            }
        };
        let mut groups = Vec::new();
        for g in &self.groups {
            let g = match map(g) {
                Some(new) => new,
                None => Some(g.clone()),
            };
            if let Some(g) = g
                && !groups.contains(&g)
            {
                groups.push(g);
            }
        }
        self.groups = groups;
        self.folded = self.folded.iter().filter_map(|g| map(g).unwrap_or_else(|| Some(g.clone()))).collect();
        for p in self.profiles.iter_mut() {
            if let Some(new) = p.group.as_deref().and_then(map) {
                p.group = new;
            }
        }
    }

    fn changed_groups(&mut self, cx: &mut Context<Self>) {
        self.sync_groups();
        self.persist(cx);
        cx.emit(ProfileEvent::Changed);
        cx.notify();
    }

    /// Lists every group a profile is in (new ones last) and saves the list
    /// when it grew.
    fn sync_groups(&mut self) {
        let before = self.groups.len();
        for p in self.profiles.iter() {
            if let Some(g) = &p.group
                && !self.groups.contains(g)
            {
                self.groups.push(g.clone());
            }
        }
        if self.groups.len() != before {
            self.persist_groups();
        }
    }

    fn persist_groups(&mut self) {
        let Some(store) = &self.store else { return };
        let mut text = String::new();
        for g in &self.groups {
            text.push_str(&format!("group {g}\n"));
        }
        for g in &self.folded {
            text.push_str(&format!("folded {g}\n"));
        }
        if self.groups_written.as_ref() == Some(&text) {
            return;
        }
        let path = store.dir().join(GROUPS_FILE);
        match jnana_db::files::save(&path, groups_whole, || jnana_db::files::replace(&path, text.as_bytes())) {
            Ok(()) => {
                self.groups_written = Some(text);
                self.told.groups = None;
            }
            Err(e) => self.told.groups = Some(format!("Couldn’t save groups: {}", jnana_ui::error_words(&e)).into()),
        }
        self.compose();
    }

    /// Deletes a profile as the user asked (Delete connection), keeping its
    /// scratch file or not: the window does what `keep_scratch` says.
    pub fn delete_by_user(&mut self, id: Uuid, keep_scratch: bool, cx: &mut Context<Self>) {
        self.delete(id, cx);
        cx.emit(ProfileEvent::Deleted { id, keep_scratch });
    }

    /// Notes that the person has connection `id` in hand (its password box,
    /// its form): a scan no longer takes it into another, so what they type
    /// stays with what they see.
    pub(crate) fn take_up(&mut self, id: Uuid) {
        self.in_hand.insert(id);
    }

    /// Whether [`Self::take_up`] was said of `id` this run.
    pub(crate) fn taken_up(&self, id: Uuid) -> bool {
        self.in_hand.contains(&id)
    }

    /// What the profile `id`, deleted this run, was called.
    pub fn deleted_name(&self, id: Uuid) -> Option<&str> {
        self.deleted.iter().rev().find(|(d, _)| *d == id).map(|(_, name)| name.as_str())
    }

    /// Puts `profile` first without saving it (a development connection).
    pub(crate) fn insert_unsaved(&mut self, profile: ConnectionProfile, cx: &mut Context<Self>) {
        self.profiles.retain(|p| p.target() != profile.target() || p.user != profile.user);
        self.profiles.insert(0, profile);
        cx.emit(ProfileEvent::Changed);
        cx.notify();
    }

    /// Test-only: adds `profile` (or replaces the one with its id) in
    /// memory, never saved, so tests that share one config folder don't
    /// leave connections behind for each other to restore.
    #[cfg(any(test, feature = "test-support"))]
    pub fn insert_for_test(&mut self, profile: ConnectionProfile, cx: &mut Context<Self>) {
        // Not a change made while loading: never saved when the keychain answers.
        if let Some(loading) = &mut self.loading {
            match loading.plain.iter_mut().find(|p| p.id == profile.id) {
                Some(p) => *p = profile.clone(),
                None => loading.plain.push(profile.clone()),
            }
        }
        match self.profiles.iter_mut().find(|p| p.id == profile.id) {
            Some(p) => *p = profile,
            None => self.profiles.push(profile),
        }
        cx.emit(ProfileEvent::Changed);
        cx.notify();
    }

    /// Saves the list off the main thread (the keychain item is written
    /// there). While the keychain still loads nothing is written: the list
    /// lacks its secrets, and writing it would drop them; [`Self::loaded`]
    /// saves it once they are in.
    fn persist(&mut self, cx: &mut Context<Self>) {
        self.persist_groups();
        if self.loading.is_some() {
            return;
        }
        let Some(store) = self.store.clone() else { return };
        let mut profiles = self.profiles.clone();
        // A password for this run only is never written.
        for p in profiles.iter_mut().filter(|p| self.session_passwords.contains(&p.id)) {
            p.password.clear();
        }
        // Secrets of profiles gone from the list (one back by now keeps its).
        let forget: Vec<Uuid> = std::mem::take(&mut self.forget_secrets).into_iter().filter(|id| self.profile(*id).is_none()).collect();
        // Secrets the user removed (an emptied password, an SSH hop or
        // tunnel taken out): only these go; an empty copy in memory
        // never removes a saved one.
        let cleared = std::mem::take(&mut self.secret_clears);
        // Whatever else the file holds stays: the window may not have it all.
        let removed: std::collections::BTreeSet<Uuid> =
            self.told.removed.iter().filter(|id| self.profile(**id).is_none()).copied().collect();
        let saves = self.saves.clone();
        let ticket = saves.ticket();
        let save = cx.background_spawn(async move {
            saves.write(ticket, || {
                let result = store.save_profiles_keeping(&profiles, &cleared, &removed).and_then(|()| {
                    // The profile is out of the file already: this removes
                    // only its keychain entries.
                    for id in &forget {
                        store.delete_profile(*id)?;
                    }
                    Ok(())
                });
                (result, forget, cleared)
            })
        });
        cx.spawn(async move |this, cx| {
            if let Some((result, forget, cleared)) = save.await {
                let _ = this.update(cx, |this, cx| this.saved(result, forget, cleared, cx));
            }
        })
        .detach();
    }

    /// The keychain answered: the list with its secrets (changes made
    /// meanwhile kept, and saved), or why it couldn't be read.
    fn loaded(&mut self, loaded: anyhow::Result<Vec<ConnectionProfile>>, cx: &mut Context<Self>) {
        let Some(loading) = self.loading.take() else { return };
        match loaded {
            Ok(full) => {
                // Denied (or the item unreadable): the passwords stay unread,
                // and connects that need one say so (Try again asks again).
                self.load_error = self.store.as_ref().and_then(|s| s.keychain_error()).map(|e| keychain_failure(&e));
                let changed = *self.profiles != loading.plain;
                merge_loaded(&mut self.profiles, &full, &loading.plain);
                if changed {
                    self.persist(cx);
                }
            }
            // The file couldn't be read (the keychain never fails a load):
            // as before, the error shows and the list is what was read.
            Err(e) => {
                let why = format!("Couldn’t read saved connections: {}", jnana_ui::error_words(&e));
                self.load_error = Some(why.clone());
                self.told.connections = Some(why.into());
            }
        }
        self.sync_groups();
        self.settle();
        cx.emit(ProfileEvent::Changed);
        cx.notify();
        // Phase 15b: at launch, once the secrets are in (the password pick
        // needs them), the safe twins merge by themselves.
        if !skip_launch_merge() {
            self.run_pass(cx);
        }
    }

    /// Reads the saved list's secrets off the main thread ([`Self::loaded`]
    /// takes them); the list in hand stays meanwhile.
    fn start_load(&mut self, cx: &mut Context<Self>) {
        let Some(store) = self.store.clone() else { return };
        self.loading = Some(Loading { plain: self.profiles.clone() });
        let load = cx.background_spawn(async move { store.load_profiles() });
        cx.spawn(async move |this, cx| {
            let loaded = load.await;
            let _ = this.update(cx, |this, cx| this.loaded(loaded, cx));
        })
        .detach();
    }

    /// Why the saved passwords couldn't be read, when they couldn't
    /// (the keychain denied, or the list failed to load).
    pub fn load_error(&self) -> Option<&str> {
        self.load_error.as_deref()
    }

    /// What the keychain said when it didn't take or give the passwords; a
    /// save it refused later is known here too. `None` while it loads.
    pub fn keychain_error(&self) -> Option<String> {
        if self.loading.is_some() {
            return None;
        }
        self.store.as_ref().and_then(|s| s.keychain_error())
    }

    /// Try again: asks the keychain again (macOS shows its prompt again)
    /// after it was denied, and reloads the secrets off the main thread.
    /// False when there was no keychain failure to retry.
    pub fn retry_keychain(&mut self, cx: &mut Context<Self>) -> bool {
        if self.loading.is_some() || !self.store.as_ref().is_some_and(|s| s.retry_keychain()) {
            return false;
        }
        self.load_error = None;
        self.start_load(cx);
        cx.emit(ProfileEvent::Changed);
        cx.notify();
        true
    }

    /// Why `profile` can't connect with its saved password: the load
    /// failed and the password was to come from the keychain (saved, not
    /// asked each time, and not in hand). `None` when it can try.
    pub fn password_unavailable(&self, profile: &ConnectionProfile) -> Option<String> {
        let why = self.load_error.as_ref()?;
        let keychain = self.store.as_ref().is_some_and(|s| s.keychain_error().is_some());
        // Where to ask again: Preferences › About has Try again.
        let why = if keychain { format!("{why}. To ask again: Preferences › About › Passwords, Try again") } else { why.clone() };
        (profile.password_source == jnana_db::PasswordSource::Keychain && profile.password.is_empty()).then_some(why)
    }

    /// The saved passwords are still loading from the keychain.
    pub fn is_loading(&self) -> bool {
        self.loading.is_some()
    }

    pub fn store_error(&self) -> Option<&SharedString> {
        self.store_error.as_ref()
    }

    /// Where saved passwords go: the system keychain, or the settings file.
    /// `None` while the keychain still loads ([`Self::is_loading`]): asking
    /// then would wait on the keychain on the main thread.
    pub fn password_storage(&self) -> Option<jnana_db::store::PasswordStorage> {
        if self.loading.is_some() {
            return None;
        }
        self.store.as_ref().map(|s| s.password_storage())
    }

    /// Hosts used recently, most recent first, with the saved connections on
    /// each (the Host field's suggestions).
    pub fn recent_hosts(&self) -> Vec<jnana_db::RecentHost> {
        let mut hosts: Vec<jnana_db::RecentHost> =
            self.store.as_ref().and_then(|s| s.load_recent_hosts().ok()).map(|r| r.hosts().to_vec()).unwrap_or_default();
        // Saved connections whose host isn't listed yet come after.
        for p in self.profiles.iter() {
            if p.host.is_empty() {
                continue;
            }
            let host = if p.port == p.engine.default_port() { p.host.clone() } else { format!("{}:{}", p.host, p.port) };
            match hosts.iter_mut().find(|h| h.host == host) {
                Some(h) => {
                    if !h.connections.contains(&p.display_name()) {
                        h.connections.push(p.display_name());
                    }
                }
                None => hosts.push(jnana_db::RecentHost { host, connections: vec![p.display_name()] }),
            }
        }
        hosts
    }

    /// Records that `profile` was saved or connected, for [`Self::recent_hosts`].
    pub fn note_recent_host(&self, profile: &ConnectionProfile) {
        if let Some(store) = &self.store {
            let _ = store.note_recent_host(profile);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui_kit::TestAppContext;
    use jnana_db::Engine;

    use super::*;

    #[gpui_kit::test]
    fn save_and_delete_announce_changes(cx: &mut TestAppContext) {
        let store = cx.update(|cx| install(cx, None));
        let seen: Rc<RefCell<Vec<ProfileEvent>>> = Rc::default();
        let log = seen.clone();
        cx.update(|cx| cx.subscribe(&store, move |_, e: &ProfileEvent, _| log.borrow_mut().push(*e)).detach());
        let p = ConnectionProfile::new(Engine::Postgres);
        let id = p.id;
        cx.update(|cx| store.update(cx, |s, cx| s.save(p, cx)));
        cx.update(|cx| assert!(store.read(cx).profile(id).is_some()));
        cx.update(|cx| store.update(cx, |s, cx| s.delete(id, cx)));
        cx.update(|cx| assert!(store.read(cx).profiles().is_empty()));
        assert_eq!(*seen.borrow(), [ProfileEvent::Changed, ProfileEvent::Changed]);
    }

    /// An agent's reconnect after a refused password waits for a change:
    /// only a new password (or where it comes from) counts.
    #[gpui_kit::test]
    fn only_a_new_password_counts_as_changed(cx: &mut TestAppContext) {
        let store = cx.update(|cx| install(cx, None));
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.password = "old".into();
        let id = p.id;
        cx.update(|cx| store.update(cx, |s, cx| s.save(p.clone(), cx)));
        cx.update(|cx| assert_eq!(store.read(cx).password_changed_at(id), None, "a new connection"));
        p.name = "renamed".into();
        cx.update(|cx| store.update(cx, |s, cx| s.save(p.clone(), cx)));
        cx.update(|cx| assert_eq!(store.read(cx).password_changed_at(id), None, "a rename isn't a password"));
        p.password = "new".into();
        cx.update(|cx| store.update(cx, |s, cx| s.save(p.clone(), cx)));
        let saved = cx.update(|cx| store.read(cx).password_changed_at(id)).expect("a saved new password");
        std::thread::sleep(std::time::Duration::from_millis(5));
        cx.update(|cx| store.update(cx, |s, cx| s.use_password_this_session(id, "typed".into(), cx)));
        assert!(cx.update(|cx| store.read(cx).password_changed_at(id)).is_some_and(|t| t > saved), "typed for this run");
    }

    /// What the keychain still holds for a password typed for this run is an
    /// older one: it is neither taken nor sent.
    #[gpui_kit::test]
    fn a_password_typed_for_this_run_outlives_a_read_of_the_keychain(cx: &mut TestAppContext) {
        let store = cx.update(|cx| install(cx, None));
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.password = "saved".into();
        let id = p.id;
        cx.update(|cx| store.update(cx, |s, cx| s.save(p.clone(), cx)));
        for (typed, expected) in [(false, "read"), (true, "typed")] {
            if typed {
                cx.update(|cx| store.update(cx, |s, cx| s.use_password_this_session(id, "typed".into(), cx)));
            }
            let mut connecting = cx.update(|cx| store.read(cx).profile(id).cloned()).expect("saved");
            let mut fresh = connecting.clone();
            fresh.password = "read".into();
            cx.update(|cx| store.update(cx, |s, cx| s.take_secrets(&mut connecting, &fresh, cx)));
            assert_eq!(connecting.password, expected);
            assert_eq!(cx.update(|cx| store.read(cx).profile(id).map(|p| p.password.clone())).as_deref(), Some(expected));
        }
    }

    /// `insert_for_test` adds or replaces in memory only, and announces it.
    #[gpui_kit::test]
    fn a_test_profile_is_never_saved(cx: &mut TestAppContext) {
        let store = temp_store();
        let dir_store = store.clone();
        let profiles = cx.update(|cx| install(cx, Some(store)));
        // The keychain load (off the main thread) announces its list first.
        cx.run_until_parked();
        let seen: Rc<RefCell<Vec<ProfileEvent>>> = Rc::default();
        let log = seen.clone();
        cx.update(|cx| cx.subscribe(&profiles, move |_, e: &ProfileEvent, _| log.borrow_mut().push(*e)).detach());
        let mut p = named("shop", "localhost", 5432);
        cx.update(|cx| profiles.update(cx, |s, cx| s.insert_for_test(p.clone(), cx)));
        p.name = "shop again".into();
        cx.update(|cx| profiles.update(cx, |s, cx| s.insert_for_test(p.clone(), cx)));
        cx.update(|cx| {
            let s = profiles.read(cx);
            assert_eq!(s.profiles().len(), 1, "the same id replaces");
            assert_eq!(s.profiles()[0].name, "shop again");
        });
        cx.run_until_parked();
        assert!(dir_store.load_profiles().map(|l| l.is_empty()).unwrap_or(true), "nothing written");
        assert_eq!(*seen.borrow(), [ProfileEvent::Changed, ProfileEvent::Changed]);
    }

    fn temp_store() -> Store {
        let dir = std::env::temp_dir().join(format!("jnana-profiles-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("a temp dir");
        // Never probe the system keychain from a unit test.
        Store::at(&dir).with_password_storage(jnana_db::store::PasswordStorage::File)
    }

    fn named(name: &str, host: &str, port: u16) -> ConnectionProfile {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.name = name.into();
        p.host = host.into();
        p.port = port;
        p.database = "shop".into();
        p
    }

    #[gpui_kit::test]
    fn saved_profiles_come_back_from_the_store_and_edits_replace_them(cx: &mut TestAppContext) {
        // Module sweep: what a restart reads is what was saved.
        let store = temp_store();
        let dir_store = store.clone();
        let profiles = cx.update(|cx| install(cx, Some(store)));
        cx.run_until_parked();
        let mut p = named("shop", "db.internal", 5432);
        let id = p.id;
        cx.update(|cx| profiles.update(cx, |s, cx| s.save(p.clone(), cx)));
        p.name = "shop (renamed)".into();
        cx.update(|cx| profiles.update(cx, |s, cx| s.save(p.clone(), cx)));
        cx.update(|cx| {
            let s = profiles.read(cx);
            assert_eq!(s.profiles().len(), 1, "an edit replaces, never duplicates");
            assert!(s.store_error().is_none());
        });
        // Saves run off the main thread.
        cx.run_until_parked();
        let read = dir_store.load_profiles().expect("the saved list reads back");
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].id, id);
        assert_eq!(read[0].name, "shop (renamed)");
    }

    /// An entry this version can't read shows nowhere, is written back by a
    /// save, and stays told about.
    #[gpui_kit::test]
    fn an_unreadable_connection_is_told_about_after_a_save(cx: &mut TestAppContext) {
        let store = temp_store();
        let dir_store = store.clone();
        let good = serde_json::to_value(named("shop", "db.internal", 5432)).expect("json");
        let bad = serde_json::json!({ "id": Uuid::new_v4(), "engine": "made-up-engine" });
        std::fs::write(store.connections_path(), serde_json::json!([good, bad]).to_string()).expect("written");
        let profiles = cx.update(|cx| install(cx, Some(store)));
        let told = "1 saved connection couldn’t be read. It is kept in connections.json.";
        cx.update(|cx| {
            let s = profiles.read(cx);
            assert_eq!(s.profiles().len(), 1, "the good one, at once");
            assert_eq!(s.store_error().map(|e| e.as_ref()), Some(told));
        });
        cx.run_until_parked();
        cx.update(|cx| profiles.update(cx, |s, cx| s.save(named("new", "db.internal", 5433), cx)));
        cx.run_until_parked();
        cx.update(|cx| {
            let s = profiles.read(cx);
            assert_eq!(s.profiles().len(), 2);
            assert_eq!(s.store_error().map(|e| e.as_ref()), Some(told), "a save that worked says it still");
        });
        assert_eq!(dir_store.load_profiles().expect("reads").len(), 2);
        let file: Vec<serde_json::Value> = serde_json::from_slice(&std::fs::read(dir_store.connections_path()).expect("the file")).expect("a list");
        assert!(file.contains(&bad));
    }

    #[gpui_kit::test]
    fn confirm_commits_and_user_deletes_announce_only_real_changes(cx: &mut TestAppContext) {
        let profiles = cx.update(|cx| install(cx, None));
        let seen: Rc<RefCell<Vec<ProfileEvent>>> = Rc::default();
        let log = seen.clone();
        cx.update(|cx| cx.subscribe(&profiles, move |_, e: &ProfileEvent, _| log.borrow_mut().push(*e)).detach());
        let p = named("shop", "db.internal", 5432);
        let (id, confirm) = (p.id, p.confirm_commits);
        cx.update(|cx| profiles.update(cx, |s, cx| s.save(p, cx)));
        seen.borrow_mut().clear();
        // Already so: nothing to say; unknown id: nothing either.
        cx.update(|cx| profiles.update(cx, |s, cx| s.set_confirm_commits(id, confirm, cx)));
        cx.update(|cx| profiles.update(cx, |s, cx| s.set_confirm_commits(Uuid::new_v4(), !confirm, cx)));
        assert!(seen.borrow().is_empty());
        cx.update(|cx| profiles.update(cx, |s, cx| s.set_confirm_commits(id, !confirm, cx)));
        assert_eq!(*seen.borrow(), [ProfileEvent::Changed]);
        cx.update(|cx| assert_eq!(profiles.read(cx).profile(id).map(|p| p.confirm_commits), Some(!confirm)));
        seen.borrow_mut().clear();
        cx.update(|cx| profiles.update(cx, |s, cx| s.delete_by_user(id, true, cx)));
        assert_eq!(*seen.borrow(), [ProfileEvent::Changed, ProfileEvent::Deleted { id, keep_scratch: true }]);
        cx.update(|cx| assert_eq!(profiles.read(cx).deleted_name(id), Some("shop")));
    }

    #[gpui_kit::test]
    fn recent_hosts_list_each_host_once_with_its_connections(cx: &mut TestAppContext) {
        let profiles = cx.update(|cx| install(cx, None));
        cx.update(|cx| {
            profiles.update(cx, |s, cx| {
                s.save(named("a", "db.internal", 5432), cx);
                s.save(named("b", "db.internal", 5432), cx);
                s.save(named("c", "db.internal", 6543), cx);
                s.save(named("no host", "", 5432), cx);
            })
        });
        cx.update(|cx| {
            let hosts = profiles.read(cx).recent_hosts();
            let default = hosts.iter().find(|h| h.host == "db.internal").expect("the default port reads as the bare host");
            assert_eq!(default.connections, vec!["a".to_string(), "b".to_string()]);
            assert!(hosts.iter().any(|h| h.host == "db.internal:6543"), "another port is its own host");
            assert_eq!(hosts.len(), 2, "a connection without a host adds none");
        });
    }

    #[gpui_kit::test]
    fn groups_rename_ungroup_delete_and_fold(cx: &mut TestAppContext) {
        let profiles = cx.update(|cx| install(cx, Some(temp_store())));
        let (a, b, c) = (named("a", "h", 5432), named("b", "h", 5432), named("c", "h", 5432));
        let (ia, ib, ic) = (a.id, b.id, c.id);
        cx.update(|cx| {
            profiles.update(cx, |s, cx| {
                s.save(a, cx);
                s.save(b, cx);
                s.save(c, cx);
                s.set_group(ia, Some(" prod / finance ".into()), cx);
                s.set_group(ib, Some("Shop".into()), cx);
                s.add_group("Reports", cx);
            })
        });
        cx.update(|cx| {
            let s = profiles.read(cx);
            assert_eq!(s.groups(), vec![("prod/finance".into(), 1), ("Shop".into(), 1), ("Reports".into(), 0)]);
            assert_eq!(s.in_group(None).map(|p| p.id).collect::<Vec<_>>(), vec![ic]);
            assert_eq!(group_label("prod/finance"), "prod / finance");
        });
        cx.update(|cx| profiles.update(cx, |s, cx| s.rename_group("prod", "live", cx)));
        cx.update(|cx| assert_eq!(profiles.read(cx).profile(ia).and_then(|p| p.group.clone()).as_deref(), Some("live/finance")));
        cx.update(|cx| profiles.update(cx, |s, cx| s.ungroup("live/finance", cx)));
        cx.update(|cx| assert_eq!(profiles.read(cx).profile(ia).and_then(|p| p.group.clone()).as_deref(), Some("live")));
        cx.update(|cx| profiles.update(cx, |s, cx| s.set_folded("Shop", true, cx)));
        cx.update(|cx| assert!(profiles.read(cx).is_folded("Shop")));
        cx.update(|cx| profiles.update(cx, |s, cx| s.delete_group("Shop", false, cx)));
        cx.update(|cx| {
            let s = profiles.read(cx);
            assert_eq!(s.profile(ib).and_then(|p| p.group.clone()), None, "kept, with no group");
            assert!(!s.is_folded("Shop"));
            assert!(s.groups().iter().all(|(g, _)| g != "Shop"));
        });
        cx.update(|cx| profiles.update(cx, |s, cx| s.delete_group("live", true, cx)));
        cx.update(|cx| assert!(profiles.read(cx).profile(ia).is_none(), "deleted with its group"));
    }

    /// Startup never waits on the keychain: the list comes from the file at
    /// once, and saves made before the secrets load wait for them.
    #[gpui_kit::test]
    fn the_list_shows_before_the_saved_passwords_load(cx: &mut TestAppContext) {
        let store = temp_store();
        let saved = named("shop", "db.internal", 5432);
        store.save_profiles(std::slice::from_ref(&saved)).expect("saved");
        let profiles = cx.update(|cx| install(cx, Some(store.clone())));
        cx.update(|cx| {
            let s = profiles.read(cx);
            assert!(s.is_loading(), "the secrets load in the background");
            assert_eq!(s.password_storage(), None, "never asks the keychain on the main thread");
            assert_eq!(s.profiles().len(), 1, "the file's list is there at once");
        });
        // A change while loading is kept in memory and saved once loaded.
        let mut renamed = saved.clone();
        renamed.name = "shop (renamed)".into();
        cx.update(|cx| profiles.update(cx, |s, cx| s.save(renamed, cx)));
        cx.run_until_parked();
        cx.update(|cx| assert!(!profiles.read(cx).is_loading()));
        assert_eq!(store.load_profiles().expect("reads")[0].name, "shop (renamed)");
    }

    #[test]
    fn loaded_secrets_fill_untouched_and_unchanged_fields() {
        let mut a = named("a", "h", 1);
        let mut b = named("b", "h", 2);
        a.password.clear();
        b.password.clear();
        let plain = vec![a.clone(), b.clone()];
        let mut full_a = a.clone();
        full_a.password = "pa".into();
        let mut full_b = b.clone();
        full_b.password = "pb".into();
        // b renamed meanwhile; its password was left as the file had it.
        let mut current = vec![a.clone(), b.clone()];
        current[1].name = "b2".into();
        merge_loaded(&mut current, &[full_a.clone(), full_b], &plain);
        assert_eq!(current[0], full_a, "untouched: the loaded profile");
        assert_eq!((current[1].name.as_str(), current[1].password.as_str()), ("b2", "pb"));
        // A password typed meanwhile wins over the keychain's.
        let mut typed = vec![a.clone()];
        typed[0].password = "new".into();
        merge_loaded(&mut typed, std::slice::from_ref(&full_a), &plain);
        assert_eq!(typed[0].password, "new");
    }

    #[test]
    fn an_older_save_never_overwrites_a_newer_one() {
        let order = SaveOrder::default();
        let (first, second) = (order.ticket(), order.ticket());
        assert_eq!(order.write(second, || "second"), Some("second"));
        assert_eq!(order.write(first, || "first"), None, "skipped: the newer list is written");
        let third = order.ticket();
        assert_eq!(order.write(third, || "third"), Some("third"));
    }

    /// After a failed load, only a connection whose password was to come
    /// from the keychain is stopped; one asked each time, or with its
    /// password in hand, still tries.
    #[gpui_kit::test]
    fn a_failed_load_stops_only_connects_that_need_a_saved_password(cx: &mut TestAppContext) {
        let profiles = cx.update(|cx| install(cx, Some(temp_store())));
        cx.run_until_parked();
        let saved = named("shop", "db", 5432);
        cx.update(|cx| assert_eq!(profiles.read(cx).password_unavailable(&saved), None, "loaded: nothing stops it"));
        cx.update(|cx| {
            profiles.update(cx, |s, cx| {
                s.loading = Some(Loading::default());
                s.loaded(Err(anyhow::anyhow!("the file is broken")), cx);
            })
        });
        cx.update(|cx| {
            let s = profiles.read(cx);
            assert!(s.password_unavailable(&saved).is_some_and(|w| w.contains("the file is broken")));
            let mut asked = saved.clone();
            asked.password_source = jnana_db::PasswordSource::AskEachTime;
            assert_eq!(s.password_unavailable(&asked), None);
            let mut typed = saved.clone();
            typed.password = "pw".into();
            assert_eq!(s.password_unavailable(&typed), None);
        });
    }

    /// A keychain in memory, shared by the "runs" of one test.
    #[derive(Default)]
    struct MemKeychain(std::sync::Mutex<std::collections::HashMap<String, String>>);

    impl jnana_db::store::SecretStore for MemKeychain {
        fn get(&self, key: &str) -> Result<Option<String>, String> {
            Ok(self.0.lock().unwrap().get(key).cloned())
        }
        fn set(&self, key: &str, value: &str) -> Result<(), String> {
            self.0.lock().unwrap().insert(key.into(), value.into());
            Ok(())
        }
        fn delete(&self, key: &str) -> Result<(), String> {
            self.0.lock().unwrap().remove(key);
            Ok(())
        }
    }

    /// What a later run of Jnana reads for `id` (its own keychain cache).
    fn next_run_password(dir: &std::path::Path, keychain: &std::sync::Arc<MemKeychain>, id: Uuid) -> String {
        let store = Store::at(dir).with_secret_store(keychain.clone());
        store.load_profiles().expect("loads").into_iter().find(|p| p.id == id).map(|p| p.password).unwrap_or_default()
    }

    fn keychain_store(cx: &mut TestAppContext) -> (std::path::PathBuf, std::sync::Arc<MemKeychain>, Entity<ProfileStore>) {
        let dir = std::env::temp_dir().join(format!("jnana-passwords-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("a temp dir");
        let keychain = std::sync::Arc::new(MemKeychain::default());
        let store = Store::at(&dir).with_secret_store(keychain.clone());
        let profiles = cx.update(|cx| install(cx, Some(store)));
        cx.run_until_parked();
        (dir, keychain, profiles)
    }

    /// The user's rule (10 Dec): a password entered once, in the sign-in
    /// prompt or in Edit, is saved and used from then on, a found
    /// connection's too. Unticked "Save it in the keychain": this run only.
    #[gpui_kit::test]
    fn a_password_entered_once_is_kept_and_one_for_this_run_is_not(cx: &mut TestAppContext) {
        let (dir, keychain, profiles) = keychain_store(cx);
        let mut found = named("POD2", "10.0.0.9", 1521);
        found.password.clear();
        found.origin = Some(jnana_db::found::Origin {
            key: jnana_db::found::key(&found),
            sources: Vec::new(),
            imported_at: std::time::SystemTime::now(),
            last_sign_in: Some((jnana_db::found::SignInKind::NoPassword, std::time::SystemTime::now())),
            scripts: 0,
            history: 0,
        });
        let mut other = named("other", "10.0.0.8", 1521);
        other.password.clear();
        let (id, other_id) = (found.id, other.id);
        cx.update(|cx| profiles.update(cx, |s, cx| {
            s.save(found.clone(), cx);
            s.save(other, cx);
        }));
        cx.run_until_parked();
        assert_eq!(next_run_password(&dir, &keychain, id), "", "none yet");

        // The prompt, ticked (its default), or Edit: saved.
        let mut typed = found.clone();
        typed.password = "pw".into();
        cx.update(|cx| profiles.update(cx, |s, cx| s.save(typed, cx)));
        cx.run_until_parked();
        assert_eq!(next_run_password(&dir, &keychain, id), "pw", "saved for the next run");
        // A later save of something else keeps it.
        cx.update(|cx| profiles.update(cx, |s, cx| s.touch(id, cx)));
        cx.run_until_parked();
        assert_eq!(next_run_password(&dir, &keychain, id), "pw");

        // Unticked: used now, never written, not even by a later save.
        cx.update(|cx| profiles.update(cx, |s, cx| s.use_password_this_session(other_id, "once".into(), cx)));
        cx.update(|cx| profiles.update(cx, |s, cx| s.touch(other_id, cx)));
        cx.run_until_parked();
        cx.update(|cx| assert_eq!(profiles.read(cx).profile(other_id).map(|p| p.password.clone()).as_deref(), Some("once")));
        assert_eq!(next_run_password(&dir, &keychain, other_id), "", "this run only");

        // Edit with the password emptied: the user removed it.
        let mut emptied = cx.update(|cx| profiles.read(cx).profile(id).cloned()).expect("still saved");
        emptied.password.clear();
        cx.update(|cx| profiles.update(cx, |s, cx| s.save(emptied, cx)));
        cx.run_until_parked();
        assert_eq!(next_run_password(&dir, &keychain, id), "", "an emptied password is removed");
    }

    /// Delete connection says "Jnana forgets its settings and saved
    /// password": the keychain entry goes too. A merge's dropped copy's
    /// goes, and its Undo writes it back.
    #[gpui_kit::test]
    fn deleting_forgets_the_saved_password_and_undo_merge_brings_it_back(cx: &mut TestAppContext) {
        let (dir, keychain, profiles) = keychain_store(cx);
        let mut gone = named("gone", "10.0.0.7", 5432);
        gone.password = "gone-pw".into();
        let kept = named("shop", "db.internal", 5432);
        let mut copy = kept.clone();
        copy.id = Uuid::new_v4();
        copy.name = "shop copy".into();
        copy.password = "copy-pw".into();
        let (gone_id, kept_id, copy_id) = (gone.id, kept.id, copy.id);
        cx.update(|cx| profiles.update(cx, |s, cx| {
            s.save(gone, cx);
            s.save(kept, cx);
            s.save(copy, cx);
        }));
        cx.run_until_parked();
        assert!(!next_run_password(&dir, &keychain, gone_id).is_empty());

        cx.update(|cx| profiles.update(cx, |s, cx| s.delete_by_user(gone_id, true, cx)));
        cx.run_until_parked();
        assert!(Store::at(&dir).with_secret_store(keychain.clone()).password(gone_id).is_none(), "forgotten with it");

        // Merge the copy away, then Undo.
        cx.update(|cx| profiles.update(cx, |s, cx| {
            let plan = s.plan_merge(kept_id, copy_id, &crate::merge::OpenState::default()).expect("a plan");
            s.merge(&plan, crate::merge::MergeChoice::Stricter { password: crate::merge::PasswordPick::Kept }, false, cx);
        }));
        cx.run_until_parked();
        assert!(Store::at(&dir).with_secret_store(keychain.clone()).password(copy_id).is_none(), "the dropped copy's goes");
        cx.update(|cx| assert!(profiles.update(cx, |s, cx| s.undo_merge_of(kept_id, cx))));
        cx.run_until_parked();
        assert_eq!(next_run_password(&dir, &keychain, copy_id), "copy-pw", "Undo writes it back");
    }

    /// A keychain that refuses until told not to (the user's Deny, then
    /// Allow on Try again).
    #[derive(Default)]
    struct Keychain {
        allow: std::sync::atomic::AtomicBool,
    }

    impl jnana_db::store::SecretStore for Keychain {
        fn get(&self, _: &str) -> Result<Option<String>, String> {
            if self.allow.load(std::sync::atomic::Ordering::SeqCst) { Ok(None) } else { Err("The user name or passphrase you entered is not correct.".into()) }
        }
        fn set(&self, _: &str, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn delete(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
    }

    /// Denied: connects that need a saved password fail with the
    /// keychain's words and where to ask again; Try again asks again.
    #[gpui_kit::test]
    fn a_denied_secret_store_says_why_and_try_again_asks_again(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("jnana-denied-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("a temp dir");
        let saved = named("shop", "db", 5432);
        Store::at(&dir).with_password_storage(jnana_db::store::PasswordStorage::File).save_profiles(std::slice::from_ref(&saved)).expect("saved");
        let keychain = std::sync::Arc::new(Keychain::default());
        let store = Store::at(&dir).with_secret_store(keychain.clone());
        let profiles = cx.update(|cx| install(cx, Some(store)));
        cx.run_until_parked();
        cx.update(|cx| {
            let s = profiles.read(cx);
            let why = s.load_error().expect("the denial is kept");
            assert!(why.starts_with("Couldn’t read saved passwords from") && why.contains("passphrase you entered is not correct"), "{why}");
            let connect = s.password_unavailable(&saved).expect("a saved password is needed");
            assert!(connect.contains("Try again"), "{connect}");
        });
        keychain.allow.store(true, std::sync::atomic::Ordering::SeqCst);
        cx.update(|cx| assert!(profiles.update(cx, |s, cx| s.retry_keychain(cx)), "it asks again"));
        cx.update(|cx| assert!(profiles.read(cx).is_loading()));
        cx.run_until_parked();
        cx.update(|cx| {
            let s = profiles.read(cx);
            assert_eq!(s.load_error(), None);
            assert_eq!(s.password_storage(), Some(jnana_db::store::PasswordStorage::Keychain));
            assert_eq!(s.password_unavailable(&saved), None);
        });
        // Nothing to retry once it answered, nor with File chosen on purpose.
        cx.update(|cx| assert!(!profiles.update(cx, |s, cx| s.retry_keychain(cx))));
    }
}
