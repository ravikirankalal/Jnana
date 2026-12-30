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
use std::time::Duration;

use futures::future::BoxFuture;
use parking_lot::Mutex;
use tokio::sync::watch;

use crate::ConnectionProfile;

/// What is added to a refusal's words when it is given again without a try.
const HELD: &str = "Jnana hasn’t sent it again: change it, or press Try again.";

/// How long a sign-in its caller gave up on is still waited for.
const FINISH: Duration = Duration::from_secs(60);

struct Refusal {
    /// The secret's own hash, which [`send_again`] goes by.
    secret: u64,
    words: String,
}

/// Where it was sent and what was sent.
type Key = (String, u64);

#[derive(Default)]
struct Memory {
    refused: HashMap<Key, Refusal>,
    /// Taken at least once since it was last refused.
    proven: HashSet<Key>,
    /// Secrets in doubt: where, and the secret's own hash, however it goes.
    doubted: HashSet<(String, u64)>,
    /// Being tried for the first time; closed when that try ends.
    trying: HashMap<Key, watch::Receiver<()>>,
}

static HASHER: LazyLock<RandomState> = LazyLock::new(RandomState::new);
static MEMORY: LazyLock<Mutex<Memory>> = LazyLock::new(Default::default);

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
        memory.refused.insert(self.key.clone(), Refusal { secret: self.secret, words: words.to_string() });
    }

    /// This one signs in there. What was refused of others stays refused.
    pub(crate) fn accepted(&self) {
        let mut memory = MEMORY.lock();
        memory.refused.remove(&self.key);
        memory.doubted.remove(&(self.key.0.clone(), self.secret));
        memory.proven.insert(self.key.clone());
    }

    /// Refused with more than this secret given: it may be the wrong one.
    pub(crate) fn doubt(&self) {
        MEMORY.lock().doubted.insert((self.key.0.clone(), self.secret));
    }

    /// Whether this secret was last refused like that, and hasn't worked
    /// since.
    pub(crate) fn doubted(&self) -> bool {
        MEMORY.lock().doubted.contains(&(self.key.0.clone(), self.secret))
    }
}

/// The one sign-in under way with a secret not yet proven.
struct Turn {
    key: Key,
    _ends: watch::Sender<()>,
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
/// at a time, the others waiting for its answer. A time limit that ends the
/// wait leaves the sign-in running, so that a late refusal is still heard; a
/// Stop ends it, sending nothing more.
pub(crate) async fn sign_in<R: Send + 'static>(sent: &Sent, attempt: BoxFuture<'static, R>) -> Result<R, String> {
    let turn = loop {
        if let Some(words) = sent.refused_before() {
            return Err(words);
        }
        let mut under_way = {
            let mut memory = MEMORY.lock();
            if memory.proven.contains(&sent.key) {
                break None;
            }
            match memory.trying.get(&sent.key) {
                Some(other) => other.clone(),
                None => {
                    let (ends, ended) = watch::channel(());
                    memory.trying.insert(sent.key.clone(), ended);
                    break Some(Turn { key: sent.key.clone(), _ends: ends });
                }
            }
        };
        // Nothing is ever sent on it: it ends by closing.
        let _ = under_way.changed().await;
    };
    Ok(Attempt { under_way: Some((attempt, turn)), limits: crate::ssh::ask::limits() }.await)
}

/// The person asked for `profile` again themselves: what was refused of its
/// secrets may be sent once more.
pub fn send_again(profile: &ConnectionProfile) {
    let hops = profile.ssh.iter().flat_map(|ssh| ssh.hops());
    let secrets: Vec<u64> =
        std::iter::once(profile.password.clone()).chain(hops.map(|h| h.secret)).map(|s| HASHER.hash_one(s.as_str())).collect();
    MEMORY.lock().refused.retain(|_, r| !secrets.contains(&r.secret));
}
