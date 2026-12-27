//! Putting a draft on a newly read table ([`Draft::onto`]): each change is
//! kept, marked as conflicting with the reason, or found to be there already.
//!
//! Not here: reading the table again (`crate::alter::read`), comparing before
//! Apply (`crate::alter::apply`).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::super::table::{KeyKind, SchemaColumn, TableSchema};
use super::{ColumnLine, Draft, DraftKey, DraftLine, KeyLine, alike};
use crate::Engine;

/// A change that no longer fits the table. Taking the line back, or editing
/// it again, clears it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflict {
    pub line: DraftLine,
    pub why: ConflictWhy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConflictWhy {
    /// What it changed is no longer on the server.
    Gone,
    /// It is there, but not as it was when the change was made.
    Changed,
    /// A new line's name is now taken.
    NameTaken,
}

/// What differs on the server from what the draft was made on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RebaseNote {
    ColumnAdded(String),
    ColumnRemoved(String),
    ColumnChanged(String),
    KeyAdded(String),
    KeyRemoved(String),
    KeyChanged(String),
    TableCommentChanged,
    /// A change of the draft the server already has: it left the draft.
    AlreadyThere(DraftLine),
    /// A statement was taken and made something else than was asked (an index
    /// on a prefix, a rewritten condition). `there`: what the server has, as
    /// SQL. The line shows the server's, with nothing left to apply.
    Differs { line: DraftLine, name: String, there: String },
}

/// The note for a key the server made otherwise, if it did.
fn key_differs(draft: &Draft, line: DraftLine, wanted: &DraftKey, there: &DraftKey) -> Option<RebaseNote> {
    let cut = there.drop_only.is_some() && wanted.drop_only.is_none();
    (cut || !alike::key(wanted, there)).then(|| {
        let columns: Vec<&str> = there.columns.iter().filter_map(|c| Some(draft.column(c.column)?.value.name.as_str())).collect();
        let shown = match (&there.drop_only, &there.kind) {
            (Some(definition), _) => definition.clone(),
            (None, KeyKind::Check(condition)) => condition.clone(),
            _ => columns.join(", "),
        };
        RebaseNote::Differs { line, name: there.name.clone(), there: shown }
    })
}

/// The note for a column the server made otherwise, if it did.
fn column_differs(engine: Engine, line: DraftLine, wanted: &SchemaColumn, there: &SchemaColumn) -> Option<RebaseNote> {
    (!alike::column(engine, wanted, there)).then(|| {
        let mut shown = there.type_sql.clone();
        if !there.nullable {
            shown.push_str(" NOT NULL");
        }
        if let Some(default) = &there.default {
            shown.push_str(&format!(" DEFAULT {default}"));
        }
        RebaseNote::Differs { line, name: there.name.clone(), there: shown }
    })
}

/// A draft put on the table as it is now.
#[derive(Debug, Clone)]
pub struct Rebased {
    pub draft: Draft,
    pub notes: Vec<RebaseNote>,
}

impl Draft {
    /// The same changes on `now`. Lines keep their ids. A line already in
    /// conflict stays so.
    ///
    /// A new table's draft put on a table that has a name (its `CREATE TABLE`
    /// ran) becomes a draft of that table: what the server doesn't have yet
    /// (keys, indexes, comments) is its changes.
    pub fn onto(&self, now: TableSchema) -> Rebased {
        if self.new_table && !now.name.is_empty() {
            return self.created(now);
        }
        let mut draft = self.clone();
        let mut notes = Vec::new();
        draft.base = now;
        if !self.new_table {
            rebase_table(self, &mut draft, &mut notes);
            rebase_columns(self, &mut draft, &mut notes);
            draft.reorder();
            rebase_keys(self, &mut draft, &mut notes);
        }
        let lines: Vec<DraftLine> = draft
            .columns
            .iter()
            .map(|c| DraftLine::Column(c.id))
            .chain(draft.keys.iter().map(|k| DraftLine::Key(k.id)))
            .chain([DraftLine::Table])
            .collect();
        draft.conflicts.retain(|c| lines.contains(&c.line));
        Rebased { draft, notes }
    }

