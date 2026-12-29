//! A table tab's table query as data ([`TableQuery`]: filters, sorts, limit)
//! and the SQL it stands for, in each engine's dialect.
//!
//! Values are written as literals, never bound: the generated text is what
//! the bar shows in SQL mode, what Copy copies and exactly what runs. Each
//! value is typed by its column's type ([`literal`]), so numbers stay
//! numbers, booleans and Oracle dates get their engine's spelling and
//! everything else is a quoted string.

use super::quote_ident;
use crate::engine::{Dialect, LiteralStyle};
use crate::{Engine, ValueKind};

/// A table by schema and name, as the server spells them.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TableRef {
    pub schema: String,
    pub name: String,
}

impl TableRef {
    pub fn new(schema: impl Into<String>, name: impl Into<String>) -> Self {
        Self { schema: schema.into(), name: name.into() }
    }

    /// `schema.name`, each part quoted only when the engine needs it.
    pub fn qualified(&self, engine: Engine) -> String {
        format!("{}.{}", quote_ident(&self.schema, engine), quote_ident(&self.name, engine))
    }

    /// `schema.name` as people read it (no quotes).
    pub fn display(&self) -> String {
        format!("{}.{}", self.schema, self.name)
    }
}

/// How a filter compares its column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FilterOp {
    Eq,
    Ne,
    Gt,
    Lt,
    Ge,
    Le,
    /// `value` and `value2`, inclusive.
    Between,
    /// Case-insensitive substring.
    Contains,
    NotContains,
    StartsWith,
    EndsWith,
    IsTrue,
    IsFalse,
    IsNull,
    IsNotNull,
}

/// The kind of value a column holds, as the filter UI groups them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FilterKind {
    Text,
    Number,
    Temporal,
    Bool,
    /// JSON, binary and the rest: compared as written.
    Other,
    /// Types with no equality, or one that is not "the same value" (`json`,
    /// `xml`, `point`, a `box` by its area): no "is" is offered.
    Unequal,
}

/// Whether the server's `=` can't say two values of `type_name` are the same.
fn has_no_equality(type_name: &str) -> bool {
    let name = type_name.to_ascii_lowercase();
    matches!(
        name.trim_end_matches("[]"),
        "json" | "xml" | "point" | "polygon" | "path" | "box" | "circle" | "jsonpath" | "pg_snapshot" | "txid_snapshot"
    )
}

/// The value of `col` as its text, to compare a type with no equality.
fn as_text(engine: Engine, col: &str) -> String {
    match engine {
        Engine::Postgres => format!("CAST({col} AS TEXT)"),
        Engine::MySql => format!("CAST({col} AS CHAR)"),
        Engine::Oracle => format!("JSON_SERIALIZE({col})"),
    }
}

impl FilterKind {
    pub fn of(type_name: &str) -> Self {
        if has_no_equality(type_name) {
            return Self::Unequal;
        }
        // An enum (or another type of the database's own) is written and
        // matched as text, whatever its name contains.
        if crate::results::is_own_type(type_name) && !type_name.ends_with("[]") {
            return Self::Text;
        }
        match ValueKind::from_type_name(type_name) {
            // A uuid reads and filters like text (cast for the LIKE operators).
            ValueKind::Text | ValueKind::Uuid => Self::Text,
            ValueKind::Number => Self::Number,
            ValueKind::Temporal => Self::Temporal,
            ValueKind::Bool => Self::Bool,
            _ => Self::Other,
        }
    }

    /// A short mark for the column picker: `Aa` text, `#` numbers.
    pub fn glyph(self) -> &'static str {
        match self {
            Self::Text => "Aa",
            Self::Number => "#",
            Self::Temporal => "◷",
            Self::Bool => "◐",
            Self::Other | Self::Unequal => "{}",
        }
    }

    /// The operators offered for this kind, in menu order; `None` is a separator.
    pub fn operators(self) -> &'static [Option<FilterOp>] {
        use FilterOp::*;
        match self {
            Self::Text => &[
                Some(Eq),
                Some(Ne),
                Some(Contains),
                Some(NotContains),
                Some(StartsWith),
                Some(EndsWith),
                None,
                Some(IsNull),
                Some(IsNotNull),
            ],
            Self::Number | Self::Temporal => {
                &[Some(Eq), Some(Ne), Some(Gt), Some(Lt), Some(Between), None, Some(IsNull), Some(IsNotNull)]
            }
            Self::Bool => &[Some(IsTrue), Some(IsFalse), None, Some(IsNull), Some(IsNotNull)],
            Self::Other => &[Some(Eq), Some(Ne), Some(Contains), None, Some(IsNull), Some(IsNotNull)],
            Self::Unequal => &[Some(Contains), Some(NotContains), None, Some(IsNull), Some(IsNotNull)],
        }
    }

    /// The operator a new condition on this kind starts with.
    pub fn default_op(self) -> FilterOp {
        match self {
            Self::Bool => FilterOp::IsTrue,
            Self::Unequal => FilterOp::Contains,
            _ => FilterOp::Eq,
        }
    }
}

impl FilterOp {
    /// The operator as the bar and the popover show it: words for text
    /// (`is`, `contains`), symbols for numbers and dates (`=`, `>`).
    pub fn label(self, kind: FilterKind) -> &'static str {
        let words = matches!(kind, FilterKind::Text | FilterKind::Other | FilterKind::Unequal);
        match self {
            Self::Eq if words => "is",
            Self::Ne if words => "is not",
            Self::Eq => "=",
            Self::Ne => "≠",
            Self::Gt => ">",
            Self::Lt => "<",
            Self::Ge => "≥",
            Self::Le => "≤",
            Self::Between => "between",
            Self::Contains => "contains",
            Self::NotContains => "doesn’t contain",
            Self::StartsWith => "starts with",
            Self::EndsWith => "ends with",
            Self::IsTrue => "is true",
            Self::IsFalse => "is false",
            Self::IsNull => "is null",
            Self::IsNotNull => "is not null",
        }
    }

    /// Whether the label is a word (drawn in the UI font) rather than a symbol.
    pub fn is_word(self, kind: FilterKind) -> bool {
        !matches!(self.label(kind), "=" | "≠" | ">" | "<" | "≥" | "≤")
    }

    /// Whether the operator takes a value.
    pub fn takes_value(self) -> bool {
        !matches!(self, Self::IsNull | Self::IsNotNull | Self::IsTrue | Self::IsFalse)
    }

    /// The opposite comparison, for "Exclude this value".
    pub fn negated(self) -> Self {
        match self {
            Self::Eq => Self::Ne,
            Self::Ne => Self::Eq,
            Self::IsNull => Self::IsNotNull,
            Self::IsNotNull => Self::IsNull,
            other => other,
        }
    }
}

