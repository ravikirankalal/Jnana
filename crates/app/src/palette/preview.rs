//! What the preview pane shows for the selected row, as data: a title, the
//! connection line, SQL (queries, files, query tabs), a few facts and, for a
//! table, its columns. The view draws it; this module only decides it.
//!
//! A table's columns, indexes and constraints come from its connection's UI
//! connection (the metadata lane), read once per palette opening and kept
//! in [`TableInfo`]; the row count and size come from the cached catalog.

use gpui_kit::SharedString;
use jnana_db::{ColumnInfo, ConnectionProfile, ConstraintKind, Environment, fmt};
use jnana_ui::AppIcon;

use super::index::{Item, Kind, Target};
use super::sources::ago;

/// SQL lines shown at most.
pub const SQL_LINES: usize = 12;

/// A table's details as far as they were read.
#[derive(Clone, Debug, Default)]
pub struct TableInfo {
    pub columns: Option<Vec<ColumnInfo>>,
    pub indexes: Option<usize>,
    pub constraints: Option<Vec<(ConstraintKind, Vec<String>)>>,
    pub row_estimate: Option<i64>,
    pub size_bytes: Option<i64>,
    /// Why they could not be read ("Not connected").
    pub failed: Option<SharedString>,
}

/// One column line.
#[derive(Clone, Debug, PartialEq)]
pub struct ColumnLine {
    /// "PK", "FK" or "".
    pub key: &'static str,
    pub name: SharedString,
    pub data_type: SharedString,
    pub nullable: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    pub icon: AppIcon,
    pub title: SharedString,
    /// The connection the item belongs to, with its environment.
    pub conn: Option<(SharedString, Option<Environment>)>,
    /// After the connection: "public", "saved connection, not open".
    pub place: SharedString,
    pub sql: Vec<SharedString>,
    pub facts: Vec<(SharedString, SharedString)>,
    /// Tables: the columns once read (`None` while reading).
    pub columns: Option<Vec<ColumnLine>>,
    /// Tables: "Reading columns…" or why they could not be read.
    pub columns_note: Option<SharedString>,
    /// Queries: their actions as buttons under the facts (phase 12: Open,
    /// Run it, Rename…, Show all runs, Copy SQL).
    pub query_actions: bool,
    /// Queries: the run strip beside the Runs fact, newest first.
    pub ticks: Vec<(std::time::Duration, bool)>,
}

/// Longest file location the preview's fact line shows whole.
const LOCATION_MAX: usize = 44;

/// A file's location for the preview's one line: the whole path when it
/// fits, else its end, whole folders dropped from the start (`…/orders/
/// orders_by_day.sql`), so the file name is never the part cut off.
pub fn file_location(shown: &str) -> String {
    if shown.chars().count() <= LOCATION_MAX {
        return shown.to_string();
    }
    let sep = std::path::MAIN_SEPARATOR;
    let parts: Vec<&str> = shown.split(sep).collect();
    let mut out = parts.last().copied().unwrap_or(shown).to_string();
    for part in parts[..parts.len().saturating_sub(1)].iter().rev() {
        let longer = format!("{part}{sep}{out}");
        if longer.chars().count() + 2 > LOCATION_MAX {
            break;
        }
        out = longer;
    }
    format!("…{sep}{out}")
}

/// The constraints the inspector lists and counts: every one, the
/// primary key first ("2: primary key, unique").
pub fn listed_kinds(constraints: &[(ConstraintKind, Vec<String>)]) -> Vec<ConstraintKind> {
    let kinds = constraints.iter().map(|(k, _)| *k);
    kinds.clone().filter(|k| *k == ConstraintKind::PrimaryKey).chain(kinds.filter(|k| *k != ConstraintKind::PrimaryKey)).collect()
}

/// "3: foreign key, 2 checks".
pub fn constraint_summary(kinds: &[ConstraintKind]) -> String {
    if kinds.is_empty() {
        return "none".into();
    }
    let order = [
        (ConstraintKind::PrimaryKey, "primary key", "primary keys"),
        (ConstraintKind::ForeignKey, "foreign key", "foreign keys"),
        (ConstraintKind::Unique, "unique", "uniques"),
        (ConstraintKind::Check, "check", "checks"),
        (ConstraintKind::Other, "other", "others"),
    ];
    let parts: Vec<String> = order
        .iter()
        .filter_map(|(kind, one, many)| {
            let n = kinds.iter().filter(|k| *k == kind).count();
            match n {
                0 => None,
                1 => Some((*one).to_string()),
                n => Some(format!("{n} {many}")),
            }
        })
        .collect();
    format!("{}: {}", kinds.len(), parts.join(", "))
}

