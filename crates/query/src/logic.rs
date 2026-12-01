//! Pure logic behind the query tab: tab titles, the grid's sort order, and
//! clipboard text. No UI types here, so it is unit-tested directly.

use std::cmp::Ordering;

use jnana_db::ValueKind;
use jnana_db::sql::{TokenKind, tokenize};

/// Longest title a tab shows before it is shortened with an ellipsis.
const TITLE_MAX_CHARS: usize = 40;

/// The tab title for `sql`: the text of a leading comment line, else the first
/// table the SQL names, else `None` (the caller falls back to "Query N").
pub fn derive_title(sql: &str) -> Option<String> {
    if let Some(comment) = leading_comment(sql) {
        return Some(shorten(&comment));
    }
    first_table_name(sql).map(|t| shorten(&t))
}

fn shorten(s: &str) -> String {
    if s.chars().count() <= TITLE_MAX_CHARS {
        return s.to_string();
    }
    let mut out: String = s.chars().take(TITLE_MAX_CHARS - 1).collect();
    out.truncate(out.trim_end().len());
    out.push('…');
    out
}

/// The first line of a comment that opens the text, if it has any words.
fn leading_comment(sql: &str) -> Option<String> {
    let text = sql.trim_start();
    let body = if let Some(rest) = text.strip_prefix("--") {
        rest.lines().next().unwrap_or("")
    } else if let Some(rest) = text.strip_prefix("/*") {
        let end = rest.find("*/").unwrap_or(rest.len());
        rest[..end].lines().map(|l| l.trim().trim_start_matches('*').trim()).find(|l| !l.is_empty()).unwrap_or("")
    } else {
        return None;
    };
    let body = body.trim().trim_start_matches('-').trim();
    (!body.is_empty()).then(|| body.to_string())
}

/// The first (possibly qualified) name after FROM, INTO, UPDATE, JOIN or TABLE.
pub(crate) fn first_table_name(sql: &str) -> Option<String> {
    let tokens: Vec<_> = tokenize(sql, dialect_hint(sql))
        .into_iter()
        .filter(|t| !matches!(t.kind, TokenKind::Whitespace | TokenKind::Comment))
        .collect();
    let text = |i: usize| &sql[tokens[i].start..tokens[i].end];
    // A name followed by `(` (`CREATE TABLE t (`, `INSERT INTO t(a)`) tokenizes as a function.
    let is_name = |i: usize| matches!(tokens[i].kind, TokenKind::Ident | TokenKind::QuotedIdent | TokenKind::Function);
    for i in 0..tokens.len() {
        if tokens[i].kind != TokenKind::Keyword {
            continue;
        }
        let kw = text(i).to_ascii_uppercase();
        if !matches!(kw.as_str(), "FROM" | "INTO" | "UPDATE" | "JOIN" | "TABLE") {
            continue;
        }
        let mut j = i + 1;
        // `CREATE TABLE IF NOT EXISTS x`, `DELETE FROM ONLY x`.
        while j < tokens.len() && tokens[j].kind == TokenKind::Keyword
            && matches!(text(j).to_ascii_uppercase().as_str(), "IF" | "NOT" | "EXISTS" | "ONLY")
        {
            j += 1;
        }
        if j >= tokens.len() || !is_name(j) {
            continue;
        }
        let mut name = unquote(text(j));
        while j + 2 < tokens.len() && text(j + 1) == "." && is_name(j + 2) {
            name.push('.');
            name.push_str(&unquote(text(j + 2)));
            j += 2;
        }
        return Some(name);
    }
    None
}

