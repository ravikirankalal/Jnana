//! Joining what a scan found into the saved connections: which one a find is,
//! what it adds there, what waits for the scan's end, and what is then
//! announced.
//!
//! Not here: when a find is the same database (`jnana_db::found`), the scan
//! and its turns (`super`), sign-in tries (`super::sign_in`).

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::SystemTime;

use gpui_kit::{App, Context};
use jnana_db::ConnectionProfile;
use jnana_db::found::{self, Candidate};
use uuid::Uuid;

use crate::profiles::ProfileStore;

use super::{Discovery, DiscoveryEvent};

/// The saved connections `candidate`, of no saved target, could be but for the
/// way there, and whether it may join each (`found::same_but_for_the_way`).
fn alike_saved(store: &ProfileStore, candidate: &Candidate) -> Vec<(Uuid, bool)> {
    let saved = store.profiles().iter();
    saved.filter_map(|p| found::same_but_for_the_way(p, &candidate.profile, &candidate.sources).map(|joins| (p.id, joins))).collect()
}

/// `p`, a found connection, as a scan would find it again.
fn candidate_of(p: &ConnectionProfile) -> Option<Candidate> {
    let origin = p.origin.as_ref()?;
    Some(Candidate {
        key: origin.key.clone(),
        profile: p.clone(),
        sources: origin.sources.clone(),
        needs_you: Vec::new(),
        scripts: origin.scripts,
        history: origin.history,
    })
}

