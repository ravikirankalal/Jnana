//! The history writer: one background thread owning the write connection.
//! It takes whatever is queued, commits it in one transaction, prunes to the
//! limits, and bumps the change counter.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Context as _, Result};
use rusqlite::{Connection, OptionalExtension as _, params};

use super::identity::{QueryKey, normalize, normalize_by};
use super::shape;
use super::{HistoryEntry, ImportedStatement, Inner, NO_RESULT_CODE, NewRun, PRUNED_CODE, class_code, micros};
use crate::sql::LexRules;
use crate::store::HISTORY_FILE;

/// Messages queued before it are written first.
pub(crate) enum Msg {
    /// A run and the id reserved for it.
    Run(Box<NewRun>, i64),
    /// Limits changed: prune to them.
    Prune,
    /// Everything (`None`) or one connection's history.
    Clear(Option<uuid::Uuid>, mpsc::SyncSender<Result<()>>),
    /// Statements imported from another tool; answers how many were new.
    Import { from: String, statements: Vec<ImportedStatement>, ack: mpsc::SyncSender<Result<usize>> },
    /// Undo of an import on one connection; answers how many were removed.
    RemoveImported { from: String, connection: uuid::Uuid, ack: mpsc::SyncSender<Result<usize>> },
    /// Who wrote a query's name ([`super::History::record_name`]).
    Name(NameRow),
    /// A connection merge: `from`'s history moves to `to` (phase 15a).
    Move { from: uuid::Uuid, to: uuid::Uuid, engine: crate::Engine, ack: mpsc::SyncSender<Result<super::MovedHistory>> },
    /// Its undo.
    UndoMove(Box<super::MovedHistory>, mpsc::SyncSender<Result<()>>),
    /// A table or view opened ([`super::History::record_table_open`]).
    TableOpen { connection: uuid::Uuid, schema: String, name: String, at: i64 },
    ColumnUse { connection: uuid::Uuid, schema: String, name: String, columns: Vec<String>, at: i64 },
    /// The Agent panel's rows ([`super::History::record_activity`]).
    Activity(Vec<super::ActivityRecord>),
    ForgetActivity(uuid::Uuid),
    DropActivity(uuid::Uuid, u64),
    /// Sent once at open (`activity::drop_cleared`): off the UI thread.
    DropClearedActivity,
    Flush(mpsc::SyncSender<()>),
}

/// How long an open is kept, in days: well past the longest window read.
const OPENS_KEPT_DAYS: i64 = 400;

/// A name record to write.
pub(crate) struct NameRow {
    pub connection: uuid::Uuid,
    pub engine: Option<crate::Engine>,
    pub sql: String,
    pub name: String,
    pub by: String,
    pub at: i64,
}

/// Writes (or replaces) the record of who wrote `name` on `connection`.
fn write_name(conn: &Connection, row: &NameRow) -> rusqlite::Result<()> {
    let text = row.sql.trim();
    let normalized = match row.engine {
        Some(engine) => normalize(text, engine),
        None => normalize_by(text, LexRules::hint(text)),
    };
    let key = QueryKey::of_normalized(row.connection, &normalized);
    conn.prepare_cached(
        "INSERT INTO names (connection, name, named_by, sql, key, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
         ON CONFLICT (connection, name) DO UPDATE SET named_by = excluded.named_by, sql = excluded.sql, \
            key = excluded.key, at = excluded.at",
    )?
    .execute(params![row.connection.as_bytes().as_slice(), row.name.trim(), row.by, normalized, key.0.as_slice(), row.at])?;
    Ok(())
}

/// The most messages one transaction takes.
const BATCH: usize = 1_024;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS queries (
    id INTEGER PRIMARY KEY,
    key BLOB NOT NULL UNIQUE,
    connection BLOB NOT NULL,
    text TEXT NOT NULL,
    first_run INTEGER NOT NULL,
    last_run INTEGER NOT NULL,
    run_count INTEGER NOT NULL,
    last_ok INTEGER NOT NULL,
    imported_from TEXT,
    imported_path TEXT,
    imported_line INTEGER,
    imported_at INTEGER
);
CREATE INDEX IF NOT EXISTS queries_recent ON queries (last_run);
CREATE INDEX IF NOT EXISTS queries_connection_recent ON queries (connection, last_run);
CREATE VIRTUAL TABLE IF NOT EXISTS queries_fts USING fts5 (
    text, content = 'queries', content_rowid = 'id', tokenize = 'trigram'
);
CREATE TRIGGER IF NOT EXISTS queries_fts_insert AFTER INSERT ON queries BEGIN
    INSERT INTO queries_fts (rowid, text) VALUES (new.id, new.text);
