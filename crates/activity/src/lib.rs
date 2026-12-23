//! What the statement log's entries say, for whoever draws or lists them:
//! the server's notices and errors as lines, the one-row-per-query grouping
//! ([`groups`]) and the shell's "go to this query" action.
//!
//! Not here: drawing a tab's Activity (`crates/query`, `tab/log_ui`), the log
//! itself (`crates/connections`).

use jnana_db::ActivityEntry;
use uuid::Uuid;

pub mod groups;

/// What the server said while a statement ran, one line each, verbatim:
/// "NOTICE: …" (PostgreSQL), "Warning (Code 1365): …" (MariaDB, already
/// labelled), DBMS_OUTPUT lines as they are (Oracle); DETAIL and HINT on
/// their own lines.
pub fn notice_lines(e: &ActivityEntry) -> Vec<String> {
    let mut out = Vec::new();
    for n in &e.notices {
        if n.severity == "OUTPUT" {
            out.push(n.message.clone());
            continue;
        }
        if n.message.starts_with(n.severity) {
            out.push(n.message.clone());
        } else {
            out.push(format!("{}: {}", n.severity, n.message));
        }
        out.extend(n.detail.iter().map(|d| format!("DETAIL: {d}")));
        out.extend(n.hint.iter().map(|h| format!("HINT: {h}")));
    }
    out
}

/// The server's own words about a statement that **failed**: the error
/// exactly as it arrived, one line each (QA 24, board `q23-run-failed`).
///
/// The error text lives in [`ActivityEntry::status`]'s `Err`, never in
/// `notices`.
///
/// Only an error the engine's own parser recognises as one of its own is
/// returned, so a driver or transport failure is never drawn in the
/// server's voice: [`jnana_db::error::DbError::parse`] yields a `code` for a
/// real SQL error (PostgreSQL's and MySQL's SQLSTATE, Oracle's `ORA-…`) and
/// none for anything else. The text is returned **raw**, not through that
/// parser, so nothing of what the server said is dropped on the way.
///
/// `LINE n:` and the caret are not the server's words at all: PostgreSQL
/// sends a position, and psql draws the excerpt from it. So does the
/// terminal, and so does this, through the terminal's own renderer
/// ([`jnana_db::error_excerpt`]) — the two draw the same thing because they
/// are the same code. **Only** when the server sent a position
/// ([`ActivityEntry::error_position`]): never a caret guessed from a name
/// quoted in the message. MySQL sends no position, and Jnana's Oracle
/// driver keeps none, so those rows are their text alone.
///
/// The order is psql's, which board `q23-run-failed` shows: the message,
/// then the excerpt pointing into it, then DETAIL and HINT. The server
/// sends all three as one text, so the excerpt goes in after its first
/// line rather than at the end (QA 24d).
pub fn error_lines(e: &ActivityEntry) -> Vec<String> {
    let (Err(text), Some(engine)) = (&e.status, e.engine) else { return Vec::new() };
    if jnana_db::error::DbError::parse(engine, text).code.is_none() {
        return Vec::new();
    }
    let mut out: Vec<String> = text.trim().lines().map(|l| l.trim_end().to_string()).collect();
    if let Some(p) = e.error_position {
        let at = out.len().min(1);
        out.splice(at..at, jnana_db::error_excerpt(&e.sql, p));
    }
    out
}

/// Go to statement (and the palette's recent queries): the shell goes to the
/// query where it lives, its tab or its file at the line; a query with
/// neither opens in a new tab. With `run`, it runs there too.
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = jnana_activity, no_json)]
pub struct OpenActivityQuery {
    pub connection: Option<Uuid>,
    pub sql: String,
    pub name: Option<String>,
    pub run: bool,
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{error_lines, notice_lines};
    use jnana_db::{ActivityEntry, Bind, BoundStatement, Engine, Origin};

