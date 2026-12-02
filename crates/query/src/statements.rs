//! The statements of an editor's text, numbered from 1: what the gutter
//! marks, ⌘1–⌘9 run and the Statements dialog (⌘E) lists.
//!
//! The split is the one a run uses ([`jnana_db::sql::split_with_ranges`]),
//! so statement *n* of the file is statement *n* of a "Run file", and a
//! statement's range starts at its first token (after any comment above it).

use std::ops::Range;

use jnana_db::Engine;

/// Text longer than this has no statement gutter: splitting it on every
/// keystroke would cost more than the marks are worth.
pub const MAX_BYTES: usize = 1024 * 1024;

/// One statement: its bytes (without the `;`) and the lines it covers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Statement {
    range: Range<usize>,
    first_line: usize,
    kind: StatementKind,
}

/// What a statement does, from its leading keyword (past a WITH clause to
/// its main verb): the gutter and the Statements dialog colour writes and
/// schema changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StatementKind {
    /// SELECT, WITH … SELECT, EXPLAIN, SHOW, DESCRIBE, VALUES, and anything
    /// not named below.
    Read,
    /// INSERT, UPDATE, DELETE, MERGE, UPSERT, GRANT, REVOKE.
    Write,
    /// CREATE, ALTER, DROP, TRUNCATE, RENAME.
    Ddl,
}

impl StatementKind {
    /// The tooltip's note after "Run statement 3": " · writes data",
    /// " · changes schema", or nothing for a read.
    pub fn note(self) -> &'static str {
        match self {
            StatementKind::Read => "",
            StatementKind::Write => " · writes data",
            StatementKind::Ddl => " · changes schema",
        }
    }

    /// Writes and schema changes take the warning colour.
    pub fn is_change(self) -> bool {
        self != StatementKind::Read
    }
}

/// Classes `sql` by its leading keyword; a WITH clause is looked past to the
/// verb after its last common table expression.
pub fn classify(sql: &str) -> StatementKind {
    let words = keywords(sql);
    let Some(first) = words.first() else { return StatementKind::Read };
    let verb = if first == "WITH" {
        main_verb_after_with(sql).unwrap_or_else(|| "SELECT".into())
    } else {
        first.clone()
    };
    match verb.as_str() {
        "INSERT" | "UPDATE" | "DELETE" | "MERGE" | "UPSERT" | "GRANT" | "REVOKE" => StatementKind::Write,
        "CREATE" | "ALTER" | "DROP" | "TRUNCATE" | "RENAME" => StatementKind::Ddl,
        _ => StatementKind::Read,
    }
}

/// `sql` without comments, string literals and quoted names, upper-cased.
fn code_only(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len());
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '-' if chars.peek() == Some(&'-') => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
                out.push(' ');
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
                out.push(' ');
            }
            '\'' | '"' | '`' => {
                for d in chars.by_ref() {
                    if d == c {
                        break;
                    }
                }
                out.push_str(" _ ");
            }
            _ => out.extend(c.to_uppercase()),
        }
    }
    out
}

fn keywords(sql: &str) -> Vec<String> {
    code_only(sql)
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty())
        .take(1)
        .map(str::to_string)
        .collect()
}

/// The first SELECT, INSERT, UPDATE, DELETE or MERGE at the WITH clause's
/// own level after a closing parenthesis.
fn main_verb_after_with(sql: &str) -> Option<String> {
    let code = code_only(sql);
    let mut depth = 0i32;
    let mut after_close = false;
    let mut word = String::new();
    let flush = |word: &mut String, depth: i32, after_close: &mut bool| -> Option<String> {
        let w = std::mem::take(word);
        if w.is_empty() {
            return None;
        }
        if depth == 0 && *after_close && matches!(w.as_str(), "SELECT" | "INSERT" | "UPDATE" | "DELETE" | "MERGE") {
            return Some(w);
        }
        *after_close = false;
        None
    };
    for c in code.chars() {
        if c.is_alphanumeric() || c == '_' {
            word.push(c);
            continue;
        }
        if let Some(verb) = flush(&mut word, depth, &mut after_close) {
            return Some(verb);
        }
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                after_close = depth == 0;
            }
            c if c.is_whitespace() => {}
            _ => after_close = false,
        }
    }
    flush(&mut word, depth, &mut after_close)
}

