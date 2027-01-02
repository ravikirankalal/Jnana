//! The console commands that talk to the server: catalog descriptions
//! (`\d`, `DESCRIBE`, `status`, `SHOW ERRORS`…), data loads and unloads,
//! and Oracle's DBMS_OUTPUT. They run on the terminal's own session.

use std::io::{BufWriter, Write};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};

use super::data::{DataFormat, Header, parse_records, write_record, write_records};
use super::format::{Formatter, Table};
use super::{ListKind, Meta, scan};
use crate::gate::{Gated, RunRequest};
use crate::sql::quote_literal_standard as lit;
use crate::{
    Column, Engine, MoreResult, Origin, Outcome, ResultSet, SessionBackend, StreamEvent, StreamOutcome, UserSession,
    is_stand_in, rounded_by_server, stand_in_words,
};

/// Rows a description reads at most.
const META_ROWS: usize = 100_000;

/// Runs `sql` (generated, unrecorded: Activity, not History) and returns
/// its rows.
async fn rows(s: &Arc<UserSession>, sql: &str) -> Result<ResultSet> {
    let (handle, done) = s.start_script_unrecorded(sql, META_ROWS, RunRequest::of(crate::Who::Jnana(None)));
    let r = done.await;
    drop(handle);
    match r.map_err(|e| anyhow!(e.to_string()))? {
        Gated::Ran(mut v) => match v.pop().map(|r| r.outcome) {
            Some(Outcome::Rows(rs)) => Ok(rs),
            Some(Outcome::Error(e) | Outcome::Unknown(e)) => bail!(e),
            Some(Outcome::Affected(_)) => Ok(ResultSet::default()),
            None => bail!("The statement was not run."),
        },
        Gated::NeedsConfirmation(_) => bail!("The statement needs a confirmation."),
        Gated::Refused(r) => bail!(r.message),
    }
}

fn cell(rs: &ResultSet, r: usize, c: usize) -> String {
    rs.cell(r, c).unwrap_or("").to_string()
}

fn is_true(v: &str) -> bool {
    matches!(v, "t" | "true" | "1" | "TRUE" | "YES" | "Y")
}

/// What `meta` shows, as the engine's client prints it, with `f`'s
/// settings ([`super::Console::formatter`]). [`Meta::ServerOutput`]: the
/// raw lines (prefer [`server_output`], whose lines go to
/// [`super::Console::server_output`]).
pub async fn describe(session: &Arc<UserSession>, meta: &Meta, f: &Formatter) -> Result<String> {
    // psql's describe commands print NULL as an empty cell: `\pset null`
    // is for query results only.
    let mut plain = f.clone();
    if session.engine() == Engine::Postgres {
        plain.settings.null.clear();
    }
    let f = &plain;
    let out = match (meta, session.engine()) {
        (Meta::Describe { name, verbose }, Engine::Postgres) => session.shielded(pg_describe(session, name, *verbose, f)).await?,
        (Meta::Describe { name, .. }, Engine::Oracle) => ora_describe(session, name).await?,
        (Meta::Describe { name, .. }, Engine::MySql) => {
            let rs = rows(session, &format!("DESCRIBE {name}")).await?;
            f.my_table(&Table::of(&rs))
        }
        (Meta::List { kind, pattern, verbose }, _) => session.shielded(pg_list(session, *kind, pattern.as_deref(), *verbose, f)).await?,
        (Meta::Status, _) => my_status(session).await?,
        // As the mysql client: SHOW WARNINGS only when the statement's
        // packets counted some. The server's list outlives statements that
        // use no tables, so reading it every time repeats old ones.
        (Meta::Warnings, _) if session.last_warnings() == 0 => String::new(),
        // The list read right after the statement: Jnana's own follow-up
        // queries (the transaction check) may have replaced the server's.
        (Meta::Warnings, _) => session
            .warning_rows()
            .iter()
            .map(|(level, code, message)| format!("{level} (Code {code}): {message}"))
            .collect::<Vec<_>>()
            .join("\n"),
        (Meta::ShowUser, _) => {
            let rs = rows(session, "SELECT USER FROM dual").await?;
            format!("USER is \"{}\"", cell(&rs, 0, 0))
        }
        (Meta::ShowErrors { object }, _) => ora_errors(session, object.as_ref()).await?,
        (Meta::ServerOutput, _) => server_output(session).await?.join("\n"),
        // Each after a blank line, as the mysql client prints them.
        (Meta::MoreResults, _) => {
            session.take_more_results().iter().map(|r| format!("\n{}", f.format(r, false))).collect::<Vec<_>>().join("\n")
        }
    };
    Ok(scan::trim_lines(&out))
}

/// What the server printed for the last statement, shown above its result:
/// Oracle's DBMS_OUTPUT, PostgreSQL's notices as psql prints them
/// (`NOTICE:  …`, `DETAIL:  …`, `HINT:  …`, in order, also before an
/// error); nothing on MySQL. Read after each statement
/// [`super::Console::follow_up`] names, and given to
/// [`super::Console::server_output`].
pub async fn server_output(session: &Arc<UserSession>) -> Result<Vec<String>> {
    match session.engine() {
        Engine::Oracle => {}
        Engine::Postgres => return Ok(notice_lines(&session.take_notices())),
        Engine::MySql => return Ok(Vec::new()),
    }
    let (handle, done) = session.start_owned(|s| async move {
        // Never behind an answer still outstanding: the lines come with the
        // next statement's.
        if s.read_unanswered() {
            return Ok(Vec::new());
        }
        let backend = s.backend();
        let SessionBackend::Oracle(o) = &*backend else { return Ok(Vec::new()) };
        let started = std::time::Instant::now();
        let r = o.drain_output().await;
        let status = match &r {
            Ok(lines) => Ok(format!("{} lines", lines.len())),
            Err(e) => Err(format!("{e:#}")),
        };
        s.trace(Origin::Internal, "-- read DBMS_OUTPUT", started, status);
        r
    });
    let r = done.await;
    drop(handle);
    r.map_err(|e| anyhow!(e.to_string()))?
}

