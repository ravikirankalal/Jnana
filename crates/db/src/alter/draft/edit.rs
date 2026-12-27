//! Every edit the page makes to a [`Draft`].
//!
//! Each edit is a no-op for a line that doesn't exist, is dropped, or can't
//! be edited (a locked column, a drop-only key). Editing a line clears its
//! conflict.
//!
//! Not here: what the edits amount to (`super`), validation before a plan
//! (`crate::alter::plan`).

use super::super::table::{DependentKind, ForeignRef, Identity, KeyKind, OnDelete, SchemaColumn, TableSchema};
use super::{ColumnDefault, ColumnLine, Draft, DraftKey, DraftKeyColumn, DraftLine, KeyLine, LineId, NewKey};
use crate::Engine;

/// A typed name as the server would take it. Oracle reads an unquoted name in
/// upper case; one in double quotes stays as typed. The name the line has, or
/// has on the server, is left as it is.
fn typed_name(engine: Engine, typed: &str, current: &str, server: Option<&str>) -> String {
    if engine != Engine::Oracle || typed == current || server == Some(typed) {
        return typed.to_string();
    }
    if let Some(quoted) = typed.strip_prefix('"').and_then(|t| t.strip_suffix('"')) {
        return quoted.to_string();
    }
    let plain = typed.starts_with(char::is_alphabetic) && typed.chars().all(|c| c.is_alphanumeric() || "_$#".contains(c));
    if plain { typed.to_uppercase() } else { typed.to_string() }
}

impl Draft {
    /// A new table in `context`'s schema (from
    /// `Connection::new_table_schema`): one column `id`, the engine's
    /// identity, as its primary key.
    pub fn new_table(context: TableSchema) -> Self {
        let base = TableSchema { name: String::new(), comment: None, columns: Vec::new(), keys: Vec::new(), ..context };
        let mut d = Draft::of(base);
        d.new_table = true;
        let (name, type_sql, identity) = match d.base.engine {
            Engine::Postgres => ("id", "bigint", Identity::ByDefault),
            Engine::MySql => ("id", "bigint", Identity::AutoIncrement),
            Engine::Oracle => ("ID", "NUMBER(19)", Identity::ByDefault),
        };
        let id = d.new_id();
        let value = SchemaColumn { name: name.into(), type_sql: type_sql.into(), identity: Some(identity), ..Default::default() };
        d.columns.push(ColumnLine { id, from: None, dropped: false, value, before_drop: None });
        d.set_primary(id, true);
        d
    }

    pub fn set_name(&mut self, name: &str) {
        self.name = typed_name(self.base.engine, name, &self.name, Some(&self.base.name));
        self.settled(DraftLine::Table);
    }

    /// An empty comment is none.
    pub fn set_comment(&mut self, comment: &str) {
        self.comment = (!comment.is_empty()).then(|| comment.to_string());
        self.settled(DraftLine::Table);
    }

    /// Adds a column at the end: no name or type yet, nullable.
    pub fn add_column(&mut self) -> LineId {
        let id = self.new_id();
        let value = SchemaColumn { nullable: true, ..Default::default() };
        self.columns.push(ColumnLine { id, from: None, dropped: false, value, before_drop: None });
        id
    }

    pub fn set_column_name(&mut self, id: LineId, name: &str) {
        let engine = self.base.engine;
        let server = self.column(id).and_then(|c| c.from.clone());
        self.edit_column(id, |c| c.name = typed_name(engine, name, &c.name, server.as_deref()));
    }

    pub fn set_column_type(&mut self, id: LineId, type_sql: &str) {
        self.edit_column(id, |c| c.type_sql = type_sql.trim().to_string());
    }

    pub fn set_nullable(&mut self, id: LineId, nullable: bool) {
        self.edit_column(id, |c| c.nullable = nullable);
    }

    pub fn set_default(&mut self, id: LineId, default: ColumnDefault) {
        self.edit_column(id, |c| {
            (c.default, c.identity) = match default {
                ColumnDefault::None => (None, None),
                ColumnDefault::Expression(e) => ((!e.trim().is_empty()).then(|| e.trim().to_string()), None),
                ColumnDefault::Identity(i) => (None, Some(i)),
            };
            if c.identity.is_some() {
                c.nullable = false;
            }
        });
    }