impl Statement {
    /// The statement's bytes in the text, without its terminator.
    pub fn range(&self) -> &Range<usize> {
        &self.range
    }

    /// 0-based line of the statement's first token.
    pub fn first_line(&self) -> usize {
        self.first_line
    }

    /// Read, write or schema change.
    pub fn kind(&self) -> StatementKind {
        self.kind
    }
}

/// The statements of one text, in order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Statements {
    items: Vec<Statement>,
}

impl Statements {
    /// Splits `text` as a run on `engine` would. Text over [`MAX_BYTES`]
    /// has no statements here.
    pub fn parse(text: &str, engine: Engine) -> Self {
        if text.len() > MAX_BYTES {
            return Self::default();
        }
        let ranges = jnana_db::sql::split_with_ranges(text, engine);
        let mut items = Vec::with_capacity(ranges.len());
        // Lines counted once, front to back: the ranges are in order.
        let (mut line, mut at) = (0usize, 0usize);
        let mut advance = |to: usize| {
            line += text.as_bytes()[at..to].iter().filter(|b| **b == b'\n').count();
            at = to;
            line
        };
        for range in ranges {
            let first_line = advance(range.start);
            let kind = classify(text.get(range.clone()).unwrap_or_default());
            items.push(Statement { range, first_line, kind });
        }
        Self { items }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Statement `ix` (0-based).
    pub fn get(&self, ix: usize) -> Option<&Statement> {
        self.items.get(ix)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Statement> {
        self.items.iter()
    }

    /// The statement ⌘↵ runs with the cursor at byte `cursor`: the one
    /// containing it, else the last one before it, else the first
    /// (the rule of [`jnana_db::sql::statement_at`]).
    pub fn at_cursor(&self, cursor: usize) -> Option<usize> {
        self.items
            .iter()
            .position(|s| cursor >= s.range.start && cursor <= s.range.end)
            .or_else(|| self.items.iter().rposition(|s| s.range.end <= cursor))
            .or_else(|| (!self.items.is_empty()).then_some(0))
    }

    /// The statement whose range starts at byte `start`.
    pub fn starting_at(&self, start: usize) -> Option<usize> {
        self.items.iter().position(|s| s.range.start == start)
    }
}

/// A statement's first line, as the Statements dialog lists it (trailing
/// space dropped; the dialog shortens what does not fit).
pub fn first_line_of<'a>(text: &'a str, statement: &Statement) -> &'a str {
    let rest = text.get(statement.range.clone()).unwrap_or_default();
    rest.lines().next().unwrap_or_default().trim_end()
}