/// Notices as psql prints them: `SEVERITY:  message`, then its `DETAIL:`
/// and `HINT:` lines (a multi-line message keeps its lines).
pub(crate) fn notice_lines(notices: &[crate::Notice]) -> Vec<String> {
    let mut out = Vec::new();
    for n in notices {
        for (label, text) in [(n.severity, Some(n.message.as_str())), ("DETAIL", n.detail.as_deref()), ("HINT", n.hint.as_deref())] {
            if let Some(text) = text {
                out.push(format!("{label}:  {text}"));
            }
        }
    }
    out.into_iter().flat_map(|l| l.lines().map(str::to_string).collect::<Vec<_>>()).collect()
}

// ---------------------------------------------------------------------------
// Data
// ---------------------------------------------------------------------------

/// How many rows [`copy_out`] wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copied {
    pub rows: u64,
    /// The columns whose values the server sent rounded
    /// ([`crate::rounded_by_server`]).
    pub rounded: Vec<String>,
    pub elapsed: Duration,
}

/// Runs `query` (through the gate) and writes its rows as file text in
/// `format` (psql `\copy … to`) to what `open` gives, as they come: every
/// row, none of them kept here. `open` is called once the rows' columns are
/// known, and again for a later statement (the file holds the last one's).
/// An error leaves a part of the text there: the caller discards it. A write
/// that fails is that `std::io::Error`.
pub async fn copy_out<W: Write + Send>(
    session: &Arc<UserSession>,
    query: &str,
    format: &DataFormat,
    req: RunRequest,
    mut open: impl FnMut() -> std::io::Result<W> + Send,
) -> Result<Gated<(Copied, W)>> {
    let query = query.trim().trim_end_matches(';').trim();
    let mut file = CopyFile { format, engine: session.engine(), out: None, names: Vec::new(), floats: Vec::new() };
    // One chunk waits at most: with large values, about two are held.
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let (handle, done) = session.start_export(query, req, tx);
    let mut summary = None;
    let mut failed = None;
    while let Some(event) = rx.recv().await {
        let written = match event {
            StreamEvent::Started { .. } => {
                file.out = None;
                summary = None;
                Ok(())
            }
            StreamEvent::Columns { columns, .. } => file.begin(&columns, open()),
            StreamEvent::Rows { cells, .. } => file.rows(&cells),
            StreamEvent::Done { summary: s, .. } => {
                summary = Some(s);
                Ok(())
            }
        };
        if let Err(e) = written {
            failed = Some(e);
            break;
        }
    }
    // Nobody reads any more: a run that still fetches stops.
    drop(rx);
    let r = done.await;
    drop(handle);
    if let Some(e) = failed {
        return Err(e);
    }
    match r.map_err(|e| anyhow!(e.to_string()))? {
        Gated::Ran(()) => {}
        Gated::NeedsConfirmation(c) => return Ok(Gated::NeedsConfirmation(c)),
        Gated::Refused(r) => return Ok(Gated::Refused(r)),
    }
    let Some(summary) = summary else { bail!("The query was not run.") };
    let mut rows = match summary.outcome {
        StreamOutcome::Rows { count, truncated: false } => count,
        StreamOutcome::Rows { .. } => bail!("Not every row came back, so nothing was written."),
        StreamOutcome::Affected(_) => bail!("The query returned no rows to copy."),
        StreamOutcome::Error(e) | StreamOutcome::Unknown(e) => bail!(e),
    };
    // A CALL's further results: the last one is what is copied.
    match summary.more.into_iter().last() {
        None => {}
        Some(MoreResult::Rows(rs)) => {
            file.begin(&rs.columns, open())?;
            file.rows(&rs.cells)?;
            rows = rs.row_count();
        }
        Some(MoreResult::Affected(_)) => bail!("The query returned no rows to copy."),
        Some(MoreResult::Error(e) | MoreResult::Cancelled(e)) => bail!(e),
    }
    let Some(mut out) = file.out else { bail!("The query returned no rows to copy.") };
    // A row of no columns is an empty line.
    if file.names.is_empty() {
        for _ in 0..rows {
            out.write_all(b"\n")?;
        }
    }
    out.flush()?;
    let rounded = file.floats.iter().filter(|(_, seen)| *seen).map(|(i, _)| file.names[*i].clone()).collect();
    Ok(Gated::Ran((Copied { rows: rows as u64, rounded, elapsed: summary.elapsed }, out)))
}

/// The file [`copy_out`] is writing.
struct CopyFile<'a, W> {
    format: &'a DataFormat,
    engine: Engine,
    out: Option<W>,
    names: Vec<String>,
    /// The columns the server rounds, and whether a value was written.
    floats: Vec<(usize, bool)>,
}

