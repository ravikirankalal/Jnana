//! Showing TIMESTAMP WITH LOCAL TIME ZONE values in the session's time zone.
//!
//! Rows carry them in the database's zone. The session's zone is asked once
//! for each result that has such a value, so a change made in the tab is
//! followed. Two fixed offsets are plain arithmetic; a named zone (summer
//! time) is converted by the server, never guessed here.
//!
//! Not here: decoding and formatting the values (the driver), and writing
//! them back (`dialect`).

use std::collections::{BTreeSet, HashMap};

use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime, Timelike};
use oracle_rs::types::OracleTimestamp;
use oracle_rs::{Connection, Value};

/// Offsets change on quarter hours of the database's clock, so one answer
/// serves every value within one.
const QUARTER: i64 = 15;

/// Moments asked about in one query: under the driver's first fetch of 100,
/// so its cursor is finished with at once.
const ASKED_AT_ONCE: usize = 90;

/// The session's zone against the database's, for one result's values.
#[derive(Default)]
pub(super) struct LocalTimes {
    zone: Option<Zone>,
    /// For a named zone: what each quarter hour converts to.
    shifts: HashMap<i64, Shift>,
}

enum Zone {
    /// Both are offsets: the minutes to add.
    Fixed(i64),
    /// Either is a region's name: ask the server.
    Named,
    Unread,
}

#[derive(Clone)]
struct Shift {
    minutes: i64,
    /// The offset, where the session's wall time alone would be read back as
    /// another moment (the hour repeated when summer time ends).
    offset: Option<String>,
}

impl LocalTimes {
    /// Learns what `values` (as the rows carry them) convert to.
    pub(super) async fn read(&mut self, session: &Connection, values: &[&OracleTimestamp]) {
        if values.is_empty() {
            return;
        }
        if self.zone.is_none() {
            self.zone = Some(session_zone(session).await);
        }
        if !matches!(self.zone, Some(Zone::Named)) {
            return;
        }
        let wanted: BTreeSet<i64> =
            values.iter().filter_map(|ts| quarter(ts)).filter(|q| !self.shifts.contains_key(q)).collect();
        let wanted: Vec<i64> = wanted.into_iter().collect();
        for chunk in wanted.chunks(ASKED_AT_ONCE) {
            match shifts(session, chunk).await {
                Some(found) => self.shifts.extend(found),
                None => return,
            }
        }
    }

    /// A value as the session's wall clock shows it, with the offset to print
    /// after it where one is needed. `None` when the zone couldn't be read.
    pub(super) fn local(&self, ts: &OracleTimestamp) -> Option<(OracleTimestamp, Option<&str>)> {
        let (minutes, offset) = match self.zone.as_ref()? {
            Zone::Fixed(minutes) => (*minutes, None),
            Zone::Named => {
                let shift = self.shifts.get(&quarter(ts)?)?;
                (shift.minutes, shift.offset.as_deref())
            }
            Zone::Unread => return None,
        };
        let moved = wall(ts)?.checked_add_signed(chrono::Duration::minutes(minutes))?;
        let local = OracleTimestamp {
            year: moved.year(),
            month: moved.month() as u8,
            day: moved.day() as u8,
            hour: moved.hour() as u8,
            minute: moved.minute() as u8,
            second: ts.second,
            microsecond: ts.microsecond,
            nanos_past_micro: ts.nanos_past_micro,
            tz_hour_offset: 0,
            tz_minute_offset: 0,
        };
        Some((local, offset))
    }
}

/// A value's date and time to the minute.
fn wall(ts: &OracleTimestamp) -> Option<NaiveDateTime> {
    NaiveDate::from_ymd_opt(ts.year, ts.month.into(), ts.day.into())?.and_hms_opt(ts.hour.into(), ts.minute.into(), 0)
}

/// The quarter hour a value falls in, counted from 1970.
fn quarter(ts: &OracleTimestamp) -> Option<i64> {
    Some((wall(ts)?.and_utc().timestamp() / 60).div_euclid(QUARTER))
}

/// The minutes of `+05:30` or `-08:00`; `None` for a region's name.
fn offset_minutes(zone: &str) -> Option<i64> {
    let zone = zone.trim();
    let sign = match zone.chars().next()? {
        '+' => 1,
        '-' => -1,
        _ => return None,
    };
    let (hours, minutes) = zone[1..].split_once(':')?;
    Some(sign * (hours.parse::<i64>().ok()? * 60 + minutes.parse::<i64>().ok()?))
}

fn text(value: Option<&Value>) -> Option<String> {
    value.filter(|v| !v.is_null()).map(|v| v.to_string())
}

async fn session_zone(session: &Connection) -> Zone {
    let Ok(result) = session.query("SELECT DBTIMEZONE, SESSIONTIMEZONE FROM dual", &[]).await else {
        return Zone::Unread;
    };
    let Some(row) = result.rows.first() else { return Zone::Unread };
    let (Some(database), Some(own)) = (text(row.get(0)), text(row.get(1))) else { return Zone::Unread };
    match (offset_minutes(&database), offset_minutes(&own)) {
        (Some(database), Some(own)) => Zone::Fixed(own - database),
        _ => Zone::Named,
    }
}

/// What the server says each quarter hour of the database's clock is in the
/// session's zone.
async fn shifts(session: &Connection, quarters: &[i64]) -> Option<Vec<(i64, Shift)>> {
    const FORMAT: &str = "%Y-%m-%d %H:%M";
    let asked: Vec<(i64, NaiveDateTime)> = quarters
        .iter()
        .filter_map(|&q| Some((q, DateTime::from_timestamp(q * QUARTER * 60, 0)?.naive_utc())))
        .collect();
    let rows: Vec<String> = (0..asked.len()).map(|i| format!("SELECT {i} AS i, :{} AS v FROM dual", i + 1)).collect();
    let sql = format!(
        "SELECT i, TO_CHAR(l, 'YYYY-MM-DD HH24:MI'), \
         CASE WHEN FROM_TZ(CAST(l AS TIMESTAMP), SESSIONTIMEZONE) = s THEN NULL ELSE TO_CHAR(l, 'TZH:TZM') END \
         FROM (SELECT i, s, s AT LOCAL AS l FROM \
         (SELECT i, FROM_TZ(TO_TIMESTAMP(v, 'YYYY-MM-DD HH24:MI'), DBTIMEZONE) AS s FROM ({})))",
        rows.join(" UNION ALL ")
    );
    let binds: Vec<Value> = asked.iter().map(|(_, at)| Value::String(at.format(FORMAT).to_string())).collect();
    let result = session.query(&sql, &binds).await.ok()?;
    Some(
        result
            .rows
            .iter()
            .filter_map(|row| {
                let (quarter, at) = asked.get(text(row.get(0))?.parse::<usize>().ok()?)?;
                let local = NaiveDateTime::parse_from_str(&text(row.get(1))?, FORMAT).ok()?;
                let minutes = (local - *at).num_minutes();
                Some((*quarter, Shift { minutes, offset: text(row.get(2)) }))
            })
            .collect(),
    )
}