    /// The draft of the table a new table's draft created, lines keeping
    /// their ids.
    fn created(&self, now: TableSchema) -> Rebased {
        let engine = now.engine;
        let mut notes = Vec::new();
        let mut draft = Draft::of(now);
        let server_columns = std::mem::take(&mut draft.columns);
        let server_keys = std::mem::take(&mut draft.keys);
        draft.next = self.next;
        // The server may fold a name's case.
        let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();

        let mut renumbered = HashMap::new();
        for mut line in server_columns {
            let wanted = self.columns.iter().find(|w| !w.dropped && same(&w.value.name, &line.value.name));
            let id = wanted.map_or_else(|| draft.new_id(), |w| w.id);
            renumbered.insert(line.id, id);
            line.id = id;
            if let Some(wanted) = wanted {
                // Its comment may still be to come.
                let wanted = SchemaColumn {
                    name: line.value.name.clone(),
                    comment: line.value.comment.clone(),
                    ..wanted.value.clone()
                };
                notes.extend(column_differs(engine, DraftLine::Column(id), &wanted, &line.value));
            }
            if line.value.comment.is_none() {
                line.value.comment = wanted.and_then(|w| w.value.comment.clone());
            }
            draft.columns.push(line);
        }
        for wanted in self.columns.iter().filter(|w| !w.dropped) {
            if draft.column(wanted.id).is_none() {
                draft.columns.push(ColumnLine { from: None, ..wanted.clone() });
            }
        }

        let mut server_keys: Vec<(KeyLine, bool)> = server_keys
            .into_iter()
            .map(|mut k| {
                for c in &mut k.value.columns {
                    c.column = renumbered.get(&c.column).copied().unwrap_or(c.column);
                }
                (k, false)
            })
            .collect();
        let mut missing = Vec::new();
        for wanted in self.keys.iter().filter(|k| !k.dropped) {
            // There under its name, or under one the server chose.
            let name = self.key_name(wanted.id);
            let at = server_keys.iter().position(|(k, used)| !used && same(&k.value.name, &name)).or_else(|| {
                server_keys.iter().position(|(k, used)| !used && alike::key(&wanted.value, &k.value))
            });
            match at.and_then(|at| server_keys.get_mut(at)) {
                Some(found) => {
                    found.0.id = wanted.id;
                    found.1 = true;
                    notes.extend(key_differs(&draft, DraftLine::Key(wanted.id), &wanted.value, &found.0.value));
                }
                None => missing.push(KeyLine { from: None, ..wanted.clone() }),
            }
        }
        for (mut key, used) in server_keys {
            if !used {
                key.id = draft.new_id();
            }
            draft.keys.push(key);
        }
        draft.keys.extend(missing);
        if draft.comment.is_none() {
            draft.comment = self.comment.clone();
        }
        draft.reorder();
        Rebased { draft, notes }
    }

    /// [`Draft::onto`] after a run: `ran` are the lines whose statements are
    /// all done ([`crate::ApplyReport::done_lines`]). What the server has
    /// under such a line's name is that line, however the server wrote it
    /// back.
    pub fn onto_after(&self, now: TableSchema, ran: &[DraftLine]) -> Rebased {
        if self.new_table {
            return self.onto(now);
        }
        let Rebased { mut draft, mut notes } = self.onto(now);
        let now = draft.base.clone();
        for &line in ran {
            match line {
                DraftLine::Table => continue,
                DraftLine::Column(id) => {
                    let Some(old) = self.column(id).filter(|c| !c.dropped) else { continue };
                    let Some(server) = now.column(&old.value.name) else { continue };
                    draft.columns.retain(|c| c.id == id || c.from.as_deref() != Some(server.name.as_str()));
                    notes.extend(column_differs(now.engine, line, &old.value, server));
                    let Some(l) = draft.columns.iter_mut().find(|c| c.id == id) else { continue };
                    l.from = Some(server.name.clone());
                    l.value = server.clone();
                }
                DraftLine::Key(id) => {
                    let Some(old) = self.key(id).filter(|k| !k.dropped) else { continue };
                    let Some(server) = now.key(&self.key_name(old.id)) else { continue };
                    let value = draft.draft_key(server);
                    draft.keys.retain(|k| k.id == id || k.from.as_deref() != Some(server.name.as_str()));
                    // `onto` may have said so already.
                    notes.retain(|n| !matches!(n, RebaseNote::Differs { line: said, .. } if *said == line));
                    notes.extend(key_differs(&draft, line, &old.value, &value));
                    let Some(l) = draft.keys.iter_mut().find(|k| k.id == id) else { continue };
                    l.from = Some(server.name.clone());
                    l.value = value;
                }
            }
            draft.conflicts.retain(|c| c.line != line);
        }
        draft.reorder();
        notes.retain(|n| match n {
            RebaseNote::ColumnAdded(name) => draft.columns.iter().all(|c| c.from.as_deref() != Some(name) || !ran.contains(&DraftLine::Column(c.id))),
            RebaseNote::KeyAdded(name) => draft.keys.iter().all(|k| k.from.as_deref() != Some(name) || !ran.contains(&DraftLine::Key(k.id))),
            _ => true,
        });
        Rebased { draft, notes }
    }
}

