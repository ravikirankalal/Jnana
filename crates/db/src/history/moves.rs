//! Moving a connection's history to another connection (phase 15a: a merge
//! of two saved copies of one database) and splitting it back (Undo).
//!
//! A query's key includes its connection ([`QueryKey`]), so a moved query is
//! rehashed. When the kept connection already has that query, the two rows
//! merge: the runs point at the kept row, the run counts add up and the
//! first and last runs widen. Names and the Keep results log follow. All of
//! it is one transaction on the writer thread.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension as _, params};

use super::identity::QueryKey;
use crate::Engine;

/// What [`super::History::move_connection`] changed, for
/// [`super::History::undo_move`]. Kept in memory until quit.
#[derive(Debug, Clone, PartialEq)]
pub struct MovedHistory {
    from: uuid::Uuid,
    to: uuid::Uuid,
    /// Queries rekeyed in place: their row and the key they had.
    rekeyed: Vec<(i64, [u8; 16])>,
    /// Queries merged into one the kept connection had.
    merged: Vec<MergedQuery>,
    /// Names moved in place: the name and the key they had.
    names_moved: Vec<(String, Vec<u8>)>,
    /// Names the kept connection already had: the dropped connection's row.
    names_dropped: Vec<NameRow>,
    /// Keep results log rows moved.
    keep_log: Vec<i64>,
    /// Agent panel rows moved (their uids).
    activity: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq)]
struct MergedQuery {
    /// The moved query's row as it was.
    row: QueryRow,
    /// The kept connection's query it went into, and its values before.
    into: i64,
    into_before: QueryStats,
    /// The runs that now point at `into`.
    runs: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq)]
struct QueryRow {
    key: [u8; 16],
    text: String,
    stats: QueryStats,
    imported_from: Option<String>,
    imported_path: Option<String>,
    imported_line: Option<i64>,
    imported_at: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct QueryStats {
    first_run: i64,
    last_run: i64,
    run_count: i64,
    last_ok: i64,
}

#[derive(Debug, Clone, PartialEq)]
struct NameRow {
    name: String,
    named_by: String,
    sql: String,
    key: Vec<u8>,
    at: i64,
}

impl MovedHistory {
    /// The connection whose history moved.
    pub fn from(&self) -> uuid::Uuid {
        self.from
    }

    /// The connection it moved to.
    pub fn to(&self) -> uuid::Uuid {
        self.to
    }

    /// Queries moved, merged ones included.
    pub fn queries(&self) -> usize {
        self.rekeyed.len() + self.merged.len()
    }

    /// Queries that merged into one the kept connection already had.
    pub fn merged(&self) -> usize {
        self.merged.len()
    }

