//! What a run reports in the Messages tab: one entry per statement, errors
//! verbatim, plus notes such as a cancel request or the row limit.

use std::time::Duration;

use jnana_db::{StreamOutcome, StreamSummary, fmt, sql};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Success,
    Error,
    Info,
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
}

impl Message {
    pub fn new(tone: Tone, title: impl Into<String>, body: Option<String>) -> Self {
        Self { tone, title: title.into(), body, at: chrono::Local::now(), session_lost: false }
    }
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
    match &r.outcome {
        StreamOutcome::Rows { count, truncated } => {
            let body = truncated.then(|| {
                format!("Fetch stopped at the {}-row limit. Raise the limit in Preferences to fetch more.", fmt::count(row_limit as u64))
            });
            Message::new(Tone::Success, format!("{verb} returned {} in {took}", rows(*count as u64)), body)
        }
        StreamOutcome::Affected(n) => Message::new(Tone::Success, affected_title(&verb, *n, r.elapsed), None),
        StreamOutcome::Error(e) => Message::new(Tone::Error, format!("{verb} failed after {took}"), Some(e.clone())),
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

/// The note after a script stopped at a failing statement.
pub fn script_stopped(ran: usize, total: usize) -> Option<Message> {
    (ran < total).then(|| {
        Message::new(
            Tone::Info,
            format!("Script stopped after statement {ran} of {total}"),
            Some("Statements after the error were not sent.".into()),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn result(sql: &str, outcome: StreamOutcome) -> StreamSummary {
        StreamSummary { sql: sql.into(), outcome, elapsed: Duration::from_micros(12_400), first_rows_after: None, error_kind: None }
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
}
