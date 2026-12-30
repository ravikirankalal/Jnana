//! The statements of an editor's text, numbered from 1: what the gutter
//! marks, ⌘1–⌘9 run and the Statements dialog (⌘E) lists.
//!
//! The split is the one a run uses ([`jnana_db::sql::split_with_ranges`]),
//! so statement *n* of the file is statement *n* of a "Run file", and a
//! statement's range starts at its first token (after any comment above it).

use std::ops::Range;

use jnana_db::Engine;
pub use jnana_db::StatementKind;
use jnana_db::sql::ServerSettings;

/// Text longer than this has no statement gutter: splitting it on every
/// keystroke would cost more than the marks are worth.
pub const MAX_BYTES: usize = 1024 * 1024;

/// One statement: its bytes (without the `;`) and the lines it covers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Statement {
    range: Range<usize>,
    first_line: usize,
    kind: StatementKind,
    /// The query's name: the `-- jnana: X` line directly above it (phase 12).
    name: Option<String>,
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

    /// The query's name, from the `-- jnana:` comment directly above it.
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }
}

/// The statements of one text, in order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Statements {
    items: Vec<Statement>,
    /// The session's settings the split was made by.
    settings: Option<ServerSettings>,
}

impl Statements {
    /// [`Self::parse_in`] with no session's settings.
    #[cfg(test)]
    pub fn parse(text: &str, engine: impl Into<Option<Engine>>) -> Self {
        Self::parse_in(text, engine, None)
    }

    /// Splits `text` as a run on `engine` would, in a session with
    /// `settings`. Text over [`MAX_BYTES`] has no statements here.
    pub fn parse_in(text: &str, engine: impl Into<Option<Engine>>, settings: Option<ServerSettings>) -> Self {
        let engine: Option<Engine> = engine.into();
        if text.len() > MAX_BYTES {
            return Self { items: Vec::new(), settings };
        }
        let ranges = match engine {
            Some(engine) => jnana_db::sql::split_with_ranges_in(text, engine, settings),
            None => jnana_db::sql::split_ranges(text, &jnana_db::sql::LexRules::STANDARD),
        };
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
            let sql = text.get(range.clone()).unwrap_or_default();
            let kind = match engine {
                Some(engine) => engine.dialect().statement_kind(sql),
                None => StatementKind::of(sql),
            };
            // Without an engine the comment reads as in standard SQL.
            let name = match jnana_db::names::above(text, range.start, engine.unwrap_or(Engine::Postgres)).0 {
                // The table-tab script header is not a query name.
                jnana_db::names::Above::Jnana(name) if !name.starts_with("table-tab") => Some(name),
                _ => None,
            };
            items.push(Statement { range, first_line, kind, name });
        }
        Self { items, settings }
    }

    pub(crate) fn settings(&self) -> Option<ServerSettings> {
        self.settings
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

/// Whether `statement` (number `number`, 1-based) matches the dialog's
/// search: its number, or words of its name and text in any case.
pub fn matches_search(text: &str, statement: &Statement, number: usize, query: &str) -> bool {
    let query = query.trim();
    if query.is_empty() || query == number.to_string() {
        return true;
    }
    let sql = text.get(statement.range.clone()).unwrap_or_default().to_lowercase();
    let name = statement.name().unwrap_or_default().to_lowercase();
    query.to_lowercase().split_whitespace().all(|word| sql.contains(word) || name.contains(word))
}

/// The statement's SQL on one line (runs of white space as one space), as
/// a query row shows it under the name.
pub fn compact_sql(text: &str, statement: &Statement) -> String {
    text.get(statement.range.clone()).unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ")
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
            assert_eq!(Engine::Postgres.dialect().statement_kind(sql), kind, "{sql}");
        }
        let s = Statements::parse(FILE, Engine::Postgres);
        let kinds: Vec<_> = s.iter().map(|s| s.kind()).collect();
        assert_eq!(kinds, vec![Read, Read, Write]);
        assert_eq!(Write.note(), " · writes data");
        assert_eq!(Ddl.note(), " · changes schema");
        assert_eq!(Read.note(), "");
    }

    #[test]
    fn names_come_from_the_jnana_comment_directly_above() {
        let text = "-- jnana: Refunds in the last 7 days\nselect * from refunds;\n\n-- a note\nselect 2;\n\nselect 3;\n";
        let s = Statements::parse(text, Engine::Postgres);
        let names: Vec<_> = s.iter().map(|s| s.name()).collect();
        assert_eq!(names, [Some("Refunds in the last 7 days"), None, None]);
        // ⌘E's filter matches names as well as SQL.
        let first = s.get(0).unwrap();
        assert!(matches_search(text, first, 1, "refunds last"));
        assert!(matches_search(text, first, 1, "7 days"));
        assert!(!matches_search(text, s.get(1).unwrap(), 2, "refunds"));
        assert_eq!(compact_sql("select  a,\n  b from t", &Statements::parse("select  a,\n  b from t", Engine::Postgres).items[0]), "select a, b from t");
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
        assert!(matches_search(FILE, update, 3, "3"));
        assert!(matches_search(FILE, update, 3, "where update"));
        assert!(!matches_search(FILE, update, 3, "select"));
        assert!(matches_search(FILE, update, 3, "  "));
    }
}
