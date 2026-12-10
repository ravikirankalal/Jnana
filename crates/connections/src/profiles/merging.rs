//! Phase 15b: the store's side of duplicate connections: twins, the plan,
//! merge and its Undo (until quit), Keep both, and the automatic pass at
//! launch, after a scan and after an import.

use std::rc::Rc;

use gpui_kit::{App, Context, Global};
use jnana_db::ConnectionProfile;
use jnana_ui::AppPrefs;
use uuid::Uuid;

use super::{ProfileEvent, ProfileStore};
use crate::merge::{self, EnvChoice, MergeChoice, MergePlan, MergeUndo, OpenState, PasswordPick};

/// What only the app knows about a connection, for the plan: agents'
/// open requests and holds (decision 10). The app installs it; without it
/// the plan sees none.
#[derive(Clone)]
pub struct OpenStateHook(pub Rc<dyn Fn(&App, &mut OpenState)>);
impl Global for OpenStateHook {}

/// What one automatic pass did, for the one toast ("Merged 2 second
/// copies") and the Start view notice.
#[derive(Debug, Clone, Default)]
pub struct PassOutcome {
    /// (kept, dropped) of every merge the pass made.
    pub merged: Vec<(Uuid, Uuid)>,
    /// Pairs that differ in safety and aren't kept both: the notice.
    pub ask: Vec<(Uuid, Uuid)>,
    /// Pairs that wait for the next launch.
    pub waiting: Vec<(Uuid, Uuid)>,
}

impl ProfileStore {
    /// The kept-both pairs and merged ids.
    pub fn links(&self) -> &jnana_db::store::ConnectionLinks {
        &self.links
    }

    /// `id`, or the connection it was merged into (following chains).
    pub fn resolve(&self, id: Uuid) -> Uuid {
        self.links.resolve(id)
    }

    /// The saved connections with the same target as `id` (15a
    /// `same_target`), not kept both with it; oldest first.
    pub fn twins_of(&self, id: Uuid) -> Vec<Uuid> {
        let Some(me) = self.profile(id) else { return Vec::new() };
        self.profiles.iter().filter(|p| p.id != id && jnana_db::found::same_target(me, p) && !self.links.is_kept_both(id, p.id)).map(|p| p.id).collect()
    }

    /// The kept-both partners of `id` that are still the same target.
    pub fn kept_both_with(&self, id: Uuid) -> Vec<Uuid> {
        let Some(me) = self.profile(id) else { return Vec::new() };
        self.profiles.iter().filter(|p| p.id != id && jnana_db::found::same_target(me, p) && self.links.is_kept_both(id, p.id)).map(|p| p.id).collect()
    }

    /// Whether `a` and `b` differ in safety (Production on one side,
    /// read only, Confirm commits, agent access, TLS): the twin marker,
    /// the notice and the sheet only then.
    pub fn safety_differs(&self, a: Uuid, b: Uuid, cx: &App) -> bool {
        let (Some(pa), Some(pb)) = (self.profile(a), self.profile(b)) else { return false };
        !merge::differences(pa, pb, &self.open_state(cx)).is_empty()
    }

    /// What is open now, for the plan: connected profiles, open
    /// transactions, each profile's agent access, and the app's part.
    pub fn open_state(&self, cx: &App) -> OpenState {
        let mut open = OpenState::default();
        let registry = crate::ConnectionRegistry::try_global(cx).map(|r| r.read(cx));
        let prefs = cx.try_global::<AppPrefs>().map(AppPrefs::prefs);
        for p in &self.profiles {
            if let Some(r) = &registry {
                if matches!(r.status(p.id), crate::ConnStatus::Connected | crate::ConnStatus::Connecting) {
                    open.connected.push(p.id);
                }
                if r.any_txn(p.id) {
                    open.in_transaction.push(p.id);
                }
            }
            if let Some(prefs) = prefs {
                open.access.insert(p.id, prefs.agents.access_to(p));
            }
        }
        if let Some(hook) = cx.try_global::<OpenStateHook>() {
            (hook.0)(cx, &mut open);
        }
        open
    }