/// Whether `statement` (number `number`, 1-based) matches the dialog's
/// search: its number, or words of its text in any case.
pub fn matches_search(text: &str, statement: &Statement, number: usize, query: &str) -> bool {
    let query = query.trim();
    if query.is_empty() || query == number.to_string() {
        return true;
    }
    let sql = text.get(statement.range.clone()).unwrap_or_default().to_lowercase();
    query.to_lowercase().split_whitespace().all(|word| sql.contains(word))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "-- Daily chargebacks\nSELECT 1\nFROM t;\n\nSELECT 2;\n\nUPDATE t SET a = 1\nWHERE b;\n";

    #[test]
    fn statements_are_numbered_with_their_lines() {
        let s = Statements::parse(FILE, Engine::Postgres);
        assert_eq!(s.len(), 3);
        let lines: Vec<_> = s.iter().map(|s| s.first_line()).collect();
        // The comment above the first statement is not part of it.
        assert_eq!(lines, vec![1, 4, 6]);
        assert_eq!(&FILE[s.get(1).unwrap().range().clone()], "SELECT 2");
    }

    #[test]
    fn the_cursor_statement_follows_run_at_cursor() {
        let s = Statements::parse(FILE, Engine::Postgres);
        for cursor in [0, 5, FILE.find("FROM").unwrap(), FILE.find("SELECT 2").unwrap() - 1, FILE.find("UPDATE").unwrap() + 3, FILE.len()] {
            let expected = jnana_db::sql::statement_at(FILE, cursor, Engine::Postgres).and_then(|r| s.starting_at(r.start));
            assert_eq!(s.at_cursor(cursor), expected, "cursor at {cursor}");
        }
        assert_eq!(s.at_cursor(FILE.find("SELECT 2").unwrap() + 2), Some(1));
        assert_eq!(Statements::parse("  ", Engine::Postgres).at_cursor(0), None);
    }

    #[test]
    fn statements_are_classed_by_their_leading_keyword() {
        use StatementKind::*;
        let cases = [
            ("SELECT 1", Read),
            ("  select * from t", Read),
            ("EXPLAIN UPDATE t SET a = 1", Read),
            ("SHOW tables", Read),
            ("DESCRIBE t", Read),
            ("VALUES (1)", Read),
            ("WITH x AS (SELECT 1) SELECT * FROM x", Read),
            ("WITH x AS (SELECT 1), y AS (SELECT 2) DELETE FROM t WHERE id IN (SELECT * FROM y)", Write),
            ("with recursive r(n) as (select 1 union all select n + 1 from r) insert into t select n from r", Write),
            ("WITH x AS (SELECT 'update') SELECT 1", Read),
            ("INSERT INTO t VALUES (1)", Write),
            ("update t set a = 1", Write),
            ("DELETE FROM t", Write),
            ("MERGE INTO t USING s ON (1=1)", Write),
            ("UPSERT INTO t VALUES (1)", Write),
            ("GRANT SELECT ON t TO u", Write),
            ("REVOKE ALL ON t FROM u", Write),
            ("CREATE TABLE t (a int)", Ddl),
            ("ALTER TABLE t ADD b int", Ddl),
            ("DROP VIEW v", Ddl),
            ("TRUNCATE t", Ddl),
            ("RENAME TABLE a TO b", Ddl),
            ("-- delete everything\n/* really */ SELECT 1", Read),
            ("/* SELECT */ UPDATE t SET a = 1", Write),
            ("BEGIN", Read),
            ("", Read),
        ];
        for (sql, kind) in cases {
            assert_eq!(classify(sql), kind, "{sql}");
        }
        let s = Statements::parse(FILE, Engine::Postgres);
        let kinds: Vec<_> = s.iter().map(|s| s.kind()).collect();
        assert_eq!(kinds, vec![Read, Read, Write]);
        assert_eq!(Write.note(), " · writes data");
        assert_eq!(Ddl.note(), " · changes schema");
        assert_eq!(Read.note(), "");
    }

    #[test]
    fn huge_text_has_no_statements() {
        let text = "SELECT 1;\n".repeat(MAX_BYTES / 10 + 1);
        assert!(Statements::parse(&text, Engine::Postgres).is_empty());
    }

    #[test]
    fn the_dialog_shows_first_lines_and_searches_words() {
        let s = Statements::parse(FILE, Engine::Postgres);
        let update = s.get(2).unwrap();
        assert_eq!(first_line_of(FILE, update), "UPDATE t SET a = 1");
        assert!(matches_search(FILE, update, 3, "3"));
        assert!(matches_search(FILE, update, 3, "where update"));
        assert!(!matches_search(FILE, update, 3, "select"));
        assert!(matches_search(FILE, update, 3, "  "));
    }
}
