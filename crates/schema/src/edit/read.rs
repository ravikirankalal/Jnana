//! Reading the table (or what a new one starts from) and what keys can point
//! to, on the metadata session; putting the draft on what was read; reading
//! again after a lost connection.
//!
//! Not here: what the server is asked with (`server`), saying any of it
//! (`view`).

use std::sync::Arc;

use gpui_kit::{Context, SharedString, Task};
use jnana_connections::ForeignKeys;
use jnana_db::MetaError;
use jnana_db::alter::{Draft, KeyTarget, Offer, RebaseNote, TableSchema};

use super::tab::{EditSchemaEvent, EditSchemaTab};
use super::words;

#[derive(Default)]
pub(super) struct Reading {
    task: Option<Task<()>>,
    targets_task: Option<Task<()>>,
    /// Why the last read failed, in the server's words.
    pub error: Option<SharedString>,
    /// The draft has been put on an answer of this session.
    pub done: bool,
    /// What someone else changed, since the draft was made.
    pub notes: Vec<String>,
    /// What the engine has; known with the first answer.
    pub offer: Option<Offer>,
    pub targets: Arc<Vec<KeyTarget>>,
}

impl EditSchemaTab {
    /// Asks for the table and for what keys can point to.
    pub(super) fn read(&mut self, cx: &mut Context<Self>) {
        let (connection, schema, name) = (self.connection, self.schema.clone(), self.name.clone());
        let asked = match name.is_empty() {
            true => self.server.new_table(connection, &schema, cx),
            false => self.server.table(connection, &schema, &name, cx),
        };
        let Some(asked) = asked else {
            self.reading.task = None;
            cx.notify();
            return;
        };
        self.reading.error = None;
        self.reading.task = Some(cx.spawn(async move |this, cx| {
            let answer = asked.await;
            _ = this.update(cx, |this, cx| {
                this.reading.task = None;
                match answer {
                    Ok(now) => this.took((*now).clone(), cx),
                    Err(MetaError::Superseded) => {}
                    Err(MetaError::Failed(why)) => this.reading.error = Some(why.into()),
                }
                cx.notify();
            });
        }));
        if let Some(targets) = self.server.key_targets(connection, cx) {
            self.reading.targets_task = Some(cx.spawn(async move |this, cx| {
                let answer = targets.await;
                _ = this.update(cx, |this, cx| {
                    if let Ok(targets) = answer {
                        this.reading.targets = targets;
                        cx.notify();
                    }
                });
            }));
        }
        // Which tables point here, to say who refuses a drop.
        ForeignKeys::global(cx).update(cx, |keys, cx| keys.want_all(connection, cx));
        cx.notify();
    }

    /// Puts the draft on the table as it is now.
    pub(super) fn took(&mut self, now: TableSchema, cx: &mut Context<Self>) {
        self.reading.offer = Some(Offer::of(now.engine, &now.version));
        self.reading.done = true;
        self.reading.error = None;
        let mut changed = false;
        let next = match self.draft.take() {
            None if self.name.is_empty() => Draft::new_table(now),
            None => Draft::of(now),
            Some(draft) if same_table(draft.base(), &now) => draft,
            Some(draft) => {
                let rebased = draft.onto(now);
                changed = rebased.notes.iter().any(|note| !matches!(note, RebaseNote::AlreadyThere(_)));
                self.reading.notes = rebased.notes.iter().filter_map(words::rebased).collect();
                // Undo would bring back a draft of the table as it was.
                self.history.clear();
                rebased.draft
            }
        };
        self.draft = Some(next);
        self.settle();
        self.recompute(cx);
        self.go_to_wanted_column(cx);
        // Compared now, so the note about an unfinished run has had its say.
        self.unfinished = false;
        cx.emit(EditSchemaEvent::DraftChanged);
        self.run_waiting(changed, cx);
    }

    pub(super) fn connection_changed(&mut self, cx: &mut Context<Self>) {
        if !self.drawn {
            return;
        }
        if !self.server.connected(self.connection, cx) {
            self.give_up_waiting(cx);
            // What was read may be out of date when it is back.
            self.reading.done = false;
            self.reading.task = None;
        } else if !self.reading.done && self.applying.run.is_none() {
            // An Apply that waits for the session goes on once this answers.
            self.read(cx);
        }
        cx.notify();
    }

    /// Whether a read is under way.
    pub(super) fn is_reading(&self) -> bool {
        self.reading.task.is_some()
    }
}

/// Whether the server's table is the one the draft was made on; its
/// statistics move on their own.
fn same_table(was: &TableSchema, now: &TableSchema) -> bool {
    TableSchema { row_estimate: was.row_estimate, size_bytes: was.size_bytes, ..now.clone() } == *was
}
