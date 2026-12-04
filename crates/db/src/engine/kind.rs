//! What a statement does, for presentation: the gutter mark, the
//! Statements dialog and a tab's result note (moved from `jnana-query`).
//! Engine-neutral by its words; a dialect may refine it.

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
    /// The kind by the statement's leading words, when no engine is known
    /// (every dialect's default, see [`crate::Dialect::statement_kind`]).
    pub fn of(sql: &str) -> Self {
        classify(sql)
    }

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


#[cfg(test)]
mod tests {
    use super::*;
    use crate::Engine;

    /// The table of the deleted `jnana_query::statements::classify`, per engine.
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
            for e in Engine::ALL {
                assert_eq!(e.dialect().statement_kind(sql), kind, "{e:?}: {sql}");
            }
        }
    }
}
