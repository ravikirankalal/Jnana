use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use chrono::TimeZone as _;

use super::*;
use crate::store::HISTORY_FILE;

fn temp_dir() -> PathBuf {
    std::env::temp_dir().join(format!("jnana-history-test-{}", uuid::Uuid::new_v4().simple()))
}

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn open(limits: HistoryLimits) -> (Dir, History) {
    let dir = Dir(temp_dir());
    let h = History::open(&dir.0, limits).unwrap();
    (dir, h)
}

fn base() -> DateTime<Local> {
    Local.with_ymd_and_hms(2026, 12, 2, 9, 0, 0).unwrap()
}

/// A read's row count. (`_content` named what the rows held when History
/// kept results; only the count is recorded now.)
fn answer(rows: usize, _content: &str) -> u64 {
    rows as u64
}

/// A one-row, one-column read.
fn count_of(_value: &str) -> u64 {
    1
}

fn read(conn: uuid::Uuid, sql: &str, at: i64, rows: u64) -> NewRun {
    NewRun {
        connection: conn,
        engine: Some(Engine::Postgres),
        sql: sql.into(),
        at: base() + chrono::Duration::seconds(at),
        source: RunSource::QueryTab { title: "Query 1".into() },
        class: Some(StatementClass::Read),
        elapsed: Duration::from_millis(3),
        rows: Some(rows),
        ok: true,
        summary: format!("{rows} rows"),
        ..Default::default()
    }
}

fn write(conn: uuid::Uuid, sql: &str, at: i64) -> NewRun {
    NewRun {
        class: Some(StatementClass::Write),
        summary: "1 affected".into(),
        rows: Some(1),
        source: RunSource::File(PathBuf::from("/scripts/fix.sql")),
        ..read(conn, sql, at, 0)
    }
}

/// `runs.result_state` and the result columns of run `id`, as stored.
fn stored_result_columns(h: &History, id: HistoryRunId) -> (i64, [Option<String>; 7]) {
    h.read
        .lock()
        .query_row(
            "SELECT result_state, CAST(result_id AS TEXT), CAST(shape AS TEXT), columns, key_rule, change, cell, \
             CAST(cell_kept AS TEXT) FROM runs WHERE id = ?1",
            [id.0],
            |r| Ok((r.get(0)?, [r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?])),
        )
        .unwrap()
}

fn table_rows(h: &History, table: &str) -> i64 {
    h.read.lock().query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap()
}

fn key(conn: uuid::Uuid, sql: &str) -> QueryKey {
    QueryKey::of(conn, Engine::Postgres, sql)
}

#[test]
fn one_history_per_query_across_sources_and_spellings() {
    let (_d, h) = open(HistoryLimits::default());
    let c = uuid::Uuid::new_v4();
    h.record_run(read(c, "SELECT * FROM orders", 0, answer(2, "a")));
    let mut from_file = read(c, "select *\n  from ORDERS;", 10, answer(2, "a"));
    from_file.source = RunSource::File(PathBuf::from("/scripts/daily.sql"));
    h.record_run(from_file);
    let mut terminal = read(c, "SELECT * FROM orders WHERE id = 5", 20, answer(1, "a"));
    terminal.source = RunSource::Terminal { title: "Terminal 1".into() };
    h.record_run(terminal);
    h.flush();

    let q = h.query(key(c, "SELECT * FROM orders")).unwrap().expect("one query");
    assert_eq!(q.run_count, 2);
    assert_eq!(q.text, "select *\n  from ORDERS;", "the latest original text");
    assert_eq!(q.first_run, base());
    let recent = h.recent_queries(Some(c), 10).unwrap();
    assert_eq!(recent.len(), 2, "id = 5 is its own query");
    assert_eq!(recent[0].text, "SELECT * FROM orders WHERE id = 5");
    assert!(h.recent_queries(Some(uuid::Uuid::new_v4()), 10).unwrap().is_empty());

    let page = h.runs(q.key, &RunFilter::default(), None, 10).unwrap();
    assert_eq!(page.runs.len(), 2);
    assert_eq!(page.runs[0].source, RunSource::File(PathBuf::from("/scripts/daily.sql")));
    assert_eq!(page.runs[1].source.kind(), SourceKind::QueryTab);
    assert_eq!(page.runs[0].class, Some(StatementClass::Read));
    assert_eq!(page.runs[0].rows, Some(2));
    assert_eq!(page.runs[0].elapsed, Duration::from_millis(3));
    assert_eq!(page.next, None);
}

/// Phase 23: Result history is gone. A run is its outcome, never its rows:
/// reads, writes and errors all write "no result kept" (0) and leave every
/// result column NULL, which an older build reads as a run without a
/// result; `results` and `keep_results_log` never grow.
#[test]
fn a_run_records_its_outcome_and_never_its_result() {
    let (_d, h) = open(HistoryLimits::default());
    let c = uuid::Uuid::new_v4();
    let mut ids = Vec::new();
    for i in 0..50 {
        ids.push(h.record_run(read(c, "SELECT id, name FROM customers ORDER BY id", i, answer(20, "n"))));
    }
    let one = h.record_run(read(c, "SELECT count(*) FROM orders", 60, count_of("1502")));
    let update = h.record_run(NewRun { affected: Some(412), ..write(c, "UPDATE orders SET x = 1", 61) });
    let failed = h.record_run(NewRun {
        ok: false,
        rows: None,
        summary: "relation \"nope\" does not exist".into(),
        ..read(c, "SELECT * FROM nope", 62, 0)
    });
    ids.extend([one, update, failed]);
    h.flush();
    for id in &ids {
        assert_eq!(stored_result_columns(&h, *id), (0, Default::default()), "run {id:?}");
    }
    assert_eq!(table_rows(&h, "results"), 0);
    assert_eq!(table_rows(&h, "keep_results_log"), 0);
    assert_eq!(h.result_usage().unwrap(), (0, 0));
    // What a run is still told by.
    let r = h.run(one).unwrap().expect("run");
    assert_eq!((r.rows, r.ok, r.command.as_deref()), (Some(1), true, Some("SELECT 1")));
    let u = h.run(update).unwrap().expect("run");
    assert_eq!((u.command.as_deref(), u.affected), (Some("UPDATE 1"), Some(412)));
    let f = h.run(failed).unwrap().expect("run");
    assert!(!f.ok && f.summary.contains("nope"));
}

/// Puts a result on run `id` the way a build before phase 23 stored one
/// (`bytes` stored), through a connection of its own, as that build would.
fn keep_old_result(path: &std::path::Path, id: HistoryRunId, n: u8, bytes: i64, last_used: i64) {
    let w = rusqlite::Connection::open(path).unwrap();
    let rid: i64 = w
        .query_row(
            "INSERT INTO results (hash, data, columns, rows, size, stored, refs, last_used) \
             VALUES (?1, ?2, 1, 1, ?3, ?3, 1, ?4) RETURNING id",
            rusqlite::params![vec![n; 32], vec![0u8; bytes as usize], bytes, last_used],
            |r| r.get(0),
        )
        .unwrap();
    w.execute("UPDATE runs SET result_state = 1, result_id = ?1, shape = 3 WHERE id = ?2", [rid, id.0]).unwrap();
}