    pub fn set_column_comment(&mut self, id: LineId, comment: &str) {
        self.edit_column(id, |c| c.comment = (!comment.is_empty()).then(|| comment.to_string()));
    }

    /// Moves a column line to position `to` among all column lines.
    pub fn move_column(&mut self, id: LineId, to: usize) {
        let Some(at) = self.columns.iter().position(|c| c.id == id) else { return };
        let line = self.columns.remove(at);
        self.columns.insert(to.min(self.columns.len()), line);
        self.reorder();
        self.settled(DraftLine::Column(id));
    }

    /// The Key cell: puts the column into the primary key or takes it out,
    /// making or dropping the key as needed.
    pub fn set_primary(&mut self, id: LineId, on: bool) {
        if self.column(id).is_none_or(|c| c.dropped) {
            return;
        }
        let found = self.keys.iter().position(|k| !k.dropped && k.value.kind == KeyKind::Primary);
        match (found, on) {
            (Some(i), true) => {
                let key = &mut self.keys[i].value;
                if !key.columns.iter().any(|c| c.column == id) {
                    key.columns.push(DraftKeyColumn { column: id, descending: false });
                }
            }
            (Some(i), false) => {
                self.keys[i].value.columns.retain(|c| c.column != id);
                if self.keys[i].value.columns.is_empty() {
                    let line = self.keys[i].id;
                    self.drop_key(line);
                }
            }
            (None, true) => {
                // A dropped primary key comes back as the one to change.
                let line = match self.keys.iter().position(|k| k.value.kind == KeyKind::Primary && k.from.is_some()) {
                    Some(i) => {
                        self.keys[i].dropped = false;
                        self.keys[i].dropped_with = None;
                        self.keys[i].value.columns.clear();
                        self.keys[i].id
                    }
                    None => self.add_key(NewKey::Primary),
                };
                self.set_key_columns(line, &[(id, false)]);
            }
            (None, false) => {}
        }
        // A primary key's column is never null.
        if on {
            self.edit_column(id, |c| c.nullable = false);
        }
    }

    /// The "Points to" cell: the single-column foreign key on this column.
    /// `None` drops it. `target` must name one column.
    pub fn set_points_to(&mut self, id: LineId, target: Option<ForeignRef>) {
        let found = self
            .keys
            .iter()
            .find(|k| !k.dropped && matches!(k.value.kind, KeyKind::Foreign(_)) && k.value.columns.len() == 1 && k.value.columns[0].column == id)
            .map(|k| k.id);
        match (found, target) {
            (Some(line), None) => self.drop_key(line),
            (Some(line), Some(t)) => self.set_target(line, t),
            (None, Some(t)) => {
                let line = self.add_key(NewKey::Foreign(t));
                self.set_key_columns(line, &[(id, false)]);
            }
            (None, None) => {}
        }
    }

    /// Adds a key line with no name and no columns.
    pub fn add_key(&mut self, what: NewKey) -> LineId {
        let kind = match what {
            NewKey::Primary => KeyKind::Primary,
            NewKey::Unique => KeyKind::Unique,
            NewKey::Foreign(t) => KeyKind::Foreign(t),
            NewKey::Index => KeyKind::Index { unique: false, method: None },
            NewKey::Check => KeyKind::Check(String::new()),
        };
        let id = self.new_id();
        let value = DraftKey { name: String::new(), kind, columns: Vec::new(), drop_only: None };
        self.keys.push(KeyLine { id, from: None, dropped: false, dropped_with: None, value });
        id
    }

    pub fn set_key_name(&mut self, id: LineId, name: &str) {
        let engine = self.base.engine;
        let server = self.key(id).and_then(|k| k.from.clone());
        self.edit_key(id, |k| k.name = typed_name(engine, name, &k.name, server.as_deref()));
    }

    /// The key's columns in order, each with "descending" (indexes only). A
    /// dropped column stays in the list it is given in: the plan says so.
    pub fn set_key_columns(&mut self, id: LineId, columns: &[(LineId, bool)]) {
        let columns: Vec<DraftKeyColumn> = columns
            .iter()
            .filter(|(c, _)| self.column(*c).is_some())
            .map(|&(column, descending)| DraftKeyColumn { column, descending })
            .collect();
        self.edit_key(id, |k| k.columns = columns);
    }

