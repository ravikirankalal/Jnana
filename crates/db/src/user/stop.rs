//! Stop for what a session sends outside an owned run (COMMIT, ROLLBACK, a
//! grid edit): each is a run of its own while it is under way, so a cancel
//! that can't reach the server ends the wait as it does for a query
//! ([`crate::run`]), and a COMMIT whose answer never came is told as outcome
//! unknown.
//!
//! Not here: the cancel and its delivery limit ([`crate::run`]), what is sent
//! (`transactions`, `edit_txn`).

use std::future::Future;

use super::*;

/// Forgets the run when its work ends, however it ends.
struct Under<'a> {
    session: &'a UserSession,
    run: Arc<RunShared>,
}

impl Drop for Under<'_> {
    fn drop(&mut self) {
        self.run.finish();
        let mut slot = self.session.stoppable.lock();
        if slot.as_ref().is_some_and(|r| Arc::ptr_eq(r, &self.run)) {
            *slot = None;
        }
    }
}

impl UserSession {
    /// Runs `work` so that [`UserSession::stop`] can end its wait. The caller
    /// holds the run lock. Inside an owned run, that run's Stop serves.
    pub(crate) async fn stoppable<T>(&self, work: impl Future<Output = T>) -> T {
        // Boxed: these futures are large, and the wrappers would copy them.
        let work = Box::pin(work);
        if RUN.try_with(|_| ()).is_ok() {
            return work.await;
        }
        let me = self.shared.session(self.id).map(|s| Arc::downgrade(&s)).unwrap_or_default();
        let under = Under { session: self, run: RunShared::new(me) };
        *self.stoppable.lock() = Some(under.run.clone());
        RUN.scope(under.run.clone(), work).await
    }

    /// Stop the COMMIT, ROLLBACK or grid edit under way: the server is asked
    /// to cancel it, and when that can't reach the server the wait ends.
    /// [`CancelError::NotRunning`] when none is.
    pub async fn stop(&self) -> Result<(), CancelError> {
        self.stop_by(crate::CancelledBy::User).await
    }

    /// [`UserSession::stop`], asked for by `by`: only a person's press may
    /// give the connection up.
    pub async fn stop_by(&self, by: crate::CancelledBy) -> Result<(), CancelError> {
        let run = self.stoppable.lock().clone().ok_or(CancelError::NotRunning)?;
        run.canceller().cancel_by(by).await
    }
}
