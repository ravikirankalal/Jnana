//! What the server can say before a change runs ([`DraftCheck`]): rows that
//! would be refused, values too long, rows that point nowhere, views that use
//! a column. Each is a read, as data; nothing runs by itself.
//!
//! Not here: sending them (`read`), the words the page says.

use std::time::Duration;

use super::convert::oracle_needs_empty;
use super::diff::{Diff, digits, text_length};
use super::draft::{Draft, DraftKey, DraftLine};
use super::table::{KeyKind, SchemaColumn};
use crate::Engine;

/// The longest a check may run; past it: "Not checked".
pub const CHECK_LIMIT: Duration = Duration::from_secs(3);

/// One read for one line of a draft.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DraftCheck {
    pub line: DraftLine,
    pub what: CheckWhat,
    /// The query, on the table as it is now (server names). One row with a
    /// count, or for [`CheckWhat::ViewsUsing`] one view name per row.
    pub sql: String,
    /// "Show those rows": the condition for the table tab, where rows can be
    /// shown.
    pub filter: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum CheckWhat {
    /// Rows with no value in a column that is to be not null.
    Nulls { column: String },
    /// Values longer than the new length.
    TooLong { column: String, limit: u32 },
    /// Oracle: rows with a value in a number column that is to get less
    /// precision or scale. Any such row refuses the change (ORA-01440).
    HasValues { column: String },
    /// Oracle: rows with a value in a column that is to get another kind of
    /// type. Any such row refuses the change (ORA-01439).
    TypeNeedsEmpty { column: String, from: String, to: String },
    /// Values that occur more than once, for a new unique or primary key.
    Duplicates { columns: Vec<String> },
    /// Rows that don't meet a new check.
    Failing { condition: String },
    /// Rows whose new foreign key points at nothing.
    Orphans { columns: Vec<String>, table: String },
    /// Views that use a column (or the table) to be renamed or dropped.
    ViewsUsing { column: Option<String> },
    /// A new column that is not null and has no default, and the table has a
    /// row (the count is 1, else 0). `refused`: PostgreSQL and Oracle refuse
    /// it; MySQL and MariaDB fill the rows with `0`, `''` or a zero date,
    /// except that MySQL under `NO_ZERO_DATE` refuses a date or time of day
    /// it would have to make up, and MySQL a geometry.
    NewNotNull { column: String, refused: bool },
    /// A new unique or primary key over new columns that get one value in
    /// every row, and the table has two rows or more (the count is 1, else
    /// 0): it will be refused.
    NewRepeats { columns: Vec<String> },
}

/// What a check found (`Connection::draft_check`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckAnswer {
    Count(u64),
    /// Views, qualified as the server writes them.
    Names(Vec<String>),
    /// It ran past [`CHECK_LIMIT`].
    TooSlow,
    /// The server refused it, in its words.
    Failed(String),
}

fn textual(type_sql: &str) -> bool {
    let t = type_sql.to_ascii_lowercase();
    ["char", "text", "clob"].iter().any(|k| t.contains(k))
}

/// The new limit when the column's values may not fit it.
fn shorter(was: &SchemaColumn, now: &SchemaColumn) -> Option<u32> {
    let limit = text_length(&now.type_sql)?;
    let longer_before = text_length(&was.type_sql).map_or(textual(&was.type_sql), |old| old > limit);
    longer_before.then_some(limit)
}

/// Whether the new number type holds less than the old one.
fn narrower(was: &str, now: &str) -> bool {
    let (Some(was), Some(now)) = (digits(was), digits(now)) else { return false };
    match (was, now) {
        (_, (38, None)) => false,
        // Any scale before, one scale after.
        ((_, None), _) => true,
        // Fewer digits before the point alone is refused too. Live:
        // `live_oracle_identity_kind_and_number_digits`.
        ((p, Some(s)), (q, Some(t))) => q < p || t < s || q - t < p - s,
        ((p, Some(_)), (q, None)) => q < p,
    }
}

/// Whether the server numbers the rows of a new column itself.
fn fills_itself(c: &SchemaColumn) -> bool {
    c.identity.is_some() || c.type_sql.to_ascii_lowercase().contains("serial")
}

/// The default typed, `NULL` being none.
fn given(c: &SchemaColumn) -> Option<&str> {
    c.default.as_deref().filter(|d| !d.eq_ignore_ascii_case("null"))
}

/// Whether every row of a new column gets the same value: a default that
/// isn't worked out row by row, or on MySQL the value of a column left empty
/// that may not be null.
fn one_value(engine: Engine, c: &SchemaColumn) -> bool {
    if fills_itself(c) {
        return false;
    }
    match given(c) {
        Some(default) => {
            let default = default.to_ascii_lowercase();
            !["random", "uuid", "nextval", "sys_guid", "clock_timestamp"].iter().any(|f| default.contains(f))
        }
        None => engine == Engine::MySql && !c.nullable,
    }
}