    /// The plan for `a` and `b` (decision 2): Auto, Ask or Wait.
    pub fn plan_merge(&self, a: Uuid, b: Uuid, open: &OpenState) -> Option<MergePlan> {
        let (pa, pb) = (self.profile(a)?, self.profile(b)?);
        let order: Vec<Uuid> = self.profiles.iter().map(|p| p.id).collect();
        Some(merge::plan(pa, pb, &order, open))
    }

    /// Merges the pair of `plan` as `choice` says: one profile under the
    /// older id, what the dropped id owned moved to it (history, agent
    /// permissions; the app moves tabs, terminals, scripts and pins on
    /// `Merged`), the alias recorded, and an Undo kept until quit.
    /// None for a `Wait` plan or an unknown profile.
    pub fn merge(&mut self, plan: &MergePlan, choice: MergeChoice, automatic: bool, cx: &mut Context<Self>) -> Option<MergeUndo> {
        let (keep, drop) = plan.pair()?;
        let kept_before = self.profile(keep)?.clone();
        let dropped = self.profile(drop)?.clone();
        let dropped_index = self.profiles.iter().position(|p| p.id == drop)?;
        let open = self.open_state(cx);
        let (safety, password) = merge::safety_of(&choice, &kept_before, &dropped, &open);
        let kept_after = merge::merged_profile(&kept_before, &dropped, &safety, password);
        // History follows (one transaction on the writer thread).
        let history = crate::StatementLog::try_global(cx)
            .and_then(|l| l.read(cx).history())
            .and_then(|h| h.move_connection(drop, keep, kept_before.engine).map_err(|e| eprintln!("merge: history didn't move: {e}")).ok());
        // Agent permissions: the kept id's stay; the dropped one's are used
        // only when the user chose its access in the sheet.
        let use_dropped = matches!(&choice, MergeChoice::Each { safety, .. } if open.access.get(&drop) == Some(&safety.access) && open.access.get(&keep) != Some(&safety.access));
        let mut agents = None;
        if cx.has_global::<AppPrefs>() {
            AppPrefs::update(cx, |p| agents = Some(p.agents.merge_connection(&kept_after, drop, use_dropped)));
        }
        let was_kept_both = self.links.is_kept_both(keep, drop);
        self.links.forget_kept_both(keep, drop);
        self.links.add_merged(drop, keep);
        self.save_links();
        // The profiles: the kept one changed in place, the dropped one gone
        // (its keychain item with it; Undo writes it back).
        if let Some(slot) = self.profiles.iter_mut().find(|p| p.id == keep) {
            *slot = kept_after.clone();
        }
        self.profiles.retain(|p| p.id != drop);
        // Its secrets go with it; Undo saves them again from `dropped`.
        self.forget_secrets.push(drop);
        self.sync_groups();
        self.persist(cx);
        let undo = MergeUndo { kept_before, kept_after, dropped, dropped_index, was_kept_both, history, agents, automatic };
        self.undos.push(undo.clone());
        // Merged first: the app moves the dropped id's tabs before Changed
        // would close them as a deleted connection's.
        cx.emit(ProfileEvent::Merged { kept: keep, dropped: drop });
        cx.emit(ProfileEvent::Changed);
        cx.notify();
        Some(undo)
    }

    /// The Undo kept for the newest merge into `kept` this run.
    pub fn undo_for(&self, kept: Uuid) -> Option<&MergeUndo> {
        self.undos.iter().rev().find(|u| u.kept() == kept)
    }