    /// Where a foreign key points; keeps the key's columns.
    pub fn set_target(&mut self, id: LineId, target: ForeignRef) {
        self.edit_key(id, |k| {
            if matches!(k.kind, KeyKind::Foreign(_)) {
                k.kind = KeyKind::Foreign(target);
            }
        });
    }

    pub fn set_on_delete(&mut self, id: LineId, rule: OnDelete) {
        self.edit_key(id, |k| {
            if let KeyKind::Foreign(f) = &mut k.kind {
                f.on_delete = rule;
            }
        });
    }

    pub fn set_check(&mut self, id: LineId, condition: &str) {
        self.edit_key(id, |k| {
            if matches!(k.kind, KeyKind::Check(_)) {
                k.kind = KeyKind::Check(condition.trim().to_string());
            }
        });
    }

    /// Drops a column. A new one just goes, from keys too. One on the server
    /// stays, struck through, and shows the server's; [`Draft::take_back`]
    /// gives back the draft as it was.
    ///
    /// The server's keys that use it, unchanged in the draft, go with it, as
    /// the server would drop them. A key that is new or changed keeps the
    /// column in its list and is a problem until the column is kept or leaves
    /// the list: nothing is made that wasn't asked for.
    pub fn drop_column(&mut self, id: LineId) {
        let Some(at) = self.columns.iter().position(|c| c.id == id && !c.dropped) else { return };
        let was = self.columns[at].from.as_deref().and_then(|n| self.base.column(n)).cloned();
        let Some(was) = was else {
            self.columns.remove(at);
            self.keys.retain_mut(|k| {
                let had = k.value.columns.len();
                k.value.columns.retain(|c| c.column != id);
                k.from.is_some() || had == 0 || !k.value.columns.is_empty()
            });
            self.settled(DraftLine::Column(id));
            return;
        };
        let name = was.name.clone();
        let going: Vec<LineId> = self
            .keys
            .iter()
            .filter(|k| !k.dropped && self.key_was(k.id).is_some_and(|w| self.draft_key(w) == k.value))
            .filter(|k| k.value.columns.iter().any(|c| c.column == id) || self.hangs_on(&name, k))
            .map(|k| k.id)
            .collect();
        let line = &mut self.columns[at];
        line.before_drop = (line.value != was).then(|| std::mem::replace(&mut line.value, was));
        line.dropped = true;
        for k in self.keys.iter_mut().filter(|k| going.contains(&k.id)) {
            k.dropped = true;
            k.dropped_with = Some(id);
        }
        self.settled(DraftLine::Column(id));
    }

    /// Whether the server's key goes with the column `column` although it
    /// doesn't list it.
    pub(in crate::alter) fn hangs_on(&self, column: &str, key: &KeyLine) -> bool {
        let Some(name) = key.from.as_deref() else { return false };
        // PostgreSQL says what else goes with the column: an index that names
        // it only in its condition or an expression.
        let tied = self.base.limits.dependents.iter().any(|d| {
            !d.refuses && d.column == column && d.name == name && matches!(d.kind, DependentKind::Index | DependentKind::Constraint)
        });
        // Oracle drops an index on an expression of the column without a word;
        // its definition names the column in quotes.
        tied || self.base.engine == Engine::Oracle
            && key.value.drop_only.as_ref().is_some_and(|d| d.contains(&format!("\"{column}\"")))
    }

    /// Takes a drop back: the column and the keys that went with it.
    fn keep_column(&mut self, at: usize) {
        let line = &mut self.columns[at];
        let id = line.id;
        line.dropped = false;
        if let Some(value) = line.before_drop.take() {
            line.value = value;
        }
        for i in 0..self.keys.len() {
            if self.keys[i].dropped_with != Some(id) {
                continue;
            }
            // One that uses another dropped column stays gone with that one.
            let still = self.keys[i]
                .value
                .columns
                .iter()
                .map(|c| c.column)
                .find(|c| self.column(*c).is_some_and(|l| l.dropped));
            self.keys[i].dropped = still.is_some();
            self.keys[i].dropped_with = still;
        }
    }

