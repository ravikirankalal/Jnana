//! Sign-in tries and their results: the one try by itself per server and
//! user, the queue that runs them, and what a connect says of a sign-in.
//!
//! Not here: the sign-in itself and its gate (`jnana_db::found`), whether a
//! server answers (`super::reach`).

use std::collections::HashSet;
use std::time::SystemTime;

use gpui_kit::{App, Context};
use jnana_db::ConnectionProfile;
use jnana_db::found;
use uuid::Uuid;

use crate::profiles::ProfileStore;

use super::{Discovery, DiscoveryEvent, SignIn, ends_here, is_local, may_contact};

/// The server and user `p` signs in as, one spelling for this computer.
fn account_of(p: &ConnectionProfile) -> String {
    let (host, port) = p.reach_target().unwrap_or_else(|| (p.host.clone(), p.port));
    let host = if is_local(&host) { "localhost".to_string() } else { host.to_ascii_lowercase() };
    one_field(&format!("{:?}|{host}|{port}|{}", p.engine, p.user))
}

/// What of `p` makes it another connection to try once more. Never the
/// password itself, only whether there is one.
fn mark_of(p: &ConnectionProfile) -> String {
    one_field(&format!("{}|{}|{:?}|{}", p.host, p.database, p.tls_mode, !p.password.is_empty()))
}

/// Fit for one field of a line of the state file.
fn one_field(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { '?' } else { c }).collect()
}

/// How many sign-in tries run at once.
const SIGN_IN_AT_ONCE: usize = 4;

impl Discovery {
    /// The sign-in state of profile `id`: this run's result, else the
    /// profile's `last_sign_in`, else [`SignIn::Untried`].
    pub fn sign_in(&self, id: Uuid) -> SignIn {
        self.sign_ins.get(&id).cloned().unwrap_or(SignIn::Untried)
    }

    /// Its sign-in was tried since Jnana started; otherwise [`Self::sign_in`]
    /// is the one kept from last time ("Signed in last time").
    pub fn tried_this_run(&self, id: Uuid) -> bool {
        self.this_run.contains(&id)
    }

    /// Tries signing in to profile `id` again (Try again on a refused or
    /// unreachable one). Nothing while a try for it runs.
    pub fn try_again(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(p) = ProfileStore::global(cx).read(cx).profile(id).cloned() else { return };
        jnana_db::send_again(&p);
        self.asked.insert(id);
        self.later.retain(|q| *q != id);
        self.tried.insert(account_of(&p), (id, mark_of(&p)));
        self.save_state();
        self.try_sign_in(id, cx);
        cx.emit(DiscoveryEvent::Changed);
        cx.notify();
    }

    /// Tests: queue sign-in tries without running them (rows stay "Trying
    /// sign-in…" until [`Self::signed_in`] is called by hand).
    #[doc(hidden)]
    pub fn hold_sign_ins(&mut self, hold: bool) {
        self.hold = hold;
    }

    /// A sign-in Jnana starts on its own (a found connection, one a scan
    /// found a password for, one with none at launch). Every such try goes
    /// through here.
    pub(super) fn try_by_itself(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(p) = ProfileStore::global(cx).read(cx).profile(id).cloned() else { return };
        if self.progress.running && p.password.is_empty() && ends_here(&p) {
            if !self.later.contains(&id) {
                self.later.push(id);
            }
            self.fresh.insert(id);
            return;
        }
        if !self.claim_sign_in(&p) {
            return;
        }
        self.later.retain(|q| *q != id);
        self.fresh.insert(id);
        self.try_sign_in(id, cx);
    }

