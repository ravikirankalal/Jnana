//! What the server can say before a change runs ([`DraftCheck`]): rows that
//! would be refused, values too long, rows that point nowhere, views that use
//! a column. Each is a read, as data; nothing runs by itself.
//!
//! Not here: sending them (`read`), the words the page says.

use std::time::Duration;

use super::diff::Diff;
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
    /// Values that occur more than once, for a new unique or primary key.
    Duplicates { columns: Vec<String> },
    /// Rows that don't meet a new check.
    Failing { condition: String },
    /// Rows whose new foreign key points at nothing.
    Orphans { columns: Vec<String>, table: String },
    /// Views that use a column (or the table) to be renamed or dropped.
    ViewsUsing { column: Option<String> },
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

/// The length in `varchar(20)`, `VARCHAR2(100 CHAR)`, `character(3)`.
fn length(type_sql: &str) -> Option<u32> {
    let t = type_sql.to_ascii_lowercase();
    if !t.contains("char") {
        return None;
    }
    let inside = t.split_once('(')?.1;
    inside.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

fn textual(type_sql: &str) -> bool {
    let t = type_sql.to_ascii_lowercase();
    ["char", "text", "clob"].iter().any(|k| t.contains(k))
}

/// The new limit when the column's values may not fit it.
fn shorter(was: &SchemaColumn, now: &SchemaColumn) -> Option<u32> {
    let limit = length(&now.type_sql)?;
    let longer_before = length(&was.type_sql).map_or(textual(&was.type_sql), |old| old > limit);
    longer_before.then_some(limit)
}

/// Precision and scale of an Oracle number type; a scale of `None` is any.
fn digits(type_sql: &str) -> Option<(i32, Option<i32>)> {
    let t: String = type_sql.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_uppercase();
    let (base, rest) = t.split_once('(').map_or((t.as_str(), None), |(b, r)| (b, r.strip_suffix(')')));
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

/// Whether the new number type holds less than the old one.
fn narrower(was: &str, now: &str) -> bool {
    let (Some(was), Some(now)) = (digits(was), digits(now)) else { return false };
    match (was, now) {
        (_, (38, None)) => false,
        // Any scale before, one scale after.
        ((_, None), _) => true,
        // verify: fewer digits before the point alone is refused too.
        ((p, Some(s)), (q, Some(t))) => q < p || t < s || q - t < p - s,
        ((p, Some(_)), (q, None)) => q < p,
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
                    // Without CHAR the limit counts bytes.
                    Engine::Oracle if c.now.type_sql.to_ascii_uppercase().contains("CHAR)") => "LENGTH",
                    Engine::Oracle => "LENGTHB",
                };
                let filter = format!("{function}({column}) > {limit}");
                add(&mut out, line, CheckWhat::TooLong { column: was.name.clone(), limit }, count(&filter), Some(filter));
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
            // no column list to ask. verify: MySQL and MariaDB both.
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
