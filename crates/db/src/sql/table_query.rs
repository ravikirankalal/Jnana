//! A table tab's table query as data ([`TableQuery`]: filters, sorts, limit)
//! and the SQL it stands for, in each engine's dialect.
//!
//! Values are written as literals, never bound: the generated text is what
//! the bar shows in SQL mode, what Copy copies and exactly what runs. Each
//! value is typed by its column's type ([`literal`]), so numbers stay
//! numbers, booleans and Oracle dates get their engine's spelling and
//! everything else is a quoted string.

use super::{quote_ident, quote_literal};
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
    /// Uuid, JSON, binary and the rest: compared as written.
    Other,
}

impl FilterKind {
    pub fn of(type_name: &str) -> Self {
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
            Self::Other => "{}",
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
        }
    }

    /// The operator a new condition on this kind starts with.
    pub fn default_op(self) -> FilterOp {
        match self {
            Self::Bool => FilterOp::IsTrue,
            _ => FilterOp::Eq,
        }
    }
}

impl FilterOp {
    /// The operator as the bar and the popover show it: words for text
    /// (`is`, `contains`), symbols for numbers and dates (`=`, `>`).
    pub fn label(self, kind: FilterKind) -> &'static str {
        let words = matches!(kind, FilterKind::Text | FilterKind::Other);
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
}

/// Rows a table query fetches until the user picks another limit.
pub const DEFAULT_TABLE_LIMIT: usize = 100;

/// The limits the Limit menu offers, `None` being "No limit".
pub const LIMIT_CHOICES: [Option<usize>; 5] = [Some(100), Some(500), Some(1_000), Some(10_000), None];

impl Default for TableQuery {
    fn default() -> Self {
        Self { filters: Vec::new(), any: false, sorts: Vec::new(), limit: Some(DEFAULT_TABLE_LIMIT) }
    }
}

impl TableQuery {
    /// Whether filters or sorts narrow or order the table (the limit aside).
    pub fn is_refined(&self) -> bool {
        !self.filters.is_empty() || !self.sorts.is_empty()
    }

