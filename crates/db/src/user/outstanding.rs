//! Jnana's own statements on a user session, each given only so long, and the
//! one still at the server after that. It is not cut off: the connection, and
//! the user's transaction with it, is kept, that one answer is done without,
//! and nothing more is sent on the session until it has come.
//!
//! Not here: what each statement reads (`state`), the limit
//! ([`crate::limits`]), a new session's setup, which is dropped with its
//! session when it does not answer ([`crate::setup`]).

use super::*;

/// The name a ping waited for goes by, in Activity.
pub(super) const PING: &str = "-- keep-alive ping";

/// What is said while something waits behind an answer that hasn't come.
const SILENT: &str = "The server isn’t answering. This will run when it does.";

/// What is said once a sent cancel has brought no answer within its bound.
const STOP_UNANSWERED: &str = "The cancel was sent; the server may still be rolling back. Closing doesn’t make that faster.";

/// The statement given up on and still at the server.
pub(super) struct Outstanding {
    sql: String,
    /// A statement's result has said so.
    told: bool,
    /// Tells this one from a later one.
    token: Arc<()>,
    abort: tokio::task::AbortHandle,
    /// Its sender goes when the answer is in, or the wait is aborted; only
    /// an answer sends `true` first.
    answered: tokio::sync::watch::Receiver<bool>,
}

/// How a wait for the outstanding answer ended ([`UserSession::answered`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Waited {
    /// Nothing is outstanding any more: what waited may be sent.
    Ready,
    /// The run was stopped meanwhile: nothing is to be sent.
    Stopped,
    /// The connection was given up (closed, reconnected) with the answer
    /// still missing: nothing is to be sent on it.
    Gone,
}

/// Said of what waited for the server and was never sent, its connection
/// given up meanwhile.
pub(super) fn gone_unsent(name: &str) -> String {
    format!("Not sent: the connection to {name} was given up while the server wasn’t answering.")
}

/// An unanswered statement's Activity status.
pub(super) fn no_answer() -> String {
    format!("No answer within {} s", limits::SESSION_STEP.get().as_secs())
}

impl UserSession {
    /// Runs `sql` straight on the backend, keeping at most `rows` rows, and
    /// gives it [`limits::SESSION_STEP`]. `None`: no answer yet, or an
    /// earlier one is still outstanding, in which case nothing was sent. The
    /// caller says what it could not read.
    pub(super) async fn own_exec(&self, sql: &str, rows: usize) -> Option<(Result<Exec>, stream::Sink<'static>)> {
        if self.read_unanswered() {
            return None;
        }
        let backend = self.backend();
        let text = sql.to_string();
        let mut task = crate::runtime().spawn(async move {
            let mut sink = stream::Sink::collect(rows);
            let done = backend.execute_own(&text, &mut sink).await;
            (done, sink)
        });
        match tokio::time::timeout(limits::SESSION_STEP.get(), &mut task).await {
            Ok(done) => Some(done.unwrap_or_else(|e| (Err(e.into()), stream::Sink::collect(0)))),
            Err(_) => {
                self.keep_waiting_for(sql, task, |_| true);
                None
            }
        }
    }

