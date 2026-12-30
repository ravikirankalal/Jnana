//! Time while a table tab's transaction is open (docs/PHASE32.md section 5):
//! typing starts the idle limit again, and a statement that is slow to answer
//! is said so, with who it waits for where the server tells.
//!
//! Not here: the idle limit and its rollback (`jnana_db`'s session), the
//! words and the Stop button (`edit_view`), stopping the statement
//! (`edit_driver`).

use std::time::{Duration, Instant};

use super::edit_driver::call;
use super::*;

/// The least time between two restarts of the idle limit by typing.
const KEEP_EVERY: Duration = Duration::from_secs(30);
/// How long a statement runs before the screen says it is waiting.
const SLOW_AFTER: Duration = Duration::from_secs(3);
/// How often a slow one is asked about again.
const ASK_EVERY: Duration = Duration::from_secs(5);
/// How often it is looked at for its time limit having passed.
const LIMIT_LOOK_EVERY: Duration = Duration::from_millis(500);

impl ResultsControls {
    /// A keystroke in a cell is the user at work: the idle limit starts
    /// again, at most every [`KEEP_EVERY`]. Moving and scrolling don't.
    pub(super) fn keep_awake(&mut self, cx: &App) {
        let strokes = self.grid().map_or(0, |g| g.read(cx).delegate().strokes());
        if std::mem::replace(&mut self.edits.strokes, strokes) >= strokes {
            return;
        }
        if self.edits.kept_at.is_some_and(|at| at.elapsed() < KEEP_EVERY) {
            return;
        }
        if let (Some(open), Some(db)) = (self.edits.txn, self.edits.db.as_ref()) {
            db.keep_open(open.id);
            self.edits.kept_at = Some(Instant::now());
        }
    }

    /// Watches statement number `step`: still not answered after a while, it
    /// is said, with whether it waits for a lock.
    pub(super) fn watch_step(&mut self, step: u64, cx: &mut Context<Self>) {
        self.watch_past_limit(step, cx);
        cx.spawn(async move |this, cx| {
            let mut wait = SLOW_AFTER;
            loop {
                cx.background_executor().timer(wait).await;
                let asked = this.update(cx, |this, cx| {
                    if !this.edits.busy || this.edits.step != step {
                        return None;
                    }
                    let connection = this.connection.and_then(|id| ConnectionRegistry::global(cx).read(cx).connection(id));
                    Some((this.edits.db.clone()?, connection))
                });
                let Ok(Some((db, connection))) = asked else { break };
                let locked = call(&db, db.blocked(connection), cx).await.unwrap_or(false);
                let still = this.update(cx, |this, cx| {
                    if !this.edits.busy || this.edits.step != step {
                        return false;
                    }
                    this.edits.slow = Some(locked);
                    cx.notify();
                    this.tab_changed(cx);
                    true
                });
                if !matches!(still, Ok(true)) {
                    break;
                }
                wait = ASK_EVERY;
            }
        })
        .detach();
    }

    /// Says so when the statement's time limit passes and it is left running.
    fn watch_past_limit(&mut self, step: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LIMIT_LOOK_EVERY).await;
                let going = this.update(cx, |this, cx| {
                    if !this.edits.busy || this.edits.step != step {
                        return false;
                    }
                    if this.edits.past_limit.is_none() {
                        this.edits.past_limit = this.edits.db.as_ref().and_then(|db| db.past_limit());
                        if this.edits.past_limit.is_some() {
                            cx.notify();
                            this.tab_changed(cx);
                        }
                    }
                    true
                });
                if !matches!(going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }
}
