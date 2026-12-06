//! The history tab's words: dates ("Today", "2 Dec"), times, group labels,
//! the meta line and the tab's title. Pure, so the tests pin the copy.

use chrono::{DateTime, Datelike as _, Local, NaiveDate};
use jnana_db::fmt;
use jnana_db::history::{ImportedFrom, QuerySummary, ResultShape, ResultState, RunRecord, pretty_number};

/// Characters of the query the tab's label shows.
const TITLE_CHARS: usize = 24;

/// "Today", "Yesterday", "2 Dec" (a date of another year adds it: "2 Dec 2025").
pub fn day_label(at: DateTime<Local>, now: DateTime<Local>) -> String {
    day_word(at.date_naive(), now.date_naive())
}

/// [`day_label`] of a calendar day.
fn day_word(day: NaiveDate, today: NaiveDate) -> String {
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

/// "Same result as 37 runs, 2 Dec – Today": the days read as the run rows
/// and day headers beside it do ("Today", "Yesterday", else the date).
pub fn group_label(count: u64, from: DateTime<Local>, to: DateTime<Local>, now: DateTime<Local>) -> String {
    let today = now.date_naive();
    let (a, b) = (from.date_naive().min(to.date_naive()), from.date_naive().max(to.date_naive()));
    let days = if a == b { day_word(a, today) } else { format!("{} – {}", day_word(a, today), day_word(b, today)) };
    format!("Same result as {} runs, {days}", fmt::count(count))
}

/// "1 row", "5 rows", "1,616 rows".
pub fn rows_label(n: u64) -> String {
    if n == 1 { "1 row".into() } else { format!("{} rows", fmt::count(n)) }
}

/// "48 runs", "1 run".
pub fn runs_label(n: u64) -> String {
    if n == 1 { "1 run".into() } else { format!("{} runs", fmt::count(n)) }
}

/// What a run row says in its rows column: a cell query's value ("1,616"),
/// a write's command tag ("UPDATE 412"), the rows a read returned ("5 rows",
/// "1,279 rows · not kept"), or that it failed. `cell`: the run's value
/// when its result was one cell ([`jnana_db::history::History::cell_series`]).
pub fn run_rows_text(run: &RunRecord, cell: Option<&Option<String>>) -> String {
    if !run.ok {
        return "Error".into();
    }
    if run.shape == ResultShape::Cell
        && let Some(value) = cell
    {
        return value.as_deref().map_or_else(|| "NULL".into(), pretty_number);
    }
    if run.shape == ResultShape::Message
        && let Some(command) = &run.command
    {
        return command.clone();
    }
    let rows = match run.rows {
        Some(n) => rows_label(n),
        None => return "Done".into(),
    };
    match run.result {
        ResultState::TooLarge | ResultState::Off | ResultState::Incomplete => format!("{rows} · not kept"),
        _ => rows,
    }
}

/// Under a group's label, what its one result is: "count = 1616", "1 row,
/// 10 columns · kept once", "5 rows, 6 columns · kept once".
pub fn group_sub(run: &RunRecord, cell: Option<&Option<String>>) -> String {
    if run.shape == ResultShape::Cell
        && let (Some(value), Some(column)) = (cell, run.columns.first())
    {
        return format!("{} = {}", column.name, value.as_deref().unwrap_or("NULL"));
    }
    let rows = run.rows.map(rows_label).unwrap_or_else(|| "Result".into());
    match run.columns.len() {
        0 => format!("{rows} · kept once"),
        1 => format!("{rows}, 1 column · kept once"),
        n => format!("{rows}, {n} columns · kept once"),
    }
}

/// A Keep results marker on the timeline: "Keep results turned off for
/// shop-prod · 1 Dec, 10:14".
pub fn keep_results_marker(keep: bool, at: DateTime<Local>, connection: &str, now: DateTime<Local>) -> crate::timeline::Marker {
    let when = format!("{}, {}", date_label(at.date_naive(), now.date_naive()), at.format("%H:%M"));
    let text = format!("Keep results turned {} for {connection} · {when}", if keep { "on" } else { "off" });
    crate::timeline::Marker { at, text }
}

/// An error's first line without the server's tag: `relation "orders" does
/// not exist` from `ERROR:  relation "orders" does not exist`, `ERROR 1146
/// (42S02): …` or `ORA-00942: …`.
pub fn error_headline(text: &str) -> String {
    let first = text.lines().next().unwrap_or_default().trim();
    let tagged = ["ERROR", "FATAL", "PANIC", "WARNING", "ORA-", "PLS-", "SP2-"];
    match first.split_once(':') {
        Some((tag, rest)) if tagged.iter().any(|t| tag.trim_start().starts_with(t)) && !rest.trim().is_empty() => rest.trim().to_string(),
        _ => first.to_string(),
    }
}

/// Elapsed time as everywhere in Jnana: "18.0 ms", "1.82 s".
pub fn elapsed_label(run: &RunRecord) -> String {
    fmt::duration(run.elapsed)
}

/// The script and line of an imported statement: "refund_audit.sql, line
/// 12", the file's name only; "a script" when the import kept no path.
pub fn imported_where(from: &ImportedFrom) -> String {
    let name = from
        .path
        .as_deref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "a script".into());
    match from.line {
        Some(line) => format!("{name}, line {line}"),
        None => name,
    }
}