    /// `task` goes on waiting for `sql`'s answer, which nobody uses;
    /// `came` says from its result whether the answer did.
    pub(super) fn keep_waiting_for<T: Send + 'static>(&self, sql: &str, task: tokio::task::JoinHandle<T>, came: fn(&T) -> bool) {
        let (sender, answered) = tokio::sync::watch::channel(false);
        let token = Arc::new(());
        let abort = task.abort_handle();
        *self.unanswered.lock() = Some(Outstanding { sql: sql.to_string(), told: false, token: token.clone(), abort, answered });
        let (slot, tracer, sql) = (self.unanswered.clone(), self.tracer.clone(), sql.to_string());
        crate::runtime().spawn(async move {
            let started = Instant::now();
            let result = task.await;
            // Not aborted: whoever waits may go on.
            if result.is_ok() {
                sender.send_replace(true);
            }
            let came = result.is_ok_and(|result| came(&result));
            {
                let mut slot = slot.lock();
                if slot.as_ref().is_some_and(|o| Arc::ptr_eq(&o.token, &token)) {
                    *slot = None;
                }
            }
            if came {
                tracer.record(Origin::Internal, &sql, started, Ok("answered late".into()));
            }
            drop(sender);
        });
    }

    /// Whether a statement of Jnana's own is still unanswered.
    pub(crate) fn read_unanswered(&self) -> bool {
        self.unanswered.lock().is_some()
    }

    /// Why a run waits, while the server hasn't answered.
    pub fn server_silent(&self) -> Option<Arc<str>> {
        if !self.actor.usable() {
            return None;
        }
        // A statement under a cancel runs or rolls back: it is not "waiting".
        if self.read_unanswered() {
            return Some(SILENT.into());
        }
        self.unanswered_stop().is_some().then(|| STOP_UNANSWERED.into())
    }

    /// The run on this session whose Stop has brought no answer within its
    /// bound.
    pub(super) fn unanswered_stop(&self) -> Option<Arc<crate::run::RunShared>> {
        let stoppable = self.stoppable.lock().clone();
        let runs = self.runs.lock();
        runs.iter().filter_map(std::sync::Weak::upgrade).chain(stoppable).find(|r| r.stop_unanswered())
    }

    /// What to say beside a run that is waiting or running on: its time limit
    /// passed, else the server's silence.
    pub fn waiting_words(&self) -> Option<Arc<str>> {
        self.past_limit().or_else(|| self.server_silent())
    }

    /// [`Self::answered`] with a COMMIT in hand: not sent while it waits
    /// ([`Self::commit_unsent`]), and where its connection is given up,
    /// Activity says it never went.
    pub(super) async fn answered_to_commit(&self) -> Waited {
        /// Cleared however the wait ends, also when it is cut off.
        struct Unsent<'a>(&'a std::sync::atomic::AtomicBool);
        impl Drop for Unsent<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::SeqCst);
            }
        }
        let unsent = Unsent(&self.commit_unsent);
        if self.read_unanswered() {
            unsent.0.store(true, Ordering::SeqCst);
        }
        let waited = self.answered().await;
        drop(unsent);
        if waited == Waited::Gone {
            self.commit_not_sent();
        }
        waited
    }

    /// Writes the Activity line of a COMMIT that was never sent because its
    /// connection was given up or closed, and gives its words.
    pub(super) fn commit_not_sent(&self) -> String {
        let why = gone_unsent(&self.profile().display_name());
        self.trace(Origin::User, "COMMIT", Instant::now(), Err(why.clone()));
        why
    }

    /// A COMMIT waits for a server that isn't answering: it hasn't been sent.
    pub fn commit_unsent(&self) -> bool {
        self.commit_unsent.load(Ordering::SeqCst)
    }

    /// Waits, before anything is sent, for the outstanding answer.
    pub(crate) async fn answered(&self) -> Waited {
        let Some(mut waiting) = self.unanswered.lock().as_ref().map(|o| o.answered.clone()) else { return Waited::Ready };
        let mut came = false;
        let ready = async {
            // Ends when the sender goes.
            while waiting.changed().await.is_ok() {}
            came = *waiting.borrow();
        };
        let not_stopped = match RUN.try_with(Arc::clone) {
            Ok(run) => run.unless_halted(ready).await,
            Err(_) => {
                ready.await;
                true
            }
        };
        match (not_stopped, came) {
            (false, _) => Waited::Stopped,
            (true, true) => Waited::Ready,
            (true, false) => Waited::Gone,
        }
    }

    /// Stops waiting for it: the connection is going away.
    pub(super) fn abort_outstanding(&self) {
        if let Some(o) = self.unanswered.lock().take() {
            o.abort.abort();
        }
    }

    /// What a finished statement's result says, once, of one of Jnana's own
    /// statements that got no answer after it.
    pub(super) fn unanswered_note(&self) -> Option<String> {
        if !self.actor.usable() {
            return None;
        }
        let sql = {
            let mut slot = self.unanswered.lock();
            let o = slot.as_mut().filter(|o| !o.told && o.sql != PING)?;
            o.told = true;
            o.sql.clone()
        };
        let mut note = format!(
            "The server didn’t answer `{sql}` within {} s. This statement’s own result stands; the next one on this connection waits for that answer.",
            limits::SESSION_STEP.get().as_secs()
        );
        if self.in_transaction() {
            note.push_str(" The open transaction is kept.");
        }
        Some(note)
    }
}