    /// Takes the one try by itself for `p`'s account, or says there is none
    /// to take: another computer, Production, Oracle with no password, or
    /// tried before and not changed since. Who takes it still asks
    /// `found::may_sign_in_now` and gives it back
    /// ([`Self::release_sign_in`]) when that says no.
    pub fn claim_sign_in(&mut self, p: &ConnectionProfile) -> bool {
        let production = p.environment == Some(jnana_db::Environment::Production);
        let oracle_blank = p.engine == jnana_db::Engine::Oracle && p.password.is_empty();
        if !ends_here(p) || production || oracle_blank {
            return false;
        }
        let account = account_of(p);
        if self.claimed.contains(&account) {
            return false;
        }
        match self.tried.get(&account) {
            Some((who, mark)) => {
                if *who != p.id || *mark == mark_of(p) {
                    return false;
                }
            }
            // Tried by a version that kept no record: once is enough, unless
            // a password has come since.
            None => {
                let before = p.origin.as_ref().and_then(|o| o.last_sign_in.as_ref()).map(|(kind, _)| *kind);
                if before.is_some_and(|kind| kind != found::SignInKind::NoPassword || p.password.is_empty()) {
                    self.tried.insert(account, (p.id, mark_of(p)));
                    self.save_state();
                    return false;
                }
            }
        }
        self.claimed.insert(account.clone());
        self.tried.insert(account, (p.id, mark_of(p)));
        self.save_state();
        true
    }

    /// Nothing was contacted for a claimed try: it can be taken again.
    pub fn release_sign_in(&mut self, p: &ConnectionProfile) {
        let account = account_of(p);
        self.claimed.remove(&account);
        self.tried.remove(&account);
        self.save_state();
    }

    /// Queues a sign-in try for `id` (at most [`SIGN_IN_AT_ONCE`] run).
    fn try_sign_in(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if self.trying.contains_key(&id) || self.queue.contains(&id) {
            return;
        }
        self.sign_ins.insert(id, SignIn::Trying);
        self.queue.push_back(id);
        self.pump(cx);
    }

    fn pump(&mut self, cx: &mut Context<Self>) {
        while !self.hold && may_contact(cx) && self.trying.len() < SIGN_IN_AT_ONCE {
            let Some(id) = self.queue.pop_front() else { return };
            let Some(profile) = ProfileStore::global(cx).read(cx).profile(id).cloned() else { continue };
            // Tried with no password at all, on a connection that asks each
            // time (found with none, QA #3).
            let tried_without = profile.password.is_empty() && profile.password_source == jnana_db::PasswordSource::AskEachTime;
            let asked = self.asked.remove(&id);
            let tried = profile.clone();
            let task = cx.spawn(async move |this, cx| {
                let result = jnana_ui::on_tokio(&(), async move {
                    // By itself: only where the port's owner is known.
                    if !asked && !found::may_sign_in_now(&profile).await {
                        return None;
                    }
                    Some(found::try_sign_in(&profile).await)
                })
                .await;
                let _ = this.update(cx, |this, cx| match result {
                    Some(result) => {
                        if tried_without && matches!(result, SignIn::Ok { .. }) {
                            no_password_needed(id, cx);
                        }
                        this.signed_in(id, result, cx)
                    }
                    None => this.left_untried(&tried, cx),
                });
            });
            self.trying.insert(id, task);
        }
    }

    /// A queued try by itself contacted nothing: the row is untried.
    fn left_untried(&mut self, p: &ConnectionProfile, cx: &mut Context<Self>) {
        self.trying.remove(&p.id);
        self.fresh.remove(&p.id);
        self.sign_ins.remove(&p.id);
        self.release_sign_in(p);
        self.pump(cx);
        cx.emit(DiscoveryEvent::Changed);
        cx.notify();
    }

    /// A sign-in try ended: keep it, store it on the profile, settle `id`.
    /// (A try that signed in with no password first stops the prompt:
    /// see [`no_password_needed`].)
    pub fn signed_in(&mut self, id: Uuid, result: SignIn, cx: &mut Context<Self>) {
        self.trying.remove(&id);
        self.fresh.remove(&id);
        self.this_run.insert(id);
        let store = ProfileStore::global(cx);
        if let Some(mut p) = store.read(cx).profile(id).cloned()
            && let Some(origin) = p.origin.as_mut()
        {
            origin.last_sign_in = Some((jnana_db::found::SignInKind::of(&result), SystemTime::now()));
            store.update(cx, |s, cx| s.save(p, cx));
        }
        self.sign_ins.insert(id, result);
        self.pump(cx);
        cx.emit(DiscoveryEvent::Changed);
        cx.notify();
    }