impl Draft {
    /// The checks the draft's changes call for. A line with a [`Problem`]
    /// (`crate::alter::Problem`) gives none; a new table none at all.
    pub fn checks(&self) -> Vec<DraftCheck> {
        if self.new_table {
            return Vec::new();
        }
        let stuck: Vec<DraftLine> = self.problems().into_iter().map(|p| p.line).collect();
        let d = Diff::of(self);
        let engine = d.engine();
        let table = d.old_table();
        let count = |condition: &str| format!("SELECT COUNT(*) FROM {table} WHERE {condition}");
        let mut out: Vec<DraftCheck> = Vec::new();
        let add = |out: &mut Vec<DraftCheck>, line: DraftLine, what: CheckWhat, sql: String, filter: Option<String>| {
            if !stuck.contains(&line) && !out.iter().any(|c| c.what == what) {
                out.push(DraftCheck { line, what, sql, filter });
            }
        };
        let nulls = |out: &mut Vec<DraftCheck>, line: DraftLine, column: &str| {
            let filter = format!("{} IS NULL", d.ident(column));
            add(out, line, CheckWhat::Nulls { column: column.to_string() }, count(&filter), Some(filter));
        };

        // Whether the table has so many rows: read, not estimated.
        let has_rows = |at_least: u8| {
            let first = match engine {
                Engine::Oracle => format!("SELECT 1 AS x FROM {table} WHERE ROWNUM <= {at_least}"),
                _ => format!("SELECT 1 AS x FROM {table} LIMIT {at_least}"),
            };
            format!("SELECT CASE WHEN COUNT(*) >= {at_least} THEN 1 ELSE 0 END FROM ({first}) r")
        };
        for c in d.columns.iter().filter(|c| c.was.is_none()) {
            if !c.now.nullable && !fills_itself(c.now) && given(c.now).is_none() {
                let kind = c.now.type_sql.trim().to_ascii_lowercase();
                let zero_date = self.base.limits.no_zero_date && (kind.starts_with("date") || kind.starts_with("timestamp"));
                // MySQL makes up no geometry either (error 1138).
                let geometry = !self.base.version.to_ascii_lowercase().contains("mariadb")
                    && ["geometry", "geomcollection", "point", "linestring", "polygon", "multi"].iter().any(|g| kind.starts_with(g));
                let refused = engine != Engine::MySql || zero_date || geometry;
                let what = CheckWhat::NewNotNull { column: c.now.name.clone(), refused };
                add(&mut out, DraftLine::Column(c.line), what, has_rows(1), None);
            }
        }
        if let Some((from, _)) = d.renamed_table() {
            add(&mut out, DraftLine::Table, CheckWhat::ViewsUsing { column: None }, self.views(&d, from, None), None);
        }
        for c in &d.columns {
            let Some(was) = c.was else { continue };
            let line = DraftLine::Column(c.line);
            if was.nullable && !c.now.nullable {
                nulls(&mut out, line, &was.name);
            }
            if was.type_sql != c.now.type_sql
                && let Some(limit) = shorter(was, c.now)
            {
                let column = d.ident(&was.name);
                let function = match engine {
                    Engine::Postgres => "char_length",
                    Engine::MySql => "CHAR_LENGTH",
                    // Without CHAR the limit counts bytes; a national type's
                    // (`NVARCHAR2`, `NCHAR`) always counts characters.
                    Engine::Oracle
                        if c.now.type_sql.to_ascii_uppercase().contains("CHAR)")
                            || c.now.type_sql.trim_start().to_ascii_uppercase().starts_with('N') =>
                    {
                        "LENGTH"
                    }
                    Engine::Oracle => "LENGTHB",
                };
                let filter = format!("{function}({column}) > {limit}");
                add(&mut out, line, CheckWhat::TooLong { column: was.name.clone(), limit }, count(&filter), Some(filter));
            }
            if engine == Engine::Oracle && oracle_needs_empty(&was.type_sql, &c.now.type_sql) {
                let filter = format!("{} IS NOT NULL", d.ident(&was.name));
                let what = CheckWhat::TypeNeedsEmpty {
                    column: was.name.clone(),
                    from: was.type_sql.clone(),
                    to: c.now.type_sql.clone(),
                };
                add(&mut out, line, what, count(&filter), Some(filter));
            }
            if engine == Engine::Oracle && narrower(&was.type_sql, &c.now.type_sql) {
                let filter = format!("{} IS NOT NULL", d.ident(&was.name));
                add(&mut out, line, CheckWhat::HasValues { column: was.name.clone() }, count(&filter), Some(filter));
            }
            if c.renamed() {
                let what = CheckWhat::ViewsUsing { column: Some(was.name.clone()) };
                add(&mut out, line, what, self.views(&d, &self.base.name, Some(&was.name)), None);
            }
        }
        for c in &d.dropped {
            let what = CheckWhat::ViewsUsing { column: Some(c.name()) };
            add(&mut out, DraftLine::Column(c.line), what, self.views(&d, &self.base.name, Some(&c.name())), None);
        }
        for k in &d.key_adds {
            let line = DraftLine::Key(k.line);
            // Only on columns the server has: their names there.
            let Some(key) = self.key(k.line) else { continue };
            let unique = matches!(k.kind, KeyKind::Primary | KeyKind::Unique | KeyKind::Index { unique: true, .. });
            // New columns that are the same in every row.
            let repeated = key.value.columns.iter().all(|c| {
                self.column_was(c.column).is_none()
                    && self.column(c.column).is_some_and(|l| one_value(engine, &l.value))
            });
            if unique && repeated && !key.value.columns.is_empty() {
                add(&mut out, line, CheckWhat::NewRepeats { columns: k.column_names() }, has_rows(2), None);
            }
            let Some(columns) = self.server_columns(&key.value) else { continue };
            let names: Vec<String> = columns.iter().map(|c| c.name.clone()).collect();
            let quoted: Vec<String> = names.iter().map(|n| d.ident(n)).collect();
            let present = quoted.iter().map(|c| format!("{c} IS NOT NULL")).collect::<Vec<_>>().join(" AND ");
            match &k.kind {
                KeyKind::Primary | KeyKind::Unique | KeyKind::Index { unique: true, .. } => {
                    if k.kind == KeyKind::Primary {
                        for column in columns.iter().filter(|c| c.nullable) {
                            nulls(&mut out, line, &column.name);
                        }
                    }
                    let list = quoted.join(", ");
                    let sql = format!(
                        "SELECT COUNT(*) FROM (SELECT {list} FROM {table} WHERE {present} GROUP BY {list} HAVING COUNT(*) > 1) d"
                    );
                    add(&mut out, line, CheckWhat::Duplicates { columns: names }, sql, None);
                }
                KeyKind::Check(condition) => {
                    let filter = format!("NOT ({condition})");
                    add(&mut out, line, CheckWhat::Failing { condition: condition.clone() }, count(&filter), Some(filter));
                }
                KeyKind::Foreign(f) => {
                    let target = d.qualified(&f.schema, &f.table);
                    let matching = f
                        .columns
                        .iter()
                        .zip(&quoted)
                        .map(|(to, from)| format!("p.{} = {table}.{from}", d.ident(to)))
                        .collect::<Vec<_>>()
                        .join(" AND ");
                    let filter = format!("{present} AND NOT EXISTS (SELECT 1 FROM {target} p WHERE {matching})");
                    let what = CheckWhat::Orphans { columns: names, table: f.table.clone() };
                    add(&mut out, line, what, count(&filter), Some(filter));
                }
                KeyKind::Index { .. } => {}
            }
        }
        out
    }

