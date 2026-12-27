//! What differs between a draft and its table ([`Diff`]), what stops a plan
//! ([`Draft::problems`]), the names new keys get ([`Draft::key_name`]), and
//! the SQL fragments every engine writes alike.
//!
//! Not here: the statements themselves (`engine/<name>/alter.rs`), their
//! order's types (`plan`).

use super::draft::{Draft, DraftKey, DraftLine, KeyLine, LineId, LineState};
use super::plan::{AlterStep, Change, Effect, KeyRole, Problem, ProblemWhat};
use super::table::{KeyKind, OnDelete, SchemaColumn};
use crate::{Engine, LiteralStyle};

/// One engine's statements.
pub(crate) struct Script {
    pub before: Vec<String>,
    pub steps: Vec<AlterStep>,
    pub after: Vec<String>,
}

/// A column that is added, changed, moved or dropped.
pub(crate) struct ColumnDiff<'a> {
    pub line: LineId,
    /// As on the server; `None` when added.
    pub was: Option<&'a SchemaColumn>,
    pub now: &'a SchemaColumn,
    pub moved: bool,
    /// The wanted name of the kept column before it; `None`: first.
    pub after: Option<String>,
    /// Nothing that stays comes after it.
    pub last: bool,
}

impl ColumnDiff<'_> {
    /// The server's name, or the new column's.
    pub fn name(&self) -> String {
        self.was.map_or_else(|| self.now.name.clone(), |w| w.name.clone())
    }

    pub fn renamed(&self) -> bool {
        self.was.is_some_and(|w| w.name != self.now.name)
    }

    /// Anything but the name and the position differs.
    pub fn redefined(&self) -> bool {
        self.was.is_some_and(|w| SchemaColumn { name: self.now.name.clone(), ..w.clone() } != *self.now)
    }
}

/// A key to drop, make or rename.
pub(crate) struct KeyDiff {
    pub line: LineId,
    pub name: String,
    pub role: KeyRole,
    pub kind: KeyKind,
    /// Drops: server names. Adds: wanted names. With "descending".
    pub columns: Vec<(String, bool)>,
    /// Dropped with a column, every column of it gone.
    pub gone_with_columns: bool,
    /// Renames: the server's name.
    pub from: Option<String>,
}

impl KeyDiff {
    pub fn column_names(&self) -> Vec<String> {
        self.columns.iter().map(|(n, _)| n.clone()).collect()
    }
}

pub(crate) struct Diff<'a> {
    pub draft: &'a Draft,
    /// Added, changed or moved columns in the wanted order (all of them in a
    /// new table).
    pub columns: Vec<ColumnDiff<'a>>,
    pub dropped: Vec<ColumnDiff<'a>>,
    pub key_drops: Vec<KeyDiff>,
    pub key_adds: Vec<KeyDiff>,
    pub key_renames: Vec<KeyDiff>,
}

