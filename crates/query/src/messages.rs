//! What a run reports: one entry per statement, errors verbatim, plus notes
//! such as a cancel request or the row limit; a refused run (nothing sent),
//! a statement whose outcome is unknown, and a transaction lost with its
//! session (approved mockups, phase 4).
//!
//! Phase 23 took away the Messages tab these were drawn in. They are not
//! dead: a table tab still shows one in place of its grid, and in a query
//! tab they are what the **agent** is told (`QueryTab::messages`), while
//! the user reads the same news as blocks in the tab's Activity. Whatever
//! goes to one goes to the other, in the same words — if they drift, the
//! agent is told something the user cannot see.

use std::time::Duration;

use jnana_db::{ErrorKind, InFlight, MoreResult, Refusal, RefuseReason, StreamOutcome, StreamSummary, TxnId, fmt, sql};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Success,
    Error,
    Info,
    /// A warning after a statement (the drift note).
    Warning,
    /// The connection dropped while the statement ran: ochre "?".
    Unknown,
    /// Undone with its transaction: muted.
    Muted,
}

/// What kind of trouble a message reports, for a table tab, which shows it
/// in place of its grid rather than as a row (phase 22, TT12/TT13; a query
/// tab's go to its Activity instead).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    /// The server rejected or aborted the statement (its error verbatim).
    Failed,
    /// No connection to run it on: none chosen, not connected, couldn't open one.
    Connect,
    /// The session dropped (before or while it ran).
    Lost,
    /// The gate refused it before it was sent.
    Refused,
    /// The user's cancel reached the server.
    CancelRequested,
    /// The cancel itself failed.
    CancelFailed,
}

/// A titled block under a message: what happened to a statement in flight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detail {
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone)]
pub struct Message {
    pub tone: Tone,
    pub title: String,
    /// Further lines, shown in mono: the server's error text verbatim, or a note.
    pub body: Option<String>,
    pub at: chrono::DateTime<chrono::Local>,
    /// The session dropped; the entry offers Reconnect (and run again).
    pub session_lost: bool,
    /// With `session_lost`: whether "Reconnect and run again" is offered.
    /// Only when nothing of the run reached the server, and never for
    /// Explain (the last run is not what was refused).
    pub offers_run_again: bool,
    /// A titled block (an unknown outcome).
    pub detail: Option<Detail>,
    /// The statement, in a block with "Copy statement" when `copy_sql`.
    pub sql: Option<String>,
    pub copy_sql: bool,
    /// A muted line at the end: "Nothing in this run was sent."
    pub note: Option<String>,
    /// The trouble it reports, if any (a table tab shows it over the grid).
    pub problem: Option<Problem>,
}

impl Message {
    /// `body` is shown without PostgreSQL's trailing "POSITION: n" line
    /// (the server's error text carries it for locating, not reading).
    pub fn new(tone: Tone, title: impl Into<String>, body: Option<String>) -> Self {
        Self {
            tone,
            title: title.into(),
            body: body.map(|b| match jnana_db::error::without_position(&b) {
                std::borrow::Cow::Borrowed(_) => b,
                std::borrow::Cow::Owned(stripped) => stripped,
            }),
            at: chrono::Local::now(),
            session_lost: false,
            offers_run_again: true,
            detail: None,
            sql: None,
            copy_sql: false,
            note: None,
            problem: None,
        }
    }

    /// The same message, marked as reporting `problem`.
    pub fn with_problem(mut self, problem: Problem) -> Self {
        self.problem = Some(problem);
        self
    }
}

/// The note under a refused run.
pub const NOTHING_SENT: &str = "Nothing in this run was sent.";
/// The note under a refusal after earlier parts of a file run were sent.
pub const NOTHING_MORE_SENT: &str = "Nothing more of this run was sent.";
/// The note under a statement refused because its transaction was lost.
pub const OUTSIDE_THE_TXN: &str = "Running it now would commit on its own, outside the transaction you saw.";
/// The note under a run refused while a Manual session waits for Reconnect.
pub const NOTHING_SENT_TO_SERVER: &str = "Nothing was sent to the server.";

