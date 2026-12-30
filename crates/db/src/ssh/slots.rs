//! Turns at one SSH server: at most [`AT_ONCE`] sign-ins to it go on at a
//! time, since a server drops those beyond its limit (sshd's MaxStartups),
//! and the rest queue. One that waits for a person gives its turn up
//! meanwhile and is next when it goes on.
//! Not here: signing in ([`super`]).

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use futures::FutureExt as _;
use parking_lot::Mutex;
use tokio::sync::oneshot;

use super::{Reached, ask};

const AT_ONCE: usize = 3;
/// How long one queues before its step says so.
const SAID_AFTER: Duration = Duration::from_secs(2);

type Server = (String, u16);

#[derive(Default)]
struct Queue {
    taken: usize,
    waiting: VecDeque<oneshot::Sender<Turn>>,
}

static SERVERS: LazyLock<Mutex<HashMap<Server, Queue>>> = LazyLock::new(Default::default);

/// One sign-in's turn; dropped, it goes to the next in the queue.
struct Turn(Option<Server>);

impl Drop for Turn {
    fn drop(&mut self) {
        let Some(server) = self.0.take() else { return };
        loop {
            let next = {
                let mut servers = SERVERS.lock();
                let queue = servers.entry(server.clone()).or_default();
                let next = queue.waiting.pop_front();
                if next.is_none() {
                    queue.taken = queue.taken.saturating_sub(1);
                }
                next
            };
            let Some(next) = next else { return };
            // Sent with the lock free: a turn dropped unread comes back here.
            match next.send(Turn(Some(server.clone()))) {
                Ok(()) => return,
                // It left the queue: not its turn to hand on.
                Err(mut turn) => turn.0 = None,
            }
        }
    }
}

/// The turn at `server`; `first`: ahead of those already queued.
async fn take(server: &Server, first: bool) -> Turn {
    let waiting = {
        let mut servers = SERVERS.lock();
        let queue = servers.entry(server.clone()).or_default();
        if queue.taken < AT_ONCE {
            queue.taken += 1;
            return Turn(Some(server.clone()));
        }
        let (hand, waiting) = oneshot::channel();
        if first {
            queue.waiting.push_front(hand);
        } else {
            queue.waiting.push_back(hand);
        }
        waiting
    };
    waiting.await.expect("a queue hands on, it never drops a waiter")
}

/// One sign-in's hold on its server's turns.
pub(super) struct Slot {
    server: Server,
    /// The host as the profile has it.
    host: String,
    held: Mutex<Option<Turn>>,
    /// Where the connect is told that it queues.
    told: Arc<Reached>,
}

impl Slot {
    pub(super) fn new(host: &str, port: u16, told: Arc<Reached>) -> Arc<Self> {
        let server = (host.to_ascii_lowercase(), port);
        Arc::new(Self { server, host: host.to_string(), held: Mutex::default(), told })
    }

    /// Takes a turn, saying so when it is a while coming. The queue is on
    /// nobody's clock.
    pub(super) async fn take(&self, first: bool) {
        let turn = ask::off_the_clock(async {
            let turn = take(&self.server, first);
            tokio::pin!(turn);
            tokio::select! {
                turn = &mut turn => turn,
                () = tokio::time::sleep(SAID_AFTER) => {
                    self.told.queued.send_replace(Some(format!("Waiting for other sign-ins to {}", self.host)));
                    let turn = turn.await;
                    self.told.queued.send_replace(None);
                    turn
                }
            }
        })
        .await;
        *self.held.lock() = Some(turn);
    }
}

tokio::task_local! {
    static SLOT: Arc<Slot>;
}

/// Runs a sign-in under `slot`, whose turn [`without_turn`] can give up.
pub(super) async fn under<F: Future>(slot: Option<Arc<Slot>>, sign_in: F) -> F::Output {
    match slot {
        Some(slot) => SLOT.scope(slot, sign_in).await,
        None => sign_in.await,
    }
}

/// `wait` is for a person, or for another connect: no turn is held meanwhile,
/// and it is taken again, first in the queue, before going on.
pub(super) async fn without_turn<F: Future>(wait: F) -> F::Output {
    tokio::pin!(wait);
    // What doesn't wait keeps its turn.
    if let Some(done) = (&mut wait).now_or_never() {
        return done;
    }
    let Ok(slot) = SLOT.try_with(Clone::clone) else { return wait.await };
    let held = slot.held.lock().take();
    let gave = held.is_some();
    drop(held);
    let done = wait.await;
    if gave {
        slot.take(true).await;
    }
    done
}