impl<'a> Diff<'a> {
    pub fn of(draft: &'a Draft) -> Diff<'a> {
        let new = draft.new_table;
        let kept: Vec<&super::draft::ColumnLine> = draft.columns.iter().filter(|c| !c.dropped).collect();
        let mut columns = Vec::new();
        for (i, line) in kept.iter().enumerate() {
            let was = draft.column_was(line.id);
            let moved = was.is_some() && draft.moved(line.id);
            if was.is_some_and(|w| *w == line.value) && !moved {
                continue;
            }
            columns.push(ColumnDiff {
                line: line.id,
                was,
                now: &line.value,
                moved,
                after: i.checked_sub(1).map(|j| kept[j].value.name.clone()),
                // Appended at the end without saying where.
                last: kept[i + 1..].iter().all(|l| l.from.is_none()),
            });
        }
        let dropped = draft
            .columns
            .iter()
            .filter(|c| c.dropped && !new)
            .filter_map(|c| {
                let was = draft.column_was(c.id)?;
                Some(ColumnDiff { line: c.id, was: Some(was), now: &c.value, moved: false, after: None, last: false })
            })
            .collect();

        let (mut key_drops, mut key_adds, mut key_renames) = (Vec::new(), Vec::new(), Vec::new());
        for line in &draft.keys {
            let was = draft.key_was(line.id);
            let old = |name: &str, kind: &KeyKind, gone| KeyDiff {
                line: line.id,
                name: name.to_string(),
                role: role(kind),
                kind: kind.clone(),
                columns: was.map(|w| w.columns.iter().map(|c| (c.name.clone(), c.descending)).collect()).unwrap_or_default(),
                gone_with_columns: gone,
                from: None,
            };
            let made = || KeyDiff {
                line: line.id,
                name: draft.key_name(line.id),
                role: role(&line.value.kind),
                kind: line.value.kind.clone(),
                columns: line
                    .value
                    .columns
                    .iter()
                    .filter_map(|c| Some((draft.column(c.column)?.value.name.clone(), c.descending)))
                    .collect(),
                gone_with_columns: false,
                from: None,
            };
            if line.dropped {
                let Some(was) = was else { continue };
                let gone = line.dropped_with.is_some()
                    && was.columns.iter().all(|c| draft.columns.iter().any(|l| l.dropped && l.from.as_deref() == Some(c.name.as_str())));
                key_drops.push(old(&was.name, &was.kind, gone));
                continue;
            }
            match was {
                None => key_adds.push(made()),
                Some(was) => {
                    let before = draft.draft_key(was);
                    if before == line.value {
                        continue;
                    }
                    let only_name = DraftKey { name: before.name.clone(), ..line.value.clone() } == before;
                    let renamable = only_name && renames(draft.base.engine, &was.kind) && !line.value.name.is_empty();
                    if renamable {
                        key_renames.push(KeyDiff { from: Some(was.name.clone()), ..made() });
                    } else {
                        key_drops.push(old(&was.name, &was.kind, false));
                        key_adds.push(made());
                    }
                }
            }
        }
        // Foreign keys go first (they lean on the others) and come last.
        key_drops.sort_by_key(|k| k.role != KeyRole::Foreign);
        key_adds.sort_by_key(|k| (k.role == KeyRole::Foreign, k.role != KeyRole::Primary));
        Diff { draft, columns, dropped, key_drops, key_adds, key_renames }
    }

    pub fn engine(&self) -> Engine {
        self.draft.base.engine
    }

    pub fn ident(&self, name: &str) -> String {
        self.engine().dialect().completion_ident(name)
    }

    pub fn literal(&self, text: &str) -> String {
        let style = LiteralStyle { mysql_backslash_escapes: self.draft.base.backslash_escapes };
        self.engine().dialect().quote_literal(text, style)
    }

    /// `schema.name`, quoted where needed.
    pub fn qualified(&self, schema: &str, name: &str) -> String {
        format!("{}.{}", self.ident(schema), self.ident(name))
    }

    /// The table as the server names it now.
    pub fn old_table(&self) -> String {
        self.qualified(&self.draft.base.schema, if self.draft.new_table { &self.draft.name } else { &self.draft.base.name })
    }

    /// The table as it is named once renamed.
    pub fn table(&self) -> String {
        self.qualified(&self.draft.base.schema, &self.draft.name)
    }

    pub fn renamed_table(&self) -> Option<(&str, &str)> {
        let d = self.draft;
        (!d.new_table && d.name != d.base.name).then_some((d.base.name.as_str(), d.name.as_str()))
    }

    /// The table comment when it changed (or a new table has one).
    pub fn table_comment(&self) -> Option<Option<&str>> {
        let d = self.draft;
        let was = if d.new_table { None } else { d.base.comment.as_deref() };
        (d.comment.as_deref() != was).then_some(d.comment.as_deref())
    }

    pub fn list(&self, columns: &[(String, bool)]) -> String {
        columns
            .iter()
            .map(|(n, desc)| if *desc { format!("{} DESC", self.ident(n)) } else { self.ident(n) })
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// `PRIMARY KEY (…)`, `UNIQUE (…)`, `FOREIGN KEY … REFERENCES …`,
    /// `CHECK (…)`; `None` for an index.
    pub fn constraint_body(&self, k: &KeyDiff) -> Option<String> {
        let columns = self.list(&k.columns);
        Some(match &k.kind {
            KeyKind::Primary => format!("PRIMARY KEY ({columns})"),
            KeyKind::Unique => format!("UNIQUE ({columns})"),
            KeyKind::Check(condition) => format!("CHECK ({condition})"),
            KeyKind::Foreign(f) => {
                let target = f.columns.iter().map(|c| self.ident(c)).collect::<Vec<_>>().join(", ");
                // A key to the table itself follows its rename.
                let table = if f.schema == self.draft.base.schema && f.table == self.draft.base.name { &self.draft.name } else { &f.table };
                let mut s = format!("FOREIGN KEY ({columns}) REFERENCES {} ({target})", self.qualified(&f.schema, table));
                if let Some(rule) = rule_words(self.engine(), f.on_delete) {
                    s.push_str(&format!(" ON DELETE {rule}"));
                }
                if self.engine() != Engine::Oracle
                    && let Some(rule) = rule_words(self.engine(), f.on_update)
                {
                    s.push_str(&format!(" ON UPDATE {rule}"));
                }
                s
            }
            KeyKind::Index { .. } => return None,
        })
    }

    pub fn add_key_change(&self, k: &KeyDiff) -> Change {
        Change::AddKey { name: k.name.clone(), role: k.role, columns: k.column_names() }
    }

    pub fn drop_key_change(&self, k: &KeyDiff) -> Change {
        Change::DropKey { name: k.name.clone(), role: k.role, columns: k.column_names() }
    }

    pub fn drop_effect(&self, c: &ColumnDiff) -> Effect {
        Effect::DeletesValues { column: c.name(), rows: self.draft.base.row_estimate }
    }

    pub fn reads_table(&self) -> Effect {
        Effect::ReadsTable { size_bytes: self.draft.base.size_bytes }
    }

    /// The changes of a column's definition, as data.
    pub fn column_changes(&self, c: &ColumnDiff) -> Vec<Change> {
        let column = c.name();
        let Some(was) = c.was else {
            return vec![Change::AddColumn { column, type_sql: c.now.type_sql.clone() }];
        };
        let now = c.now;
        let mut out = Vec::new();
        if was.name != now.name {
            out.push(Change::RenameColumn { from: was.name.clone(), to: now.name.clone() });
        }
        if was.type_sql != now.type_sql {
            out.push(Change::ColumnType { column: column.clone(), from: was.type_sql.clone(), to: now.type_sql.clone() });
        }
        if was.nullable != now.nullable {
            out.push(Change::NotNull { column: column.clone(), not_null: !now.nullable });
        }
        if was.default != now.default {
            out.push(Change::Default { column: column.clone(), was: was.default.clone(), now: now.default.clone() });
        }
        if was.identity != now.identity {
            out.push(Change::Identity { column: column.clone(), now: now.identity.is_some() });
        }
        if was.comment != now.comment {
            out.push(Change::ColumnComment { column: column.clone(), now: now.comment.clone() });
        }
        if c.moved {
            out.push(Change::MoveColumn { column, after: c.after.clone() });
        }
        out
    }
}

/// A statement under construction.
pub(crate) fn step(sql: String, changes: Vec<Change>, lines: Vec<DraftLine>, effects: Vec<Effect>) -> AlterStep {
    AlterStep { sql, changes, lines, effects }
}

fn role(kind: &KeyKind) -> KeyRole {
    match kind {
        KeyKind::Primary => KeyRole::Primary,
        KeyKind::Unique => KeyRole::Unique,
        KeyKind::Foreign(_) => KeyRole::Foreign,
        KeyKind::Check(_) => KeyRole::Check,
        KeyKind::Index { .. } => KeyRole::Index,
    }
}

/// Whether the engine renames a key of this kind (else it is made again).
fn renames(engine: Engine, kind: &KeyKind) -> bool {
    match engine {
        Engine::Postgres | Engine::Oracle => true,
        // MySQL renames indexes (a unique is one), nothing else.
        Engine::MySql => matches!(kind, KeyKind::Unique | KeyKind::Index { .. }),
    }
}

/// The rule as written; `None` when it is the engine's own.
fn rule_words(engine: Engine, rule: OnDelete) -> Option<&'static str> {
    match rule {
        OnDelete::NoAction => None,
        // Oracle refuses by default and has no word for it.
        OnDelete::Restrict => (engine != Engine::Oracle).then_some("RESTRICT"),
        OnDelete::Cascade => Some("CASCADE"),
        OnDelete::SetNull => Some("SET NULL"),
        OnDelete::SetDefault => Some("SET DEFAULT"),
    }
}

/// Whether two names are one to the engine (MySQL column and index names
/// ignore case).
fn same(engine: Engine, a: &str, b: &str) -> bool {
    match engine {
        Engine::MySql => a.to_lowercase() == b.to_lowercase(),
        _ => a == b,
    }
}

impl Draft {
    /// Everything that stops a plan.
    pub fn problems(&self) -> Vec<Problem> {
        let engine = self.base.engine;
        let mut out: Vec<Problem> = self.conflicts.iter().map(|c| Problem { line: c.line, what: ProblemWhat::Conflict }).collect();
        let mut add = |line, what| out.push(Problem { line, what });
        if self.name.trim().is_empty() {
            add(DraftLine::Table, ProblemWhat::NameMissing);
        }
        let kept: Vec<_> = self.columns.iter().filter(|c| !c.dropped).collect();
        if self.new_table && kept.is_empty() {
            add(DraftLine::Table, ProblemWhat::NoColumnsInTable);
        }
        for c in &kept {
            let line = DraftLine::Column(c.id);
            let name = &c.value.name;
            if name.trim().is_empty() {
                add(line, ProblemWhat::NameMissing);
            } else {
                // Another line's name, or a name the server still holds when
                // this statement runs (a column renamed or dropped later).
                let changed = c.from.as_deref() != Some(name.as_str());
                let taken = changed
                    && (kept.iter().any(|o| o.id != c.id && same(engine, &o.value.name, name))
                        || self
                            .columns
                            .iter()
                            .any(|o| o.id != c.id && o.from.as_deref().is_some_and(|f| same(engine, f, name))));
                if taken {
                    add(line, ProblemWhat::NameTaken);
                }
            }
            if c.value.type_sql.trim().is_empty() {
                add(line, ProblemWhat::TypeMissing);
            }
            let gains_identity = c.value.identity.is_some() && self.column_was(c.id).is_some_and(|w| w.identity.is_none());
            if engine == Engine::Oracle && gains_identity {
                add(line, ProblemWhat::IdentityNotAdded);
            }
        }
        let keys: Vec<&KeyLine> = self.keys.iter().filter(|k| !k.dropped).collect();
        for k in &keys {
            let line = DraftLine::Key(k.id);
            if self.line_state(line) == LineState::Unchanged && !self.new_table {
                continue;
            }
            match &k.value.kind {
                KeyKind::Check(condition) => {
                    if condition.trim().is_empty() {
                        add(line, ProblemWhat::NoCondition);
                    }
                }
                kind => {
                    if k.value.columns.is_empty() {
                        add(line, ProblemWhat::NoColumns);
                    } else if let KeyKind::Foreign(f) = kind
                        && f.columns.len() != k.value.columns.len()
                    {
                        add(line, ProblemWhat::ColumnCount);
                    }
                }
            }
            let name = self.key_name(k.id);
            // MySQL's primary key has one name, whatever is typed.
            let primary = engine == Engine::MySql && k.value.kind == KeyKind::Primary;
            if !primary && keys.iter().any(|o| o.id != k.id && same(engine, &self.key_name(o.id), &name) && clashes(engine, &o.value.kind, &k.value.kind)) {
                add(line, ProblemWhat::NameTaken);
            }
        }
        out
    }

