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
use jnana_db::alter::{Draft, KeyKind, KeyTarget, LineId, NewKey, Offer, RebaseNote, TableSchema};

use super::tab::{EditSchemaEvent, EditSchemaTab};
use super::words;

#[derive(Default)]
pub(super) struct Reading {
    task: Option<Task<()>>,
    targets_task: Option<Task<()>>,
    name_task: Option<Task<()>>,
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
        self.look_for_the_table(cx);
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
            // Its CREATE TABLE ran and something after it didn't.
            Some(draft) if draft.is_new_table() && !self.name.is_empty() => {
                self.ran.clear();
                self.history.clear();
                after_creating(&draft, now)
            }
            Some(draft) if self.ran.is_empty() && same_table(draft.base(), &now) => draft,
            Some(draft) => {
                let rebased = draft.onto_after(now, &std::mem::take(&mut self.ran));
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
        // Compared now, so the note about an unfinished run has had its say. A
        // new table has no table to compare with: its name is looked for.
        if !self.is_new_table() {
            self.unfinished = false;
        }
        cx.emit(EditSchemaEvent::DraftChanged);
        self.run_waiting(changed, cx);
    }

    /// For a new table whose run was cut off: whether it was created. Apply is
    /// off until that is answered.
    fn look_for_the_table(&mut self, cx: &mut Context<Self>) {
        let name = match &self.draft {
            Some(draft) if self.unfinished && self.is_new_table() => draft.name().to_string(),
            _ => return,
        };
        let Some(asked) = self.server.name_taken(self.connection, &self.schema, &name, cx) else { return };
        self.reading.name_task = Some(cx.spawn(async move |this, cx| {
            let answer = asked.await;
            _ = this.update(cx, |this, cx| {
                // Unanswered, it stays to be asked at the next read.
                if let Ok(taken) = answer {
                    this.unfinished = false;
                    this.taken = taken.then_some(name);
                    cx.notify();
                }
            });
        }));
    }

    /// "Open it": the tab becomes the tab of the table that is there.
    pub(super) fn open_taken(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.taken.take() else { return };
        self.name = name.into();
        self.draft = None;
        self.states = None;
        self.plan = None;
        self.history.clear();
        self.checks.clear();
        self.applying.forget();
        self.reading.done = false;
        self.read(cx);
        cx.emit(EditSchemaEvent::TableChanged { was: SharedString::default() });
        cx.emit(EditSchemaEvent::DraftChanged);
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

/// The draft of a new table once the table is there: what of it the server
/// doesn't have yet (comments, keys, indexes) as changes to that table.
fn after_creating(wanted: &Draft, now: TableSchema) -> Draft {
    let mut draft = Draft::of(now);
    if draft.comment().is_none()
        && let Some(comment) = wanted.comment()
    {
        draft.set_comment(comment);
    }
    let named = |draft: &Draft, name: &str| draft.columns().iter().find(|column| column.value.name.eq_ignore_ascii_case(name)).map(|column| column.id);
    for column in wanted.columns() {
        if let (Some(comment), Some(id)) = (&column.value.comment, named(&draft, &column.value.name))
            && draft.column(id).is_some_and(|there| there.value.comment.is_none())
        {
            draft.set_column_comment(id, comment);
        }
    }
    for key in wanted.keys() {
        let columns: Vec<(LineId, bool)> = key
            .value
            .columns
            .iter()
            .filter_map(|c| Some((named(&draft, &wanted.column(c.column)?.value.name)?, c.descending)))
            .collect();
        let name = wanted.key_name(key.id);
        // There under its name, or under one the server chose.
        let there = draft.keys().iter().any(|there| {
            there.value.name.eq_ignore_ascii_case(&name)
                || (std::mem::discriminant(&there.value.kind) == std::mem::discriminant(&key.value.kind)
                    && there.value.columns.iter().map(|c| c.column).eq(columns.iter().map(|(id, _)| *id)))
        });
        if there {
            continue;
        }
        let what = match &key.value.kind {
            KeyKind::Primary => NewKey::Primary,
            KeyKind::Unique => NewKey::Unique,
            KeyKind::Foreign(to) => NewKey::Foreign(to.clone()),
            KeyKind::Check(_) => NewKey::Check,
            KeyKind::Index { .. } => NewKey::Index,
        };
        let id = draft.add_key(what);
        draft.set_key_name(id, &key.value.name);
        draft.set_key_columns(id, &columns);
        if let KeyKind::Check(condition) = &key.value.kind {
            draft.set_check(id, condition);
        }
    }
    draft
}

/// Whether the server's table is the one the draft was made on; its
/// statistics move on their own.
fn same_table(was: &TableSchema, now: &TableSchema) -> bool {
    TableSchema { row_estimate: was.row_estimate, size_bytes: was.size_bytes, ..now.clone() } == *was
}
