//! Turns at one SSH server. A server counts every connection to it that is
//! open and not signed in, and drops new ones beyond its limit (sshd's
//! MaxStartups, 10 by default): at most [`AT_ONCE`] sign-ins to it are at
//! work at a time and at most [`OPEN_AT_ONCE`] connections are open and not
//! signed in, the rest queue. One that waits for a person keeps its
//! connection, gives up its place at work meanwhile and is next when it goes
//! on.
//! Not here: signing in ([`super`]), waiting for another's outcome (done
//! before a connection is opened).

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use futures::FutureExt as _;
use parking_lot::Mutex;
use tokio::sync::oneshot;

use super::{Reached, ask};

const AT_ONCE: usize = 3;
const OPEN_AT_ONCE: usize = 8;
/// How long one queues before its step says so.
const SAID_AFTER: Duration = Duration::from_secs(2);

type Server = (String, u16);

#[derive(Default)]
struct Queue {
    working: usize,
    open: usize,
    waiting: VecDeque<Waiter>,
}

struct Waiter {
    /// Its connection is open already: it wants only its place at work.
    returning: bool,
    hand: oneshot::Sender<Grant>,
}

/// What one in the queue is handed.
struct Grant {
    work: Work,
    /// With it, for one that is to open its connection.
    open: Option<Open>,
}

static SERVERS: LazyLock<Mutex<HashMap<Server, Queue>>> = LazyLock::new(Default::default);

/// A place at work; dropped, it goes to the next in the queue.
struct Work(Server);

impl Drop for Work {
    fn drop(&mut self) {
        if let Some(queue) = SERVERS.lock().get_mut(&self.0) {
            queue.working = queue.working.saturating_sub(1);
        }
        serve(&self.0);
    }
}

/// A connection open and not signed in.
struct Open(Server);

impl Drop for Open {
    fn drop(&mut self) {
        if let Some(queue) = SERVERS.lock().get_mut(&self.0) {
            queue.open = queue.open.saturating_sub(1);
        }
        serve(&self.0);
    }
}

/// Hands places to the queue while there are any: in its order, past one that
/// there is no room to open for.
fn serve(server: &Server) {
    loop {
        let (hand, grant) = {
            let mut servers = SERVERS.lock();
            let Some(queue) = servers.get_mut(server) else { return };
            if queue.working >= AT_ONCE {
                return;
            }
            let open = queue.open;
            let Some(at) = queue.waiting.iter().position(|w| w.returning || open < OPEN_AT_ONCE) else { return };
            let Some(waiter) = queue.waiting.remove(at) else { return };
            queue.working += 1;
            if !waiter.returning {
                queue.open += 1;
            }
            let grant = Grant { work: Work(server.clone()), open: (!waiter.returning).then(|| Open(server.clone())) };
            (waiter.hand, grant)
        };
        // Sent with the lock free: a grant dropped unread gives its places
        // back.
        drop(hand.send(grant));
    }
}

/// A place at `server`; `returning`: ahead of the queue, for one whose
/// connection is open.
async fn take(server: &Server, returning: bool) -> Grant {
    let (hand, waiting) = oneshot::channel();
    {
        let mut servers = SERVERS.lock();
        let queue = servers.entry(server.clone()).or_default();
        let waiter = Waiter { returning, hand };
        if returning {
            queue.waiting.push_front(waiter);
        } else {
            queue.waiting.push_back(waiter);
        }
    }
    serve(server);
    waiting.await.expect("a queue hands on, it never drops a waiter")
}

/// One connection's hold on its server's places: dropped once it has signed
/// in or given up.
pub(super) struct Slot {
    server: Server,
    /// The host as the profile has it.
    host: String,
    work: Mutex<Option<Work>>,
    open: Mutex<Option<Open>>,
    /// Where the connect is told that it queues.
    told: Arc<Reached>,
}

impl Slot {
    pub(super) fn new(host: &str, port: u16, told: Arc<Reached>) -> Arc<Self> {
        let server = (host.to_ascii_lowercase(), port);
        Arc::new(Self { server, host: host.to_string(), work: Mutex::default(), open: Mutex::default(), told })
    }

    /// Takes a place, saying so when it is a while coming. The queue is on
    /// nobody's clock.
    pub(super) async fn take(&self, returning: bool) {
        let grant = ask::off_the_clock(async {
            let grant = take(&self.server, returning);
            tokio::pin!(grant);
            tokio::select! {
                grant = &mut grant => grant,
                () = tokio::time::sleep(SAID_AFTER) => {
                    self.told.queued.send_replace(Some(format!("Waiting for other sign-ins to {}", self.host)));
                    let grant = grant.await;
                    self.told.queued.send_replace(None);
                    grant
                }
            }
        })
        .await;
        *self.work.lock() = Some(grant.work);
        if let Some(open) = grant.open {
            *self.open.lock() = Some(open);
        }
    }
}

tokio::task_local! {
    static SLOT: Arc<Slot>;
}

/// Runs a sign-in under `slot`, whose place [`without_turn`] can give up.
pub(super) async fn under<F: Future>(slot: Option<Arc<Slot>>, sign_in: F) -> F::Output {
    match slot {
        Some(slot) => SLOT.scope(slot, sign_in).await,
        None => sign_in.await,
    }
}

/// `wait` is for a person: no place at work is held meanwhile (the connection
/// stays counted as open), and one is taken again, first in the queue, before
/// going on.
pub(super) async fn without_turn<F: Future>(wait: F) -> F::Output {
    tokio::pin!(wait);
    // What doesn't wait keeps its place.
    if let Some(done) = (&mut wait).now_or_never() {
        return done;
    }
    let Ok(slot) = SLOT.try_with(Clone::clone) else { return wait.await };
    let held = slot.work.lock().take();
    let gave = held.is_some();
    drop(held);
    let done = wait.await;
    if gave {
        slot.take(true).await;
    }
    done
}
