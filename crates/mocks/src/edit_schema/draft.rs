//! The draft behind the usable state of board `edit-schema`: a table, what the
//! server has of it, the statements that make one into the other, and which of
//! them would be refused. Only what it takes to judge the page by hand:
//! PostgreSQL, one table, a few facts about its rows.
//!
//! Not here: the page and its keys (`live`), and the real page's SQL and
//! rules, which docs/PHASE35.md gives to the db and schema crates.

use std::ops::Range;

use jnana_db::sql::quote_ident_standard as named;
use jnana_ui::system::{DiffKind, Tone};

use super::{ORDERS, TABLE_COMMENT};

/// The cells of a column's line.
pub(super) const KEY: usize = 0;
pub(super) const NAME: usize = 1;
pub(super) const KIND: usize = 2;
pub(super) const NOT_NULL: usize = 3;
pub(super) const DEFAULT: usize = 4;
pub(super) const TARGET: usize = 5;
pub(super) const COMMENT: usize = 6;

/// What ON DELETE does, in words with the server's own, and its clause.
pub(super) const RULES: [(&str, &str, &str); 3] =
    [("refuse", "refuse", ""), ("delete too (CASCADE)", "delete too", " ON DELETE CASCADE"), ("set to nothing (SET NULL)", "set to nothing", " ON DELETE SET NULL")];

/// Columns a key can point to, of the schema's other tables.
pub(super) const TARGETS: [(&str, &str, &str); 7] = [
    ("customers.id", "bigint", "primary key"),
    ("couriers.id", "bigint", "primary key"),
    ("courier_contracts.id", "bigint", "primary key"),
    ("products.id", "bigint", "primary key"),
    ("courier_zones.code", "text", "unique"),
    ("customers.email", "text", "unique"),
    ("currencies.code", "char(3)", "primary key"),
];

/// Columns with empty values, and in how many rows.
const EMPTY: [(&str, &str); 4] = [("shipped_at", "1,904"), ("courier_id", "2,310"), ("note", "212"), ("legacy_ref", "44,689")];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Sheet {
    /// The table's name and comment.
    Title,
    Columns,
    /// Indexes and other keys, then the foreign keys while they are shown.
    Keys,
}

/// A cell: its sheet, line and heading.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct At {
    pub sheet: Sheet,
    pub row: usize,
    pub cell: usize,
}

pub(super) fn at(sheet: Sheet, row: usize, cell: usize) -> At {
    At { sheet, row, cell }
}

#[derive(Clone, PartialEq)]
pub(super) struct Col {
    pub uid: usize,
    /// By the cells' numbers; the two marks are empty.
    pub text: [String; 7],
    pub not_null: bool,
    /// The server has it.
    pub was: bool,
    pub dropped: bool,
    /// The user chose the type.
    pub chosen: bool,
    /// Which of [`RULES`] its foreign key has, and its name if it was given
    /// one.
    pub rule: usize,
    pub key_name: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Primary,
    Unique,
    Index,
    Check,
}

impl Kind {
    pub(super) fn word(self) -> &'static str {
        match self {
            Kind::Primary => "Primary key",
            Kind::Unique => "Unique",
            Kind::Index => "Index",
            Kind::Check => "Check",
        }
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct Key {
    pub uid: usize,
    pub kind: Kind,
    /// Its columns, by their uid.
    pub over: Vec<usize>,
    pub condition: String,
    /// Empty: made from its columns.
    pub name: String,
    pub was: bool,
    pub dropped: bool,
}

#[derive(Clone, PartialEq)]
pub(super) struct Draft {
    pub name: String,
    pub comment: String,
    pub cols: Vec<Col>,
    pub keys: Vec<Key>,
    next: usize,
}

/// One change in words, the cell it was made in and its part of the SQL.
pub(super) struct Does {
    pub kind: DiffKind,
    pub words: String,
    pub at: At,
    pub clause: Range<usize>,
}

pub(super) struct Statement {
    pub sql: String,
    pub does: Vec<Does>,
    pub warns: Vec<(Tone, String)>,
    pub refusal: Option<Refusal>,
}

/// What the server will refuse: the cell, why, and the server's words.
#[derive(Clone)]
pub(super) struct Refusal {
    pub at: At,
    pub why: String,
    pub server: String,
    /// The rows in the way can be shown.
    pub rows: bool,
}

impl Statement {
    /// One change, which is all of it.
    fn one(sql: String, kind: DiffKind, words: String, at: At) -> Self {
        let clause = 0..sql.len();
        Self { sql, does: vec![Does { kind, words, at, clause }], warns: Vec::new(), refusal: None }
    }

