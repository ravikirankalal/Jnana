//! The queue of sign-in tries by claimed connections, for Discovery and for
//! Import from DBeaver: 4 at once, and a claim it never got to try, or whose
//! answer nobody keeps, is given back.
//!
//! Not here: who may be claimed (`crate::discovery`,
//! [`Discovery::claim_sign_in`]), the sign-in and its gate
//! (`jnana_db::found`), what an answer shows (each [`SignInOwner`]).

use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;

#[cfg(any(test, feature = "test-support"))]
use futures::channel::oneshot;
use gpui_kit::{App, Context};
use jnana_db::ConnectionProfile;
use jnana_db::found::{self, SignIn};
use uuid::Uuid;

use crate::discovery::{Discovery, may_contact};
use crate::profiles::ProfileStore;

/// How many sign-in tries of one queue run at once.
const AT_ONCE: usize = 4;

/// Whoever holds a [`SignInQueue`] and hears how its tries end.
pub trait SignInOwner: Sized + 'static {
    fn sign_in_queue(&mut self) -> &mut SignInQueue;

    /// The user asked for the try of `id`: it passes no further gate.
    fn sign_in_asked(&mut self, _id: Uuid) -> bool {
        false
    }

    /// A try by `profile` ended; `None`: nothing was contacted.
    fn sign_in_ended(&mut self, profile: &ConnectionProfile, result: Option<SignIn>, cx: &mut Context<Self>);
}

/// A claimed connection that waits for its try.
struct Waiting {
    profile: ConnectionProfile,
    /// Not in the saved connections when queued (a row of the import).
    unsaved: bool,
}

/// What an answer is to the queue it came back to.
enum Ended {
    /// The owner still waits for it.
    Wanted,
    /// The owner let its tries go: nobody keeps the answer.
    Abandoned,
    /// Settled otherwise since (deleted, or a connect said it first).
    Dropped,
}

/// Claimed tries, waiting and in flight. What an owner's end leaves untried is
/// given back ([`Self::give_back_on_release`]); a try in flight then is given
/// back or kept on its saved connection when it ends.
#[derive(Default)]
pub struct SignInQueue {
    waiting: VecDeque<Waiting>,
    /// In flight, each with the number of its start.
    trying: HashMap<Uuid, u64>,
    /// Starts whose answer the owner no longer wants.
    abandoned: HashSet<u64>,
    started: u64,
    /// Tests: tries wait.
    hold: bool,
}

impl SignInQueue {
    /// Queues a claimed `profile`; [`Self::pump`] starts it. Nothing while a
    /// try of it waits or runs.
    pub fn push(&mut self, profile: ConnectionProfile, cx: &App) {
        if self.is_waiting(profile.id) || self.is_trying(profile.id) {
            return;
        }
        let unsaved = ProfileStore::global(cx).read(cx).profile(profile.id).is_none();
        self.waiting.push_back(Waiting { profile, unsaved });
    }

    pub(crate) fn is_waiting(&self, id: Uuid) -> bool {
        self.waiting.iter().any(|w| w.profile.id == id)
    }

    pub(crate) fn is_trying(&self, id: Uuid) -> bool {
        self.trying.contains_key(&id)
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.waiting.is_empty() && self.trying.is_empty()
    }

    /// `id` waits no longer; its claim stays taken.
    pub(crate) fn unqueue(&mut self, id: Uuid) {
        self.waiting.retain(|w| w.profile.id != id);
    }

