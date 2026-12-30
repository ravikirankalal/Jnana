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

/// The statement given up on and still at the server.
pub(super) struct Outstanding {
    sql: String,
    /// A statement's result has said so.
    told: bool,
    /// Tells this one from a later one.
    token: Arc<()>,
    abort: tokio::task::AbortHandle,
    /// Its sender goes when the answer is in, or the wait is aborted.
    answered: tokio::sync::watch::Receiver<()>,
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
            let done = backend.execute(&text, &[], &mut sink, None).await;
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
        let (sender, answered) = tokio::sync::watch::channel(());
        let token = Arc::new(());
        let abort = task.abort_handle();
        *self.unanswered.lock() = Some(Outstanding { sql: sql.to_string(), told: false, token: token.clone(), abort, answered });
        let (slot, tracer, sql) = (self.unanswered.clone(), self.tracer.clone(), sql.to_string());
        crate::runtime().spawn(async move {
            let started = Instant::now();
            let came = task.await.is_ok_and(|result| came(&result));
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
        (self.read_unanswered() && self.actor.usable()).then(|| SILENT.into())
    }

    /// What to say beside a run that is waiting or running on: its time limit
    /// passed, else the server's silence.
    pub fn waiting_words(&self) -> Option<Arc<str>> {
        self.past_limit().or_else(|| self.server_silent())
    }

    /// Waits, before anything is sent, for the outstanding answer. `false`:
    /// the run was stopped meanwhile, so nothing is to be sent.
    pub(crate) async fn answered(&self) -> bool {
        let Some(mut waiting) = self.unanswered.lock().as_ref().map(|o| o.answered.clone()) else { return true };
        let ready = async move {
            // Ends when the sender goes.
            while waiting.changed().await.is_ok() {}
        };
        match RUN.try_with(Arc::clone) {
            Ok(run) => run.unless_halted(ready).await,
            Err(_) => {
                ready.await;
                true
            }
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
