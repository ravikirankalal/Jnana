//! A failed statement's error in parts (phase 14): the server's code and
//! SQLSTATE, message, DETAIL and HINT, read from the text the engine
//! drivers write for it (`describe_error` per engine):
//! - PostgreSQL: `ERROR 42P01: relation "x" does not exist`, then
//!   `DETAIL: …` and `HINT: …` lines;
//! - MySQL / MariaDB: `ERROR 1146 (42S02): Table 'shop.x' doesn't exist`;
//! - Oracle: `ORA-00942: table or view does not exist`, more lines after it
//!   (`ORA-06512: at line 1`, 23ai's `Help: …`) as the detail.
//!
//! Errors Jnana writes itself (a lost session, a stopped run) have no code.

use serde::Serialize;

use crate::{Engine, Outcome, StatementResult};

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct DbError {
    /// The message without its code and severity.
    pub message: String,
    /// The SQLSTATE: PostgreSQL's code (`22012`, `25P02`, `42703`, `42P01`,
    /// `23505`, …), MySQL's (`42S02`); Oracle reports none.
    pub sqlstate: Option<String>,
    /// The engine's own error code: PostgreSQL the SQLSTATE again, MySQL
    /// the error number (`1146`), Oracle `ORA-00942` (or `PLS-00201`).
    pub code: Option<String>,
    /// PostgreSQL's DETAIL; Oracle's lines after the first error.
    pub detail: Option<String>,
    /// PostgreSQL's HINT.
    pub hint: Option<String>,
    /// PostgreSQL's severity (`ERROR`, `FATAL`, `PANIC`).
    pub severity: Option<String>,
    /// Where in the statement the server says the error is: a 0-based
    /// character offset into the statement as sent (PostgreSQL's P field,
    /// which psql's `LINE n:` caret marks). MySQL and Oracle: `None` (the
    /// MySQL protocol has no position; Oracle's driver drops it).
    pub position: Option<usize>,
}

/// The line the PostgreSQL driver adds to an error's text for its P field
/// (1-based, in characters, as the server sends it): `POSITION: 15`. Not
/// for display: [`without_position`] drops it.
pub(crate) const POSITION_LINE: &str = "POSITION: ";

/// `text` (a failed statement's error) without the position line the
/// PostgreSQL driver adds, for display. Other text is returned as it is.
pub fn without_position(text: &str) -> std::borrow::Cow<'_, str> {
    match split_position(text) {
        (rest, Some(_)) => std::borrow::Cow::Owned(rest),
        (_, None) => std::borrow::Cow::Borrowed(text),
    }
}

/// `text` without its position line, and the position (0-based).
fn split_position(text: &str) -> (String, Option<usize>) {
    let mut position = None;
    let kept: Vec<&str> = text
        .split('\n')
        .filter(|l| match l.strip_prefix(POSITION_LINE).and_then(|n| n.trim().parse::<usize>().ok()) {
            Some(p) if position.is_none() => {
                position = Some(p.saturating_sub(1));
                false
            }
            _ => true,
        })
        .collect();
    if position.is_none() {
        return (text.to_string(), None);
    }
    (kept.join("\n"), position)
}

impl DbError {
    /// Reads `text`, the error a statement on `engine` failed with.
    pub fn parse(engine: Engine, text: &str) -> DbError {
        let (text, position) = if engine == Engine::Postgres { split_position(text.trim()) } else { (text.trim().to_string(), None) };
        let text = text.trim();
        let parsed = match engine {
            Engine::Postgres => parse_pg(text),
            Engine::MySql => parse_my(text),
            Engine::Oracle => parse_ora(text),
        };
        let mut e = parsed.unwrap_or_else(|| DbError { message: text.to_string(), ..DbError::default() });
        e.position = position;
        e
    }
}

impl StatementResult {
    /// The error in parts when the statement failed (or its outcome is
    /// unknown); `engine`: the connection's.
    pub fn db_error(&self, engine: Engine) -> Option<DbError> {
        match &self.outcome {
            Outcome::Error(e) | Outcome::Unknown(e) => Some(DbError::parse(engine, e)),
            Outcome::Rows(_) | Outcome::Affected(_) => None,
        }
    }
}

fn is_sqlstate(code: &str) -> bool {
    code.len() == 5 && code.bytes().all(|b| b.is_ascii_digit() || b.is_ascii_uppercase())
}