/// The Messages entry of a refused run: the reason as the title, the
/// statement, and what was (not) sent.
pub fn for_refusal(r: &Refusal) -> Message {
    let mut m = Message::new(Tone::Error, r.message.clone(), None);
    let note = match r.reason {
        RefuseReason::SessionReplaced { .. } => OUTSIDE_THE_TXN,
        RefuseReason::SessionLost => NOTHING_SENT_TO_SERVER,
        _ => NOTHING_SENT,
    };
    if !matches!(r.reason, RefuseReason::SessionLost) && !r.statement.trim().is_empty() {
        m.sql = Some(r.statement.trim().to_string());
    }
    m.note = Some(note.into());
    m.session_lost = matches!(r.reason, RefuseReason::SessionLost);
    m.problem = Some(if m.session_lost { Problem::Lost } else { Problem::Refused });
    m
}

/// The Messages entry of a statement that was running when the connection
/// closed. `cut`: what closed it ([`jnana_db::commit_cut_by`]). `in_flight`,
/// once the session said what it was: undone with its transaction, or
/// unknown. `reconnected`: Jnana opened a fresh session.
pub fn for_unknown(stmt: &str, cut: &str, in_flight: Option<&InFlight>, lost_writes: Option<(usize, u64)>, reconnected: bool) -> Message {
    let verb = verb(stmt);
    let since = if reconnected { " Jnana reconnected; nothing has run since." } else { "" };
    let mut m = match in_flight {
        Some(InFlight::RolledBack { txn, .. }) => {
            let others = lost_writes.map(|(n, _)| n.saturating_sub(1)).unwrap_or(0);
            let tail = match others {
                0 => String::new(),
                1 => " Neither does the transaction’s other write.".into(),
                n => format!(" Neither do the transaction’s other {n} writes."),
            };
            let mut m = Message::new(Tone::Muted, format!("Rolled back with transaction {txn}"), None);
            m.detail = Some(Detail {
                title: format!("{cut} while this statement ran."),
                body: format!("It ran inside transaction {txn}, which the server rolls back, so it has no effect.{tail}"),
            });
            m
        }
        _ if verb == "COMMIT" => {
            let mut m = Message::new(Tone::Unknown, "Outcome unknown", None);
            m.detail = Some(Detail {
                title: format!("{cut} while COMMIT ran."),
                body: "The transaction may or may not be committed. Check the data before you redo any of it.".into(),
            });
            m
        }
        _ => {
            let mut m = Message::new(Tone::Unknown, "Outcome unknown", None);
            m.detail = Some(Detail {
                title: format!("{cut} while this statement ran."),
                body: format!("It may or may not have changed data. Check before you run it again.{since}"),
            });
            m
        }
    };
    m.sql = Some(stmt.trim().to_string());
    m.copy_sql = true;
    m.problem = Some(Problem::Lost);
    m
}

/// "Not committed. Transaction 7 was lost with nfs-prod’s session." and
/// what the server undid (decision D11).
pub fn for_lost_commit(txn: TxnId, name: &str, commit: bool, writes: Option<(usize, u64)>) -> Message {
    let title = if commit {
        format!("Not committed. Transaction {txn} was lost with {name}’s session.")
    } else {
        format!("Transaction {txn} was lost with {name}’s session, so it is already rolled back.")
    };
    let body = match writes {
        Some((n, rows)) if n > 0 => format!(
            "The session was lost, so the server rolls back its {} ({}). Run them again on the new session if you still need them.",
            plural(n as u64, "write"),
            plural(rows, "row")
        ),
        _ => "The session was lost, so the server rolls it back. Run its statements again on the new session if you still need them.".into(),
    };
    Message::new(Tone::Error, title, Some(body))
}

/// The warning after a statement that turned a safety setting off (D7).
pub fn for_drift(note: &str) -> Message {
    // "Ran as: … FETCH FIRST n ROWS ONLY (Oracle has no LIMIT)" says how the
    // statement was sent, not that anything drifted: muted, like the
    // terminal's "Ran as" line.
    let tone = if note.starts_with(RAN_AS) { Tone::Info } else { Tone::Warning };
    Message::new(tone, note.to_string(), None)
}

/// The severity db gives a DBMS_OUTPUT line (Oracle).
pub const OUTPUT_SEVERITY: &str = "OUTPUT";