    /// Drops a key or index. A new one just goes.
    pub fn drop_key(&mut self, id: LineId) {
        let Some(at) = self.keys.iter().position(|k| k.id == id) else { return };
        if self.keys[at].from.is_none() {
            self.keys.remove(at);
        } else {
            if let Some(was) = self.keys[at].from.as_deref().and_then(|n| self.base.key(n)).cloned() {
                self.keys[at].value = self.draft_key(&was);
            }
            self.keys[at].dropped = true;
            self.keys[at].dropped_with = None;
        }
        self.settled(DraftLine::Key(id));
    }

    /// The button at a line's end: everything in the line is as on the
    /// server again. A new line goes. A dropped column is only kept again,
    /// with what was changed in it before the drop.
    pub fn take_back(&mut self, line: DraftLine) {
        match line {
            DraftLine::Table => {
                self.name = self.base.name.clone();
                self.comment = self.base.comment.clone();
            }
            DraftLine::Column(id) => {
                let Some(at) = self.columns.iter().position(|c| c.id == id) else { return };
                let was = self.columns[at].from.as_deref().and_then(|n| self.base.column(n)).cloned();
                match was {
                    Some(_) if self.columns[at].dropped => self.keep_column(at),
                    Some(was) => {
                        self.columns[at].value = was;
                        self.put_back_in_order(id);
                    }
                    // A column of a new table, or one added to this one.
                    None if self.columns[at].from.is_none() => self.drop_column(id),
                    // The server no longer has it: the line goes.
                    None => {
                        self.columns.remove(at);
                        self.reorder();
                    }
                }
            }
            DraftLine::Key(id) => {
                let Some(at) = self.keys.iter().position(|k| k.id == id) else { return };
                match self.keys[at].from.as_deref().and_then(|n| self.base.key(n)).cloned() {
                    Some(was) => {
                        self.keys[at].value = self.draft_key(&was);
                        self.keys[at].dropped = false;
                        self.keys[at].dropped_with = None;
                    }
                    None => {
                        self.keys.remove(at);
                    }
                }
            }
        }
        self.settled(line);
    }

    /// Moves a column that was moved back after the column it follows on the
    /// server.
    fn put_back_in_order(&mut self, id: LineId) {
        if !self.moved(id) {
            return;
        }
        let Some(at) = self.columns.iter().position(|c| c.id == id) else { return };
        let line = self.columns.remove(at);
        let position = |l: &ColumnLine| l.from.as_deref().and_then(|n| self.base.columns.iter().position(|c| c.name == n));
        let mine = position(&line);
        let to = self.columns.iter().rposition(|l| position(l).is_some_and(|p| Some(p) < mine)).map_or(0, |i| i + 1);
        self.columns.insert(to, line);
        self.reorder();
    }

    fn edit_column(&mut self, id: LineId, change: impl FnOnce(&mut SchemaColumn)) {
        if let Some(l) = self.columns.iter_mut().find(|c| c.id == id && !c.dropped && c.value.locked.is_none()) {
            change(&mut l.value);
            self.settled(DraftLine::Column(id));
        }
    }

    fn edit_key(&mut self, id: LineId, change: impl FnOnce(&mut DraftKey)) {
        if let Some(l) = self.keys.iter_mut().find(|k| k.id == id && !k.dropped && k.value.drop_only.is_none()) {
            change(&mut l.value);
            self.settled(DraftLine::Key(id));
        }
    }

    /// An edited line is no longer in conflict. One whose column or key is
    /// gone from the server is new from here on.
    fn settled(&mut self, line: DraftLine) {
        self.conflicts.retain(|c| c.line != line);
        match line {
            DraftLine::Table => {}
            DraftLine::Column(id) => {
                if let Some(l) = self.columns.iter_mut().find(|c| c.id == id)
                    && l.from.as_deref().is_some_and(|n| self.base.column(n).is_none())
                {
                    // It was in no order to move in, so none changes.
                    l.from = None;
                }
            }
            DraftLine::Key(id) => {
                if let Some(l) = self.keys.iter_mut().find(|k| k.id == id)
                    && l.from.as_deref().is_some_and(|n| self.base.key(n).is_none())
                {
                    l.from = None;
                }
            }
        }
    }
}