    /// Undoes the newest merge into `kept`. False, with nothing changed,
    /// when there is none or the kept profile changed since (edited or
    /// deleted).
    pub fn undo_merge_of(&mut self, kept: Uuid, cx: &mut Context<Self>) -> bool {
        let Some(at) = self.undos.iter().rposition(|u| u.kept() == kept) else { return false };
        if self.profile(kept) != Some(&self.undos[at].kept_after) {
            return false;
        }
        let undo = self.undos.remove(at);
        self.undo_merge(undo, cx);
        true
    }

    /// Splits a merge back: both profiles as they were (the dropped one
    /// with its password, in its place), the history rows that moved, the
    /// agent permissions, the alias and the kept-both pair.
    pub fn undo_merge(&mut self, undo: MergeUndo, cx: &mut Context<Self>) {
        let (keep, drop) = (undo.kept(), undo.dropped_id());
        if let Some(slot) = self.profiles.iter_mut().find(|p| p.id == keep) {
            *slot = undo.kept_before.clone();
        }
        let at = undo.dropped_index.min(self.profiles.len());
        self.profiles.insert(at, undo.dropped.clone());
        if let Some(moved) = &undo.history
            && let Some(h) = crate::StatementLog::try_global(cx).and_then(|l| l.read(cx).history())
            && let Err(e) = h.undo_move(moved)
        {
            eprintln!("undo merge: history didn't move back: {e}");
        }
        if let Some(moved) = &undo.agents
            && cx.has_global::<AppPrefs>()
        {
            AppPrefs::update(cx, |p| p.agents.undo_merge_connection(moved));
        }
        self.links.remove_merged(drop);
        if undo.was_kept_both {
            self.links.keep_both(keep, drop);
        }
        self.save_links();
        self.undos.retain(|u| !(u.kept() == keep && u.dropped_id() == drop));
        self.sync_groups();
        self.persist(cx);
        cx.emit(ProfileEvent::Changed);
        cx.emit(ProfileEvent::MergeUndone { kept: keep, dropped: drop });
        cx.notify();
    }

    /// Keep both as variants (decision 5): the environment made to agree
    /// (Confirm commits on for one that becomes Production), the pair
    /// remembered so it is never merged or asked about again.
    pub fn keep_both(&mut self, a: Uuid, b: Uuid, env: EnvChoice, cx: &mut Context<Self>) {
        let (Some(pa), Some(pb)) = (self.profile(a).cloned(), self.profile(b).cloned()) else { return };
        let (na, nb) = merge::keep_both_profiles(&pa, &pb, env);
        for p in [na, nb] {
            if let Some(slot) = self.profiles.iter_mut().find(|s| s.id == p.id) {
                *slot = p;
            }
        }
        self.links.keep_both(a, b);
        self.save_links();
        self.persist(cx);
        cx.emit(ProfileEvent::Changed);
        cx.notify();
    }

    /// Records `a` and `b` as kept both without changing them (Save
    /// anyway and Duplicate…, decision 16).
    pub fn mark_kept_both(&mut self, a: Uuid, b: Uuid, cx: &mut Context<Self>) {
        if self.links.keep_both(a, b) {
            self.save_links();
            cx.emit(ProfileEvent::Changed);
            cx.notify();
        }
    }

    /// "Merge with…" on a kept-both pair: forgets the pair (the sheet
    /// then decides).
    pub fn forget_kept_both(&mut self, a: Uuid, b: Uuid, cx: &mut Context<Self>) {
        if self.links.forget_kept_both(a, b) {
            self.save_links();
            cx.emit(ProfileEvent::Changed);
            cx.notify();
        }
    }

    /// Every pair of the same target that isn't kept both, once each
    /// (oldest first in each pair).
    pub fn twin_pairs(&self) -> Vec<(Uuid, Uuid)> {
        let mut out = Vec::new();
        for (i, a) in self.profiles.iter().enumerate() {
            for b in &self.profiles[i + 1..] {
                if jnana_db::found::same_target(a, b) && !self.links.is_kept_both(a.id, b.id) {
                    out.push((a.id, b.id));
                }
            }
        }
        out
    }

