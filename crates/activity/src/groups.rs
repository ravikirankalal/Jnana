//! Activity's rows (phase 12, board Activity): one row per query, however
//! many times it ran, newest first, with its name over its SQL and a strip
//! of its runs. Jnana's own reads fold into one row unless "Show Jnana's
//! reads" is on. Pure: the view hands it what it read from the log.

use std::collections::HashMap;

use jnana_db::history::{normalize, tables_used};
use jnana_db::{ActivityEntry, CancelledBy, Origin, StatementKind};
use jnana_ui::{QueryMark, RunTick};

use crate::runs::RunGroup;

/// One query and its runs, newest first.
#[derive(Debug, Clone)]
pub struct QueryGroup {
    /// Connection and normalised SQL: what makes runs one query.
    pub key: String,
    pub entries: Vec<ActivityEntry>,
}

/// A row of the list.
#[derive(Debug, Clone)]
pub enum Row {
    Query(QueryGroup),
    /// Jnana's own statements while they are hidden: "Jnana read the
    /// catalog", how many, newest first.
    JnanaReads(Vec<ActivityEntry>),
    /// A code run's statements (phase 17e), one row for the run.
    Run(RunGroup),
}

impl Row {
    /// The row's newest statement.
    pub fn latest(&self) -> &ActivityEntry {
        match self {
            Row::Query(g) => &g.entries[0],
            Row::JnanaReads(e) => &e[0],
            Row::Run(r) => &r.entries[0],
        }
    }

    /// The statements the row stands for.
    pub fn entries(&self) -> &[ActivityEntry] {
        match self {
            Row::Query(g) => &g.entries,
            Row::JnanaReads(e) => e,
            Row::Run(r) => &r.entries,
        }
    }

    /// A key stable across reads, for the selection.
    pub fn key(&self) -> String {
        match self {
            Row::Query(g) => g.key.clone(),
            Row::JnanaReads(e) => format!("jnana-own-{:?}", Own::of_entry(&e[0])),
            Row::Run(r) => format!("code-run-{}", r.run),
        }
    }
}

/// What makes runs one query: the connection and the SQL as History
/// normalises it (white space and keyword case do not count).
pub fn query_key(e: &ActivityEntry) -> String {
    let sql = match e.engine {
        Some(engine) => normalize(&e.sql, engine),
        None => e.sql.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase(),
    };
    let connection = e.connection_id.map(|c| c.to_string()).unwrap_or_else(|| e.connection.clone());
    format!("{connection}\u{1f}{sql}")
}

/// The rows for `entries` (newest first): queries in the order of their
/// newest run; Jnana's own statements folded into one row unless
/// `show_internal`. `filter` keeps the queries whose name, tables or SQL
/// hold every word of it (any case).
/// The heading of Jnana's own catalog reads (board Activity).
pub const JNANA_READS: &str = "Jnana read the catalog";

/// What one of Jnana's own statements was for: its row says so, "read the
/// catalog" only for catalog reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Own {
    /// The sidebar's and completion's catalog queries.
    Catalog,
    /// Cancelling a run: `pg_cancel_backend`, `KILL QUERY`, a break, the
    /// cancel connection.
    Cancel,
    /// Setting up a session: `SET`, `ALTER SESSION`, `USE`, opening one.
    Session,
    /// A first open of a connection (its `-- connect` row).
    Connect,
    /// Checking the server on a first open (version, user, current schema).
    ConnectCheck,
    /// Opening a new server session for a lost one (the `-- reconnect` row).
    Reconnect,
    /// Restoring the lost session's settings on the new one.
    RestoreSettings,
    /// Checking the server after reconnecting (version, current schema).
    ServerCheck,
}