/// What the server said while a statement ran, after its entry: one entry
/// per notice (PostgreSQL's RAISE, MariaDB's warnings) titled as the
/// terminal labels it ("WARNING: …", "Warning (Code 1365): …"), its tone by
/// severity, DETAIL and HINT in the body; a statement's DBMS_OUTPUT lines
/// (Oracle) as one entry.
pub fn for_notices(notices: &[jnana_db::Notice]) -> Vec<Message> {
    let mut out = Vec::new();
    let mut output: Vec<&str> = Vec::new();
    let flush = |output: &mut Vec<&str>, out: &mut Vec<Message>| {
        if !output.is_empty() {
            out.push(Message::new(Tone::Info, "DBMS_OUTPUT", Some(output.join("\n"))));
            output.clear();
        }
    };
    for n in notices {
        if n.severity == OUTPUT_SEVERITY {
            output.push(&n.message);
            continue;
        }
        flush(&mut output, &mut out);
        let tone = match n.severity.to_ascii_uppercase().as_str() {
            "WARNING" => Tone::Warning,
            "ERROR" => Tone::Error,
            _ => Tone::Info,
        };
        let (first, rest) = n.message.split_once('\n').unwrap_or((&n.message, ""));
        // MariaDB's messages already carry their label ("Warning (Code n): …").
        let title = if first.starts_with(n.severity) { first.to_string() } else { format!("{}: {first}", n.severity) };
        let mut body: Vec<String> = Vec::new();
        if !rest.is_empty() {
            body.push(rest.to_string());
        }
        body.extend(n.detail.iter().map(|d| format!("DETAIL: {d}")));
        body.extend(n.hint.iter().map(|h| format!("HINT: {h}")));
        out.push(Message::new(tone, title, (!body.is_empty()).then(|| body.join("\n"))));
    }
    flush(&mut output, &mut out);
    out
}

/// How a note that tells what was actually sent starts.
const RAN_AS: &str = "Ran as:";

/// "1 write", "3 writes", "42 rows".
pub fn plural(n: u64, what: &str) -> String {
    format!("{} {what}{}", fmt::count(n), if n == 1 { "" } else { "s" })
}

/// The verb a statement is reported under: `SELECT`, `UPDATE`, or `Statement`.
pub fn verb(stmt: &str) -> String {
    let kw = sql::first_keyword(stmt);
    if kw.is_empty() { "Statement".into() } else { kw }
}

fn rows(n: u64) -> String {
    format!("{} row{}", fmt::count(n), if n == 1 { "" } else { "s" })
}