/// The column lines, marking primary and foreign key columns.
pub fn column_lines(info: &TableInfo) -> Option<Vec<ColumnLine>> {
    let columns = info.columns.as_ref()?;
    let fk_columns: Vec<&String> = info
        .constraints
        .iter()
        .flatten()
        .filter(|(k, _)| *k == ConstraintKind::ForeignKey)
        .flat_map(|(_, cols)| cols.iter())
        .collect();
    Some(
        columns
            .iter()
            .map(|c| ColumnLine {
                key: if c.primary_key {
                    "PK"
                } else if c.foreign_key || fk_columns.iter().any(|f| f.eq_ignore_ascii_case(&c.name)) {
                    "FK"
                } else {
                    ""
                },
                name: c.name.clone().into(),
                data_type: c.data_type.clone().into(),
                nullable: c.nullable,
            })
            .collect(),
    )
}

/// SQL as preview lines: trimmed of blank lines at the ends, at most
/// [`SQL_LINES`] (the last one says how many more).
pub fn sql_lines(sql: &str) -> Vec<SharedString> {
    let lines: Vec<&str> = sql.trim_matches(|c| c == '\n' || c == '\r').lines().map(|l| l.trim_end()).collect();
    let mut out: Vec<SharedString> = lines.iter().take(SQL_LINES).map(|l| SharedString::from(l.to_string())).collect();
    if lines.len() > SQL_LINES {
        out.pop();
        out.push(format!("… {} more lines", lines.len() - SQL_LINES + 1).into());
    }
    out
}

/// What the preview needs besides the item.
pub struct PreviewContext<'a> {
    pub profile: Option<&'a ConnectionProfile>,
    pub table: Option<&'a TableInfo>,
    /// Files and query tabs: their text, once read.
    pub text: Option<&'a str>,
    /// Query tabs: the file the tab shows.
    pub tab_file: Option<String>,
    /// Recent queries from a file that is still there: the line the
    /// statement starts on, `Some(None)` when it was edited away, `None`
    /// while the file is read.
    pub statement_line: Option<Option<usize>>,
    /// Recent queries: the distinct results History keeps of its runs,
    /// once counted.
    pub kept: Option<u64>,
    pub now: i64,
    pub local_now: chrono::DateTime<chrono::Local>,
}

fn fact(k: &str, v: impl Into<SharedString>) -> (SharedString, SharedString) {
    (SharedString::from(k.to_string()), v.into())
}

/// Where a query's preview says it lives: "Named by Jnana · query tab on
/// shop-pg, line 1", "Named by Claude Code · Terminal 1 on shop-pg".
fn query_place(
    item: &Item,
    q: &super::index::QueryInfo,
    tab: Option<&super::index::InTab>,
    file: Option<&super::index::QueryFile>,
    file_line: Option<Option<usize>>,
) -> String {
    let conn = if item.conn_name.is_empty() || item.conn_name.as_ref() == "—" { None } else { Some(item.conn_name.as_ref()) };
    let file_name = |p: &std::path::Path| p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    if q.by_jnana {
        // From the Activity log: Jnana's own read, not the user's query.
        return match conn {
            Some(conn) => format!("Jnana’s own read on {conn}"),
            None => "Jnana’s own read".into(),
        };
    }
    let (what, line) = match (tab, file) {
        (Some(t), _) => (t.file.as_deref().map(file_name).unwrap_or_else(|| "query tab".into()), Some(t.line)),
        (None, Some(f)) if f.exists => {
            let label = if q.file_label.is_empty() { file_name(&f.path) } else { q.file_label.to_string() };
            (label, file_line.flatten())
        }
        (None, Some(_)) => ("its file was moved or deleted".into(), None),
        // Ran elsewhere: the terminal, or History.
        (None, None) => (q.place.split(", ").next().filter(|p| p.starts_with("Terminal")).unwrap_or("History").to_string(), None),
    };
    let mut place = what;
    if let Some(conn) = conn {
        place.push_str(&format!(" on {conn}"));
    }
    if let Some(line) = line {
        place.push_str(&format!(", line {line}"));
    }
    match &q.name {
        Some(n) => format!("{} · {place}", n.named_by_line()),
        None => place,
    }
}