/// The one table a plain `SELECT … FROM t [alias] [WHERE …]` reads, as
/// `schema.table` with unquoted names lower-cased; `None` for anything else:
/// joins, several FROM items, subqueries, set operations, CTEs, table
/// functions, database links, or a FROM with no table (`dual`).
pub(crate) fn single_source_table(sql: &str, engine: jnana_db::Engine) -> Option<String> {
    let tokens: Vec<_> = tokenize(sql, engine)
        .into_iter()
        .filter(|t| !matches!(t.kind, TokenKind::Whitespace | TokenKind::Comment))
        .collect();
    let text = |i: usize| &sql[tokens[i].start..tokens[i].end];
    let keyword = |i: usize| (tokens[i].kind == TokenKind::Keyword).then(|| text(i).to_ascii_uppercase());
    if tokens.is_empty() || keyword(0)?.as_str() != "SELECT" {
        return None;
    }
    let mut from = None;
    let mut depth = 0i32;
    for i in 1..tokens.len() {
        match text(i) {
            "(" => depth += 1,
            ")" => depth -= 1,
            _ => {}
        }
        match keyword(i).as_deref() {
            Some("SELECT" | "JOIN" | "UNION" | "INTERSECT" | "EXCEPT" | "MINUS" | "LATERAL") => return None,
            Some("FROM") if depth == 0 => {
                if from.replace(i).is_some() {
                    return None;
                }
            }
            _ => {}
        }
    }
    let mut j = from? + 1;
    // A name followed by `(` tokenizes as a function: a table function.
    let is_name = |i: usize| i < tokens.len() && matches!(tokens[i].kind, TokenKind::Ident | TokenKind::QuotedIdent);
    let part = |i: usize| match tokens[i].kind {
        TokenKind::QuotedIdent => unquote(text(i)),
        _ => text(i).to_lowercase(),
    };
    if !is_name(j) {
        return None;
    }
    let mut name = part(j);
    j += 1;
    while j + 1 < tokens.len() && text(j) == "." {
        if !is_name(j + 1) {
            return None;
        }
        name.push('.');
        name.push_str(&part(j + 1));
        j += 2;
    }
    // An optional alias, with or without AS.
    if j < tokens.len() && keyword(j).as_deref() == Some("AS") {
        j += 1;
        if !is_name(j) {
            return None;
        }
        j += 1;
    } else if is_name(j) {
        j += 1;
    }
    // What follows must be a clause (WHERE, ORDER BY, FETCH…) or the end, not
    // another FROM item, a link (`@remote`) or a sample clause.
    match tokens.get(j) {
        None => Some(name),
        Some(t) if matches!(t.kind, TokenKind::Keyword | TokenKind::Semicolon | TokenKind::SlashLine) => Some(name),
        Some(_) => None,
    }
}

/// A table tab's read-only table query on one line, in `engine`'s dialect:
/// `SELECT * FROM <schema>.<name> LIMIT <limit>;` (Oracle: `FETCH FIRST`).
pub fn table_query_sql(engine: jnana_db::Engine, schema: &str, name: &str, limit: usize) -> String {
    let q = |s: &str| jnana_db::sql::quote_ident(s, engine);
    let table = format!("{}.{}", q(schema), q(name));
    match engine {
        jnana_db::Engine::Oracle => format!("SELECT * FROM {table} FETCH FIRST {limit} ROWS ONLY;"),
        _ => format!("SELECT * FROM {table} LIMIT {limit};"),
    }
}

/// Byte ranges of the keywords and numbers in `sql`, for colouring a line
/// of SQL drawn outside the editor (a table tab's table query).
pub(crate) fn keyword_and_number_ranges(sql: &str, engine: jnana_db::Engine) -> Vec<(std::ops::Range<usize>, bool)> {
    tokenize(sql, engine)
        .into_iter()
        .filter_map(|t| match t.kind {
            TokenKind::Keyword => Some((t.start..t.end, true)),
            TokenKind::Number => Some((t.start..t.end, false)),
            _ => None,
        })
        .collect()
}

/// The dialect to tokenize with when the engine is unknown: backticks mean
/// MySQL quoting, otherwise standard double quotes.
pub(crate) fn dialect_hint(sql: &str) -> jnana_db::Engine {
    if sql.contains('`') { jnana_db::Engine::MySql } else { jnana_db::Engine::Postgres }
}

fn unquote(ident: &str) -> String {
    let b = ident.as_bytes();
    if b.len() >= 2 && matches!((b[0], b[b.len() - 1]), (b'"', b'"') | (b'`', b'`') | (b'[', b']')) {
        ident[1..ident.len() - 1].to_string()
    } else {
        ident.to_string()
    }
}

