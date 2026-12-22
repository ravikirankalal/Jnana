//! The tab's plain words: counts, labels, tooltips and the small decisions
//! behind them. No drawing, so none of it needs a window; `view.rs` calls
//! these and puts the results on screen.

use jnana_db::Engine;

use crate::prompt;

/// The one line under a grid's header when the result has no rows (board
/// `terminal-zero-row`; the user's words).
pub(super) const NO_RESULTS: &str = "No results found";

/// "1 row", "2 rows".
pub(super) fn rows_word(n: u64) -> String {
    format!("{n} {}", if n == 1 { "row" } else { "rows" })
}

/// What a failed transaction can't commit: "its UPDATE of 3 rows" when its
/// first write is known, else "it".
pub(super) fn failed_txn_what(write: Option<(String, u64)>) -> String {
    match write {
        Some((verb, rows)) => format!("its {verb} of {}", rows_word(rows)),
        None => "it".into(),
    }
}

/// The Autocommit checkbox's tooltip. Board AC: it is the one control for
/// your commits (Confirm commits left the connection dialog), so it names
/// no other setting.
pub(super) fn autocommit_tip(on: bool) -> &'static str {
    if on {
        "Each write commits as it runs. Untick to keep writes open until you Commit. BEGIN still opens a transaction you end."
    } else {
        "Writes wait for your Commit. Tick to commit each write as it runs, from your next statement."
    }
}

/// Roll back's label with the time left before Jnana rolls the transaction
/// back by itself ("Roll back · 4:12"), and whether it is the last minute.
/// No timer when Auto-rollback is off.
pub(super) fn rollback_label(left: Option<std::time::Duration>) -> (String, bool) {
    match left {
        None => ("Roll back".into(), false),
        Some(d) => {
            // Round up, so it reads 0:01 until the rollback, never 0:00.
            let s = d.as_secs() + u64::from(d.subsec_nanos() > 0);
            (format!("Roll back · {}:{:02}", s / 60, s % 60), s <= 60)
        }
    }
}

/// Which Commit bar shows under the transaction, if any.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CommitBar {
    /// Commit and Roll back, naming the agent that waits.
    Open,
    /// Only Roll back is left (the transaction failed).
    Failed,
}

/// Canvas P1, P3, P9, TX1: the Commit bar shows only while an agent waits
/// on your transaction (`waiting`); never for your own alone, open or
/// failed.
pub(super) fn commit_bar(waiting: bool, failed: bool, open: bool) -> Option<CommitBar> {
    match (waiting, failed, open) {
        (false, ..) => None,
        (true, true, _) => Some(CommitBar::Failed),
        (true, false, true) => Some(CommitBar::Open),
        (true, false, false) => None,
    }
}

/// The agent's Autocommit mode on its strip: "Autocommit", "Manual commit".
pub(super) fn autocommit_word(on: bool) -> &'static str {
    if on { "Autocommit" } else { "Manual commit" }
}

/// Canvas P1, P3, TX1: the margin's count line under the transaction tag:
/// "2 writes · 3 rows", "writes not counted"; aborted (PostgreSQL), "1 write
/// · can’t commit" (drawn red).
pub(super) fn txn_count_line(writes: usize, uncounted: bool, rows: u64, failed: bool) -> String {
    let w = prompt::writes_text(writes, uncounted);
    match (failed, uncounted) {
        (true, _) => format!("{w} · can’t commit"),
        (false, true) => w,
        (false, false) => format!("{w} · {}", crate::write_report::rows_word(rows)),
    }
}

/// Canvas TX3: the rose margin line in the automatic rollback's last
/// minute, "rolls back in 0:42"; none before it, or with Auto-rollback off.
pub(super) fn rollback_countdown(left: Option<std::time::Duration>) -> Option<String> {
    let d = left?;
    // Round up, so it reads 0:01 until the rollback, never 0:00.
    let s = d.as_secs() + u64::from(d.subsec_nanos() > 0);
    (s <= 60).then(|| format!("rolls back in {}:{:02}", s / 60, s % 60))
}

/// Roll back's tooltip while the countdown shows.
pub(super) fn rollback_tip(left: Option<std::time::Duration>) -> String {
    let (label, _) = rollback_label(left);
    let at = label.trim_start_matches("Roll back · ");
    format!("Jnana rolls this transaction back in {at} if it stays open (Auto-rollback, in Edit connection). Any statement you run restarts it.")
}

/// What each engine calls a session's server id.
pub(super) fn pid_word(engine: Engine) -> &'static str {
    match engine {
        Engine::Postgres => "pid",
        Engine::MySql => "id",
        Engine::Oracle => "sid",
    }
}

/// "PostgreSQL 16.15", "MariaDB 11.4.4", "Oracle Database 23ai".
pub(super) fn short_version_line(engine: Engine, version: &str) -> String {
    match engine {
        // `version()`: "PostgreSQL 16.4 (Debian 16.4-1.pgdg120+2) on x86_64…": the name and number.
        Engine::Postgres => version.split(" on ").next().unwrap_or(version).split(',').next().unwrap_or(version).split_whitespace().take(2).collect::<Vec<_>>().join(" "),
        Engine::MySql => {
            let v = version.split_whitespace().next().unwrap_or(version);
            match v.split_once("-MariaDB") {
                Some((n, _)) => format!("MariaDB {n}"),
                None => format!("MySQL {v}"),
            }
        }
        // "Oracle 23.0.0.0.0" (the driver) or "Oracle Database 23ai Free …": the release's name.
        Engine::Oracle => match prompt::dialect_label(engine, version).strip_prefix("ora ") {
            Some(release) => format!("Oracle Database {release}"),
            None => "Oracle Database".into(),
        },
    }
}