impl<W: Write> CopyFile<'_, W> {
    /// Starts it with the header, when the format has one.
    fn begin(&mut self, columns: &[Column], out: std::io::Result<W>) -> Result<()> {
        let mut out = out?;
        self.names = columns.iter().map(|c| c.name.clone()).collect();
        self.floats = (0..columns.len()).filter(|&i| rounded_by_server(self.engine, &columns[i].type_name)).map(|i| (i, false)).collect();
        let header = if self.format.header == Header::Names { Header::Skip } else { self.format.header };
        let head = write_records(&self.names, &[], &DataFormat { header, ..self.format.clone() });
        out.write_all(head.as_bytes())?;
        self.out = Some(out);
        Ok(())
    }

    /// Writes `cells`, row-major. A file is read back as values, so words
    /// standing in for one are never written: the copy fails.
    fn rows(&mut self, cells: &[Option<Box<str>>]) -> Result<()> {
        let width = self.names.len();
        let Some(out) = self.out.as_mut().filter(|_| width > 0) else { return Ok(()) };
        if let Some((i, value)) = cells.iter().enumerate().find_map(|(i, c)| c.as_deref().filter(|c| is_stand_in(c)).map(|c| (i, c))) {
            bail!(
                "Nothing was written: column {} has a value that can’t be written whole ({}). Leave that column or that row out, and run it again.",
                self.names[i % width],
                stand_in_words(value)
            );
        }
        for (i, seen) in &mut self.floats {
            *seen = *seen || cells.chunks(width).any(|row| row.get(*i).is_some_and(Option::is_some));
        }
        // Straight to the file, so a large value isn't copied first.
        let mut out = BufWriter::new(out);
        for row in cells.chunks(width) {
            write_record(&mut out, row.iter().map(Option::as_deref), self.format)?;
        }
        out.flush()?;
        Ok(())
    }
}

/// Where the session stands after a load stopped at an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterLoad {
    /// The connection was lost with the rows in its open transaction.
    Lost,
    /// Lost on a connection that commits each statement by itself.
    LostCommitting,
    /// The transaction failed: it can only be rolled back (PostgreSQL).
    Failed,
    /// The transaction is open and holds the rows.
    Open,
    /// No transaction is open: the server rolled it back.
    RolledBack,
    /// No transaction is open: each statement committed by itself.
    Committed,
}

/// What became of the `loaded` rows that went in before the error; `None`
/// when none did.
pub fn after_failed_load(loaded: u64, engine: Engine, after: AfterLoad) -> Option<String> {
    if loaded == 0 {
        return None;
    }
    let rows = if loaded == 1 { "1 row".to_string() } else { format!("{loaded} rows") };
    Some(match after {
        AfterLoad::Lost => {
            // A table without transactions keeps what it was given.
            let unless = if engine == Engine::MySql { ", unless the table has no transactions (MyISAM)" } else { "" };
            format!("None of the {rows} already sent were kept: the server undoes them with the lost connection{unless}.")
        }
        AfterLoad::LostCommitting => format!("{rows} were committed before this. Whether the next rows were saved is unknown."),
        AfterLoad::Failed => format!("None of the {rows} already sent are kept: the error failed the transaction, which can only be rolled back."),
        AfterLoad::Open => format!("{rows} are loaded and not committed yet."),
        AfterLoad::RolledBack => format!("None of the {rows} already sent were kept: the server rolled the transaction back."),
        AfterLoad::Committed => format!("{rows} were loaded and committed before this error."),
    })
}

/// Loads `data` (a file's text in `format`) into `table` (`columns`, or
/// all of them; with [`Header::Names`] the header names them) with INSERT
/// statements, through the Production gate like any write: psql `\copy …
/// from`, `LOAD DATA LOCAL INFILE`, SQLcl `LOAD`. The rows inserted.
pub async fn copy_in(
    session: &Arc<UserSession>,
    table: &str,
    columns: &[String],
    format: &DataFormat,
    data: &str,
    req: RunRequest,
) -> Result<Gated<u64>> {
    let mut records = parse_records(data, format);
    let mut columns = columns.to_vec();
    if format.header == Header::Names && !records.is_empty() {
        let head = records.remove(0);
        if columns.is_empty() {
            columns = head.into_iter().map(|c| c.unwrap_or_default().trim().to_string()).collect();
        }
    }
    records.retain(|r| !(r.len() == 1 && r[0].as_deref().is_none_or(str::is_empty)));
    if records.is_empty() {
        return Ok(Gated::Ran(0));
    }
    let engine = session.engine();
    let backslashes = session.literal_style().mysql_backslash_escapes;
    let value = |v: &Option<String>| match v {
        None => "NULL".to_string(),
        Some(v) if engine == Engine::MySql => crate::engine::single_quoted(v, backslashes),
        Some(v) => lit(v),
    };
    let cols = if columns.is_empty() { String::new() } else { format!(" ({})", columns.join(", ")) };
    let mut statements = Vec::new();
    match engine {
        Engine::Oracle => {
            for chunk in records.chunks(100) {
                let mut s = String::from("INSERT ALL");
                for r in chunk {
                    s.push_str(&format!("\n  INTO {table}{cols} VALUES ({})", r.iter().map(value).collect::<Vec<_>>().join(", ")));
                }
                s.push_str("\nSELECT 1 FROM dual");
                statements.push(s);
            }
        }
        _ => {
            for chunk in records.chunks(500) {
                let values: Vec<String> = chunk.iter().map(|r| format!("({})", r.iter().map(value).collect::<Vec<_>>().join(", "))).collect();
                statements.push(format!("INSERT INTO {table}{cols} VALUES\n{}", values.join(",\n")));
            }
        }
    }
    let script = statements.join(";\n");
    // In a transaction already open, nothing commits by itself.
    let was_open = session.snapshot().txn.is_some();
    let (handle, done) = session.start_script_unrecorded(&script, 0, req);
    let r = done.await;
    drop(handle);
    let results = match r.map_err(|e| anyhow!(e.to_string()))? {
        Gated::Ran(v) => v,
        Gated::NeedsConfirmation(c) => return Ok(Gated::NeedsConfirmation(c)),
        Gated::Refused(r) => return Ok(Gated::Refused(r)),
    };
    let mut loaded = 0u64;
    for r in results {
        let lost = matches!(r.outcome, Outcome::Unknown(_));
        match r.outcome {
            Outcome::Affected(n) => loaded += n,
            Outcome::Rows(_) => {}
            Outcome::Error(e) | Outcome::Unknown(e) => {
                let commits = !was_open && !session.shared.confirms_commits() && !session.shared.confirm_commits.load(Ordering::Relaxed);
                let after = match session.snapshot().txn {
                    _ if lost && commits => AfterLoad::LostCommitting,
                    _ if lost => AfterLoad::Lost,
                    Some(txn) if txn.aborted() => AfterLoad::Failed,
                    Some(_) => AfterLoad::Open,
                    None if commits => AfterLoad::Committed,
                    None => AfterLoad::RolledBack,
                };
                match after_failed_load(loaded, engine, after) {
                    Some(said) => bail!("{e}\n{said}"),
                    None => bail!("{e}"),
                }
            }
        }
    }
    Ok(Gated::Ran(loaded))
}