/// `Some((verb, table))` for an UPDATE or DELETE with no WHERE at the top
/// level (a WHERE inside a subquery does not count).
pub fn unbounded_write(stmt: &str) -> Option<(String, Option<String>)> {
    let tokens: Vec<_> = tokenize(stmt, dialect_hint(stmt))
        .into_iter()
        .filter(|t| !matches!(t.kind, TokenKind::Whitespace | TokenKind::Comment))
        .collect();
    let first = tokens.first()?;
    let verb = stmt[first.start..first.end].to_ascii_uppercase();
    if first.kind != TokenKind::Keyword || !matches!(verb.as_str(), "UPDATE" | "DELETE") {
        return None;
    }
    let mut depth = 0i32;
    for t in &tokens {
        let text = &stmt[t.start..t.end];
        match text {
            "(" => depth += 1,
            ")" => depth -= 1,
            _ if depth == 0 && t.kind == TokenKind::Keyword && text.eq_ignore_ascii_case("WHERE") => return None,
            _ => {}
        }
    }
    Some((verb, first_table_name(stmt)))
}

/// Byte ranges of multi-word clauses the editor's SQL grammar does not
/// highlight: `FETCH FIRST|NEXT n ROW|ROWS ONLY|WITH TIES` and `OFFSET n
/// ROW|ROWS` (PostgreSQL and Oracle), plus Oracle's `CONNECT BY [NOCYCLE]`,
/// `START WITH` and `PRIOR`. Words are only marked inside those shapes, so a
/// column named `first` keeps its colour.
pub fn extra_keyword_ranges(sql: &str, engine: jnana_db::Engine) -> Vec<std::ops::Range<usize>> {
    use jnana_db::Engine;
    if engine == Engine::MySql {
        return Vec::new();
    }
    let tokens: Vec<_> = tokenize(sql, engine)
        .into_iter()
        .filter(|t| !matches!(t.kind, TokenKind::Whitespace | TokenKind::Comment))
        .collect();
    let word = |i: usize| tokens.get(i).map(|t| sql[t.start..t.end].to_ascii_uppercase()).unwrap_or_default();
    let is = |i: usize, options: &[&str]| {
        tokens.get(i).is_some_and(|t| !matches!(t.kind, TokenKind::String | TokenKind::QuotedIdent)) && options.contains(&word(i).as_str())
    };
    let mut marks = Vec::new();
    let mut mark = |i: usize| marks.push(tokens[i].start..tokens[i].end);
    let oracle = engine == Engine::Oracle;
    let mut i = 0;
    while i < tokens.len() {
        if is(i, &["FETCH"]) && is(i + 1, &["FIRST", "NEXT"]) {
            mark(i);
            mark(i + 1);
            let mut j = i + 2;
            if !is(j, &["ROW", "ROWS"]) {
                j += 1; // the count
            }
            if is(j, &["PERCENT"]) {
                mark(j);
                j += 1;
            }
            if is(j, &["ROW", "ROWS"]) {
                mark(j);
                j += 1;
                if is(j, &["ONLY"]) {
                    mark(j);
                    j += 1;
                } else if is(j, &["WITH"]) && is(j + 1, &["TIES"]) {
                    mark(j);
                    mark(j + 1);
                    j += 2;
                }
            }
            i = j;
            continue;
        }
        if is(i, &["OFFSET"]) && is(i + 2, &["ROW", "ROWS"]) {
            mark(i);
            mark(i + 2);
            i += 3;
            continue;
        }
        if oracle && is(i, &["CONNECT"]) && is(i + 1, &["BY"]) {
            mark(i);
            mark(i + 1);
            i += 2;
            if is(i, &["NOCYCLE"]) {
                mark(i);
                i += 1;
            }
            continue;
        }
        if oracle && is(i, &["START"]) && is(i + 1, &["WITH"]) {
            mark(i);
            mark(i + 1);
            i += 2;
            continue;
        }
        if oracle && is(i, &["PRIOR"]) {
            mark(i);
        }
        i += 1;
    }
    marks
}