fn parse_pg(text: &str) -> Option<DbError> {
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    let (severity, rest_first) = first.split_once(' ')?;
    if !matches!(severity, "ERROR" | "FATAL" | "PANIC" | "WARNING") {
        return None;
    }
    let (code, message) = rest_first.split_once(": ")?;
    if !is_sqlstate(code) {
        return None;
    }
    // DETAIL may span lines; HINT follows it.
    let mut message = message.to_string();
    let rest = format!("\n{rest}");
    let (before_hint, hint) = match rest.split_once("\nHINT: ") {
        Some((b, h)) => (b, Some(h.trim().to_string())),
        None => (rest.as_str(), None),
    };
    let detail = match before_hint.split_once("\nDETAIL: ") {
        Some((more, d)) => {
            message.push_str(more.trim_end());
            Some(d.trim().to_string())
        }
        None => {
            message.push_str(before_hint.trim_end());
            None
        }
    };
    Some(DbError {
        message: message.trim().to_string(),
        sqlstate: Some(code.to_string()),
        code: Some(code.to_string()),
        detail: detail.filter(|d| !d.is_empty()),
        hint: hint.filter(|h| !h.is_empty()),
        severity: Some(severity.to_string()),
        position: None,
    })
}

fn parse_my(text: &str) -> Option<DbError> {
    let rest = text.strip_prefix("ERROR ")?;
    let (head, message) = rest.split_once(": ")?;
    let (number, state) = match head.split_once(" (") {
        Some((n, s)) => (n, s.strip_suffix(')').filter(|s| is_sqlstate(s))),
        None => (head, None),
    };
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(DbError {
        message: message.trim().to_string(),
        sqlstate: state.map(str::to_string),
        code: Some(number.to_string()),
        ..DbError::default()
    })
}

/// `ORA-00942`, `PLS-00201`, … at the start of `s`, and the text after
/// its `: `.
fn oracle_code(s: &str) -> Option<(&str, &str)> {
    let (code, message) = s.split_once(": ").or_else(|| s.split_once(':'))?;
    let (prefix, digits) = code.split_once('-')?;
    let ok = (2..=3).contains(&prefix.len())
        && prefix.bytes().all(|b| b.is_ascii_uppercase())
        && digits.len() == 5
        && digits.bytes().all(|b| b.is_ascii_digit());
    ok.then_some((code, message))
}

