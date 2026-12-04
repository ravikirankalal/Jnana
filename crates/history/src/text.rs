//! The history tab's words: dates ("Today", "2 Dec"), times, group labels,
//! the meta line and the tab's title. Pure, so the tests pin the copy.

use chrono::{DateTime, Datelike as _, Local, NaiveDate};
use jnana_db::fmt;
use jnana_db::history::{QuerySummary, RunRecord};

/// Characters of the query the tab's label shows.
const TITLE_CHARS: usize = 24;

/// "Today", "Yesterday", "2 Dec" (a date of another year adds it: "2 Dec 2025").
pub fn day_label(at: DateTime<Local>, now: DateTime<Local>) -> String {
    let (day, today) = (at.date_naive(), now.date_naive());
    if day == today {
        "Today".into()
    } else if today.pred_opt() == Some(day) {
        "Yesterday".into()
    } else {
        date_label(day, today)
    }
}

/// "2 Dec", or "2 Dec 2025" when not this year. Dates read this way
/// everywhere (decision 7).
pub fn date_label(day: NaiveDate, today: NaiveDate) -> String {
    if day.year() == today.year() {
        day.format("%-d %b").to_string()
    } else {
        day.format("%-d %b %Y").to_string()
    }
}

/// "14:32:07".
pub fn time_label(at: DateTime<Local>) -> String {
    at.format("%H:%M:%S").to_string()
}

/// A run named in one line: "Today 14:32 · orders_report.sql".
pub fn when_of(run: &RunRecord, now: DateTime<Local>) -> String {
    format!("{} {} · {}", day_label(run.at, now), run.at.format("%H:%M"), run.source.label())
}

/// "2 Dec – 4 Dec", or one date when both ends fall on the same day.
pub fn range_label(from: DateTime<Local>, to: DateTime<Local>, now: DateTime<Local>) -> String {
    let today = now.date_naive();
    let (a, b) = (from.date_naive().min(to.date_naive()), from.date_naive().max(to.date_naive()));
    if a == b { date_label(a, today) } else { format!("{} – {}", date_label(a, today), date_label(b, today)) }
}

/// "Same result as 37 runs, 2 Dec – 4 Dec".
pub fn group_label(count: u64, from: DateTime<Local>, to: DateTime<Local>, now: DateTime<Local>) -> String {
    format!("Same result as {} runs, {}", fmt::count(count), range_label(from, to, now))
}

/// "1 row", "5 rows", "1,616 rows".
pub fn rows_label(n: u64) -> String {
    if n == 1 { "1 row".into() } else { format!("{} rows", fmt::count(n)) }
}

/// "48 runs", "1 run".
pub fn runs_label(n: u64) -> String {
    if n == 1 { "1 run".into() } else { format!("{} runs", fmt::count(n)) }
}

/// What a run row says in its rows column: the rows a read returned, the
/// rows a write affected, or that it failed.
pub fn run_rows_text(run: &RunRecord) -> String {
    match (run.ok, run.rows) {
        (false, _) => "Error".into(),
        (true, Some(n)) => rows_label(n),
        (true, None) => "Done".into(),
    }
}

/// Elapsed time as everywhere in Jnana: "18.0 ms", "1.82 s".
pub fn elapsed_label(run: &RunRecord) -> String {
    fmt::duration(run.elapsed)
}

/// Under the query text: "48 runs since 27 Nov · last run today 14:32".
pub fn meta_line(summary: Option<&QuerySummary>, connection: &str, now: DateTime<Local>) -> String {
    let Some(s) = summary.filter(|s| s.run_count > 0) else {
        return format!("Not run on {connection} yet");
    };
    let today = now.date_naive();
    let last_day = match day_label(s.last_run, now).as_str() {
        "Today" => "today".to_string(),
        "Yesterday" => "yesterday".to_string(),
        other => other.to_string(),
    };
    format!(
        "{} since {} · last run {} {}",
        runs_label(s.run_count),
        date_label(s.first_run.date_naive(), today),
        last_day,
        s.last_run.format("%H:%M")
    )
}