    fn warns(mut self, tone: Tone, words: impl Into<String>) -> Self {
        self.warns.push((tone, words.into()));
        self
    }
}

fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// `table.column` as the schema's `table (column)`.
fn referred(target: &str) -> String {
    match target.rsplit_once('.') {
        Some((table, column)) => format!("public.{} ({})", named(table), named(column)),
        None => target.to_string(),
    }
}

/// "numeric(10,2) not null default 0" as its type, whether it says NOT NULL,
/// and its default.
pub(super) fn split_type(text: &str) -> (String, bool, Option<String>) {
    let low = text.to_ascii_lowercase();
    let (not_null, default) = (low.find(" not null"), low.find(" default "));
    let end = [not_null, default].into_iter().flatten().min().unwrap_or(text.len());
    let value = default.map(|from| {
        let to = not_null.filter(|not_null| *not_null > from).unwrap_or(text.len());
        text[from + " default ".len()..to].trim().to_string()
    });
    (text[..end].trim().to_string(), not_null.is_some(), value)
}

impl Draft {
    /// The table as the server has it.
    pub(super) fn orders() -> Self {
        let col = |(uid, (name, kind, not_null, default, target, comment)): (usize, super::Col)| Col {
            uid,
            text: ["", name, kind, "", default, target, comment].map(String::from),
            not_null,
            was: true,
            dropped: false,
            chosen: true,
            rule: 0,
            key_name: if target.is_empty() { String::new() } else { format!("orders_{name}_fkey") },
        };
        let cols: Vec<Col> = ORDERS.into_iter().enumerate().map(col).collect();
        let over = |name: &str| cols.iter().filter(|col| col.text[NAME] == name).map(|col| col.uid).collect::<Vec<_>>();
        let key = |uid: usize, kind: Kind, column: &str, name: &str, condition: &str| Key {
            uid,
            kind,
            over: over(column),
            condition: condition.into(),
            name: name.into(),
            was: true,
            dropped: false,
        };
        let keys = vec![
            key(100, Kind::Primary, "id", "orders_pkey", ""),
            key(101, Kind::Index, "placed_at", "orders_placed_at_idx", ""),
            key(102, Kind::Check, "total", "orders_total_check", "total >= 0"),
        ];
        Self { name: "orders".into(), comment: TABLE_COMMENT.into(), cols, keys, next: 200 }
    }

    pub(super) fn add_column(&mut self) -> usize {
        self.next += 1;
        let col = Col {
            uid: self.next,
            text: ["", "", "text", "", "", "", ""].map(String::from),
            not_null: false,
            was: false,
            dropped: false,
            chosen: false,
            rule: 0,
            key_name: String::new(),
        };
        self.cols.push(col);
        self.cols.len() - 1
    }

    pub(super) fn add_key(&mut self, kind: Kind, over: Vec<usize>) -> usize {
        self.next += 1;
        self.keys.push(Key { uid: self.next, kind, over, condition: String::new(), name: String::new(), was: false, dropped: false });
        self.keys.len() - 1
    }

    pub(super) fn col(&self, uid: usize) -> Option<&Col> {
        self.cols.iter().find(|col| col.uid == uid)
    }

    pub(super) fn col_name(&self, uid: usize) -> &str {
        self.col(uid).map(|col| col.text[NAME].as_str()).unwrap_or_default()
    }

    /// The columns called so in "a, b", or the one that isn't there.
    pub(super) fn columns_named(&self, text: &str) -> Result<Vec<usize>, String> {
        let one = |name: &str| self.cols.iter().find(|col| !col.dropped && col.text[NAME].eq_ignore_ascii_case(name)).map(|col| col.uid).ok_or_else(|| name.to_string());
        text.split(',').map(str::trim).filter(|name| !name.is_empty()).map(one).collect()
    }

    /// Whether the column is in the primary key.
    pub(super) fn is_primary(&self, uid: usize) -> bool {
        self.keys.iter().any(|key| key.kind == Kind::Primary && !key.dropped && key.over.contains(&uid))
    }

    /// Whether the key goes, by itself or with one of its columns.
    pub(super) fn is_gone(&self, key: &Key) -> bool {
        key.dropped || key.over.iter().any(|uid| self.col(*uid).is_none_or(|col| col.dropped))
    }

    pub(super) fn over(&self, key: &Key) -> String {
        key.over.iter().map(|uid| self.col_name(*uid)).collect::<Vec<_>>().join(", ")
    }

