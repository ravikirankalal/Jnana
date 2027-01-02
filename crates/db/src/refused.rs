//! What a server refused to take, remembered while Jnana runs, so that
//! nothing sends the same secret again by itself (a reconnect, a run, an
//! agent's call): servers lock accounts and addresses for that. A changed
//! secret is another one and goes at once; [`send_again`] is the person's own
//! Try again. A secret refused together with something else (a code) is only
//! in doubt: the caller holds it back from what goes by itself
//! ([`Sent::doubted`]). Only hashes of the secrets are kept, in memory.
//!
//! A sign-in also lives through its caller's time limit, since servers that
//! hold back a refusal would otherwise never be heard ([`sign_in`]).
//!
//! Not here: telling a wrong secret from another failure (`engine`,
//! `ssh::reason`).

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::hash::{BuildHasher, Hash, RandomState};
use std::pin::Pin;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, LazyLock};
use std::task::{Context, Poll};
use std::time::{Duration, SystemTime};

use futures::future::BoxFuture;
use parking_lot::Mutex;
use tokio::sync::watch;
use uuid::Uuid;

use crate::ConnectionProfile;
use crate::ssh::Why;

/// How a try ended, told to those who wait for it: why, and its words.
type Told = Option<(Option<Why>, String)>;

/// What is added to a refusal's words when it is given again without a try.
const HELD: &str = "Jnana hasn’t sent it again: change it, or connect again yourself (Try again or Reconnect).";

/// How long a sign-in its caller gave up on is still waited for.
const FINISH: Duration = Duration::from_secs(60);

struct Refusal {
    /// The secret's own hash, which [`send_again`] goes by.
    secret: u64,
    words: String,
    /// Its place among the refusals ([`mark`]).
    at: u64,
    /// When it was said, as the user is told.
    when: SystemTime,
}

/// Where it was sent and what was sent.
type Key = (String, u64);

#[derive(Default)]
struct Memory {
    refused: HashMap<Key, Refusal>,
    /// How many refusals there have been.
    refusals: u64,
    /// Taken at least once since it was last refused.
    proven: HashSet<Key>,
    /// Secrets in doubt: where, and the secret's own hash, however it goes.
    /// `true`: in doubt because the connection broke before an answer.
    doubted: HashMap<(String, u64), bool>,
    /// Sent, and the server then asked something nobody has answered: how it
    /// ends is open. By the connection that sent it, with what it was told.
    standing: HashMap<(Key, Uuid), String>,
    /// Being tried for the first time; closed when that try ends.
    trying: HashMap<Key, watch::Sender<Told>>,
}

static HASHER: LazyLock<RandomState> = LazyLock::new(RandomState::new);
static MEMORY: LazyLock<Mutex<Memory>> = LazyLock::new(Default::default);

/// Where the refusals stand now ([`Sent::typed_anew`]).
pub(crate) fn mark() -> u64 {
    MEMORY.lock().refusals
}

/// One sign-in about to be sent.
#[derive(Clone)]
pub(crate) struct Sent {
    key: Key,
    secret: u64,
}

impl Sent {
    /// `how`: what goes besides the secret (the way of signing in, keys).
    pub(crate) fn new(to: String, how: impl Hash, secret: &str) -> Self {
        Self { key: (to, HASHER.hash_one((how, secret))), secret: HASHER.hash_one(secret) }
    }

    /// The words it was refused with, when it was.
    pub(crate) fn refused_before(&self) -> Option<String> {
        MEMORY.lock().refused.get(&self.key).map(|r| format!("{}\n{HELD}", r.words))
    }

    pub(crate) fn refused(&self, words: &str) {
        let mut memory = MEMORY.lock();
        memory.proven.remove(&self.key);
        memory.standing.retain(|(key, _), _| *key != self.key);
        memory.refusals += 1;
        let at = memory.refusals;
        memory.refused.insert(self.key.clone(), Refusal { secret: self.secret, words: words.to_string(), at, when: SystemTime::now() });
    }

