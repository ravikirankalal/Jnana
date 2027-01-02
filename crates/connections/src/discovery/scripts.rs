//! Which of DBeaver's scripts and statements came along: once for a
//! connection, what was copied, and what is still missing.
//!
//! Not here: copying them (the app), the copiers' record itself
//! (`crate::copy_log`), writing the state file (`super::state`).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::SystemTime;

use gpui_kit::{App, Context};
use jnana_db::ConnectionProfile;
use jnana_db::found;
use uuid::Uuid;

use crate::copy_log::CopyLog;
use crate::profiles::ProfileStore;

use super::{Discovery, DiscoveryEvent};

/// The keys an older version may have noted `p`'s scripts under.
fn older_notes(p: &ConnectionProfile) -> Vec<String> {
    let mut notes = vec![found::remembered(&found::key(p))];
    for note in found::older_keys(p) {
        if !notes.contains(&note) {
            notes.push(note);
        }
    }
    notes
}

fn is_from_dbeaver(p: &ConnectionProfile) -> bool {
    p.origin.as_ref().is_some_and(|o| o.sources.iter().any(|s| s.place == "dbeaver"))
}

impl Discovery {
    /// Whether the DBeaver scripts and statements of connection `id` are to
    /// be brought now: once for a connection (its id, or one merged into it),
    /// and not while they are under way. [`Self::brought_done`] ends it.
    pub fn claim_bringing(&mut self, id: Uuid, cx: &App) -> bool {
        let store = ProfileStore::global(cx).read(cx);
        if self.importing > 0 || store.profile(id).is_none() {
            return false;
        }
        let brought = |id: &Uuid| self.brought.contains(&id.to_string());
        if brought(&id) || store.links().merged_into().keys().any(|from| store.resolve(*from) == id && brought(from)) {
            return false;
        }
        self.bringing.insert(id)
    }

    /// Import from DBeaver is bringing for `id`: a scan ending meanwhile
    /// leaves it to the import.
    pub fn under_way(&mut self, id: Uuid) {
        self.bringing.insert(id);
    }

    /// An Import from DBeaver window opened: the person chooses there what
    /// comes, so nothing is brought by itself until
    /// [`Self::release_bringing`]. A later scan brings what waited.
    pub fn hold_bringing(&mut self) {
        self.importing += 1;
    }

    /// The window closed.
    pub fn release_bringing(&mut self) {
        self.importing = self.importing.saturating_sub(1);
    }

    /// The bringing for `id` ended. `tried`: it ran, and is noted whatever
    /// of it failed (trying again at every scan would bring back what the
    /// person deleted). Not tried (DBeaver couldn't be read), the next scan
    /// that finds the connection does it; so after a quit, which notes
    /// nothing.
    pub fn brought_done(&mut self, id: Uuid, tried: bool, cx: &mut Context<Self>) {
        self.bringing.remove(&id);
        if tried {
            self.copy_log.forget(id);
            self.brought.insert(id.to_string());
            self.brought_unsaved = true;
            if self.bringing.is_empty() {
                // The last under way, so the whole run's end.
                self.write_notes(cx);
            } else {
                self.write_notes_soon(cx);
            }
        }
    }

    /// The scripts (by their path in DBeaver's folder) copied for `id` by a
    /// bringing not noted as done: not to be copied again, edited or deleted
    /// since.
    pub fn copied(&self, id: Uuid) -> HashSet<String> {
        self.copy_log.copied(id)
    }

    /// Where a copier notes each script as it lands.
    pub fn copy_log(&self) -> CopyLog {
        self.copy_log.clone()
    }

    /// How many of [`Self::missing_scripts`] there are.
    pub fn scripts_missing(&self) -> usize {
        self.missed.len()
    }

    /// DBeaver's scripts that did not come in and are not there yet: the
    /// connection, the script's path under `Scripts` and its file (both
    /// empty: the statements of its scripts, for History).
    pub fn missing_scripts(&self) -> Vec<(Uuid, String, PathBuf)> {
        self.missed.iter().map(|((id, name), file)| (*id, name.clone(), file.clone())).collect()
    }