/// One condition of a table query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    pub column: String,
    /// The column's type as the server names it; types the literals.
    pub type_name: String,
    pub op: FilterOp,
    pub value: String,
    /// The upper bound of [`FilterOp::Between`].
    pub value2: String,
}

impl Filter {
    pub fn new(column: impl Into<String>, type_name: impl Into<String>, op: FilterOp, value: impl Into<String>) -> Self {
        Self { column: column.into(), type_name: type_name.into(), op, value: value.into(), value2: String::new() }
    }

    pub fn kind(&self) -> FilterKind {
        FilterKind::of(&self.type_name)
    }

    /// The value as a pill shows it: `100`, `1 – 9`, or nothing.
    pub fn value_label(&self) -> String {
        match self.op {
            FilterOp::Between => format!("{} – {}", self.value, self.value2),
            op if op.takes_value() => self.value.clone(),
            _ => String::new(),
        }
    }

    /// Whether the condition can run: a value where one is needed, of the
    /// column's type (see [`check_value`]).
    pub fn problem(&self) -> Option<String> {
        if !self.op.takes_value() {
            return None;
        }
        let values: &[&str] = if self.op == FilterOp::Between { &[&self.value, &self.value2] } else { &[&self.value] };
        for v in values {
            if v.trim().is_empty() && self.kind() != FilterKind::Text {
                return Some(format!("{} needs a value", self.column));
            }
            if let Err(e) = check_value(&self.column, &self.type_name, v) {
                return Some(e);
            }
        }
        None
    }
}

/// A table tab's table query: `SELECT * FROM <table>` narrowed by filters
/// (all of them, or any of them), ordered by sorts and capped by a limit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableQuery {
    pub filters: Vec<Filter>,
    /// Join the filters with OR instead of AND.
    pub any: bool,
    /// Column and descending, in priority order.
    pub sorts: Vec<(String, bool)>,
    /// `None` fetches every row (up to the app's row limit).
    pub limit: Option<usize>,
    /// Group by this column: the query returns each value of it once with
    /// how many rows have it (`SELECT col, COUNT(*) AS count … GROUP BY col
    /// ORDER BY col`), ignoring the sorts. `None`: the rows themselves.
    pub group: Option<String>,
    /// How its literals are written: the session's, set when the SQL is.
    pub style: LiteralStyle,
}

/// Rows a table query fetches until the user picks another limit, and the
/// rows each "Load more" adds.
pub const DEFAULT_TABLE_LIMIT: usize = 1_000;

/// The limits the Limit menu offers, `None` being "No limit".
pub const LIMIT_CHOICES: [Option<usize>; 5] = [Some(100), Some(500), Some(1_000), Some(10_000), None];

impl Default for TableQuery {
    fn default() -> Self {
        Self {
            filters: Vec::new(),
            any: false,
            sorts: Vec::new(),
            limit: Some(DEFAULT_TABLE_LIMIT),
            group: None,
            style: LiteralStyle::default(),
        }
    }
}

impl TableQuery {
    /// Whether filters, sorts or a grouping narrow, order or reshape the
    /// table (the limit aside).
    pub fn is_refined(&self) -> bool {
        !self.filters.is_empty() || !self.sorts.is_empty() || self.group.is_some()
    }

    /// Drops the filters, sorts and grouping; the limit stays.
    pub fn clear(&mut self) {
        self.filters.clear();
        self.sorts.clear();
        self.any = false;
        self.group = None;
    }

    /// Makes `column` the only sort, or removes it with `desc: None`.
    pub fn set_sort(&mut self, column: &str, desc: Option<bool>) {
        self.sorts.retain(|(c, _)| c != column);
        if let Some(desc) = desc {
            self.sorts.insert(0, (column.to_string(), desc));
            self.sorts.truncate(1);
        }
    }

    /// The sort direction of `column`: `Some(true)` descending.
    pub fn sort_of(&self, column: &str) -> Option<bool> {
        self.sorts.iter().find(|(c, _)| c == column).map(|(_, d)| *d)
    }
}

/// The SQL of a table query, ending in `;`:
/// `SELECT * FROM public.orders WHERE status = 'paid' AND total > 100 ORDER BY total DESC LIMIT 100;`
/// (`FETCH FIRST 100 ROWS ONLY` on Oracle).
pub fn table_query(engine: Engine, target: &TableRef, q: &TableQuery) -> String {
    engine.dialect().table_query(target, q, None)
}

/// The next `count` rows of a table query after the first `offset`
/// ("Load more"): the same filters and sorts, ignoring its limit.
pub fn table_query_page(engine: Engine, target: &TableRef, q: &TableQuery, offset: usize, count: usize) -> String {
    engine.dialect().table_query(target, q, Some((offset, count)))
}

/// Counts the rows a table query matches, ignoring its limit (asked before
/// "Load all" fetches them); a grouped query counts its groups.
pub fn table_count_query(engine: Engine, target: &TableRef, q: &TableQuery) -> String {
    let d = engine.dialect();
    let mut from = format!("FROM {}", target.qualified(engine));
    if let Some(w) = where_clause(engine, q) {
        from.push_str(" WHERE ");
        from.push_str(&w);
    }
    match &q.group {
        Some(col) => format!("SELECT COUNT(*) FROM (SELECT 1 {from} GROUP BY {}) g;", d.quote_ident(col)),
        None => format!("SELECT COUNT(*) {from};"),
    }
}

/// What [`aggregate_query`] computes over a column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Aggregate {
    /// The column's non-null values.
    Count,
    Sum,
    Average,
}

impl Aggregate {
    /// The SQL function.
    pub fn function(self) -> &'static str {
        match self {
            Self::Count => "COUNT",
            Self::Sum => "SUM",
            Self::Average => "AVG",
        }
    }
}

/// `agg` of `column` over the rows the query's filters match, ending in `;`:
/// `SELECT SUM(total) FROM public.orders WHERE status = 'paid';`. The
/// query's sorts, grouping and limit do not apply; Count counts the
/// column's non-null values.
pub fn aggregate_query(engine: Engine, target: &TableRef, q: &TableQuery, agg: Aggregate, column: &str) -> String {
    let d = engine.dialect();
    let mut sql = format!("SELECT {}({}) FROM {}", agg.function(), d.quote_ident(column), target.qualified(engine));
    if let Some(w) = where_clause(engine, q) {
        sql.push_str(" WHERE ");
        sql.push_str(&w);
    }
    sql.push(';');
    sql
}