fn parse_ora(text: &str) -> Option<DbError> {
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    let (code, message) = oracle_code(first.trim())?;
    let rest = rest.trim();
    Some(DbError {
        message: message.trim().to_string(),
        code: Some(code.to_string()),
        detail: (!rest.is_empty()).then(|| rest.to_string()),
        ..DbError::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pg(text: &str) -> DbError {
        DbError::parse(Engine::Postgres, text)
    }

    #[test]
    fn postgres_errors_carry_sqlstate_detail_and_hint() {
        let e = pg("ERROR 22012: division by zero");
        assert_eq!((e.sqlstate.as_deref(), e.code.as_deref(), e.message.as_str()), (Some("22012"), Some("22012"), "division by zero"));
        assert_eq!((e.detail, e.hint, e.severity.as_deref()), (None, None, Some("ERROR")));

        let e = pg("ERROR 25P02: current transaction is aborted, commands ignored until end of transaction block");
        assert_eq!(e.sqlstate.as_deref(), Some("25P02"));

        let e = pg("ERROR 42703: column \"nope\" does not exist\nHINT: Perhaps you meant to reference the column \"t.note\".");
        assert_eq!(e.sqlstate.as_deref(), Some("42703"));
        assert_eq!(e.message, "column \"nope\" does not exist");
        assert_eq!(e.hint.as_deref(), Some("Perhaps you meant to reference the column \"t.note\"."));
        assert_eq!(e.detail, None);

        let e = pg("ERROR 23505: duplicate key value violates unique constraint \"t_pkey\"\nDETAIL: Key (id)=(1) already exists.");
        assert_eq!(e.sqlstate.as_deref(), Some("23505"));
        assert_eq!(e.message, "duplicate key value violates unique constraint \"t_pkey\"");
        assert_eq!(e.detail.as_deref(), Some("Key (id)=(1) already exists."));

        let e = pg("ERROR 42P01: relation \"x\" does not exist\nDETAIL: one\ntwo\nHINT: try this");
        assert_eq!((e.detail.as_deref(), e.hint.as_deref()), (Some("one\ntwo"), Some("try this")));

        // Jnana's own messages have no code.
        let e = pg(crate::SESSION_LOST);
        assert_eq!((e.sqlstate, e.code, e.message.as_str()), (None, None, crate::SESSION_LOST));
        assert_eq!(pg("ERROR: something").code, None);
        assert_eq!(pg("ERROR 22012: division by zero").position, None);
    }

    #[test]
    fn postgres_errors_carry_their_position() {
        // The driver's P line (1-based): a 0-based character offset.
        let text = "ERROR 42P01: relation \"jnana_nope\" does not exist\nPOSITION: 15";
        let e = pg(text);
        assert_eq!(e.position, Some(14));
        assert_eq!(e.message, "relation \"jnana_nope\" does not exist");
        assert_eq!(e.detail, None);
        // After DETAIL and HINT, which keep their text.
        let e = pg("ERROR 42703: column \"nope\" does not exist\nDETAIL: d\nHINT: h\nPOSITION: 8");
        assert_eq!((e.position, e.detail.as_deref(), e.hint.as_deref()), (Some(7), Some("d"), Some("h")));
        // For display, the line goes.
        assert_eq!(without_position(text), "ERROR 42P01: relation \"jnana_nope\" does not exist");
        assert_eq!(without_position("ERROR 22012: division by zero"), "ERROR 22012: division by zero");
        // MySQL and Oracle report none.
        assert_eq!(DbError::parse(Engine::MySql, "ERROR 1064 (42000): You have an error in your SQL syntax").position, None);
        assert_eq!(DbError::parse(Engine::Oracle, "ORA-00942: table or view does not exist").position, None);
        // Through a result, as the terminal reads it.
        let r = StatementResult {
            sql: "SELECT * FROM jnana_nope".into(),
            outcome: Outcome::Error(text.into()),
            elapsed: std::time::Duration::ZERO,
            error_kind: None,
            note: None,
            kind: crate::engine::StatementKind::Read,
            warnings: 0,
            sent: None,
        };
        assert_eq!(r.db_error(Engine::Postgres).and_then(|e| e.position), Some(14));
    }

    #[test]
    fn mysql_errors_carry_number_and_sqlstate() {
        let e = DbError::parse(Engine::MySql, "ERROR 1146 (42S02): Table 'shop.x' doesn't exist");
        assert_eq!((e.code.as_deref(), e.sqlstate.as_deref(), e.message.as_str()), (Some("1146"), Some("42S02"), "Table 'shop.x' doesn't exist"));
        let e = DbError::parse(Engine::MySql, "ERROR 1062 (23000): Duplicate entry '1' for key 'PRIMARY'");
        assert_eq!((e.code.as_deref(), e.sqlstate.as_deref()), (Some("1062"), Some("23000")));
        let e = DbError::parse(Engine::MySql, "ERROR 2013: Lost connection");
        assert_eq!((e.code.as_deref(), e.sqlstate), (Some("2013"), None));
        assert_eq!(DbError::parse(Engine::MySql, "pool timed out").code, None);
    }

    #[test]
    fn oracle_errors_carry_their_code() {
        let e = DbError::parse(Engine::Oracle, "ORA-00942: table or view does not exist");
        assert_eq!((e.code.as_deref(), e.sqlstate, e.message.as_str(), e.detail), (Some("ORA-00942"), None, "table or view does not exist", None));
        let e = DbError::parse(Engine::Oracle, "ORA-01476: divisor is equal to zero\nORA-06512: at line 1\nHelp: https://docs.oracle.com/error-help/db/ora-01476/");
        assert_eq!(e.code.as_deref(), Some("ORA-01476"));
        assert_eq!(e.detail.as_deref(), Some("ORA-06512: at line 1\nHelp: https://docs.oracle.com/error-help/db/ora-01476/"));
        let e = DbError::parse(Engine::Oracle, "PLS-00201: identifier 'NOPE' must be declared");
        assert_eq!(e.code.as_deref(), Some("PLS-00201"));
        assert_eq!(DbError::parse(Engine::Oracle, "Not run: the run was stopped.").code, None);
    }
}