// ---------------------------------------------------------------------------
// Sorting
// ---------------------------------------------------------------------------

/// Ascending order of two cells of a column of `kind`. NULL sorts after every
/// value (as PostgreSQL's default `NULLS LAST` for ascending order), so it
/// sorts first when the order is reversed.
pub fn compare_cells(a: Option<&str>, b: Option<&str>, kind: ValueKind) -> Ordering {
    match (a, b) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(a), Some(b)) => match kind {
            ValueKind::Number => compare_numbers(a, b),
            _ => compare_text(a, b),
        },
    }
}

/// Case-insensitive first, so `apple` and `Apple` sit together, then exact.
fn compare_text(a: &str, b: &str) -> Ordering {
    let fold = |s: &str| s.chars().flat_map(char::to_lowercase).collect::<Vec<_>>();
    if a.is_ascii() && b.is_ascii() {
        a.bytes()
            .map(|c| c.to_ascii_lowercase())
            .cmp(b.bytes().map(|c| c.to_ascii_lowercase()))
            .then_with(|| a.cmp(b))
    } else {
        fold(a).cmp(&fold(b)).then_with(|| a.cmp(b))
    }
}

/// Compares numbers as the server prints them. Plain decimals compare exactly
/// digit by digit, so `NUMERIC(38)` values beyond `f64` precision still order
/// correctly; anything else (`1e10`, `NaN`, `Infinity`) goes through `f64`, and
/// text that is not a number sorts after numbers.
pub fn compare_numbers(a: &str, b: &str) -> Ordering {
    match (Decimal::parse(a), Decimal::parse(b)) {
        (Some(x), Some(y)) => x.cmp(&y),
        _ => match (parse_float(a), parse_float(b)) {
            (Some(x), Some(y)) => x.total_cmp(&y),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => compare_text(a, b),
        },
    }
}

fn parse_float(s: &str) -> Option<f64> {
    let s = s.trim();
    match s.to_ascii_lowercase().as_str() {
        "infinity" | "+infinity" | "inf" => Some(f64::INFINITY),
        "-infinity" | "-inf" => Some(f64::NEG_INFINITY),
        // NaN sorts above infinity in PostgreSQL; total_cmp agrees for positive NaN.
        "nan" => Some(f64::NAN),
        _ => s.replace(',', "").parse().ok(),
    }
}

/// A plain decimal literal, `[-+]digits[.digits]`, normalised for comparison.
#[derive(PartialEq, Eq)]
struct Decimal<'a> {
    negative: bool,
    int: &'a str,
    frac: &'a str,
}

impl<'a> Decimal<'a> {
    fn parse(s: &'a str) -> Option<Self> {
        let s = s.trim();
        let (negative, digits) = match s.as_bytes().first()? {
            b'-' => (true, &s[1..]),
            b'+' => (false, &s[1..]),
            _ => (false, s),
        };
        let (int, frac) = digits.split_once('.').unwrap_or((digits, ""));
        if (int.is_empty() && frac.is_empty())
            || !int.bytes().all(|c| c.is_ascii_digit())
            || !frac.bytes().all(|c| c.is_ascii_digit())
        {
            return None;
        }
        let int = int.trim_start_matches('0');
        let frac = frac.trim_end_matches('0');
        // -0 and 0 are the same number.
        let negative = negative && !(int.is_empty() && frac.is_empty());
        Some(Self { negative, int, frac })
    }

    fn magnitude_cmp(&self, other: &Self) -> Ordering {
        self.int
            .len()
            .cmp(&other.int.len())
            .then_with(|| self.int.cmp(other.int))
            .then_with(|| self.frac.cmp(other.frac))
    }
}

impl Ord for Decimal<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.negative, other.negative) {
            (false, true) => Ordering::Greater,
            (true, false) => Ordering::Less,
            (false, false) => self.magnitude_cmp(other),
            (true, true) => other.magnitude_cmp(self),
        }
    }
}

impl PartialOrd for Decimal<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