pub(crate) fn select_part<D: Dialect + ?Sized>(d: &D, target: &TableRef, q: &TableQuery) -> String {
    let engine = d.engine();
    let mut sql = match &q.group {
        Some(col) => {
            let col = d.quote_ident(col);
            format!("SELECT {col}, COUNT(*) AS {} FROM {}", d.quote_ident("count"), target.qualified(engine))
        }
        None => format!("SELECT * FROM {}", target.qualified(engine)),
    };
    if let Some(w) = where_clause(engine, q) {
        sql.push_str(" WHERE ");
        sql.push_str(&w);
    }
    // Grouped: one row per value, in the value's order; the sorts wait.
    if let Some(col) = &q.group {
        let col = d.quote_ident(col);
        sql.push_str(&format!(" GROUP BY {col} ORDER BY {col}"));
        return sql;
    }
    if !q.sorts.is_empty() {
        let keys: Vec<String> =
            q.sorts.iter().map(|(c, desc)| format!("{}{}", d.quote_ident(c), if *desc { " DESC" } else { "" })).collect();
        sql.push_str(" ORDER BY ");
        sql.push_str(&keys.join(", "));
    }
    sql
}

/// The filters as one condition (`a = 1 AND b > 2`, or with `any`
/// `a = 1 OR b > 2`), `None` without filters. A condition with an OR of its own
/// (a MySQL `FLOAT`'s) is in parentheses, and BETWEEN binds tighter than AND
/// and OR, so none needs them added here.
pub fn where_clause(engine: Engine, q: &TableQuery) -> Option<String> {
    if q.filters.is_empty() {
        return None;
    }
    let parts: Vec<String> = q.filters.iter().map(|f| condition_in(engine, f, q.style)).collect();
    let joiner = if q.any { " OR " } else { " AND " };
    Some(parts.join(joiner))
}

/// One filter as SQL.
pub fn condition(engine: Engine, f: &Filter) -> String {
    condition_in(engine, f, LiteralStyle::default())
}

/// [`condition`] with its literals as the session of `style` reads them.
fn condition_in(engine: Engine, f: &Filter, style: LiteralStyle) -> String {
    let d = engine.dialect();
    let col = d.quote_ident(&f.column);
    let lit = |v: &str| d.literal(&f.type_name, Some(v), style);
    // A `money` or `real` value is quoted also when it reads as a number
    // (which needs no escaping), so it takes the column's type: PostgreSQL has
    // no `money = integer`, and compares a `real` with a bare `0.1` as doubles,
    // which finds nothing.
    let typed = ["money", "float4", "real"].iter().any(|t| f.type_name.eq_ignore_ascii_case(t));
    let lit = |v: &str| {
        if engine == Engine::Postgres && let Some(t) = filter_cast(&f.type_name, v) {
            return format!("CAST({} AS {t})", d.quote_literal(v, style));
        }
        let written = lit(v);
        if typed && !written.starts_with('\'') { format!("'{written}'") } else { written }
    };
    // "is" on a type with no equality (from a cell's menu or a saved view)
    // compares the value's text, which is what was shown.
    let compared = match f.kind() {
        FilterKind::Unequal => as_text(engine, &col),
        _ => col.clone(),
    };
    // LIKE patterns: case-insensitive, `!` escapes the wildcards.
    let like = |pattern: String, negate: bool| {
        let pattern = d.quote_literal(&pattern, style);
        match searched_text(engine, &f.type_name, &col, style) {
            Some(shown) => d.like_condition(&shown, &pattern, negate, true),
            None => {
                let text = ValueKind::from_type_name(&f.type_name) == ValueKind::Text;
                d.like_condition(&col, &pattern, negate, text)
            }
        }
    };
    let escaped = escape_like(&f.value);
    // MySQL shows a FLOAT rounded, so `= 0.1` alone finds nothing: the text
    // the server shows is matched too, beside the value as typed.
    let float = engine == Engine::MySql && f.type_name.eq_ignore_ascii_case("FLOAT");
    let shown = || d.quote_literal(&f.value, style);
    match f.op {
        FilterOp::Eq if float => format!("({col} = {} OR CAST({col} AS CHAR) = {})", lit(&f.value), shown()),
        FilterOp::Ne if float => format!("({col} <> {} AND CAST({col} AS CHAR) <> {})", lit(&f.value), shown()),
        FilterOp::Eq => format!("{compared} = {}", lit(&f.value)),
        FilterOp::Ne => format!("{compared} <> {}", lit(&f.value)),
        FilterOp::Gt => format!("{col} > {}", lit(&f.value)),
        FilterOp::Lt => format!("{col} < {}", lit(&f.value)),
        FilterOp::Ge => format!("{col} >= {}", lit(&f.value)),
        FilterOp::Le => format!("{col} <= {}", lit(&f.value)),
        FilterOp::Between => format!("{col} BETWEEN {} AND {}", lit(&f.value), lit(&f.value2)),
        FilterOp::Contains => like(format!("%{escaped}%"), false),
        FilterOp::NotContains => like(format!("%{escaped}%"), true),
        FilterOp::StartsWith => like(format!("{escaped}%"), false),
        FilterOp::EndsWith => like(format!("%{escaped}"), false),
        FilterOp::IsTrue => d.bool_condition(&col, true),
        FilterOp::IsFalse => d.bool_condition(&col, false),
        FilterOp::IsNull => format!("{col} IS NULL"),
        FilterOp::IsNotNull => format!("{col} IS NOT NULL"),
    }
}

/// The text "contains" searches where the column itself isn't what the grid
/// shows: bytes as their hex, a MySQL BIT as its number, Oracle's JSON as it
/// reads. `None`: the column, as the dialect searches it.
fn searched_text(engine: Engine, type_name: &str, col: &str, style: LiteralStyle) -> Option<String> {
    let is = |name: &str| type_name.eq_ignore_ascii_case(name);
    let binary = ValueKind::from_type_name(type_name) == ValueKind::Binary;
    match engine {
        Engine::Postgres if is("bytea") => Some(format!("{} || encode({col}, 'hex')", engine.dialect().quote_literal("\\x", style))),
        Engine::MySql if binary || is("GEOMETRY") || is("VECTOR") => Some(format!("CONCAT('0x', HEX({col}))")),
        Engine::MySql if is("BIT") => Some(format!("CAST({col} + 0 AS CHAR)")),
        Engine::Oracle if is("RAW") => Some(format!("RAWTOHEX({col})")),
        Engine::Oracle if is("JSON") => Some(as_text(engine, col)),
        _ => None,
    }
}

