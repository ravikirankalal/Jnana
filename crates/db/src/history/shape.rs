//! What a run looked like, for Compare by result shape (decision 7): its
//! result's shape and columns, its command tag, its error, the rule its rows
//! are matched by, and the change from the query's previous kept result.

use serde::{Deserialize, Serialize};

use crate::sql::{self, TokenKind};
use crate::{Engine, ResultSet};

/// The shape of a run's result, and so of a compare.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum ResultShape {
    /// No rows were read: a write, DDL, an error (outcome, message, rows
    /// affected, elapsed).
    #[default]
    Message,
    /// One row of one column.
    Cell,
    /// One row.
    Row,
    /// Anything else, an empty result included.
    Table,
}

impl ResultShape {
    /// By the rows and columns read (`columns` 0: no rows were read).
    pub fn of(rows: u64, columns: usize) -> Self {
        match (rows, columns) {
            (_, 0) => Self::Message,
            (1, 1) => Self::Cell,
            (1, _) => Self::Row,
            _ => Self::Table,
        }
    }

    pub fn of_result(rs: &ResultSet) -> Self {
        Self::of(rs.row_count() as u64, rs.columns.len())
    }

    pub(crate) fn code(self) -> i64 {
        match self {
            Self::Message => 0,
            Self::Cell => 1,
            Self::Row => 2,
            Self::Table => 3,
        }
    }

    pub(crate) fn from_code(code: Option<i64>) -> Self {
        match code {
            Some(1) => Self::Cell,
            Some(2) => Self::Row,
            Some(3) => Self::Table,
            _ => Self::Message,
        }
    }
}

/// One column of a run's result (recorded even when the rows are not kept).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ColumnShape {
    pub name: String,
    pub type_name: String,
}

/// How a result's rows are matched across runs (recorded at run time; the
/// compare is always labelled with it).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum KeyRule {
    /// No rows read, or no column to match by: rows are aligned by content.
    #[default]
    None,
    /// The primary key of the one table a plain SELECT read, all of whose
    /// columns the result has (as the result names them).
    PrimaryKey(Vec<String>),
    /// The result's first column.
    FirstColumn(String),
}

impl KeyRule {
    /// The key's columns.
    pub fn columns(&self) -> Vec<&str> {
        match self {
            Self::None => Vec::new(),
            Self::PrimaryKey(c) => c.iter().map(String::as_str).collect(),
            Self::FirstColumn(c) => vec![c.as_str()],
        }
    }

    /// "Rows aligned by the primary key (id)", "Rows aligned by status
    /// (first column)", "Rows aligned by content" (the approved canvas).
    pub fn label(&self) -> String {
        match self {
            Self::None => "Rows aligned by content".into(),
            Self::PrimaryKey(c) => format!("Rows aligned by the primary key ({})", c.join(", ")),
            Self::FirstColumn(c) => format!("Rows aligned by {c} (first column)"),
        }
    }
}

/// A failed run's error, verbatim, with what can be read from it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RunError {
    /// The full text the server sent (and the driver's detail and hint).
    pub text: String,
    /// The engine's code: "42P01" (PostgreSQL), "1146" (MySQL), "ORA-00942".
    pub code: Option<String>,
    /// The SQLSTATE where the engine gives one apart from its code (MySQL).
    pub sqlstate: Option<String>,
    /// Where in the statement: "line 1, column 15" (Oracle, PL/SQL), "at
    /// line 1" (MySQL), "LINE 1" / "position 15" (PostgreSQL).
    pub line: Option<u32>,
    pub column: Option<u32>,
}