fn conflict(draft: &mut Draft, line: DraftLine, why: ConflictWhy) {
    draft.conflicts.retain(|c| c.line != line);
    draft.conflicts.push(Conflict { line, why });
}

/// The line's change is on the server: it is no longer a change.
fn there(draft: &mut Draft, notes: &mut Vec<RebaseNote>, line: DraftLine) {
    draft.conflicts.retain(|c| c.line != line);
    notes.push(RebaseNote::AlreadyThere(line));
}

fn rebase_table(old: &Draft, draft: &mut Draft, notes: &mut Vec<RebaseNote>) {
    let now = draft.base.clone();
    if old.name == old.base.name {
        draft.name = now.name.clone();
    } else if old.name == now.name {
        there(draft, notes, DraftLine::Table);
    }
    if old.comment == old.base.comment {
        if now.comment != old.base.comment {
            notes.push(RebaseNote::TableCommentChanged);
        }
        draft.comment = now.comment;
    } else if old.comment == now.comment {
        there(draft, notes, DraftLine::Table);
    } else if now.comment != old.base.comment {
        conflict(draft, DraftLine::Table, ConflictWhy::Changed);
    }
}

fn rebase_columns(old: &Draft, draft: &mut Draft, notes: &mut Vec<RebaseNote>) {
    let now = draft.base.clone();
    let mut lines: Vec<ColumnLine> = Vec::new();
    for line in &old.columns {
        let id = line.id;
        let mut l = line.clone();
        let Some(from) = line.from.as_deref() else {
            lines.push(l);
            continue;
        };
        let was = old.base.column(from);
        let mine = line.dropped || was != Some(&line.value) || old.moved(id);
        match (was, now.column(from)) {
            (was, Some(current)) => {
                if was == Some(current) {
                    lines.push(l);
                    continue;
                }
                if !line.dropped && mine && alike::column(draft.base.engine, &line.value, current) {
                    l.value = current.clone();
                    there(draft, notes, DraftLine::Column(id));
                } else {
                    notes.push(RebaseNote::ColumnChanged(from.to_string()));
                    if !mine {
                        l.value = current.clone();
                    } else {
                        if line.dropped {
                            // What was wanted was of the column as it was.
                            l.value = current.clone();
                            l.before_drop = None;
                        }
                        conflict(draft, DraftLine::Column(id), ConflictWhy::Changed);
                    }
                }
                lines.push(l);
            }
            // Dropped by someone else too.
            (_, None) if line.dropped => there(draft, notes, DraftLine::Column(id)),
            (_, None) => {
                if let Some(renamed) = now.column(&line.value.name).filter(|c| alike::column(now.engine, &line.value, c)) {
                    l.from = Some(renamed.name.clone());
                    l.value = renamed.clone();
                    there(draft, notes, DraftLine::Column(id));
                    lines.push(l);
                } else {
                    notes.push(RebaseNote::ColumnRemoved(from.to_string()));
                    if mine {
                        conflict(draft, DraftLine::Column(id), ConflictWhy::Gone);
                        lines.push(l);
                    }
                }
            }
        }
    }
    // What the server has that no line stands for.
    for (position, column) in now.columns.iter().enumerate() {
        if lines.iter().any(|l| l.from.as_deref() == Some(column.name.as_str())) {
            continue;
        }
        if let Some(new) = lines.iter_mut().find(|l| l.from.is_none() && l.value.name == column.name) {
            let id = new.id;
            if alike::column(now.engine, &new.value, column) {
                new.from = Some(column.name.clone());
                new.value = column.clone();
                there(draft, notes, DraftLine::Column(id));
                continue;
            }
            conflict(draft, DraftLine::Column(id), ConflictWhy::NameTaken);
        }
        // After the line of the column before it on the server.
        let before = now.columns[..position].iter().rev().find_map(|c| lines.iter().position(|l| l.from.as_deref() == Some(c.name.as_str())));
        let at = before.map_or(0, |i| i + 1);
        let id = draft.new_id();
        let value = column.clone();
        lines.insert(at, ColumnLine { id, from: Some(column.name.clone()), dropped: false, value, before_drop: None });
        notes.push(RebaseNote::ColumnAdded(column.name.clone()));
    }
    draft.columns = lines;
}