/// The tab's label: "Results · " and the query's first words.
pub fn title_of(sql: &str) -> String {
    format!("Results · {}", first_words(sql))
}

/// The query's first words, about 24 characters, on one line.
pub fn first_words(sql: &str) -> String {
    let flat = sql.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= TITLE_CHARS {
        return flat;
    }
    let cut: String = flat.chars().take(TITLE_CHARS - 1).collect();
    format!("{}…", cut.trim_end())
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone as _;
    use jnana_db::history::QueryKey;

    use super::*;

    fn at(y: i32, m: u32, d: u32, h: u32, min: u32, s: u32) -> DateTime<Local> {
        Local.with_ymd_and_hms(y, m, d, h, min, s).unwrap()
    }

    fn run(at: DateTime<Local>, ok: bool, rows: Option<u64>) -> RunRecord {
        RunRecord { at, ..crate::fixtures::run(1, 0, ok, rows) }
    }

    #[test]
    fn days_read_today_yesterday_then_the_date() {
        let now = at(2026, 12, 4, 15, 0, 0);
        assert_eq!(day_label(at(2026, 12, 4, 9, 0, 0), now), "Today");
        assert_eq!(day_label(at(2026, 12, 3, 23, 59, 0), now), "Yesterday");
        assert_eq!(day_label(at(2026, 12, 2, 9, 0, 0), now), "2 Dec");
        assert_eq!(day_label(at(2025, 11, 27, 9, 0, 0), now), "27 Nov 2025");
    }

    #[test]
    fn a_run_in_one_line() {
        let now = at(2026, 12, 4, 15, 0, 0);
        assert_eq!(time_label(at(2026, 12, 4, 14, 32, 7)), "14:32:07");
        assert_eq!(when_of(&run(at(2026, 12, 4, 14, 32, 7), true, Some(5)), now), "Today 14:32 · orders_report.sql");
    }

    #[test]
    fn group_labels_name_the_dates() {
        let now = at(2026, 12, 4, 15, 0, 0);
        assert_eq!(group_label(37, at(2026, 12, 2, 9, 0, 0), at(2026, 12, 4, 14, 0, 0), now), "Same result as 37 runs, 2 Dec – 4 Dec");
        assert_eq!(group_label(6, at(2026, 12, 4, 8, 0, 0), at(2026, 12, 4, 14, 0, 0), now), "Same result as 6 runs, 4 Dec");
        assert_eq!(group_label(1200, at(2026, 12, 1, 8, 0, 0), at(2026, 12, 4, 14, 0, 0), now), "Same result as 1,200 runs, 1 Dec – 4 Dec");
    }

    #[test]
    fn rows_say_what_the_run_did() {
        let now = at(2026, 12, 4, 15, 0, 0);
        assert_eq!(run_rows_text(&run(now, true, Some(1))), "1 row");
        assert_eq!(run_rows_text(&run(now, true, Some(1616))), "1,616 rows");
        assert_eq!(run_rows_text(&run(now, false, None)), "Error");
        assert_eq!(run_rows_text(&run(now, true, None)), "Done");
    }

    #[test]
    fn the_meta_line() {
        let now = at(2026, 12, 4, 15, 0, 0);
        let summary = QuerySummary {
            key: QueryKey([0; 16]),
            connection: uuid::Uuid::nil(),
            text: "select 1".into(),
            first_run: at(2026, 11, 27, 9, 0, 0),
            last_run: at(2026, 12, 4, 14, 32, 7),
            run_count: 48,
            last_ok: true,
        };
        assert_eq!(meta_line(Some(&summary), "shop", now), "48 runs since 27 Nov · last run today 14:32");
        assert_eq!(meta_line(None, "shop", now), "Not run on shop yet");
    }

    #[test]
    fn the_title_is_the_first_words() {
        assert_eq!(title_of("select 1"), "Results · select 1");
        assert_eq!(title_of("select count(*)\n  from customers\n where tier = 'gold'"), "Results · select count(*) from cu…");
        assert!(first_words(&"x".repeat(100)).chars().count() <= TITLE_CHARS);
    }
}