    /// Sign-in states for profiles not tried in this run, from their
    /// `last_sign_in`; drops profiles that are gone.
    pub(super) fn sync_last_sign_ins(&mut self, cx: &mut Context<Self>) {
        let profiles = ProfileStore::global(cx);
        let profiles = profiles.read(cx).profiles();
        let known: HashSet<Uuid> = profiles.iter().map(|p| p.id).collect();
        self.sign_ins.retain(|id, _| known.contains(id));
        self.fresh.retain(|id| known.contains(id));
        for p in profiles {
            if let Some((kind, _)) = p.origin.as_ref().and_then(|o| o.last_sign_in.as_ref())
                && !self.sign_ins.contains_key(&p.id)
            {
                self.sign_ins.insert(p.id, kind.to_sign_in(p));
            }
            // A password is there now (typed in the prompt or Edit, or loaded
            // from the keychain): "Needs a password" no longer holds, and
            // the rows offer Connect. The next sign-in says how it went.
            if !p.password.is_empty() && matches!(self.sign_ins.get(&p.id), Some(SignIn::NoPassword)) {
                self.sign_ins.insert(p.id, SignIn::Untried);
            }
        }
        // Live QA (12 Dec): a found connection that still asks each time,
        // with no password: a try without one, so a server that needs none
        // (local trust) stops the prompt. Through the gate: this computer's
        // only, and once.
        let retry: Vec<Uuid> = profiles
            .iter()
            .filter(|p| p.origin.is_some() && p.password.is_empty() && p.password_source == jnana_db::PasswordSource::AskEachTime)
            .filter(|p| !self.this_run.contains(&p.id))
            .map(|p| p.id)
            .collect();
        for id in retry {
            self.try_by_itself(id, cx);
        }
    }

    /// A connect signed in to `id` (the user opened it): a found profile's
    /// sign-in state, and the kept `last_sign_in`, say so.
    pub fn note_connected(&mut self, id: Uuid, server: String, cx: &mut Context<Self>) {
        let Some(user) = ProfileStore::global(cx).read(cx).profile(id).filter(|p| p.origin.is_some()).map(|p| p.user.clone()) else { return };
        if matches!(self.sign_ins.get(&id), Some(SignIn::Ok { .. })) && self.this_run.contains(&id) {
            return;
        }
        self.signed_in(id, SignIn::Ok { user, server }, cx);
    }
}