// ---------------------------------------------------------------------------
// PostgreSQL
// ---------------------------------------------------------------------------

/// A psql pattern (`nfs.*`, `"Mixed"Case`, `ord?rs`) as anchored regular
/// expressions: (schema, name).
fn pg_pattern(p: &str) -> (Option<String>, String) {
    let mut parts: Vec<String> = vec![String::new()];
    let mut quoted = false;
    let mut chars = p.chars().peekable();
    while let Some(c) = chars.next() {
        let cur = parts.last_mut().expect("a part");
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                cur.push('"');
            }
            '"' => quoted = !quoted,
            '.' if !quoted => parts.push(String::new()),
            '*' if !quoted => cur.push_str(".*"),
            '?' if !quoted => cur.push('.'),
            c if !quoted && c.is_alphanumeric() => cur.extend(c.to_lowercase()),
            c if c.is_alphanumeric() || c == '_' || c == ' ' => cur.push(c),
            c => {
                cur.push('\\');
                cur.push(c);
            }
        }
    }
    let anchor = |s: &str| format!("^({s})$");
    let name = anchor(parts.pop().unwrap_or_default().as_str());
    let schema = parts.pop().map(|s| anchor(&s));
    (schema, name)
}

/// The WHERE part for a pattern on `name_col` / `schema_col`, or the
/// default filter.
fn pg_filter(pattern: Option<&str>, schema_col: &str, name_col: &str, visible: &str, default: &str) -> String {
    match pattern {
        None => default.to_string(),
        Some(p) => {
            let (schema, name) = pg_pattern(p);
            let s = match schema {
                Some(s) => format!("{schema_col} OPERATOR(pg_catalog.~) {}", lit(&s)),
                None => visible.to_string(),
            };
            format!("{name_col} OPERATOR(pg_catalog.~) {} AND {s}", lit(&name))
        }
    }
}

