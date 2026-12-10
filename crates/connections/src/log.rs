//! `StatementLog`: the statement ring of `jnana-db` and the query history,
//! read by sequence number (phase 4 step 7.1, decision D5).
//!
//! One task awaits the ring's watch and announces [`LogEvent::Appended`] at
//! most once per frame, for every lane (user sessions, metadata, control).
//! Nothing else is notified of an append: views pull what they have not seen
//! ([`StatementLog::read`]).

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, Global, Task};
use jnana_db::{ActivityLog, History, LogPage};

/// How long `Appended` waits to gather the entries that follow: at most one
/// announcement per frame, however fast a script runs.
pub(crate) const LOG_FRAME: Duration = Duration::from_millis(16);

/// What [`StatementLog`] announces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogEvent {
    /// Entries up to `last_seq` are in the log.
    Appended { last_seq: u64 },
    /// The log was cleared (the sequence keeps growing).
    Cleared,
}

/// The statement log. One entity, stored as a global.
pub struct StatementLog {
    log: ActivityLog,
    history: Option<Arc<History>>,
    /// The last sequence announced.
    announced: u64,
    _watch: Option<Task<()>>,
}

struct GlobalLog(Entity<StatementLog>);
impl Global for GlobalLog {}

impl EventEmitter<LogEvent> for StatementLog {}

/// Creates the global [`StatementLog`], with `history` when the store has one.
pub(crate) fn install(cx: &mut App, history: Option<Arc<History>>) -> Entity<StatementLog> {
    let log = ActivityLog::default();
    let entity = cx.new(|cx: &mut Context<StatementLog>| {
        let mut watch = log.watch();
        let task = cx.spawn(async move |this, cx| {
            while watch.changed().await.is_ok() {
                // Gather the rest of the frame's entries into one announcement.
                cx.background_executor().timer(LOG_FRAME).await;
                let last = *watch.borrow_and_update();
                if this.update(cx, |this, cx| this.announce(last, cx)).is_err() {
                    return;
                }
            }
        });
        StatementLog { log: log.clone(), history, announced: 0, _watch: Some(task) }
    });
    cx.set_global(GlobalLog(entity.clone()));
    entity
}

impl StatementLog {
    pub fn global(cx: &App) -> Entity<Self> {
        cx.global::<GlobalLog>().0.clone()
    }

    /// The log, when one is installed (not in some store tests).
    pub fn try_global(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<GlobalLog>().map(|g| g.0.clone())
    }

    /// The ring itself, for `jnana-db` (`Connection::open`) and the
    /// dialog's test run.
    pub fn activity(&self) -> &ActivityLog {
        &self.log
    }

    /// The query history shared by every connection, when the store is available.
    pub fn history(&self) -> Option<Arc<History>> {
        self.history.clone()
    }

    /// Entries after `after`, oldest first, at most `max`.
    pub fn read(&self, after: u64, max: usize) -> LogPage {
        self.log.read(after, max)
    }

    /// Entries kept: `(user, all)`.
    pub fn counts(&self) -> (usize, usize) {
        self.log.counts()
    }

    /// Clears the log; views reset on [`LogEvent::Cleared`].
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.log.clear();
        cx.emit(LogEvent::Cleared);
    }

    fn announce(&mut self, last_seq: u64, cx: &mut Context<Self>) {
        // A clear moves the watch without a new entry: nothing to announce.
        if last_seq == self.announced {
            return;
        }
        self.announced = last_seq;
        cx.emit(LogEvent::Appended { last_seq });
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Instant;

    use gpui_kit::TestAppContext;
    use jnana_db::{Origin, Tracer};

    use super::*;

    #[gpui_kit::test]
    fn appends_are_announced_once_per_frame(cx: &mut TestAppContext) {
        let log = cx.update(|cx| install(cx, None));
        let seen: Rc<RefCell<Vec<LogEvent>>> = Rc::default();
        let events = seen.clone();
        cx.update(|cx| cx.subscribe(&log, move |_, e: &LogEvent, _| events.borrow_mut().push(*e)).detach());
        let tracer = cx.update(|cx| Tracer::new(log.read(cx).activity().clone(), "c".into(), None));
        for i in 0..5 {
            tracer.record(Origin::Internal, &format!("SELECT {i}"), Instant::now(), Ok("1 row".into()));
        }
        cx.executor().advance_clock(LOG_FRAME);
        cx.run_until_parked();
        assert_eq!(*seen.borrow(), [LogEvent::Appended { last_seq: 5 }]);
        cx.update(|cx| log.update(cx, |l, cx| l.clear(cx)));
        cx.executor().advance_clock(LOG_FRAME);
        cx.run_until_parked();
        assert_eq!(seen.borrow().last(), Some(&LogEvent::Cleared));
        cx.update(|cx| assert_eq!(log.read(cx).counts(), (0, 0)));
    }
}