/// Results a file kept before phase 23 stay readable to an older build and
/// are never read here; they go with their runs (the run limit), past the
/// total budget (oldest first, their runs marked pruned), and with Clear
/// history. A new run beside them still records none.
#[test]
fn results_kept_before_go_with_their_runs_the_budget_and_clear() {
    let dir = Dir(temp_dir());
    let c = uuid::Uuid::new_v4();
    let ids: Vec<HistoryRunId> = {
        let h = History::open(&dir.0, HistoryLimits::default()).unwrap();
        let ids = (0..6).map(|i| h.record_run(read(c, &format!("SELECT {i}"), i, count_of("x")))).collect();
        h.flush();
        ids
    };
    let path = dir.0.join(HISTORY_DB);
    for (i, id) in ids.iter().enumerate() {
        keep_old_result(&path, *id, i as u8, 1_000, i as i64);
    }
    let h = History::open(&dir.0, HistoryLimits::default()).unwrap();
    h.flush();
    assert_eq!(h.result_usage().unwrap(), (6, 6_000));
    // Read as any other run: no result field, nothing fails.
    assert_eq!(h.run(ids[0]).unwrap().expect("run").rows, Some(1));

    // A new run records none.
    let new = h.record_run(read(c, "SELECT 0", 10, count_of("x")));
    h.flush();
    assert_eq!(stored_result_columns(&h, new).0, 0);
    assert_eq!(h.result_usage().unwrap().0, 6);

    // The run limit: the oldest run goes, and its result with it.
    h.set_limits(HistoryLimits { max_runs: 6, ..HistoryLimits::default() });
    h.flush();
    assert_eq!(h.len(), 6);
    assert!(h.run(ids[0]).unwrap().is_none());
    assert_eq!(h.result_usage().unwrap(), (5, 5_000));

    // The budget: least recently used first; the runs stay, marked pruned.
    h.set_limits(HistoryLimits { max_runs: 6, max_total_result_bytes: 3_000 });
    h.flush();
    assert_eq!(h.result_usage().unwrap(), (3, 3_000));
    assert_eq!(h.len(), 6);
    assert_eq!(stored_result_columns(&h, ids[1]).0, 5, "pruned");
    assert_eq!(stored_result_columns(&h, ids[1]).1[0], None);
    assert_eq!(stored_result_columns(&h, ids[5]).0, 1, "the newest is still there");

    h.clear_all().unwrap();
    assert_eq!(h.result_usage().unwrap(), (0, 0));
    assert_eq!(table_rows(&h, "keep_results_log"), 0);
}

#[test]
fn filters_and_paging() {
    let (_d, h) = open(HistoryLimits::default());
    let c = uuid::Uuid::new_v4();
    for i in 0..30 {
        let mut r = read(c, "SELECT count(*) FROM orders", i, answer(1, &i.to_string()));
        if i % 3 == 0 {
            r.source = RunSource::Terminal { title: "Terminal 2".into() };
        }
        if i % 5 == 0 {
            r.ok = false;
        }
        h.record_run(r);
    }
    h.flush();
    let k = key(c, "SELECT count(*) FROM orders");
    let all = RunFilter::default();
    assert_eq!(h.count_runs(k, &all).unwrap(), 30);
    let p1 = h.runs(k, &all, None, 12).unwrap();
    assert_eq!(p1.runs.len(), 12);
    let p2 = h.runs(k, &all, p1.next, 12).unwrap();
    let p3 = h.runs(k, &all, p2.next, 12).unwrap();
    assert_eq!(p3.runs.len(), 6);
    assert_eq!(p3.next, None);
    assert!(p1.runs[11].id > p2.runs[0].id, "newest first, no overlap");

    let terminal = RunFilter { sources: Some(vec![SourceKind::Terminal]), ..RunFilter::default() };
    assert_eq!(h.count_runs(k, &terminal).unwrap(), 10);
    let errors = RunFilter { status: StatusFilter::Error, ..RunFilter::default() };
    assert_eq!(h.count_runs(k, &errors).unwrap(), 6);
    let ok = RunFilter { status: StatusFilter::Ok, ..RunFilter::default() };
    assert_eq!(h.count_runs(k, &ok).unwrap(), 24);
    let window = RunFilter {
        since: Some(base() + chrono::Duration::seconds(10)),
        until: Some(base() + chrono::Duration::seconds(20)),
        ..RunFilter::default()
    };
    assert_eq!(h.count_runs(k, &window).unwrap(), 10);
    let none = RunFilter { sources: Some(vec![]), ..RunFilter::default() };
    assert_eq!(h.count_runs(k, &none).unwrap(), 0);
    assert_eq!(h.runs(key(c, "SELECT 'unknown'"), &all, None, 10).unwrap(), RunPage::default());
}

#[test]
fn run_limit_prunes_oldest() {
    let limits = HistoryLimits { max_runs: 10, ..HistoryLimits::default() };
    let (_d, h) = open(limits);
    let c = uuid::Uuid::new_v4();
    h.record_run(read(c, "SELECT 'old'", 0, answer(3, "only-old")));
    for i in 1..20 {
        h.record_run(read(c, "SELECT 'new'", i, answer(3, "new")));
    }
    h.flush();
    assert_eq!(h.len(), 10);
    assert!(h.query(key(c, "SELECT 'old'")).unwrap().is_none(), "a query without runs is gone");
    assert_eq!(h.query(key(c, "SELECT 'new'")).unwrap().unwrap().run_count, 10);

    // Lowering the limit prunes at once.
    h.set_limits(HistoryLimits { max_runs: 4, ..limits });
    h.flush();
    assert_eq!(h.len(), 4);
    assert_eq!(h.limits().max_runs, 4);
}

#[test]
fn search_by_words_and_short_words() {
    let (_d, h) = open(HistoryLimits::default());
    let c = uuid::Uuid::new_v4();
    h.record_run(read(c, "SELECT * FROM orders WHERE status = 'paid'", 0, answer(1, "a")));
    h.record_run(read(c, "select count(*) from customers", 1, answer(1, "b")));
    h.record_run(write(c, "UPDATE orders SET status = 'x' WHERE id = 7", 2));
    h.flush();
    assert_eq!(h.search_queries("ORDERS", None, 10).unwrap().len(), 2);
    assert_eq!(h.search_queries("count customers", None, 10).unwrap().len(), 1);
    // ("id" would also match 'paid': words are substrings.)
    assert_eq!(h.search_queries("orders 7", Some(c), 10).unwrap().len(), 1, "short words too");
    assert_eq!(h.search_queries("orders id", Some(c), 10).unwrap().len(), 2);
    assert_eq!(h.search_queries("nothing", None, 10).unwrap().len(), 0);
    assert_eq!(h.search_queries("paid\"", None, 10).unwrap().len(), 0, "quotes are escaped");
    assert_eq!(h.search_queries("  ", None, 10).unwrap().len(), 3, "no words: recent");
    // The old API.
    assert_eq!(h.search("orders").len(), 2);
}