async fn pg_list(s: &Arc<UserSession>, kind: ListKind, pattern: Option<&str>, verbose: bool, f: &Formatter) -> Result<String> {
    const SYSTEM: &str = "n.nspname <> 'pg_catalog' AND n.nspname !~ '^pg_toast' AND n.nspname <> 'information_schema'";
    let (sql, title) = match kind {
        ListKind::Relations | ListKind::Tables | ListKind::Views => {
            let kinds = match kind {
                ListKind::Tables => "'r','p'",
                ListKind::Views => "'v'",
                _ => "'r','p','v','m','S','f'",
            };
            let extra = if verbose {
                ",\n  CASE c.relpersistence WHEN 'p' THEN 'permanent' WHEN 't' THEN 'temporary' WHEN 'u' THEN 'unlogged' END AS \"Persistence\",\n  am.amname AS \"Access method\",\n  pg_catalog.pg_size_pretty(pg_catalog.pg_table_size(c.oid)) AS \"Size\",\n  pg_catalog.obj_description(c.oid, 'pg_class') AS \"Description\""
            } else {
                ""
            };
            let filter = pg_filter(pattern, "n.nspname", "c.relname", "pg_catalog.pg_table_is_visible(c.oid)", &format!("{SYSTEM} AND pg_catalog.pg_table_is_visible(c.oid)"));
            (
                format!(
                    "SELECT n.nspname AS \"Schema\", c.relname AS \"Name\",\n  CASE c.relkind WHEN 'r' THEN 'table' WHEN 'v' THEN 'view' WHEN 'm' THEN 'materialized view' WHEN 'i' THEN 'index' WHEN 'S' THEN 'sequence' WHEN 't' THEN 'TOAST table' WHEN 'f' THEN 'foreign table' WHEN 'p' THEN 'partitioned table' WHEN 'I' THEN 'partitioned index' END AS \"Type\",\n  pg_catalog.pg_get_userbyid(c.relowner) AS \"Owner\"{extra}\nFROM pg_catalog.pg_class c\n  LEFT JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace\n  LEFT JOIN pg_catalog.pg_am am ON am.oid = c.relam\nWHERE c.relkind IN ({kinds}) AND {filter}\nORDER BY 1, 2"
                ),
                "List of relations",
            )
        }
        ListKind::Functions => {
            let extra = if verbose { ",\n  l.lanname AS \"Language\",\n  pg_catalog.obj_description(p.oid, 'pg_proc') AS \"Description\"" } else { "" };
            let filter = pg_filter(
                pattern,
                "n.nspname",
                "p.proname",
                "pg_catalog.pg_function_is_visible(p.oid)",
                "pg_catalog.pg_function_is_visible(p.oid) AND n.nspname <> 'pg_catalog' AND n.nspname <> 'information_schema'",
            );
            (
                format!(
                    "SELECT n.nspname AS \"Schema\", p.proname AS \"Name\",\n  pg_catalog.pg_get_function_result(p.oid) AS \"Result data type\",\n  pg_catalog.pg_get_function_arguments(p.oid) AS \"Argument data types\",\n  CASE p.prokind WHEN 'a' THEN 'agg' WHEN 'w' THEN 'window' WHEN 'p' THEN 'proc' ELSE 'func' END AS \"Type\"{extra}\nFROM pg_catalog.pg_proc p\n  LEFT JOIN pg_catalog.pg_namespace n ON n.oid = p.pronamespace\n  LEFT JOIN pg_catalog.pg_language l ON l.oid = p.prolang\nWHERE {filter}\nORDER BY 1, 2, 4"
                ),
                "List of functions",
            )
        }
        ListKind::Schemas => {
            let extra = if verbose {
                ",\n  pg_catalog.array_to_string(n.nspacl, E'\\n') AS \"Access privileges\",\n  pg_catalog.obj_description(n.oid, 'pg_namespace') AS \"Description\""
            } else {
                ""
            };
            let filter = match pattern {
                Some(p) => format!("n.nspname OPERATOR(pg_catalog.~) {}", lit(&pg_pattern(p).1)),
                None => "n.nspname !~ '^pg_' AND n.nspname <> 'information_schema'".into(),
            };
            (
                format!("SELECT n.nspname AS \"Name\", pg_catalog.pg_get_userbyid(n.nspowner) AS \"Owner\"{extra}\nFROM pg_catalog.pg_namespace n\nWHERE {filter}\nORDER BY 1"),
                "List of schemas",
            )
        }
        ListKind::Roles => {
            let filter = match pattern {
                Some(p) => format!("r.rolname OPERATOR(pg_catalog.~) {}", lit(&pg_pattern(p).1)),
                None => "r.rolname !~ '^pg_'".into(),
            };
            let sql = format!(
                "SELECT r.rolname, r.rolsuper, r.rolinherit, r.rolcreaterole, r.rolcreatedb, r.rolcanlogin, r.rolconnlimit, r.rolvaliduntil, r.rolreplication, r.rolbypassrls\nFROM pg_catalog.pg_roles r\nWHERE {filter}\nORDER BY 1"
            );
            let rs = rows(s, &sql).await?;
            let mut data: Vec<Vec<Option<String>>> = Vec::new();
            for r in 0..rs.row_count() {
                let mut attrs = Vec::new();
                if is_true(&cell(&rs, r, 1)) {
                    attrs.push("Superuser".to_string());
                }
                if !is_true(&cell(&rs, r, 2)) {
                    attrs.push("No inheritance".into());
                }
                if is_true(&cell(&rs, r, 3)) {
                    attrs.push("Create role".into());
                }
                if is_true(&cell(&rs, r, 4)) {
                    attrs.push("Create DB".into());
                }
                if !is_true(&cell(&rs, r, 5)) {
                    attrs.push("Cannot login".into());
                }
                if is_true(&cell(&rs, r, 8)) {
                    attrs.push("Replication".into());
                }
                if is_true(&cell(&rs, r, 9)) {
                    attrs.push("Bypass RLS".into());
                }
                let limit = cell(&rs, r, 6);
                if limit != "-1" && !limit.is_empty() {
                    attrs.push(format!("{limit} connection{}", if limit == "1" { "" } else { "s" }));
                }
                let until = cell(&rs, r, 7);
                if !until.is_empty() {
                    attrs.push(format!("Password valid until {until}"));
                }
                data.push(vec![Some(cell(&rs, r, 0)), Some(attrs.join(", "))]);
            }
            let t = Table {
                headers: vec!["Role name".into(), "Attributes".into()],
                rows: data.iter().map(|r| r.iter().map(|c| c.as_deref()).collect()).collect(),
                right: vec![false, false],
                kinds: vec![crate::ValueKind::Text; 2],
            };
            return Ok(f.pg_rows(&t, Some("List of roles"), false));
        }
        ListKind::Databases => {
            let filter = match pattern {
                Some(p) => format!("WHERE d.datname OPERATOR(pg_catalog.~) {}", lit(&pg_pattern(p).1)),
                None => String::new(),
            };
            let extra = if verbose {
                ",\n  CASE WHEN pg_catalog.has_database_privilege(d.datname, 'CONNECT') THEN pg_catalog.pg_size_pretty(pg_catalog.pg_database_size(d.datname)) ELSE 'No Access' END AS \"Size\""
            } else {
                ""
            };
            (
                format!(
                    "SELECT d.datname AS \"Name\", pg_catalog.pg_get_userbyid(d.datdba) AS \"Owner\",\n  pg_catalog.pg_encoding_to_char(d.encoding) AS \"Encoding\", d.datcollate AS \"Collate\", d.datctype AS \"Ctype\",\n  pg_catalog.array_to_string(d.datacl, E'\\n') AS \"Access privileges\"{extra}\nFROM pg_catalog.pg_database d\n{filter}\nORDER BY 1"
                ),
                "List of databases",
            )
        }
    };
    let rs = rows(s, &sql).await?;
    if rs.row_count() == 0 && matches!(kind, ListKind::Relations | ListKind::Tables | ListKind::Views) {
        return Ok(match pattern {
            Some(p) => format!("Did not find any relation named \"{p}\"."),
            None => "Did not find any relations.".into(),
        });
    }
    Ok(f.pg_rows(&Table::of(&rs), Some(title), false))
}

/// psql's `\d name` when nothing matches.
pub(crate) fn pg_not_found(name: &str) -> String {
    format!("Did not find any relation named \"{name}\".")
}