    /// When it was refused, while that still holds it back.
    pub(crate) fn refused_when(&self) -> Option<SystemTime> {
        MEMORY.lock().refused.get(&self.key).map(|r| r.when)
    }

    /// The person typed this one when asked, the question put at `since`: a
    /// refusal from before that no longer holds it back (the account may have
    /// been unlocked). One made since does, so of those one card answered,
    /// it is still sent once.
    pub(crate) fn typed_anew(&self, since: u64) {
        let mut memory = MEMORY.lock();
        if memory.refused.get(&self.key).is_some_and(|r| r.at <= since) {
            memory.refused.remove(&self.key);
        }
    }

    /// This one signs in there. What was refused of others stays refused.
    pub(crate) fn accepted(&self) {
        let mut memory = MEMORY.lock();
        memory.refused.remove(&self.key);
        memory.doubted.remove(&(self.key.0.clone(), self.secret));
        memory.standing.retain(|(key, _), _| *key != self.key);
        memory.proven.insert(self.key.clone());
    }

    /// `profile`'s sign-in with this secret stands at the server's own
    /// question, told `words`: until a person answers it, nothing else of
    /// that connection sends the secret by itself.
    pub(crate) fn stands(&self, profile: Uuid, words: &str) {
        MEMORY.lock().standing.insert((self.key.clone(), profile), words.to_string());
    }

    /// The person answered without a sign-in to show for it: nothing stands.
    pub(crate) fn stands_no_more(&self) {
        MEMORY.lock().standing.retain(|(key, _), _| *key != self.key);
    }

    /// The right to send this secret: nothing is sent without it while it is
    /// unproven. `Ok(None)`: it has signed in. While another sends it, this
    /// waits; an error is what was refused before, or what that one was told
    /// ([`Self::tell`]) and `takes` says holds here too: nothing is sent.
    /// `by_itself`: the connection nobody pressed for, which is also told
    /// what stands open ([`Self::stands`]) instead of sending.
    pub(crate) async fn turn(&self, by_itself: Option<Uuid>, takes: impl Fn(Option<Why>) -> bool) -> Result<Option<Turn>, String> {
        loop {
            let mut under_way = match self.look(by_itself)? {
                Look::Go(turn) => return Ok(turn),
                Look::Wait(other) => other,
            };
            // It tells, or ends and its channel closes.
            let _ = under_way.changed().await;
            let told = under_way.borrow().clone();
            if let Some((why, words)) = told
                && takes(why)
            {
                return Err(words);
            }
        }
    }

    /// [`Self::turn`] without the wait, for one that holds a connection open:
    /// `Ok(None)`: another has the turn.
    pub(crate) fn turn_now(&self, by_itself: Option<Uuid>) -> Result<Option<Option<Turn>>, String> {
        Ok(match self.look(by_itself)? {
            Look::Go(turn) => Some(turn),
            Look::Wait(_) => None,
        })
    }

    fn look(&self, by_itself: Option<Uuid>) -> Result<Look, String> {
        if let Some(words) = self.refused_before() {
            return Err(words);
        }
        let mut memory = MEMORY.lock();
        if let Some(words) = by_itself.and_then(|profile| memory.standing.get(&(self.key.clone(), profile))) {
            return Err(words.clone());
        }
        if memory.proven.contains(&self.key) {
            return Ok(Look::Go(None));
        }
        Ok(match memory.trying.get(&self.key) {
            Some(other) => Look::Wait(other.subscribe()),
            None => {
                memory.trying.insert(self.key.clone(), watch::channel(None).0);
                Look::Go(Some(Turn { key: self.key.clone() }))
            }
        })
    }

    /// Tells those who wait for this turn how it ended, when that holds for
    /// them too.
    pub(crate) fn tell(&self, why: Option<Why>, words: &str) {
        if let Some(waiting) = MEMORY.lock().trying.get(&self.key) {
            waiting.send_replace(Some((why, words.to_string())));
        }
    }

    /// Refused with more than this secret given: it may be the wrong one.
    pub(crate) fn doubt(&self) {
        MEMORY.lock().doubted.insert((self.key.0.clone(), self.secret), false);
    }

