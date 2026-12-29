//! What a server refused to take, remembered while Jnana runs, so that
//! nothing sends the same secret again by itself (a reconnect, a run, an
//! agent's call): servers lock accounts and addresses for that. A changed
//! secret is another one and goes at once; [`send_again`] is the person's own
//! Try again. Only hashes of the secrets are kept, in memory.
//!
//! Not here: telling a refusal from another failure (`connect::classify`,
//! `ssh::reason`).

use std::collections::HashMap;
use std::hash::{BuildHasher, Hash, RandomState};
use std::sync::LazyLock;

use parking_lot::Mutex;

use crate::ConnectionProfile;

/// What is added to a refusal's words when it is given again without a try.
const HELD: &str = "Jnana hasn’t sent it again: change it, or press Try again.";

struct Refusal {
    /// The secret's own hash, which [`send_again`] goes by.
    secret: u64,
    words: String,
}

static HASHER: LazyLock<RandomState> = LazyLock::new(RandomState::new);
/// By where it was sent and what was sent.
static REFUSED: LazyLock<Mutex<HashMap<(String, u64), Refusal>>> = LazyLock::new(Default::default);

/// One sign-in about to be sent.
pub(crate) struct Sent {
    to: String,
    sent: u64,
    secret: u64,
}

impl Sent {
    /// `how`: what goes besides the secret (the way of signing in, a key).
    pub(crate) fn new(to: String, how: impl Hash, secret: &str) -> Self {
        Self { to, sent: HASHER.hash_one((how, secret)), secret: HASHER.hash_one(secret) }
    }

    /// The words it was refused with, when it was.
    pub(crate) fn refused_before(&self) -> Option<String> {
        REFUSED.lock().get(&(self.to.clone(), self.sent)).map(|r| format!("{}\n{HELD}", r.words))
    }

    pub(crate) fn refused(&self, words: &str) {
        REFUSED.lock().insert((self.to.clone(), self.sent), Refusal { secret: self.secret, words: words.to_string() });
    }

    /// Signed in there: what was refused before is history.
    pub(crate) fn accepted(&self) {
        REFUSED.lock().retain(|(to, _), _| *to != self.to);
    }
}

/// The person asked for `profile` again themselves: what was refused of its
/// secrets may be sent once more.
pub fn send_again(profile: &ConnectionProfile) {
    let hops = profile.ssh.iter().flat_map(|ssh| ssh.hops());
    let secrets: Vec<u64> =
        std::iter::once(profile.password.clone()).chain(hops.map(|h| h.secret)).map(|s| HASHER.hash_one(s.as_str())).collect();
    REFUSED.lock().retain(|_, r| !secrets.contains(&r.secret));
}
