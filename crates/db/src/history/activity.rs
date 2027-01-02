//! The Agent panel's rows, kept across restarts: one row per entry, written
//! by the history writer, with the statements it ran told by pointing at
//! their runs (never a second copy of the SQL, never a value).
//!
//! Not here: what a row says (the app's `agent_steps`), and merging or
//! clearing a connection's rows with the rest of its history (`moves.rs`,
//! `writer.rs`).

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension as _, params};
use uuid::Uuid;

use super::identity::{QueryKey, normalize, normalize_by};
use crate::Engine;
use crate::sql::LexRules;

/// Rows kept per connection; the oldest go.
pub const ACTIVITY_CAP: usize = 2_000;

/// How far from the row a run may be and still be the one it ran.
const NEAR_US: i64 = 10 * 60 * 1_000_000;

/// A row to write, or to write again when it has changed.
#[derive(Debug, Clone)]
pub struct ActivityRecord {
    pub connection: Uuid,
    /// The row's own identity; writing it again replaces it.
    pub uid: u64,
    /// Microseconds since the epoch.
    pub at: i64,
    /// What the row says, as its owner serialises it. No SQL, no values.
    pub data: String,
    /// The statements it ran or handed over, only to find their runs.
    pub statements: Vec<String>,
    pub engine: Option<Engine>,
}

/// A row as kept: `statements` are read from the runs it points at (`None`
/// where History holds none, or no longer does).
#[derive(Debug, Clone, PartialEq)]
pub struct StoredActivity {
    pub uid: u64,
    pub at: i64,
    pub data: String,
    pub statements: Vec<Option<String>>,
}

/// The run of `sql` on `connection` nearest `at`.
fn run_of(tx: &Connection, connection: Uuid, engine: Option<Engine>, sql: &str, at: i64) -> rusqlite::Result<Option<i64>> {
    let text = sql.trim();
    let normalized = match engine {
        Some(engine) => normalize(text, engine),
        None => normalize_by(text, LexRules::hint(text)),
    };
    let key = QueryKey::of_normalized(connection, &normalized);
    tx.prepare_cached(
        "SELECT r.id FROM runs r JOIN queries q ON q.id = r.query_id \
         WHERE q.key = ?1 AND abs(r.at - ?2) <= ?3 ORDER BY abs(r.at - ?2), r.id LIMIT 1",
    )?
    .query_row(params![key.0.as_slice(), at, NEAR_US], |r| r.get(0))
    .optional()
}

pub(super) fn write(tx: &Connection, records: &[ActivityRecord]) -> Result<()> {
    let mut touched = std::collections::BTreeSet::new();
    for record in records {
        let connection = record.connection.as_bytes().as_slice();
        let uid = record.uid as i64;
        let before: Option<String> = tx
            .query_row("SELECT runs FROM activity WHERE connection = ?1 AND uid = ?2", params![connection, uid], |r| r.get(0))
            .optional()?;
        let before: Vec<Option<i64>> = before.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        let mut runs = Vec::with_capacity(record.statements.len());
        for (n, sql) in record.statements.iter().enumerate() {
            // A run found once stays the row's: a later run of the same
            // text is another row's.
            let found = match before.get(n).copied().flatten() {
                Some(run) => Some(run),
                None => run_of(tx, record.connection, record.engine, sql, record.at)?,
            };
            runs.push(found);
        }
        tx.prepare_cached(
            "INSERT INTO activity (connection, uid, at, data, runs) VALUES (?1, ?2, ?3, ?4, ?5) \
             ON CONFLICT (connection, uid) DO UPDATE SET data = excluded.data, runs = excluded.runs",
        )?
        .execute(params![connection, uid, record.at, record.data, serde_json::to_string(&runs)?])?;
        touched.insert(record.connection);
    }
    for connection in touched {
        tx.execute(
            "DELETE FROM activity WHERE connection = ?1 AND uid NOT IN \
             (SELECT uid FROM activity WHERE connection = ?1 ORDER BY at DESC, uid DESC LIMIT ?2)",
            params![connection.as_bytes().as_slice(), ACTIVITY_CAP as i64],
        )?;
    }
    Ok(())
}

/// A build that doesn't know this table clears History and leaves it: a
/// connection whose rows point at runs, none of which is there any more, was
/// cleared, and its rows go. A run counts only if it is still near the row's
/// time (a cleared History may number a new run as an old one).
pub(super) fn drop_cleared(conn: &Connection) -> Result<()> {
    let rows: Vec<(Vec<u8>, i64, String)> = conn
        .prepare("SELECT connection, at, runs FROM activity")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    // Per connection: whether any run it points at is still there.
    let mut kept = std::collections::HashMap::<Vec<u8>, bool>::new();
    let mut there = conn.prepare("SELECT EXISTS (SELECT 1 FROM runs WHERE id = ?1 AND abs(at - ?2) <= ?3)")?;
    for (connection, at, runs) in rows {
        let runs: Vec<Option<i64>> = serde_json::from_str(&runs).unwrap_or_default();
        for run in runs.into_iter().flatten() {
            let alive = kept.entry(connection.clone()).or_default();
            if !*alive {
                *alive = there.query_row(params![run, at, NEAR_US], |r| r.get(0))?;
            }
        }
    }
    for (connection, alive) in kept {
        if !alive {
            conn.execute("DELETE FROM activity WHERE connection = ?1", [connection])?;
        }
    }
    Ok(())
}

/// `connection`'s rows, oldest first.
pub(super) fn read(conn: &Connection, connection: Uuid) -> Result<Vec<StoredActivity>> {
    let mut rows = conn.prepare("SELECT uid, at, data, runs FROM activity WHERE connection = ?1 ORDER BY at, uid")?;
    let rows: Vec<(i64, i64, String, String)> = rows
        .query_map([connection.as_bytes().as_slice()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut text = conn.prepare("SELECT q.text FROM runs r JOIN queries q ON q.id = r.query_id WHERE r.id = ?1")?;
    rows.into_iter()
        .map(|(uid, at, data, runs)| {
            let runs: Vec<Option<i64>> = serde_json::from_str(&runs).unwrap_or_default();
            let statements = runs
                .into_iter()
                .map(|run| match run {
                    Some(run) => text.query_row([run], |r| r.get::<_, String>(0)).optional(),
                    None => Ok(None),
                })
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(StoredActivity { uid: uid as u64, at, data, statements })
        })
        .collect()
}