    /// Says on DBeaver's place that these scripts of connection `id` (name
    /// and file) did not come in, and what brings them.
    pub fn bringing_missed(&mut self, id: Uuid, scripts: Vec<(String, PathBuf)>, cx: &mut Context<Self>) {
        self.missed.extend(scripts.into_iter().map(|(name, file)| ((id, name), file)));
        self.note_missed(cx);
    }

    /// The scripts `names` of connection `id` need no saying any more: they
    /// were brought, are there by hand, or DBeaver no longer has them.
    pub fn scripts_in(&mut self, id: Uuid, names: &[String], cx: &mut Context<Self>) {
        let before = self.missed.len();
        for name in names {
            self.missed.remove(&(id, name.clone()));
        }
        if self.missed.len() == before {
            return;
        }
        if self.missed.is_empty()
            && let Some(place) = self.place_mut("dbeaver")
        {
            place.note = None;
        }
        self.note_missed(cx);
    }

    fn note_missed(&mut self, cx: &mut Context<Self>) {
        self.show_missed();
        self.brought_unsaved = true;
        self.write_notes_soon(cx);
        cx.emit(DiscoveryEvent::Changed);
        cx.notify();
    }

    /// Puts the missing scripts on the DBeaver place, over what a scan says
    /// there: they are not tried again by themselves.
    pub(super) fn show_missed(&mut self) {
        let missed = self.missed.len();
        if missed == 0 {
            return;
        }
        let (scripts, them) = if missed == 1 { ("script", "it") } else { ("scripts", "them") };
        if let Some(place) = self.place_mut("dbeaver") {
            place.note = Some(format!("{missed} {scripts} missing: Import from DBeaver… brings {them}"));
        }
    }

    /// The connections an older version's note of "brought" could be about,
    /// each with its scripts folder. None when no such note is left.
    pub(super) fn older_note_holders(&self, cx: &App) -> Vec<(Uuid, Option<PathBuf>)> {
        if self.brought.iter().all(|note| Uuid::parse_str(note).is_ok()) {
            return Vec::new();
        }
        let store = ProfileStore::global(cx).read(cx);
        let noted = |p: &&ConnectionProfile| is_from_dbeaver(p) && older_notes(p).iter().any(|note| self.brought.contains(note));
        store.profiles().iter().filter(noted).map(|p| (p.id, crate::doors::scripts_folder(p.id, cx))).collect()
    }

    /// Makes each older note one connection's. An older version noted a key,
    /// which several can share now, and could note it before the scripts were
    /// there: it is the note of the connection that has scripts today (the one
    /// found first, of several), and of no other. All others get theirs
    /// brought, what is there unchanged left.
    pub(super) fn convert_older_notes(&mut self, with_scripts: &HashSet<Uuid>, cx: &App) {
        let mut owners: HashMap<String, Option<(Option<SystemTime>, Uuid)>> = HashMap::new();
        for p in ProfileStore::global(cx).read(cx).profiles().iter().filter(|p| is_from_dbeaver(p)) {
            let this = (p.origin.as_ref().map(|o| o.imported_at), p.id);
            for note in older_notes(p) {
                if self.brought.contains(&note) {
                    let owner = owners.entry(note).or_default();
                    if with_scripts.contains(&p.id) && owner.is_none_or(|o| this < o) {
                        *owner = Some(this);
                    }
                }
            }
        }
        for (note, owner) in owners {
            self.brought.remove(&note);
            if let Some((_, id)) = owner {
                self.brought.insert(id.to_string());
            }
        }
        self.note_brought();
    }