    /// The key's name as the server would make it, unless it has one.
    pub(super) fn key_name(&self, key: &Key) -> String {
        if !key.name.is_empty() {
            return key.name.clone();
        }
        let over: String = key.over.iter().map(|uid| format!("_{}", self.col_name(*uid))).collect();
        match key.kind {
            Kind::Primary => format!("{}_pkey", self.name),
            Kind::Unique => format!("{}{over}_key", self.name),
            Kind::Index => format!("{}{over}_idx", self.name),
            Kind::Check => format!("{}_check", self.name),
        }
    }

    pub(super) fn foreign_name(&self, col: &Col) -> String {
        if col.key_name.is_empty() { format!("{}_{}_fkey", self.name, col.text[NAME]) } else { col.key_name.clone() }
    }

    /// The check's condition, with its column's name as it is now.
    pub(super) fn condition(&self, base: &Draft, key: &Key) -> String {
        key.over.iter().fold(key.condition.clone(), |condition, uid| match base.col(*uid) {
            Some(old) if key.was => condition.replace(&old.text[NAME], self.col_name(*uid)),
            _ => condition,
        })
    }

    /// What the column points to, with what happens on a delete where that is
    /// more than refusing it.
    pub(super) fn points_to(col: &Col) -> String {
        match col.text[TARGET].as_str() {
            "" => String::new(),
            target if col.rule == 0 => target.to_string(),
            target => format!("{target}, {}", RULES[col.rule].1),
        }
    }

    /// The lines of the columns whose foreign keys the lower sheet can show.
    pub(super) fn foreign(&self) -> Vec<usize> {
        self.cols.iter().enumerate().filter(|(_, col)| !col.dropped && !col.text[TARGET].is_empty()).map(|(row, _)| row).collect()
    }

    /// The table once all of it has run.
    pub(super) fn applied(&self) -> Draft {
        let mut done = self.clone();
        let names: Vec<String> = done.keys.iter().map(|key| self.key_name(key)).collect();
        for (key, name) in done.keys.iter_mut().zip(names) {
            (key.name, key.was) = (name, true);
        }
        done.keys = done.keys.iter().filter(|key| !self.is_gone(key)).cloned().collect();
        done.cols.retain(|col| !col.dropped);
        for col in &mut done.cols {
            (col.was, col.chosen) = (true, true);
            if !col.text[TARGET].is_empty() {
                col.key_name = self.foreign_name(col);
            }
        }
        done
    }

    /// What the server will refuse, as far as it is known here.
    pub(super) fn refusals(&self, base: &Draft) -> Vec<Refusal> {
        let mut found = Vec::new();
        for (row, col) in self.cols.iter().enumerate().filter(|(_, col)| !col.dropped && !col.text[NAME].is_empty()) {
            let (name, here) = (&col.text[NAME], |cell| at(Sheet::Columns, row, cell));
            let nulls = || format!("column \"{name}\" of relation \"{}\" contains null values", self.name);
            match base.col(col.uid) {
                None if col.not_null && col.text[DEFAULT].is_empty() => found.push(Refusal {
                    at: here(DEFAULT),
                    why: format!("{} has rows: give {name} a default, or this will be refused.", base.name),
                    server: nulls(),
                    rows: false,
                }),
                Some(old) if col.not_null && !old.not_null => {
                    if let Some((_, rows)) = EMPTY.iter().find(|(empty, _)| *empty == old.text[NAME]) {
                        found.push(Refusal { at: here(NOT_NULL), why: format!("{rows} rows have no {name}, so this will be refused."), server: nulls(), rows: true });
                    }
                }
                _ => {}
            }
            let text = |kind: &str| kind == "text" || kind.starts_with("varchar") || kind.starts_with("char");
            let (kind, target) = (&col.text[KIND], &col.text[TARGET]);
            let new = base.col(col.uid).is_none_or(|old| old.text[TARGET] != *target);
            if let Some((_, to, _)) = TARGETS.iter().find(|(column, ..)| column == target).filter(|_| new)
                && to != kind
                && !(text(to) && text(kind))
            {
                found.push(Refusal {
                    at: here(TARGET),
                    why: format!("{target} is {to} and {name} is {kind}, so this will be refused."),
                    server: format!("foreign key constraint \"{}\" cannot be implemented", self.foreign_name(col)),
                    rows: false,
                });
            }
        }
        found
    }