END;
CREATE TRIGGER IF NOT EXISTS queries_fts_update AFTER UPDATE OF text ON queries
WHEN old.text IS NOT new.text BEGIN
    INSERT INTO queries_fts (queries_fts, rowid, text) VALUES ('delete', old.id, old.text);
    INSERT INTO queries_fts (rowid, text) VALUES (new.id, new.text);
END;
CREATE TRIGGER IF NOT EXISTS queries_fts_delete AFTER DELETE ON queries BEGIN
    INSERT INTO queries_fts (queries_fts, rowid, text) VALUES ('delete', old.id, old.text);
END;

-- Results, and the result columns of runs (result_state, result_id, shape,
-- columns, key_rule, change, cell, cell_kept) and keep_results_log: written
-- until phase 23 (Result history), read by older builds. Nothing writes
-- them now but result_state (0, "no result kept"); the tables stay so a
-- file keeps working in both, and what they hold goes as runs are pruned
-- and with Clear history.
CREATE TABLE IF NOT EXISTS results (
    id INTEGER PRIMARY KEY,
    hash BLOB NOT NULL UNIQUE,
    data BLOB NOT NULL,
    columns INTEGER NOT NULL,
    rows INTEGER NOT NULL,
    size INTEGER NOT NULL,
    stored INTEGER NOT NULL,
    refs INTEGER NOT NULL,
    last_used INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS results_last_used ON results (last_used, id);

CREATE TABLE IF NOT EXISTS runs (
    id INTEGER PRIMARY KEY,
    query_id INTEGER NOT NULL,
    at INTEGER NOT NULL,
    source_kind INTEGER NOT NULL,
    source_detail TEXT,
    class INTEGER,
    elapsed_us INTEGER NOT NULL,
    rows INTEGER,
    ok INTEGER NOT NULL,
    summary TEXT NOT NULL,
    result_state INTEGER NOT NULL,
    result_id INTEGER,
    shape INTEGER,
    columns TEXT,
    command TEXT,
    affected INTEGER,
    error_text TEXT,
    key_rule TEXT,
    change TEXT,
    cell TEXT,
    cell_kept INTEGER,
    name TEXT,
    named_by TEXT,
    name_was TEXT,
    reason TEXT,
    agent_name TEXT,
    code_run TEXT,
    code_step INTEGER,
    code_sha TEXT,
    code_saved TEXT
);
CREATE INDEX IF NOT EXISTS runs_query ON runs (query_id, id);

-- Who wrote a query name (phase 12), by connection and name: an edited
-- query has new text, so the name finds what it named.
CREATE TABLE IF NOT EXISTS names (
    connection BLOB NOT NULL,
    name TEXT NOT NULL,
    named_by TEXT NOT NULL,
    sql TEXT NOT NULL,
    key BLOB NOT NULL,
    at INTEGER NOT NULL,
    PRIMARY KEY (connection, name)
);
CREATE INDEX IF NOT EXISTS names_key ON names (key, at);

-- Each time the user opened a table or view (the sidebar's Frequently
-- opened counts them with the runs that name the table). `schema` is empty
-- where the engine has none. Rows older than OPENS_KEPT_DAYS go as new ones
-- are written.
CREATE TABLE IF NOT EXISTS table_opens (
    connection BLOB NOT NULL,
    schema TEXT NOT NULL,
    name TEXT NOT NULL,
    at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS table_opens_connection ON table_opens (connection, at);

-- A column the user or an agent filtered or sorted by in a table tab, or
-- committed an edit to: one row per column each time. Names only, never a
-- value. Kept and cleared as table_opens is.
CREATE TABLE IF NOT EXISTS column_uses (
    connection BLOB NOT NULL,
    schema TEXT NOT NULL,
    name TEXT NOT NULL,
    col TEXT NOT NULL,
    at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS column_uses_table ON column_uses (connection, schema, name, at);
CREATE INDEX IF NOT EXISTS column_uses_at ON column_uses (at);

-- The Agent panel's rows, per connection: `data` is the row as the app
-- serialises it (no SQL, no values); `runs` is a JSON list of the run ids
-- whose query text its statements are read from (`activity.rs`).
CREATE TABLE IF NOT EXISTS activity (
    connection BLOB NOT NULL,
    uid INTEGER NOT NULL,
    at INTEGER NOT NULL,
    data TEXT NOT NULL,
    runs TEXT NOT NULL,
    PRIMARY KEY (connection, uid)
);
CREATE INDEX IF NOT EXISTS activity_at ON activity (connection, at);

CREATE TABLE IF NOT EXISTS keep_results_log (
    id INTEGER PRIMARY KEY,
    connection BLOB NOT NULL,
    at INTEGER NOT NULL,
    keep INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS keep_results_log_connection ON keep_results_log (connection, at);
CREATE INDEX IF NOT EXISTS runs_result ON runs (result_id) WHERE result_id IS NOT NULL;

-- A run going away releases its query (unless it was imported) and its result.
CREATE TRIGGER IF NOT EXISTS runs_delete AFTER DELETE ON runs BEGIN
    UPDATE queries SET run_count = run_count - 1 WHERE id = old.query_id;
    DELETE FROM queries WHERE id = old.query_id AND run_count <= 0 AND imported_from IS NULL;
    UPDATE results SET refs = refs - 1 WHERE id = old.result_id;
    DELETE FROM results WHERE id = old.result_id AND refs <= 0;
END;
-- A run giving up its result (the result budget) releases it.
CREATE TRIGGER IF NOT EXISTS runs_release AFTER UPDATE OF result_id ON runs
WHEN old.result_id IS NOT NULL AND new.result_id IS NOT old.result_id BEGIN
    UPDATE results SET refs = refs - 1 WHERE id = old.result_id;
    DELETE FROM results WHERE id = old.result_id AND refs <= 0;
END;
"#;

/// 6: `column_uses`, a new table, so older files need no change.
/// 7: `activity`, a new table; older builds ignore it.
const SCHEMA_VERSION: &str = "7";

/// Columns added to `queries` in schema 3 (phase 11d: imported statements).
const QUERIES_ADDED: &[(&str, &str)] =
    &[("imported_from", "TEXT"), ("imported_path", "TEXT"), ("imported_line", "INTEGER"), ("imported_at", "INTEGER")];

/// Columns added to `runs` after schema 1 (compare by shape), added to a
/// file made before them.
const RUNS_ADDED: &[(&str, &str)] = &[
    ("shape", "INTEGER"),
    ("columns", "TEXT"),
    ("command", "TEXT"),
    ("affected", "INTEGER"),
    ("error_text", "TEXT"),
    ("key_rule", "TEXT"),
    ("change", "TEXT"),
    ("cell", "TEXT"),
    ("cell_kept", "INTEGER"),
    // Schema 4 (phase 12: query names).
    ("name", "TEXT"),
    ("named_by", "TEXT"),
    ("name_was", "TEXT"),
    ("reason", "TEXT"),
    // Schema 5 (phase 17: agent names and code runs).
    ("agent_name", "TEXT"),
    ("code_run", "TEXT"),
    ("code_step", "INTEGER"),
    ("code_sha", "TEXT"),
    ("code_saved", "TEXT"),
];

fn migrate(conn: &Connection) -> Result<()> {
    let have: Vec<String> =
        conn.prepare("PRAGMA table_info(runs)")?.query_map([], |r| r.get::<_, String>(1))?.collect::<rusqlite::Result<_>>()?;
    for (name, ty) in RUNS_ADDED {
        if !have.iter().any(|h| h == name) {
            conn.execute_batch(&format!("ALTER TABLE runs ADD COLUMN {name} {ty};"))?;
        }
    }
    let have: Vec<String> =
        conn.prepare("PRAGMA table_info(queries)")?.query_map([], |r| r.get::<_, String>(1))?.collect::<rusqlite::Result<_>>()?;
    if !have.iter().any(|h| h == "imported_from") {
        for (name, ty) in QUERIES_ADDED {
            conn.execute_batch(&format!("ALTER TABLE queries ADD COLUMN {name} {ty};"))?;
        }
        // The trigger of schema 2 would delete an imported query with its
        // last run.
        conn.execute_batch(
            "DROP TRIGGER IF EXISTS runs_delete;
             CREATE TRIGGER runs_delete AFTER DELETE ON runs BEGIN
                 UPDATE queries SET run_count = run_count - 1 WHERE id = old.query_id;
                 DELETE FROM queries WHERE id = old.query_id AND run_count <= 0 AND imported_from IS NULL;
                 UPDATE results SET refs = refs - 1 WHERE id = old.result_id;
                 DELETE FROM results WHERE id = old.result_id AND refs <= 0;
             END;",
        )?;
    }
    conn.execute("INSERT OR REPLACE INTO meta (key, value) VALUES ('schema', ?1)", [SCHEMA_VERSION])?;
    Ok(())
}
const IMPORTED_KEY: &str = "imported_jsonl";

/// `meta` key of the next run id, shared by every process using the file.
const NEXT_RUN_KEY: &str = "next_run_id";

/// Takes the next run id from the file's counter, in one write statement
/// (atomic across processes sharing the file): never one handed out
/// before, nor one below a run already written (a file from before the
/// counter, or a writer that numbered runs itself).
pub(crate) fn take_run_id(conn: &Connection) -> rusqlite::Result<i64> {
    conn.prepare_cached(
        "INSERT INTO meta (key, value) VALUES (?1, (SELECT coalesce(max(id), 0) + 2 FROM runs)) \
         ON CONFLICT (key) DO UPDATE SET \
            value = max(CAST(value AS INTEGER), (SELECT coalesce(max(id), 0) + 1 FROM runs)) + 1 \
         RETURNING CAST(value AS INTEGER) - 1",
    )?
    .query_row([NEXT_RUN_KEY], |r| r.get(0))
}

/// A connection that only takes run ids ([`take_run_id`]), for the
/// threads that record runs.
pub(crate) fn open_ids(path: &Path) -> Result<Connection> {
    let conn = Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .with_context(|| format!("opening {}", path.display()))?;
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    Ok(conn)
}

/// Creates the file (0600) and the schema; the write connection.
pub(crate) fn open_db(path: &Path) -> Result<Connection> {
    if !path.exists() {
        let mut opts = std::fs::OpenOptions::new();
        opts.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            opts.mode(0o600);
        }
        opts.open(path).with_context(|| format!("creating {}", path.display()))?;
    }
    let conn = Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
    conn.busy_timeout(Duration::from_secs(5))?;
    // Before the first table: freed pages can be returned to the file system.
    conn.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.execute_batch(SCHEMA).context("creating the history schema")?;
    migrate(&conn).context("updating the history schema")?;
    Ok(conn)
}

/// Imports `history.jsonl` once and prunes to the limits (before the
/// first run is numbered), then starts the writer thread. The highest run
/// id so far.
pub(crate) fn spawn(
    conn: Connection,
    dir: PathBuf,
    inner: Arc<Inner>,
    rx: mpsc::Receiver<Msg>,
) -> Result<(std::thread::JoinHandle<()>, i64)> {
    let mut w = Writer { conn, dir, inner, stats: Stats::default() };
    if let Err(e) = w.start() {
        log::warn!("history: {e:#}");
    }
    let last: i64 = w.conn.query_row("SELECT coalesce(max(id), 0) FROM runs", [], |r| r.get(0))?;
    let thread = std::thread::Builder::new()
        .name("jnana-history".into())
        .spawn(move || {
            while let Ok(first) = rx.recv() {
                let mut batch = vec![first];
                while batch.len() < BATCH {
                    match rx.try_recv() {
                        Ok(m) => batch.push(m),
                        Err(_) => break,
                    }
                }
                w.apply(batch);
            }
        })
        .context("starting the history writer")?;
    Ok((thread, last))
}

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Stats {
    runs: u64,
    result_bytes: u64,
}

struct Writer {
    conn: Connection,
    dir: PathBuf,
    inner: Arc<Inner>,
    stats: Stats,
}

impl Writer {
    fn start(&mut self) -> Result<()> {
        self.stats = count(&self.conn)?;
        self.import_jsonl()?;
        let limits = *self.inner.limits.lock();
        let tx = self.conn.transaction()?;
        let pruned = prune(&tx, &limits, &mut self.stats)?;
        tx.commit()?;
        if pruned {
            self.vacuum();
        }
        Ok(())
    }

    /// `history.jsonl` (before phase 7), once.
    fn import_jsonl(&mut self) -> Result<()> {
        let done: Option<String> =
            self.conn.query_row("SELECT value FROM meta WHERE key = ?1", [IMPORTED_KEY], |r| r.get(0)).optional()?;
        if done.is_some() {
            return Ok(());
        }
        let path = self.dir.join(HISTORY_FILE);
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        let tx = self.conn.transaction()?;
        let mut n = 0usize;
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            if let Ok(entry) = serde_json::from_str::<HistoryEntry>(line) {
                insert_run(&tx, entry.into_run(), None, &mut self.stats)?;
                n += 1;
            }
        }
        tx.execute("INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)", params![IMPORTED_KEY, n.to_string()])?;
        tx.commit()?;
        if n > 0 {
            self.inner.changes.send_modify(|g| *g += 1);
        }
        Ok(())
    }

    fn apply(&mut self, batch: Vec<Msg>) {
        let limits = *self.inner.limits.lock();
        let mut flushes = Vec::new();
        let mut clears = Vec::new();
        let mut counted: Vec<(mpsc::SyncSender<Result<usize>>, usize)> = Vec::new();
        let mut moves: Vec<(mpsc::SyncSender<Result<super::MovedHistory>>, Result<super::MovedHistory>)> = Vec::new();
        let mut undos: Vec<(mpsc::SyncSender<Result<()>>, Result<()>)> = Vec::new();
        let before = self.stats;
        let r: Result<bool> = (|| {
            // Takes the write lock up front: another process sharing the
            // file then waits (busy timeout) rather than failing midway.
            let mut tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let mut cleared = false;
            for msg in batch {
                match msg {
                    Msg::Run(run, id) => {
                        if let Err(e) = insert_run(&tx, *run, Some(id), &mut self.stats) {
                            log::warn!("history: recording a run: {e:#}");
                        }
                    }
                    Msg::Prune => {}
                    Msg::TableOpen { connection, schema, name, at } => {
                        let kept_since = at - OPENS_KEPT_DAYS * 86_400 * 1_000_000;
                        let written = tx
                            .execute("INSERT INTO table_opens (connection, schema, name, at) VALUES (?1, ?2, ?3, ?4)", params![connection.as_bytes().as_slice(), schema, name, at])
                            .and_then(|_| tx.execute("DELETE FROM table_opens WHERE at < ?1", [kept_since]));
                        if let Err(e) = written {
                            log::warn!("history: recording a table open: {e:#}");
                        }
                    }
                    Msg::ColumnUse { connection, schema, name, columns, at } => {
                        let kept_since = at - OPENS_KEPT_DAYS * 86_400 * 1_000_000;
                        let c = connection.as_bytes().as_slice();
                        let written = columns
                            .iter()
                            .try_for_each(|column| {
                                tx.execute(
                                    "INSERT INTO column_uses (connection, schema, name, col, at) VALUES (?1, ?2, ?3, ?4, ?5)",
                                    params![c, schema, name, column, at],
                                )
                                .map(drop)
                            })
                            .and_then(|()| tx.execute("DELETE FROM column_uses WHERE at < ?1", [kept_since]));
                        if let Err(e) = written {
                            log::warn!("history: recording a column's use: {e:#}");
                        }
                    }
                    Msg::Activity(records) => {
                        if let Err(e) = super::activity::write(&tx, &records) {
                            log::warn!("history: recording agent activity: {e:#}");
                        }
                    }
                    Msg::DropClearedActivity => {
                        if let Err(e) = super::activity::drop_cleared(&tx) {
                            log::warn!("history: agent activity of cleared connections: {e:#}");
                        }
                    }
                    Msg::DropActivity(connection, uid) => {
                        tx.execute("DELETE FROM activity WHERE connection = ?1 AND uid = ?2", params![connection.as_bytes().as_slice(), uid as i64])?;
                    }
                    Msg::ForgetActivity(connection) => {
                        tx.execute("DELETE FROM activity WHERE connection = ?1", [connection.as_bytes().as_slice()])?;
                    }
                    Msg::Clear(None, ack) => {
                        tx.execute_batch(
                            "DELETE FROM runs; DELETE FROM queries; DELETE FROM results; DELETE FROM keep_results_log; DELETE FROM names; DELETE FROM table_opens; DELETE FROM column_uses; DELETE FROM activity;",
                        )?;
                        self.stats = Stats::default();
                        cleared = true;
                        clears.push(ack);
                    }
                    Msg::Clear(Some(connection), ack) => {
                        let c = connection.as_bytes().as_slice();
                        // The triggers drop its queries and release results.
                        tx.execute("DELETE FROM runs WHERE query_id IN (SELECT id FROM queries WHERE connection = ?1)", [c])?;
                        tx.execute("DELETE FROM queries WHERE connection = ?1", [c])?;
                        tx.execute("DELETE FROM keep_results_log WHERE connection = ?1", [c])?;
                        tx.execute("DELETE FROM names WHERE connection = ?1", [c])?;
                        tx.execute("DELETE FROM table_opens WHERE connection = ?1", [c])?;
                        tx.execute("DELETE FROM column_uses WHERE connection = ?1", [c])?;
                        tx.execute("DELETE FROM activity WHERE connection = ?1", [c])?;
                        self.stats = count(&tx)?;
                        cleared = true;
                        clears.push(ack);
                    }
                    Msg::Import { from, statements, ack } => {
                        let n = import(&tx, &from, statements)?;
                        counted.push((ack, n));
                    }
                    Msg::RemoveImported { from, connection, ack } => {
                        let c = connection.as_bytes().as_slice();
                        let n = tx.execute(
                            "DELETE FROM queries WHERE connection = ?1 AND imported_from = ?2 AND run_count <= 0",
                            params![c, from],
                        )?;
                        tx.execute(
                            "UPDATE queries SET imported_from = NULL, imported_path = NULL, imported_line = NULL, imported_at = NULL \
                             WHERE connection = ?1 AND imported_from = ?2",
                            params![c, from],
                        )?;
                        counted.push((ack, n));
                    }
                    Msg::Name(row) => {
                        if let Err(e) = write_name(&tx, &row) {
                            log::warn!("history: recording a name: {e:#}");
                        }
                    }
                    Msg::Move { from, to, engine, ack } => {
                        // In its own savepoint: a failure leaves the rest of
                        // the batch and this connection's history as they were.
                        let sp = tx.savepoint()?;
                        match super::moves::move_connection(&sp, from, to, engine) {
                            Ok(m) => {
                                sp.commit()?;
                                moves.push((ack, Ok(m)));
                            }
                            Err(e) => {
                                drop(sp);
                                moves.push((ack, Err(e)));
                            }
                        }
                    }
                    Msg::UndoMove(moved, ack) => {
                        let sp = tx.savepoint()?;
                        match super::moves::undo_move(&sp, &moved) {
                            Ok(()) => {
                                sp.commit()?;
                                undos.push((ack, Ok(())));
                            }
                            Err(e) => {
                                drop(sp);
                                undos.push((ack, Err(e)));
                            }
                        }
                    }
                    Msg::Flush(ack) => flushes.push(ack),
                }
            }
            let pruned = prune(&tx, &limits, &mut self.stats)?;
            tx.commit()?;
            Ok(pruned || cleared)
        })();
        match r {
            Ok(freed) => {
                if freed {
                    self.vacuum();
                }
                self.inner.changes.send_modify(|g| *g += 1);
                for c in clears {
                    let _ = c.send(Ok(()));
                }
                for (c, n) in counted {
                    let _ = c.send(Ok(n));
                }
                for (c, r) in moves {
                    let _ = c.send(r);
                }
                for (c, r) in undos {
                    let _ = c.send(r);
                }
            }
            Err(e) => {
                log::warn!("history: {e:#}");
                self.stats = before;
                for c in clears {
                    let _ = c.send(Err(anyhow::anyhow!("{e:#}")));
                }
                for (c, _) in counted {
                    let _ = c.send(Err(anyhow::anyhow!("{e:#}")));
                }
                for (c, _) in moves {
                    let _ = c.send(Err(anyhow::anyhow!("{e:#}")));
                }
                for (c, _) in undos {
                    let _ = c.send(Err(anyhow::anyhow!("{e:#}")));
                }
            }
        }
        for f in flushes {
            let _ = f.send(());
        }
    }

    /// Returns freed pages to the file system (outside a transaction).
    fn vacuum(&self) {
        if let Err(e) = self.conn.execute_batch("PRAGMA incremental_vacuum;") {
            log::debug!("history: incremental vacuum: {e}");
        }
    }
}

fn count(conn: &Connection) -> Result<Stats> {
    let runs: i64 = conn.query_row("SELECT count(*) FROM runs", [], |r| r.get(0))?;
    Ok(Stats { runs: runs.max(0) as u64, result_bytes: result_bytes(conn)? })
}

fn result_bytes(conn: &Connection) -> Result<u64> {
    let b: i64 = conn.query_row("SELECT coalesce(sum(stored), 0) FROM results", [], |r| r.get(0))?;
    Ok(b.max(0) as u64)
}

/// Writes a run: its query, outcome, names and code step; never its result
/// (the result columns stay NULL and `result_state` says none was kept).
pub(crate) fn insert_run(conn: &Connection, run: NewRun, id: Option<i64>, stats: &mut Stats) -> Result<()> {
    let text = run.sql.trim();
    let normalized = match run.engine {
        Some(engine) => normalize(text, engine),
        None => normalize_by(text, LexRules::hint(text)),
    };
    let key = QueryKey::of_normalized(run.connection, &normalized);
    let at = micros(run.at);
    let name = run.name.as_deref().map(str::trim).filter(|n| !n.is_empty());
    let named_by = name.and(run.named_by.as_ref()).map(|b| b.as_text().to_string());
    let name_was = run.name_was.as_deref().map(str::trim).filter(|n| !n.is_empty());
    let reason = run.reason.as_deref().map(str::trim).filter(|n| !n.is_empty());
    let agent_name = run.agent_name.as_deref().map(str::trim).filter(|n| !n.is_empty());
    let code = run.code.as_ref();
    let query_id: i64 = conn
        .prepare_cached(
            "INSERT INTO queries (key, connection, text, first_run, last_run, run_count, last_ok) \
             VALUES (?1, ?2, ?3, ?4, ?4, 1, ?5) \
             ON CONFLICT (key) DO UPDATE SET \
                text = CASE WHEN run_count <= 0 OR excluded.last_run >= last_run THEN excluded.text ELSE text END, \
                last_ok = CASE WHEN run_count <= 0 OR excluded.last_run >= last_run THEN excluded.last_ok ELSE last_ok END, \
                first_run = CASE WHEN run_count <= 0 THEN excluded.first_run ELSE min(first_run, excluded.first_run) END, \
                last_run = CASE WHEN run_count <= 0 THEN excluded.last_run ELSE max(last_run, excluded.last_run) END, \
                run_count = max(run_count, 0) + 1 \
             RETURNING id",
        )?
        .query_row(params![key.0.as_slice(), run.connection.as_bytes().as_slice(), text, at, run.ok], |r| r.get(0))?;
    let command = run.command.clone().or_else(|| shape::command_tag(text, run.engine, if run.ok { run.rows } else { None }));
    let affected = run.affected;
    let error_text = if run.ok { None } else { Some(run.error.clone().unwrap_or_else(|| run.summary.clone())) };
    // An import's run takes the next id from the shared counter, so it can
    // never take one another thread or process has reserved.
    let id = match id {
        Some(id) => id,
        None => take_run_id(conn)?,
    };
    // The result columns (result_id, shape, columns, key_rule, change, cell,
    // cell_kept) are left NULL: what an older build reads as "no result
    // kept", a message-shaped run.
    conn.prepare_cached(
        "INSERT INTO runs (id, query_id, at, source_kind, source_detail, class, elapsed_us, rows, ok, summary, result_state, \
         command, affected, error_text, name, named_by, name_was, reason, agent_name, code_run, code_step, code_sha, code_saved) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23)",
    )?
    .execute(params![
        id,
        query_id,
        at,
        run.source.kind().code(),
        run.source.detail(),
        run.class.map(class_code),
        run.elapsed.as_micros().min(i64::MAX as u128) as i64,
        run.rows.map(|n| n.min(i64::MAX as u64) as i64),
        run.ok,
        run.summary,
        NO_RESULT_CODE,
        command,
        affected.map(|n| n.min(i64::MAX as u64) as i64),
        error_text,
        name,
        named_by.as_deref(),
        name_was,
        reason,
        agent_name,
        code.map(|c| c.run.to_string()),
        code.map(|c| c.step),
        code.map(|c| c.sha.as_str()),
        code.and_then(|c| c.saved.as_deref()),
    ])?;
    // A run that carries a name also records who wrote it, with the SQL it
    // named (what `decide` compares a later run with).
    if let (Some(name), Some(by)) = (name, named_by) {
        let row = NameRow { connection: run.connection, engine: run.engine, sql: text.to_string(), name: name.to_string(), by, at };
        write_name(conn, &row)?;
    }
    stats.runs += 1;
    Ok(())
}

/// Adds imported statements as queries without runs (an imported query's
/// first and last run are the script's time until it is run). How many
/// queries were new.
fn import(conn: &Connection, from: &str, statements: Vec<ImportedStatement>) -> Result<usize> {
    let mut new = 0;
    for s in statements {
        let text = s.sql.trim();
        if text.is_empty() {
            continue;
        }
        let normalized = match s.engine {
            Some(engine) => normalize(text, engine),
            None => normalize_by(text, LexRules::hint(text)),
        };
        if normalized.is_empty() {
            continue;
        }
        let key = QueryKey::of_normalized(s.connection, &normalized);
        let exists: bool = conn.prepare_cached("SELECT 1 FROM queries WHERE key = ?1")?.query_row([key.0.as_slice()], |_| Ok(())).optional()?.is_some();
        let at = micros(s.at);
        let path = s.path.as_ref().map(|p| p.to_string_lossy().into_owned());
        conn.prepare_cached(
            "INSERT INTO queries (key, connection, text, first_run, last_run, run_count, last_ok, \
                                  imported_from, imported_path, imported_line, imported_at) \
             VALUES (?1, ?2, ?3, ?4, ?4, 0, 1, ?5, ?6, ?7, ?4) \
             ON CONFLICT (key) DO UPDATE SET \
                imported_path = CASE WHEN imported_from IS NULL THEN excluded.imported_path ELSE imported_path END, \
                imported_line = CASE WHEN imported_from IS NULL THEN excluded.imported_line ELSE imported_line END, \
                imported_at = CASE WHEN imported_from IS NULL THEN excluded.imported_at ELSE imported_at END, \
                imported_from = coalesce(imported_from, excluded.imported_from)",
        )?
        .execute(params![key.0.as_slice(), s.connection.as_bytes().as_slice(), text, at, from, path, s.line.map(i64::from)])?;
        if !exists {
            new += 1;
        }
    }
    Ok(new)
}

/// Prunes to the limits: the oldest runs beyond `max_runs`; then, while the
/// stored results exceed the budget, the least recently used result is
/// taken from every run that points at it (those runs say "pruned") and so
/// deleted. Whether anything was removed.
pub(crate) fn prune(conn: &Connection, limits: &super::HistoryLimits, stats: &mut Stats) -> Result<bool> {
    let mut removed = false;
    if stats.runs > limits.max_runs {
        let excess = (stats.runs - limits.max_runs).min(i64::MAX as u64) as i64;
        let n = conn.execute("DELETE FROM runs WHERE id IN (SELECT id FROM runs ORDER BY id LIMIT ?1)", [excess])?;
        stats.runs = stats.runs.saturating_sub(n as u64);
        stats.result_bytes = result_bytes(conn)?;
        removed |= n > 0;
    }
    while stats.result_bytes > limits.max_total_result_bytes {
        let oldest: Option<(i64, i64)> = conn
            .prepare_cached("SELECT id, stored FROM results ORDER BY last_used, id LIMIT 1")?
            .query_row([], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        let Some((id, stored)) = oldest else {
            stats.result_bytes = 0;
            break;
        };
        conn.prepare_cached("UPDATE runs SET result_id = NULL, result_state = ?1 WHERE result_id = ?2")?
            .execute(params![PRUNED_CODE, id])?;
        // The trigger deleted it with its last reference; this covers a
        // reference count that drifted.
        conn.prepare_cached("DELETE FROM results WHERE id = ?1")?.execute([id])?;
        stats.result_bytes = stats.result_bytes.saturating_sub(stored.max(0) as u64);
        removed = true;
    }
    Ok(removed)
}
