//! Whether each saved connection's server answers: the checks, who may be
//! knocked on, and what the Ports place says of them.
//!
//! Not here: the knock itself (`jnana_db::found::reach`), sign-in tries
//! (`super::sign_in`).

use std::time::SystemTime;

use gpui_kit::Context;
use jnana_db::found;
use uuid::Uuid;

use crate::profiles::ProfileStore;

use super::{Discovery, DiscoveryEvent, PlaceState, Reach, ends_here, is_local, may_contact};

impl Discovery {
    /// Whether connection `id`'s server answered the last check:
    /// [`Reach::Checking`] while one runs for it, [`Reach::Answering`] (say
    /// nothing) when none has (made since, or checks are off).
    pub fn reach(&self, id: Uuid) -> Reach {
        self.reach.get(&id).cloned().unwrap_or(Reach::Answering)
    }

    /// When the last reachability check started, and whether it was the
    /// one at launch.
    pub fn checked_at(&self) -> Option<(SystemTime, bool)> {
        self.checked_at
    }

    /// Whether a reachability check is running.
    pub fn is_checking(&self) -> bool {
        self.checking > 0
    }

    /// Check again: knocks on every saved connection's server once (a
    /// plain network connection, 2 s at most, never a sign-in), those of
    /// other computers too.
    pub fn check_again(&mut self, cx: &mut Context<Self>) {
        self.check(false, true, cx);
    }

    /// Knocks on one connection's server alone. The time of the last check of
    /// them all ([`Self::checked_at`]) stays.
    pub fn check_one(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let profile = ProfileStore::global(cx).read(cx).profile(id).cloned();
        self.knock(profile.into_iter().collect(), true, cx);
    }

    /// When connection `id`'s server was last knocked on since Jnana started.
    pub fn knocked_at(&self, id: Uuid) -> Option<SystemTime> {
        self.knocked.get(&id).copied()
    }

    /// Notes what a connect found out: its server answers, or not.
    pub fn note_reach(&mut self, id: Uuid, reach: Reach, cx: &mut Context<Self>) {
        if self.reach.get(&id) == Some(&reach) {
            return;
        }
        self.reach.insert(id, reach);
        cx.emit(DiscoveryEvent::Reach);
        cx.notify();
    }

    pub(super) fn check(&mut self, launch: bool, asked: bool, cx: &mut Context<Self>) {
        let profiles: Vec<jnana_db::ConnectionProfile> = ProfileStore::global(cx).read(cx).profiles().to_vec();
        self.check_these(profiles, launch, asked, cx);
    }

    /// Checks the rows no check has covered yet: found by a scan that just
    /// ended, brought by an import, made since launch. Only in a live run
    /// (tests drive checks by hand).
    pub(super) fn check_unchecked(&mut self, cx: &mut Context<Self>) {
        if !self.is_live() {
            return;
        }
        let profiles: Vec<jnana_db::ConnectionProfile> = ProfileStore::global(cx)
            .read(cx)
            .profiles()
            .iter()
            .filter(|p| !self.reach.contains_key(&p.id) && p.reach_target().is_some())
            .cloned()
            .collect();
        // The first check of this run counts as the launch's.
        let launch = self.checked_at.is_none();
        self.check_these(profiles, launch, false, cx);
    }

    fn is_live(&self) -> bool {
        self.dir.is_some() && std::env::var_os("JNANA_NO_DISCOVERY").is_none()
    }

    /// `asked`: the user clicked. Otherwise only servers of this computer are
    /// contacted, and the rows of the others stay silent.
    fn check_these(&mut self, mut profiles: Vec<jnana_db::ConnectionProfile>, launch: bool, asked: bool, cx: &mut Context<Self>) {
        if profiles.is_empty() {
            return;
        }
        // "Checked at": the launch's, then what the user asked for. A later
        // check of a few rows says nothing about the others.
        if asked || self.checked_at.is_none() {
            self.checked_at = Some((SystemTime::now(), launch));
        }
        if !asked {
            // A socket is never dialled; its row says so.
            profiles.retain(|p| ends_here(p) || (p.ssh.is_none() && p.host.trim().starts_with('/')));
        }
        self.knock(profiles, asked, cx);
    }

    fn knock(&mut self, profiles: Vec<jnana_db::ConnectionProfile>, asked: bool, cx: &mut Context<Self>) {
        if profiles.is_empty() {
            return;
        }
        for p in &profiles {
            self.reach.insert(p.id, Reach::Checking);
            self.knocked.insert(p.id, SystemTime::now());
        }
        if !may_contact(cx) {
            cx.emit(DiscoveryEvent::Reach);
            cx.notify();
            return;
        }
        self.checking += 1;
        let task = jnana_ui::on_tokio(&(), async move {
            if asked {
                found::reach::check_all(&profiles).await
            } else {
                found::reach::check_by_itself(&profiles).await
            }
        });
        cx.spawn(async move |this, cx| {
            let results = task.await;
            _ = this.update(cx, |this, cx| {
                this.checking = this.checking.saturating_sub(1);
                let results: Vec<(Uuid, Option<Reach>)> = results;
                for (id, reach) in results {
                    match reach {
                        Some(reach) => this.reach.insert(id, reach),
                        None => this.reach.remove(&id),
                    };
                }
                this.ports_from_reach(cx);
                cx.emit(DiscoveryEvent::Reach);
                cx.notify();
            });
        })
        .detach();
        cx.emit(DiscoveryEvent::Reach);
        cx.notify();
    }

    /// The Ports place says what this launch found: the local ports that
    /// answered, so it never says "3 open" for servers that have stopped.
    fn ports_from_reach(&mut self, cx: &mut Context<Self>) {
        if self.progress.running {
            return; // the scan's own Ports result comes
        }
        let store = ProfileStore::global(cx);
        let mut open: Vec<u16> = store
            .read(cx)
            .profiles()
            .iter()
            .filter(|p| self.reach.get(&p.id) == Some(&Reach::Answering))
            .filter_map(|p| p.reach_target())
            .filter(|(host, _)| is_local(host))
            .map(|(_, port)| port)
            .collect();
        open.sort_unstable();
        open.dedup();
        if let Some(place) = self.progress.places.iter_mut().find(|p| p.id == "ports") {
            place.state = PlaceState::Done;
            place.found = open.len();
            place.note = Some(if open.is_empty() { "None open".into() } else { format!("{} open", open.len()) });
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

    use super::super::install;
    use super::super::tests::candidate;
    use super::*;

    /// "Check again" on one connection knocks on that server alone.
    #[gpui_kit::test]
    fn check_one_knocks_on_that_server_alone(cx: &mut TestAppContext) {
        let store = cx.update(|cx| crate::profiles::install(cx, None));
        let discovery = cx.update(|cx| install(cx, None));
        let (mut a, mut b) = (candidate("127.0.0.1").profile, candidate("127.0.0.1").profile);
        a.id = Uuid::new_v4();
        b.id = Uuid::new_v4();
        let (first, second) = (a.id, b.id);
        cx.update(|cx| store.update(cx, |s, cx| [a, b].into_iter().for_each(|p| s.save(p, cx))));
        discovery.update(cx, |d, cx| d.check_one(first, cx));
        discovery.read_with(cx, |d, _| {
            assert_eq!(d.reach(first), Reach::Checking);
            assert!(d.knocked_at(first).is_some() && d.knocked_at(second).is_none());
            assert!(d.checked_at().is_none(), "not a check of them all");
        });
    }
}