/// The Source filter's choice for a statement known from a script and not
/// run yet. Where it came from (another tool) is never named outside the
/// import (phase 11f, board ConnNoSource).
pub const NOT_RUN_YET: &str = "Not run yet";

/// The import's row on the timeline once the query has run, its oldest
/// entry: "A statement from refund_audit.sql, line 12 · 3 Oct" (the date is
/// the script file's time, kept by the import).
pub fn imported_row(from: &ImportedFrom, now: DateTime<Local>) -> String {
    format!("A statement from {} · {}", imported_where(from), day_label(from.at, now))
}

/// A statement known from a script and never run: "A statement from
/// refund_audit.sql, line 12, not run yet" (phase 11f). Never "ran".
pub fn imported_not_run(from: &ImportedFrom) -> String {
    format!("A statement from {}, not run yet", imported_where(from))
}

/// Under the query text: "48 runs since 27 Nov · last run today 14:32 · 3
/// different results kept" (`kept`: distinct results the runs kept). A
/// statement known from a script and never run: "A statement from
/// refund_audit.sql, line 12, not run yet · script of 3 Oct" (its times
/// are the file's, so no "last run").
pub fn meta_line(summary: Option<&QuerySummary>, kept: u64, connection: &str, now: DateTime<Local>) -> String {
    let Some(s) = summary.filter(|s| s.run_count > 0) else {
        if let Some(from) = summary.and_then(|s| s.imported.as_ref()) {
            return format!("{} · script of {}", imported_not_run(from), date_label(from.at.date_naive(), now.date_naive()));
        }
        return format!("Not run on {connection} yet");
    };
    let today = now.date_naive();
    let last_day = match day_label(s.last_run, now).as_str() {
        "Today" => "today".to_string(),
        "Yesterday" => "yesterday".to_string(),
        other => other.to_string(),
    };
    let line = format!(
        "{} since {} · last run {} {}",
        runs_label(s.run_count),
        date_label(s.first_run.date_naive(), today),
        last_day,
        s.last_run.format("%H:%M")
    );
    match kept {
        0 => line,
        1 => format!("{line} · 1 result kept"),
        n => format!("{line} · {} different results kept", fmt::count(n)),
    }
}

/// The tab's label: "Results · " and the query's first words.
pub fn title_of(sql: &str) -> String {
    format!("Results · {}", first_words(sql))
}

/// The tab's label for a named query: "Results · " and its name (phase 12).
pub fn title_of_named(name: &str) -> String {
    format!("Results · {}", first_words(name))
}

/// What follows a name to say who gave it (boards RowAnatomy, Activity):
/// "by Claude Code" for an agent, "your name" for the user's; nothing for
/// a name Jnana made.
pub fn name_tag(by: Option<&jnana_db::history::NamedBy>) -> Option<String> {
    match by? {
        jnana_db::history::NamedBy::Jnana => None,
        jnana_db::history::NamedBy::User => Some("your name".into()),
        jnana_db::history::NamedBy::Agent(agent) => Some(format!("by {agent}")),
    }
}