/// Whether "contains" can search a column of type `type_name`: not an Oracle
/// BLOB or VECTOR, whose shown text no condition can be written against.
pub fn can_search(engine: Engine, type_name: &str) -> bool {
    engine != Engine::Oracle || !["BLOB", "VECTOR"].iter().any(|t| type_name.eq_ignore_ascii_case(t))
}

fn escape_like(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for c in v.chars() {
        if matches!(c, '!' | '%' | '_') {
            out.push('!');
        }
        out.push(c);
    }
    out
}

/// A value of a column of type `type_name` as a SQL literal in `engine`:
///
/// - `None` is `NULL`;
/// - numbers are written as they are (when they are numbers);
/// - booleans are `TRUE`/`FALSE` (`1`/`0` on MySQL);
/// - Oracle dates and timestamps are `DATE '…'`, `TO_DATE('…', …)` or
///   `TIMESTAMP '…'`, and hex RAW values `HEXTORAW('…')`;
/// - everything else is a quoted string, which PostgreSQL and MySQL convert
///   to the column's type.
pub fn literal(engine: Engine, type_name: &str, value: Option<&str>) -> String {
    literal_in(engine, type_name, value, LiteralStyle::default())
}

/// Whether no statement can hold this value, so a SQL export leaves its row
/// out and says so: an Oracle BLOB or RAW of more than 2,000 bytes (4,000 hex
/// digits), or a LONG of more than 4,000 bytes. Nothing joins pieces of them
/// that loads everywhere.
pub fn no_literal(engine: Engine, type_name: &str, value: &str) -> bool {
    let base = type_name.split('(').next().unwrap_or(type_name).trim();
    engine == Engine::Oracle
        && value.len() > 4000
        && ["BLOB", "RAW", "LONG", "LONG RAW"].iter().any(|t| base.eq_ignore_ascii_case(t))
}

/// A value in an INSERT handed to be run elsewhere (a file, the clipboard),
/// which each engine's own client must load as it is:
///
/// - MySQL and MariaDB: a string that reads otherwise by the loader's mode or
///   client (a backslash; a CR, which the client drops before a line break; a
///   NUL, which it refuses) is written as its bytes, `_utf8mb4 X'…'`;
/// - Oracle: no `&` (SQL*Plus's variable), no line break inside a value, and
///   no line much over [`ORACLE_CUT`] characters ([`for_a_script`]).
pub fn insert_literal(engine: Engine, type_name: &str, value: Option<&str>, style: LiteralStyle) -> String {
    let written = literal_in(engine, type_name, value, style);
    match engine {
        Engine::Oracle => for_a_script(&written),
        Engine::MySql if written.starts_with('\'') => match value.filter(|v| v.contains(['\\', '\r', '\0'])) {
            Some(v) => {
                let hex: String = v.bytes().map(|b| format!("{b:02X}")).collect();
                format!("_utf8mb4 X'{hex}'")
            }
            None => written,
        },
        _ => written,
    }
}

/// Where an Oracle line is cut: SQL*Plus refuses one over 4,999 characters.
const ORACLE_CUT: usize = 1500;
/// Where a list of columns or values starts its next line.
const ORACLE_LINE: usize = 2000;

/// An INSERT's column names or values, joined by commas; for Oracle over
/// lines of about [`ORACLE_LINE`] characters.
pub fn insert_list(engine: Option<Engine>, items: &[String]) -> String {
    if engine != Some(Engine::Oracle) {
        return items.join(", ");
    }
    let mut out = String::new();
    let mut line = 0;
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            if line + first_line(item) > ORACLE_LINE {
                out.push_str(",\n");
                line = 0;
            } else {
                out.push_str(", ");
                line += 2;
            }
        }
        out.push_str(item);
        line = match item.rfind('\n') {
            Some(at) => item[at + 1..].chars().count(),
            None => line + item.chars().count(),
        };
    }
    out
}

/// One statement of `head` (`INSERT INTO … VALUES`) and its `tuple`, on
/// lines SQL*Plus takes.
pub fn insert_statement(engine: Option<Engine>, head: &str, tuple: &str) -> String {
    let last = head.rsplit('\n').next().unwrap_or(head).chars().count();
    let apart = engine == Some(Engine::Oracle) && last + first_line(tuple) > ORACLE_LINE;
    format!("{head}{}{tuple};", if apart { "\n" } else { " " })
}

fn first_line(s: &str) -> usize {
    s.split('\n').next().unwrap_or(s).chars().count()
}

/// Oracle literals as any client loads them: inside a string an `&`, CR or LF
/// is written apart (`CHR(38)`, `CHR(13)`, `CHR(10)`; in `UNISTR`, `\0026`,
/// `\000D`, `\000A`), and a long string is cut and joined. Lines break only
/// after `||`, so none is empty, ends in `-` or `;`, or starts with `#`.
/// Plain SQL, where `SET DEFINE OFF` would be one tool's own command.
fn for_a_script(sql: &str) -> String {
    fn join(out: &mut String, col: &mut usize) {
        if *col >= ORACLE_CUT {
            out.push_str(" ||\n");
            *col = 0;
        } else {
            out.push_str(" || ");
            *col += 4;
        }
    }
    let mut out = String::with_capacity(sql.len());
    let mut chars = sql.chars().peekable();
    // The characters on the line being written.
    let mut col = 0;
    // The string being read: `UNISTR`'s, or `N'…'`.
    let mut string: Option<(bool, bool)> = None;
    while let Some(c) = chars.next() {
        let Some((unistr, national)) = string else {
            if c == '\'' {
                string = Some((out.ends_with("UNISTR("), out.ends_with('N')));
            }
            // A join already there ends the line when it is long.
            if c == ' ' && col >= ORACLE_CUT && out.ends_with("||") {
                out.push('\n');
                col = 0;
            } else {
                out.push(c);
                col += 1;
            }
            continue;
        };
        if c == '\'' && chars.peek() != Some(&'\'') {
            string = None;
            out.push(c);
            col += 1;
            continue;
        }
        let reopen = if national { "N'" } else { "'" };
        if !unistr && matches!(c, '&' | '\r' | '\n') {
            out.push('\'');
            join(&mut out, &mut col);
            let apart = format!("CHR({})", c as u32);
            col += apart.len();
            out.push_str(&apart);
            join(&mut out, &mut col);
            out.push_str(reopen);
            col += reopen.len();
            continue;
        }
        // One character as it is written, never cut apart.
        let token = match c {
            '\'' => {
                chars.next();
                "''".to_string()
            }
            '&' | '\r' | '\n' => format!("\\{:04X}", c as u32),
            '\\' if unistr => escape(&mut chars),
            c => c.to_string(),
        };
        if col >= ORACLE_CUT {
            out.push_str(if unistr { "')" } else { "'" });
            join(&mut out, &mut col);
            out.push_str(if unistr { "UNISTR('" } else { reopen });
            col += reopen.len();
        }
        col += token.chars().count();
        out.push_str(&token);
    }
    out
}

