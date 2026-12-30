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
    /// which psql's `LINE n:` caret marks). MySQL and MariaDB: where a
    /// syntax error's "near '…' at line n" is found, else `None`. Oracle:
    /// `None` (Jnana's driver drops it).
    pub position: Option<usize>,
}

/// What Jnana says of a connection the other end closed, whatever its driver
/// calls it.
pub const SERVER_CLOSED: &str = "The server closed the connection.";

/// Whether `text` is a driver's words for a closed connection, not an answer
/// of the server's: TLS without its goodbye, an end of file mid-message, a
/// reset. The words themselves stay in Activity and the log.
pub fn is_closed_connection(text: &str) -> bool {
    if ["ERROR ", "FATAL ", "PANIC ", "ORA-"].iter().any(|server| text.starts_with(server)) {
        return false;
    }
    let text = text.to_ascii_lowercase();
    [
        "close_notify",
        "unexpected-eof",
        "unexpected eof",
        "unexpected end of file",
        "early eof",
        "bytes at eof",
        "connection reset by peer",
        "broken pipe",
    ]
    .iter()
    .any(|sign| text.contains(sign))
}

/// The line a driver adds to an error's text for where it is (1-based, in
/// characters: PostgreSQL's P field, or MySQL's near-text found): `POSITION:
/// 15`. Not for display: [`without_position`] drops it.
pub(crate) const POSITION_LINE: &str = "POSITION: ";

/// `text` (a failed statement's error) without the position line a driver
/// adds, for display. Other text is returned as it is.
pub fn without_position(text: &str) -> std::borrow::Cow<'_, str> {
    match split_position(text) {
        (rest, Some(_)) => std::borrow::Cow::Owned(rest),
        (_, None) => std::borrow::Cow::Borrowed(text),
    }
}

/// psql's `LINE n: …` line and the caret under it, for the server's
/// position `position` (a 0-based character offset, [`DbError::position`],
/// [`crate::ActivityEntry::error_position`]) in `sql`, the statement as
/// sent. The terminal and Activity both draw an error's excerpt with it.
/// A long line is cut to psql's 60 characters around the position, with
/// `...` where it was cut. Empty when `position` is past the end of `sql`.
///
/// Only for a position that is the server's own: PostgreSQL's P field, or
/// the text MySQL quotes, found where it says. Never one guessed from a
/// name in the message.
pub fn error_excerpt(sql: &str, position: usize) -> Vec<String> {
    const DISPLAY: usize = 60;
    const RIGHT_CUT: usize = 10;
    if position > sql.chars().count() {
        return Vec::new();
    }
    // As psql shows it: the statement with its `;`.
    let text = format!("{sql};");
    let mut line_no = 1;
    let mut line_start = 0;
    for (i, c) in text.chars().enumerate() {
        if i >= position {
            break;
        }
        if c == '\n' {
            line_no += 1;
            line_start = i + 1;
        }
    }
    let line: Vec<char> = text.chars().skip(line_start).take_while(|&c| c != '\n').collect();
    let mut col = position - line_start;
    let (mut begin, mut end) = (0, line.len());
    let mut lead = "";
    let mut trail = "";
    if line.len() > DISPLAY {
        if col + RIGHT_CUT < DISPLAY {
            end = DISPLAY;
            trail = "...";
        } else {
            end = (col + RIGHT_CUT).min(line.len());
            begin = end.saturating_sub(DISPLAY);
            if begin > 0 {
                lead = "...";
                col = col - begin + 3;
            }
            if end < line.len() {
                trail = "...";
            }
        }
    }
    let shown: String = line[begin..end].iter().collect();
    let prefix = format!("LINE {line_no}: ");
    vec![format!("{prefix}{lead}{shown}{trail}"), format!("{}^", " ".repeat(prefix.len() + col))]
}