impl Own {
    /// What `e` was for: as db marked it (a reconnect's rows), else as its
    /// SQL reads.
    pub fn of_entry(e: &ActivityEntry) -> Own {
        match e.own {
            Some(jnana_db::OwnKind::Connect) => Own::Connect,
            Some(jnana_db::OwnKind::SetUp) => Own::Session,
            Some(jnana_db::OwnKind::ConnectCheck) => Own::ConnectCheck,
            Some(jnana_db::OwnKind::Reconnect) => Own::Reconnect,
            Some(jnana_db::OwnKind::RestoreSettings) => Own::RestoreSettings,
            Some(jnana_db::OwnKind::ServerCheck) => Own::ServerCheck,
            None => Own::of(&e.sql),
        }
    }

    /// The row's heading for `e`: "Jnana reconnected shop-maria", "Jnana
    /// read the catalog", …
    pub fn heading_for(e: &ActivityEntry) -> String {
        match Own::of_entry(e) {
            Own::Reconnect if !e.connection.is_empty() => format!("Jnana reconnected {}", e.connection),
            Own::Connect if !e.connection.is_empty() => format!("Jnana connected {}", e.connection),
            own => own.heading().to_string(),
        }
    }

    pub fn of(sql: &str) -> Own {
        let lower = sql.trim_start().to_lowercase();
        let cancel = ["pg_cancel_backend", "kill query", "alter system cancel", "(cancel connection)", "-- cancel"];
        if cancel.iter().any(|c| lower.contains(c)) {
            return Own::Cancel;
        }
        let session = ["set ", "alter session", "use ", "-- connect", "begin", "commit", "rollback"];
        if session.iter().any(|c| lower.starts_with(c)) {
            return Own::Session;
        }
        Own::Catalog
    }

    pub fn heading(self) -> &'static str {
        match self {
            Own::Catalog => JNANA_READS,
            Own::Cancel => "Jnana cancelled a query",
            Own::Session => "Jnana set up the session",
            Own::Connect => "Jnana connected",
            Own::ConnectCheck => "Jnana checked the server",
            Own::Reconnect => "Jnana reconnected",
            Own::RestoreSettings => "Jnana restored the session’s settings",
            Own::ServerCheck => "Jnana checked the server after reconnecting",
        }
    }
}

pub fn build(entries: &[ActivityEntry], show_internal: bool, filter: &str) -> Vec<Row> {
    build_with(entries, show_internal, filter, true)
}

/// [`build`], with the choice of folding a code run's statements under one
/// row for the run. A query tab's own Activity says what ran and who ran it
/// (you, an agent by its name, Jnana) and nothing about how the agent was
/// driven: there `fold_runs` is false, and each statement is a row of its
/// own. The run (its reason, steps, outcome, what the agent was told) is the
/// Agent panel's.
pub fn build_with(entries: &[ActivityEntry], show_internal: bool, filter: &str, fold_runs: bool) -> Vec<Row> {
    let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
    let mut rows: Vec<Row> = Vec::new();
    let mut by_key: HashMap<String, usize> = HashMap::new();
    let mut folds: HashMap<Own, usize> = HashMap::new();
    let mut by_run: HashMap<jnana_db::CodeRunId, usize> = HashMap::new();
    for e in entries {
        if !matches(e, &words) {
            continue;
        }
        // A code run's statements fold under its one row (17e), placed by
        // its newest statement.
        if let Some(code) = e.agent.as_ref().and_then(|a| a.code.as_ref()).filter(|_| fold_runs) {
            match by_run.get(&code.run) {
                Some(&ix) => {
                    if let Row::Run(r) = &mut rows[ix] {
                        r.entries.push(e.clone());
                    }
                }
                None => {
                    by_run.insert(code.run, rows.len());
                    rows.push(Row::Run(RunGroup { run: code.run, entries: vec![e.clone()] }));
                }
            }
            continue;
        }
        if e.origin == Origin::Internal && !show_internal {
            // One folded row per kind: catalog reads, cancels, set-up.
            match folds.get(&Own::of_entry(e)) {
                Some(&ix) => {
                    if let Row::JnanaReads(list) = &mut rows[ix] {
                        list.push(e.clone());
                    }
                }
                None => {
                    folds.insert(Own::of_entry(e), rows.len());
                    rows.push(Row::JnanaReads(vec![e.clone()]));
                }
            }
            continue;
        }
        let key = query_key(e);
        match by_key.get(&key) {
            Some(&ix) => {
                if let Row::Query(g) = &mut rows[ix] {
                    g.entries.push(e.clone());
                }
            }
            None => {
                by_key.insert(key.clone(), rows.len());
                rows.push(Row::Query(QueryGroup { key, entries: vec![e.clone()] }));
            }
        }
    }
    rows
}