/// The rest of a `UNISTR` escape whose backslash was read: a backslash, or a
/// UTF-16 unit, with its pair when it is the first of one.
fn escape(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> String {
    if chars.next_if_eq(&'\\').is_some() {
        return "\\\\".into();
    }
    let unit: String = chars.by_ref().take(4).collect();
    let high = u16::from_str_radix(&unit, 16).is_ok_and(|u| (0xD800..0xDC00).contains(&u));
    let mut token = format!("\\{unit}");
    if high && chars.next_if_eq(&'\\').is_some() {
        token.push('\\');
        token.extend(chars.by_ref().take(4));
    }
    token
}

/// [`literal`] as the session of `style` reads it.
pub fn literal_in(engine: Engine, type_name: &str, value: Option<&str>, style: LiteralStyle) -> String {
    engine.dialect().literal(type_name, value, style)
}

/// Whether `value` suits a column of type `type_name`; the message names
/// `column` and what it needs.
pub fn check_value(column: &str, type_name: &str, value: &str) -> Result<(), String> {
    match ValueKind::from_type_name(type_name) {
        ValueKind::Number
            if !is_number(value) && !is_binary_float_value(type_name, value) && !is_postgres_number(type_name, value) =>
        {
            Err(format!("{column} needs a number"))
        }
        ValueKind::Bool if parse_bool(value).is_none() => Err(format!("{column} needs true or false")),
        _ => Ok(()),
    }
}

/// Whether PostgreSQL reads `value`, which is not plain digits, as a number of
/// `type_name`: `money` as the server writes it (`$1,234.50`), and `NaN` and
/// the infinities of `numeric` and the float types. No other engine names a
/// column by these.
fn is_postgres_number(type_name: &str, value: &str) -> bool {
    let upper = type_name.to_ascii_uppercase();
    if upper == "MONEY" {
        return value.chars().any(|c| c.is_ascii_digit());
    }
    matches!(upper.split('(').next(), Some("NUMERIC" | "FLOAT4" | "FLOAT8"))
        && matches!(value.trim().to_ascii_lowercase().as_str(), "nan" | "infinity" | "-infinity")
}

/// Whether `value` is one an Oracle BINARY_FLOAT or BINARY_DOUBLE column
/// holds, `Inf`, `-Inf` and `NaN` included.
pub(crate) fn is_binary_float_value(type_name: &str, value: &str) -> bool {
    matches!(type_name.to_ascii_uppercase().as_str(), "BINARY_FLOAT" | "BINARY_DOUBLE") && value.trim().parse::<f64>().is_ok()
}

/// A zero with a minus sign (a float's `-0`): written bare it is the number
/// zero negated, or plain zero, and the sign is lost, so it is quoted.
pub fn is_negative_zero(v: &str) -> bool {
    let v = v.trim();
    v.starts_with('-') && v.parse::<f64>() == Ok(0.0)
}

/// Whether `type_name` is one of PostgreSQL's `reg*` types: they have no
/// comparison of their own, so a bare string beside one is read as an oid.
fn is_reg_type(type_name: &str) -> bool {
    const REG: [&str; 12] = [
        "regclass", "regcollation", "regconfig", "regdatabase", "regdictionary", "regnamespace", "regoper", "regoperator", "regproc",
        "regprocedure", "regrole", "regtype",
    ];
    REG.iter().any(|t| type_name.eq_ignore_ascii_case(t))
}

/// The type to cast a PostgreSQL filter's value to, where an unknown string
/// isn't read as the column's type: a `reg*`, or a composite (a type of the
/// database's own, its value in parentheses), named as SQL writes it.
fn filter_cast(type_name: &str, value: &str) -> Option<String> {
    if is_reg_type(type_name) {
        return Some(type_name.to_ascii_lowercase());
    }
    let composite = crate::results::is_own_type(type_name) && !type_name.ends_with("[]") && value.starts_with('(') && value.ends_with(')');
    if !composite {
        return None;
    }
    let (schema, name) = type_name.split_once('.')?;
    Some(format!("{}.{}", crate::sql::quote_ident_standard(schema), crate::sql::quote_ident_standard(name)))
}

/// `-12`, `3.5`, `.5`, `1e-3`: what every engine reads as a number.
pub fn is_number(v: &str) -> bool {
    let s = v.trim();
    let s = s.strip_prefix(['-', '+']).unwrap_or(s);
    let (mantissa, exponent) = match s.find(['e', 'E']) {
        Some(i) => (&s[..i], Some(&s[i + 1..])),
        None => (s, None),
    };
    let mut parts = mantissa.splitn(2, '.');
    let int = parts.next().unwrap_or("");
    let frac = parts.next();
    let digits = |p: &str| p.chars().all(|c| c.is_ascii_digit());
    let mantissa_ok = digits(int) && frac.is_none_or(digits) && (!int.is_empty() || frac.is_some_and(|f| !f.is_empty()));
    let exponent_ok = exponent.is_none_or(|e| {
        let e = e.strip_prefix(['-', '+']).unwrap_or(e);
        !e.is_empty() && digits(e)
    });
    mantissa_ok && exponent_ok
}

pub(crate) fn parse_bool(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "true" | "t" | "1" | "yes" | "y" => Some(true),
        "false" | "f" | "0" | "no" | "n" => Some(false),
        _ => None,
    }
}

pub(crate) fn is_hex(v: &str) -> bool {
    let v = v.trim();
    !v.is_empty() && v.len() % 2 == 0 && v.chars().all(|c| c.is_ascii_hexdigit())
}