/// Live QA (12 Dec): a found connection with no password was saved as Ask
/// each time, and Jnana asked for a password on every open although the
/// server (local trust) needs none. Once a sign-in try with no password has
/// worked, it keeps "no password" as its saved one and stops asking; Edit
/// changes it back. Only a connection still asking each time, with none.
fn no_password_needed(id: Uuid, cx: &mut App) {
    let store = ProfileStore::global(cx);
    let Some(mut p) = store.read(cx).profile(id).cloned() else { return };
    if !p.password.is_empty() || p.password_source != jnana_db::PasswordSource::AskEachTime {
        return;
    }
    p.password_source = jnana_db::PasswordSource::Keychain;
    store.update(cx, |s, cx| s.save(p, cx));
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use jnana_db::Engine;
    use jnana_db::found::{Candidate, ScanEvent};

    use super::super::install;
    use super::super::state::STATE_FILE;
    use super::super::tests::candidate;
    use super::*;

    /// The user's rule: Jnana signs in by itself only where the connection
    /// ends on this computer. A tunnel, a remote host or an alias that
    /// resolves elsewhere gets no attempt, and stays untried.
    #[gpui_kit::test]
    fn only_connections_ending_on_this_computer_are_tried(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("jnana-gate-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("a temp dir");
        let entry = |alias: &str, host: &str| format!("{alias} = (DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST={host})(PORT=1521))(CONNECT_DATA=(SERVICE_NAME=X)))\n");
        std::fs::write(dir.join("tnsnames.ora"), entry("GATE_FAR", "db.example.com") + &entry("GATE_HERE", "localhost")).expect("tnsnames");
        // Safety: only this test's aliases are looked up through it.
        unsafe { std::env::set_var("TNS_ADMIN", &dir) };
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, None));

        let plain = |host: &str, database: &str| {
            let mut c = candidate(host);
            // An account each: one server and user is tried once.
            c.profile.user = database.into();
            c.profile.database = database.into();
            c.key = found::key(&c.profile);
            c
        };
        let tns = |alias: &str, user: &str| {
            let mut c = candidate("localhost");
            c.profile.engine = Engine::Oracle;
            c.profile.port = 1521;
            c.profile.user = user.into();
            c.profile.database = String::new();
            c.profile.engine_settings.oracle.connect_by = jnana_db::OracleConnectBy::Tns(alias.into());
            c.key = found::key(&c.profile);
            c
        };
        let mut tunnelled = plain("localhost", "tunnelled");
        tunnelled.profile.ssh = Some(jnana_db::SshTunnel::new("bastion", "ops"));
        tunnelled.key = found::key(&tunnelled.profile);
        let mut oracle_here = tns("GATE_HERE", "here");
        oracle_here.profile.password = "made-up".into();
        let here = [plain("localhost", "a"), plain("127.0.0.1", "b"), plain("::1", "c"), oracle_here];
        let mut production = plain("localhost", "live");
        production.profile.environment = Some(jnana_db::Environment::Production);
        let mut same_account = plain("127.0.0.1", "other");
        same_account.profile.user = "a".into();
        same_account.key = found::key(&same_account.profile);
        let away = [
            plain("db.example.com", "e"),
            plain("10.0.0.9", "f"),
            tunnelled,
            tns("GATE_FAR", "far"),
            tns("GATE_UNKNOWN", "lost"),
            // A socket is never dialled; Oracle never without a password;
            // Production never; one account once.
            plain("/var/run/postgresql", "d"),
            tns("GATE_HERE", "blank"),
            production,
            same_account,
        ];
        let ids = |list: &[Candidate]| list.iter().map(|c| c.profile.id).collect::<Vec<_>>();
        let (here_ids, away_ids) = (ids(&here), ids(&away));

        cx.update(|cx| {
            discovery.update(cx, |d, cx| {
                d.hold_sign_ins(true);
                d.begin_simulated(cx);
                for c in here.iter().chain(away.iter()) {
                    d.apply(ScanEvent::Found(c.clone()), cx);
                }
                // Those with no password are tried when the scan ends.
                d.apply(ScanEvent::Finished, cx);
            })
        });
        // A later scan finds a password for a remote one: saved, not tried.
        let mut again = away[0].clone();
        again.profile.password = "pw".into();
        cx.update(|cx| discovery.update(cx, |d, cx| d.apply(ScanEvent::Found(again), cx)));
        cx.run_until_parked();

        cx.update(|cx| {
            let d = discovery.read(cx);
            for id in &here_ids {
                assert!(d.queue.contains(id), "tried: {:?}", store.read(cx).profile(*id).map(|p| (p.host.clone(), p.database.clone())));
            }
            for id in &away_ids {
                let p = store.read(cx).profile(*id).expect("saved all the same");
                assert!(!d.queue.contains(id) && !d.trying.contains_key(id), "not tried: {} {}", p.host, p.database);
                assert_eq!(d.sign_in(*id), SignIn::Untried);
                assert!(!d.is_fresh(*id) && d.is_new(*id));
            }
            assert_eq!(store.read(cx).profile(away_ids[0]).map(|p| p.password.as_str()), Some("pw"), "the password found is kept");
        });
    }

    /// Once per server and user, over restarts, until the connection is
    /// changed.
    #[gpui_kit::test]
    fn a_try_by_itself_is_taken_once_and_kept(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("jnana-discovery-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("a temp dir");
        std::fs::write(dir.join(STATE_FILE), "scanned_once\n").expect("seed the state");
        cx.update(|cx| crate::profiles::install(cx, None));
        let p = candidate("localhost").profile;
        let first = cx.update(|cx| install(cx, Some(dir.clone())));
        cx.update(|cx| first.update(cx, |d, _| assert!(d.claim_sign_in(&p))));
        let again = cx.update(|cx| install(cx, Some(dir.clone())));
        cx.update(|cx| {
            again.update(cx, |d, _| {
                assert!(!d.claim_sign_in(&p), "kept over a restart");
                let mut changed = p.clone();
                changed.password = "made-up".into();
                assert!(d.claim_sign_in(&changed), "the connection is another now");
                d.release_sign_in(&changed);
                assert!(d.claim_sign_in(&changed), "nothing was contacted");
            })
        });
    }

    /// The once-a-run try with no password goes through the same gate: a
    /// tunnelled "localhost" is not this computer.
    #[gpui_kit::test]
    fn the_retry_with_no_password_is_only_for_this_computer(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let kept = |host: &str, tunnel: bool| {
            let mut p = candidate(host).profile;
            p.password_source = jnana_db::PasswordSource::AskEachTime;
            if tunnel {
                p.ssh = Some(jnana_db::SshTunnel::new("bastion", "ops"));
            }
            p.origin = Some(found::Origin { key: found::key(&p), sources: Vec::new(), imported_at: SystemTime::now(), last_sign_in: None, scripts: 0, history: 0 });
            p
        };
        for p in [kept("db.example.com", false), kept("localhost", true)] {
            cx.update(|cx| store.update(cx, |s, cx| s.save(p, cx)));
        }
        let discovery = cx.update(|cx| install(cx, None));
        cx.run_until_parked();
        cx.update(|cx| {
            let d = discovery.read(cx);
            assert!(d.queue.is_empty() && d.trying.is_empty());
        });
    }

    /// The user's report (10 Dec, POD2_ORACLE1): a found connection whose
    /// last sign-in said "no password" kept saying "Needs a password"
    /// after the user typed one (prompt or Edit), and after it connected.
    /// A password there now offers Connect; a connect that signed in is
    /// kept as signed in.
    #[gpui_kit::test]
    fn a_saved_password_clears_needs_a_password_and_a_connect_says_signed_in(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let mut p = candidate("10.0.0.9").profile;
        p.origin = Some(found::Origin {
            key: found::key(&p),
            sources: Vec::new(),
            imported_at: SystemTime::now(),
            last_sign_in: Some((found::SignInKind::NoPassword, SystemTime::now())),
            scripts: 0,
            history: 0,
        });
        let id = p.id;
        cx.update(|cx| store.update(cx, |s, cx| s.save(p.clone(), cx)));
        let discovery = cx.update(|cx| install(cx, None));
        cx.update(|cx| assert_eq!(discovery.read(cx).sign_in(id), SignIn::NoPassword, "as it was kept"));

        // The prompt (or Edit) saves a password.
        let mut typed = p.clone();
        typed.password = "pw".into();
        cx.update(|cx| store.update(cx, |s, cx| s.save(typed, cx)));
        cx.run_until_parked();
        cx.update(|cx| assert_eq!(discovery.read(cx).sign_in(id), SignIn::Untried, "a password is there: Connect, not Enter password"));

        // A connect signs in: kept as signed in, on the profile too.
        cx.update(|cx| discovery.update(cx, |d, cx| d.note_connected(id, "Oracle 19c".into(), cx)));
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(matches!(discovery.read(cx).sign_in(id), SignIn::Ok { .. }));
            let kept = store.read(cx).profile(id).and_then(|p| p.origin.as_ref()).and_then(|o| o.last_sign_in).map(|(k, _)| k);
            assert_eq!(kept, Some(found::SignInKind::Ok));
        });
    }
}
