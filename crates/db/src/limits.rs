//! How long Jnana waits on a server outside a query run, each limit with its
//! reason. A frozen server (its host alive, the database process stopped)
//! never trips TCP keep-alive, so every such wait needs an end of its own.
//!
//! There is deliberately none for COMMIT: a slow commit is legitimate, so the
//! user ends it with Stop.
//!
//! Not here: a statement's time limit (the profile's statement timeout; only
//! an Oracle grid edit without one has a limit here), a
//! cancel's delivery limit (`run.rs`), the Reach, TLS, SSH and Sign in limits
//! of connecting (`connect.rs`, `ssh.rs`), the control lane's (`control.rs`).

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// One limit. Tests shorten it with [`Limit::set`].
#[derive(Debug)]
pub struct Limit(AtomicU64);

impl Limit {
    const fn secs(s: u64) -> Self {
        Self(AtomicU64::new(s * 1000))
    }

    pub fn get(&self) -> Duration {
        Duration::from_millis(self.0.load(Ordering::Relaxed))
    }

    /// For tests only: it changes the limit for the whole process.
    #[doc(hidden)]
    pub fn set(&self, to: Duration) {
        self.0.store(to.as_millis() as u64, Ordering::Relaxed);
    }
}

/// Quitting waits this long for the grids' ROLLBACK. The server rolls back by
/// itself when the socket closes, so nothing depends on the answer.
pub static QUIT_ROLLBACK: Limit = Limit::secs(3);

/// While an update is put in place a quit from macOS is refused this long: an
/// exit between the swap's two renames leaves no app where it was. A swap
/// that stands longer is taken to hang.
pub static INSTALL_HOLDS_QUIT: Limit = Limit::secs(30);

/// One job on the metadata session, its opening included. Every other catalog
/// read queues behind it; a large dictionary answers well within this.
pub static META_JOB: Limit = Limit::secs(60);

/// A ping: the metadata session's keep-alive, a session's liveness check.
pub static PING: Limit = Limit::secs(5);

/// How long a session with no transaction open may leave a ping unanswered
/// before it is given up.
pub static PING_IDLE: Limit = Limit::secs(10);

/// The most a ping is waited for on a session with a change open: Jnana's own
/// check never gives one up by time, short of this.
pub static PING_HELD: Limit = Limit::secs(600);

/// Between two tries of a statement timeout's cancel that didn't go.
pub static CANCEL_AGAIN: Limit = Limit::secs(10);

/// How long a COMMIT or ROLLBACK is under way before Esc stops the wait. A
/// normal one answers in milliseconds, and a stray key must not turn a quick
/// COMMIT into an unknown outcome.
pub static STOP_END: Limit = Limit::secs(3);

/// One of Jnana's own statements on a user session: the settings it sets,
/// their checks, the schema read and switch, SHOW WARNINGS, the transaction
/// check, Oracle's DBMS_OUTPUT.
pub static SESSION_STEP: Limit = Limit::secs(20);

/// The profile's Session setup SQL, all of it: the user wrote it, and it may
/// rightly take a while.
pub static SETUP_SQL: Limit = Limit::secs(30);

/// A whole reconnect. It holds the lock every other session's reconnect and
/// open wait for. Zero: the sum of the steps' own limits for the profile (so
/// that whatever connects can reconnect); tests set it shorter.
pub static RECONNECT: Limit = Limit::secs(0);

/// How long after Oracle's break a second Stop may end the wait. A break
/// that arrives is answered at once, but the rollback of a big statement can
/// take long, so nothing is cut off by itself; sending the break says nothing
/// about its arriving.
pub static BREAK_ANSWER: Limit = Limit::secs(30);

/// How long after the person was told what closing costs their next Stop may
/// still close. Later the server may have recovered: that Stop is a first one
/// again, with the cancel sent and the words said anew.
pub static TOLD_STANDS: Limit = Limit::secs(30);

/// One statement of a grid edit on Oracle, whose server stops none by
/// itself, when the profile sets no statement timeout. It changes a row by
/// its key, so an answer this late means a row another session holds locked,
/// or a request the server is still reading: Jnana breaks it off.
pub static EDIT_ANSWER: Limit = Limit::secs(120);

/// The ROLLBACK of a session being closed. Closing its socket rolls back too.
pub static CLOSE_ROLLBACK: Limit = Limit::secs(2);