// ---------------------------------------------------------------------------
// Clipboard text
// ---------------------------------------------------------------------------

/// One field of tab-separated text as spreadsheets read it: a value holding a
/// tab, a line break or a double quote is quoted, with its quotes doubled.
/// NULL becomes an empty field.
pub fn tsv_field(value: Option<&str>) -> String {
    let Some(v) = value else { return String::new() };
    if v.contains(['\t', '\n', '\r', '"']) {
        format!("\"{}\"", v.replace('"', "\"\""))
    } else {
        v.to_string()
    }
}

/// A row of tab-separated fields (no trailing line break).
pub fn tsv_row<'a>(values: impl IntoIterator<Item = Option<&'a str>>) -> String {
    values.into_iter().map(tsv_field).collect::<Vec<_>>().join("\t")
}

/// One CSV field (RFC 4180): quoted when it holds a comma, a quote or a line
/// break, with its quotes doubled. NULL becomes an empty field.
pub fn csv_field(value: Option<&str>) -> String {
    let Some(v) = value else { return String::new() };
    if v.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", v.replace('"', "\"\""))
    } else {
        v.to_string()
    }
}

/// The text a cell is drawn with: its first line, with tabs as spaces, cut to
/// `max_chars`. Returns `None` when the value needs no change.
pub fn display_text(value: &str, max_chars: usize) -> Option<String> {
    let needs_change = value.len() > max_chars || value.contains(['\n', '\r', '\t']);
    if !needs_change {
        return None;
    }
    let mut out = String::with_capacity(max_chars.min(value.len()) + 3);
    let mut multi_line = false;
    for (n, c) in value.chars().enumerate() {
        if n >= max_chars {
            out.push('…');
            return Some(out);
        }
        match c {
            '\n' | '\r' => {
                multi_line = true;
                break;
            }
            '\t' => out.push(' '),
            c => out.push(c),
        }
    }
    if multi_line {
        out.truncate(out.trim_end().len());
        out.push_str(" …");
    }
    Some(out)
}

/// The SQL laid out by `sqlformat`: clauses on their own lines, two-space
/// indent, keyword case as written, one blank line between statements.
pub fn format_sql(sql: &str) -> String {
    let options = sqlformat::FormatOptions {
        indent: sqlformat::Indent::Spaces(2),
        uppercase: None,
        lines_between_queries: 2,
        ignore_case_convert: None,
    };
    let formatted = sqlformat::format(sql, &sqlformat::QueryParams::None, &options);
    // Keep the text's own trailing newline, if it had one.
    if sql.ends_with('\n') && !formatted.ends_with('\n') { formatted + "\n" } else { formatted }
}

/// How one statement of a run came out, for the status row over the output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepMark {
    /// Rows or a row count came back.
    Ok,
    /// It succeeded with something to look at: the row limit stopped its fetch.
    Warning,
    Failed,
    /// Sent; no answer yet.
    Pending,
}

/// What a run came to: statements answered, and how many warned or failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RunTally {
    ran: usize,
    /// Statements the run was asked to send; more than `ran` when a script
    /// stopped at an error.
    total: usize,
    warnings: usize,
    failed: usize,
}

impl RunTally {
    pub fn new(marks: &[StepMark], total: usize) -> Self {
        let count = |m: StepMark| marks.iter().filter(|x| **x == m).count();
        Self { ran: marks.len(), total: total.max(marks.len()), warnings: count(StepMark::Warning), failed: count(StepMark::Failed) }
    }

    pub fn failed(&self) -> usize {
        self.failed
    }

    /// The row is worth its height when a run sent more than one statement or
    /// any of them warned; a single statement's receipt already says the rest.
    pub fn is_worth_showing(&self) -> bool {
        self.ran > 1 || self.warnings > 0
    }

    /// "Ran 3 statements", or "Ran 2 of 5 statements" when a script stopped.
    pub fn headline(&self) -> String {
        let noun = |n: usize| if n == 1 { "statement" } else { "statements" };
        if self.ran < self.total {
            format!("Ran {} of {} {}", self.ran, self.total, noun(self.total))
        } else {
            format!("Ran {} {}", self.ran, noun(self.ran))
        }
    }