/// `2026-11-30`
pub(crate) fn is_iso_date(v: &str) -> bool {
    let b = v.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter().enumerate().all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

/// `2026-11-30 19:21:56`, optionally followed by more (fractions, a zone).
pub(crate) fn is_iso_datetime_prefix(v: &str) -> bool {
    let b = v.as_bytes();
    b.len() >= 19
        && is_iso_date(&v[..10])
        && (b[10] == b' ' || b[10] == b'T')
        && b[13] == b':'
        && b[16] == b':'
        && [11, 12, 14, 15, 17, 18].iter().all(|i| b[*i].is_ascii_digit())
}

/// Oracle's typed literal for a date or timestamp written as Jnana shows it.
pub(crate) fn oracle_temporal(upper_type: &str, v: &str) -> Option<String> {
    let v = v.replacen('T', " ", 1);
    let quoted = |s: &str| s.replace('\'', "''");
    if upper_type.starts_with("DATE") {
        if is_iso_date(&v) {
            return Some(format!("DATE '{}'", quoted(&v)));
        }
        if is_iso_datetime_prefix(&v) {
            return Some(format!("TO_DATE('{}', 'YYYY-MM-DD HH24:MI:SS')", quoted(&v[..19])));
        }
        return None;
    }
    if upper_type.starts_with("TIMESTAMP") {
        if is_iso_date(&v) {
            return Some(format!("TIMESTAMP '{} 00:00:00'", quoted(&v)));
        }
        if is_iso_datetime_prefix(&v) {
            return Some(format!("TIMESTAMP '{}'", quoted(&v)));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn orders() -> TableRef {
        TableRef::new("public", "orders")
    }

    fn sorted_query() -> TableQuery {
        TableQuery {
            filters: vec![
                Filter::new("status", "text", FilterOp::Eq, "paid"),
                Filter::new("total", "numeric(12,2)", FilterOp::Gt, "100"),
            ],
            any: false,
            sorts: vec![("total".into(), true)],
            limit: Some(100),
            group: None,
            style: LiteralStyle::default(),
        }
    }

    #[test]
    fn grouped_counts_each_value_and_ignores_the_sorts() {
        let mut q = sorted_query();
        q.group = Some("status".into());
        assert!(q.is_refined());
        let shop = TableRef::new("shop", "orders");
        assert_eq!(
            table_query(Engine::MySql, &shop, &q),
            "SELECT `status`, COUNT(*) AS `count` FROM `shop`.`orders` WHERE `status` = 'paid' AND `total` > 100 \
             GROUP BY `status` ORDER BY `status` LIMIT 100;"
        );
        let count = quote_ident("count", Engine::Postgres);
        assert_eq!(
            table_query(Engine::Postgres, &orders(), &q),
            format!(
                "SELECT status, COUNT(*) AS {count} FROM public.orders WHERE status = 'paid' AND total > 100 \
                 GROUP BY status ORDER BY status LIMIT 100;"
            )
        );
        assert!(table_query_page(Engine::Postgres, &orders(), &q, 100, 100).ends_with("GROUP BY status ORDER BY status LIMIT 100 OFFSET 100;"));
        let mut oq = q.clone();
        oq.filters.clear();
        oq.group = Some("STATUS".into());
        assert!(
            table_query(Engine::Oracle, &TableRef::new("JNANA", "ORDERS"), &oq)
                .ends_with("FROM JNANA.ORDERS GROUP BY STATUS ORDER BY STATUS FETCH FIRST 100 ROWS ONLY;")
        );
        // The count before "Load all" counts the groups.
        assert_eq!(
            table_count_query(Engine::MySql, &shop, &q),
            "SELECT COUNT(*) FROM (SELECT 1 FROM `shop`.`orders` WHERE `status` = 'paid' AND `total` > 100 GROUP BY `status`) g;"
        );
        q.clear();
        assert_eq!(q.group, None);
        assert!(!q.is_refined());
        assert_eq!(table_query(Engine::Postgres, &orders(), &q), "SELECT * FROM public.orders LIMIT 100;");
    }

    #[test]
    fn aggregates_use_the_filters_only() {
        let mut q = sorted_query();
        q.group = Some("status".into());
        let shop = TableRef::new("shop", "orders");
        assert_eq!(
            aggregate_query(Engine::MySql, &shop, &q, Aggregate::Sum, "total"),
            "SELECT SUM(`total`) FROM `shop`.`orders` WHERE `status` = 'paid' AND `total` > 100;"
        );
        assert_eq!(
            aggregate_query(Engine::Postgres, &orders(), &TableQuery::default(), Aggregate::Average, "total"),
            "SELECT AVG(total) FROM public.orders;"
        );
        assert_eq!(
            aggregate_query(Engine::Oracle, &TableRef::new("JNANA", "ORDERS"), &TableQuery::default(), Aggregate::Count, "NOTE"),
            "SELECT COUNT(NOTE) FROM JNANA.ORDERS;"
        );
    }

    #[test]
    fn the_board_query_in_each_dialect() {
        let q = sorted_query();
        assert_eq!(
            table_query(Engine::Postgres, &orders(), &q),
            "SELECT * FROM public.orders WHERE status = 'paid' AND total > 100 ORDER BY total DESC LIMIT 100;"
        );
        assert_eq!(
            table_query(Engine::MySql, &TableRef::new("shop", "orders"), &q),
            "SELECT * FROM `shop`.`orders` WHERE `status` = 'paid' AND `total` > 100 ORDER BY `total` DESC LIMIT 100;"
        );
        let mut oq = q.clone();
        oq.filters[0].column = "STATUS".into();
        oq.filters[0].type_name = "VARCHAR2".into();
        oq.filters[1].column = "TOTAL".into();
        oq.filters[1].type_name = "NUMBER(12,2)".into();
        oq.sorts = vec![("TOTAL".into(), true)];
        assert_eq!(
            table_query(Engine::Oracle, &TableRef::new("JNANA", "ORDERS"), &oq),
            "SELECT * FROM JNANA.ORDERS WHERE STATUS = 'paid' AND TOTAL > 100 ORDER BY TOTAL DESC FETCH FIRST 100 ROWS ONLY;"
        );
    }

    #[test]
    fn plain_any_and_no_limit() {
        let mut q = TableQuery::default();
        // The first page, and each "Load more", is 1,000 rows; the menu
        // offers that and the smaller 100.
        assert_eq!(DEFAULT_TABLE_LIMIT, 1_000);
        assert!(LIMIT_CHOICES.contains(&Some(DEFAULT_TABLE_LIMIT)) && LIMIT_CHOICES.contains(&Some(100)));
        assert_eq!(table_query(Engine::Postgres, &orders(), &q), "SELECT * FROM public.orders LIMIT 1000;");
        q.limit = None;
        assert_eq!(table_query(Engine::Postgres, &orders(), &q), "SELECT * FROM public.orders;");
        q.any = true;
        q.filters = vec![
            Filter::new("status", "text", FilterOp::Eq, "paid"),
            Filter { value2: "9".into(), ..Filter::new("id", "int8", FilterOp::Between, "1") },
        ];
        assert_eq!(
            table_query(Engine::Postgres, &orders(), &q),
            "SELECT * FROM public.orders WHERE status = 'paid' OR id BETWEEN 1 AND 9;"
        );
        assert_eq!(
            table_count_query(Engine::Postgres, &orders(), &q),
            "SELECT COUNT(*) FROM public.orders WHERE status = 'paid' OR id BETWEEN 1 AND 9;"
        );
    }

    #[test]
    fn pages() {
        let q = sorted_query();
        assert!(table_query_page(Engine::Postgres, &orders(), &q, 100, 100).ends_with("ORDER BY total DESC LIMIT 100 OFFSET 100;"));
        assert!(
            table_query_page(Engine::Oracle, &orders(), &TableQuery::default(), 200, 100)
                .ends_with("OFFSET 200 ROWS FETCH NEXT 100 ROWS ONLY;")
        );
    }

    /// PostgreSQL reads a filter's value as the column's type: quoted for a
    /// `real`, cast for a `reg*` and a composite; a minus zero keeps its sign.
    #[test]
    fn a_filter_value_is_read_as_the_column_s_type() {
        let is = |ty: &str, v: &str| condition(Engine::Postgres, &Filter::new("c", ty, FilterOp::Eq, v));
        assert_eq!(is("FLOAT4", "0.1"), "c = '0.1'");
        assert_eq!(is("REGCLASS", "pg_class"), "c = CAST('pg_class' AS regclass)");
        assert_eq!(is("public.pair", "(1,a)"), "c = CAST('(1,a)' AS public.pair)");
        assert_eq!(is("public.mood", "sad"), "c = 'sad'");
        assert_eq!(is("FLOAT8", "-0"), "c = '-0'");
    }

    /// "Contains" searches what the grid shows: bytes as hex, a MySQL BIT as
    /// its number; an Oracle BLOB can't be searched.
    #[test]
    fn contains_searches_the_text_the_grid_shows() {
        let has = |engine, ty: &str| condition(engine, &Filter::new("c", ty, FilterOp::Contains, "41"));
        assert_eq!(has(Engine::MySql, "VARBINARY"), "CONCAT('0x', HEX(`c`)) LIKE '%41%' ESCAPE '!'");
        assert_eq!(has(Engine::MySql, "BIT"), "CAST(`c` + 0 AS CHAR) LIKE '%41%' ESCAPE '!'");
        assert!(has(Engine::Postgres, "bytea").starts_with("E'\\\\x' || encode(c, 'hex') ILIKE "), "{}", has(Engine::Postgres, "bytea"));
        assert!(has(Engine::Oracle, "RAW").contains("RAWTOHEX(\"c\")"), "{}", has(Engine::Oracle, "RAW"));
        assert!(!can_search(Engine::Oracle, "BLOB") && can_search(Engine::MySql, "BLOB"));
    }

    #[test]
    fn literals_are_quoted_and_typed() {
        // Quotes double; MySQL also escapes backslashes.
        let f = Filter::new("note", "text", FilterOp::Eq, "it's \\ here");
        assert_eq!(condition(Engine::Postgres, &f), "note = E'it''s \\\\ here'");
        let f = Filter::new("note", "varchar", FilterOp::Eq, "it's \\ here");
        assert_eq!(condition(Engine::MySql, &f), "`note` = 'it''s \\\\ here'");
        // Under NO_BACKSLASH_ESCAPES the backslash stands for itself.
        let q = TableQuery { filters: vec![f], style: LiteralStyle::from_sql_mode("NO_BACKSLASH_ESCAPES"), ..TableQuery::default() };
        assert_eq!(where_clause(Engine::MySql, &q).as_deref(), Some("`note` = 'it''s \\ here'"));
        // A number column with something that is not a number stays a string.
        assert_eq!(literal(Engine::Postgres, "int4", Some("12")), "12");
        assert_eq!(literal(Engine::Postgres, "int4", Some("1; drop")), "'1; drop'");
        assert_eq!(literal(Engine::Postgres, "bool", Some("t")), "TRUE");
        assert_eq!(literal(Engine::MySql, "BOOLEAN", Some("false")), "0");
        assert_eq!(literal(Engine::Postgres, "uuid", Some("6d36e03f")), "'6d36e03f'");
        assert_eq!(literal(Engine::Oracle, "DATE", Some("2026-11-30 19:21:56")), "TO_DATE('2026-11-30 19:21:56', 'YYYY-MM-DD HH24:MI:SS')");
        assert_eq!(literal(Engine::Oracle, "DATE", Some("2026-11-30")), "DATE '2026-11-30'");
        assert_eq!(
            literal(Engine::Oracle, "TIMESTAMP WITH TIME ZONE", Some("2026-11-30 19:21:56.533168 +00:00")),
            "TIMESTAMP '2026-11-30 19:21:56.533168 +00:00'"
        );
        assert_eq!(literal(Engine::Oracle, "DATE", Some("yesterday")), "'yesterday'");
        assert_eq!(literal(Engine::Oracle, "RAW", Some("0aFF")), "HEXTORAW('0aFF')");
        assert_eq!(literal(Engine::Postgres, "timestamptz", Some("2026-11-30")), "'2026-11-30'");
        assert_eq!(literal(Engine::Postgres, "text", None), "NULL");
    }

    #[test]
    fn like_operators_escape_wildcards() {
        let f = Filter::new("note", "text", FilterOp::Contains, "50%_off!");
        assert_eq!(condition(Engine::Postgres, &f), "note ILIKE '%50!%!_off!!%' ESCAPE '!'");
        let f = Filter::new("NOTE", "VARCHAR2", FilterOp::StartsWith, "a");
        assert_eq!(condition(Engine::Oracle, &f), "UPPER(NOTE) LIKE UPPER('a%') ESCAPE '!'");
        let f = Filter::new("doc", "jsonb", FilterOp::Contains, "x");
        assert_eq!(condition(Engine::Postgres, &f), "CAST(doc AS TEXT) ILIKE '%x%' ESCAPE '!'");
        let f = Filter::new("ref", "uuid", FilterOp::Contains, "6d36");
        assert_eq!(f.kind(), FilterKind::Text);
        assert_eq!(condition(Engine::Postgres, &f), "CAST(ref AS TEXT) ILIKE '%6d36%' ESCAPE '!'");
        let f = Filter::new("note", "text", FilterOp::NotContains, "x");
        assert_eq!(condition(Engine::MySql, &f), "`note` NOT LIKE '%x%' ESCAPE '!'");
    }

    #[test]
    fn null_and_bool_operators() {
        assert_eq!(condition(Engine::Postgres, &Filter::new("a", "text", FilterOp::IsNull, "")), "a IS NULL");
        assert_eq!(condition(Engine::Postgres, &Filter::new("a", "bool", FilterOp::IsTrue, "")), "a IS TRUE");
        assert_eq!(condition(Engine::Oracle, &Filter::new("A", "BOOLEAN", FilterOp::IsFalse, "")), "A = FALSE");
    }

    #[test]
    fn numbers_are_recognized() {
        for ok in ["1", "-1", "+2.5", ".5", "1e3", "1.5E-3", " 7 "] {
            assert!(is_number(ok), "{ok}");
        }
        for bad in ["", "-", ".", "1.2.3", "1e", "abc", "1 2", "0x10"] {
            assert!(!is_number(bad), "{bad}");
        }
    }

    #[test]
    fn operators_and_labels_by_kind() {
        assert_eq!(FilterKind::of("numeric(12,2)"), FilterKind::Number);
        assert_eq!(FilterKind::of("text").glyph(), "Aa");
        assert_eq!(FilterKind::of("int8").glyph(), "#");
        let labels: Vec<&str> = FilterKind::Number
            .operators()
            .iter()
            .map(|op| op.map(|o| o.label(FilterKind::Number)).unwrap_or("—"))
            .collect();
        assert_eq!(labels, ["=", "≠", ">", "<", "between", "—", "is null", "is not null"]);
        assert_eq!(FilterOp::Eq.label(FilterKind::Text), "is");
        assert!(FilterOp::Between.is_word(FilterKind::Number) && !FilterOp::Gt.is_word(FilterKind::Number));
        assert_eq!(FilterOp::Eq.negated(), FilterOp::Ne);
    }

    #[test]
    fn filter_problems() {
        assert_eq!(Filter::new("total", "numeric", FilterOp::Gt, "abc").problem().as_deref(), Some("total needs a number"));
        assert_eq!(Filter::new("total", "numeric", FilterOp::Gt, "").problem().as_deref(), Some("total needs a value"));
        assert!(Filter::new("total", "numeric", FilterOp::IsNull, "").problem().is_none());
        assert!(Filter::new("note", "text", FilterOp::Eq, "").problem().is_none());
    }

    /// What PostgreSQL writes in a number column is a value to filter by.
    #[test]
    fn money_nan_and_infinity_are_filter_values() {
        for (ty, v) in [("MONEY", "$1,234.50"), ("MONEY", "-$0.01"), ("NUMERIC", "NaN"), ("FLOAT8", "-Infinity"), ("FLOAT4", "Infinity")] {
            assert_eq!(Filter::new("n", ty, FilterOp::Eq, v).problem(), None, "{ty} {v}");
        }
        for (ty, v) in [("INT4", "NaN"), ("DECIMAL", "Infinity"), ("MONEY", "abc"), ("NUMERIC", "abc")] {
            assert!(Filter::new("n", ty, FilterOp::Eq, v).problem().is_some(), "{ty} {v}");
        }
        assert_eq!(condition(Engine::Postgres, &Filter::new("n", "MONEY", FilterOp::Gt, "5")), "n > '5'");
        assert_eq!(condition(Engine::Postgres, &Filter::new("n", "NUMERIC", FilterOp::Eq, "NaN")), "n = 'NaN'");
    }

    #[test]
    fn a_mysql_float_is_also_matched_by_the_text_shown() {
        let f = |op| condition(Engine::MySql, &Filter::new("r", "FLOAT", op, "0.1"));
        assert_eq!(f(FilterOp::Eq), "(`r` = 0.1 OR CAST(`r` AS CHAR) = '0.1')");
        assert_eq!(f(FilterOp::Ne), "(`r` <> 0.1 AND CAST(`r` AS CHAR) <> '0.1')");
        assert_eq!(condition(Engine::Oracle, &Filter::new("R", "BINARY_FLOAT", FilterOp::Eq, "0.1")), "R = 0.1");
    }

    #[test]
    fn a_type_of_the_databases_own_is_not_judged_by_its_name() {
        for name in ["public.point_state", "lab.print_job", "interval_lab.mood"] {
            assert_eq!(FilterKind::of(name), FilterKind::Text, "{name}");
        }
        let f = Filter::new("state", "public.point_state", FilterOp::Eq, "1");
        assert_eq!(f.problem(), None);
        assert_eq!(condition(Engine::Postgres, &f), "state = '1'");
        let f = Filter::new("state", "public.point_state", FilterOp::Contains, "on");
        assert_eq!(condition(Engine::Postgres, &f), "CAST(state AS TEXT) ILIKE '%on%' ESCAPE '!'");
    }

    #[test]
    fn no_is_is_offered_where_the_type_has_no_equality() {
        for name in ["JSON", "xml", "POINT", "BOX", "POLYGON[]"] {
            let kind = FilterKind::of(name);
            assert_eq!(kind.default_op(), FilterOp::Contains, "{name}");
            assert!(!kind.operators().contains(&Some(FilterOp::Eq)) && !kind.operators().contains(&Some(FilterOp::Ne)), "{name}");
        }
        assert!(FilterKind::of("JSONB").operators().contains(&Some(FilterOp::Eq)));
        // "Filter by this value" on such a column compares its text.
        let f = Filter::new("doc", "JSON", FilterOp::Eq, "{}");
        assert_eq!(condition(Engine::Postgres, &f), "CAST(doc AS TEXT) = '{}'");
        assert_eq!(condition(Engine::MySql, &f), "CAST(`doc` AS CHAR) = '{}'");
    }

    #[test]
    fn sorts() {
        let mut q = TableQuery::default();
        q.set_sort("total", Some(true));
        q.set_sort("id", Some(false));
        assert_eq!(q.sorts, [("id".to_string(), false)]);
        assert_eq!(q.sort_of("id"), Some(false));
        q.set_sort("id", None);
        assert!(!q.is_refined());
    }
}