/// What of `p` the person could have changed (no secrets, nor what a sign-in
/// noted on it), as a number that stays the same over restarts.
fn fingerprint(p: &ConnectionProfile) -> u64 {
    let mut same = p.clone();
    same.origin = None;
    same.password.clear();
    if let Some(ssh) = same.ssh.as_mut() {
        ssh.secret.clear();
        ssh.jumps.iter_mut().for_each(|j| j.secret.clear());
    }
    format!("{same:?}").bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

impl Discovery {
    /// Says what the run found as it is now that it has ended: the count, and
    /// each found connection. Not before: an entry may still be taken into
    /// another, and what is brought along for one ([`DiscoveryEvent::Imported`])
    /// would stay behind it.
    pub(super) fn announce(&mut self, cx: &mut Context<Self>) {
        let touched = std::mem::take(&mut self.touched);
        self.progress.found = touched.len();
        let store = ProfileStore::global(cx).read(cx);
        // One still undecided (the run was cut short) may yet be taken into
        // another: nothing is brought for it until then.
        let decided = |id: &Uuid| !self.undecided.contains_key(id) && store.profile(*id).is_some_and(|p| p.origin.is_some());
        let found: Vec<Uuid> = touched.into_iter().filter(decided).collect();
        // Who the older notes of "brought" are about is settled once, before
        // anything is brought, each folder read once and not on this thread.
        let holders = self.older_note_holders(cx);
        if holders.is_empty() {
            found.into_iter().for_each(|id| cx.emit(DiscoveryEvent::Imported(id)));
            return;
        }
        cx.spawn(async move |this, cx| {
            let with_scripts = cx
                .background_executor()
                .spawn(async move {
                    // Really something of theirs, not a hidden file the
                    // system leaves.
                    let holds = |folder: &PathBuf| {
                        std::fs::read_dir(folder).is_ok_and(|found| found.flatten().any(|e| !e.file_name().to_string_lossy().starts_with('.')))
                    };
                    holders.into_iter().filter(|(_, folder)| folder.as_ref().is_some_and(holds)).map(|(id, _)| id).collect::<HashSet<Uuid>>()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.convert_older_notes(&with_scripts, cx);
                found.into_iter().for_each(|id| cx.emit(DiscoveryEvent::Imported(id)));
            });
        })
        .detach();
    }

    /// Puts `candidate` in the profile store (written with its batch,
    /// [`super::BATCH`]): a new found profile,
    /// or its places merged into the saved profile with the same target
    /// (phase 15, decision 15: `same_target`, so an edited host still
    /// matches). A profile the user made keeps its settings; the place, its
    /// scripts and history counts go to its `also_in`.
    pub(super) fn import(&mut self, candidate: Candidate, cx: &mut Context<Self>) {
        if found::is_deleted(&self.forgotten, &candidate.profile, &candidate.key) {
            return;
        }
        let first = self.seen.insert(candidate.key.clone());
        if first {
            self.progress.found += 1;
        }
        let store = ProfileStore::global(cx);
        let existing = store.read(cx).first_with_target(&candidate.profile).cloned();
        self.held.retain(|held| held.key != candidate.key);
        // With none of this target, one that could be a saved connection but
        // for the way waits until every way found is known.
        if existing.is_none() && !alike_saved(store.read(cx), &candidate).is_empty() {
            self.held.push(candidate);
            return;
        }
        self.take(candidate, existing, first, cx);
    }

    /// Decides about those held back, now that the scan has said every way:
    /// one joins the saved connection it could be when its way is the only one
    /// for that connection, found now or saved already; with two or more, none
    /// does and all are added. Places naming the same way are one candidate. A
    /// place with no SSH (a .pgpass line) says nothing of a way: it is not
    /// counted, goes with the one that joins, stays where it was joined
    /// before, and joins none where there are two ways to guess between.
    ///
    /// The strongest way is decided first (jumps, a tunnel without, no SSH),
    /// and a weaker entry a scan added and no whole scan has decided about,
    /// untouched since, is decided with them: it moves into the one it could
    /// be. So the order in which the places are read decides nothing.
    pub(super) fn join_held(&mut self, cx: &mut Context<Self>) {
        let held = std::mem::take(&mut self.held);
        let store = ProfileStore::global(cx);
        let jumped: Vec<Candidate> = held.iter().filter(|c| found::way_rank(&c.profile) == 2).cloned().collect();
        let registry = crate::ConnectionRegistry::try_global(cx);
        let provisional: Vec<(Uuid, u8)> = self
            .undecided
            .iter()
            .filter_map(|(id, as_added)| {
                let now = store.read(cx).profile(*id)?;
                // One with its scripts brought stays: they would be left
                // behind.
                let left = !self.hands.contains(id)
                    && !self.brought.contains(&id.to_string())
                    && !self.bringing.contains(id)
                    && fingerprint(now) == *as_added
                    && registry.as_ref().is_none_or(|r| r.read(cx).status(*id) == crate::ConnStatus::Idle);
                left.then(|| (*id, found::way_rank(now)))
            })
            .collect();
        for rank in [2, 1, 0] {
            for candidate in held.iter().filter(|c| found::way_rank(&c.profile) == rank) {
                let joined = self.joins(candidate, rank, &provisional, &jumped, cx);
                self.take(candidate.clone(), joined, true, cx);
            }
            for (id, _) in provisional.iter().filter(|(_, r)| *r == rank) {
                let Some(entry) = store.read(cx).profile(*id).and_then(candidate_of) else { continue };
                if let Some(into) = self.joins(&entry, rank, &provisional, &jumped, cx) {
                    self.absorb(*id, entry, into, cx);
                }
            }
        }
    }

    /// The saved connection `candidate`, of `rank`, joins, if it is one:
    /// `provisional` entries weaker than it are no target, and `jumped` are the
    /// ways this scan held that count against a target.
    fn joins(&self, candidate: &Candidate, rank: u8, provisional: &[(Uuid, u8)], jumped: &[Candidate], cx: &App) -> Option<ConnectionProfile> {
        let store = ProfileStore::global(cx).read(cx);
        let weaker = |id: Uuid| provisional.iter().any(|(p, r)| *p == id && *r < rank);
        let itself = |id: Uuid| candidate.profile.id == id;
        let alike: Vec<(Uuid, bool)> = alike_saved(store, candidate).into_iter().filter(|(id, _)| !weaker(*id) && !itself(*id)).collect();
        if candidate.profile.ssh.is_none() {
            let listed = alike.iter().filter_map(|(id, _)| store.profile(*id)).find(|p| found::lists(p, &candidate.sources));
            if let Some(before) = listed {
                return Some(before.clone());
            }
        }
        let [(id, true)] = alike.as_slice() else { return None };
        let target = store.profile(*id)?;
        let others = store.profiles().iter().filter(|p| p.id != target.id && !itself(p.id));
        let ways: HashSet<String> = others.chain(jumped.iter().map(|c| &c.profile)).filter_map(|p| found::jumped_way_for(p, target)).collect();
        (ways.len() <= 1).then(|| target.clone())
    }

    /// Moves `entry`, the found connection this scan added as `id`, into
    /// `into`: its places go along, no password does.
    fn absorb(&mut self, id: Uuid, mut entry: Candidate, into: ConnectionProfile, cx: &mut Context<Self>) {
        entry.profile.password.clear();
        ProfileStore::global(cx).update(cx, |s, cx| s.moved_into(id, into.id, cx));
        self.undecided.remove(&id);
        self.arrived.remove(&id);
        self.touched.remove(&id);
        self.fresh.remove(&id);
        self.sign_ins.remove(&id);
        self.queue.retain(|q| *q != id);
        self.later.retain(|q| *q != id);
        self.take(entry, Some(into), false, cx);
    }

    /// [`Self::import`], once it is known which saved connection, if any,
    /// `candidate` is.
    fn take(&mut self, candidate: Candidate, existing: Option<ConnectionProfile>, first: bool, cx: &mut Context<Self>) {
        let store = ProfileStore::global(cx);
        let id = match existing {
            // The user's own: "Already saved · also in SQL Developer".
            Some(mut p) if p.origin.is_none() => {
                if first {
                    self.progress.already_saved += 1;
                }
                self.touched.insert(p.id);
                if add_also_in(&mut p, &candidate) {
                    store.update(cx, |s, cx| s.save(p, cx));
                }
                return;
            }
            Some(mut p) => {
                self.touched.insert(p.id);
                let origin = p.origin.as_mut().expect("a found profile");
                let before = origin.sources.len();
                for s in candidate.sources {
                    if !origin.sources.iter().any(|o| o.place == s.place && o.label == s.label) {
                        origin.sources.push(s);
                    }
                }
                let more = origin.sources.len() != before
                    || origin.scripts != candidate.scripts
                    || origin.history != candidate.history;
                origin.scripts = origin.scripts.max(candidate.scripts);
                origin.history = origin.history.max(candidate.history);
                // A password where the profile had none, only for one never
                // used or had in hand (what the person chose there is
                // theirs), and only where the way is exactly the same: joined
                // otherwise, it could go to another server.
                let password = p.password.is_empty()
                    && !candidate.profile.password.is_empty()
                    && !self.hands.contains(&p.id)
                    && p.last_used.is_none()
                    && found::same_target(&p, &candidate.profile);
                if password {
                    p.password = candidate.profile.password.clone();
                    // Saved, where "no place had one" had it asked each time.
                    p.password_source = jnana_db::PasswordSource::Keychain;
                }
                let id = p.id;
                if more || password {
                    // The scan's own change, not the person's: one still as
                    // added stays so.
                    let ours = store.read(cx).profile(id).is_some_and(|was| self.undecided.get(&id) == Some(&fingerprint(was)));
                    store.update(cx, |s, cx| s.save(p, cx));
                    if ours && let Some(now) = store.read(cx).profile(id) {
                        self.undecided.insert(id, fingerprint(now));
                    }
                }
                if !password && self.sign_ins.contains_key(&id) && !self.fresh.contains(&id) {
                    return;
                }
                id
            }
            None => {
                let mut p = candidate.profile;
                p.origin = Some(jnana_db::found::Origin {
                    key: candidate.key,
                    sources: candidate.sources,
                    imported_at: SystemTime::now(),
                    last_sign_in: None,
                    scripts: candidate.scripts,
                    history: candidate.history,
                });
                let id = p.id;
                self.arrived.insert(id);
                self.touched.insert(id);
                store.update(cx, |s, cx| s.save(p, cx));
                // Kept as added: a way through jumps may still take it in.
                // Written with the batch, after the profile itself.
                if let Some(now) = store.read(cx).profile(id).filter(|p| found::way_rank(p) < 2) {
                    self.undecided.insert(id, fingerprint(now));
                    self.brought_unsaved = true;
                }
                id
            }
        };
        self.try_by_itself(id, cx);
    }

    /// Phase 15e: a scan or import ends with the automatic merge pass (15b).
    pub(super) fn merge_pass(cx: &mut App) {
        if let Some(store) = ProfileStore::try_global(cx) {
            store.update(cx, |s, cx| s.run_pass(cx));
        }
    }
}

/// Phase 15e: `candidate`'s places, scripts and history counted on the
/// user's own profile `p` (its `also_in`). Whether anything changed.
fn add_also_in(p: &mut ConnectionProfile, candidate: &Candidate) -> bool {
    let also = p.also_in.get_or_insert_with(Default::default);
    let before = (also.sources.len(), also.scripts, also.history);
    for s in &candidate.sources {
        if !also.sources.iter().any(|o| o.place == s.place && o.label == s.label) {
            also.sources.push(s.clone());
        }
    }
    also.scripts = also.scripts.max(candidate.scripts);
    also.history = also.history.max(candidate.history);
    before != (also.sources.len(), also.scripts, also.history)
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use jnana_db::found::{ScanEvent, SourceRef};

    use super::super::install;
    use super::super::state::STATE_FILE;
    use super::super::tests::{candidate, scan, through};
    use super::*;

    /// The first scan after an update adds nothing to connections saved when
    /// the key held no way; another bastion's private address is added.
    #[gpui_kit::test]
    fn a_scan_after_the_way_counted_adds_nothing_twice(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, None));
        let one = |database: &str, jumps: &[&str], tunnel: Option<&str>, user: &str| {
            let mut c = candidate("10.0.0.5");
            c.profile.database = database.into();
            c.profile.ssh = tunnel.map(|host| {
                let mut ssh = jnana_db::SshTunnel::new(host, user);
                ssh.jumps = jumps
                    .iter()
                    .map(|j| jnana_db::SshHop {
                        host: (*j).into(),
                        port: 22,
                        port_given: None,
                        user: user.into(),
                        auth: jnana_db::SshAuth::Agent,
                        secret: String::new(),
                    })
                    .collect();
                ssh
            });
            c.key = found::key(&c.profile);
            c
        };
        let saved = [
            one("direct", &[], None, ""),
            one("one-hop", &[], Some("gate.example.net"), "ops"),
            one("two-hops", &["jump.example.net"], Some("gate.example.net"), "ops"),
            one("alias", &[], Some("gate.example.net"), "ops"),
            one("user", &[], Some("gate.example.net"), "ann"),
            one("no-way", &[], Some("gate.example.net"), "ops"),
        ];
        cx.update(|cx| {
            for c in &saved {
                store.update(cx, |s, cx| s.save(c.profile.clone(), cx));
            }
        });
        let count = |cx: &mut TestAppContext| cx.update(|cx| store.read(cx).profiles().len());
        let found = [
            one("direct", &[], None, ""),
            one("one-hop", &[], Some("gate.example.net"), "ops"),
            one("two-hops", &["jump.example.net"], Some("gate.example.net"), "ops"),
            // An alias brings the config's jump; a full name doesn't.
            one("alias", &["jump.example.net"], Some("gate.example.net"), "ops"),
            one("user", &[], Some("gate.example.net"), "ubuntu"),
            // A place that names no way at all.
            one("no-way", &[], None, ""),
        ];
        cx.update(|cx| {
            discovery.update(cx, |d, cx| {
                for c in found {
                    d.apply(ScanEvent::Found(c), cx);
                }
                d.apply(ScanEvent::Finished, cx);
            })
        });
        assert_eq!(count(cx), saved.len());
        let elsewhere = one("one-hop", &[], Some("other-gate.example.net"), "ops");
        cx.update(|cx| discovery.update(cx, |d, cx| d.apply(ScanEvent::Found(elsewhere), cx)));
        assert_eq!(count(cx), saved.len() + 1, "two bastions stay two, without waiting");
        // Saved without SSH and found through a tunnel: another server, unless
        // that place had been joined to it before.
        let plain = one("plain", &[], None, "");
        let mut listed = one("listed", &[], None, "");
        listed.profile.also_in = Some(jnana_db::found::AlsoIn { sources: listed.sources.clone(), ..Default::default() });
        cx.update(|cx| {
            for c in [&plain, &listed] {
                store.update(cx, |s, cx| s.save(c.profile.clone(), cx));
            }
        });
        let before = count(cx);
        for (database, more) in [("plain", 1), ("listed", 1)] {
            let tunnelled = one(database, &[], Some("gate.example.net"), "ops");
            cx.update(|cx| {
                discovery.update(cx, |d, cx| {
                    d.apply(ScanEvent::Found(tunnelled), cx);
                    d.apply(ScanEvent::Finished, cx);
                })
            });
            assert_eq!(count(cx), before + more, "{database}");
        }
    }

    /// A connection saved with no jump takes in one found through a jump only
    /// while that is the one way a scan finds: with two, both are added, in one
    /// scan or a later one, in either order.
    #[gpui_kit::test]
    fn a_second_jump_makes_both_their_own(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, None));
        let found = |database: &str, jump: Option<&str>| {
            let mut c = candidate("10.0.0.5");
            c.profile.database = database.into();
            c.profile.password = jump.unwrap_or_default().into();
            let mut ssh = jnana_db::SshTunnel::new("gate.internal.example", "ops");
            ssh.jumps.extend(jump.map(|host| jnana_db::SshHop {
                host: host.into(),
                port: 22,
                port_given: None,
                user: "ops".into(),
                auth: jnana_db::SshAuth::Agent,
                secret: String::new(),
            }));
            c.profile.ssh = Some(ssh);
            c.key = found::key(&c.profile);
            c
        };
        let (a, b) = ("jump-a.example.net", "jump-b.example.net");
        let scan = |cx: &mut TestAppContext, database: &str, jumps: &[&str]| {
            let all: Vec<Candidate> = jumps.iter().map(|j| found(database, Some(j))).collect();
            cx.update(|cx| {
                discovery.update(cx, |d, cx| {
                    for c in all {
                        d.apply(ScanEvent::Found(c), cx);
                    }
                    d.apply(ScanEvent::Finished, cx);
                })
            });
        };
        let passwords = |cx: &mut TestAppContext, database: &str| {
            cx.update(|cx| {
                let of = store.read(cx).profiles().iter().filter(|p| p.database == database);
                let mut all = of.map(|p| p.password.clone()).collect::<Vec<_>>();
                all.sort();
                all
            })
        };
        for (database, scans) in [
            ("one-ab", vec![vec![a, b]]),
            ("one-ba", vec![vec![b, a]]),
            ("two-ab", vec![vec![a], vec![a, b]]),
            ("two-ba", vec![vec![b], vec![a, b]]),
        ] {
            cx.update(|cx| store.update(cx, |s, cx| s.save(found(database, None).profile, cx)));
            for (at, jumps) in scans.iter().enumerate() {
                scan(cx, database, jumps);
                if at + 1 < scans.len() {
                    assert_eq!(passwords(cx, database), [""], "{database}: joined, given no password");
                }
            }
            assert_eq!(passwords(cx, database), ["", a, b], "{database}: both added, the saved one as it was");
        }
    }

    /// A saved connection's own jump is a way too: with the full name and one
    /// jump saved, another jump found is a second way, and is added.
    #[gpui_kit::test]
    fn a_saved_jump_counts_as_a_way(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, None));
        for jump in ["", "jump-a.example.net"] {
            let p = through(Some(jump), "", "pgpass").profile;
            cx.update(|cx| store.update(cx, |s, cx| s.save(p, cx)));
        }
        scan(cx, &discovery, vec![through(Some("jump-b.example.net"), "of b", "pgpass")]);
        cx.update(|cx| assert_eq!(store.read(cx).profiles().len(), 3));
    }

    /// A first scan with nothing saved: a line without SSH and the same
    /// database through a tunnel are one entry, the tunnelled one, in either
    /// order and without the line's password; one the person opened stays.
    #[gpui_kit::test]
    fn a_line_and_a_tunnel_are_one_in_either_order(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, None));
        let kept = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                let all = store.read(cx).profiles().to_vec();
                let of = |p: &ConnectionProfile| {
                    let places = &p.origin.as_ref().expect("found").sources;
                    let mut places: Vec<&str> = places.iter().map(|s| s.place).collect();
                    places.sort();
                    (p.ssh.is_some(), p.password.clone(), places.join(","))
                };
                let mut all: Vec<_> = all.iter().map(of).collect();
                all.sort();
                all
            })
        };
        let line = || through(None, "of the line", "pgpass");
        let tunnel = || through(Some("jump-a.example.net"), "", "dbeaver");
        // What is brought along for a found connection goes by `Imported`: it
        // says only what is there when the scan has ended.
        let announced: std::rc::Rc<std::cell::RefCell<Vec<Uuid>>> = Default::default();
        let heard = announced.clone();
        cx.update(|cx| {
            cx.subscribe(&discovery, move |_, event: &DiscoveryEvent, _| {
                if let DiscoveryEvent::Imported(id) = event {
                    heard.borrow_mut().push(*id);
                }
            })
            .detach();
        });
        for order in [vec![line(), tunnel()], vec![tunnel(), line()]] {
            for c in &order {
                cx.update(|cx| discovery.update(cx, |d, cx| d.apply(ScanEvent::Found(c.clone()), cx)));
            }
            assert!(announced.borrow().is_empty(), "nothing before the end");
            let shown: Vec<Uuid> = cx.update(|cx| store.read(cx).profiles().iter().map(|p| p.id).collect());
            cx.update(|cx| discovery.update(cx, |d, cx| d.apply(ScanEvent::Finished, cx)));
            assert_eq!(kept(cx), [(true, String::new(), "dbeaver,pgpass".to_string())]);
            let there: Vec<Uuid> = cx.update(|cx| store.read(cx).profiles().iter().map(|p| p.id).collect());
            // An id read before the end still leads to what stays.
            cx.update(|cx| assert!(shown.iter().all(|id| store.read(cx).resolve(*id) == there[0])));
            assert_eq!(announced.take(), there, "the one taken away is never announced");
            cx.update(|cx| assert_eq!(discovery.read(cx).progress().found, 1));
            cx.update(|cx| {
                let ids: Vec<Uuid> = store.read(cx).profiles().iter().map(|p| p.id).collect();
                ids.into_iter().for_each(|id| store.update(cx, |s, cx| s.take_back(id, cx)));
            });
        }
        // Opened while the scan ran: it is the person's, and stays.
        cx.update(|cx| discovery.update(cx, |d, cx| d.apply(ScanEvent::Found(line()), cx)));
        cx.update(|cx| {
            let id = store.read(cx).profiles()[0].id;
            store.update(cx, |s, cx| s.touch(id, cx));
        });
        scan(cx, &discovery, vec![tunnel()]);
        assert_eq!(
            kept(cx),
            [(false, "of the line".to_string(), "pgpass".to_string()), (true, String::new(), "dbeaver".to_string())]
        );
    }

    /// The ordinary set, a saved full name, the alias with its jump from
    /// ~/.ssh/config and a .pgpass line, is one connection. Two jumps are
    /// added, and the line without SSH stays where it was, or is added once.
    #[gpui_kit::test]
    fn a_pgpass_line_says_nothing_of_the_way(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, None));
        // `None`: the .pgpass line, with no SSH. `Some("")`: the full name.
        let found = |database: &str, jump: Option<&str>| {
            let mut c = candidate("10.0.0.5");
            c.profile.database = database.into();
            if let Some(jump) = jump {
                let mut ssh = jnana_db::SshTunnel::new("gate.internal.example", "ops");
                ssh.jumps.extend((!jump.is_empty()).then(|| jnana_db::SshHop {
                    host: jump.into(),
                    port: 22,
                    port_given: None,
                    user: "ops".into(),
                    auth: jnana_db::SshAuth::Agent,
                    secret: String::new(),
                }));
                c.profile.ssh = Some(ssh);
                c.sources = vec![SourceRef { place: "dbeaver", label: "DBeaver".into(), detail: None, has_password: false }];
            }
            c.key = found::key(&c.profile);
            c
        };
        let (a, b, line) = (Some("jump-a.example.net"), Some("jump-b.example.net"), None);
        let save = |cx: &mut TestAppContext, database: &str| {
            cx.update(|cx| store.update(cx, |s, cx| s.save(found(database, Some("")).profile, cx)));
        };
        let scan = |cx: &mut TestAppContext, database: &str, all: &[Option<&str>]| {
            let all: Vec<Candidate> = all.iter().map(|jump| found(database, *jump)).collect();
            cx.update(|cx| {
                discovery.update(cx, |d, cx| {
                    for c in all {
                        d.apply(ScanEvent::Found(c), cx);
                    }
                    d.apply(ScanEvent::Finished, cx);
                })
            });
        };
        let count = |cx: &mut TestAppContext, database: &str| {
            cx.update(|cx| store.read(cx).profiles().iter().filter(|p| p.database == database).count())
        };
        for (database, order) in [("first", [a, line]), ("second", [line, a])] {
            save(cx, database);
            scan(cx, database, &order);
            assert_eq!(count(cx, database), 1, "{database}: one entry");
        }
        // The line was joined: two jumps later, it stays there.
        scan(cx, "first", &[line, a, b]);
        assert_eq!(count(cx, "first"), 3);
        // Never joined, with two ways at once: added once, and once only.
        save(cx, "both");
        scan(cx, "both", &[a, line, b]);
        assert_eq!(count(cx, "both"), 4);
        scan(cx, "both", &[a, line, b]);
        assert_eq!(count(cx, "both"), 4);
    }

    /// Two servers behind two jumps, found in one first scan, stay two, each
    /// with its own password; a password found by another way is not given.
    #[gpui_kit::test]
    fn two_jumps_are_two_servers_and_keep_their_passwords(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, None));
        let found = |database: &str, jump: Option<&str>, password: &str| {
            let mut c = candidate("10.0.0.5");
            c.profile.database = database.into();
            c.profile.password = password.into();
            let mut ssh = jnana_db::SshTunnel::new("gate.internal.example", "ops");
            ssh.jumps.extend(jump.map(|host| jnana_db::SshHop {
                host: host.into(),
                port: 22,
                port_given: None,
                user: "ops".into(),
                auth: jnana_db::SshAuth::Agent,
                secret: String::new(),
            }));
            c.profile.ssh = Some(ssh);
            c.key = found::key(&c.profile);
            c
        };
        let apply = |cx: &mut TestAppContext, c: Candidate| {
            cx.update(|cx| discovery.update(cx, |d, cx| d.apply(ScanEvent::Found(c), cx)));
        };
        apply(cx, found("shop", Some("jump-a.example.net"), "of a"));
        apply(cx, found("shop", Some("jump-b.example.net"), "of b"));
        let passwords = |cx: &mut TestAppContext, database: &str| {
            cx.update(|cx| {
                let of = store.read(cx).profiles().iter().filter(|p| p.database == database);
                of.map(|p| p.password.clone()).collect::<Vec<_>>()
            })
        };
        assert_eq!(passwords(cx, "shop"), ["of a", "of b"]);
        apply(cx, found("join", None, ""));
        // Its scan ends: what a later one finds joins it as a saved one.
        cx.update(|cx| discovery.update(cx, |d, cx| d.apply(ScanEvent::Finished, cx)));
        apply(cx, found("join", Some("jump-a.example.net"), "of the jumped one"));
        cx.update(|cx| discovery.update(cx, |d, cx| d.apply(ScanEvent::Finished, cx)));
        assert_eq!(passwords(cx, "join"), [""], "joined, and given no password");
    }

    /// Phase 15e: a found copy of the user's own connection adds its place
    /// to `also_in`, counts as already saved, and adds no row; an edited
    /// host (a found key from before) still matches by `same_target`.
    #[gpui_kit::test]
    fn a_found_copy_of_the_users_own_lands_in_also_in(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, None));
        let mut own = candidate("127.0.0.1").profile;
        own.name = "mine".into();
        let own_id = own.id;
        cx.update(|cx| store.update(cx, |s, cx| s.save(own, cx)));
        cx.update(|cx| {
            discovery.update(cx, |d, cx| {
                d.hold_sign_ins(true);
                d.begin_simulated(cx);
                let mut c = candidate("localhost");
                c.scripts = 3;
                d.apply(ScanEvent::Found(c), cx);
            })
        });
        cx.update(|cx| {
            let s = store.read(cx);
            assert_eq!(s.profiles().len(), 1, "no row for the copy");
            let also = s.profile(own_id).and_then(|p| p.also_in.clone()).expect("also_in");
            assert_eq!(also.sources.len(), 1);
            assert_eq!(also.scripts, 3);
            let p = discovery.read(cx).progress();
            assert_eq!((p.found, p.already_saved), (1, 1));
        });
    }

    #[gpui_kit::test]
    fn found_connections_are_saved_merged_and_never_over_the_users_own(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, None));
        // The user's own connection to the same database.
        let mut own = candidate("db.internal").profile;
        own.name = "mine".into();
        let own_id = own.id;
        cx.update(|cx| store.update(cx, |s, cx| s.save(own, cx)));
        cx.update(|cx| {
            discovery.update(cx, |d, cx| {
                d.hold_sign_ins(true);
                d.begin_simulated(cx);
                d.apply(ScanEvent::Found(candidate("db.internal")), cx);
                d.apply(ScanEvent::Found(candidate("localhost")), cx);
                let mut again = candidate("127.0.0.1");
                again.sources[0] = SourceRef { place: "docker", label: "Docker".into(), detail: None, has_password: false };
                d.apply(ScanEvent::Found(again), cx);
            })
        });
        cx.update(|cx| {
            let s = store.read(cx);
            assert_eq!(s.profiles().len(), 2, "the user's own plus one found; the same key merges");
            assert_eq!(s.profile(own_id).map(|p| p.name.as_str()), Some("mine"));
            assert!(s.profile(own_id).is_some_and(|p| p.origin.is_none()), "never turned into a found one");
            let found = s.profiles().iter().find(|p| p.origin.is_some()).expect("the found one");
            assert_eq!(found.origin.as_ref().map(|o| o.sources.len()), Some(2), "both places kept");
            let d = discovery.read(cx);
            assert!(d.is_fresh(found.id));
            assert_eq!(d.progress().found, 2);
        });
        cx.update(|cx| discovery.update(cx, |d, cx| d.apply(ScanEvent::Finished, cx)));
        cx.update(|cx| assert!(!discovery.read(cx).progress().running));
    }

    /// What a stopped scan, or one cut short by quitting, added and never
    /// decided about is decided at the end of the next whole one.
    #[gpui_kit::test]
    fn a_cut_short_scan_leaves_no_double(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("jnana-discovery-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("a temp dir");
        std::fs::write(dir.join(STATE_FILE), "scanned_once\n").expect("seed the state");
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let line = || through(None, "", "pgpass");
        let tunnel = || through(Some("jump-a.example.net"), "", "dbeaver");
        for quit in [false, true] {
            let discovery = cx.update(|cx| install(cx, Some(dir.clone())));
            cx.update(|cx| {
                discovery.update(cx, |d, cx| {
                    d.begin_simulated(cx);
                    d.apply(ScanEvent::Found(line()), cx);
                    if quit {
                        d.flush(cx);
                    } else {
                        d.stop(cx);
                    }
                })
            });
            // Read again, as at the next launch.
            let discovery = cx.update(|cx| install(cx, Some(dir.clone())));
            scan(cx, &discovery, vec![line(), tunnel()]);
            cx.update(|cx| {
                let all = store.read(cx).profiles();
                assert_eq!(all.len(), 1, "quit: {quit}");
                assert!(all[0].ssh.is_some(), "the tunnelled one");
            });
            cx.update(|cx| {
                let id = store.read(cx).profiles()[0].id;
                store.update(cx, |s, cx| s.take_back(id, cx));
            });
        }
    }

    /// At exactly the same way a missing password is filled from any place,
    /// in one scan or a later one, never over what the person did.
    #[gpui_kit::test]
    fn a_missing_password_is_filled_from_a_later_place(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, None));
        let from = |database: &str, place: &'static str, password: &str| {
            let mut c = candidate("db.example.com");
            c.profile.database = database.into();
            c.profile.password = password.into();
            c.profile.password_source = if password.is_empty() { jnana_db::PasswordSource::AskEachTime } else { jnana_db::PasswordSource::Keychain };
            c.sources = vec![SourceRef { place, label: place.into(), detail: None, has_password: !password.is_empty() }];
            c.key = found::key(&c.profile);
            c
        };
        let of = |cx: &mut TestAppContext, database: &str| {
            cx.update(|cx| {
                let p = store.read(cx).profiles().iter().find(|p| p.database == database).cloned().expect("found");
                (p.password, p.password_source == jnana_db::PasswordSource::Keychain)
            })
        };
        scan(cx, &discovery, vec![from("same-scan", "pg", ""), from("same-scan", "dbeaver", "secret")]);
        assert_eq!(of(cx, "same-scan"), ("secret".to_string(), true));
        scan(cx, &discovery, vec![from("later", "pg", "")]);
        scan(cx, &discovery, vec![from("later", "dbeaver", "secret")]);
        assert_eq!(of(cx, "later"), ("secret".to_string(), true));
        // Had in hand (a password box, the form): what is there is theirs.
        scan(cx, &discovery, vec![from("theirs", "pg", "")]);
        cx.update(|cx| {
            let id = store.read(cx).profiles().iter().find(|p| p.database == "theirs").map(|p| p.id).expect("found");
            store.update(cx, |s, cx| s.take_up(id, cx));
        });
        scan(cx, &discovery, vec![from("theirs", "dbeaver", "secret")]);
        assert_eq!(of(cx, "theirs"), (String::new(), false));
        // Used since it was found: it stays as the person uses it.
        scan(cx, &discovery, vec![from("used", "pg", "")]);
        cx.update(|cx| {
            let id = store.read(cx).profiles().iter().find(|p| p.database == "used").map(|p| p.id).expect("found");
            store.update(cx, |s, cx| s.touch(id, cx));
        });
        scan(cx, &discovery, vec![from("used", "dbeaver", "secret")]);
        assert_eq!(of(cx, "used"), (String::new(), false));
    }

    /// A found connection whose host the user corrected, then deleted: the
    /// original stays deleted too.
    #[gpui_kit::test]
    fn a_corrected_connection_deleted_stays_deleted_as_found(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, None));
        scan(cx, &discovery, vec![through(None, "", "pgpass")]);
        cx.update(|cx| {
            let mut p = store.read(cx).profiles()[0].clone();
            p.host = "10.0.0.9".into();
            store.update(cx, |s, cx| s.save(p, cx));
        });
        cx.update(|cx| {
            let id = store.read(cx).profiles()[0].id;
            store.update(cx, |s, cx| s.delete(id, cx));
        });
        scan(cx, &discovery, vec![through(None, "", "pgpass")]);
        cx.update(|cx| assert!(store.read(cx).profiles().is_empty(), "the original stays deleted"));
    }

    /// Deleting one of two connections behind different jumps leaves the other
    /// to be found: its form names another jump.
    #[gpui_kit::test]
    fn the_other_jumps_server_is_still_offered(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, None));
        let a = || through(Some("jump-a.example.net"), "", "dbeaver");
        scan(cx, &discovery, vec![a()]);
        let id = cx.update(|cx| store.read(cx).profiles()[0].id);
        cx.update(|cx| discovery.update(cx, |d, cx| d.forget(id, cx)));
        scan(cx, &discovery, vec![a(), through(Some("jump-b.example.net"), "", "dbeaver")]);
        cx.update(|cx| {
            let jumps: Vec<String> = store.read(cx).profiles().iter().filter_map(|p| Some(p.ssh.as_ref()?.jumps.first()?.host.clone())).collect();
            assert_eq!(jumps, ["jump-b.example.net"]);
        });
    }
}
