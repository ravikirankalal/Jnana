//! Test fixtures: results and runs without a store.

use std::time::Duration;

use chrono::{DateTime, Local, TimeZone as _};
use jnana_db::history::{HistoryRunId, QueryKey, ResultId, ResultState, RunRecord, RunSource};
use jnana_db::{Column, ResultSet};

/// A result of `cols` (name, type) and `rows`.
pub fn result(cols: &[(&str, &str)], rows: &[&[&str]]) -> ResultSet {
    ResultSet {
        columns: cols.iter().map(|(n, t)| Column::new(*n, *t)).collect(),
        cells: rows.iter().flat_map(|r| r.iter().map(|v| Some(Box::<str>::from(*v)))).collect(),
        truncated: false,
    }
}

/// The fixed "now" of the tests: 4 Dec 2026, 15:00.
pub fn now() -> DateTime<Local> {
    Local.with_ymd_and_hms(2026, 12, 4, 15, 0, 0).unwrap()
}

/// Run `id`, `minutes` before [`now`], from a file.
pub fn run(id: i64, minutes: i64, ok: bool, rows: Option<u64>) -> RunRecord {
    RunRecord {
        id: HistoryRunId(id),
        query: QueryKey([0; 16]),
        connection: uuid::Uuid::nil(),
        at: now() - chrono::Duration::minutes(minutes),
        source: RunSource::File("/scripts/orders_report.sql".into()),
        class: None,
        elapsed: Duration::from_millis(18),
        rows,
        ok,
        summary: (if ok { "ok" } else { "error" }).to_string(),
        result: ResultState::NotRead,
        ..Default::default()
    }
}

/// [`run`] that kept result `result`.
pub fn kept(id: i64, minutes: i64, result: i64) -> RunRecord {
    RunRecord { result: ResultState::Kept(ResultId(result)), ..run(id, minutes, true, Some(5)) }
}