#[test]
fn old_api_and_file_mode() {
    let dir = Dir(temp_dir());
    let (a, b) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
    let entry = |conn, sql: &str| HistoryEntry {
        at: chrono::Local::now(),
        connection: conn,
        sql: sql.into(),
        elapsed: Duration::from_micros(12_400),
        summary: "1 row".into(),
        ok: true,
        file: Some(PathBuf::from("/scripts/shop/daily.sql")),
    };
    {
        let h = History::open(&dir.0, HistoryLimits::default()).unwrap();
        assert!(h.is_empty());
        h.record(entry(a, "SELECT * FROM orders")).unwrap();
        h.record(entry(b, "select count(*) from customers")).unwrap();
        h.record(entry(a, "UPDATE orders SET status = 'x'")).unwrap();
    }
    // Dropping the store committed the queue; reopening reads it.
    let h = History::open(&dir.0, HistoryLimits::default()).unwrap();
    assert_eq!(h.len(), 3);
    let recent = h.recent(None, 2);
    assert_eq!(recent[0].sql, "UPDATE orders SET status = 'x'");
    assert_eq!(recent[1].connection, b);
    assert_eq!(h.recent(Some(a), 10).len(), 2);
    assert_eq!(h.recent(Some(a), 10)[0].elapsed, Duration::from_micros(12_400));
    assert_eq!(recent[0].file, Some(PathBuf::from("/scripts/shop/daily.sql")));
    assert_eq!(h.recent(None, usize::MAX).len(), 3, "an unbounded read is capped, not refused");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = fs::metadata(h.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    h.clear().unwrap();
    assert!(h.is_empty());
    assert_eq!(h.result_usage().unwrap(), (0, 0));
}

#[test]
fn imports_history_jsonl_once() {
    let dir = Dir(temp_dir());
    crate::store::create_private_dir(&dir.0).unwrap();
    let old = r#"{"at":"2026-11-30T19:40:13.850665748Z","connection":"d4f4cd21-ba42-40bb-b503-b0d862925102","sql":"SELECT 1","elapsed":2.25,"summary":"1 row","ok":true}"#;
    let with_file = r#"{"at":"2026-11-30T19:41:13Z","connection":"d4f4cd21-ba42-40bb-b503-b0d862925102","sql":"select 1;","elapsed":1.0,"summary":"1 row","ok":true,"file":"/s/a.sql"}"#;
    fs::write(dir.0.join(HISTORY_FILE), format!("{old}\n{{broken\n{with_file}\n")).unwrap();
    {
        let h = History::open(&dir.0, HistoryLimits::default()).unwrap();
        h.flush();
        assert_eq!(h.len(), 2, "the broken line is skipped");
        let q = h.recent_queries(None, 10).unwrap();
        assert_eq!(q.len(), 1, "one query, two spellings");
        assert_eq!(q[0].run_count, 2);
        assert_eq!(q[0].text, "select 1;");
        let runs = h.runs(q[0].key, &RunFilter::default(), None, 10).unwrap().runs;
        assert_eq!(runs[0].source, RunSource::File(PathBuf::from("/s/a.sql")));
        assert_eq!(runs[1].source, RunSource::Unknown);
        assert_eq!(runs[1].class, None);
        assert_eq!(stored_result_columns(&h, runs[1].id).0, 0);
    }
    let h = History::open(&dir.0, HistoryLimits::default()).unwrap();
    h.flush();
    assert_eq!(h.len(), 2, "not imported twice");
}

#[test]
fn changes_are_announced() {
    let (_d, h) = open(HistoryLimits::default());
    let mut rx = h.changes();
    let before = *rx.borrow_and_update();
    h.record_run(write(uuid::Uuid::new_v4(), "DELETE FROM t", 0));
    h.flush();
    assert!(rx.has_changed().unwrap());
    assert!(*rx.borrow() > before);
}

#[test]
fn limits_load_with_defaults_for_missing_fields() {
    // The per-result limits of a file written before phase 23 are ignored.
    let l: HistoryLimits = serde_json::from_str(r#"{"max_result_rows":50,"max_result_bytes":1024,"max_runs":7}"#).unwrap();
    assert_eq!(l.max_runs, 7);
    let l: HistoryLimits = serde_json::from_str(r#"{"max_result_rows":50}"#).unwrap();
    assert_eq!(l.max_runs, 100_000);
    assert_eq!(l.max_total_result_bytes, 500 * 1024 * 1024);
    let p: crate::store::Preferences = serde_json::from_str(r#"{"row_limit":5}"#).unwrap();
    assert_eq!(p.history, HistoryLimits::default());
}

/// 100,000 runs (the default limit) over 2,000 queries, then listing,
/// search, paging and one more batch past the limit. Ignored by default;
/// run in the QA phase with `--ignored`.
#[test]
#[ignore]
fn scale_100k_runs() {
    let (_d, h) = open(HistoryLimits::default());
    let conns = [uuid::Uuid::new_v4(), uuid::Uuid::new_v4()];
    let started = Instant::now();
    for i in 0..100_000i64 {
        let q = i % 2_000;
        let c = conns[(q % 2) as usize];
        let sql = format!("SELECT * FROM orders WHERE customer_id = {q} ORDER BY id");
        // Most queries return the same answer each time; some change.
        let salt = if q % 10 == 0 { format!("{q}-{}", i / 2_000) } else { q.to_string() };
        h.record_run(read(c, &sql, i, answer(20, &salt)));
    }
    h.flush();
    let write_time = started.elapsed();
    assert_eq!(h.len(), 100_000);
    eprintln!("100k runs written in {write_time:?}");

    let t = Instant::now();
    let recent = h.recent_queries(None, 50).unwrap();
    assert_eq!(recent.len(), 50);
    let found = h.search_queries("customer_id = 1234", None, 50).unwrap();
    assert_eq!(found.len(), 1);
    let k = found[0].key;
    let page = h.runs(k, &RunFilter::default(), None, 100).unwrap();
    assert_eq!(page.runs.len(), 50);
    let _ = h.run(page.runs[10].id).unwrap().unwrap();
    let _ = h.recent(None, DEFAULT_CAP);
    let reads = t.elapsed();
    eprintln!("reads in {reads:?}");
    assert!(reads < Duration::from_secs(2), "reads took {reads:?}");

    // Past the limit: the oldest are pruned as new runs arrive.
    let t = Instant::now();
    for i in 0..1_000i64 {
        h.record_run(write(conns[0], "UPDATE orders SET seen = true", 100_000 + i));
    }
    h.flush();
    assert_eq!(h.len(), 100_000);
    eprintln!("1,000 runs past the limit in {:?}", t.elapsed());
}

#[test]
fn command_and_error_are_recorded() {
    let (_d, h) = open(HistoryLimits::default());
    let c = uuid::Uuid::new_v4();
    let count = "SELECT count(*) FROM orders";
    let first = h.record_run(read(c, count, 1, count_of("1502")));
    let second = h.record_run(read(c, count, 2, count_of("1502")));
    assert!(first.0 < second.0, "ids in order");
    let update = h.record_run(NewRun { affected: Some(412), ..write(c, "UPDATE orders SET x = 1", 4) });
    let failed = h.record_run(NewRun {
        ok: false,
        rows: None,
        summary: "ERROR 42P01: relation \"nope\" does not exist".into(),
        error: Some("ERROR 42P01: relation \"nope\" does not exist\nHINT: check the name".into()),
        ..read(c, "SELECT * FROM nope", 5, 0)
    });
    h.flush();
    let r = |id| h.run(id).unwrap().expect("run");
    assert_eq!(r(first).command.as_deref(), Some("SELECT 1"));
    let u = r(update);
    assert_eq!((u.command.as_deref(), u.affected), (Some("UPDATE 1"), Some(412)));
    let e = r(failed).error.expect("error");
    assert_eq!((e.code.as_deref(), e.sqlstate.as_deref()), (Some("42P01"), Some("42P01")));
    assert!(e.text.contains("HINT: check the name"), "verbatim");
}

/// Clearing one connection takes its runs, queries, names and the Keep
/// results markers an older build wrote, and leaves the others'.
#[test]
fn clearing_one_connection() {
    let (_d, h) = open(HistoryLimits::default());
    let (c1, c2) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
    h.record_run(read(c1, "SELECT id, name FROM a", 1, answer(3, "x")));
    h.record_run(read(c2, "SELECT id, name FROM b", 2, answer(3, "x")));
    h.record_run(read(c1, "SELECT id, name FROM c", 3, answer(4, "y")));
    h.flush();
    {
        let w = rusqlite::Connection::open(h.path()).unwrap();
        for c in [c1, c1, c2] {
            w.execute("INSERT INTO keep_results_log (connection, at, keep) VALUES (?1, 0, 0)", [c.as_bytes().as_slice()]).unwrap();
        }
    }
    h.clear_connection(c1).unwrap();
    assert!(h.query(key(c1, "SELECT id, name FROM a")).unwrap().is_none());
    assert_eq!(table_rows(&h, "keep_results_log"), 1, "c2's marker stays");
    assert_eq!(h.len(), 1);

    // Ids keep counting after a clear.
    let next = h.record_run(read(c1, "SELECT id, name FROM a", 4, answer(3, "x")));
    h.clear_all().unwrap();
    assert!(h.is_empty());
    assert_eq!(table_rows(&h, "keep_results_log"), 0);
    assert!(h.record_run(read(c1, "SELECT 1", 5, count_of("1"))).0 > next.0);
}

#[test]
fn two_histories_on_one_file_keep_every_run() {
    // Two processes on one config directory (the app and an automation
    // instance): run ids come from the file, so neither loses a run.
    let dir = Dir(temp_dir());
    let a = History::open(&dir.0, HistoryLimits::default()).unwrap();
    let b = History::open(&dir.0, HistoryLimits::default()).unwrap();
    let c = uuid::Uuid::new_v4();
    let mut ids = Vec::new();
    for i in 0..20i64 {
        let h = if i % 2 == 0 { &a } else { &b };
        ids.push(h.record_run(read(c, &format!("SELECT {i}"), i, count_of(&i.to_string()))));
    }
    // A delayed run (numbered now, written later) from each.
    let late_a = a.reserve_run_id();
    let late_b = b.reserve_run_id();
    a.record_run_as(late_b, read(c, "SELECT 'late b'", 30, count_of("b")));
    b.record_run_as(late_a, read(c, "SELECT 'late a'", 31, count_of("a")));
    ids.extend([late_a, late_b]);
    a.flush();
    b.flush();
    let mut unique: Vec<i64> = ids.iter().map(|i| i.0).collect();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), ids.len(), "every id handed out once: {ids:?}");
    for id in &ids {
        assert!(a.run(*id).unwrap().is_some(), "run {id:?} was written");
        assert!(b.run(*id).unwrap().is_some(), "and both read it");
    }
    // A third opened later numbers after all of them.
    drop(a);
    let c3 = History::open(&dir.0, HistoryLimits::default()).unwrap();
    assert!(c3.record_run(read(c, "SELECT 'after'", 40, count_of("x"))).0 > *unique.last().unwrap());
}

#[test]
fn a_schema_1_file_gets_the_new_columns() {
    let dir = Dir(temp_dir());
    fs::create_dir_all(&dir.0).unwrap();
    {
        let conn = rusqlite::Connection::open(dir.0.join(HISTORY_DB)).unwrap();
        conn.execute_batch(
            "CREATE TABLE runs (id INTEGER PRIMARY KEY, query_id INTEGER NOT NULL, at INTEGER NOT NULL, \
             source_kind INTEGER NOT NULL, source_detail TEXT, class INTEGER, elapsed_us INTEGER NOT NULL, rows INTEGER, \
             ok INTEGER NOT NULL, summary TEXT NOT NULL, result_state INTEGER NOT NULL, result_id INTEGER); \
             INSERT INTO runs VALUES (7, 1, 0, 0, NULL, NULL, 0, NULL, 1, 'old', 0, NULL);",
        )
        .unwrap();
    }
    let h = History::open(&dir.0, HistoryLimits::default()).unwrap();
    let c = uuid::Uuid::new_v4();
    let id = h.record_run(read(c, "SELECT 1", 1, count_of("1")));
    assert_eq!(id.0, 8, "numbered after the runs already there");
    h.flush();
    assert_eq!(h.run(id).unwrap().expect("run").command.as_deref(), Some("SELECT 1"));
}

// ---------------------------------------------------------------------------
// Imported statements (phase 11d)
// ---------------------------------------------------------------------------

fn imported(conn: uuid::Uuid, sql: &str, line: u32) -> ImportedStatement {
    ImportedStatement {
        connection: conn,
        engine: Some(Engine::Postgres),
        sql: sql.into(),
        path: Some(PathBuf::from("/dbeaver/Scripts/report.sql")),
        line: Some(line),
        at: base() - chrono::Duration::days(3),
    }
}

#[test]
fn imported_statements_are_queries_without_runs() {
    let (_d, h) = open(HistoryLimits::default());
    let c = uuid::Uuid::new_v4();
    let n = h
        .import_statements(
            "DBeaver",
            vec![imported(c, "select * from orders", 1), imported(c, "SELECT *\n  FROM orders;", 4), imported(c, "select * from customers", 9)],
        )
        .unwrap();
    assert_eq!(n, 2, "the same text twice is one query");
    let q = h.query(key(c, "select * from orders")).unwrap().expect("imported query");
    assert_eq!((q.run_count, q.source_kind), (0, SourceKind::Imported));
    let from = q.imported.clone().unwrap();
    assert_eq!((from.from.as_str(), from.line, from.label()), ("DBeaver", Some(1), "Not run yet".to_string()));
    assert_eq!(from.source().label(), "report.sql");
    assert_eq!(h.len(), 0, "an import is not a run");
    // Imported again: nothing new.
    assert_eq!(h.import_statements("DBeaver", vec![imported(c, "select * from orders", 1)]).unwrap(), 0);

    // Run in Jnana: it is the same query, keeps its mark, and its times are the run's.
    h.record_run(read(c, "select * from orders", 10, answer(2, "a")));
    h.flush();
    let q = h.query(key(c, "select * from orders")).unwrap().unwrap();
    assert_eq!((q.run_count, q.source_kind), (1, SourceKind::QueryTab));
    assert!(q.imported.is_some(), "the mark stays after a run");
    assert_eq!(q.first_run, base() + chrono::Duration::seconds(10));

    // Undo: the never-run query goes, the run one stays without its mark.
    assert_eq!(h.remove_imported("DBeaver", c).unwrap(), 1);
    assert!(h.query(key(c, "select * from customers")).unwrap().is_none());
    let q = h.query(key(c, "select * from orders")).unwrap().unwrap();
    assert!(q.imported.is_none());
    assert!(h.search_queries("customers", Some(c), 10).unwrap().is_empty(), "gone from search too");
}

#[test]
fn pruning_runs_keeps_imported_queries() {
    let (_d, h) = open(HistoryLimits { max_runs: 1, ..HistoryLimits::default() });
    let c = uuid::Uuid::new_v4();
    h.import_statements("DBeaver", vec![imported(c, "select * from orders", 1)]).unwrap();
    h.record_run(read(c, "select * from orders", 1, answer(1, "a")));
    h.record_run(read(c, "select 2", 2, count_of("2")));
    h.flush();
    let q = h.query(key(c, "select * from orders")).unwrap().expect("kept for its import");
    assert_eq!(q.run_count, 0);
}

#[test]
fn often_used_tables_count_runs_and_imports() {
    let (_d, h) = open(HistoryLimits::default());
    let c = uuid::Uuid::new_v4();
    let now = Local::now();
    let run = |sql: &str, days_ago: i64| {
        let mut r = read(c, sql, 0, answer(1, "x"));
        r.at = now - chrono::Duration::days(days_ago);
        h.record_run(r);
    };
    run("select * from orders o join customers c on c.id = o.customer_id", 1);
    run("select * from orders o join customers c on c.id = o.customer_id", 2);
    run("select count(*) from orders", 3);
    run("select * from ancient", 200);
    h.import_statements("DBeaver", vec![imported(c, "select * from products", 1), imported(c, "update orders set x = 1", 2)]).unwrap();
    h.flush();
    let t = h.often_used_tables(c, 90, 3).unwrap();
    assert_eq!(t.iter().map(|u| (u.table.as_str(), u.uses)).collect::<Vec<_>>(), [("orders", 4), ("customers", 2), ("products", 1)]);
    assert!(h.often_used_tables(uuid::Uuid::new_v4(), 90, 5).unwrap().is_empty());
}

#[test]
fn frequently_opened_counts_opens_and_runs_in_the_window() {
    let (_d, h) = open(HistoryLimits::default());
    let c = uuid::Uuid::new_v4();
    let now = Local::now();
    let run = |sql: &str, days_ago: i64| {
        let mut r = read(c, sql, 0, answer(1, "x"));
        r.at = now - chrono::Duration::days(days_ago);
        h.record_run(r);
    };
    run("select * from orders", 1);
    run("select * from orders", 2);
    run("select * from ancient", 200);
    h.import_statements("DBeaver", vec![imported(c, "select * from products", 1)]).unwrap();
    for _ in 0..3 {
        h.record_table_open(c, "public", "orders");
    }
    h.record_table_open(c, "public", "customers");
    h.record_table_open(uuid::Uuid::new_v4(), "public", "elsewhere");
    h.flush();
    let uses_of = |name: &str| {
        h.frequently_opened(c, 30, 10).unwrap().iter().filter(|u| u.table.eq_ignore_ascii_case(name)).map(|u| u.uses).sum::<u64>()
    };
    assert_eq!(uses_of("orders"), 5, "three opens and two runs");
    assert_eq!(uses_of("customers"), 1, "an open alone counts");
    assert_eq!(uses_of("ancient"), 0, "a run outside the window does not");
    assert_eq!(uses_of("products"), 0, "an imported statement is not a run");
    assert_eq!(uses_of("elsewhere"), 0, "another connection's opens are not counted");
    assert_eq!(h.frequently_opened(c, 30, 1).unwrap().len(), 1, "limited");
    assert!(h.frequently_opened(uuid::Uuid::new_v4(), 30, 5).unwrap().is_empty(), "nothing opened, nothing listed");
    h.clear_connection(c).unwrap();
    assert!(h.frequently_opened(c, 30, 5).unwrap().is_empty(), "clearing the connection's history clears its opens");
}

#[test]
fn imported_source_round_trips() {
    let s = RunSource::Imported { from: "DBeaver".into(), path: Some(PathBuf::from("/a/b.sql")), line: Some(12) };
    assert_eq!(RunSource::from_stored(6, s.detail()), s);
    assert_eq!((s.kind(), s.kind().label(), s.label()), (SourceKind::Imported, "Not run yet", "b.sql".to_string()));
    let bare = RunSource::Imported { from: "DBeaver".into(), path: None, line: None };
    assert_eq!(RunSource::from_stored(6, bare.detail()), bare);
    assert_eq!(bare.label(), "Not run yet", "no source label outside the import");
}

#[test]
fn a_schema_2_file_gets_the_import_columns() {
    let dir = Dir(temp_dir());
    let c = uuid::Uuid::new_v4();
    {
        let h = History::open(&dir.0, HistoryLimits::default()).unwrap();
        h.record_run(read(c, "select * from orders", 1, answer(1, "a")));
        h.flush();
    }
    // Back to schema 2: no import columns, the old trigger.
    {
        let conn = rusqlite::Connection::open(dir.0.join(HISTORY_DB)).unwrap();
        conn.execute_batch(
            "DROP TRIGGER runs_delete;
             ALTER TABLE queries DROP COLUMN imported_from; ALTER TABLE queries DROP COLUMN imported_path;
             ALTER TABLE queries DROP COLUMN imported_line; ALTER TABLE queries DROP COLUMN imported_at;
             CREATE TRIGGER runs_delete AFTER DELETE ON runs BEGIN
                 UPDATE queries SET run_count = run_count - 1 WHERE id = old.query_id;
                 DELETE FROM queries WHERE id = old.query_id AND run_count <= 0;
             END;
             UPDATE meta SET value = '2' WHERE key = 'schema';",
        )
        .unwrap();
    }
    let h = History::open(&dir.0, HistoryLimits { max_runs: 1, ..HistoryLimits::default() }).unwrap();
    let q = h.query(key(c, "select * from orders")).unwrap().expect("old query loads");
    assert_eq!((q.run_count, q.imported.as_ref(), q.source_kind), (1, None, SourceKind::QueryTab));
    h.import_statements("DBeaver", vec![imported(c, "select * from orders", 1)]).unwrap();
    h.record_run(read(c, "select 2", 2, count_of("2")));
    h.flush();
    assert!(h.query(key(c, "select * from orders")).unwrap().is_some(), "the new trigger keeps imported queries");
}

// ---------------------------------------------------------------------------
// Query names (phase 12, schema 4)
// ---------------------------------------------------------------------------

fn named(mut run: NewRun, name: &str, by: NamedBy, was: Option<&str>) -> NewRun {
    run.name = Some(name.into());
    run.named_by = Some(by);
    run.name_was = was.map(str::to_string);
    run
}

#[test]
fn runs_keep_their_names_and_record_who_wrote_them() {
    let (_d, h) = open(HistoryLimits::default());
    let c = uuid::Uuid::new_v4();
    let sql = "select * from payments where status = 'failed'";
    let id = h.record_run(named(read(c, sql, 1, answer(1, "a")), "Failed payments", NamedBy::Jnana, None));
    let plain = h.record_run(read(c, "select 1", 2, count_of("1")));
    h.flush();
    let run = h.run(id).unwrap().unwrap();
    assert_eq!((run.name.as_deref(), run.named_by.clone(), run.name_was.clone()), (Some("Failed payments"), Some(NamedBy::Jnana), None));
    let p = h.run(plain).unwrap().unwrap();
    assert_eq!((p.name, p.named_by), (None, None));
    // The run's name is the query's, and who wrote it is on record.
    let q = h.query(key(c, sql)).unwrap().unwrap();
    assert_eq!((q.name.as_deref(), q.named_by), (Some("Failed payments"), Some(NamedBy::Jnana)));
    let rec = h.name_record(c, "Failed payments").unwrap().expect("recorded with the run");
    assert_eq!((rec.by, rec.sql.as_str()), (NamedBy::Jnana, normalize(sql, Engine::Postgres).as_str()));
    assert_eq!(h.name_record(uuid::Uuid::new_v4(), "Failed payments").unwrap(), None, "per connection");
}

#[test]
fn name_records_by_name_and_who() {
    let (_d, h) = open(HistoryLimits::default());
    let c = uuid::Uuid::new_v4();
    h.record_name(c, Some(Engine::Postgres), "SELECT *  FROM orders", "Orders", NamedBy::Jnana);
    h.record_name(c, None, "select * from refunds", "Chargebacks", NamedBy::Agent("Claude Code".into()));
    h.record_name(c, Some(Engine::Postgres), "select 1", "  ", NamedBy::User);
    h.flush();
    let r = h.name_record(c, "Orders").unwrap().unwrap();
    assert_eq!((r.by, r.sql.as_str()), (NamedBy::Jnana, "select * from orders"));
    assert_eq!(h.name_record(c, "Chargebacks").unwrap().unwrap().by, NamedBy::Agent("Claude Code".into()));
    // The same name again: its record is replaced (the user took it over).
    h.record_name(c, Some(Engine::Postgres), "select * from orders where id = 5", "Orders", NamedBy::User);
    h.flush();
    let r = h.name_record(c, "Orders").unwrap().unwrap();
    assert_eq!((r.by, r.sql.as_str()), (NamedBy::User, "select * from orders where id = 5"));
    // A record names a query that has runs: the newer one wins.
    h.record_run(read(c, "select * from orders where id = 5", 1, answer(1, "a")));
    h.flush();
    let q = h.query(key(c, "select * from orders where id = 5")).unwrap().unwrap();
    assert_eq!((q.name.as_deref(), q.named_by), (Some("Orders"), Some(NamedBy::User)));
    assert_eq!(NamedBy::from_text(NamedBy::Agent("Cursor".into()).as_text()), NamedBy::Agent("Cursor".into()));
}

#[test]
fn search_and_filters_find_names_old_and_new() {
    let (_d, h) = open(HistoryLimits::default());
    let c = uuid::Uuid::new_v4();
    let sql = "select * from payments where status = 'refunded'";
    h.record_run(named(read(c, sql, 1, answer(1, "a")), "Refunded payments", NamedBy::Jnana, Some("Failed payments")));
    h.record_run(read(c, "select * from customers", 2, answer(1, "b")));
    h.flush();
    for text in ["refunded pay", "failed", "Failed payments", "payments"] {
        let found = h.search_queries(text, None, 10).unwrap();
        assert_eq!(found.len(), 1, "{text}");
        assert_eq!(found[0].name.as_deref(), Some("Refunded payments"));
    }
    assert_eq!(h.search_queries("customers", None, 10).unwrap().len(), 1, "text still matches");
    let k = key(c, sql);
    let by = |t: &str| h.count_runs(k, &RunFilter { text: Some(t.into()), ..RunFilter::default() }).unwrap();
    assert_eq!((by("failed"), by("REFUNDED"), by("status"), by("chargebacks")), (1, 1, 1, 0));
    let page = h.runs(k, &RunFilter { text: Some("failed".into()), ..RunFilter::default() }, None, 10).unwrap();
    assert_eq!(page.runs.len(), 1);
}

#[test]
fn a_schema_3_file_gets_the_name_columns() {
    let dir = Dir(temp_dir());
    let c = uuid::Uuid::new_v4();
    {
        let h = History::open(&dir.0, HistoryLimits::default()).unwrap();
        h.record_run(read(c, "select * from orders", 1, answer(1, "a")));
        h.flush();
    }
    // Back to schema 3: no name columns, no names table.
    {
        let conn = rusqlite::Connection::open(dir.0.join(HISTORY_DB)).unwrap();
        conn.execute_batch(
            "ALTER TABLE runs DROP COLUMN name; ALTER TABLE runs DROP COLUMN named_by; ALTER TABLE runs DROP COLUMN name_was; ALTER TABLE runs DROP COLUMN reason;
             DROP TABLE names; UPDATE meta SET value = '3' WHERE key = 'schema';",
        )
        .unwrap();
    }
    let h = History::open(&dir.0, HistoryLimits::default()).unwrap();
    let q = h.query(key(c, "select * from orders")).unwrap().expect("old query loads");
    assert_eq!((q.run_count, q.name), (1, None));
    let id = h.record_run(named(read(c, "select * from orders", 2, answer(1, "a")), "Orders", NamedBy::User, None));
    h.flush();
    assert_eq!(h.run(id).unwrap().unwrap().name.as_deref(), Some("Orders"));
    let conn = rusqlite::Connection::open(dir.0.join(HISTORY_DB)).unwrap();
    let v: String = conn.query_row("SELECT value FROM meta WHERE key = 'schema'", [], |r| r.get(0)).unwrap();
    assert_eq!(v, "7");
}

#[test]
fn a_schema_4_file_gets_the_agent_name_and_code_columns() {
    use crate::agents::code_runs::{CodeSha, CodeStepRef, RunId};
    let dir = Dir(temp_dir());
    let c = uuid::Uuid::new_v4();
    let old = {
        let h = History::open(&dir.0, HistoryLimits::default()).unwrap();
        let id = h.record_run(NewRun { reason: Some("Old".into()), ..read(c, "select * from orders", 1, answer(1, "a")) });
        h.flush();
        id
    };
    // Back to schema 4: none of phase 17's columns.
    {
        let conn = rusqlite::Connection::open(dir.0.join(HISTORY_DB)).unwrap();
        conn.execute_batch(
            "ALTER TABLE runs DROP COLUMN agent_name; ALTER TABLE runs DROP COLUMN code_run; ALTER TABLE runs DROP COLUMN code_step;
             ALTER TABLE runs DROP COLUMN code_sha; ALTER TABLE runs DROP COLUMN code_saved;
             UPDATE meta SET value = '4' WHERE key = 'schema';",
        )
        .unwrap();
    }
    let h = History::open(&dir.0, HistoryLimits::default()).unwrap();
    let got = h.run(old).unwrap().expect("old run loads");
    assert_eq!((got.reason.as_deref(), got.agent_name, got.code), (Some("Old"), None, None));

    let sha = CodeSha::of("return await jnana.query('select 1')");
    let step = CodeStepRef { run: RunId(7), step: 3, sha: sha.clone(), saved: Some("Table sizes".into()) };
    let id = h.record_run(NewRun {
        reason: Some("Sizes".into()),
        agent_name: Some(" RaviBot ".into()),
        code: Some(step.clone()),
        ..read(c, "select * from orders", 2, answer(1, "a"))
    });
    let plain = h.record_run(read(c, "select * from orders", 3, answer(1, "a")));
    h.flush();
    let got = h.run(id).unwrap().unwrap();
    assert_eq!(got.agent_name.as_deref(), Some("RaviBot"));
    assert_eq!(got.code, Some(step));
    let got = h.run(plain).unwrap().unwrap();
    assert_eq!((got.agent_name, got.code), (None, None));

    let refs = h.code_refs().unwrap();
    assert!(refs.runs.contains(&RunId(7)));
    assert!(refs.shas.contains(&sha));
    assert_eq!(refs.runs.len(), 1);
    assert!(h.oldest_run_at().unwrap().is_some());

    let conn = rusqlite::Connection::open(dir.0.join(HISTORY_DB)).unwrap();
    let v: String = conn.query_row("SELECT value FROM meta WHERE key = 'schema'", [], |r| r.get(0)).unwrap();
    assert_eq!(v, "7");
}

#[test]
fn an_agents_reason_stays_with_its_run() {
    let (_d, h) = open(HistoryLimits::default());
    let c = uuid::Uuid::new_v4();
    let mut run = named(read(c, "select * from refunds", 1, answer(1, "a")), "Refunds", NamedBy::Agent("Claude Code".into()), None);
    run.reason = Some("  Checking refunds before the report  ".into());
    let id = h.record_run(run);
    let blank = h.record_run(NewRun { reason: Some("   ".into()), ..read(c, "select 1", 2, count_of("1")) });
    h.flush();
    let got = h.run(id).unwrap().unwrap();
    assert_eq!(got.reason.as_deref(), Some("Checking refunds before the report"));
    assert_eq!(got.named_by, Some(NamedBy::Agent("Claude Code".into())));
    // A blank reason is no reason; the user's own runs have none.
    assert_eq!(h.run(blank).unwrap().unwrap().reason, None);
}

// ---------------------------------------------------------------------------
// Suggestions (phase 13)
// ---------------------------------------------------------------------------

#[test]
fn suggestions_come_from_this_connection_and_follow_new_runs() {
    let (_d, h) = open(HistoryLimits::default());
    let (c, other) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
    h.record_run(read(c, "select * from orders where status = 'paid' order by placed_at", 1, answer(1, "a")));
    h.record_run(read(other, "select * from orders where total > 100", 2, answer(1, "b")));
    h.flush();
    let inserts = |typed: &str| -> Vec<String> {
        h.continuations(c, typed, Engine::Postgres, 10).unwrap().into_iter().map(|c| c.insert).collect()
    };
    // Only this connection's history.
    assert_eq!(inserts("select * from orders "), vec!["where status = 'paid'"]);
    // A new run shows on the next call (the cache follows History's changes).
    h.record_run(read(c, "select * from orders where id = 5", 3, answer(1, "c")));
    h.flush();
    assert_eq!(inserts("select * from orders ").len(), 2);
    assert!(h.continuations(uuid::Uuid::new_v4(), "select", Engine::Postgres, 10).unwrap().is_empty());
    // Whole queries, this connection only, newest first when nothing is typed.
    let recent = h.recent_matching(c, "", 10).unwrap();
    assert_eq!(recent.iter().map(|r| r.sql.as_str()).collect::<Vec<_>>(), vec![
        "select * from orders where id = 5",
        "select * from orders where status = 'paid' order by placed_at",
    ]);
    assert_eq!(recent[0].run_count, 1);
    let found = h.recent_matching(c, "status", 10).unwrap();
    assert_eq!(found.len(), 1);
    assert!(h.recent_matching(other, "status", 10).unwrap().is_empty());
}

#[test]
fn often_used_columns_per_table() {
    let (_d, h) = open(HistoryLimits::default());
    let (c, other) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
    h.record_run(read(c, "select o.Status, o.total from orders o join customers c on c.id = o.customer_id where c.country = 'DE'", 1, answer(1, "a")));
    h.record_run(read(c, "select status from orders where placed_at > now() order by placed_at", 2, answer(1, "b")));
    h.record_run(read(c, "select status from orders where placed_at > now() order by placed_at", 3, answer(1, "b")));
    h.record_run(write(c, "update orders set status = 'closed' where id = 5", 4));
    h.record_run(read(other, "select secret from orders", 5, answer(1, "c")));
    h.flush();
    let days = 36_500;
    let cols = h.often_used_columns(c, "orders", days, 10).unwrap();
    assert_eq!(cols[0], ("status".to_string(), 4));
    assert_eq!(cols[1], ("placed_at".to_string(), 2));
    assert!(cols.contains(&("total".to_string(), 1)) && cols.contains(&("id".to_string(), 1)));
    assert!(!cols.iter().any(|(n, _)| n == "secret"), "this connection only");
    assert!(cols.contains(&("customer_id".to_string(), 1)), "a join's condition counts");
    // Qualified and in any case; the limit holds.
    assert_eq!(h.often_used_columns(c, "Shop.ORDERS", days, 1).unwrap(), vec![("status".to_string(), 4)]);
    assert_eq!(
        h.often_used_columns(c, "customers", days, 10).unwrap(),
        vec![("country".to_string(), 1), ("id".to_string(), 1)]
    );
    assert!(h.often_used_columns(c, "nothing", days, 10).unwrap().is_empty());
    // A new run counts on the next call.
    h.record_run(read(c, "select total from orders", 6, answer(1, "d")));
    h.flush();
    assert!(h.often_used_columns(c, "orders", days, 10).unwrap().contains(&("total".to_string(), 2)));
}

fn failed(conn: uuid::Uuid, sql: &str, at: i64) -> NewRun {
    NewRun {
        ok: false,
        rows: None,
        summary: "ERROR 42P01: relation does not exist".into(),
        error: Some("ERROR 42P01: relation does not exist".into()),
        ..read(conn, sql, at, 0)
    }
}

#[test]
fn frequent_columns_are_runs_of_one_table_in_the_window() {
    let (_d, h) = open(HistoryLimits::default());
    let (c, other) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
    let columns: Vec<String> = ["id", "status", "total", "note", "Kind", "kind"].iter().map(|c| c.to_string()).collect();
    // Named twice in one statement: once per run.
    h.record_run(read(c, "select status from orders where status = 'a' and total > 1", 1, answer(1, "a")));
    h.record_run(read(c, "select status from orders where status = 'a' and total > 1", 2, answer(1, "a")));
    // Another schema's table of the same name, and one quoted with another case.
    h.record_run(read(c, "select note from archive.orders", 3, answer(1, "b")));
    h.record_run(read(c, "select note from \"Orders\"", 4, answer(1, "c")));
    // Failed runs count, as for Frequently opened; imports are no runs.
    h.record_run(failed(c, "select shop.orders.id from shop.orders where gone_column = 1", 5));
    h.record_run(read(c, "select \"Kind\" from shop.orders", 6, answer(1, "d")));
    h.record_run(write(c, "insert into shop.orders (note, total) values ('x', 1)", 7));
    h.record_run(read(c, "select * from orders", 8, answer(1, "e")));
    h.record_run(read(other, "select note from orders", 9, answer(1, "f")));
    h.import_statements("DBeaver", vec![imported(c, "select note from orders where id = 1", 1)]).unwrap();
    h.flush();
    let of = |unqualified| ColumnsOf { schema: "shop", table: "orders", columns: &columns, unqualified };
    let named = |uses: Vec<(String, u32)>| uses.into_iter().map(|(c, n)| format!("{c} {n}")).collect::<Vec<_>>();
    let days = 36_500;
    assert_eq!(
        named(h.frequent_columns(c, &of(true), days, 10).unwrap()),
        ["total 3", "status 2", "id 1", "Kind 1", "note 1"]
    );
    // Only statements naming the schema when the bare name may mean another.
    assert_eq!(named(h.frequent_columns(c, &of(false), days, 2).unwrap()), ["id 1", "Kind 1"]);
    assert!(h.frequent_columns(c, &of(true), 0, 10).unwrap().is_empty(), "outside the window");
}

#[test]
fn filters_sorts_and_edits_in_a_table_tab_count_with_the_runs() {
    let (_d, h) = open(HistoryLimits::default());
    let (c, other) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
    let columns: Vec<String> = ["id", "status", "total"].iter().map(|c| c.to_string()).collect();
    let names = |list: &[&str]| list.iter().map(|c| c.to_string()).collect::<Vec<_>>();
    // A filter, a sort, a commit (each column once), and a run.
    h.record_column_use(c, "shop", "orders", &names(&["status"]));
    h.record_column_use(c, "shop", "orders", &names(&["total"]));
    h.record_column_use(c, "shop", "orders", &names(&["status", "status", "gone_column"]));
    h.record_run(read(c, "select status from shop.orders", 1, answer(1, "a")));
    // Another schema's table, another connection, nothing named.
    h.record_column_use(c, "archive", "orders", &names(&["id"]));
    h.record_column_use(other, "shop", "orders", &names(&["id"]));
    h.record_column_use(c, "shop", "orders", &[]);
    h.flush();
    let of = ColumnsOf { schema: "shop", table: "orders", columns: &columns, unqualified: true };
    let uses = |h: &History| h.frequent_columns(c, &of, 36_500, 5).unwrap();
    assert_eq!(uses(&h), [("status".to_string(), 3), ("total".to_string(), 1)]);

    // Clear history clears them: one connection's, then all.
    h.clear_connection(c).unwrap();
    assert!(uses(&h).is_empty());
    assert_eq!(h.frequent_columns(other, &of, 36_500, 5).unwrap(), [("id".to_string(), 1)]);
    h.clear_all().unwrap();
    assert!(h.frequent_columns(other, &of, 36_500, 5).unwrap().is_empty());
}

#[test]
fn failed_runs_are_never_suggested() {
    let (_d, h) = open(HistoryLimits::default());
    let c = uuid::Uuid::new_v4();
    // Only failed: never offered.
    h.record_run(failed(c, "select * from missing_table where status = 'paid'", 1));
    h.record_run(failed(c, "select * from missing_table where status = 'paid'", 2));
    // Failed, then fixed: offered, with only its successful run counted.
    h.record_run(failed(c, "select * from orders where total > 5", 3));
    h.record_run(read(c, "select * from orders where total > 5", 4, answer(1, "a")));
    // Succeeded, then failed later: still offered, dated by its successful run.
    h.record_run(read(c, "select * from orders where id = 5", 5, answer(1, "b")));
    h.record_run(failed(c, "select * from orders where id = 5", 6));
    h.import_statements("DBeaver", vec![imported(c, "select * from orders where country = 'DE'", 1)]).unwrap();
    h.flush();
    let pg = Engine::Postgres;
    let conts = h.continuations(c, "select * from ", pg, 10).unwrap();
    assert!(conts.iter().all(|c| c.insert != "missing_table"), "a failed-only query is not offered");
    let o = conts.iter().find(|c| c.insert == "orders").expect("succeeded queries are");
    // Two queries with a successful run and one imported, never run.
    assert_eq!(o.run_count, 2);
    assert!((o.share - 1.0).abs() < 1e-6, "failed runs are not in the share");
    let wheres: Vec<String> = h.continuations(c, "select * from orders ", pg, 10).unwrap().into_iter().map(|c| c.insert).collect();
    assert_eq!(wheres.len(), 3);
    assert!(wheres.contains(&"where country = 'DE'".to_string()), "imported, never run, stays");
    let id = h.continuations(c, "select * from orders where i", pg, 10).unwrap();
    assert_eq!(id[0].insert, "d = 5");
    assert_eq!((id[0].run_count, id[0].last_run), (1, (base() + chrono::Duration::seconds(5)).with_timezone(&chrono::Utc)));
    // Whole recent queries the same.
    let recent: Vec<String> = h.recent_matching(c, "", 10).unwrap().into_iter().map(|r| r.sql).collect();
    assert_eq!(recent.len(), 3);
    assert!(!recent.iter().any(|s| s.contains("missing_table")));
    assert!(h.recent_matching(c, "missing_table", 10).unwrap().is_empty());
    // Columns: the failed-only query's don't count, nor failed runs of others.
    let days = 36_500;
    let cols = h.often_used_columns(c, "orders", days, 10).unwrap();
    assert!(cols.contains(&("total".to_string(), 1)) && cols.contains(&("id".to_string(), 1)), "{cols:?}");
    assert!(cols.contains(&("country".to_string(), 1)), "imported counts once");
    assert!(h.often_used_columns(c, "missing_table", days, 10).unwrap().is_empty());
}

#[test]
fn an_import_whose_failed_run_was_pruned_stays_out() {
    let (_d, h) = open(HistoryLimits { max_runs: 1, ..Default::default() });
    let c = uuid::Uuid::new_v4();
    h.import_statements("DBeaver", vec![imported(c, "select * from missing_table where a = 1", 1), imported(c, "select * from kept where b = 2", 2)])
        .unwrap();
    h.record_run(failed(c, "select * from missing_table where a = 1", 1));
    h.flush();
    // A later run prunes the failed one (one run kept).
    h.record_run(read(c, "select 1", 2, count_of("1")));
    h.flush();
    let q = h.query(key(c, "select * from missing_table where a = 1")).unwrap().expect("an import stays in History");
    assert_eq!(q.run_count, 0, "its failed run was pruned");
    let tables: Vec<String> =
        h.continuations(c, "select * from ", Engine::Postgres, 10).unwrap().into_iter().map(|c| c.insert).collect();
    assert!(tables.contains(&"kept".to_string()), "an untouched import stays: {tables:?}");
    assert!(!tables.contains(&"missing_table".to_string()), "a pruned failed import stays out: {tables:?}");
    assert!(h.recent_matching(c, "missing_table", 10).unwrap().is_empty());
    assert!(h.often_used_columns(c, "missing_table", 36_500, 10).unwrap().is_empty());
    assert_eq!(h.often_used_columns(c, "kept", 36_500, 10).unwrap(), vec![("b".to_string(), 1)]);
}

#[test]
fn another_handles_writes_refresh_the_suggestions() {
    let dir = Dir(temp_dir());
    let one = History::open(&dir.0, HistoryLimits::default()).unwrap();
    let two = History::open(&dir.0, HistoryLimits::default()).unwrap();
    let c = uuid::Uuid::new_v4();
    one.record_run(read(c, "select * from orders where id = 5", 1, answer(1, "a")));
    one.flush();
    // Warm the first handle's caches.
    assert_eq!(one.continuations(c, "select * from orders ", Engine::Postgres, 10).unwrap().len(), 1);
    assert_eq!(one.often_used_columns(c, "orders", 36_500, 10).unwrap().len(), 1);
    // The second handle clears this connection; the first sees it.
    two.clear_connection(c).unwrap();
    assert!(one.continuations(c, "select * from orders ", Engine::Postgres, 10).unwrap().is_empty());
    assert!(one.recent_matching(c, "", 10).unwrap().is_empty());
    assert!(one.often_used_columns(c, "orders", 36_500, 10).unwrap().is_empty());
    // And its new runs.
    two.record_run(read(c, "select * from orders where total > 5", 2, answer(1, "b")));
    two.flush();
    assert_eq!(one.continuations(c, "select * from orders ", Engine::Postgres, 10).unwrap()[0].insert, "where total > 5");
}

/// Phase 15a: a merge moves one connection's history to the other. Queries
/// are rehashed; one both ran merges (runs joined, counts added); names
/// follow; Undo splits them back and nothing is lost.
#[test]
fn move_connection_rehashes_merges_and_undoes() {
    let (_d, h) = open(HistoryLimits::default());
    let (from, to, other) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
    // Both ran "orders"; only `from` ran "refunds" (a write) and named it.
    h.record_run(read(to, "SELECT * FROM orders", 0, answer(2, "a")));
    h.record_run(read(from, "select * from ORDERS;", 10, answer(3, "b")));
    h.record_run(read(from, "SELECT * FROM orders", 20, answer(3, "b")));
    h.record_run(write(from, "UPDATE refunds SET done = true WHERE id = 1", 30));
    h.record_run(read(other, "SELECT * FROM orders", 40, answer(1, "c")));
    h.record_name(from, Some(Engine::Postgres), "UPDATE refunds SET done = true WHERE id = 1", "Close refund", NamedBy::User);
    h.record_name(from, Some(Engine::Postgres), "SELECT * FROM orders", "Orders", NamedBy::User);
    h.record_name(to, Some(Engine::Postgres), "SELECT * FROM orders", "Orders", NamedBy::Jnana);
    h.flush();
    let runs_of = |k: QueryKey| h.runs(k, &RunFilter::default(), None, 100).unwrap().runs;
    let total_runs = |c| h.recent_queries(Some(c), 100).unwrap().iter().map(|q| q.run_count).sum::<u64>();
    assert_eq!((total_runs(from), total_runs(to)), (3, 1));

    let moved = h.move_connection(from, to, Engine::Postgres).unwrap();
    assert_eq!((moved.from(), moved.to(), moved.queries(), moved.merged()), (from, to, 2, 1));
    let queries = h.recent_queries(Some(to), 100).unwrap();
    assert_eq!(queries.len(), 2, "orders once, refunds");
    let orders = queries.iter().find(|q| q.key == key(to, "SELECT * FROM orders")).expect("rehashed onto the kept id");
    assert_eq!(orders.run_count, 3, "counts added");
    assert_eq!(runs_of(orders.key).len(), 3, "the runs joined");
    assert_eq!(orders.first_run, base(), "the earliest run of the two");
    assert!(runs_of(key(to, "UPDATE refunds SET done = true WHERE id = 1")).len() == 1);
    assert!(h.recent_queries(Some(from), 100).unwrap().is_empty());
    assert_eq!(h.name_record(to, "Close refund").unwrap().map(|r| r.by), Some(NamedBy::User), "a name moves");
    assert_eq!(h.name_record(to, "Orders").unwrap().map(|r| r.by), Some(NamedBy::Jnana), "the kept name wins");
    assert!(h.name_record(from, "Orders").unwrap().is_none());
    assert_eq!(total_runs(other), 1, "other connections untouched");

    // Undo: both histories as they were.
    h.undo_move(&moved).unwrap();
    assert_eq!((total_runs(from), total_runs(to)), (3, 1));
    assert_eq!(runs_of(key(from, "SELECT * FROM orders")).len(), 2);
    assert_eq!(runs_of(key(to, "SELECT * FROM orders")).len(), 1);
    assert_eq!(runs_of(key(from, "UPDATE refunds SET done = true WHERE id = 1")).len(), 1);
    assert_eq!(h.name_record(from, "Orders").unwrap().map(|r| r.by), Some(NamedBy::User));
    assert_eq!(h.name_record(from, "Close refund").unwrap().map(|r| r.by), Some(NamedBy::User));
    assert!(h.name_record(to, "Close refund").unwrap().is_none());
    // Moving nowhere does nothing.
    assert!(h.move_connection(to, to, Engine::Postgres).unwrap().is_empty());
}

#[test]
fn a_statement_still_at_its_server_at_quit_is_recorded_as_sent() {
    let (_d, h) = open(HistoryLimits::default());
    let h = Arc::new(h);
    let c = uuid::Uuid::new_v4();
    let sql = "UPDATE orders SET status = 'paid'";
    let running = h.sent(write(c, sql, 0));
    h.record_unfinished();
    let runs = |h: &History| h.runs(key(c, sql), &RunFilter::default(), None, 10).unwrap().runs;
    let recorded = runs(&h);
    assert_eq!(recorded.len(), 1);
    assert!(!recorded[0].ok);
    assert!(recorded[0].summary.starts_with("Outcome unknown: it was sent"), "{}", recorded[0].summary);
    // Answering after that adds nothing.
    running.finish(write(c, sql, 1));
    h.flush();
    assert_eq!(runs(&h).len(), 1);
}

// The Agent panel's rows.

fn row(connection: uuid::Uuid, uid: u64) -> ActivityRecord {
    ActivityRecord { connection, uid, at: uid as i64, data: format!("row {uid}"), statements: Vec::new(), engine: None }
}

/// A build that doesn't know the table clears History and leaves its rows.
#[test]
fn activity_of_a_history_cleared_by_an_older_build_goes_at_open() {
    let (dir, h) = open(HistoryLimits::default());
    let (cleared, kept) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
    let sql = "SELECT 1";
    for c in [cleared, kept] {
        h.record(HistoryEntry { at: Local::now(), connection: c, sql: sql.into(), elapsed: Duration::from_millis(1), summary: "1 row".into(), ok: true, file: None }).unwrap();
        h.record_activity(vec![ActivityRecord { at: micros(Local::now()), statements: vec![sql.into()], ..row(c, 1) }, row(c, 2)]);
    }
    h.flush();
    drop(h);
    let conn = rusqlite::Connection::open(dir.0.join(HISTORY_DB)).unwrap();
    conn.execute("DELETE FROM runs WHERE query_id IN (SELECT id FROM queries WHERE connection = ?1)", [cleared.as_bytes().as_slice()]).unwrap();
    drop(conn);
    let h = History::open(&dir.0, HistoryLimits::default()).unwrap();
    h.flush();
    assert!(h.activity(cleared).unwrap().is_empty());
    assert_eq!(h.activity(kept).unwrap().len(), 2);
}

#[test]
fn activity_is_capped_moved_and_forgotten_with_its_connection() {
    let (_dir, h) = open(HistoryLimits::default());
    let (a, b) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
    h.record_activity((1..=ACTIVITY_CAP as u64 + 5).map(|uid| row(a, uid)).collect());
    h.record_activity(vec![row(b, 1_000_000)]);
    h.flush();
    let uids = |c| h.activity(c).unwrap().iter().map(|r| r.uid).collect::<Vec<_>>();
    assert_eq!(uids(a).len(), ACTIVITY_CAP);
    assert_eq!(uids(a).first(), Some(&6), "the oldest go");

    // A row written again is the same row.
    h.record_activity(vec![ActivityRecord { data: "changed".into(), ..row(b, 1_000_000) }]);
    h.flush();
    assert_eq!(h.activity(b).unwrap().iter().map(|r| r.data.as_str()).collect::<Vec<_>>(), ["changed"]);

    let moved = h.move_connection(b, a, Engine::Postgres).unwrap();
    assert!(uids(b).is_empty());
    assert!(uids(a).contains(&1_000_000));
    h.undo_move(&moved).unwrap();
    assert_eq!(uids(b), [1_000_000]);

    h.forget_activity(a);
    h.flush();
    assert!(uids(a).is_empty());
    h.clear_all().unwrap();
    assert!(uids(b).is_empty());
}