/// A query's Runs fact: "5", "5, under 2 names", "2, both by Claude
/// Code"; with the results History keeps once counted, "48, 3 results kept".
fn runs_fact(runs: u64, names: usize, name: Option<&super::qnames::QName>, kept: Option<u64>) -> String {
    let mut out = fmt::count(runs);
    match name.map(|n| &n.by) {
        _ if names > 1 => out.push_str(&format!(", under {names} names")),
        Some(super::qnames::NamedBy::Agent(agent)) if runs == 2 => out.push_str(&format!(", both by {agent}")),
        Some(super::qnames::NamedBy::Agent(agent)) if runs > 2 => out.push_str(&format!(", all by {agent}")),
        _ => {}
    }
    match kept {
        Some(1) => out.push_str(", 1 result kept"),
        Some(n) if n > 1 => out.push_str(&format!(", {} results kept", fmt::count(n))),
        _ => {}
    }
    out
}

/// The preview of `item`.
pub fn preview(item: &Item, cx: &PreviewContext) -> Preview {
    let mut out = Preview {
        icon: item.icon,
        title: item.label.clone(),
        conn: cx.profile.map(|p| (SharedString::from(p.display_name()), p.environment)),
        place: SharedString::default(),
        sql: Vec::new(),
        facts: Vec::new(),
        columns: None,
        columns_note: None,
        query_actions: false,
        ticks: Vec::new(),
    };
    match (&item.kind, &item.target) {
        (Kind::Table, Target::Table { schema, rows, size, object, .. }) => {
            out.place = schema.clone();
            let info = cx.table;
            let rows = rows.or(info.and_then(|i| i.row_estimate));
            let size = size.or(info.and_then(|i| i.size_bytes));
            let mut count = match rows {
                Some(0) => "empty".to_string(),
                Some(n) if n > 0 => fmt::estimate(n),
                _ => "—".to_string(),
            };
            if let Some(size) = size.filter(|s| *s >= 0) {
                count.push_str(&format!(" · {}", fmt::bytes(size)));
            }
            if *object == jnana_db::ObjectKind::Table {
                out.facts.push(fact("Rows", count));
            } else {
                out.facts.push(fact("Kind", object.label()));
            }
            let pending = || if info.and_then(|i| i.failed.as_ref()).is_some() { "—" } else { "…" };
            out.facts.push(fact(
                "Indexes",
                info.and_then(|i| i.indexes).map(|n| n.to_string()).unwrap_or_else(|| pending().into()),
            ));
            out.facts.push(fact(
                "Constraints",
                info.and_then(|i| i.constraints.as_ref())
                    .map(|c| constraint_summary(&listed_kinds(c)))
                    .unwrap_or_else(|| pending().into()),
            ));
            if item.open {
                out.facts.push(fact("Tab", "Open in a tab"));
            }
            out.columns = info.and_then(column_lines);
            if out.columns.is_none() {
                out.columns_note = Some(match info.and_then(|i| i.failed.clone()) {
                    Some(why) => why,
                    None => "Reading columns…".into(),
                });
            }
        }
        (Kind::Query, Target::Query { sql, at, elapsed, summary, ok, runs, file, tab, .. }) => {
            // Phase 12 (boards Search, HistoryPalette, HistoryPaletteSearch).
            out.query_actions = true;
            let q = item.q.as_deref().cloned().unwrap_or_default();
            out.title = match &q.name {
                Some(n) => n.name.clone(),
                None => "No name yet".into(),
            };
            out.conn = None;
            out.place = query_place(item, &q, tab.as_ref(), file.as_ref(), cx.statement_line).into();
            let mut lines = sql_lines(sql);
            match (&q.name, &q.comment) {
                (Some(n), _) => lines.insert(0, format!("{} {}", super::qnames::PREFIX, n.name).into()),
                (None, Some(c)) => lines.insert(0, format!("-- {c}").into()),
                _ => {}
            }
            out.sql = lines;
            let since = |at: chrono::DateTime<chrono::Local>| match super::sources::day_of(at, cx.local_now) {
                0 if (cx.local_now - at).num_minutes() < 60 => ago((cx.local_now - at).num_seconds()),
                0 => at.format("%H:%M").to_string(),
                _ => format!("{} {}", super::sources::day_label(at, cx.local_now), at.format("%H:%M")),
            };
            if *runs == 0 {
                out.facts.push(fact("Last run", "Not run yet"));
            } else if *ok {
                out.facts.push(fact("Last run", format!("{}, {summary} in {}", since(*at), fmt::duration(*elapsed))));
            } else {
                out.facts.push(fact("Last run", format!("{}, failed: {}", since(*at), summary.lines().next().unwrap_or_default())));
            }
            if *runs > 0 {
                out.facts.push(fact("Runs", runs_fact(*runs, q.run_names, q.name.as_ref(), cx.kept)));
                out.ticks = q.ticks.clone();
            }
            if let Some(was) = q.name.as_ref().and_then(|n| n.was.clone()) {
                out.facts.push(fact("Was", was));
            }
            if !q.tables.is_empty() {
                out.facts.push(fact("Tables", q.tables.clone()));
            }
            if let Some(why) = q.name.as_ref().and_then(|n| n.why.clone()) {
                out.facts.push(fact("Why", why));
            }
        }
        (Kind::Scratch, Target::File { .. }) => {
            out.place = "scratch file".into();
            if let Some(text) = cx.text {
                out.sql = sql_lines(text);
            }
            out.facts.push(fact("Stored", "Jnana’s data folder, kept between sessions"));
            if !item.meta.is_empty() {
                out.facts.push(fact("Edited", item.meta.clone()));
            }
        }
        (Kind::File, Target::File { path, .. }) => {
            out.place = item.detail.clone();
            if let Some(text) = cx.text {
                out.sql = sql_lines(text);
            }
            out.facts.push(fact("File", file_location(&crate::scripts::display_path(path))));
            if !item.meta.is_empty() {
                out.facts.push(fact("Modified", item.meta.clone()));
            }
            if let Some(used) = item.used {
                out.facts.push(fact("Opened", ago(cx.now - used)));
            }
        }
        (Kind::QueryTab, _) => {
            out.place = if item.icon == AppIcon::Table { "table tab".into() } else { "query tab".into() };
            if let Some(text) = cx.text {
                out.sql = sql_lines(text);
            }
            if let Some(file) = &cx.tab_file {
                out.facts.push(fact("File", file_location(file)));
            }
            if item.current {
                out.facts.push(fact("Tab", "Open now"));
            } else if item.previous {
                out.facts.push(fact("Tab", "Previous tab"));
            }
        }
        (Kind::ConnTab, _) => {
            out.place = "connection tab".into();
            if let Some(p) = cx.profile {
                out.facts.push(fact("Engine", p.engine.label()));
                if !p.host.is_empty() {
                    out.facts.push(fact("Host", format!("{}:{}", p.host, p.port)));
                }
                if !p.database.is_empty() {
                    out.facts.push(fact("Database", p.database.clone()));
                }
                if !p.user.is_empty() {
                    out.facts.push(fact("User", p.user.clone()));
                }
                let on = |b: bool| if b { "on" } else { "off" };
                out.facts.push(fact(
                    "Safety",
                    format!("Read-only {}, Confirm commits {}", on(p.read_only), on(p.confirms_commits())),
                ));
            }
            let last = if item.current {
                "Open now".to_string()
            } else {
                item.used.map(|u| ago(cx.now - u)).unwrap_or_else(|| "—".into())
            };
            out.facts.push(fact("Last open", last));
        }
        _ => {
            out.place = "action".into();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use jnana_db::ConstraintKind as K;

    #[test]
    fn constraints_read_as_a_count_and_their_kinds() {
        assert_eq!(constraint_summary(&[K::PrimaryKey, K::ForeignKey, K::Check, K::Check]), "4: primary key, foreign key, 2 checks");
        assert_eq!(constraint_summary(&[K::Unique]), "1: unique");
        assert_eq!(constraint_summary(&[]), "none");
        if cfg!(unix) {
            let long = "/tmp/claude-0/-home-user-Jnana/fa6c49f0/scratchpad/pal-scripts/orders/orders_by_day.sql";
            assert_eq!(file_location(long), "…/pal-scripts/orders/orders_by_day.sql", "the file name stays");
            assert_eq!(file_location("~/Documents/Jnana/a.sql"), "~/Documents/Jnana/a.sql");
        }
        // Counted as the inspector counts them, the primary key first.
        let products = vec![(K::Unique, vec!["sku".to_string()]), (K::PrimaryKey, vec!["id".to_string()])];
        assert_eq!(constraint_summary(&listed_kinds(&products)), "2: primary key, unique");
    }

    #[test]
    fn columns_mark_primary_and_foreign_keys() {
        let col = |name: &str, pk: bool| ColumnInfo {
            name: name.into(),
            data_type: "bigint".into(),
            nullable: false,
            primary_key: pk,
            foreign_key: false,
            default: None,
            bind_type: None,
        };
        let info = TableInfo {
            columns: Some(vec![col("id", true), col("customer_id", false), col("status", false)]),
            constraints: Some(vec![(K::ForeignKey, vec!["customer_id".into()])]),
            ..Default::default()
        };
        let keys: Vec<&str> = column_lines(&info).unwrap().iter().map(|c| c.key).collect();
        assert_eq!(keys, vec!["PK", "FK", ""]);
        assert_eq!(column_lines(&TableInfo::default()), None, "not read yet");
    }

    #[test]
    fn a_named_query_reads_as_drawn() {
        use crate::palette::index::{InTab, QueryInfo};
        use crate::palette::qnames::{NamedBy, QName};
        use chrono::TimeZone as _;
        let now = chrono::Local.with_ymd_and_hms(2026, 12, 4, 14, 35, 0).unwrap();
        let sql = "select r.id from refunds r join customers c on c.id = r.customer_id";
        let mut q = crate::palette::index::tests::item(Kind::Query, "Approved refunds in the last 30 days");
        q.conn_name = "shop-pg".into();
        let mut name = QName::new("Approved refunds in the last 30 days", NamedBy::Jnana);
        name.was = Some("Refunds in the last 7 days".into());
        q.q = Some(Box::new(QueryInfo { name: Some(name), tables: "refunds, customers".into(), ..Default::default() }));
        q.target = Target::Query {
            connection: uuid::Uuid::nil(),
            key: jnana_db::QueryKey([1; 16]),
            sql: sql.into(),
            at: chrono::Local.with_ymd_and_hms(2026, 12, 4, 14, 33, 0).unwrap(),
            elapsed: std::time::Duration::from_millis(58),
            summary: "112 rows".into(),
            ok: true,
            runs: 5,
            file: None,
            tab: Some(InTab { id: gpui_kit::EntityId::from(1u64), start: 0, line: 1, current: true, file: None }),
        };
        let pcx = PreviewContext {
            profile: None,
            table: None,
            text: None,
            tab_file: None,
            statement_line: None,
            kept: None,
            now: 0,
            local_now: now,
        };
        let p = preview(&q, &pcx);
        let fact_of = |k: &str| p.facts.iter().find(|(key, _)| key.as_ref() == k).map(|(_, v)| v.to_string());
        assert_eq!(p.title, "Approved refunds in the last 30 days");
        assert_eq!(p.place, "Named by Jnana · query tab on shop-pg, line 1");
        assert_eq!(p.sql[0], "-- jnana: Approved refunds in the last 30 days", "the SQL with its comment line");
        assert_eq!(fact_of("Last run").as_deref(), Some("2 min ago, 112 rows in 58.0 ms"));
        assert_eq!(fact_of("Runs").as_deref(), Some("5"));
        assert_eq!(fact_of("Was").as_deref(), Some("Refunds in the last 7 days"));
        assert_eq!(fact_of("Tables").as_deref(), Some("refunds, customers"));
        assert!(p.query_actions);
        assert!(!preview(&crate::palette::index::tests::item(Kind::File, "a.sql"), &pcx).query_actions);
        assert_eq!(runs_fact(5, 2, None, None), "5, under 2 names", "board Search");
        assert_eq!(runs_fact(2, 1, Some(&QName::new("x", NamedBy::Agent("Claude Code".into()))), None), "2, both by Claude Code");
    }

    #[test]
    fn sql_is_trimmed_and_capped() {
        assert_eq!(sql_lines("\nSELECT 1\n  FROM t;  \n\n"), vec!["SELECT 1", "  FROM t;"]);
        let long: String = (0..20).map(|i| format!("line {i}\n")).collect();
        let lines = sql_lines(&long);
        assert_eq!(lines.len(), SQL_LINES);
        assert_eq!(lines.last().unwrap(), "… 9 more lines");
    }
}