/// The Messages entry for one statement's result.
pub fn for_summary(r: &StreamSummary, row_limit: usize) -> Message {
    let verb = verb(&r.sql);
    let took = fmt::duration(r.elapsed);
    // Jnana stopped it between two calls: a cancel in its own words, no
    // failure of the server's.
    let cancelled = r.more.iter().find_map(|m| match m {
        MoreResult::Cancelled(e) => Some(e),
        _ => None,
    });
    let cancelled = cancelled.or(match &r.outcome {
        StreamOutcome::Error(e) if r.error_kind == Some(ErrorKind::Cancelled) => Some(e),
        _ => None,
    });
    if let Some(e) = cancelled {
        return Message::new(Tone::Info, format!("{verb} cancelled after {took}"), Some(e.clone()));
    }
    // It failed after its first result.
    let failed_later = r.more.iter().find_map(|m| match m {
        MoreResult::Error(e) => Some(e),
        _ => None,
    });
    if let Some(e) = failed_later {
        return Message::new(Tone::Error, format!("{verb} failed after {took}"), Some(e.clone())).with_problem(Problem::Failed);
    }
    // An Oracle block's own result is a count, and its result sets
    // (DBMS_SQL.RETURN_RESULT) come after it: it returned those.
    let returned = match &r.outcome {
        StreamOutcome::Rows { count, truncated } => Some((Some((*count, *truncated)), 0)),
        StreamOutcome::Affected(n) if r.more.iter().any(|m| matches!(m, MoreResult::Rows(_))) => Some((None, *n)),
        _ => None,
    };
    if let Some((first, mut affected)) = returned {
        // Each result set's rows, the first one's first.
        let mut sets: Vec<_> = first.into_iter().collect();
        for m in &r.more {
            match m {
                MoreResult::Rows(rs) => sets.push((rs.row_count(), rs.truncated)),
                MoreResult::Affected(n) => affected += n,
                MoreResult::Error(_) | MoreResult::Cancelled(_) => {}
            }
        }
        let mut body = Vec::new();
        if sets.len() > 1 {
            body.extend(sets.iter().enumerate().map(|(i, (n, _))| format!("Result {}: {}.", i + 1, rows(*n as u64))));
        }
        if affected > 0 {
            body.push(format!("It also affected {}.", rows(affected)));
        }
        if sets.iter().any(|s| s.1) {
            body.push(format!("Fetch stopped at the {}-row limit. Raise the limit in Preferences to fetch more.", fmt::count(row_limit as u64)));
        }
        let said = match sets.as_slice() {
            [(one, _)] => rows(*one as u64),
            all => format!("{} results", all.len()),
        };
        return Message::new(Tone::Success, format!("{verb} returned {said} in {took}"), (!body.is_empty()).then(|| body.join(" ")));
    }
    match &r.outcome {
        // Said above.
        StreamOutcome::Rows { count, .. } => Message::new(Tone::Success, format!("{verb} returned {} in {took}", rows(*count as u64)), None),
        StreamOutcome::Affected(n) => Message::new(Tone::Success, affected_title(&verb, *n, r.elapsed), None),
        StreamOutcome::Error(e) => {
            Message::new(Tone::Error, format!("{verb} failed after {took}"), Some(e.clone())).with_problem(Problem::Failed)
        }
        // Without its session nothing says why: the tab's own path does.
        StreamOutcome::Unknown(_) => for_unknown(&r.sql, jnana_db::commit_cut_by(None), None, None, false),
    }
}

fn affected_title(verb: &str, n: u64, elapsed: Duration) -> String {
    let took = fmt::duration(elapsed);
    match verb {
        "INSERT" | "UPDATE" | "DELETE" | "MERGE" => format!("{verb} affected {} in {took}", rows(n)),
        _ if n > 0 => format!("{verb} affected {} in {took}", rows(n)),
        _ => format!("{verb} completed in {took}"),
    }
}

/// The note after a script stopped at a statement that failed, or, with
/// `by_request`, that someone cancelled.
pub fn script_stopped(ran: usize, total: usize, by_request: bool) -> Option<Message> {
    (ran < total).then(|| {
        let after = if by_request { crate::Unsent::Stopped.sentence().to_string() } else { "Statements after the error were not sent.".into() };
        Message::new(Tone::Info, format!("Script stopped after statement {ran} of {total}"), Some(after))
    })
}

