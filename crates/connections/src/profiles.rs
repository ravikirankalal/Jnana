//! `ProfileStore`: the saved connection profiles and the settings store they
//! live in (phase 4 step 7.1). Nothing here knows about live sessions; the
//! [`crate::ConnectionRegistry`] follows it through [`ProfileEvent`].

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
}

/// The saved connection profiles. One entity, stored as a global.
pub struct ProfileStore {
    profiles: Vec<ConnectionProfile>,
    store: Option<Store>,
    store_error: Option<SharedString>,
    /// What the profiles deleted this run were called.
    deleted: Vec<(Uuid, String)>,
}

pub(crate) struct GlobalProfilesRef(pub(crate) Entity<ProfileStore>);
impl Global for GlobalProfilesRef {}

impl EventEmitter<ProfileEvent> for ProfileStore {}

/// Creates the global [`ProfileStore`] from `store` (none: nothing is read
/// or written).
pub(crate) fn install(cx: &mut App, store: Option<Store>) -> Entity<ProfileStore> {
    let (profiles, store_error) = match store.as_ref().map(|s| s.load_profiles()) {
        Some(Ok(p)) => (p, None),
        Some(Err(e)) => (Vec::new(), Some(format!("Couldn’t read saved connections: {e:#}").into())),
        None => (Vec::new(), None),
    };
    let entity = cx.new(|_| ProfileStore { profiles, store, store_error, deleted: Vec::new() });
    cx.set_global(GlobalProfilesRef(entity.clone()));
    entity
}

impl ProfileStore {
    pub fn global(cx: &App) -> Entity<Self> {
        cx.global::<GlobalProfilesRef>().0.clone()
    }

    pub fn profiles(&self) -> &[ConnectionProfile] {
        &self.profiles
    }

    pub fn profile(&self, id: Uuid) -> Option<&ConnectionProfile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    /// Adds or replaces a profile and saves the list.
    pub fn save(&mut self, profile: ConnectionProfile, cx: &mut Context<Self>) {
        match self.profiles.iter_mut().find(|p| p.id == profile.id) {
            Some(slot) => *slot = profile,
            None => self.profiles.push(profile),
        }
        self.persist();
        cx.emit(ProfileEvent::Changed);
        cx.notify();
    }

    /// Turns History's Keep results on or off for connection `id` and saves
    /// the list; an open connection follows from its next statement (the
    /// registry applies it). Nothing when `id` is unknown or already so.
    pub fn set_keep_results(&mut self, id: Uuid, on: bool, cx: &mut Context<Self>) {
        let Some(profile) = self.profiles.iter_mut().find(|p| p.id == id) else { return };
        if profile.keep_results == on {
            return;
        }
        profile.keep_results = on;
        self.persist();
        cx.emit(ProfileEvent::Changed);
        cx.notify();
    }

    /// Notes that profile `id` was just opened (`last_used`), so saved
    /// connections list last used first. Saved; nothing when `id` is unknown.
    pub fn touch(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(profile) = self.profiles.iter_mut().find(|p| p.id == id) else { return };
        profile.last_used = Some(std::time::SystemTime::now());
        self.persist();
        cx.emit(ProfileEvent::Changed);
        cx.notify();
    }

    /// Deletes a profile and saves the list (the registry disconnects it).
    pub fn delete(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if let Some(p) = self.profile(id) {
            self.deleted.push((id, p.display_name()));
        }
        self.profiles.retain(|p| p.id != id);
        self.persist();
        cx.emit(ProfileEvent::Changed);
        cx.notify();
    }

    /// Deletes a profile as the user asked (Delete connection), keeping its
    /// scratch file or not: the window does what `keep_scratch` says.
    pub fn delete_by_user(&mut self, id: Uuid, keep_scratch: bool, cx: &mut Context<Self>) {
        self.delete(id, cx);
        cx.emit(ProfileEvent::Deleted { id, keep_scratch });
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

    fn persist(&mut self) {
        if let Some(store) = &self.store {
            self.store_error = store.save_profiles(&self.profiles).err().map(|e| format!("Couldn’t save connections: {e:#}").into());
        }
    }

    pub fn store_error(&self) -> Option<&SharedString> {
        self.store_error.as_ref()
    }

    /// Where saved passwords go: the system keychain, or the settings file.
    pub fn password_storage(&self) -> Option<jnana_db::store::PasswordStorage> {
        self.store.as_ref().map(|s| s.password_storage())
    }

    /// Hosts used recently, most recent first, with the saved connections on
    /// each (the Host field's suggestions).
    pub fn recent_hosts(&self) -> Vec<jnana_db::RecentHost> {
        let mut hosts: Vec<jnana_db::RecentHost> =
            self.store.as_ref().and_then(|s| s.load_recent_hosts().ok()).map(|r| r.hosts().to_vec()).unwrap_or_default();
        // Saved connections whose host isn't listed yet come after.
        for p in &self.profiles {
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
        let read = dir_store.load_profiles().expect("the saved list reads back");
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].id, id);
        assert_eq!(read[0].name, "shop (renamed)");
    }

    #[gpui_kit::test]
    fn keep_results_and_user_deletes_announce_only_real_changes(cx: &mut TestAppContext) {
        let profiles = cx.update(|cx| install(cx, None));
        let seen: Rc<RefCell<Vec<ProfileEvent>>> = Rc::default();
        let log = seen.clone();
        cx.update(|cx| cx.subscribe(&profiles, move |_, e: &ProfileEvent, _| log.borrow_mut().push(*e)).detach());
        let p = named("shop", "db.internal", 5432);
        let (id, keep) = (p.id, p.keep_results);
        cx.update(|cx| profiles.update(cx, |s, cx| s.save(p, cx)));
        seen.borrow_mut().clear();
        // Already so: nothing to say; unknown id: nothing either.
        cx.update(|cx| profiles.update(cx, |s, cx| s.set_keep_results(id, keep, cx)));
        cx.update(|cx| profiles.update(cx, |s, cx| s.set_keep_results(Uuid::new_v4(), !keep, cx)));
        assert!(seen.borrow().is_empty());
        cx.update(|cx| profiles.update(cx, |s, cx| s.set_keep_results(id, !keep, cx)));
        assert_eq!(*seen.borrow(), [ProfileEvent::Changed]);
        cx.update(|cx| assert_eq!(profiles.read(cx).profile(id).map(|p| p.keep_results), Some(!keep)));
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
}