    /// Drops the filters and sorts; the limit stays.
    pub fn clear(&mut self) {
        self.filters.clear();
        self.sorts.clear();
        self.any = false;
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
    let mut sql = select_part(engine, target, q);
    if let Some(limit) = q.limit {
        match engine {
            Engine::Oracle => sql.push_str(&format!(" FETCH FIRST {limit} ROWS ONLY")),
            _ => sql.push_str(&format!(" LIMIT {limit}")),
        }
    }
    sql.push(';');
    sql
}

/// The next `count` rows of a table query after the first `offset`
/// ("Load 100 more"): the same filters and sorts, ignoring its limit.
pub fn table_query_page(engine: Engine, target: &TableRef, q: &TableQuery, offset: usize, count: usize) -> String {
    let mut sql = select_part(engine, target, q);
    match engine {
        Engine::Oracle => sql.push_str(&format!(" OFFSET {offset} ROWS FETCH NEXT {count} ROWS ONLY")),
        _ => sql.push_str(&format!(" LIMIT {count} OFFSET {offset}")),
    }
    sql.push(';');
    sql
}

/// Counts the rows a table query matches, ignoring its limit (asked before
/// "Load all" fetches them).
pub fn table_count_query(engine: Engine, target: &TableRef, q: &TableQuery) -> String {
    let mut sql = format!("SELECT COUNT(*) FROM {}", target.qualified(engine));
    if let Some(w) = where_clause(engine, q) {
        sql.push_str(" WHERE ");
        sql.push_str(&w);
    }
    sql.push(';');
    sql
}

fn select_part(engine: Engine, target: &TableRef, q: &TableQuery) -> String {
    let mut sql = format!("SELECT * FROM {}", target.qualified(engine));
    if let Some(w) = where_clause(engine, q) {
        sql.push_str(" WHERE ");
        sql.push_str(&w);
    }
    if !q.sorts.is_empty() {
        let keys: Vec<String> = q
            .sorts
            .iter()
            .map(|(c, desc)| format!("{}{}", quote_ident(c, engine), if *desc { " DESC" } else { "" }))
            .collect();
        sql.push_str(" ORDER BY ");
        sql.push_str(&keys.join(", "));
    }
    sql
}

/// The filters as one condition (`a = 1 AND b > 2`, or with `any`
/// `a = 1 OR b > 2`), `None` without filters. No condition holds an OR of its
/// own and BETWEEN binds tighter than AND and OR, so none needs parentheses.
pub fn where_clause(engine: Engine, q: &TableQuery) -> Option<String> {
    if q.filters.is_empty() {
        return None;
    }
    let parts: Vec<String> = q.filters.iter().map(|f| condition(engine, f)).collect();
    let joiner = if q.any { " OR " } else { " AND " };
    Some(parts.join(joiner))
}

/// One filter as SQL.
pub fn condition(engine: Engine, f: &Filter) -> String {
    let col = quote_ident(&f.column, engine);
    let lit = |v: &str| literal(engine, &f.type_name, Some(v));
    // LIKE patterns: case-insensitive, `!` escapes the wildcards.
    let like = |pattern: String, negate: bool| {
        let not = if negate { "NOT " } else { "" };
        let pattern = quote_literal(&pattern, engine);
        match engine {
            Engine::Postgres => {
                let text = ValueKind::from_type_name(&f.type_name) == ValueKind::Text;
                let col = if text { col.clone() } else { format!("CAST({col} AS TEXT)") };
                format!("{col} {not}ILIKE {pattern} ESCAPE '!'")
            }
            Engine::MySql => format!("{col} {not}LIKE {pattern} ESCAPE '!'"),
            Engine::Oracle => format!("UPPER({col}) {not}LIKE UPPER({pattern}) ESCAPE '!'"),
        }
    };
    let escaped = escape_like(&f.value);
    match f.op {
        FilterOp::Eq => format!("{col} = {}", lit(&f.value)),
        FilterOp::Ne => format!("{col} <> {}", lit(&f.value)),
        FilterOp::Gt => format!("{col} > {}", lit(&f.value)),
        FilterOp::Lt => format!("{col} < {}", lit(&f.value)),
        FilterOp::Ge => format!("{col} >= {}", lit(&f.value)),
        FilterOp::Le => format!("{col} <= {}", lit(&f.value)),
        FilterOp::Between => format!("{col} BETWEEN {} AND {}", lit(&f.value), lit(&f.value2)),
        FilterOp::Contains => like(format!("%{escaped}%"), false),
        FilterOp::NotContains => like(format!("%{escaped}%"), true),
        FilterOp::StartsWith => like(format!("{escaped}%"), false),
        FilterOp::EndsWith => like(format!("%{escaped}"), false),
        FilterOp::IsTrue => match engine {
            Engine::Oracle => format!("{col} = TRUE"),
            _ => format!("{col} IS TRUE"),
        },
        FilterOp::IsFalse => match engine {
            Engine::Oracle => format!("{col} = FALSE"),
            _ => format!("{col} IS FALSE"),
        },
        FilterOp::IsNull => format!("{col} IS NULL"),
        FilterOp::IsNotNull => format!("{col} IS NOT NULL"),
    }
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
    let Some(v) = value else { return "NULL".into() };
    let upper = type_name.to_ascii_uppercase();
    match ValueKind::from_type_name(type_name) {
        ValueKind::Number if is_number(v) => v.trim().to_string(),
        ValueKind::Bool => match parse_bool(v) {
            Some(b) if engine == Engine::MySql => (if b { "1" } else { "0" }).into(),
            Some(b) => (if b { "TRUE" } else { "FALSE" }).into(),
            None => quote_literal(v, engine),
        },
        ValueKind::Temporal if engine == Engine::Oracle => {
            oracle_temporal(&upper, v.trim()).unwrap_or_else(|| quote_literal(v, engine))
        }
        ValueKind::Binary if engine == Engine::Oracle && is_hex(v) => format!("HEXTORAW('{}')", v.trim()),
        _ => quote_literal(v, engine),
    }
}

/// Whether `value` suits a column of type `type_name`; the message names
/// `column` and what it needs.
pub fn check_value(column: &str, type_name: &str, value: &str) -> Result<(), String> {
    match ValueKind::from_type_name(type_name) {
        ValueKind::Number if !is_number(value) => Err(format!("{column} needs a number")),
        ValueKind::Bool if parse_bool(value).is_none() => Err(format!("{column} needs true or false")),
        _ => Ok(()),
    }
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

fn parse_bool(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "true" | "t" | "1" | "yes" | "y" => Some(true),
        "false" | "f" | "0" | "no" | "n" => Some(false),
        _ => None,
    }
}

fn is_hex(v: &str) -> bool {
    let v = v.trim();
    !v.is_empty() && v.len() % 2 == 0 && v.chars().all(|c| c.is_ascii_hexdigit())
}

/// `2026-11-30`
fn is_iso_date(v: &str) -> bool {
    let b = v.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter().enumerate().all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

/// `2026-11-30 19:21:56`, optionally followed by more (fractions, a zone).
fn is_iso_datetime_prefix(v: &str) -> bool {
    let b = v.as_bytes();
    b.len() >= 19
        && is_iso_date(&v[..10])
        && (b[10] == b' ' || b[10] == b'T')
        && b[13] == b':'
        && b[16] == b':'
        && [11, 12, 14, 15, 17, 18].iter().all(|i| b[*i].is_ascii_digit())
}

/// Oracle's typed literal for a date or timestamp written as Jnana shows it.
fn oracle_temporal(upper_type: &str, v: &str) -> Option<String> {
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
        }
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
        assert_eq!(table_query(Engine::Postgres, &orders(), &q), "SELECT * FROM public.orders LIMIT 100;");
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

    #[test]
    fn literals_are_quoted_and_typed() {
        // Quotes double; MySQL also escapes backslashes.
        let f = Filter::new("note", "text", FilterOp::Eq, "it's \\ here");
        assert_eq!(condition(Engine::Postgres, &f), "note = 'it''s \\ here'");
        let f = Filter::new("note", "varchar", FilterOp::Eq, "it's \\ here");
        assert_eq!(condition(Engine::MySql, &f), "`note` = 'it''s \\\\ here'");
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