    /// The automatic pass (launch, after a scan, after an import): every
    /// `Auto` pair merges, the newest copy into the older; `Ask` pairs are
    /// listed for the notice, `Wait` ones for the next launch. One
    /// `Merged` event per merge; the caller shows one toast for them all.
    pub fn merge_pass(&mut self, cx: &mut Context<Self>) -> PassOutcome {
        let mut outcome = PassOutcome::default();
        if self.loading.is_some() {
            return outcome;
        }
        // A merge changes the list: pairs again after each one, until none
        // merges (three copies: two merges into the oldest).
        loop {
            let open = self.open_state(cx);
            let mut merged_one = false;
            for (a, b) in self.twin_pairs() {
                match self.plan_merge(a, b, &open) {
                    Some(plan @ MergePlan::Auto { .. }) => {
                        let password = match &plan {
                            MergePlan::Auto { password, .. } => *password,
                            _ => PasswordPick::Kept,
                        };
                        if let Some(u) = self.merge(&plan, MergeChoice::Stricter { password }, true, cx) {
                            outcome.merged.push((u.kept(), u.dropped_id()));
                            merged_one = true;
                            break;
                        }
                    }
                    Some(MergePlan::Ask { keep, drop, .. }) => {
                        if !outcome.ask.contains(&(keep, drop)) {
                            outcome.ask.push((keep, drop));
                        }
                    }
                    Some(MergePlan::Wait { .. }) => {
                        if !outcome.waiting.contains(&(a, b)) {
                            outcome.waiting.push((a, b));
                        }
                    }
                    None => {}
                }
            }
            if !merged_one {
                break;
            }
            outcome.ask.clear();
            outcome.waiting.clear();
        }
        outcome
    }

    /// Runs the automatic pass and announces it (`PassDone`): at launch,
    /// after a scan, after a DBeaver import.
    pub fn run_pass(&mut self, cx: &mut Context<Self>) {
        let outcome = self.merge_pass(cx);
        self.asking = outcome.ask.clone();
        self.pass = Some(outcome);
        cx.emit(ProfileEvent::PassDone);
        cx.notify();
    }

    /// What the last pass did, once (the app's toast).
    pub fn take_pass(&mut self) -> Option<PassOutcome> {
        self.pass.take()
    }

    /// The pairs that differ in safety and aren't kept both, as the last
    /// pass found them, still twins now (the Start view notice).
    pub fn asking_pairs(&self) -> Vec<(Uuid, Uuid)> {
        self.asking.iter().copied().filter(|(a, b)| self.twins_of(*a).contains(b)).collect()
    }

    /// The saved profile `p` matches (same target), other than `except`:
    /// the dialog's "Already saved as {name}" (15d).
    pub fn saved_match(&self, p: &ConnectionProfile, except: Option<Uuid>) -> Option<&ConnectionProfile> {
        self.profiles.iter().find(|s| Some(s.id) != except && s.id != p.id && jnana_db::found::same_target(s, p))
    }

    fn save_links(&mut self) {
        let Some(store) = &self.store else { return };
        if let Err(e) = store.save_links(&self.links) {
            self.store_error = Some(format!("Couldn’t save connection links: {e}").into());
        }
    }

    /// For tests: sets the links as a file would have them.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_links_for_test(&mut self, links: jnana_db::store::ConnectionLinks) {
        self.links = links;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::TestAppContext;
    use jnana_db::{Engine, Environment};

    fn profile(name: &str, host: &str) -> ConnectionProfile {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.name = name.into();
        p.host = host.into();
        p.port = 5432;
        p.database = "shop".into();
        p.user = "postgres".into();
        p.password = "jnana".into();
        p
    }