    /// A key's columns as the server has them; `None` when one is new.
    fn server_columns(&self, key: &DraftKey) -> Option<Vec<&SchemaColumn>> {
        key.columns.iter().map(|c| self.column_was(c.column)).collect()
    }

    fn views(&self, d: &Diff, table: &str, column: Option<&str>) -> String {
        let schema = &self.base.schema;
        match d.engine() {
            Engine::Postgres => {
                let relation = format!("{}::regclass", d.literal(&d.qualified(schema, table)));
                let on_column = column
                    .map(|c| {
                        format!(
                            "\n  AND d.refobjsubid = (SELECT attnum FROM pg_attribute WHERE attrelid = {relation} AND attname = {})",
                            d.literal(c)
                        )
                    })
                    .unwrap_or_default();
                format!(
                    "SELECT DISTINCT quote_ident(n.nspname) || '.' || quote_ident(v.relname)
FROM pg_depend d
JOIN pg_rewrite r ON r.oid = d.objid
JOIN pg_class v ON v.oid = r.ev_class
JOIN pg_namespace n ON n.oid = v.relnamespace
WHERE d.classid = 'pg_rewrite'::regclass AND d.refclassid = 'pg_class'::regclass
  AND d.refobjid = {relation} AND v.oid <> d.refobjid{on_column}
ORDER BY 1"
                )
            }
            // MySQL keeps a view's text with every name in backticks; there is
            // no column list to ask. Live (MariaDB):
            // `live_views_that_use_a_column_are_named`. verify: MySQL.
            Engine::MySql => {
                let holds = |text: String| format!("\n  AND LOCATE({}, VIEW_DEFINITION) > 0", d.literal(&text));
                let tick = |n: &str| format!("`{}`", n.replace('`', "``"));
                let mut conditions = holds(format!("{}.{}", tick(schema), tick(table)));
                if let Some(c) = column {
                    conditions.push_str(&holds(tick(c)));
                }
                format!(
                    "SELECT CONCAT(TABLE_SCHEMA, '.', TABLE_NAME) FROM information_schema.VIEWS\nWHERE 1 = 1{conditions}\nORDER BY 1"
                )
            }
            // Oracle records the table a view uses, not the column: the view's
            // text is searched for the name.
            Engine::Oracle => {
                let on_column = column
                    .map(|c| format!("\n  AND INSTR(UPPER(v.text_vc), UPPER({})) > 0", d.literal(c)))
                    .unwrap_or_default();
                format!(
                    "SELECT v.owner || '.' || v.view_name FROM all_views v
JOIN all_dependencies d ON d.owner = v.owner AND d.name = v.view_name AND d.type = 'VIEW'
WHERE d.referenced_owner = {} AND d.referenced_name = {}{on_column}
ORDER BY 1",
                    d.literal(schema),
                    d.literal(table)
                )
            }
        }
    }
}