fn rebase_keys(old: &Draft, draft: &mut Draft, notes: &mut Vec<RebaseNote>) {
    let now = draft.base.clone();
    let mut lines: Vec<KeyLine> = Vec::new();
    for line in &old.keys {
        let id = line.id;
        let mut l = line.clone();
        let Some(from) = line.from.as_deref() else {
            let name = old.key_name(id);
            match now.key(&name) {
                Some(current) if alike::key(&line.value, &draft.draft_key(current)) => {
                    l.from = Some(name);
                    l.value = draft.draft_key(current);
                    notes.extend(key_differs(draft, DraftLine::Key(id), &line.value, &l.value));
                    there(draft, notes, DraftLine::Key(id));
                }
                Some(_) => conflict(draft, DraftLine::Key(id), ConflictWhy::NameTaken),
                None => {}
            }
            lines.push(l);
            continue;
        };
        let was = old.base.key(from);
        let mine = line.dropped || was.map(|w| old.draft_key(w)).as_ref() != Some(&line.value);
        match now.key(from) {
            Some(current) => {
                if was != Some(current) {
                    let current = draft.draft_key(current);
                    if !line.dropped && line.value == current {
                        // Unchanged here: the key only followed a rename.
                        if mine {
                            there(draft, notes, DraftLine::Key(id));
                        }
                    } else if !line.dropped && mine && line.value.name == current.name && alike::key(&line.value, &current) {
                        l.value = current;
                        there(draft, notes, DraftLine::Key(id));
                    } else {
                        notes.push(RebaseNote::KeyChanged(from.to_string()));
                        if !mine {
                            l.value = current;
                        } else {
                            conflict(draft, DraftLine::Key(id), ConflictWhy::Changed);
                        }
                    }
                }
                lines.push(l);
            }
            None if line.dropped => there(draft, notes, DraftLine::Key(id)),
            None => {
                let renamed = (line.value.name != from)
                    .then(|| now.key(&line.value.name))
                    .flatten()
                    .filter(|k| alike::key(&line.value, &draft.draft_key(k)));
                if let Some(renamed) = renamed {
                    l.from = Some(renamed.name.clone());
                    l.value = draft.draft_key(renamed);
                    there(draft, notes, DraftLine::Key(id));
                    lines.push(l);
                } else {
                    notes.push(RebaseNote::KeyRemoved(from.to_string()));
                    if mine {
                        conflict(draft, DraftLine::Key(id), ConflictWhy::Gone);
                        lines.push(l);
                    }
                }
            }
        }
    }
    for key in &now.keys {
        if lines.iter().any(|l| l.from.as_deref() == Some(key.name.as_str())) {
            continue;
        }
        let value = draft.draft_key(key);
        let id = draft.new_id();
        lines.push(KeyLine { id, from: Some(key.name.clone()), dropped: false, dropped_with: None, value });
        notes.push(RebaseNote::KeyAdded(key.name.clone()));
    }
    // A column line that left the draft leaves its keys' column lists.
    for l in &mut lines {
        let had = l.value.columns.len();
        l.value.columns.retain(|c| draft.columns.iter().any(|line| line.id == c.column));
        // One that was wanted with a column the server no longer has is not
        // made without it unsaid.
        let as_there = l.from.as_deref().and_then(|n| now.key(n)).is_some_and(|k| draft.draft_key(k) == l.value);
        if l.value.columns.len() < had && !l.dropped && !as_there {
            conflict(draft, DraftLine::Key(l.id), ConflictWhy::Gone);
        }
    }
    draft.keys = lines;
}