fn matches(e: &ActivityEntry, words: &[String]) -> bool {
    if words.is_empty() {
        return true;
    }
    let sql = e.sql.to_lowercase();
    let name = e.name.as_deref().unwrap_or_default().to_lowercase();
    let tables = tables_label(&e.sql).unwrap_or_default().to_lowercase();
    // The agent as shown: its registered name, else the program's.
    let agent = e.agent.as_ref().map(|a| a.agent_name.as_deref().unwrap_or(&a.name).to_lowercase()).unwrap_or_default();
    words.iter().all(|w| sql.contains(w) || name.contains(w) || tables.contains(w) || agent.contains(w))
}

impl QueryGroup {
    pub fn latest(&self) -> &ActivityEntry {
        &self.entries[0]
    }

    /// The name of its newest named run.
    pub fn name(&self) -> Option<&str> {
        self.entries.iter().find_map(|e| e.name.as_deref())
    }

    /// The row's heading: its name, or "Jnana read the catalog" for a
    /// statement Jnana ran for itself (shown with Show Jnana's reads on),
    /// never "No name yet" for one of those.
    pub fn heading(&self) -> Option<String> {
        self.name()
            .map(str::to_string)
            .or_else(|| self.entries.iter().all(|e| e.origin == Origin::Internal).then(|| Own::heading_for(self.latest())))
    }

    /// The agent that ran it last, for "by RaviBot": its registered name
    /// (17i) as it was when the row was made, else its client's.
    pub fn agent(&self) -> Option<String> {
        self.latest().agent.as_ref().map(|a| a.agent_name.as_deref().unwrap_or(&a.name).to_string())
    }

    /// "4 runs" for a query run more than once.
    pub fn runs_label(&self) -> Option<String> {
        (self.entries.len() > 1).then(|| format!("{} runs", self.entries.len()))
    }

    /// One tick per run, oldest on the left: height is time, red failed,
    /// blue the latest.
    pub fn ticks(&self) -> Vec<RunTick> {
        ticks(&self.entries)
    }

    pub fn mark(&self) -> QueryMark {
        mark(&self.latest().sql)
    }

    /// Runs that failed.
    pub fn failures(&self) -> usize {
        self.entries.iter().filter(|e| failed(e)).count()
    }

    /// "Last run 42.9 ms, slowest 61.0 ms" (only the last for one run).
    pub fn timing(&self) -> String {
        let last = jnana_db::fmt::duration(self.latest().elapsed);
        let slowest = self.entries.iter().map(|e| e.elapsed).max().unwrap_or_default();
        if self.entries.len() > 1 {
            format!("Last run {last}, slowest {}", jnana_db::fmt::duration(slowest))
        } else {
            format!("Last run {last}")
        }
    }

    /// "Failed once", "Failed 3 times", with the latest failure: "at 07:24:
    /// column o.totl does not exist".
    pub fn failure(&self) -> Option<(String, String)> {
        let n = self.failures();
        let last = self.entries.iter().find(|e| failed(e))?;
        let count = match n {
            1 => "Failed once".to_string(),
            2 => "Failed twice".to_string(),
            n => format!("Failed {n} times"),
        };
        let error = last.status.as_ref().err().map(|e| jnana_db::error::without_position(e).into_owned()).unwrap_or_default();
        let error = error.lines().next().unwrap_or_default();
        Some((count, format!("at {}: {error}", last.at.format("%H:%M"))))
    }
}

/// The most ticks a row's run strip shows: the newest runs, so the strip
/// and its "35 runs" fit the row's runs column and never run into the
/// result beside it.
pub const MAX_TICKS: usize = 10;