    pub fn is_empty(&self) -> bool {
        self.activity.is_empty() && self.queries() == 0 && self.names_moved.is_empty() && self.names_dropped.is_empty() && self.keep_log.is_empty()
    }
}

/// The key `text` (a query of `from`, stored under `old`) gets on `to`: by
/// the normalisation that made `old` (the engine's, or the guessed one of an
/// imported statement), else the engine's.
fn rekey(text: &str, engine: Engine, from: uuid::Uuid, to: uuid::Uuid, old: &[u8; 16]) -> QueryKey {
    QueryKey::moved(text, engine, from, to, QueryKey(*old))
}

fn stats_of(tx: &Connection, id: i64) -> rusqlite::Result<Option<QueryStats>> {
    tx.query_row("SELECT first_run, last_run, run_count, last_ok FROM queries WHERE id = ?1", [id], |r| {
        Ok(QueryStats { first_run: r.get(0)?, last_run: r.get(1)?, run_count: r.get(2)?, last_ok: r.get(3)? })
    })
    .optional()
}

fn key_bytes(v: Vec<u8>) -> [u8; 16] {
    let mut k = [0u8; 16];
    let n = v.len().min(16);
    k[..n].copy_from_slice(&v[..n]);
    k
}

/// Moves `from`'s queries, runs (through their queries), names and Keep
/// results log to `to`.
pub(super) fn move_connection(tx: &Connection, from: uuid::Uuid, to: uuid::Uuid, engine: Engine) -> Result<MovedHistory> {
    let mut moved = MovedHistory {
        from,
        to,
        rekeyed: Vec::new(),
        merged: Vec::new(),
        names_moved: Vec::new(),
        names_dropped: Vec::new(),
        keep_log: Vec::new(),
        activity: Vec::new(),
    };
    if from == to {
        return Ok(moved);
    }
    let (f, t) = (from.as_bytes().as_slice(), to.as_bytes().as_slice());

    // Queries.
    let rows: Vec<(i64, QueryRow)> = tx
        .prepare(
            "SELECT id, key, text, first_run, last_run, run_count, last_ok, imported_from, imported_path, imported_line, imported_at \
             FROM queries WHERE connection = ?1 ORDER BY id",
        )?
        .query_map([f], |r| {
            Ok((
                r.get(0)?,
                QueryRow {
                    key: key_bytes(r.get(1)?),
                    text: r.get(2)?,
                    stats: QueryStats { first_run: r.get(3)?, last_run: r.get(4)?, run_count: r.get(5)?, last_ok: r.get(6)? },
                    imported_from: r.get(7)?,
                    imported_path: r.get(8)?,
                    imported_line: r.get(9)?,
                    imported_at: r.get(10)?,
                },
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    for (id, row) in rows {
        let key = rekey(&row.text, engine, from, to, &row.key);
        let existing: Option<i64> = tx.query_row("SELECT id FROM queries WHERE key = ?1", [key.0.as_slice()], |r| r.get(0)).optional()?;
        match existing {
            None => {
                tx.execute("UPDATE queries SET connection = ?1, key = ?2 WHERE id = ?3", params![t, key.0.as_slice(), id])?;
                moved.rekeyed.push((id, row.key));
            }
            Some(into) => {
                let into_before = stats_of(tx, into)?.expect("the row just found");
                let runs: Vec<i64> =
                    tx.prepare("SELECT id FROM runs WHERE query_id = ?1 ORDER BY id")?.query_map([id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
                tx.execute("UPDATE runs SET query_id = ?1 WHERE query_id = ?2", params![into, id])?;
                let s = row.stats;
                let newer = s.last_run > into_before.last_run;
                tx.execute(
                    "UPDATE queries SET first_run = min(first_run, ?1), last_run = max(last_run, ?2), run_count = run_count + ?3, \
                     last_ok = CASE WHEN ?4 THEN ?5 ELSE last_ok END, \
                     imported_from = coalesce(imported_from, ?6), imported_path = coalesce(imported_path, ?7), \
                     imported_line = coalesce(imported_line, ?8), imported_at = coalesce(imported_at, ?9) \
                     WHERE id = ?10",
                    params![
                        s.first_run,
                        s.last_run,
                        s.run_count,
                        newer,
                        s.last_ok,
                        row.imported_from,
                        row.imported_path,
                        row.imported_line,
                        row.imported_at,
                        into
                    ],
                )?;
                tx.execute("DELETE FROM queries WHERE id = ?1", [id])?;
                moved.merged.push(MergedQuery { row, into, into_before, runs });
            }
        }
    }

    // Names: the kept connection's own name wins.
    let names: Vec<NameRow> = tx
        .prepare("SELECT name, named_by, sql, key, at FROM names WHERE connection = ?1 ORDER BY name")?
        .query_map([f], |r| Ok(NameRow { name: r.get(0)?, named_by: r.get(1)?, sql: r.get(2)?, key: r.get(3)?, at: r.get(4)? }))?
        .collect::<rusqlite::Result<_>>()?;
    for n in names {
        let taken: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM names WHERE connection = ?1 AND name = ?2)",
            params![t, n.name],
            |r| r.get(0),
        )?;
        if taken {
            tx.execute("DELETE FROM names WHERE connection = ?1 AND name = ?2", params![f, n.name])?;
            moved.names_dropped.push(n);
        } else {
            let key = QueryKey::of_normalized(to, &n.sql);
            tx.execute(
                "UPDATE names SET connection = ?1, key = ?2 WHERE connection = ?3 AND name = ?4",
                params![t, key.0.as_slice(), f, n.name],
            )?;
            moved.names_moved.push((n.name, n.key));
        }
    }

    // Keep results log.
    moved.keep_log = tx
        .prepare("SELECT id FROM keep_results_log WHERE connection = ?1 ORDER BY id")?
        .query_map([f], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    tx.execute("UPDATE keep_results_log SET connection = ?1 WHERE connection = ?2", params![t, f])?;

    // The Agent panel's rows: they point at runs, which keep their ids.
    moved.activity = tx
        .prepare("SELECT uid FROM activity WHERE connection = ?1 ORDER BY uid")?
        .query_map([f], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    tx.execute("UPDATE OR REPLACE activity SET connection = ?1 WHERE connection = ?2", params![t, f])?;
    Ok(moved)
}

/// Splits a move back. What changed on the kept connection since (new
/// runs) stays with it; a moved query that is gone since (cleared, pruned)
/// is not brought back.
pub(super) fn undo_move(tx: &Connection, moved: &MovedHistory) -> Result<()> {
    let (f, t) = (moved.from.as_bytes().as_slice(), moved.to.as_bytes().as_slice());
    for (id, old_key) in &moved.rekeyed {
        tx.execute("UPDATE queries SET connection = ?1, key = ?2 WHERE id = ?3 AND connection = ?4", params![f, old_key.as_slice(), id, t])?;
    }
    for m in &moved.merged {
        // Only runs still there and still on the kept query go back.
        let mut runs = Vec::new();
        for run in &m.runs {
            let still: bool =
                tx.query_row("SELECT EXISTS (SELECT 1 FROM runs WHERE id = ?1 AND query_id = ?2)", params![run, m.into], |r| r.get(0))?;
            if still {
                runs.push(*run);
            }
        }
        let r = &m.row;
        // Its count: the runs going back, plus any it counted without a run
        // row (pruned runs already left both counts).
        let extra = (r.stats.run_count - m.runs.len() as i64).max(0);
        let count = runs.len() as i64 + extra;
        if count == 0 && r.imported_from.is_none() {
            continue;
        }
        let again: Option<i64> = tx.query_row("SELECT id FROM queries WHERE key = ?1", [r.key.as_slice()], |row| row.get(0)).optional()?;
        let back = match again {
            // The dropped connection ran it again since (it was restored by
            // something else first): the runs join that row.
            Some(id) => {
                tx.execute(
                    "UPDATE queries SET run_count = run_count + ?1, first_run = min(first_run, ?2) WHERE id = ?3",
                    params![count, r.stats.first_run, id],
                )?;
                id
            }
            None => {
                tx.execute(
                    "INSERT INTO queries (key, connection, text, first_run, last_run, run_count, last_ok, imported_from, imported_path, imported_line, imported_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                    params![
                        r.key.as_slice(),
                        f,
                        r.text,
                        r.stats.first_run,
                        r.stats.last_run,
                        count,
                        r.stats.last_ok,
                        r.imported_from,
                        r.imported_path,
                        r.imported_line,
                        r.imported_at
                    ],
                )?;
                tx.last_insert_rowid()
            }
        };
        for run in &runs {
            tx.execute("UPDATE runs SET query_id = ?1 WHERE id = ?2", params![back, run])?;
        }
        // The kept query as it was, plus what ran on it since.
        let b = m.into_before;
        tx.execute(
            "UPDATE queries SET first_run = ?1, \
             last_run = max(?2, coalesce((SELECT max(at) FROM runs WHERE query_id = ?5), ?2)), \
             run_count = max(run_count - ?3, 0), \
             last_ok = CASE WHEN coalesce((SELECT max(at) FROM runs WHERE query_id = ?5), ?2) > ?2 \
                            THEN (SELECT ok FROM runs WHERE query_id = ?5 ORDER BY at DESC, id DESC LIMIT 1) ELSE ?4 END \
             WHERE id = ?5",
            params![b.first_run, b.last_run, count, b.last_ok, m.into],
        )?;
        // A kept query left without runs or an import goes, as a run's
        // delete would take it.
        tx.execute("DELETE FROM queries WHERE id = ?1 AND run_count <= 0 AND imported_from IS NULL", [m.into])?;
    }
    for (name, key) in &moved.names_moved {
        tx.execute(
            "UPDATE names SET connection = ?1, key = ?2 WHERE connection = ?3 AND name = ?4",
            params![f, key.as_slice(), t, name],
        )?;
    }
    for n in &moved.names_dropped {
        tx.execute(
            "INSERT OR IGNORE INTO names (connection, name, named_by, sql, key, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![f, n.name, n.named_by, n.sql, n.key.as_slice(), n.at],
        )?;
    }
    for id in &moved.keep_log {
        tx.execute("UPDATE keep_results_log SET connection = ?1 WHERE id = ?2", params![f, id])?;
    }
    for uid in &moved.activity {
        tx.execute("UPDATE OR REPLACE activity SET connection = ?1 WHERE connection = ?2 AND uid = ?3", params![f, t, uid])?;
    }
    Ok(())
}