    fn note_brought(&mut self) {
        // A scan marks hundreds: written with its batch.
        if self.progress.running && self.scan.is_some() {
            self.brought_unsaved = true;
        } else {
            self.save_state();
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Global, TestAppContext};
    use jnana_db::found::{ScanEvent, SourceRef};

    use super::super::state::{STATE_FILE, load_state};
    use super::super::tests::{candidate, scan, through};
    use super::super::{BATCH, install};
    use super::*;

    /// An older version noted "brought" by a key two connections behind
    /// different jumps share now: it is the one with scripts that had them,
    /// and the other's still come.
    #[gpui_kit::test]
    fn an_older_note_of_brought_is_one_connections(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("jnana-discovery-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("a temp dir");
        let twin = |jump: &str| {
            let mut p = through(Some(jump), "", "dbeaver").profile;
            p.origin = Some(found::Origin { key: found::key(&p), sources: vec![SourceRef { place: "dbeaver", label: "DBeaver".into(), detail: None, has_password: false }], imported_at: SystemTime::now(), last_sign_in: None, scripts: 1, history: 0 });
            p
        };
        let (a, b) = (twin("jump-a.example.net"), twin("jump-b.example.net"));
        std::fs::write(dir.join(STATE_FILE), format!("scanned_once\nbrought {}\n", found::older_keys(&a)[1])).expect("seed the state");
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        for p in [&a, &b] {
            cx.update(|cx| store.update(cx, |s, cx| s.save(p.clone(), cx)));
        }
        let discovery = cx.update(|cx| install(cx, Some(dir.clone())));
        // A's folder holds a script; B has none.
        std::fs::create_dir_all(dir.join(a.id.to_string())).expect("A's folder");
        std::fs::write(dir.join(a.id.to_string()).join("a.sql"), "select 1").expect("A's script");
        cx.update(|cx| {
            cx.set_global(Asked(dir.clone(), Default::default()));
            crate::doors::set_scripts_folder(folder_of, cx);
        });
        scan(cx, &discovery, Vec::new());
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(cx.global::<Asked>().1.get(), 2, "each folder asked for once");
            discovery.update(cx, |d, cx| {
                // B is asked first: the note is still A's.
                assert!(d.claim_bringing(b.id, cx), "B's come");
                assert!(!d.claim_bringing(a.id, cx), "A's are not copied twice");
                assert!(!d.claim_bringing(b.id, cx), "nor B's");
                // Cut short (a quit, a failed copy): not noted, brought again.
                d.brought_done(b.id, false, cx);
                assert!(d.claim_bringing(b.id, cx), "B's come after all");
                d.brought_done(b.id, true, cx);
                assert!(!d.claim_bringing(b.id, cx), "once they are there, no more");
            })
        });
    }

