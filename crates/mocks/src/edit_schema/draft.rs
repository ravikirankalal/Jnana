//! The draft behind the usable state of board `edit-schema`: a table, what the
//! server has of it, the statements that make one into the other, and which of
//! them would be refused. Only what it takes to judge the page by hand:
//! PostgreSQL, one table, a few facts about its rows.
//!
//! Not here: the page and its keys (`live`), whether a column's values fit
//! another type (`fits`), and the real page's SQL and rules, which
//! docs/PHASE35.md gives to the db and schema crates.

use std::ops::Range;

use jnana_db::sql::quote_ident_standard as named;
use jnana_ui::system::{DiffKind, Tone};

use super::fits::{Fit, fit};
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

/// How an index is kept, and what each is for.
pub(super) const METHODS: [(&str, &str); 5] =
    [("btree", "equal, less, sorted"), ("hash", "equal only"), ("gin", "inside JSON and arrays"), ("gist", "ranges and places"), ("brin", "very large, in order")];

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
pub(super) enum Kind {
    /// Said at its columns alone.
    Primary,
    Foreign,
    Index,
    Unique,
    Check,
}

/// The tabs under the columns, in their order.
pub(super) const TABS: [Kind; 4] = [Kind::Foreign, Kind::Index, Kind::Unique, Kind::Check];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Sheet {
    /// The table's name and comment.
    Title,
    Columns,
    /// The keys of one kind, in its tab.
    Keys(Kind),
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
    /// By the cells' numbers; the marks and the target are the keys'.
    pub text: [String; 7],
    pub not_null: bool,
    /// The server has it.
    pub was: bool,
    pub dropped: bool,
    /// The user chose the type.
    pub chosen: bool,
}

#[derive(Clone, PartialEq)]
pub(super) struct Key {
    pub uid: usize,
    pub kind: Kind,
    /// Its columns, by their uid.
    pub over: Vec<usize>,
    /// A foreign key's column pointed to, and which of [`RULES`] it has.
    pub target: String,
    pub rule: usize,
    /// How an index is kept: one of [`METHODS`].
    pub method: usize,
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

/// One change in words, the cell it was made in (a foreign key's column shows
/// it too) and its part of the SQL.
pub(super) struct Does {
    pub kind: DiffKind,
    pub words: String,
    pub at: At,
    pub twin: Option<At>,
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
    pub twin: Option<At>,
    pub why: String,
    pub server: String,
    /// The rows in the way can be shown.
    pub rows: bool,
}

impl Statement {
    /// One change, which is all of it.
    fn one(sql: String, kind: DiffKind, words: String, at: At) -> Self {
        let clause = 0..sql.len();
        Self { sql, does: vec![Does { kind, words, at, twin: None, clause }], warns: Vec::new(), refusal: None }
    }

    fn warns(mut self, tone: Tone, words: impl Into<String>) -> Self {
        self.warns.push((tone, words.into()));
        self
    }

    fn also_at(mut self, twin: Option<At>) -> Self {
        self.does.iter_mut().for_each(|does| does.twin = twin);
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
        let col = |(uid, (name, kind, not_null, default, _, comment)): (usize, super::Col)| Col {
            uid,
            text: ["", name, kind, "", default, "", comment].map(String::from),
            not_null,
            was: true,
            dropped: false,
            chosen: true,
        };
        let mut table = Self { name: "orders".into(), comment: TABLE_COMMENT.into(), cols: ORDERS.into_iter().enumerate().map(col).collect(), keys: Vec::new(), next: 100 };
        let columns = [("id", Kind::Primary, "orders_pkey"), ("customer_id", Kind::Foreign, "orders_customer_id_fkey"), ("placed_at", Kind::Index, "orders_placed_at_idx"), ("total", Kind::Check, "orders_total_check")];
        for (column, kind, name) in columns {
            let over = table.columns_named(column).unwrap_or_default();
            let key = table.add_key(kind, over);
            let key = &mut table.keys[key];
            (key.name, key.was) = (name.into(), true);
            match kind {
                Kind::Foreign => key.target = "customers.id".into(),
                Kind::Check => key.condition = "total >= 0".into(),
                _ => {}
            }
        }
        table
    }