    /// The answer of `id`'s try in flight is not wanted; its claim stays taken.
    pub(crate) fn stop(&mut self, id: Uuid) {
        self.trying.remove(&id);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn hold(&mut self, hold: bool) {
        self.hold = hold;
    }

    /// The tries not started, out of the queue: their claims are the caller's
    /// to give back.
    pub(crate) fn take_waiting(&mut self) -> Vec<ConnectionProfile> {
        self.waiting.drain(..).map(|w| w.profile).collect()
    }

    /// Lets every try go (another workspace was chosen).
    pub fn abandon(&mut self, cx: &mut App) {
        self.abandoned.extend(self.trying.drain().map(|(_, start)| start));
        self.give_back_waiting(cx);
    }

    /// Gives back the claims of the tries not started (the passwords are not
    /// wanted after all).
    pub fn give_back_waiting(&mut self, cx: &mut App) {
        let untried = self.take_waiting();
        give_back(&untried, cx);
    }

    /// When the owner goes, what it never got to try is given back.
    pub fn give_back_on_release<O: SignInOwner>(cx: &mut Context<O>) {
        cx.on_release(|owner, cx| owner.sign_in_queue().give_back_waiting(cx)).detach();
    }

    /// Starts what waits, up to 4 at once.
    pub fn pump<O: SignInOwner>(owner: &mut O, cx: &mut Context<O>) {
        while may_contact(cx) {
            let queue = owner.sign_in_queue();
            if queue.hold || queue.trying.len() >= AT_ONCE {
                return;
            }
            let Some(Waiting { profile, unsaved }) = queue.waiting.pop_front() else { return };
            let saved = ProfileStore::global(cx).read(cx).profile(profile.id).cloned();
            let Some(profile) = saved.or_else(|| unsaved.then_some(profile)) else { continue };
            let asked = owner.sign_in_asked(profile.id);
            let tried = profile.clone();
            let answer = jnana_ui::on_tokio(&(), async move {
                // By itself: only where the port's owner is known.
                if !asked && !found::may_sign_in_now(&tried).await {
                    return None;
                }
                Some(found::try_sign_in(&tried).await)
            });
            Self::start(owner, profile, answer, cx);
        }
    }

    /// Tests: starts what waits as [`Self::pump`] would, each answered by
    /// hand and nothing contacted.
    #[doc(hidden)]
    #[cfg(any(test, feature = "test-support"))]
    pub fn start_held<O: SignInOwner>(owner: &mut O, cx: &mut Context<O>) -> Vec<(Uuid, oneshot::Sender<Option<SignIn>>)> {
        let mut answers = Vec::new();
        while owner.sign_in_queue().trying.len() < AT_ONCE {
            let Some(Waiting { profile, .. }) = owner.sign_in_queue().waiting.pop_front() else { break };
            let (answer, said) = oneshot::channel();
            answers.push((profile.id, answer));
            Self::start(owner, profile, async move { said.await.ok().flatten() }, cx);
        }
        answers
    }

    /// One try in flight. It runs on whether or not its owner stays: an answer
    /// that comes after is still kept or its claim given back.
    fn start<O: SignInOwner>(owner: &mut O, profile: ConnectionProfile, answer: impl Future<Output = Option<SignIn>> + 'static, cx: &mut Context<O>) {
        let queue = owner.sign_in_queue();
        queue.started += 1;
        let (id, start) = (profile.id, queue.started);
        queue.trying.insert(id, start);
        cx.spawn(async move |owner, cx| {
            let result = answer.await;
            let ended = owner.update(cx, |owner, cx| {
                let ended = owner.sign_in_queue().ended(id, start);
                if matches!(ended, Ended::Wanted) {
                    owner.sign_in_ended(&profile, result.clone(), cx);
                    Self::pump(owner, cx);
                }
                ended
            });
            if matches!(ended, Ok(Ended::Abandoned) | Err(_)) {
                _ = cx.update(|cx| settle(&profile, result, false, cx));
            }
        })
        .detach();
    }

    fn ended(&mut self, id: Uuid, start: u64) -> Ended {
        if self.abandoned.remove(&start) {
            Ended::Abandoned
        } else if self.trying.get(&id) == Some(&start) {
            self.trying.remove(&id);
            Ended::Wanted
        } else {
            Ended::Dropped
        }
    }

    /// For an owner other than Discovery, from [`SignInOwner::sign_in_ended`]:
    /// the answer is kept on the connection if it is saved by now; else the
    /// owner still has it and the claim stays taken.
    pub fn settle(profile: &ConnectionProfile, result: Option<SignIn>, cx: &mut App) {
        settle(profile, result, true, cx);
    }
}

/// What a try's end leaves behind. A saved connection (or the one it was
/// merged into) keeps the answer. The claim is given back when nothing was
/// contacted, or nobody keeps the answer (`owner_keeps` false and not saved).
fn settle(profile: &ConnectionProfile, result: Option<SignIn>, owner_keeps: bool, cx: &mut App) {
    let Some(discovery) = Discovery::try_global(cx) else { return };
    let store = ProfileStore::global(cx).read(cx);
    let id = store.resolve(profile.id);
    let saved = store.profile(id).is_some();
    match result {
        Some(result) if saved => discovery.update(cx, |d, cx| d.signed_in(id, result, cx)),
        Some(_) if owner_keeps => {}
        _ => give_back(std::slice::from_ref(profile), cx),
    }
}

fn give_back(profiles: &[ConnectionProfile], cx: &mut App) {
    let Some(discovery) = Discovery::try_global(cx) else { return };
    discovery.update(cx, |d, _| profiles.iter().for_each(|p| d.release_sign_in(p)));
}