async fn pg_describe(s: &Arc<UserSession>, name: &str, verbose: bool, f: &Formatter) -> Result<String> {
    let filter = pg_filter(Some(name), "n.nspname", "c.relname", "pg_catalog.pg_table_is_visible(c.oid)", "");
    let found = rows(
        s,
        &format!(
            "SELECT c.oid::pg_catalog.text, n.nspname, c.relname, c.relkind::pg_catalog.text\nFROM pg_catalog.pg_class c\n  LEFT JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace\nWHERE {filter}\nORDER BY 2, 3"
        ),
    )
    .await?;
    if found.row_count() == 0 {
        // psql fails the command (ON_ERROR_STOP stops on it): an error.
        bail!(pg_not_found(name));
    }
    let mut plain = f.clone();
    plain.settings.footer = false;
    plain.settings.expanded = super::format::Expanded::Off;
    plain.settings.format = super::format::PgFormat::Aligned;
    let mut parts = Vec::new();
    for r in 0..found.row_count() {
        let (oid, schema, rel, kind) = (cell(&found, r, 0), cell(&found, r, 1), cell(&found, r, 2), cell(&found, r, 3));
        let what = match kind.as_str() {
            "r" => "Table",
            "p" => "Partitioned table",
            "v" => "View",
            "m" => "Materialized view",
            "S" => "Sequence",
            "f" => "Foreign table",
            "i" => "Index",
            "I" => "Partitioned index",
            "c" => "Composite type",
            "t" => "TOAST table",
            _ => "Relation",
        };
        let extra = if verbose {
            ",\n  CASE a.attstorage WHEN 'p' THEN 'plain' WHEN 'e' THEN 'external' WHEN 'm' THEN 'main' WHEN 'x' THEN 'extended' END AS \"Storage\",\n  pg_catalog.col_description(a.attrelid, a.attnum) AS \"Description\""
        } else {
            ""
        };
        let cols = rows(
            s,
            &format!(
                "SELECT a.attname AS \"Column\", pg_catalog.format_type(a.atttypid, a.atttypmod) AS \"Type\",\n  (SELECT c.collname FROM pg_catalog.pg_collation c, pg_catalog.pg_type t WHERE c.oid = a.attcollation AND t.oid = a.atttypid AND a.attcollation <> t.typcollation) AS \"Collation\",\n  CASE WHEN a.attnotnull THEN 'not null' ELSE '' END AS \"Nullable\",\n  CASE WHEN a.attidentity = 'a' THEN 'generated always as identity' WHEN a.attidentity = 'd' THEN 'generated by default as identity' WHEN a.attgenerated = 's' THEN 'generated always as (' || pg_catalog.pg_get_expr(d.adbin, d.adrelid, true) || ') stored' ELSE pg_catalog.pg_get_expr(d.adbin, d.adrelid, true) END AS \"Default\"{extra}\nFROM pg_catalog.pg_attribute a\n  LEFT JOIN pg_catalog.pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum AND a.atthasdef\nWHERE a.attrelid = {oid} AND a.attnum > 0 AND NOT a.attisdropped\nORDER BY a.attnum"
            ),
        )
        .await?;
        let title = format!("{what} \"{schema}.{rel}\"");
        let mut out = plain.pg_rows(&Table::of(&cols), Some(&title), false);
        if matches!(kind.as_str(), "r" | "p" | "m" | "f") {
            out.push_str(&pg_footers(s, &oid).await?);
        }
        if verbose && matches!(kind.as_str(), "v" | "m") {
            let def = rows(s, &format!("SELECT pg_catalog.pg_get_viewdef({oid}::pg_catalog.oid, true)")).await?;
            out.push_str(&format!("\nView definition:\n{}", cell(&def, 0, 0).trim_end()));
        }
        parts.push(out);
    }
    Ok(parts.join("\n\n"))
}