/// A run's name when it is not the query's name now (each run keeps the
/// name it had then, board Elsewhere): "renamed from Refunds in the last 7
/// days" for the run that renamed it, else "named Refunds in the last 7
/// days". Nothing when it is the current name or the run had none.
pub fn run_name_note(run: &RunRecord, current: Option<&str>) -> Option<String> {
    if let Some(was) = &run.name_was {
        return Some(format!("renamed from {was}"));
    }
    let name = run.name.as_deref()?;
    (Some(name) != current).then(|| format!("named {name}"))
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
        assert_eq!(group_label(37, at(2026, 12, 2, 9, 0, 0), at(2026, 12, 4, 14, 0, 0), now), "Same result as 37 runs, 2 Dec – Today");
        // Today reads "Today", as the run rows beside it do (shots, 5 Dec).
        assert_eq!(group_label(6, at(2026, 12, 4, 8, 0, 0), at(2026, 12, 4, 14, 0, 0), now), "Same result as 6 runs, Today");
        assert_eq!(group_label(2, at(2026, 12, 3, 8, 0, 0), at(2026, 12, 4, 14, 0, 0), now), "Same result as 2 runs, Yesterday – Today");
        assert_eq!(group_label(1200, at(2026, 12, 1, 8, 0, 0), at(2026, 12, 2, 14, 0, 0), now), "Same result as 1,200 runs, 1 Dec – 2 Dec");
    }

    #[test]
    fn rows_say_what_the_run_did() {
        let now = at(2026, 12, 4, 15, 0, 0);
        assert_eq!(run_rows_text(&run(now, true, Some(1)), None), "1 row");
        assert_eq!(run_rows_text(&run(now, true, Some(1616)), None), "1,616 rows");
        assert_eq!(run_rows_text(&run(now, false, None), None), "Error");
        assert_eq!(run_rows_text(&run(now, true, None), None), "Done");
        let cell = RunRecord { shape: ResultShape::Cell, ..run(now, true, Some(1)) };
        assert_eq!(run_rows_text(&cell, Some(&Some("1616".into()))), "1,616");
        let write = RunRecord { command: Some("UPDATE 412".into()), affected: Some(412), ..run(now, true, Some(412)) };
        assert_eq!(run_rows_text(&write, None), "UPDATE 412");
        let large = RunRecord { shape: ResultShape::Table, result: ResultState::TooLarge, ..run(now, true, Some(1279)) };
        assert_eq!(run_rows_text(&large, None), "1,279 rows · not kept");
    }

    #[test]
    fn error_headlines_drop_the_servers_tag() {
        assert_eq!(error_headline("ERROR:  relation \"orders\" does not exist\nLINE 1: select"), "relation \"orders\" does not exist");
        assert_eq!(error_headline("ERROR 1146 (42S02): Table 'shop.x' doesn't exist"), "Table 'shop.x' doesn't exist");
        assert_eq!(error_headline("ORA-00942: table or view does not exist"), "table or view does not exist");
        assert_eq!(error_headline("connection reset"), "connection reset");
    }

    #[test]
    fn keep_results_markers_name_the_switch_and_time() {
        let now = at(2026, 12, 4, 15, 0, 0);
        let m = keep_results_marker(false, at(2026, 12, 1, 10, 14, 0), "shop-prod", now);
        assert_eq!(m.text, "Keep results turned off for shop-prod · 1 Dec, 10:14");
    }

    #[test]
    fn group_subs_name_the_result() {
        let now = at(2026, 12, 4, 15, 0, 0);
        let column = |name: &str| jnana_db::history::ColumnShape { name: name.into(), type_name: "int8".into() };
        let cell = RunRecord { shape: ResultShape::Cell, columns: vec![column("count")], ..run(now, true, Some(1)) };
        assert_eq!(group_sub(&cell, Some(&Some("1616".into()))), "count = 1616");
        let table = RunRecord { shape: ResultShape::Table, columns: vec![column("id"), column("qty")], ..run(now, true, Some(5)) };
        assert_eq!(group_sub(&table, None), "5 rows, 2 columns · kept once");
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
            source_kind: jnana_db::history::SourceKind::File,
            imported: None,
            name: None,
            named_by: None,
        };
        assert_eq!(meta_line(Some(&summary), 0, "shop", now), "48 runs since 27 Nov · last run today 14:32");
        assert_eq!(
            meta_line(Some(&summary), 3, "shop", now),
            "48 runs since 27 Nov · last run today 14:32 · 3 different results kept"
        );
        assert_eq!(meta_line(None, 0, "shop", now), "Not run on shop yet");
    }

    #[test]
    fn imported_queries_name_their_script_line_and_file_time() {
        let now = at(2026, 12, 4, 15, 0, 0);
        let from = ImportedFrom {
            from: "DBeaver".into(),
            path: Some("/home/me/.local/share/DBeaverData/workspace6/General/Scripts/refund_audit.sql".into()),
            line: Some(12),
            at: at(2026, 10, 3, 18, 20, 0),
        };
        let summary = QuerySummary {
            key: QueryKey([0; 16]),
            connection: uuid::Uuid::nil(),
            text: "-- refund_audit.sql: refunds without a matching payment".into(),
            first_run: from.at,
            last_run: from.at,
            run_count: 0,
            last_ok: true,
            source_kind: jnana_db::history::SourceKind::Imported,
            imported: Some(from.clone()),
            name: None,
            named_by: None,
        };
        assert_eq!(imported_not_run(&from), "A statement from refund_audit.sql, line 12, not run yet");
        let meta = meta_line(Some(&summary), 0, "shop", now);
        assert_eq!(meta, "A statement from refund_audit.sql, line 12, not run yet · script of 3 Oct");
        assert_eq!(imported_row(&from, now), "A statement from refund_audit.sql, line 12 · 3 Oct");
        // Never "ran", never the tool it came from (phase 11f, QA #9).
        for text in [meta.as_str(), &imported_not_run(&from), &imported_row(&from, now)] {
            assert!(!text.to_lowercase().contains("ran") && !text.contains("DBeaver"), "{text}");
        }
        let bare = ImportedFrom { path: None, line: None, ..from.clone() };
        assert_eq!(imported_where(&bare), "a script");
        assert_eq!(imported_not_run(&bare), "A statement from a script, not run yet");
        // Once it ran, the line counts its runs as any query's.
        let ran = QuerySummary { run_count: 2, last_run: at(2026, 12, 4, 14, 0, 0), ..summary };
        assert!(meta_line(Some(&ran), 0, "shop", now).starts_with("2 runs since "));
    }

    #[test]
    fn names_say_who_gave_them_and_runs_keep_the_name_they_had() {
        use jnana_db::history::NamedBy;
        assert_eq!(name_tag(Some(&NamedBy::Agent("Claude Code".into()))).as_deref(), Some("by Claude Code"));
        assert_eq!(name_tag(Some(&NamedBy::User)).as_deref(), Some("your name"));
        assert_eq!(name_tag(Some(&NamedBy::Jnana)), None);
        assert_eq!(name_tag(None), None);
        let now = at(2026, 12, 4, 15, 0, 0);
        let old = RunRecord { name: Some("Refunds in the last 7 days".into()), ..run(now, true, Some(3)) };
        assert_eq!(run_name_note(&old, Some("Approved refunds in the last 30 days")).as_deref(), Some("named Refunds in the last 7 days"));
        assert_eq!(run_name_note(&old, Some("Refunds in the last 7 days")), None);
        let renamed = RunRecord { name_was: Some("Refunds in the last 7 days".into()), ..old.clone() };
        assert_eq!(run_name_note(&renamed, None).as_deref(), Some("renamed from Refunds in the last 7 days"));
        assert_eq!(title_of_named("Revenue by country this month"), "Results · Revenue by country this…");
    }

    #[test]
    fn the_title_is_the_first_words() {
        assert_eq!(title_of("select 1"), "Results · select 1");
        assert_eq!(title_of("select count(*)\n  from customers\n where tier = 'gold'"), "Results · select count(*) from cu…");
        assert!(first_words(&"x".repeat(100)).chars().count() <= TITLE_CHARS);
    }
}
