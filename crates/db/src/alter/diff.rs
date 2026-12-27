//! What differs between a draft and its table ([`Diff`]), what stops a plan
//! ([`Draft::problems`]), the names new keys get ([`Draft::key_name`]), and
//! the SQL fragments every engine writes alike.
//!
//! Not here: the statements themselves (`engine/<name>/alter.rs`), their
//! order's types (`plan`).

use std::collections::HashMap;

use super::draft::{Draft, DraftKey, DraftLine, KeyLine, LineId, LineState};
use super::plan::{AlterStep, Change, Effect, KeyRole, Problem, ProblemWhat};
use super::table::{DependentKind, KeyKind, OnDelete, SchemaColumn};
use crate::{Engine, LiteralStyle};

/// From here a statement that reads or writes every row is worth saying.
const LARGE_ROWS: i64 = 100_000;
const LARGE_BYTES: i64 = 50 * 1024 * 1024;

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
        let server: HashMap<&str, &SchemaColumn> = draft.base.columns.iter().map(|c| (c.name.as_str(), c)).collect();
        // From here on every line is new.
        let appended = kept.iter().rposition(|l| l.from.is_some()).map_or(0, |i| i + 1);
        let mut columns = Vec::new();
        for (i, line) in kept.iter().enumerate() {
            let was = line.from.as_deref().and_then(|n| server.get(n).copied());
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
                last: i + 1 >= appended,
            });
        }
        let dropped = draft
            .columns
            .iter()
            .filter(|c| c.dropped && !new)
            .filter_map(|c| {
                let was = c.from.as_deref().and_then(|n| server.get(n).copied())?;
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

    /// Whether the table is large enough for a cost to matter; yes when
    /// neither rows nor size is known.
    fn large(&self) -> bool {
        let (rows, bytes) = (self.draft.base.row_estimate, self.draft.base.size_bytes);
        !self.draft.new_table
            && ((rows.is_none() && bytes.is_none())
                || rows.is_some_and(|r| r >= LARGE_ROWS)
                || bytes.is_some_and(|b| b >= LARGE_BYTES))
    }

    /// What of `effects` to say: the costs of time only for a large table,
    /// what is lost or refused whatever the size.
    pub fn costs(&self, effects: impl IntoIterator<Item = Effect>) -> Vec<Effect> {
        let large = self.large();
        let cost = |e: &Effect| {
            matches!(
                e,
                Effect::RewritesTable { .. } | Effect::CopiesTable { .. } | Effect::ReadsTable { .. } | Effect::BlocksWrites
            )
        };
        effects.into_iter().filter(|e| large || !cost(e)).collect()
    }

    pub fn size(&self) -> Option<i64> {
        self.draft.base.size_bytes
    }

    pub fn reads_table(&self) -> Effect {
        Effect::ReadsTable { size_bytes: self.size() }
    }

    /// What dropping the columns takes along without a line of its own, and
    /// what will make the server refuse.
    pub fn dependents(&self) -> (Vec<Change>, Vec<Effect>) {
        let (mut along, mut refused) = (Vec::new(), Vec::new());
        let dropped: Vec<String> = self.dropped.iter().map(ColumnDiff::name).collect();
        for d in &self.draft.base.limits.dependents {
            // A key that has its own statement is gone before the column.
            if !dropped.contains(&d.column) || self.key_drops.iter().any(|k| k.name == d.name) {
                continue;
            }
            let (column, kind, name) = (d.column.clone(), d.kind, d.name.clone());
            if d.refuses {
                if !(kind == DependentKind::GeneratedColumn && dropped.contains(&name)) {
                    refused.push(Effect::WillBeRefused { column, kind, name });
                }
            } else {
                along.push(Change::DropDependent { column, kind, name });
            }
        }
        (along, refused)
    }

    /// The table a foreign key step adds a key to that the user may not point
    /// at.
    fn unreferenced(&self, step: &AlterStep) -> Option<String> {
        step.lines.iter().find_map(|line| {
            let DraftLine::Key(id) = line else { return None };
            let KeyKind::Foreign(f) = &self.draft.key(*id)?.value.kind else { return None };
            let added = step.changes.iter().any(|c| matches!(c, Change::AddKey { .. } | Change::CreateTable { .. }));
            let barred = self.draft.base.limits.no_references.iter().any(|(s, t)| *s == f.schema && *t == f.table);
            (added && barred).then(|| format!("REFERENCES on {}.{}", f.schema, f.table))
        })
    }

    /// Puts on each step the privilege the user lacks for it.
    pub fn mark_lacks(&self, steps: &mut [AlterStep]) {
        let limits = &self.draft.base.limits;
        for step in steps {
            step.lacks = self.unreferenced(step);
            if step.lacks.is_some() || self.draft.new_table {
                continue;
            }
            step.lacks = step.changes.iter().find_map(|change| match change {
                // PostgreSQL's unique and primary key build an index too.
                Change::AddKey { role: KeyRole::Primary | KeyRole::Unique, .. } if self.engine() == Engine::Postgres => {
                    limits.no_index.clone()
                }
                Change::AddKey { role: KeyRole::Index, .. } => limits.no_index.clone(),
                Change::RenameTable { .. } => limits.no_rename.clone(),
                Change::DropColumn { .. } => limits.no_drop_column.clone(),
                _ => None,
            });
        }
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

/// The length in `varchar(20)`, `VARCHAR2(100 CHAR)`, `character(3)`.
pub(crate) fn text_length(type_sql: &str) -> Option<u32> {
    let t = type_sql.to_ascii_lowercase();
    if !t.contains("char") {
        return None;
    }
    let inside = t.split_once('(')?.1;
    inside.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

/// Precision and scale of an exact number type (`numeric(10,2)`, `NUMBER`); a
/// scale of `None` is any.
pub(crate) fn digits(type_sql: &str) -> Option<(i32, Option<i32>)> {
    let t: String = type_sql.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_uppercase();
    let (base, rest) = t.split_once('(').map_or((t.as_str(), None), |(b, r)| (b, r.split_once(')').map(|(r, _)| r)));
    match base {
        "INTEGER" | "INT" | "SMALLINT" => Some((38, Some(0))),
        "NUMBER" | "NUMERIC" | "DECIMAL" => {
            let Some(rest) = rest else { return Some((38, None)) };
            let (precision, scale) = rest.split_once(',').unwrap_or((rest, "0"));
            let precision = if precision == "*" { 38 } else { precision.parse().ok()? };
            Some((precision, Some(scale.parse().ok()?)))
        }
        _ => None,
    }
}

/// A statement under construction.
pub(crate) fn step(sql: String, changes: Vec<Change>, lines: Vec<DraftLine>, effects: Vec<Effect>) -> AlterStep {
    AlterStep { sql, changes, lines, effects, unbounded_wait: false, lacks: None }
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
        // How many kept lines want each name, and which lines the server has
        // under it.
        let folded = |name: &str| if engine == Engine::MySql { name.to_lowercase() } else { name.to_string() };
        let mut wanted: HashMap<String, usize> = HashMap::new();
        for c in &kept {
            *wanted.entry(folded(&c.value.name)).or_default() += 1;
        }
        let held: HashMap<String, LineId> =
            self.columns.iter().filter_map(|c| Some((folded(c.from.as_deref()?), c.id))).collect();
        let server: HashMap<&str, &SchemaColumn> = self.base.columns.iter().map(|c| (c.name.as_str(), c)).collect();
        for c in &kept {
            let line = DraftLine::Column(c.id);
            let name = &c.value.name;
            if name.trim().is_empty() {
                add(line, ProblemWhat::NameMissing);
            } else {
                // Another line's name, or a name the server still holds when
                // this statement runs (a column renamed or dropped later).
                let changed = c.from.as_deref() != Some(name.as_str());
                let key = folded(name);
                let taken = changed && (wanted.get(&key).is_some_and(|&n| n > 1) || held.get(&key).is_some_and(|&id| id != c.id));
                if taken {
                    add(line, ProblemWhat::NameTaken);
                }
            }
            if c.value.type_sql.trim().is_empty() {
                add(line, ProblemWhat::TypeMissing);
            }
            let was = c.from.as_deref().and_then(|n| server.get(n));
            let gains_identity = c.value.identity.is_some() && was.is_some_and(|w| w.identity.is_none());
            if engine == Engine::Oracle && gains_identity {
                add(line, ProblemWhat::IdentityNotAdded);
            }
            if self.base.limits.read_only_table && was.is_some_and(|w| w.name != *name) {
                add(line, ProblemWhat::TableReadOnly);
            }
        }
        if self.base.limits.read_only_table && !self.new_table {
            if self.name != self.base.name {
                add(DraftLine::Table, ProblemWhat::TableReadOnly);
            }
            for c in self.columns.iter().filter(|c| c.dropped) {
                add(DraftLine::Column(c.id), ProblemWhat::TableReadOnly);
            }
        }
        let keys: Vec<&KeyLine> = self.keys.iter().filter(|k| !k.dropped).collect();
        for k in &keys {
            let line = DraftLine::Key(k.id);
            // A key that would lose a column: said, never made without it.
            let lost: Vec<String> = self
                .columns
                .iter()
                .filter(|c| c.dropped)
                .filter(|c| {
                    k.value.columns.iter().any(|x| x.column == c.id)
                        || c.from.as_deref().is_some_and(|n| self.hangs_on(n, k))
                })
                .map(|c| c.value.name.clone())
                .collect();
            if !lost.is_empty() {
                for column in lost {
                    add(line, ProblemWhat::ColumnDropped { column });
                }
                continue;
            }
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