    fn store(cx: &mut TestAppContext, ps: Vec<ConnectionProfile>) -> gpui_kit::Entity<ProfileStore> {
        cx.update(|cx| {
            let s = super::super::install(cx, None);
            s.update(cx, |s, cx| {
                for p in ps {
                    s.insert_for_test(p, cx);
                }
            });
            s
        })
    }

    #[gpui_kit::test]
    fn a_pass_merges_three_copies_into_the_oldest_with_one_event_each(cx: &mut TestAppContext) {
        let a = profile("Shop", "localhost");
        let b = profile("", "127.0.0.1");
        let c = profile("Shop copy", "::1");
        let s = store(cx, vec![a.clone(), b.clone(), c.clone()]);
        let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = events.clone();
        cx.update(|cx| {
            cx.subscribe(&s, move |_, e: &ProfileEvent, _| {
                if let ProfileEvent::Merged { kept, dropped } = e {
                    seen.borrow_mut().push((*kept, *dropped));
                }
            })
            .detach()
        });
        let outcome = s.update(cx, |s, cx| s.merge_pass(cx));
        assert_eq!(outcome.merged.len(), 2);
        assert!(outcome.merged.iter().all(|(k, _)| *k == a.id), "both into the oldest: {:?}", outcome.merged);
        assert_eq!(events.borrow().len(), 2);
        assert_eq!(s.read_with(cx, |s, _| s.profiles().len()), 1);
        assert_eq!(s.read_with(cx, |s, _| s.resolve(c.id)), a.id);
    }

    #[gpui_kit::test]
    fn merge_then_undo_is_the_identity(cx: &mut TestAppContext) {
        let a = profile("Shop", "localhost");
        let mut b = profile("Shop 2", "127.0.0.1");
        b.password = "other".into();
        let s = store(cx, vec![a.clone(), b.clone()]);
        let before = s.read_with(cx, |s, _| (s.profiles().to_vec(), s.links().clone()));
        let outcome = s.update(cx, |s, cx| s.merge_pass(cx));
        assert_eq!(outcome.merged, vec![(a.id, b.id)]);
        assert!(s.update(cx, |s, cx| s.undo_merge_of(a.id, cx)));
        let after = s.read_with(cx, |s, _| (s.profiles().to_vec(), s.links().clone()));
        assert_eq!(before, after, "profiles (the dropped password included), aliases and pairs as they were");
        assert!(s.read_with(cx, |s, _| s.undo_for(a.id).is_none()));
    }

    #[gpui_kit::test]
    fn production_on_one_side_is_never_merged_silently(cx: &mut TestAppContext) {
        let a = profile("Ledger", "localhost");
        let mut b = profile("ledger-dev", "localhost");
        b.environment = Some(Environment::Production);
        let s = store(cx, vec![a.clone(), b.clone()]);
        let outcome = s.update(cx, |s, cx| s.merge_pass(cx));
        assert!(outcome.merged.is_empty());
        assert_eq!(outcome.ask, vec![(a.id, b.id)]);
        assert!(cx.update(|cx| s.read(cx).safety_differs(a.id, b.id, cx)));
    }

    #[gpui_kit::test]
    fn keep_both_stores_the_pair_and_confirms_commits_on_a_new_production(cx: &mut TestAppContext) {
        let a = profile("Ledger", "localhost");
        let b = profile("Ledger reporting", "localhost");
        let s = store(cx, vec![a.clone(), b.clone()]);
        s.update(cx, |s, cx| s.keep_both(a.id, b.id, EnvChoice::Both(Some(Environment::Production)), cx));
        s.read_with(cx, |s, _| {
            assert!(s.twins_of(a.id).is_empty(), "kept both: no twin");
            assert_eq!(s.kept_both_with(a.id), vec![b.id]);
            assert!(s.profiles().iter().all(|p| p.confirm_commits && p.environment == Some(Environment::Production)));
        });
        assert!(s.update(cx, |s, cx| s.merge_pass(cx)).merged.is_empty(), "never merged");
    }
}
