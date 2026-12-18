//! What a run looked like: its command tag and its error. (Result shapes,
//! row keys and the change from the previous result went with Result
//! history; runs stored before keep those columns, unread.)

use crate::Engine;
use crate::sql::{self, TokenKind};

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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn numbers() {
        assert_eq!(pretty_number("1502"), "1,502");
        assert_eq!(pretty_number("-1234567.50"), "-1,234,567.50");
        assert_eq!(pretty_number("12ab"), "12ab");
    }
}