    /// An older version noted "brought" before anything was there: with no
    /// scripts in any folder, the note says nothing and both are brought.
    #[gpui_kit::test]
    fn an_older_note_without_scripts_brings_them(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("jnana-discovery-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("a temp dir");
        let mut p = through(Some("jump-a.example.net"), "", "dbeaver").profile;
        p.origin = Some(found::Origin { key: found::key(&p), sources: vec![SourceRef { place: "dbeaver", label: "DBeaver".into(), detail: None, has_password: false }], imported_at: SystemTime::now(), last_sign_in: None, scripts: 1, history: 0 });
        std::fs::write(dir.join(STATE_FILE), format!("scanned_once\nbrought {}\n", found::older_keys(&p)[1])).expect("seed the state");
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        cx.update(|cx| store.update(cx, |s, cx| s.save(p.clone(), cx)));
        let discovery = cx.update(|cx| install(cx, Some(dir.clone())));
        cx.update(|cx| {
            cx.set_global(Asked(dir.clone(), Default::default()));
            crate::doors::set_scripts_folder(folder_of, cx);
        });
        scan(cx, &discovery, Vec::new());
        cx.run_until_parked();
        cx.update(|cx| discovery.update(cx, |d, cx| assert!(d.claim_bringing(p.id, cx))));
    }

    /// While Import from DBeaver brings for a connection a scan does not; a
    /// bringing that ran is noted, failed or not; one cut short keeps what it
    /// had copied, over a restart.
    #[gpui_kit::test]
    fn a_bringing_is_noted_once_it_ran(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("jnana-discovery-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("a temp dir");
        std::fs::write(dir.join(STATE_FILE), "scanned_once\n").expect("seed the state");
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let p = candidate("db.example.com").profile;
        let id = p.id;
        cx.update(|cx| store.update(cx, |s, cx| s.save(p, cx)));
        let discovery = cx.update(|cx| install(cx, Some(dir.clone())));
        let log = cx.update(|cx| {
            discovery.update(cx, |d, cx| {
                d.under_way(id);
                assert!(!d.claim_bringing(id, cx), "the import has it");
                d.copy_log()
            })
        });
        // The copier notes each as it lands, nothing else running; once
        // Jnana is quitting none is started.
        for name in ["reports/a.sql", "reports/b.sql"] {
            assert_eq!(log.copy(id, name, || Ok::<_, ()>(())), Some(Ok(())));
        }
        log.stop();
        assert_eq!(log.copy(id, "reports/c.sql", || Ok::<_, ()>(())), None);
        // The next launch has them.
        let discovery = cx.update(|cx| install(cx, Some(dir.clone())));
        let other = Uuid::new_v4();
        cx.update(|cx| {
            discovery.update(cx, |d, cx| {
                assert_eq!(d.copied(id).len(), 2, "not to be copied again");
                d.under_way(id);
                d.under_way(other);
                d.brought_done(id, true, cx);
                assert!(!d.claim_bringing(id, cx), "noted, not brought at every scan");
                assert!(d.copied(id).is_empty());
            })
        });
        // With another still under way it waits to be written with what
        // comes; the last one's end writes at once.
        cx.run_until_parked();
        assert!(!load_state(&dir).brought.contains(&id.to_string()));
        cx.update(|cx| discovery.update(cx, |d, cx| d.brought_done(other, true, cx)));
        cx.run_until_parked();
        let state = load_state(&dir);
        assert!(state.copied.is_empty());
        assert!([id, other].iter().all(|id| state.brought.contains(&id.to_string())));
        // The copiers' record is gone with it: nothing comes back from it.
        let again = cx.update(|cx| install(cx, Some(dir.clone())));
        cx.update(|cx| assert!(again.read(cx).copied(id).is_empty()));
    }

    /// Scripts that didn't come in are said until an import brings them,
    /// over restarts and later scans; an Import from DBeaver window holds
    /// what is brought by itself.
    #[gpui_kit::test]
    fn missing_scripts_are_said_until_an_import(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("jnana-discovery-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("a temp dir");
        std::fs::write(dir.join(STATE_FILE), "scanned_once\n").expect("seed the state");
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let p = candidate("db.example.com").profile;
        let id = p.id;
        cx.update(|cx| store.update(cx, |s, cx| s.save(p, cx)));
        let discovery = cx.update(|cx| install(cx, Some(dir.clone())));
        let names = ["a.sql".to_string(), "b.sql".to_string()];
        let missing = names.iter().map(|n| (n.clone(), dir.join(n))).collect();
        cx.update(|cx| discovery.update(cx, |d, cx| d.bringing_missed(id, missing, cx)));
        cx.executor().advance_clock(BATCH);
        cx.run_until_parked();
        let discovery = cx.update(|cx| install(cx, Some(dir.clone())));
        let note = |d: &Discovery| d.progress().places.iter().find(|p| p.id == "dbeaver").and_then(|p| p.note.clone());
        cx.update(|cx| {
            discovery.update(cx, |d, cx| {
                d.begin_simulated(cx);
                d.apply(ScanEvent::PlaceDone { place: "dbeaver", found: 4, note: None }, cx);
                assert_eq!(d.scripts_missing(), 2);
                // An import clears what it really brought, nothing else.
                d.note_dbeaver_workspace(dir.clone(), 4, cx);
                d.scripts_in(id, &names[..1], cx);
                assert_eq!(d.missing_scripts(), vec![(id, names[1].clone(), dir.join(&names[1]))]);
                assert_eq!(note(d).as_deref(), Some("1 script missing: Import from DBeaver… brings it"));
                d.hold_bringing();
                assert!(!d.claim_bringing(id, cx), "the window has the say");
                d.release_bringing();
                assert!(d.claim_bringing(id, cx));
                d.scripts_in(id, &names[1..], cx);
                assert_eq!((d.scripts_missing(), note(d)), (0, None));
            })
        });
    }

    /// The test's scripts folders, and how often one was asked for.
    struct Asked(std::path::PathBuf, std::cell::Cell<usize>);

    impl Global for Asked {}

    fn folder_of(id: Uuid, cx: &App) -> Option<std::path::PathBuf> {
        let asked = cx.global::<Asked>();
        asked.1.set(asked.1.get() + 1);
        Some(asked.0.join(id.to_string()))
    }
}