    pub(super) fn add_column(&mut self) -> usize {
        self.next += 1;
        let text = ["", "", "text", "", "", "", ""].map(String::from);
        self.cols.push(Col { uid: self.next, text, not_null: false, was: false, dropped: false, chosen: false });
        self.cols.len() - 1
    }

    /// Adds a key, and gives its place among all of them.
    pub(super) fn add_key(&mut self, kind: Kind, over: Vec<usize>) -> usize {
        self.next += 1;
        self.keys.push(Key { uid: self.next, kind, over, target: String::new(), rule: 0, method: 0, condition: String::new(), name: String::new(), was: false, dropped: false });
        self.keys.len() - 1
    }

    pub(super) fn col(&self, uid: usize) -> Option<&Col> {
        self.cols.iter().find(|col| col.uid == uid)
    }

    pub(super) fn key(&self, uid: usize) -> Option<&Key> {
        self.keys.iter().find(|key| key.uid == uid)
    }

    /// The places among all keys of one kind's, in the order of its tab.
    pub(super) fn of(&self, kind: Kind) -> Vec<usize> {
        self.keys.iter().enumerate().filter(|(_, key)| key.kind == kind).map(|(place, _)| place).collect()
    }

    /// The cell `cell` of the key at `place`.
    pub(super) fn key_at(&self, place: usize, cell: usize) -> At {
        let kind = self.keys[place].kind;
        at(Sheet::Keys(kind), self.of(kind).iter().position(|other| *other == place).unwrap_or_default(), cell)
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

    /// The foreign key over this column alone, which "Points to" is about.
    pub(super) fn foreign(&self, uid: usize) -> Option<&Key> {
        self.keys.iter().find(|key| key.kind == Kind::Foreign && !key.dropped && key.over == [uid])
    }

    /// What any foreign key it is part of points to.
    pub(super) fn leads_to(&self, uid: usize) -> String {
        let key = self.keys.iter().find(|key| key.kind == Kind::Foreign && !self.is_gone(key) && key.over.contains(&uid));
        key.map(|key| key.target.clone()).unwrap_or_default()
    }

    /// Points the column to `target`, "" for nowhere.
    pub(super) fn point(&mut self, uid: usize, target: &str) {
        let place = self.keys.iter().position(|key| key.kind == Kind::Foreign && key.over == [uid]);
        match (place, target) {
            (None, "") => {}
            (Some(place), "") if self.keys[place].was => self.keys[place].dropped = true,
            (Some(place), "") => _ = self.keys.remove(place),
            (Some(place), target) => (self.keys[place].target, self.keys[place].dropped) = (target.into(), false),
            (None, target) => {
                let place = self.add_key(Kind::Foreign, vec![uid]);
                self.keys[place].target = target.into();
            }
        }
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
            Kind::Foreign => format!("{}{over}_fkey", self.name),
            Kind::Unique => format!("{}{over}_key", self.name),
            Kind::Index => format!("{}{over}_idx", self.name),
            Kind::Check => format!("{}_check", self.name),
        }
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
    pub(super) fn points_to(&self, uid: usize) -> String {
        match self.foreign(uid) {
            None => String::new(),
            Some(key) if key.rule == 0 => key.target.clone(),
            Some(key) => format!("{}, {}", key.target, RULES[key.rule].1),
        }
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
        }
        done
    }