/// The server's `position` in `sent` (the statement as sent), moved into
/// `sent.trim()`, the text Activity keeps
/// ([`crate::ActivityEntry::error_position`]). `None` when it falls in the
/// whitespace trimmed off either end, or past the end.
pub(crate) fn trimmed_position(sent: &str, position: usize) -> Option<usize> {
    let lead = sent.chars().take_while(|c| c.is_whitespace()).count();
    let p = position.checked_sub(lead)?;
    (p <= sent.trim().chars().count()).then_some(p)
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
        let (text, position) = if engine == Engine::Oracle { (text.trim().to_string(), None) } else { split_position(text.trim()) };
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

    /// The text the PostgreSQL driver writes (`describe_error`, through its
    /// `error_text`) for a server error with these fields (`position`: the
    /// P field, 1-based characters).
    fn server_error(code: &str, message: &str, position: Option<usize>, hint: Option<&str>) -> String {
        crate::engine::postgres::driver::error_text("ERROR", code, message, None, hint, position)
    }

    /// `select refund_at from orders` as PostgreSQL reports it (psql 17):
    /// the message, and P 8. No HINT: no column is close to the name.
    #[test]
    fn the_servers_position_draws_psqls_line_and_caret() {
        let sql = "select refund_at from orders";
        let raw = server_error("42703", "column \"refund_at\" does not exist", Some(8), None);
        let e = pg(&raw);
        assert_eq!(e.position, Some(7));
        assert_eq!(without_position(&raw), "ERROR 42703: column \"refund_at\" does not exist", "the status text");
        assert_eq!(error_excerpt(sql, 7), ["LINE 1: select refund_at from orders;", "               ^"]);

        // Leading whitespace sent with the statement: the row keeps it
        // trimmed, and the caret stays under the same character.
        let sent = "  \n  select refund_at from orders \n";
        let raw = server_error("42703", "column \"refund_at\" does not exist", Some(13), None);
        let p = trimmed_position(sent, pg(&raw).position.unwrap()).expect("inside the statement");
        assert_eq!(p, 7);
        assert_eq!(error_excerpt(sent.trim(), p), error_excerpt(sql, 7));
        assert_eq!(trimmed_position(sent, 2), None, "inside the trimmed whitespace");
        assert_eq!(trimmed_position(sent, 40), None, "past the end");

        // Characters, not bytes: multi-byte text before the position.
        let sql = "select 'ñandú → 北京' as x, refund_at from orders";
        let at = sql[..sql.find("refund_at").unwrap()].chars().count();
        assert_ne!(at, sql.find("refund_at").unwrap(), "the test needs multi-byte text before it");
        let raw = server_error("42703", "column \"refund_at\" does not exist", Some(at + 1), None);
        let lines = error_excerpt(sql, pg(&raw).position.unwrap());
        assert_eq!(lines[0], format!("LINE 1: {sql};"));
        assert_eq!(lines[1], format!("{}^", " ".repeat("LINE 1: ".len() + at)));

        // A later line: its number, and only that line.
        let sql = "select id,\n       refund_at\nfrom orders";
        let raw = server_error("42703", "column \"refund_at\" does not exist", Some(19), None);
        assert_eq!(error_excerpt(sql, pg(&raw).position.unwrap()), ["LINE 2:        refund_at", "               ^"]);

        // HINT stays in the text; the position line does not.
        let raw = server_error("42703", "column \"nte\" does not exist", Some(8), Some("Perhaps you meant to reference the column \"t.note\"."));
        assert_eq!(
            without_position(&raw),
            "ERROR 42703: column \"nte\" does not exist\nHINT: Perhaps you meant to reference the column \"t.note\"."
        );
    }

    /// No position from the server, no excerpt: never one guessed from the
    /// message's quoted name.
    #[test]
    fn no_position_from_the_server_means_no_excerpt() {
        let raw = server_error("42P01", "relation \"nope\" does not exist", None, None);
        assert_eq!(raw, "ERROR 42P01: relation \"nope\" does not exist");
        assert_eq!(pg(&raw).position, None);
        assert_eq!(DbError::parse(Engine::MySql, "ERROR 1054 (42S22): Unknown column 'refund_at' in 'field list'").position, None);
        assert!(error_excerpt("select 1", 9).is_empty(), "past the end");
        assert_eq!(error_excerpt("select 1", 8).len(), 2, "at the end: the caret under the `;`");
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