    /// "1 warning", "2 warnings"; `None` without any.
    pub fn warnings_label(&self) -> Option<String> {
        (self.warnings > 0).then(|| format!("{} warning{}", self.warnings, if self.warnings == 1 { "" } else { "s" }))
    }

    /// "1 failed"; `None` when nothing failed.
    pub fn failed_label(&self) -> Option<String> {
        (self.failed > 0).then(|| format!("{} failed", self.failed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_queries_quote_and_limit_per_engine() {
        use jnana_db::Engine;
        assert_eq!(table_query_sql(Engine::Postgres, "public", "orders", 100), "SELECT * FROM public.orders LIMIT 100;");
        assert_eq!(table_query_sql(Engine::Postgres, "public", "Order Items", 100), r#"SELECT * FROM public."Order Items" LIMIT 100;"#);
        assert_eq!(table_query_sql(Engine::MySql, "shop", "orders", 100), "SELECT * FROM `shop`.`orders` LIMIT 100;");
        assert_eq!(table_query_sql(Engine::Oracle, "JNANA", "ORDERS", 100), "SELECT * FROM JNANA.ORDERS FETCH FIRST 100 ROWS ONLY;");
        let marks = keyword_and_number_ranges("SELECT * FROM t LIMIT 100;", Engine::Postgres);
        assert!(marks.contains(&(0..6, true)) && marks.contains(&(22..25, false)), "{marks:?}");
    }

    #[test]
    fn single_source_table_only_for_plain_selects() {
        use jnana_db::Engine::{MySql, Oracle, Postgres};
        let t = |sql: &str| single_source_table(sql, Oracle);
        assert_eq!(t("SELECT * FROM user_tab_columns").as_deref(), Some("user_tab_columns"));
        assert_eq!(t("select a, b from HR.Employees e where a = 1 order by b").as_deref(), Some("hr.employees"));
        assert_eq!(t("SELECT * FROM \"Mixed\" AS m FETCH FIRST 10 ROWS ONLY;").as_deref(), Some("Mixed"));
        assert_eq!(t("SELECT EXTRACT(YEAR FROM d) FROM t").as_deref(), Some("t"));
        assert_eq!(single_source_table("SELECT * FROM `shop`.`orders` LIMIT 5", MySql).as_deref(), Some("shop.orders"));
        assert_eq!(single_source_table("-- note\nSELECT id FROM public.orders WHERE id IN (1, 2)", Postgres).as_deref(), Some("public.orders"));
        for sql in [
            "SELECT * FROM a JOIN b ON a.id = b.id",
            "SELECT * FROM a, b",
            "SELECT * FROM a x, b y",
            "SELECT * FROM a WHERE id IN (SELECT id FROM b)",
            "SELECT * FROM a UNION ALL SELECT * FROM b",
            "WITH x AS (SELECT 1 FROM dual) SELECT * FROM x",
            "SELECT * FROM generate_series(1, 3)",
            "SELECT * FROM t@remote",
            "SELECT 1 FROM dual",
            "SELECT 1",
            "UPDATE t SET a = 1",
            "",
        ] {
            assert_eq!(t(sql), None, "{sql}");
        }
    }

    #[test]
    fn title_from_leading_comment() {
        assert_eq!(derive_title("-- Orders by status\nSELECT 1").as_deref(), Some("Orders by status"));
        assert_eq!(derive_title("  /* Monthly revenue\n * more */ SELECT 1").as_deref(), Some("Monthly revenue"));
        assert_eq!(derive_title("---- dashes ----\nSELECT 1").as_deref(), Some("dashes ----"));
    }

    #[test]
    fn title_from_first_table() {
        assert_eq!(derive_title("SELECT * FROM public.customers LIMIT 5").as_deref(), Some("public.customers"));
        assert_eq!(derive_title("select id from \"Orders\" o join x on true").as_deref(), Some("Orders"));
        assert_eq!(derive_title("UPDATE shop.orders SET a = 1").as_deref(), Some("shop.orders"));
        assert_eq!(derive_title("INSERT INTO `t1` VALUES (1)").as_deref(), Some("t1"));
        assert_eq!(derive_title("CREATE TABLE IF NOT EXISTS logs (id int)").as_deref(), Some("logs"));
    }

    #[test]
    fn title_falls_back() {
        assert_eq!(derive_title("SELECT 1"), None);
        assert_eq!(derive_title(""), None);
        assert_eq!(derive_title("--\nSELECT now()"), None);
    }

    #[test]
    fn long_titles_are_shortened() {
        let t = derive_title(&format!("-- {}", "word ".repeat(20))).unwrap();
        assert!(t.ends_with('…'));
        assert!(t.chars().count() <= TITLE_MAX_CHARS);
    }

    #[test]
    fn oracle_clauses_are_marked() {
        use jnana_db::Engine;
        let words = |sql: &str, engine| extra_keyword_ranges(sql, engine).into_iter().map(|r| sql[r].to_string()).collect::<Vec<_>>();
        assert_eq!(
            words("SELECT * FROM t OFFSET 10 ROWS FETCH NEXT 5 ROWS ONLY", Engine::Oracle),
            ["OFFSET", "ROWS", "FETCH", "NEXT", "ROWS", "ONLY"]
        );
        assert_eq!(words("select * from t fetch first 10 rows with ties", Engine::Postgres), ["fetch", "first", "rows", "with", "ties"]);
        assert_eq!(words("select * from t fetch first row only", Engine::Oracle), ["fetch", "first", "row", "only"]);
        assert_eq!(
            words("SELECT id FROM emp START WITH mgr IS NULL CONNECT BY NOCYCLE PRIOR id = mgr", Engine::Oracle),
            ["START", "WITH", "CONNECT", "BY", "NOCYCLE", "PRIOR"]
        );
        assert!(words("SELECT first, rows FROM t", Engine::Oracle).is_empty());
        assert!(words("SELECT 1 FROM t CONNECT BY level < 3", Engine::Postgres).is_empty());
        assert!(words("SELECT * FROM t FETCH FIRST 1 ROWS ONLY", Engine::MySql).is_empty());
    }

    #[test]
    fn writes_without_where() {
        assert_eq!(unbounded_write("DELETE FROM orders"), Some(("DELETE".into(), Some("orders".into()))));
        assert_eq!(unbounded_write("update shop.t set a = (select 1 where true)"), Some(("UPDATE".into(), Some("shop.t".into()))));
        assert_eq!(unbounded_write("DELETE FROM orders WHERE id = 1"), None);
        assert_eq!(unbounded_write("-- note\nupdate t set a = 1 where b"), None);
        assert_eq!(unbounded_write("SELECT * FROM t"), None);
        assert_eq!(unbounded_write("INSERT INTO t VALUES (1)"), None);
    }

    #[test]
    fn numbers_compare_by_value() {
        use Ordering::*;
        assert_eq!(compare_numbers("9", "10"), Less);
        assert_eq!(compare_numbers("-10", "-9"), Less);
        assert_eq!(compare_numbers("1.50", "1.5"), Equal);
        assert_eq!(compare_numbers("0.0", "-0"), Equal);
        assert_eq!(compare_numbers("007", "7"), Equal);
        assert_eq!(compare_numbers(".5", "0.25"), Greater);
        assert_eq!(compare_numbers("-0.5", "0.1"), Less);
        // Beyond f64 precision.
        assert_eq!(compare_numbers("12345678901234567890123", "12345678901234567890124"), Less);
        assert_eq!(compare_numbers("1e3", "999"), Greater);
        assert_eq!(compare_numbers("Infinity", "1e300"), Greater);
        assert_eq!(compare_numbers("-Infinity", "-1"), Less);
        assert_eq!(compare_numbers("abc", "1"), Greater);
    }

    #[test]
    fn nulls_sort_last_and_text_ignores_case() {
        use Ordering::*;
        assert_eq!(compare_cells(None, Some("a"), ValueKind::Text), Greater);
        assert_eq!(compare_cells(Some("1"), None, ValueKind::Number), Less);
        assert_eq!(compare_cells(None, None, ValueKind::Text), Equal);
        assert_eq!(compare_cells(Some("apple"), Some("Banana"), ValueKind::Text), Less);
        assert_eq!(compare_cells(Some("10"), Some("9"), ValueKind::Text), Less);
        assert_eq!(compare_cells(Some("10"), Some("9"), ValueKind::Number), Greater);
        assert_eq!(compare_cells(Some("Äpfel"), Some("äpfel"), ValueKind::Text), Less);
    }

    #[test]
    fn sorting_a_column() {
        let mut v = vec![Some("10"), None, Some("2"), Some("-1.5"), Some("2.0")];
        v.sort_by(|a, b| compare_cells(*a, *b, ValueKind::Number));
        assert_eq!(v, vec![Some("-1.5"), Some("2"), Some("2.0"), Some("10"), None]);
    }

    #[test]
    fn tsv_quotes_only_when_needed() {
        assert_eq!(tsv_field(Some("plain")), "plain");
        assert_eq!(tsv_field(None), "");
        assert_eq!(tsv_field(Some("")), "");
        assert_eq!(tsv_field(Some("a\tb")), "\"a\tb\"");
        assert_eq!(tsv_field(Some("say \"hi\"")), "\"say \"\"hi\"\"\"");
        assert_eq!(tsv_field(Some("two\nlines")), "\"two\nlines\"");
        assert_eq!(tsv_row([Some("1"), None, Some("x y")]), "1\t\tx y");
    }

    #[test]
    fn csv_fields() {
        assert_eq!(csv_field(Some("")), "");
        assert_eq!(csv_field(None), "");
        assert_eq!(csv_field(Some("plain")), "plain");
        assert_eq!(csv_field(Some("a,b")), "\"a,b\"");
        assert_eq!(csv_field(Some("say \"hi\"")), "\"say \"\"hi\"\"\"");
        assert_eq!(csv_field(Some("a\nb")), "\"a\nb\"");
    }

    #[test]
    fn display_text_keeps_first_line() {
        assert_eq!(display_text("short", 10), None);
        assert_eq!(display_text("one\ntwo", 10).as_deref(), Some("one …"));
        assert_eq!(display_text("a\tb", 10).as_deref(), Some("a b"));
        assert_eq!(display_text("abcdefghijkl", 5).as_deref(), Some("abcde…"));
    }

    #[test]
    fn run_tally_counts_and_words() {
        use StepMark::*;
        let one = RunTally::new(&[Ok], 1);
        assert!(!one.is_worth_showing());
        assert_eq!(one.headline(), "Ran 1 statement");
        let warned = RunTally::new(&[Warning], 1);
        assert!(warned.is_worth_showing());
        assert_eq!(warned.warnings_label().as_deref(), Some("1 warning"));
        let script = RunTally::new(&[Ok, Warning, Ok], 3);
        assert!(script.is_worth_showing());
        assert_eq!(script.headline(), "Ran 3 statements");
        assert_eq!(script.failed_label(), None);
        let stopped = RunTally::new(&[Ok, Failed], 5);
        assert_eq!(stopped.headline(), "Ran 2 of 5 statements");
        assert_eq!(stopped.failed_label().as_deref(), Some("1 failed"));
        assert_eq!(RunTally::new(&[Warning, Warning], 2).warnings_label().as_deref(), Some("2 warnings"));
        // A single failure is the receipt's to report.
        assert!(!RunTally::new(&[Failed], 1).is_worth_showing());
    }

    #[test]
    fn format_sql_lays_out_clauses_and_keeps_statements() {
        let out = format_sql("select id, name from customers where id = 1; select 2;\n");
        assert!(out.contains("select"), "{out}");
        assert!(out.lines().count() > 3, "clauses go on their own lines: {out}");
        assert_eq!(out.matches(';').count(), 2, "{out}");
        assert!(out.ends_with('\n'));
        assert!(!format_sql("select 1").ends_with('\n'));
    }
}