    /// The statements that make `base` into this: what must go first, renames,
    /// the other changes in one, new keys, comments, and what deletes values
    /// last.
    pub(super) fn statements(&self, base: &Draft) -> Vec<Statement> {
        let table = format!("public.{}", named(&self.name));
        let alter = |clause: &str| format!("ALTER TABLE {table}\n  {clause};");
        let (mut first, mut renames, mut keys, mut comments, mut drops) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut all: Vec<(String, DiffKind, String, At)> = Vec::new();

        if self.name != base.name {
            let sql = format!("ALTER TABLE public.{}\n  RENAME TO {};", named(&base.name), named(&self.name));
            first.push(Statement::one(sql, DiffKind::Edit, format!("Rename {} to {}", base.name, self.name), at(Sheet::Title, 0, 0)));
        }
        if self.comment != base.comment {
            let value = if self.comment.is_empty() { "NULL".to_string() } else { quoted(&self.comment) };
            comments.push(Statement::one(format!("COMMENT ON TABLE {table}\n  IS {value};"), DiffKind::Edit, "Change the table’s comment".into(), at(Sheet::Title, 0, 1)));
        }

        for (row, col) in self.cols.iter().enumerate().filter(|(_, col)| !col.text[NAME].is_empty()) {
            let (name, sql_name, here) = (&col.text[NAME], named(&col.text[NAME]), |cell| at(Sheet::Columns, row, cell));
            let old = base.col(col.uid);
            if col.dropped {
                let mut step = Statement::one(alter(&format!("DROP COLUMN {sql_name}")), DiffKind::Delete, format!("Drop {name}"), here(NAME))
                    .warns(Tone::Danger, "Deletes its values in about 48,200 rows. After COMMIT they can't be brought back.");
                if base.is_primary(col.uid) {
                    step = step.warns(Tone::Danger, "The primary key goes with it. Without one, rows of this table can't be edited in Jnana.");
                }
                drops.push(step);
                continue;
            }
            let before = |cell: usize| old.map(|old| old.text[cell].as_str()).unwrap_or_default();
            let differs = |cell: usize| before(cell) != col.text[cell];
            match old {
                None => {
                    let default = if col.text[DEFAULT].is_empty() { String::new() } else { format!(" DEFAULT {}", col.text[DEFAULT]) };
                    let not_null = if col.not_null { " NOT NULL" } else { "" };
                    all.push((format!("ADD COLUMN {sql_name} {}{not_null}{default}", col.text[KIND]), DiffKind::Insert, format!("Add {name}"), here(NAME)));
                }
                Some(old) => {
                    if differs(NAME) {
                        let from = before(NAME);
                        let sql = alter(&format!("RENAME COLUMN {} TO {sql_name}", named(from)));
                        renames.push(Statement::one(sql, DiffKind::Edit, format!("Rename {from} to {name}"), here(NAME)));
                    }
                    let mut set = |cell: usize, clause: String, words: String| all.push((format!("ALTER COLUMN {sql_name} {clause}"), DiffKind::Edit, words, here(cell)));
                    if differs(KIND) {
                        set(KIND, format!("TYPE {}", col.text[KIND]), format!("Change {name} from {} to {}", before(KIND), col.text[KIND]));
                    }
                    if old.not_null != col.not_null {
                        let (clause, words) = if col.not_null { ("SET", "Require a value in") } else { ("DROP", "Allow no value in") };
                        set(NOT_NULL, format!("{clause} NOT NULL"), format!("{words} {name}"));
                    }
                    if differs(DEFAULT) {
                        match col.text[DEFAULT].as_str() {
                            "" => set(DEFAULT, "DROP DEFAULT".into(), format!("Remove the default of {name}")),
                            value => set(DEFAULT, format!("SET DEFAULT {value}"), format!("Set the default of {name} to {value}")),
                        }
                    }
                }
            }
            let (from, to) = (before(TARGET), col.text[TARGET].as_str());
            let old_rule = old.map_or(0, |old| old.rule);
            if from != to || (!to.is_empty() && old_rule != col.rule) {
                if let Some(old) = old.filter(|_| !from.is_empty()) {
                    let sql = alter(&format!("DROP CONSTRAINT {}", named(&base.foreign_name(old))));
                    first.push(Statement::one(sql, DiffKind::Delete, format!("Stop pointing {name} to {from}"), here(TARGET)));
                }
                if !to.is_empty() {
                    let called = if col.key_name.is_empty() { String::new() } else { format!("CONSTRAINT {} ", named(&col.key_name)) };
                    let sql = alter(&format!("ADD {called}FOREIGN KEY ({sql_name})\n  REFERENCES {}{}", referred(to), RULES[col.rule].2));
                    let rule = if col.rule == 0 { String::new() } else { format!(", {}", RULES[col.rule].1) };
                    keys.push(Statement::one(sql, DiffKind::Insert, format!("Point {name} to {to}{rule}"), here(TARGET)));
                }
            } else if let Some(old) = old.filter(|old| !to.is_empty() && old.key_name != col.key_name) {
                let (from, to) = (base.foreign_name(old), self.foreign_name(col));
                let sql = alter(&format!("RENAME CONSTRAINT {} TO {}", named(&from), named(&to)));
                renames.push(Statement::one(sql, DiffKind::Edit, format!("Rename {from} to {to}"), here(TARGET)));
            }
            if differs(COMMENT) {
                let value = if col.text[COMMENT].is_empty() { "NULL".to_string() } else { quoted(&col.text[COMMENT]) };
                let sql = format!("COMMENT ON COLUMN {table}.{sql_name}\n  IS {value};");
                comments.push(Statement::one(sql, DiffKind::Edit, format!("Change the comment of {name}"), here(COMMENT)));
            }
        }

        for (row, key) in self.keys.iter().enumerate() {
            let here = |cell| at(Sheet::Keys, row, cell);
            let old = base.keys.iter().find(|old| old.uid == key.uid);
            // One that goes with its column is no statement of its own.
            if self.is_gone(key) && !key.dropped {
                continue;
            }
            let word = key.kind.word().to_lowercase();
            let drop = |name: &str| match key.kind {
                Kind::Index => format!("DROP INDEX public.{};", named(name)),
                _ => alter(&format!("DROP CONSTRAINT {}", named(name))),
            };
            let changed = old.is_some_and(|old| old.over != key.over || old.condition != key.condition);
            if let Some(old) = old
                && (key.dropped || changed)
            {
                let step = Statement::one(drop(&old.name), DiffKind::Delete, format!("Drop {word} {}", old.name), here(0));
                let bare = key.kind == Kind::Primary && (key.dropped || key.over.is_empty());
                first.push(if bare { step.warns(Tone::Danger, "Without a primary key, rows of this table can't be edited in Jnana.") } else { step });
            }
            let name = self.key_name(key);
            if key.dropped || (key.over.is_empty() && key.condition.is_empty()) {
                continue;
            }
            if old.is_none() || changed {
                let over = key.over.iter().map(|uid| named(self.col_name(*uid)).to_string()).collect::<Vec<_>>().join(", ");
                let (sql, words) = match key.kind {
                    Kind::Index => (format!("CREATE INDEX {}\n  ON {table} ({over});", named(&name)), format!("Index {}", self.over(key))),
                    Kind::Unique => (alter(&format!("ADD CONSTRAINT {} UNIQUE ({over})", named(&name))), format!("Allow each {} once", self.over(key))),
                    Kind::Primary => (alter(&format!("ADD CONSTRAINT {} PRIMARY KEY ({over})", named(&name))), format!("Make {} the primary key", self.over(key))),
                    Kind::Check => (alter(&format!("ADD CONSTRAINT {} CHECK ({})", named(&name), key.condition)), format!("Check {}", key.condition)),
                };
                keys.push(Statement::one(sql, DiffKind::Insert, words, here(1)));
            } else if let Some(old) = old.filter(|old| old.name != name) {
                let sql = match key.kind {
                    Kind::Index => format!("ALTER INDEX public.{}\n  RENAME TO {};", named(&old.name), named(&name)),
                    _ => alter(&format!("RENAME CONSTRAINT {} TO {}", named(&old.name), named(&name))),
                };
                renames.push(Statement::one(sql, DiffKind::Edit, format!("Rename {} to {name}", old.name), here(2)));
            }
        }

        let mut made = first;
        made.extend(renames);
        if !all.is_empty() {
            let mut sql = format!("ALTER TABLE {table}");
            let mut does = Vec::new();
            for (n, (clause, kind, words, at)) in all.into_iter().enumerate() {
                sql.push_str(if n == 0 { "\n  " } else { ",\n  " });
                let start = sql.len();
                sql.push_str(&clause);
                does.push(Does { kind, words, at, clause: start..sql.len() });
            }
            sql.push(';');
            made.push(Statement { sql, does, warns: Vec::new(), refusal: None });
        }
        made.extend(keys);
        made.extend(comments);
        made.extend(drops);
        for refusal in self.refusals(base) {
            // The one that makes the change, else the one that adds its line.
            let (here, name) = (refusal.at, at(Sheet::Columns, refusal.at.row, NAME));
            let made_here = made.iter().position(|step| step.does.iter().any(|does| does.at == here));
            let adds = || made.iter().position(|step| step.does.iter().any(|does| does.at == name && does.kind == DiffKind::Insert));
            if let Some(step) = made_here.or_else(adds) {
                made[step].refusal = Some(refusal);
            }
        }
        made
    }
}