    /// The connection broke before the server answered: whether it took the
    /// secret is not known, so nothing sends it again by itself.
    pub(crate) fn unanswered(&self) {
        MEMORY.lock().doubted.insert((self.key.0.clone(), self.secret), true);
    }

    /// Whether this secret is in doubt and hasn't worked since; `true` with
    /// it: the connection broke, the server never refused it.
    pub(crate) fn doubted(&self) -> Option<bool> {
        MEMORY.lock().doubted.get(&(self.key.0.clone(), self.secret)).copied()
    }
}

/// What a look at the secret's turn finds.
enum Look {
    Go(Option<Turn>),
    /// Another sends it: how that one ends comes here.
    Wait(watch::Receiver<Told>),
}

/// The one sign-in under way with a secret not yet proven. Dropped, however
/// that sign-in ends, it lets the next one go.
pub(crate) struct Turn {
    key: Key,
}

impl Drop for Turn {
    fn drop(&mut self) {
        MEMORY.lock().trying.remove(&self.key);
    }
}

/// A sign-in that goes on by itself when a time limit ended its caller's wait,
/// and ends with its caller when someone stopped it.
struct Attempt<R: Send + 'static> {
    under_way: Option<(BoxFuture<'static, R>, Option<Turn>)>,
    limits: Vec<Arc<AtomicBool>>,
}

impl<R: Send + 'static> Future for Attempt<R> {
    type Output = R;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<R> {
        let (attempt, _) = self.under_way.as_mut().expect("polled after it ended");
        let answer = attempt.as_mut().poll(cx);
        if answer.is_ready() {
            self.under_way = None;
        }
        answer
    }
}

impl<R: Send + 'static> Drop for Attempt<R> {
    fn drop(&mut self) {
        if let Some((attempt, turn)) = self.under_way.take()
            && crate::ssh::ask::ended_by_a_limit(&self.limits)
        {
            crate::runtime().spawn(async move {
                let _turn = turn;
                // What it signs in to is dropped with its answer. Nobody is
                // there any more: nothing is asked.
                let _ = tokio::time::timeout(FINISH, crate::ssh::ask::quietly(attempt)).await;
            });
        }
    }
}

/// Runs `attempt`, which notes what the server said ([`Sent::refused`],
/// [`Sent::accepted`]), unless what it would send was refused: then those
/// words, with nothing sent. A secret not yet proven is tried by one caller
/// at a time, the others waiting for its answer ([`Sent::turn`]).
pub(crate) async fn sign_in<R: Send + 'static>(sent: &Sent, attempt: BoxFuture<'static, R>) -> Result<R, String> {
    let turn = sent.turn(None, |_| true).await?;
    Ok(heard_out(turn, attempt).await)
}

/// Runs `attempt` under `turn`. A time limit that ends the wait leaves the
/// sign-in running, so that a late refusal is still heard; a Stop ends it,
/// sending nothing more.
pub(crate) async fn heard_out<R: Send + 'static>(turn: Option<Turn>, attempt: BoxFuture<'static, R>) -> R {
    Attempt { under_way: Some((attempt, turn)), limits: crate::ssh::ask::limits() }.await
}

fn hashes_of(profile: &ConnectionProfile) -> Vec<u64> {
    let hops = profile.ssh.iter().flat_map(|ssh| ssh.hops());
    std::iter::once(profile.password.clone()).chain(hops.map(|h| h.secret)).map(|s| HASHER.hash_one(s.as_str())).collect()
}

/// Whether a server refused one of `profile`'s secrets this run.
pub fn was_refused(profile: &ConnectionProfile) -> bool {
    let secrets = hashes_of(profile);
    MEMORY.lock().refused.values().any(|r| secrets.contains(&r.secret))
}

/// The person asked for `profile` again themselves: what was refused of its
/// secrets may be sent once more.
pub fn send_again(profile: &ConnectionProfile) {
    let secrets = hashes_of(profile);
    MEMORY.lock().refused.retain(|_, r| !secrets.contains(&r.secret));
}