/// One tick per entry (newest first given), oldest on the left: the
/// newest [`MAX_TICKS`] only.
pub fn ticks(entries: &[ActivityEntry]) -> Vec<RunTick> {
    let entries = &entries[..entries.len().min(MAX_TICKS)];
    let slowest = entries.iter().map(|e| e.elapsed.as_secs_f32()).fold(0., f32::max);
    entries
        .iter()
        .enumerate()
        .rev()
        .map(|(ix, e)| {
            let h = if slowest > 0. { (e.elapsed.as_secs_f32() / slowest).max(0.15) } else { 0.5 };
            RunTick::new(h).failed(failed(e)).latest(ix == 0)
        })
        .collect()
}

/// A ring reads, an ochre dot writes.
pub fn mark(sql: &str) -> QueryMark {
    if StatementKind::of(sql).is_change() { QueryMark::Write } else { QueryMark::Read }
}

/// "customers, orders": the tables the SQL names, as the row's place.
pub fn tables_label(sql: &str) -> Option<String> {
    let mut names: Vec<String> = Vec::new();
    for (_, table) in tables_used(sql) {
        if !names.contains(&table) {
            names.push(table);
        }
    }
    (!names.is_empty()).then(|| names.join(", "))
}

/// What the run returned: "24 rows", "812 updated", or the error's first line.
/// The row's outcome in a few words, to fit its column: "10,000 rows",
/// "Stopped by you", else the status's first line.
pub fn result_label(e: &ActivityEntry) -> String {
    match &e.status {
        Ok(s) => short_outcome(s),
        Err(_) if cancelled(e) => stopped_label(e.cancelled_by.as_ref()),
        Err(err) => err.lines().next().unwrap_or_default().to_string(),
    }
}

/// A stopped statement names whoever asked for it (phase 23): the user, an
/// agent by its **registered** name, or Jnana when it stopped a code run by
/// quitting. Plain "Stopped" when nobody was recorded — a stop with no name
/// is never credited to the user, who may not have asked for it.
pub fn stopped_label(by: Option<&CancelledBy>) -> String {
    match by {
        Some(CancelledBy::User) => "Stopped by you".into(),
        Some(CancelledBy::Agent(name)) => format!("Stopped by {name}"),
        Some(CancelledBy::Jnana) => "Stopped by Jnana".into(),
        None => "Stopped".into(),
    }
}

/// A run the user cancelled: the server's "cancelled" error, on any engine
/// (PostgreSQL 57014, MySQL/MariaDB 1317, Oracle ORA-01013). Not a failure:
/// no red.
pub fn cancelled(e: &ActivityEntry) -> bool {
    let Err(err) = &e.status else { return false };
    let lower = err.to_lowercase();
    ["57014", "canceling statement due to user request", "1317", "query execution was interrupted", "ora-01013", "user requested cancel"]
        .iter()
        .any(|m| lower.contains(m))
}

/// A run that failed (an error other than the user's cancel).
pub fn failed(e: &ActivityEntry) -> bool {
    e.status.is_err() && !cancelled(e)
}

/// The outcome in full, for the cell's tooltip: the status, or the error's
/// first paragraph.
pub fn result_full(e: &ActivityEntry) -> String {
    match &e.status {
        Ok(s) => s.trim().to_string(),
        Err(err) => err.split("\n\n").next().unwrap_or_default().trim().to_string(),
    }
}