    /// What the server will refuse, as far as it is known here.
    pub(super) fn refusals(&self, base: &Draft) -> Vec<Refusal> {
        let mut found = Vec::new();
        for (row, col) in self.cols.iter().enumerate().filter(|(_, col)| !col.dropped && !col.text[NAME].is_empty()) {
            let (name, kind, here) = (&col.text[NAME], &col.text[KIND], |cell| at(Sheet::Columns, row, cell));
            let nulls = || format!("column \"{name}\" of relation \"{}\" contains null values", self.name);
            match base.col(col.uid) {
                None if col.not_null && col.text[DEFAULT].is_empty() => found.push(Refusal {
                    at: here(DEFAULT),
                    twin: None,
                    why: format!("{} has rows: give {name} a default, or this will be refused.", base.name),
                    server: nulls(),
                    rows: false,
                }),
                Some(old) if col.not_null && !old.not_null => {
                    if let Some((_, rows)) = EMPTY.iter().find(|(empty, _)| *empty == old.text[NAME]) {
                        let why = format!("{rows} rows have no {name}, so this will be refused.");
                        found.push(Refusal { at: here(NOT_NULL), twin: None, why, server: nulls(), rows: true });
                    }
                }
                _ => {}
            }
            if let Some(old) = base.col(col.uid)
                && let Fit::Cannot(_) = fit(&old.text[KIND], kind)
            {
                found.push(Refusal {
                    at: here(KIND),
                    twin: None,
                    why: format!("PostgreSQL can't turn {} into {kind} by itself: it needs a USING, so this will be refused.", old.text[KIND]),
                    server: format!("column \"{name}\" cannot be cast automatically to type {kind}"),
                    rows: false,
                });
            }
        }
        let text = |kind: &str| kind == "text" || kind.starts_with("varchar") || kind.starts_with("char");
        for (place, key) in self.keys.iter().enumerate().filter(|(_, key)| key.kind == Kind::Foreign && !self.is_gone(key) && !key.target.is_empty()) {
            if base.key(key.uid).is_some_and(|old| old.target == key.target && old.over == key.over) {
                continue;
            }
            let Some((target, to, _)) = TARGETS.iter().find(|(target, ..)| *target == key.target) else { continue };
            let server = format!("foreign key constraint \"{}\" cannot be implemented", self.key_name(key));
            let alone = if let [uid] = key.over.as_slice() { self.cols.iter().position(|col| col.uid == *uid) } else { None };
            let why = match alone.map(|row| &self.cols[row]) {
                None => format!("{target} is one column and the key has {}, so this will be refused.", key.over.len()),
                Some(col) if *to != col.text[KIND] && !(text(to) && text(&col.text[KIND])) => {
                    format!("{target} is {to} and {} is {}, so this will be refused.", col.text[NAME], col.text[KIND])
                }
                _ => continue,
            };
            let (here, twin) = (self.key_at(place, 1), alone.map(|row| at(Sheet::Columns, row, TARGET)));
            found.push(Refusal { at: twin.unwrap_or(here), twin: Some(here), why, server, rows: false });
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
        let mut costs: Vec<(Tone, String)> = Vec::new();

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
                        if let Fit::Depends(how) = fit(before(KIND), &col.text[KIND]) {
                            costs.push((Tone::Muted, format!("Values of {name}: {how}.")));
                        }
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
            if differs(COMMENT) {
                let value = if col.text[COMMENT].is_empty() { "NULL".to_string() } else { quoted(&col.text[COMMENT]) };
                let sql = format!("COMMENT ON COLUMN {table}.{sql_name}\n  IS {value};");
                comments.push(Statement::one(sql, DiffKind::Edit, format!("Change the comment of {name}"), here(COMMENT)));
            }
        }

        for (place, key) in self.keys.iter().enumerate() {
            // One that goes with its column is no statement of its own.
            if self.is_gone(key) && !key.dropped {
                continue;
            }
            let alone = if let [uid] = key.over.as_slice() { self.cols.iter().position(|col| col.uid == *uid) } else { None };
            // The primary key is said at its columns alone.
            let (here, twin) = match key.kind {
                Kind::Primary => (at(Sheet::Columns, alone.unwrap_or_default(), KEY), None),
                Kind::Foreign => (self.key_at(place, 0), alone.map(|row| at(Sheet::Columns, row, TARGET))),
                _ => (self.key_at(place, 0), None),
            };
            let (over, name) = (self.over(key), self.key_name(key));
            let old = base.key(key.uid);
            let changed = old.is_some_and(|old| old.over != key.over || old.condition != key.condition || old.target != key.target || old.rule != key.rule || old.method != key.method);
            if let Some(old) = old.filter(|_| key.dropped || changed) {
                let sql = match key.kind {
                    Kind::Index => format!("DROP INDEX public.{};", named(&old.name)),
                    _ => alter(&format!("DROP CONSTRAINT {}", named(&old.name))),
                };
                let words = match key.kind {
                    Kind::Primary => "Drop the primary key".to_string(),
                    Kind::Foreign => format!("Stop pointing {} to {}", self.over(old), old.target),
                    Kind::Index => format!("Drop index {}", old.name),
                    Kind::Unique | Kind::Check => format!("Drop {}", old.name),
                };
                let step = Statement::one(sql, DiffKind::Delete, words, here).also_at(twin);
                let bare = key.kind == Kind::Primary && key.dropped;
                first.push(if bare { step.warns(Tone::Danger, "Without a primary key, rows of this table can't be edited in Jnana.") } else { step });
            }
            let whole = match key.kind {
                Kind::Check => !key.condition.is_empty(),
                Kind::Foreign => !key.over.is_empty() && !key.target.is_empty(),
                _ => !key.over.is_empty(),
            };
            if key.dropped || !whole {
                continue;
            }
            if old.is_none() || changed {
                let columns = key.over.iter().map(|uid| named(self.col_name(*uid)).to_string()).collect::<Vec<_>>().join(", ");
                let (sql, words) = match key.kind {
                    Kind::Index => {
                        let method = if key.method == 0 { String::new() } else { format!(" USING {}", METHODS[key.method].0) };
                        (format!("CREATE INDEX {}\n  ON {table}{method} ({columns});", named(&name)), format!("Index {over}"))
                    }
                    Kind::Unique => (alter(&format!("ADD CONSTRAINT {} UNIQUE ({columns})", named(&name))), format!("Allow each {over} once")),
                    Kind::Primary => (alter(&format!("ADD CONSTRAINT {} PRIMARY KEY ({columns})", named(&name))), format!("Make {over} the primary key")),
                    Kind::Check => (alter(&format!("ADD CONSTRAINT {} CHECK ({})", named(&name), key.condition)), format!("Check {}", key.condition)),
                    Kind::Foreign => {
                        let called = if key.name.is_empty() { String::new() } else { format!("CONSTRAINT {} ", named(&key.name)) };
                        let rule = if key.rule == 0 { String::new() } else { format!(", {}", RULES[key.rule].1) };
                        let sql = format!("ADD {called}FOREIGN KEY ({columns})\n  REFERENCES {}{}", referred(&key.target), RULES[key.rule].2);
                        (alter(&sql), format!("Point {over} to {}{rule}", key.target))
                    }
                };
                keys.push(Statement::one(sql, DiffKind::Insert, words, here).also_at(twin));
            } else if let Some(old) = old.filter(|old| old.name != name) {
                let sql = match key.kind {
                    Kind::Index => format!("ALTER INDEX public.{}\n  RENAME TO {};", named(&old.name), named(&name)),
                    _ => alter(&format!("RENAME CONSTRAINT {} TO {}", named(&old.name), named(&name))),
                };
                renames.push(Statement::one(sql, DiffKind::Edit, format!("Rename {} to {name}", old.name), here));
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
                does.push(Does { kind, words, at, twin: None, clause: start..sql.len() });
            }
            sql.push(';');
            made.push(Statement { sql, does, warns: costs, refusal: None });
        }
        made.extend(keys);
        made.extend(comments);
        made.extend(drops);
        for refusal in self.refusals(base) {
            // The one that makes the change, else the one that adds its line.
            let (here, name) = (refusal.at, at(Sheet::Columns, refusal.at.row, NAME));
            let makes = |does: &Does| does.kind != DiffKind::Delete && (does.at == here || does.twin == Some(here) || refusal.twin.is_some_and(|twin| (does.at.sheet, does.at.row) == (twin.sheet, twin.row)));
            let made_here = made.iter().position(|step| step.does.iter().any(makes));
            let adds = || made.iter().position(|step| step.does.iter().any(|does| does.at == name && does.kind == DiffKind::Insert));
            if let Some(step) = made_here.or_else(adds) {
                made[step].refusal = Some(refusal);
            }
        }
        made
    }
}