impl RunError {
    /// Reads the code, SQLSTATE and position from an error's text.
    pub fn parse(text: &str) -> Self {
        // The PostgreSQL driver's POSITION line counts below as the column
        // ("position 15"), and is not kept in the text shown.
        let mut e = RunError { text: crate::error::without_position(text).into_owned(), ..Default::default() };
        let first = text.lines().next().unwrap_or_default().trim();
        if let Some(i) = first.find("ORA-").or_else(|| first.find("PLS-")).or_else(|| first.find("SP2-")) {
            let code: String = first[i..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
            e.code = Some(code);
        } else if let Some(rest) = first.strip_prefix("ERROR ") {
            // MySQL "ERROR 1146 (42S02): …"; PostgreSQL "ERROR 42P01: …".
            let code: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
            if !code.is_empty() {
                e.code = Some(code.clone());
            }
            let after = &rest[code.len()..];
            if let Some(state) = after.trim_start().strip_prefix('(').and_then(|s| s.split_once(')')).map(|(s, _)| s) {
                e.sqlstate = Some(state.to_string());
            } else if code.len() == 5 {
                e.sqlstate = Some(code);
            }
        } else {
            for sev in ["FATAL ", "PANIC ", "WARNING "] {
                if let Some(rest) = first.strip_prefix(sev) {
                    let code: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
                    if code.len() == 5 {
                        e.sqlstate = Some(code.clone());
                        e.code = Some(code);
                    }
                }
            }
        }
        let lower = text.to_ascii_lowercase();
        // The number after a whole word `pat` ("line 3", not "baseline 3").
        let number_after = |pat: &str| -> Option<u32> {
            lower.match_indices(pat).find_map(|(i, _)| {
                if lower[..i].chars().next_back().is_some_and(|c| c.is_ascii_alphanumeric()) {
                    return None;
                }
                lower[i + pat.len()..].trim_start().chars().take_while(char::is_ascii_digit).collect::<String>().parse().ok()
            })
        };
        e.line = number_after("line");
        e.column = number_after("column").or_else(|| number_after("position"));
        e
    }
}

/// The command tag of a statement that ran: "SELECT 12", "UPDATE 412",
/// "INSERT 3", "CREATE TABLE", "DROP INDEX", "CALL", "BEGIN".
/// `rows`: rows read or affected (`None`: not counted, an error).
pub fn command_tag(sql: &str, engine: Option<Engine>, rows: Option<u64>) -> Option<String> {
    let words = words(sql, engine, 8);
    let first = words.first()?.clone();
    let tag = match first.as_str() {
        "CREATE" | "ALTER" | "DROP" | "TRUNCATE" | "COMMENT" | "RENAME" => {
            const OBJECTS: &[&str] = &[
                "TABLE", "VIEW", "INDEX", "SEQUENCE", "FUNCTION", "PROCEDURE", "PACKAGE", "TRIGGER", "SCHEMA", "TYPE",
                "USER", "ROLE", "DATABASE", "SYNONYM", "EXTENSION", "DOMAIN", "POLICY", "TABLESPACE", "EVENT", "SESSION",
                "SYSTEM",
            ];
            match words[1..].iter().find(|w| OBJECTS.contains(&w.as_str())) {
                Some(obj) if words.iter().any(|w| w == "MATERIALIZED") && obj == "VIEW" => format!("{first} MATERIALIZED VIEW"),
                Some(obj) if obj == "PACKAGE" && words.iter().any(|w| w == "BODY") => format!("{first} PACKAGE BODY"),
                Some(obj) => format!("{first} {obj}"),
                None => first,
            }
        }
        "WITH" => {
            // The main verb after the CTEs.
            let verb = main_verb(sql, engine).unwrap_or_else(|| "SELECT".into());
            return Some(with_rows(verb, rows));
        }
        "SELECT" | "INSERT" | "UPDATE" | "DELETE" | "MERGE" | "UPSERT" | "REPLACE" | "VALUES" | "TABLE" | "SHOW"
        | "FETCH" | "MOVE" | "COPY" => return Some(with_rows(first, rows)),
        _ => first,
    };
    Some(tag)
}

fn with_rows(verb: String, rows: Option<u64>) -> String {
    match rows {
        Some(n) => format!("{verb} {n}"),
        None => verb,
    }
}

/// The words of `sql` (keywords and names, upper-cased), past comments.
fn words(sql: &str, engine: Option<Engine>, n: usize) -> Vec<String> {
    let tokens = match engine {
        Some(e) => sql::tokenize(sql, e),
        None => sql::lex(sql, sql::LexRules::hint(sql)),
    };
    tokens
        .iter()
        .filter(|t| matches!(t.kind, TokenKind::Keyword | TokenKind::Ident | TokenKind::Type | TokenKind::Function))
        .take(n)
        .map(|t| sql[t.start..t.end].to_ascii_uppercase())
        .collect()
}

/// The first verb at parenthesis depth 0 after a WITH clause.
fn main_verb(sql: &str, engine: Option<Engine>) -> Option<String> {
    let tokens = match engine {
        Some(e) => sql::tokenize(sql, e),
        None => sql::lex(sql, sql::LexRules::hint(sql)),
    };
    let mut depth = 0i32;
    for t in &tokens {
        let text = &sql[t.start..t.end];
        match t.kind {
            TokenKind::Punct if text == "(" => depth += 1,
            TokenKind::Punct if text == ")" => depth -= 1,
            TokenKind::Keyword if depth == 0 => {
                let w = text.to_ascii_uppercase();
                if matches!(w.as_str(), "SELECT" | "INSERT" | "UPDATE" | "DELETE" | "MERGE") {
                    return Some(w);
                }
            }
            _ => {}
        }
    }
    None
}

/// The one table a plain SELECT reads (`schema`, `table`), as the catalog
/// spells them: `SELECT … FROM [schema.]table [[AS] alias] [WHERE …]
/// [ORDER BY …] [LIMIT/FETCH/OFFSET …]`, no join, set operation, grouping
/// or subquery in FROM. `None` otherwise.
pub(crate) fn single_table(sql: &str, engine: Engine) -> Option<(Option<String>, String)> {
    let tokens: Vec<_> = sql::tokenize(sql, engine)
        .into_iter()
        .filter(|t| !matches!(t.kind, TokenKind::Whitespace | TokenKind::Comment | TokenKind::Semicolon | TokenKind::SlashLine))
        .collect();
    let text = |i: usize| &sql[tokens[i].start..tokens[i].end];
    let upper = |i: usize| text(i).to_ascii_uppercase();
    if tokens.is_empty() || upper(0) != "SELECT" {
        return None;
    }
    let mut depth = 0i32;
    let mut from = None;
    for i in 0..tokens.len() {
        let t = text(i);
        match tokens[i].kind {
            TokenKind::Punct if t == "(" => depth += 1,
            TokenKind::Punct if t == ")" => depth -= 1,
            _ if depth == 0 => match upper(i).as_str() {
                "UNION" | "INTERSECT" | "EXCEPT" | "MINUS" | "GROUP" | "HAVING" | "DISTINCT" | "INTO" | "CONNECT" => return None,
                "FROM" if from.is_none() => from = Some(i),
                _ => {}
            },
            _ => {}
        }
    }
    let f = from?;
    let name = |i: usize| -> Option<String> {
        let t = tokens.get(i)?;
        let s = &sql[t.start..t.end];
        match t.kind {
            TokenKind::QuotedIdent => Some(s[1..s.len().saturating_sub(1)].to_string()),
            TokenKind::Ident | TokenKind::Keyword | TokenKind::Type | TokenKind::Function => Some(match engine {
                Engine::Postgres => s.to_lowercase(),
                Engine::Oracle => s.to_uppercase(),
                Engine::MySql => s.to_string(),
            }),
            _ => None,
        }
    };
    let mut i = f + 1;
    let first = name(i)?;
    let (schema, table) = if tokens.get(i + 1).is_some_and(|t| &sql[t.start..t.end] == ".") {
        i += 2;
        (Some(first), name(i)?)
    } else {
        (None, first)
    };
    i += 1;
    // An alias.
    if i < tokens.len() && upper(i) == "AS" {
        i += 2;
    } else if i < tokens.len() && matches!(tokens[i].kind, TokenKind::Ident | TokenKind::QuotedIdent) {
        i += 1;
    }
    if i < tokens.len() && !matches!(upper(i).as_str(), "WHERE" | "ORDER" | "LIMIT" | "FETCH" | "OFFSET" | "FOR") {
        return None;
    }
    Some((schema, table))
}

/// The key rule for a result with `columns`, given the primary key of the
/// one table it read (when known): the primary key if the result has all
/// of its columns, else the first column.
pub(crate) fn key_rule(columns: &[ColumnShape], primary_key: Option<&[String]>) -> KeyRule {
    if let Some(pk) = primary_key.filter(|pk| !pk.is_empty()) {
        let found: Option<Vec<String>> =
            pk.iter().map(|k| columns.iter().find(|c| c.name.eq_ignore_ascii_case(k)).map(|c| c.name.clone())).collect();
        if let Some(cols) = found {
            return KeyRule::PrimaryKey(cols);
        }
    }
    match columns.first() {
        Some(c) => KeyRule::FirstColumn(c.name.clone()),
        None => KeyRule::None,
    }
}

/// `1502` → "1,502"; other text as it is.
pub fn pretty_number(v: &str) -> String {
    let (sign, rest) = match v.strip_prefix('-') {
        Some(r) => ("-", r),
        None => ("", v),
    };
    let (int, frac) = match rest.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (rest, None),
    };
    if int.is_empty() || !int.chars().all(|c| c.is_ascii_digit()) || frac.is_some_and(|f| !f.chars().all(|c| c.is_ascii_digit())) {
        return v.to_string();
    }
    let mut grouped = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    match frac {
        Some(f) => format!("{sign}{grouped}.{f}"),
        None => format!("{sign}{grouped}"),
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The change from `old` to `new` in a few words, by their shape: "count
/// changed 1,502 → 1,616", "4 fields changed; 1 column added", "3 changed, 1
/// added", "No change".
pub fn change_summary(old: &ResultSet, new: &ResultSet, key: &KeyRule) -> String {
    let diff = super::diff::diff_results_by(old, new, key);
    let mut columns = Vec::new();
    if !diff.columns.added.is_empty() {
        columns.push(format!("{} added", plural(diff.columns.added.len(), "column", "columns")));
    }
    if !diff.columns.removed.is_empty() {
        columns.push(format!("{} removed", plural(diff.columns.removed.len(), "column", "columns")));
    }
    if !diff.columns.retyped.is_empty() {
        columns.push(format!("{} retyped", plural(diff.columns.retyped.len(), "column", "columns")));
    }
    let shapes = (ResultShape::of_result(old), ResultShape::of_result(new));
    let rows = match shapes {
        (ResultShape::Cell, ResultShape::Cell) => {
            let (a, b) = (old.cell(0, 0), new.cell(0, 0));
            if a == b {
                String::new()
            } else {
                let show = |v: Option<&str>| v.map_or("NULL".to_string(), pretty_number);
                format!("{} changed {} → {}", new.columns[0].name, show(a), show(b))
            }
        }
        (ResultShape::Row, ResultShape::Row) => match diff.rows.iter().find_map(|r| match r {
            super::RowChange::Changed { cells, .. } => Some(cells.len()),
            _ => None,
        }) {
            Some(n) => format!("{} changed", plural(n, "field", "fields")),
            None if diff.added + diff.removed > 0 => "a different row".into(),
            None => String::new(),
        },
        _ => {
            let mut parts = Vec::new();
            if diff.changed > 0 {
                parts.push(format!("{} changed", diff.changed));
            }
            if diff.added > 0 {
                parts.push(format!("{} added", diff.added));
            }
            if diff.removed > 0 {
                parts.push(format!("{} removed", diff.removed));
            }
            parts.join(", ")
        }
    };
    let mut out: Vec<String> = Vec::new();
    if !rows.is_empty() {
        out.push(rows);
    }
    if !columns.is_empty() {
        out.push(columns.join(", "));
    }
    if out.is_empty() { "No change".into() } else { out.join("; ") }
}

/// Columns as stored in a run (`name\ttype` per line).
pub(crate) fn encode_columns(columns: &[ColumnShape]) -> Option<String> {
    if columns.is_empty() {
        return None;
    }
    Some(columns.iter().map(|c| format!("{}\t{}", c.name.replace(['\t', '\n'], " "), c.type_name.replace(['\t', '\n'], " "))).collect::<Vec<_>>().join("\n"))
}

pub(crate) fn decode_columns(text: Option<String>) -> Vec<ColumnShape> {
    let Some(text) = text else { return Vec::new() };
    text.lines()
        .map(|l| {
            let (name, type_name) = l.split_once('\t').unwrap_or((l, ""));
            ColumnShape { name: name.into(), type_name: type_name.into() }
        })
        .collect()
}

/// A key rule as stored in a run.
pub(crate) fn encode_key(key: &KeyRule) -> Option<String> {
    match key {
        KeyRule::None => None,
        k => serde_json::to_string(k).ok(),
    }
}

pub(crate) fn decode_key(text: Option<String>) -> KeyRule {
    text.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Column;

    fn rs(cols: &[&str], rows: &[&[&str]]) -> ResultSet {
        ResultSet {
            columns: cols.iter().map(|n| Column::new(*n, "text")).collect(),
            cells: rows.iter().flat_map(|r| r.iter().map(|c| Some((*c).into()))).collect(),
            truncated: false,
        }
    }

    #[test]
    fn shapes() {
        assert_eq!(ResultShape::of(1, 1), ResultShape::Cell);
        assert_eq!(ResultShape::of(1, 4), ResultShape::Row);
        assert_eq!(ResultShape::of(0, 4), ResultShape::Table);
        assert_eq!(ResultShape::of(12, 2), ResultShape::Table);
        assert_eq!(ResultShape::of(3, 0), ResultShape::Message);
    }

    #[test]
    fn command_tags() {
        let pg = Some(Engine::Postgres);
        assert_eq!(command_tag("update orders set x = 1", pg, Some(412)).as_deref(), Some("UPDATE 412"));
        assert_eq!(command_tag("-- c\nselect 1", pg, Some(1)).as_deref(), Some("SELECT 1"));
        assert_eq!(command_tag("create unique index i on t (a)", pg, Some(0)).as_deref(), Some("CREATE INDEX"));
        assert_eq!(command_tag("CREATE OR REPLACE VIEW v AS SELECT 1", pg, Some(0)).as_deref(), Some("CREATE VIEW"));
        assert_eq!(command_tag("create materialized view m as select 1", pg, None).as_deref(), Some("CREATE MATERIALIZED VIEW"));
        assert_eq!(command_tag("with x as (select 1) delete from t", pg, Some(3)).as_deref(), Some("DELETE 3"));
        assert_eq!(command_tag("call p()", pg, Some(0)).as_deref(), Some("CALL"));
        assert_eq!(command_tag("   ", pg, None), None);
    }

    #[test]
    fn errors() {
        let e = RunError::parse("ERROR 42P01: relation \"x\" does not exist");
        assert_eq!((e.code.as_deref(), e.sqlstate.as_deref()), (Some("42P01"), Some("42P01")));
        let e = RunError::parse("ERROR 1146 (42S02): Table 'shop.x' doesn't exist");
        assert_eq!((e.code.as_deref(), e.sqlstate.as_deref()), (Some("1146"), Some("42S02")));
        let e = RunError::parse("ERROR 1064 (42000): You have an error in your SQL syntax; check the manual near 'x' at line 1");
        assert_eq!(e.line, Some(1));
        let e = RunError::parse("ORA-06550: line 1, column 7:\nPLS-00201: identifier 'NOPE' must be declared");
        assert_eq!((e.code.as_deref(), e.line, e.column), (Some("ORA-06550"), Some(1), Some(7)));
        assert_eq!(RunError::parse("ORA-00942: table or view does not exist").code.as_deref(), Some("ORA-00942"));
    }

    #[test]
    fn one_table_selects() {
        let pg = Engine::Postgres;
        assert_eq!(single_table("select * from Orders o where id > 3 order by id", pg), Some((None, "orders".into())));
        assert_eq!(single_table("SELECT a FROM shop.\"Customers\" AS c LIMIT 5;", pg), Some((Some("shop".into()), "Customers".into())));
        assert_eq!(single_table("select id from orders", Engine::Oracle), Some((None, "ORDERS".into())));
        assert_eq!(single_table("select * from a join b on a.id = b.id", pg), None);
        assert_eq!(single_table("select * from a, b", pg), None);
        assert_eq!(single_table("select status, count(*) from a group by status", pg), None);
        assert_eq!(single_table("select * from (select 1) x", pg), None);
        assert_eq!(single_table("select 1 union select 2", pg), None);
        assert_eq!(single_table("select (select max(id) from b) from a where x in (select y from c)", pg), Some((None, "a".into())));
    }

    #[test]
    fn key_rules() {
        let cols = vec![ColumnShape { name: "ID".into(), type_name: "NUMBER".into() }, ColumnShape { name: "NAME".into(), type_name: "VARCHAR2".into() }];
        assert_eq!(key_rule(&cols, Some(&["id".into()])), KeyRule::PrimaryKey(vec!["ID".into()]));
        assert_eq!(key_rule(&cols, Some(&["id".into(), "tenant".into()])), KeyRule::FirstColumn("ID".into()));
        assert_eq!(key_rule(&cols, None), KeyRule::FirstColumn("ID".into()));
        assert_eq!(key_rule(&[], None), KeyRule::None);
        assert_eq!(KeyRule::FirstColumn("id".into()).label(), "Rows aligned by id (first column)");
        assert_eq!(KeyRule::PrimaryKey(vec!["id".into()]).label(), "Rows aligned by the primary key (id)");
        assert_eq!(KeyRule::PrimaryKey(vec!["tenant".into(), "id".into()]).label(), "Rows aligned by the primary key (tenant, id)");
        assert_eq!(KeyRule::None.label(), "Rows aligned by content");
        let k = KeyRule::PrimaryKey(vec!["a".into(), "b".into()]);
        assert_eq!(decode_key(encode_key(&k)), k);
        assert_eq!(decode_columns(encode_columns(&cols)), cols);
    }

    #[test]
    fn summaries() {
        assert_eq!(pretty_number("1502"), "1,502");
        assert_eq!(pretty_number("-1234567.50"), "-1,234,567.50");
        assert_eq!(pretty_number("12ab"), "12ab");
        let none = KeyRule::None;
        assert_eq!(change_summary(&rs(&["count"], &[&["1502"]]), &rs(&["count"], &[&["1616"]]), &none), "count changed 1,502 → 1,616");
        assert_eq!(change_summary(&rs(&["count"], &[&["1502"]]), &rs(&["count"], &[&["1502"]]), &none), "No change");
        let a = rs(&["id", "a", "b", "c"], &[&["1", "x", "y", "z"]]);
        let b = rs(&["id", "a", "b", "c", "d"], &[&["1", "x", "Y", "Z", "w"]]);
        assert_eq!(change_summary(&a, &b, &KeyRule::PrimaryKey(vec!["id".into()])), "2 fields changed; 1 column added");
        let a = rs(&["id", "v"], &[&["1", "a"], &["2", "b"], &["3", "c"]]);
        let b = rs(&["id", "v"], &[&["1", "a"], &["2", "B"], &["3", "C"], &["4", "d"], &["5", "e"]]);
        assert_eq!(change_summary(&a, &b, &KeyRule::PrimaryKey(vec!["id".into()])), "2 changed, 2 added");
    }
}