/// The note after the question of statement `statement` (1-based) of a file
/// run was cancelled: it and the `rest` statements after it were not run.
pub fn stopped_at_confirmation(statement: usize, rest: usize) -> Message {
    let after = match rest {
        0 => String::new(),
        1 => "the statement after it".to_string(),
        n => format!("the {n} statements after it"),
    };
    let body = if rest == 0 {
        "Its confirmation was cancelled, so it wasn’t run.".to_string()
    } else {
        format!("Its confirmation was cancelled, so the run stopped there: it and {after} weren’t run.")
    };
    Message::new(Tone::Info, format!("Statement {statement} wasn’t run"), Some(body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_run_stopped_at_a_confirmation_says_what_was_not_run() {
        let no = stopped_at_confirmation(2, 0);
        assert_eq!((no.title.as_str(), no.body.as_deref()), ("Statement 2 wasn’t run", Some("Its confirmation was cancelled, so it wasn’t run.")));
        let no = stopped_at_confirmation(2, 4);
        assert_eq!(no.body.as_deref(), Some("Its confirmation was cancelled, so the run stopped there: it and the 4 statements after it weren’t run."));
    }

    fn result(sql: &str, outcome: StreamOutcome) -> StreamSummary {
        StreamSummary { kind: jnana_db::Engine::Postgres.dialect().statement_kind(sql), sql: sql.into(), outcome, elapsed: Duration::from_micros(12_400), first_rows_after: None, error_kind: None, note: None, sent: true, notices: Vec::new(), more: Vec::new() }
    }

    #[test]
    fn a_stopped_script_says_where_and_a_leading_comment_is_not_the_verb() {
        let m = script_stopped(2, 5, false).expect("stopped early");
        assert_eq!(m.title, "Script stopped after statement 2 of 5");
        assert_eq!(m.body.as_deref(), Some("Statements after the error were not sent."));
        let m = script_stopped(2, 5, true).expect("stopped early");
        assert_eq!(m.body.as_deref(), Some("Not sent: the run was stopped before its turn."));
        assert!(script_stopped(5, 5, false).is_none(), "a finished script has no note");
        assert_eq!(verb("-- monthly\n/* v2 */ delete from t"), "DELETE");
        assert_eq!(verb("(select 1)"), "SELECT");
        assert_eq!(verb("   "), "Statement");
        let m = for_summary(&result("-- fix\ndelete from t where id = 3", StreamOutcome::Affected(0)), 1000);
        assert_eq!(m.title, "DELETE affected 0 rows in 12.4 ms", "a write says how many rows, even none");
        assert_eq!(plural(1, "write"), "1 write");
        assert_eq!(plural(1200, "row"), "1,200 rows");
    }

    #[test]
    fn titles() {
        let m = for_summary(&result("select * from t", StreamOutcome::Rows { count: 1000, truncated: true }), 1000);
        assert_eq!(m.title, "SELECT returned 1,000 rows in 12.4 ms");
        assert!(m.body.unwrap().starts_with("Fetch stopped at the 1,000-row limit."));
        let m = for_summary(&result("update t set a = 1", StreamOutcome::Affected(1)), 1000);
        assert_eq!(m.title, "UPDATE affected 1 row in 12.4 ms");
        let m = for_summary(&result("create table x (a int)", StreamOutcome::Affected(0)), 1000);
        assert_eq!(m.title, "CREATE completed in 12.4 ms");
        let err = "ERROR: relation \"nope\" does not exist\nSQLSTATE: 42P01\nHINT: check the name";
        let m = for_summary(&result("select * from nope", StreamOutcome::Error(err.into())), 1000);
        assert_eq!(m.tone, Tone::Error);
        assert_eq!(m.body.as_deref(), Some(err));
    }

    #[test]
    fn jnanas_own_cancel_is_told_as_a_cancel_by_its_type() {
        let said = "Cancelled after 500 rows. The server had nothing running.";
        let mut r = result("select * from t", StreamOutcome::Error(said.into()));
        r.error_kind = Some(ErrorKind::Cancelled);
        let m = for_summary(&r, 1000);
        assert_eq!((m.tone, m.title.as_str(), m.body.as_deref()), (Tone::Info, "SELECT cancelled after 12.4 ms", Some(said)));
        // A later result set it stopped at.
        let mut r = result("begin p; end;", StreamOutcome::Affected(1));
        r.more = vec![MoreResult::Cancelled(said.into())];
        assert_eq!(for_summary(&r, 1000).tone, Tone::Info);
    }

    #[test]
    fn a_statement_with_several_results_says_how_many() {
        let set = |n: usize| MoreResult::Rows(jnana_db::ResultSet { columns: vec![jnana_db::Column::new("id", "int")], cells: vec![Some("1".into()); n], truncated: false });
        let mut call = result("call p()", StreamOutcome::Rows { count: 3, truncated: false });
        call.more = vec![set(1), MoreResult::Affected(0)];
        let m = for_summary(&call, 1000);
        assert_eq!(m.title, "CALL returned 2 results in 12.4 ms");
        assert_eq!(m.body.as_deref(), Some("Result 1: 3 rows. Result 2: 1 row."));
        let mut block = result("begin p; end;", StreamOutcome::Affected(0));
        block.more = vec![set(2), set(1)];
        let m = for_summary(&block, 1000);
        assert_eq!((m.title.as_str(), m.body.as_deref()), ("BEGIN returned 2 results in 12.4 ms", Some("Result 1: 2 rows. Result 2: 1 row.")));
        call.more.push(MoreResult::Error("ERROR 1062: duplicate".into()));
        let m = for_summary(&call, 1000);
        assert_eq!((m.tone, m.body.as_deref()), (Tone::Error, Some("ERROR 1062: duplicate")));
    }

    /// PostgreSQL's "POSITION: n" line is for locating the error, never shown.
    #[test]
    fn a_failed_statement_shows_its_error_without_the_position_line() {
        let err = "ERROR: column \"nmae\" does not exist\nSQLSTATE: 42703\nPOSITION: 8";
        let m = for_summary(&result("select nmae from t", StreamOutcome::Error(err.into())), 1000);
        assert_eq!(m.body.as_deref(), Some("ERROR: column \"nmae\" does not exist\nSQLSTATE: 42703"));
        let m = Message::new(Tone::Error, "Couldn’t explain", Some("syntax error at or near \"form\"\nPOSITION: 10".into()));
        assert_eq!(m.body.as_deref(), Some("syntax error at or near \"form\""));
        // Text without one is kept as it is.
        assert_eq!(Message::new(Tone::Error, "x", Some("ORA-00942: table or view does not exist".into())).body.as_deref(), Some("ORA-00942: table or view does not exist"));
    }

    #[test]
    fn ran_as_notes_are_neutral_and_drift_warns() {
        let ran_as = for_drift("Ran as: select * from t FETCH FIRST 10 ROWS ONLY (Oracle has no LIMIT)");
        assert_eq!(ran_as.tone, Tone::Info);
        assert_eq!(for_drift("The session's schema changed to HR").tone, Tone::Warning);
    }

    #[test]
    fn refusals_say_nothing_was_sent() {
        use jnana_db::{Refusal, RefuseReason};
        let r = Refusal {
            reason: RefuseReason::ReadOnly,
            statement: "DELETE FROM t;".into(),
            message: "reports is read-only, so this statement was not run.".into(),
        };
        let m = for_refusal(&r);
        assert_eq!(m.tone, Tone::Error);
        assert_eq!(m.title, r.message);
        assert_eq!(m.sql.as_deref(), Some("DELETE FROM t;"));
        assert_eq!(m.note.as_deref(), Some(NOTHING_SENT));
        let lost = Refusal { reason: RefuseReason::SessionLost, statement: "SELECT 1".into(), message: "nfs-prod lost its session. Reconnect to continue.".into() };
        let m = for_refusal(&lost);
        assert_eq!(m.note.as_deref(), Some(NOTHING_SENT_TO_SERVER));
        assert!(m.session_lost && m.sql.is_none());
    }

    #[test]
    fn unknown_outcomes() {
        let m = for_summary(&result("update t set a = 1", StreamOutcome::Unknown("connection reset".into())), 1000);
        assert_eq!((m.tone, m.title.as_str()), (Tone::Unknown, "Outcome unknown"));
        assert_eq!(m.detail.as_ref().unwrap().title, "The connection dropped while this statement ran.");
        assert!(m.copy_sql);
        let dropped = "The connection dropped";
        let m = for_unknown("update t set a = 1", dropped, None, None, true);
        assert_eq!(
            m.detail.unwrap().body,
            "It may or may not have changed data. Check before you run it again. Jnana reconnected; nothing has run since."
        );
        let m = for_unknown("COMMIT", dropped, None, None, true);
        assert_eq!(m.detail.unwrap().title, "The connection dropped while COMMIT ran.");
        // Cancelling closed it: said so, from why the session ended.
        let stopped = jnana_db::commit_cut_by(Some(&jnana_db::SessionEnd::Stop));
        let m = for_unknown("COMMIT", stopped, None, None, false);
        assert_eq!(m.detail.unwrap().title, "Cancelling closed the connection while COMMIT ran.");
        let txn = jnana_db::TxnId::for_test(7);
        let rolled = InFlight::RolledBack { statement: "update t set a = 1".into(), txn };
        let m = for_unknown("update t set a = 1", dropped, Some(&rolled), Some((3, 42)), true);
        assert_eq!((m.tone, m.title.as_str()), (Tone::Muted, "Rolled back with transaction 7"));
        assert_eq!(
            m.detail.unwrap().body,
            "It ran inside transaction 7, which the server rolls back, so it has no effect. Neither do the transaction’s other 2 writes."
        );
    }

    #[test]
    fn a_lost_commit() {
        let m = for_lost_commit(jnana_db::TxnId::for_test(7), "nfs-prod", true, Some((3, 42)));
        assert_eq!(m.title, "Not committed. Transaction 7 was lost with nfs-prod’s session.");
        assert_eq!(
            m.body.as_deref(),
            Some("The session was lost, so the server rolls back its 3 writes (42 rows). Run them again on the new session if you still need them.")
        );
    }
}

/// The disabled Cancel's tooltip on a connection that can't stop
/// statements (approved `CancelUnavailable`, C1): its title, then its lines.
pub fn cancel_unavailable_copy(name: &str, why: &jnana_db::CancelUnavailable) -> (String, Vec<String>) {
    use jnana_db::CancelUnavailable as U;
    let title = format!("Cancel isn’t available on {name}");
    // The tooltip of the toolbar's Cancel.
    let runs_on = "Press Cancel twice to close the connection instead.".to_string();
    let lines = match why {
        U::NoPrivilege { privilege, user } => vec![
            format!("Stopping a statement on this server needs the {privilege} privilege, and {user} doesn’t have it."),
            runs_on,
            "Ask your DBA for the privilege.".to_string(),
        ],
        U::SessionIdUnknown { user } => vec![
            format!(
                "Stopping a statement on this server needs the session’s serial number, and {user} can’t read it (DBMS_DEBUG_JDWP isn’t available)."
            ),
            runs_on,
        ],
        U::ServerTooOld { version } => {
            vec![format!("Stopping a statement needs Oracle 18c or later; this server is {version}."), runs_on]
        }
        U::LaneFailed { message } => vec![
            "Jnana couldn’t open the extra connection it uses to stop statements. It tries again on the next Cancel.".to_string(),
            message.clone(),
        ],
    };
    (title, lines)
}

#[cfg(test)]
mod cancel_copy_tests {
    use super::*;

    #[test]
    fn approved_lines() {
        let (title, lines) = cancel_unavailable_copy(
            "nfs-ora",
            &jnana_db::CancelUnavailable::NoPrivilege { privilege: "ALTER SYSTEM", user: "nfs_ops".into() },
        );
        assert_eq!(title, "Cancel isn’t available on nfs-ora");
        assert_eq!(
            lines,
            vec![
                "Stopping a statement on this server needs the ALTER SYSTEM privilege, and nfs_ops doesn’t have it.",
                "Press Cancel twice to close the connection instead.",
                "Ask your DBA for the privilege.",
            ]
        );
        let (_, lines) = cancel_unavailable_copy("x", &jnana_db::CancelUnavailable::ServerTooOld { version: "12.2.0.1".into() });
        assert_eq!(lines[0], "Stopping a statement needs Oracle 18c or later; this server is 12.2.0.1.");
    }

    fn notice(severity: &'static str, message: &str) -> jnana_db::Notice {
        jnana_db::Notice { severity, message: message.into(), detail: None, hint: None }
    }

    #[test]
    fn notices_get_their_tone_by_severity_and_output_one_entry() {
        let mut raised = notice("WARNING", "refund queue is long");
        raised.hint = Some("Run the sweeper.".into());
        let ms = for_notices(&[
            notice("NOTICE", "refund queue: 40000 rows"),
            raised,
            notice("Warning", "Warning (Code 1365): Division by 0"),
            notice("Note", "Note (Code 1051): Unknown table 'shop.t'"),
            notice(OUTPUT_SEVERITY, "line 1"),
            notice(OUTPUT_SEVERITY, "line 2"),
        ]);
        let got: Vec<_> = ms.iter().map(|m| (m.tone, m.title.as_str(), m.body.as_deref())).collect();
        assert_eq!(
            got,
            vec![
                (Tone::Info, "NOTICE: refund queue: 40000 rows", None),
                (Tone::Warning, "WARNING: refund queue is long", Some("HINT: Run the sweeper.")),
                (Tone::Warning, "Warning (Code 1365): Division by 0", None),
                (Tone::Info, "Note (Code 1051): Unknown table 'shop.t'", None),
                (Tone::Info, "DBMS_OUTPUT", Some("line 1\nline 2")),
            ]
        );
        assert!(for_notices(&[]).is_empty());
    }
}