    /// The name a key line has or will get: typed, else as the engine would
    /// make it (`orders_courier_id_fkey`).
    pub fn key_name(&self, id: LineId) -> String {
        let Some(line) = self.key(id) else { return String::new() };
        let engine = self.base.engine;
        if engine == Engine::MySql && line.value.kind == KeyKind::Primary {
            return "PRIMARY".into();
        }
        if !line.value.name.is_empty() {
            return line.value.name.clone();
        }
        // Names in use, and those the earlier unnamed lines take.
        let mut taken: Vec<String> = self.base.keys.iter().map(|k| k.name.clone()).collect();
        taken.extend(self.keys.iter().filter(|k| !k.value.name.is_empty()).map(|k| k.value.name.clone()));
        for k in self.keys.iter().filter(|k| k.value.name.is_empty()) {
            let made = self.made_name(k, &taken);
            if k.id == id {
                return made;
            }
            taken.push(made);
        }
        String::new()
    }

    fn made_name(&self, line: &KeyLine, taken: &[String]) -> String {
        let engine = self.base.engine;
        let columns: Vec<&str> =
            line.value.columns.iter().filter_map(|c| Some(self.column(c.column)?.value.name.as_str())).collect();
        let table = self.name.as_str();
        let joined = columns.join("_");
        let parts = |middle: &str, end: &str| {
            [table, middle, end].iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join("_")
        };
        let stem = match (engine, &line.value.kind) {
            (Engine::Postgres, KeyKind::Primary) => parts("", "pkey"),
            (Engine::Postgres, KeyKind::Unique) => parts(&joined, "key"),
            (Engine::Postgres, KeyKind::Foreign(_)) => parts(&joined, "fkey"),
            (Engine::Postgres, KeyKind::Check(_)) => parts(&joined, "check"),
            (Engine::Postgres, KeyKind::Index { .. }) => parts(&joined, "idx"),
            (Engine::MySql, KeyKind::Unique) => columns.first().copied().unwrap_or("uq").to_string(),
            (Engine::MySql, KeyKind::Index { .. }) => format!("{}_idx", if joined.is_empty() { table } else { &joined }),
            (Engine::MySql, KeyKind::Foreign(_)) => parts(&joined, "fk"),
            (Engine::MySql, _) => parts(&joined, "chk"),
            (Engine::Oracle, KeyKind::Primary) => parts("", "PK"),
            (Engine::Oracle, KeyKind::Unique) => parts(&joined, "UK"),
            (Engine::Oracle, KeyKind::Foreign(_)) => parts(&joined, "FK"),
            (Engine::Oracle, KeyKind::Check(_)) => parts(&joined, "CK"),
            (Engine::Oracle, KeyKind::Index { .. }) => parts(&joined, "IDX"),
        };
        let limit = match engine {
            Engine::Postgres => 63,
            Engine::MySql => 64,
            Engine::Oracle => 128,
        };
        let cut = |s: &str, to: usize| {
            let mut end = to.min(s.len());
            while !s.is_char_boundary(end) {
                end -= 1;
            }
            s[..end].to_string()
        };
        let mut name = cut(&stem, limit);
        let mut n = 1;
        while taken.iter().any(|t| same(engine, t, &name)) {
            let end = n.to_string();
            name = format!("{}{end}", cut(&stem, limit - end.len()));
            n += 1;
        }
        name
    }
}

/// Whether two keys of one table may not share a name: constraints and
/// indexes are separate name spaces on MySQL.
fn clashes(engine: Engine, a: &KeyKind, b: &KeyKind) -> bool {
    let index = |k: &KeyKind| matches!(k, KeyKind::Index { .. } | KeyKind::Unique | KeyKind::Primary);
    engine != Engine::MySql || index(a) == index(b)
}