fn short_outcome(s: &str) -> String {
    let lower = s.trim().to_lowercase();
    if lower.starts_with("cancel") {
        return "Cancelled".into();
    }
    if lower.starts_with("nothing to cancel") {
        return "Not running".into();
    }
    let digits: String = lower.chars().take_while(|c| c.is_ascii_digit() || *c == ',').filter(char::is_ascii_digit).collect();
    let rest = lower[lower.char_indices().find(|(_, c)| !(c.is_ascii_digit() || *c == ',')).map_or(lower.len(), |(i, _)| i)..].trim_start();
    if let Ok(n) = digits.parse::<u64>()
        && rest.starts_with("row")
    {
        return format!("{} {}", thousands(n), if n == 1 { "row" } else { "rows" });
    }
    let first = s.lines().next().unwrap_or_default();
    let mut c = first.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

/// 10000 → "10,000".
fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use jnana_db::{AgentNote, Engine};

    use super::*;

    pub(crate) fn entry(seq: u64, origin: Origin, sql: &str, ms: u64, ok: bool) -> ActivityEntry {
        ActivityEntry {
            at: chrono::Local::now(),
            connection: "shop".into(),
            connection_id: None,
            seq,
            origin,
            sql: sql.into(),
            elapsed: Duration::from_millis(ms),
            status: if ok { Ok("24 rows".into()) } else { Err("column o.totl does not exist\nLINE 1".into()) },
            session: None,
            lane: None,
            pid: None,
            binds: None,
            engine: Some(Engine::Postgres),
            agent: None,
            name: None,
            ..Default::default()
        }
    }

    #[test]
    fn runs_of_one_query_are_one_row_newest_first() {
        let a = "select c.full_name, sum(o.total) from customers c join orders o on o.customer_id = c.id group by 1";
        let entries = vec![
            entry(5, Origin::User, a, 42, true),
            entry(4, Origin::User, "update orders set status = 'closed' where status = 'paid'", 9, true),
            entry(3, Origin::User, &a.to_uppercase(), 61, true),
            entry(2, Origin::Internal, "select a.attname from pg_attribute a", 3, true),
            entry(1, Origin::User, a, 30, false),
        ];
        let rows = build(&entries, false, "");
        assert_eq!(rows.len(), 3, "{rows:?}");
        let Row::Query(g) = &rows[0] else { panic!() };
        assert_eq!(g.entries.len(), 3, "keyword case does not make another query");
        assert_eq!(g.runs_label().as_deref(), Some("3 runs"));
        assert_eq!(g.timing(), format!("Last run {}, slowest {}", jnana_db::fmt::duration(Duration::from_millis(42)), jnana_db::fmt::duration(Duration::from_millis(61))));
        assert_eq!(g.failure().map(|f| f.0).as_deref(), Some("Failed once"));
        let ticks = g.ticks();
        assert_eq!(ticks.len(), 3);
        assert!(ticks[0].failed && !ticks[0].latest, "oldest first, the failed run");
        assert!(ticks[2].latest);
        assert_eq!(g.mark(), QueryMark::Read);
        assert_eq!(tables_label(&g.latest().sql).as_deref(), Some("customers, orders"));
        let Row::Query(update) = &rows[1] else { panic!() };
        assert_eq!(update.mark(), QueryMark::Write);
        assert!(matches!(rows[2], Row::JnanaReads(ref e) if e.len() == 1), "Jnana's reads fold");
        // Shown: Jnana's read is a query of its own.
        let rows = build(&entries, true, "");
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|r| matches!(r, Row::Query(_))));
        let many: Vec<ActivityEntry> = (0..35).map(|i| entry(35 - i, Origin::User, a, 5, true)).collect();
        let strip = super::ticks(&many);
        assert_eq!(strip.len(), MAX_TICKS, "35 runs: the newest only, so the strip fits");
        assert!(strip.last().is_some_and(|t| t.latest), "the latest stays on the right");
        let Row::Query(read) = &rows[2] else { panic!() };
        assert_eq!(read.heading().as_deref(), Some(JNANA_READS), "never \"No name yet\" for Jnana's own read");
        assert_eq!(read.name(), None, "Open does not give it that name");
        let Row::Query(user) = &rows[0] else { panic!() };
        assert_eq!(user.heading(), None);
    }

    #[test]
    fn jnana_s_own_statements_say_what_they_were_for() {
        assert_eq!(Own::of("select pg_cancel_backend($1)"), Own::Cancel);
        assert_eq!(Own::of("KILL QUERY 42"), Own::Cancel);
        assert_eq!(Own::of("-- cancel (break)"), Own::Cancel);
        assert_eq!(Own::of("select a.attname from pg_attribute a"), Own::Catalog);
        assert_eq!(Own::of("SET search_path TO public"), Own::Session);
        let entries = vec![
            entry(2, Origin::Internal, "select pg_cancel_backend(4242)", 1, true),
            entry(1, Origin::Internal, "select a.attname from pg_attribute a", 3, true),
        ];
        let hidden = build(&entries, false, "");
        assert_eq!(hidden.len(), 2, "a cancel is not folded into the catalog reads");
        let shown = build(&entries, true, "");
        let Row::Query(cancel) = &shown[0] else { panic!() };
        assert_eq!(cancel.heading().as_deref(), Some("Jnana cancelled a query"));
    }

    /// A reconnect's rows say what they were for, as db marked them, and
    /// fold by that kind; unmarked rows keep the SQL's reading.
    #[test]
    fn a_reconnect_s_rows_say_reconnected_restored_and_checked() {
        let marked = |seq, sql: &str, own| {
            let mut e = entry(seq, Origin::Internal, sql, 1, true);
            e.connection = "shop-maria".into();
            e.own = Some(own);
            e
        };
        let entries = vec![
            marked(5, "SELECT DATABASE()", jnana_db::OwnKind::ServerCheck),
            marked(4, "SELECT @@session.sql_mode", jnana_db::OwnKind::RestoreSettings),
            marked(3, "-- reconnect MySQL localhost:3306/shop S1", jnana_db::OwnKind::Reconnect),
            marked(2, "SELECT VERSION(), CONNECTION_ID()", jnana_db::OwnKind::ServerCheck),
            entry(1, Origin::Internal, "select a.attname from pg_attribute a", 3, true),
        ];
        let headings: Vec<String> = build(&entries, true, "")
            .iter()
            .filter_map(|r| if let Row::Query(g) = r { g.heading() } else { None })
            .collect();
        assert_eq!(
            headings,
            [
                "Jnana checked the server after reconnecting",
                "Jnana restored the session’s settings",
                "Jnana reconnected shop-maria",
                "Jnana checked the server after reconnecting",
                JNANA_READS,
            ]
        );
        let folded = build(&entries, false, "");
        assert_eq!(folded.len(), 4, "server checks fold together, apart from the catalog reads");
        // A first open: connected, set up, checked.
        let first = vec![
            marked(3, "SELECT VERSION()", jnana_db::OwnKind::ConnectCheck),
            marked(2, "SET SESSION sql_mode = 'ANSI'", jnana_db::OwnKind::SetUp),
            marked(1, "-- connect MySQL localhost:3306/shop S1", jnana_db::OwnKind::Connect),
        ];
        let headings: Vec<String> =
            build(&first, true, "").iter().filter_map(|r| if let Row::Query(g) = r { g.heading() } else { None }).collect();
        assert_eq!(headings, ["Jnana checked the server", "Jnana set up the session", "Jnana connected shop-maria"]);
    }

    #[test]
    fn a_cancelled_run_says_who_stopped_it_not_an_error() {
        for err in [
            "ERROR 57014: canceling statement due to user request",
            "ERROR 1317 (70100): Query execution was interrupted",
            "ORA-01013: user requested cancel of current operation",
        ] {
            let mut e = entry(1, Origin::User, "select pg_sleep(30)", 2040, false);
            e.status = Err(err.into());
            // Nobody recorded: never credited to the user, who may not have
            // been the one who asked.
            assert_eq!(result_label(&e), "Stopped", "{err}");
            e.cancelled_by = Some(CancelledBy::User);
            assert_eq!(result_label(&e), "Stopped by you", "{err}");
            e.cancelled_by = Some(CancelledBy::Agent("LedgerBot".into()));
            assert_eq!(result_label(&e), "Stopped by LedgerBot", "{err}");
            e.cancelled_by = Some(CancelledBy::Jnana);
            assert_eq!(result_label(&e), "Stopped by Jnana", "{err}");
            // A stop is never a failure, whoever asked: no red.
            assert!(cancelled(&e) && !failed(&e), "{err}");
        }
        let broken = entry(1, Origin::User, "select o.totl from orders o", 3, false);
        assert!(failed(&broken) && !cancelled(&broken));
    }

    #[test]
    fn outcomes_fit_their_column() {
        assert_eq!(short_outcome("10000 rows"), "10,000 rows");
        assert_eq!(short_outcome("10000 rows (more on the server)"), "10,000 rows");
        assert_eq!(short_outcome("1 row"), "1 row");
        assert_eq!(short_outcome("cancel requested"), "Cancelled");
        assert_eq!(short_outcome("nothing to cancel"), "Not running");
        assert_eq!(short_outcome("opened"), "Opened");
    }

    #[test]
    fn the_filter_matches_names_tables_and_sql() {
        let mut named = entry(2, Origin::User, "select * from refunds where created_at > now() - interval '7 days'", 5, true);
        named.name = Some("Refunds in the last 7 days".into());
        named.agent = Some(AgentNote { name: "Claude Code".into(), reason: None, ..Default::default() });
        let other = entry(1, Origin::User, "select count(*) from customers", 5, true);
        let entries = vec![named, other];
        assert_eq!(build(&entries, false, "last 7").len(), 1);
        assert_eq!(build(&entries, false, "CUSTOMERS").len(), 1);
        assert_eq!(build(&entries, false, "refunds now").len(), 1);
        assert_eq!(build(&entries, false, "nothing").len(), 0);
        let Row::Query(g) = &build(&entries, false, "")[0] else { panic!() };
        assert_eq!(g.name(), Some("Refunds in the last 7 days"));
        assert_eq!(g.agent().as_deref(), Some("Claude Code"));
        assert_eq!(g.runs_label(), None, "one run: no count");
    }

    #[test]
    fn the_filter_and_the_row_use_the_agents_registered_name() {
        let mut e = entry(1, Origin::User, "select 1", 5, true);
        e.agent = Some(AgentNote { name: "Claude Code".into(), agent_name: Some("RaviBot".into()), ..Default::default() });
        let entries = vec![e];
        assert_eq!(build(&entries, false, "ravibot").len(), 1);
        let Row::Query(g) = &build(&entries, false, "")[0] else { panic!() };
        assert_eq!(g.agent().as_deref(), Some("RaviBot"));
    }

    /// A tab's own Activity lists statements, not how an agent was driven:
    /// the statements of a code run are plain rows, each by its agent (and
    /// the user's own by nobody), and no row is a code run. ⌘J's Activity
    /// still folds them.
    #[test]
    fn a_tabs_activity_has_no_code_run_rows_and_still_says_who_ran_what() {
        use jnana_db::{CodeRunId, CodeStepRef};
        let mut a = entry(3, Origin::User, "select count(*) from orders", 5, true);
        a.agent = Some(AgentNote {
            name: "Claude Code".into(),
            agent_name: Some("RaviBot".into()),
            code: Some(CodeStepRef { run: CodeRunId(4), step: 1, sha: jnana_db::CodeSha::of("x"), saved: None }),
            ..Default::default()
        });
        let mut b = a.clone();
        b.seq = 2;
        b.sql = "select count(*) from customers".into();
        let mine = entry(1, Origin::User, "select 1", 1, true);
        let entries = vec![a, b, mine];

        let global = build(&entries, false, "");
        assert!(global.iter().any(|r| matches!(r, Row::Run(_))), "⌘J folds a code run: {global:?}");

        let tab = build_with(&entries, false, "", false);
        assert_eq!(tab.len(), 3, "one row per statement: {tab:?}");
        assert!(tab.iter().all(|r| matches!(r, Row::Query(_))), "no code run row: {tab:?}");
        let by: Vec<Option<String>> = tab.iter().map(|r| if let Row::Query(g) = r { g.agent() } else { None }).collect();
        assert_eq!(by, vec![Some("RaviBot".into()), Some("RaviBot".into()), None], "who ran each");
    }
}