    #[test]
    fn notices_read_verbatim_under_the_run() {
        let notice = |severity: &'static str, message: &str, detail: Option<&str>| jnana_db::Notice {
            severity,
            message: message.into(),
            detail: detail.map(str::to_string),
            hint: None,
        };
        let mut e = entry(Origin::User, Ok("3 rows".into()));
        assert!(notice_lines(&e).is_empty());
        e.notices = vec![
            notice("NOTICE", "table is large", Some("7,000 rows")),
            notice("Warning", "Warning (Code 1365): Division by 0", None),
            notice("OUTPUT", "hello", None),
        ];
        assert_eq!(
            notice_lines(&e),
            vec!["NOTICE: table is large", "DETAIL: 7,000 rows", "Warning (Code 1365): Division by 0", "hello"]
        );
    }

    /// A failed statement shows the server's error in full (QA 24), built
    /// from what the driver really writes, through db's own code path, and
    /// sent with the leading whitespace a file run sends: the server sends a
    /// position, not the excerpt's lines (QA 24d).
    #[test]
    fn a_failed_statement_shows_the_servers_error_in_full() {
        let sent = "  \n  select refund_at from orders\n";
        let raw = jnana_db::pg_error_for_test(
            "42703",
            "column \"refund_at\" does not exist",
            Some(13),
            Some("the column was dropped"),
            Some("Perhaps you meant \"orders.refunded_at\"."),
        );
        let e = ActivityEntry::failed_for_test(Engine::Postgres, sent, &raw);
        assert_eq!(e.sql, "select refund_at from orders");
        assert_eq!(e.error_position, Some(7), "the server's position, moved into the trimmed text");

        let lines = error_lines(&e);
        // psql's order: the message, the excerpt pointing into it, then
        // DETAIL and HINT. The caret keeps its leading spaces.
        assert_eq!(lines[0], "ERROR 42703: column \"refund_at\" does not exist");
        assert_eq!(lines[1], "LINE 1: select refund_at from orders;");
        assert_eq!(lines[2], "               ^");
        assert!(lines[3].starts_with("DETAIL"), "DETAIL comes after the excerpt: {lines:?}");
        assert!(lines[4].starts_with("HINT"), "and HINT after that: {lines:?}");
        assert_eq!(lines.len(), 5, "nothing else: {lines:?}");

        // No position, no excerpt: MySQL never sends one and Jnana's Oracle
        // driver keeps none.
        let guessless = ActivityEntry { error_position: None, ..ActivityEntry::failed_for_test(Engine::Postgres, sent, &raw) };
        let lines = error_lines(&guessless);
        assert!(!lines.iter().any(|l| l.starts_with("LINE ") || l.trim() == "^"), "no position, no excerpt: {lines:?}");
        assert_eq!(lines.len(), 3, "the message, DETAIL and HINT alone: {lines:?}");

        // A statement that succeeded has no error to show.
        let ok = ActivityEntry { engine: Some(Engine::Postgres), ..entry(Origin::User, Ok("3 rows".into())) };
        assert!(error_lines(&ok).is_empty());

        // A driver or transport failure is not the server's words.
        let driver = ActivityEntry { engine: Some(Engine::Postgres), ..entry(Origin::User, Err("connection refused (os error 61)".into())) };
        assert!(error_lines(&driver).is_empty(), "a driver error is not the server speaking");

        // With no engine there is no parser to vouch for it either.
        let unknown = ActivityEntry { engine: None, ..ActivityEntry::failed_for_test(Engine::Postgres, sent, &raw) };
        assert!(error_lines(&unknown).is_empty());

        // Notices come while it runs, the error ends it: that order.
        let mut e = ActivityEntry::failed_for_test(Engine::Postgres, sent, &raw);
        e.notices = vec![jnana_db::Notice { severity: "NOTICE", message: "table is large".into(), detail: None, hint: None }];
        let all: Vec<String> = notice_lines(&e).into_iter().chain(error_lines(&e)).collect();
        assert_eq!(all.first().unwrap(), "NOTICE: table is large");
        assert!(all.last().unwrap().starts_with("HINT"), "the error has the last word: {all:?}");
    }

    #[test]
    fn a_bound_statement_copies_with_literals() {
        let stmt = BoundStatement {
            sql: "UPDATE public.orders SET status = $1 WHERE id = $2".into(),
            binds: vec![Bind::new("status", "text", Some("cancelled".into())), Bind::new("id", "int8", Some("10".into()))],
        };
        let e = ActivityEntry { sql: stmt.sql.clone(), binds: Some(Arc::new(stmt)), ..entry(Origin::User, Ok("1 row".into())) };
        assert_eq!(e.literal_sql().as_deref(), Some("UPDATE public.orders SET status = 'cancelled' WHERE id = 10"));
    }

    fn entry(origin: Origin, status: Result<String, String>) -> ActivityEntry {
        ActivityEntry {
            at: chrono::Local::now(),
            connection: "shop".into(),
            seq: 1,
            origin,
            sql: "SELECT *\n  FROM orders".into(),
            elapsed: std::time::Duration::from_millis(12),
            status,
            engine: Some(Engine::Postgres),
            ..Default::default()
        }
    }
}