/// Indexes, check and foreign-key constraints, and referencing tables.
async fn pg_footers(s: &Arc<UserSession>, oid: &str) -> Result<String> {
    let mut out = String::new();
    let idx = rows(
        s,
        &format!(
            "SELECT c2.relname, i.indisprimary::pg_catalog.text, i.indisunique::pg_catalog.text, pg_catalog.pg_get_indexdef(i.indexrelid, 0, true),\n  con.contype::pg_catalog.text, pg_catalog.pg_get_constraintdef(con.oid, true), i.indisvalid::pg_catalog.text\nFROM pg_catalog.pg_index i\n  JOIN pg_catalog.pg_class c2 ON c2.oid = i.indexrelid\n  LEFT JOIN pg_catalog.pg_constraint con ON con.conrelid = i.indrelid AND con.conindid = i.indexrelid AND con.contype IN ('p','u','x')\nWHERE i.indrelid = {oid}\nORDER BY i.indisprimary DESC, c2.relname"
        ),
    )
    .await?;
    if idx.row_count() > 0 {
        out.push_str("\nIndexes:");
        for r in 0..idx.row_count() {
            let def = cell(&idx, r, 3);
            let using = def.split_once(" USING ").map_or(def.as_str(), |(_, u)| u).to_string();
            let body = match cell(&idx, r, 4).as_str() {
                "p" => format!("PRIMARY KEY, {using}"),
                "u" => format!("UNIQUE CONSTRAINT, {using}"),
                "x" => cell(&idx, r, 5),
                _ if is_true(&cell(&idx, r, 2)) => format!("UNIQUE, {using}"),
                _ => using,
            };
            let invalid = if is_true(&cell(&idx, r, 6)) { "" } else { " INVALID" };
            out.push_str(&format!("\n    \"{}\" {body}{invalid}", cell(&idx, r, 0)));
        }
    }
    for (contype, heading) in [("c", "Check constraints:"), ("f", "Foreign-key constraints:")] {
        let rs = rows(
            s,
            &format!("SELECT conname, pg_catalog.pg_get_constraintdef(oid, true) FROM pg_catalog.pg_constraint WHERE conrelid = {oid} AND contype = '{contype}' ORDER BY 1"),
        )
        .await?;
        if rs.row_count() > 0 {
            out.push('\n');
            out.push_str(heading);
            for r in 0..rs.row_count() {
                out.push_str(&format!("\n    \"{}\" {}", cell(&rs, r, 0), cell(&rs, r, 1)));
            }
        }
    }
    let refs = rows(
        s,
        &format!(
            "SELECT conrelid::pg_catalog.regclass::pg_catalog.text, conname, pg_catalog.pg_get_constraintdef(oid, true) FROM pg_catalog.pg_constraint WHERE confrelid = {oid} AND contype = 'f' ORDER BY 1, 2"
        ),
    )
    .await?;
    if refs.row_count() > 0 {
        out.push_str("\nReferenced by:");
        for r in 0..refs.row_count() {
            out.push_str(&format!("\n    TABLE \"{}\" CONSTRAINT \"{}\" {}", cell(&refs, r, 0), cell(&refs, r, 1), cell(&refs, r, 2)));
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Oracle
// ---------------------------------------------------------------------------

/// `[schema.]name` as Oracle stores it: (owner expression, name literal).
fn ora_name(name: &str) -> (String, String) {
    let norm = |p: &str| match p.strip_prefix('"').and_then(|p| p.strip_suffix('"')) {
        Some(q) => q.to_string(),
        None => p.to_ascii_uppercase(),
    };
    let name = name.split('@').next().unwrap_or(name);
    match name.split_once('.') {
        Some((o, n)) => (lit(&norm(o)), lit(&norm(n))),
        None => ("SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA')".into(), lit(&norm(name))),
    }
}

/// SQL*Plus's DESCRIBE of an object that doesn't exist.
pub(crate) fn ora_not_found(name: &str) -> String {
    format!("ERROR:\nORA-04043: object {} does not exist", name.to_ascii_uppercase())
}

async fn ora_describe(s: &Arc<UserSession>, name: &str) -> Result<String> {
    let (mut owner, mut obj) = ora_name(name);
    let columns = |owner: &str, obj: &str| {
        format!(
            "SELECT column_name, nullable, data_type, data_length, data_precision, data_scale, char_used, char_length\nFROM all_tab_columns WHERE owner = {owner} AND table_name = {obj} ORDER BY column_id"
        )
    };
    let mut rs = rows(s, &columns(&owner, &obj)).await?;
    if rs.row_count() == 0 {
        // A synonym: the user's own, then a public one.
        let syn = rows(
            s,
            &format!(
                "SELECT table_owner, table_name FROM all_synonyms WHERE synonym_name = {obj} AND owner IN ({owner}, 'PUBLIC') ORDER BY CASE owner WHEN 'PUBLIC' THEN 1 ELSE 0 END"
            ),
        )
        .await?;
        if syn.row_count() > 0 {
            owner = lit(&cell(&syn, 0, 0));
            obj = lit(&cell(&syn, 0, 1));
            rs = rows(s, &columns(&owner, &obj)).await?;
        }
    }
    if rs.row_count() == 0 {
        let kind = rows(s, &format!("SELECT object_type FROM all_objects WHERE owner = {owner} AND object_name = {obj} AND ROWNUM = 1")).await?;
        if kind.row_count() > 0 {
            return Ok(format!("DESCRIBE of a {} isn't supported in Jnana's terminal yet", cell(&kind, 0, 0).to_ascii_lowercase()));
        }
        // A failure, as SQL*Plus counts it: the block gets the error mark.
        bail!(ora_not_found(name));
    }
    let mut lines: Vec<(String, String, String)> = Vec::new();
    for r in 0..rs.row_count() {
        let t = cell(&rs, r, 2);
        let len = cell(&rs, r, 3);
        let (p, sc) = (cell(&rs, r, 4), cell(&rs, r, 5));
        let ty = match t.as_str() {
            "VARCHAR2" | "NVARCHAR2" | "CHAR" | "NCHAR" => {
                if cell(&rs, r, 6) == "C" && t.starts_with('V') || cell(&rs, r, 6) == "C" && t == "CHAR" {
                    format!("{t}({} CHAR)", cell(&rs, r, 7))
                } else if t.starts_with('N') {
                    format!("{t}({})", cell(&rs, r, 7))
                } else {
                    format!("{t}({len})")
                }
            }
            "NUMBER" => match (p.as_str(), sc.as_str()) {
                ("", "") => "NUMBER".into(),
                ("", "0") => "NUMBER(38)".into(),
                (p, "0") => format!("NUMBER({p})"),
                (p, s) => format!("NUMBER({p},{s})"),
            },
            "FLOAT" => format!("FLOAT({p})"),
            "RAW" => format!("RAW({len})"),
            other => other.to_string(),
        };
        let null = if cell(&rs, r, 1) == "N" { "NOT NULL" } else { "" };
        lines.push((cell(&rs, r, 0), null.to_string(), ty));
    }
    let nw = lines.iter().map(|l| scan::width(&l.0)).max().unwrap_or(4).max(19);
    let tw = lines.iter().map(|l| scan::width(&l.2)).max().unwrap_or(4).max(4);
    let mut out = vec![format!(" {} Null?    Type", scan::pad_right("Name", nw)), format!(" {} -------- {}", "-".repeat(nw), "-".repeat(tw))];
    for (n, null, ty) in lines {
        out.push(format!(" {} {} {ty}", scan::pad_right(&n, nw), scan::pad_right(&null, 8)));
    }
    Ok(out.join("\n"))
}

async fn ora_errors(s: &Arc<UserSession>, object: Option<&(String, String)>) -> Result<String> {
    let Some((kind, name)) = object else { return Ok("No errors.".into()) };
    let (owner, obj) = ora_name(name);
    let rs = rows(
        s,
        &format!(
            "SELECT TO_CHAR(line) || '/' || TO_CHAR(position), text FROM all_errors WHERE owner = {owner} AND name = {obj} AND type = {} ORDER BY sequence",
            lit(kind)
        ),
    )
    .await?;
    if rs.row_count() == 0 {
        return Ok("No errors.".into());
    }
    let mut out = vec![format!("Errors for {kind} {}:", name.to_ascii_uppercase()), String::new(), "LINE/COL ERROR".into(), format!("-------- {}", "-".repeat(65))];
    for r in 0..rs.row_count() {
        let text = cell(&rs, r, 1);
        let mut lines = text.trim_end().lines();
        out.push(format!("{} {}", scan::pad_right(&cell(&rs, r, 0), 8), lines.next().unwrap_or("")));
        for l in lines {
            out.push(format!("{}{l}", " ".repeat(9)));
        }
    }
    Ok(out.join("\n"))
}

// ---------------------------------------------------------------------------
// MySQL
// ---------------------------------------------------------------------------

fn my_uptime(secs: u64) -> String {
    let (d, h, m, s) = (secs / 86400, (secs / 3600) % 24, (secs / 60) % 60, secs % 60);
    let mut out = String::new();
    if d > 0 {
        out.push_str(&format!("{d} day{} ", if d == 1 { "" } else { "s" }));
    }
    if d > 0 || h > 0 {
        out.push_str(&format!("{h} hour{} ", if h == 1 { "" } else { "s" }));
    }
    if d > 0 || h > 0 || m > 0 {
        out.push_str(&format!("{m} min "));
    }
    out.push_str(&format!("{s} sec"));
    out
}

async fn my_status(s: &Arc<UserSession>) -> Result<String> {
    let rs = rows(
        s,
        "SELECT CONNECTION_ID(), DATABASE(), CURRENT_USER(), VERSION(), @@version_comment, @@protocol_version, @@character_set_server, @@character_set_database, @@character_set_client, @@character_set_connection, @@port",
    )
    .await?;
    let v = |i: usize| cell(&rs, 0, i);
    let ssl = rows(s, "SHOW SESSION STATUS LIKE 'Ssl_cipher'").await.ok().map(|r| cell(&r, 0, 1)).unwrap_or_default();
    let stats = rows(
        s,
        "SHOW GLOBAL STATUS WHERE Variable_name IN ('Uptime', 'Threads_connected', 'Questions', 'Slow_queries', 'Opened_tables', 'Open_tables')",
    )
    .await
    .ok();
    let stat = |name: &str| -> Option<String> {
        let r = stats.as_ref()?;
        (0..r.row_count()).find(|&i| cell(r, i, 0).eq_ignore_ascii_case(name)).map(|i| cell(r, i, 1))
    };
    let version = v(3);
    let server = if version.to_ascii_lowercase().contains("mariadb") { "MariaDB" } else { "MySQL" };
    let line = |k: &str, val: &str| format!("{}{val}", scan::pad_right(k, 24));
    let host = s.shared.profile.host.clone();
    let mut out = vec![
        "--------------".to_string(),
        line("Connection id:", &v(0)),
        line("Current database:", &v(1)),
        line("Current user:", &v(2)),
        line("SSL:", &if ssl.is_empty() { "Not in use".to_string() } else { format!("Cipher in use is {ssl}") }),
        line("Server:", server),
        line("Server version:", &format!("{version} {}", v(4)).trim().to_string()),
        line("Protocol version:", &v(5)),
        line("Connection:", &format!("{host} via TCP/IP")),
        line("Server characterset:", &v(6)),
        line("Db     characterset:", &v(7)),
        line("Client characterset:", &v(8)),
        line("Conn.  characterset:", &v(9)),
        line("TCP port:", &v(10)),
    ];
    if let Some(up) = stat("Uptime").and_then(|u| u.parse::<u64>().ok()) {
        out.push(line("Uptime:", &my_uptime(up)));
        let q: f64 = stat("Questions").and_then(|q| q.parse().ok()).unwrap_or(0.0);
        out.push(String::new());
        out.push(format!(
            "Threads: {}  Questions: {}  Slow queries: {}  Opens: {}  Open tables: {}  Queries per second avg: {:.3}",
            stat("Threads_connected").unwrap_or_default(),
            stat("Questions").unwrap_or_default(),
            stat("Slow_queries").unwrap_or_default(),
            stat("Opened_tables").unwrap_or_default(),
            stat("Open_tables").unwrap_or_default(),
            if up > 0 { q / up as f64 } else { 0.0 }
        ));
    }
    out.push("--------------".into());
    Ok(out.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn psql_patterns_become_anchored_regexes() {
        assert_eq!(pg_pattern("nfs.*"), (Some("^(nfs)$".into()), "^(.*)$".into()));
        assert_eq!(pg_pattern("Orders"), (None, "^(orders)$".into()));
        assert_eq!(pg_pattern("\"Mixed\"Case"), (None, "^(Mixedcase)$".into()));
        assert_eq!(pg_pattern("ord?rs"), (None, "^(ord.rs)$".into()));
        assert_eq!(pg_pattern("a$b"), (None, "^(a\\$b)$".into()));
    }

    #[test]
    fn oracle_names_and_mysql_uptime() {
        assert_eq!(ora_name("nfs_ops.batch"), ("'NFS_OPS'".into(), "'BATCH'".into()));
        assert_eq!(ora_name("\"Mixed\"").1, "'Mixed'");
        assert_eq!(my_uptime(3723), "1 hour 2 min 3 sec");
        assert_eq!(my_uptime(59), "59 sec");
    }
}
