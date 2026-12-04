//! Results as each engine's client prints them: psql (aligned, unaligned,
//! csv; `\x`), the mysql client (tables, `\G`), SQL*Plus (columns, LINESIZE,
//! PAGESIZE, COLUMN … FORMAT, FEEDBACK; SQLcl `SQLFORMAT csv`).

use std::collections::BTreeMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::data::{DataFormat, Header, write_records};
use super::scan;
use crate::{Engine, Outcome, ResultSet, StatementResult, ValueKind};

/// psql `\x`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Expanded {
    Off,
    On,
    /// Vertical when the table is wider than the terminal.
    Auto,
}

/// psql `\pset format`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PgFormat {
    Aligned,
    Unaligned,
    Csv,
}

/// SQLcl `SET SQLFORMAT`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SqlFormat {
    Default,
    Csv,
    /// SQLcl's terminal format: every column (numbers too) as wide as its
    /// data and heading, never wrapped at LINESIZE.
    Ansiconsole,
}

/// psql `\pset linestyle`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LineStyle {
    Ascii,
    /// Box-drawing rules (`─│┼`), `↵` for a value's line break.
    Unicode,
}

/// SQL*Plus `COLUMN name …`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColumnFormat {
    /// `FORMAT a20` / `FORMAT 999,999.99`, as typed (upper case).
    pub format: Option<String>,
    pub heading: Option<String>,
    pub null: Option<String>,
}

/// The client's display settings (serde: kept with the terminal, see
/// [`super::ConsoleState`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    // psql
    pub expanded: Expanded,
    pub timing: bool,
    pub border: u8,
    /// psql `\pset null`; SQL*Plus `SET NULL`.
    pub null: String,
    pub format: PgFormat,
    pub fieldsep: String,
    pub tuples_only: bool,
    pub footer: bool,
    pub title: Option<String>,
    pub linestyle: LineStyle,
    // SQL*Plus
    /// `SET HEADING`.
    pub heading: bool,
    /// `ALTER SESSION SET NLS_DATE_FORMAT` / `NLS_TIMESTAMP_FORMAT` the
    /// terminal sent (empty: the server's).
    pub nls_date_format: String,
    pub nls_timestamp_format: String,
    /// `NLS_TIMESTAMP_TZ_FORMAT` (TIMESTAMP WITH TIME ZONE); a terminal
    /// opened with Jnana's formats sets it to the timestamp format plus
    /// `TZH:TZM`.
    pub nls_timestamp_tz_format: String,
    // mysql client startup options
    /// `--vertical`: every result as `\G` prints it.
    pub vertical: bool,
    /// `--auto-vertical-output`: vertical when the table is wider than the
    /// terminal.
    pub auto_vertical: bool,
    /// `--binary-as-hex` (Jnana's drivers show binary values as hex).
    pub binary_as_hex: bool,
    /// `--abort-source-on-error`: a failed statement stops the script.
    pub abort_source_on_error: bool,
    pub linesize: usize,
    pub pagesize: usize,
    /// Show "n rows selected." from this many rows (`SET FEEDBACK n`);
    /// `None`: off.
    pub feedback: Option<usize>,
    pub numwidth: usize,
    pub serveroutput: bool,
    pub verify: bool,
    /// The substitution character (`SET DEFINE`); `None`: off.
    pub define: Option<char>,
    pub sqlformat: SqlFormat,
    /// `COLUMN` settings, by upper-case column name.
    pub columns: BTreeMap<String, ColumnFormat>,
    /// The terminal's width in characters, when known.
    #[serde(skip)]
    pub width: Option<usize>,
}

impl Default for Settings {
    /// psql's (only a field missing from a saved terminal's settings uses it).
    fn default() -> Self {
        Self::new(Engine::Postgres)
    }
}

impl Settings {
    pub fn new(engine: Engine) -> Self {
        Self {
            expanded: Expanded::Off,
            // SQL*Plus and psql start with timing off; the mysql client
            // always prints it.
            timing: false,
            border: 1,
            null: String::new(),
            format: PgFormat::Aligned,
            fieldsep: "|".into(),
            tuples_only: false,
            footer: true,
            title: None,
            linestyle: LineStyle::Ascii,
            heading: true,
            nls_date_format: String::new(),
            nls_timestamp_format: String::new(),
            nls_timestamp_tz_format: String::new(),
            vertical: false,
            auto_vertical: false,
            binary_as_hex: true,
            abort_source_on_error: false,
            // SQLcl in a terminal, not SQL*Plus's 80 and 14: the terminal
            // scrolls sideways and never wraps, so one line per row and
            // the headings once (SET LINESIZE / PAGESIZE still change them).
            linesize: 32767,
            pagesize: 50000,
            feedback: Some(1),
            numwidth: 10,
            serveroutput: false,
            verify: true,
            define: (engine == Engine::Oracle).then_some('&'),
            sqlformat: SqlFormat::Default,
            columns: BTreeMap::new(),
            width: None,
        }
    }
}

/// The console's settings, detached from it (for [`super::describe`]).
#[derive(Debug, Clone)]
pub struct Formatter {
    pub(crate) engine: Engine,
    pub(crate) mariadb: bool,
    pub(crate) settings: Settings,
}

/// A table to print: headers, rows (`None`: NULL), right-aligned columns.
pub(crate) struct Table<'a> {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<Option<&'a str>>>,
    pub right: Vec<bool>,
}

impl<'a> Table<'a> {
    pub fn of(rs: &'a ResultSet) -> Self {
        Self {
            headers: rs.columns.iter().map(|c| c.name.clone()).collect(),
            rows: (0..rs.row_count()).map(|r| rs.row(r).iter().map(|c| c.as_deref()).collect()).collect(),
            right: rs.columns.iter().map(|c| c.kind.right_aligned()).collect(),
        }
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

impl Formatter {
    pub fn engine(&self) -> Engine {
        self.engine
    }

    /// See [`super::Console::format`].
    pub fn format(&self, r: &StatementResult, expanded: bool) -> String {
        let out = match self.engine {
            Engine::Postgres => self.pg(r, expanded),
            Engine::MySql => self.my(r, expanded),
            Engine::Oracle => self.ora(r),
        };
        scan::trim_lines(&out)
    }

    /// See [`super::Console::copied`].
    pub fn copied(&self, rows: u64, elapsed: Duration) -> String {
        match self.engine {
            Engine::Postgres => format!("COPY {rows}"),
            Engine::MySql => format!(
                "Query OK, {} affected {}\nRecords: {rows}  Deleted: 0  Skipped: 0  Warnings: 0",
                plural(rows as usize, "row", "rows"),
                self.my_time(elapsed)
            ),
            Engine::Oracle => format!("#INFO Number of rows processed: {rows}\n#INFO Number of rows in error: 0\nSUCCESS: Processed without errors"),
        }
    }

    fn truncated_note(rs: &ResultSet) -> Option<String> {
        rs.truncated.then(|| format!("Showing the first {} rows; the rest stayed on the server.", rs.row_count()))
    }

    // -- PostgreSQL ---------------------------------------------------------

    fn pg(&self, r: &StatementResult, force_expanded: bool) -> String {
        let mut out = match &r.outcome {
            Outcome::Rows(rs) => {
                let mut s = self.pg_rows(&Table::of(rs), self.settings.title.as_deref(), force_expanded);
                if let Some(n) = Self::truncated_note(rs) {
                    s.push('\n');
                    s.push_str(&n);
                }
                s
            }
            Outcome::Affected(n) => pg_tag(&r.sql, *n),
            Outcome::Error(e) | Outcome::Unknown(e) => pg_error(e, &r.sql),
        };
        if self.settings.timing {
            out.push_str(&format!("\nTime: {}", pg_time(r.elapsed)));
        }
        out
    }

    /// A result as psql prints it with the current `\pset`.
    pub(crate) fn pg_rows(&self, t: &Table, title: Option<&str>, force_expanded: bool) -> String {
        let s = &self.settings;
        match s.format {
            PgFormat::Csv => return self.pg_csv(t),
            PgFormat::Unaligned => return self.pg_unaligned(t, title),
            PgFormat::Aligned => {}
        }
        let expanded = force_expanded
            || s.expanded == Expanded::On
            || (s.expanded == Expanded::Auto && s.width.is_some_and(|w| pg_total_width(&self.widths(t), s.border) > w));
        if expanded {
            return self.pg_expanded(t, title);
        }
        self.pg_aligned(t, title)
    }

    fn cell<'s>(&'s self, v: Option<&'s str>) -> &'s str {
        v.unwrap_or(&self.settings.null)
    }

    fn widths(&self, t: &Table) -> Vec<usize> {
        let mut w: Vec<usize> = t.headers.iter().map(|h| scan::width(h)).collect();
        for row in &t.rows {
            for (j, v) in row.iter().enumerate() {
                for l in self.cell(*v).split('\n') {
                    w[j] = w[j].max(scan::width(l));
                }
            }
        }
        w
    }

    fn pg_aligned(&self, t: &Table, title: Option<&str>) -> String {
        let s = &self.settings;
        let border = s.border.min(2);
        let w = self.widths(t);
        let n = w.len();
        let mut out: Vec<String> = Vec::new();
        let total = pg_total_width(&w, border);
        if let Some(title) = title
            && !s.tuples_only
        {
            let tw = scan::width(title);
            out.push(if tw >= total { title.to_string() } else { format!("{}{title}", " ".repeat((total - tw) / 2)) });
        }
        let unicode = s.linestyle == LineStyle::Unicode;
        let (hr, vr, nl) = if unicode { ("─", '│', '↵') } else { ("-", '|', '+') };
        // pos: 0 top, 1 under the headings, 2 bottom.
        let rule = |pos: usize| -> String {
            let parts: Vec<String> = w.iter().map(|x| hr.repeat(*x)).collect();
            let (l, m, r) = match (unicode, pos) {
                (false, _) => ("+-", "-+-", "-+"),
                (true, 0) => ("┌─", "─┬─", "─┐"),
                (true, 1) => ("├─", "─┼─", "─┤"),
                (true, _) => ("└─", "─┴─", "─┘"),
            };
            match border {
                0 => parts.join(" "),
                1 => format!("{hr}{}{hr}", parts.join(m)),
                _ => format!("{l}{}{r}", parts.join(m)),
            }
        };
        // One line of a row: segments with their continuation marks.
        let line = |cells: &[(String, bool)]| -> String {
            let mut l = String::new();
            for (j, (text, more)) in cells.iter().enumerate() {
                let mark = if *more { nl } else { ' ' };
                match border {
                    0 => {
                        l.push_str(text);
                        if j + 1 < n || *more {
                            l.push(mark);
                        }
                    }
                    1 => {
                        if j > 0 {
                            l.push(vr);
                        }
                        l.push(' ');
                        l.push_str(text);
                        l.push(mark);
                    }
                    _ => {
                        l.push(vr);
                        l.push(' ');
                        l.push_str(text);
                        l.push(mark);
                    }
                }
            }
            if border == 2 {
                l.push(vr);
            }
            l
        };
        if border == 2 {
            out.push(rule(0));
        }
        if !s.tuples_only {
            let head: Vec<(String, bool)> = t
                .headers
                .iter()
                .enumerate()
                .map(|(j, h)| {
                    let left = (w[j].saturating_sub(scan::width(h))) / 2;
                    (scan::pad_right(&format!("{}{h}", " ".repeat(left)), w[j]), false)
                })
                .collect();
            out.push(line(&head));
            out.push(rule(1));
        }
        for row in &t.rows {
            let lines: Vec<Vec<&str>> = row.iter().map(|v| self.cell(*v).split('\n').collect()).collect();
            let height = lines.iter().map(Vec::len).max().unwrap_or(1);
            for k in 0..height {
                let cells: Vec<(String, bool)> = lines
                    .iter()
                    .enumerate()
                    .map(|(j, ls)| {
                        let text = ls.get(k).copied().unwrap_or("");
                        let padded = if t.right[j] { scan::pad_left(text, w[j]) } else { scan::pad_right(text, w[j]) };
                        (padded, k + 1 < ls.len())
                    })
                    .collect();
                out.push(line(&cells));
            }
        }
        if border == 2 {
            out.push(rule(2));
        }
        if s.footer && !s.tuples_only {
            out.push(format!("({})", plural(t.rows.len(), "row", "rows")));
        }
        out.join("\n")
    }

    fn pg_expanded(&self, t: &Table, title: Option<&str>) -> String {
        let s = &self.settings;
        if t.rows.is_empty() {
            return if s.footer && !s.tuples_only { "(0 rows)".into() } else { String::new() };
        }
        let hw = t.headers.iter().map(|h| scan::width(h)).max().unwrap_or(0);
        let dw = t.rows.iter().flat_map(|r| r.iter().flat_map(|v| self.cell(*v).split('\n').map(scan::width))).max().unwrap_or(0);
        let mut out: Vec<String> = Vec::new();
        if let Some(title) = title
            && !s.tuples_only
        {
            out.push(title.to_string());
        }
        for (i, row) in t.rows.iter().enumerate() {
            if s.border == 0 {
                out.push(format!("* Record {}", i + 1));
            } else if !s.tuples_only {
                let line = record_line(i + 1, hw, dw);
                out.push(if s.linestyle == LineStyle::Unicode {
                    // psql: the first record's rule is the top one (┬), later ones the middle (┼).
                    line.replace('-', "─").replace('+', if i == 0 { "┬" } else { "┼" })
                } else {
                    line
                });
            }
            let (vr, nl) = if s.linestyle == LineStyle::Unicode { ("│", "↵") } else { ("|", "+") };
            for (j, v) in row.iter().enumerate() {
                let lines: Vec<&str> = self.cell(*v).split('\n').collect();
                for (k, l) in lines.iter().enumerate() {
                    let name = if k == 0 { scan::pad_right(&t.headers[j], hw) } else { " ".repeat(hw) };
                    let more = if k + 1 < lines.len() { nl } else { "" };
                    if s.border == 0 {
                        out.push(format!("{name} {l}{more}"));
                    } else {
                        out.push(format!("{name} {vr} {l}{more}"));
                    }
                }
            }
        }
        out.join("\n")
    }

    fn pg_unaligned(&self, t: &Table, title: Option<&str>) -> String {
        let s = &self.settings;
        let mut out = Vec::new();
        if let Some(title) = title
            && !s.tuples_only
        {
            out.push(title.to_string());
        }
        if !s.tuples_only {
            out.push(t.headers.join(&s.fieldsep));
        }
        for row in &t.rows {
            out.push(row.iter().map(|v| self.cell(*v)).collect::<Vec<_>>().join(&s.fieldsep));
        }
        if s.footer && !s.tuples_only {
            out.push(format!("({})", plural(t.rows.len(), "row", "rows")));
        }
        out.join("\n")
    }

    fn pg_csv(&self, t: &Table) -> String {
        let f = DataFormat { header: if self.settings.tuples_only { Header::None } else { Header::Skip }, ..DataFormat::csv() };
        let rows: Vec<Vec<Option<String>>> = t.rows.iter().map(|r| r.iter().map(|v| v.map(str::to_string)).collect()).collect();
        write_records(&t.headers, &rows, &f).trim_end_matches('\n').to_string()
    }

    // -- MySQL --------------------------------------------------------------

    fn my_time(&self, d: Duration) -> String {
        if self.mariadb { format!("({:.3} sec)", d.as_secs_f64()) } else { format!("({:.2} sec)", d.as_secs_f64()) }
    }

    fn my(&self, r: &StatementResult, expanded: bool) -> String {
        match &r.outcome {
            Outcome::Rows(rs) => {
                let t = Table::of(rs);
                let n = t.rows.len();
                let mut out = if n == 0 {
                    format!("Empty set {}", self.my_time(r.elapsed))
                } else {
                    let s = &self.settings;
                    let body = if expanded || s.vertical {
                        self.my_vertical(&t)
                    } else {
                        let table = self.my_table(&t);
                        let too_wide = s.auto_vertical && s.width.is_some_and(|w| table.lines().any(|l| scan::width(l) > w));
                        if too_wide { self.my_vertical(&t) } else { table }
                    };
                    format!("{body}\n{} in set {}", plural(n, "row", "rows"), self.my_time(r.elapsed))
                };
                if let Some(note) = Self::truncated_note(rs) {
                    out.push('\n');
                    out.push_str(&note);
                }
                out
            }
            Outcome::Affected(n) => {
                if scan::squash_upper(&r.sql).starts_with("USE ") {
                    "Database changed".into()
                } else {
                    format!("Query OK, {} affected {}", plural(*n as usize, "row", "rows"), self.my_time(r.elapsed))
                }
            }
            Outcome::Error(e) | Outcome::Unknown(e) => e.clone(),
        }
    }

    pub(crate) fn my_table(&self, t: &Table) -> String {
        let cell = |v: Option<&str>| v.unwrap_or("NULL").to_string();
        let mut w: Vec<usize> = t.headers.iter().map(|h| scan::width(h)).collect();
        for row in &t.rows {
            for (j, v) in row.iter().enumerate() {
                w[j] = w[j].max(scan::width(&cell(*v)));
            }
        }
        let rule = format!("+{}+", w.iter().map(|x| "-".repeat(x + 2)).collect::<Vec<_>>().join("+"));
        let mut out = vec![rule.clone()];
        out.push(format!("| {} |", t.headers.iter().enumerate().map(|(j, h)| scan::pad_right(h, w[j])).collect::<Vec<_>>().join(" | ")));
        out.push(rule.clone());
        for row in &t.rows {
            let cells: Vec<String> = row
                .iter()
                .enumerate()
                .map(|(j, v)| if t.right[j] { scan::pad_left(&cell(*v), w[j]) } else { scan::pad_right(&cell(*v), w[j]) })
                .collect();
            out.push(format!("| {} |", cells.join(" | ")));
        }
        out.push(rule);
        out.join("\n")
    }

    fn my_vertical(&self, t: &Table) -> String {
        let hw = t.headers.iter().map(|h| scan::width(h)).max().unwrap_or(0);
        let mut out = Vec::new();
        for (i, row) in t.rows.iter().enumerate() {
            out.push(format!("*************************** {}. row ***************************", i + 1));
            for (j, v) in row.iter().enumerate() {
                out.push(format!("{}: {}", scan::pad_left(&t.headers[j], hw), v.unwrap_or("NULL")));
            }
        }
        out.join("\n")
    }

    // -- SQL*Plus -----------------------------------------------------------

    /// Dates and timestamps in the session's NLS formats, as SQL*Plus
    /// prints them (`None`: no column to change).
    fn ora_datetimes(&self, rs: &ResultSet) -> Option<ResultSet> {
        let s = &self.settings;
        let models: Vec<Option<&str>> = rs
            .columns
            .iter()
            .map(|c| {
                let model = match c.type_name.as_str() {
                    "DATE" => &s.nls_date_format,
                    "TIMESTAMP" | "TIMESTAMP WITH LOCAL TIME ZONE" => &s.nls_timestamp_format,
                    "TIMESTAMP WITH TIME ZONE" => &s.nls_timestamp_tz_format,
                    _ => return None,
                };
                (!model.trim().is_empty()).then_some(model.as_str())
            })
            .collect();
        if models.iter().all(Option::is_none) {
            return None;
        }
        let n = rs.columns.len();
        let cells = rs
            .cells
            .iter()
            .enumerate()
            .map(|(k, v)| match (v, models[k % n]) {
                (Some(v), Some(model)) => Some(super::nls::format(v, model).map_or_else(|| v.clone(), Into::into)),
                _ => v.clone(),
            })
            .collect();
        Some(ResultSet { columns: rs.columns.clone(), cells, truncated: rs.truncated })
    }

    fn ora(&self, r: &StatementResult) -> String {
        let s = &self.settings;
        let mut out = match &r.outcome {
            Outcome::Rows(rs) => {
                let shown = self.ora_datetimes(rs);
                let rs = shown.as_ref().unwrap_or(rs);
                let t = Table::of(rs);
                let n = t.rows.len();
                let mut body = if s.sqlformat == SqlFormat::Csv { self.ora_csv(&t, rs) } else { self.ora_columns(&t) };
                match s.feedback {
                    _ if n == 0 => {
                        if s.feedback.is_some() {
                            body = "no rows selected".into();
                        }
                    }
                    Some(min) if n >= min => body.push_str(&format!("\n\n{} selected.", plural(n, "row", "rows"))),
                    _ => {}
                }
                if let Some(note) = Self::truncated_note(rs) {
                    body.push('\n');
                    body.push_str(&note);
                }
                body
            }
            // Created with compilation errors: the result's note says so
            // ("Warning: Procedure created with compilation errors."), in
            // place of "Procedure created.", as SQL*Plus prints it.
            Outcome::Affected(_) if r.note.as_deref().is_some_and(|n| n.contains(COMPILED_WITH_ERRORS)) => String::new(),
            Outcome::Affected(n) => match s.feedback {
                Some(_) => format!("\n{}", ora_feedback(&r.sql, *n)),
                None => String::new(),
            },
            Outcome::Error(e) | Outcome::Unknown(e) => ora_error(e, &r.sql),
        };
        if s.timing {
            out.push_str(&format!("\nElapsed: {}", ora_time(r.elapsed)));
        }
        out
    }

    fn ora_csv(&self, t: &Table, rs: &ResultSet) -> String {
        let quote = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
        let mut out = vec![t.headers.iter().map(|h| quote(h)).collect::<Vec<_>>().join(",")];
        for row in &t.rows {
            out.push(
                row.iter()
                    .enumerate()
                    .map(|(j, v)| match v {
                        None => String::new(),
                        Some(v) if rs.columns[j].kind == ValueKind::Number => v.to_string(),
                        Some(v) => quote(v),
                    })
                    .collect::<Vec<_>>()
                    .join(","),
            );
        }
        out.join("\n")
    }

    /// SQL*Plus columns: widths by type and COLUMN FORMAT, headings
    /// underlined, rows wrapped at LINESIZE, headings again every PAGESIZE.
    pub(crate) fn ora_columns(&self, t: &Table) -> String {
        let s = &self.settings;
        struct Col {
            heading: String,
            width: usize,
            right: bool,
            number_format: Option<String>,
            null: String,
        }
        let cols: Vec<Col> = t
            .headers
            .iter()
            .enumerate()
            .map(|(j, h)| {
                let cf = s.columns.get(&h.to_ascii_uppercase());
                let heading = cf.and_then(|c| c.heading.clone()).unwrap_or_else(|| h.clone());
                let null = cf.and_then(|c| c.null.clone()).unwrap_or_else(|| s.null.clone());
                let fmt = cf.and_then(|c| c.format.clone());
                let right = t.right[j];
                let (width, number_format) = match fmt {
                    Some(f) if f.starts_with('A') => (f[1..].parse::<usize>().unwrap_or(10).max(1), None),
                    Some(f) if right => (f.len() + 1, Some(f)),
                    _ if right && s.sqlformat == SqlFormat::Ansiconsole => {
                        let data = t.rows.iter().map(|r| r[j].map_or(scan::width(&null), scan::width)).max().unwrap_or(0);
                        (data.max(scan::width(&heading)), None)
                    }
                    _ if right => (s.numwidth.max(scan::width(&heading)), None),
                    _ => {
                        let data = t.rows.iter().map(|r| r[j].map_or(scan::width(&null), scan::width)).max().unwrap_or(0);
                        (data.max(scan::width(&heading)), None)
                    }
                };
                Col { heading, width, right, number_format, null }
            })
            .collect();
        // Columns per line, by LINESIZE.
        let mut groups: Vec<Vec<usize>> = vec![Vec::new()];
        let mut used = 0;
        for (j, c) in cols.iter().enumerate() {
            let need = if used == 0 { c.width } else { used + 1 + c.width };
            if used > 0 && need > s.linesize && s.sqlformat != SqlFormat::Ansiconsole {
                groups.push(Vec::new());
                used = c.width;
            } else {
                used = need;
            }
            groups.last_mut().expect("a group").push(j);
        }
        let render = |j: usize, v: Option<&str>| -> Vec<String> {
            let c = &cols[j];
            match v {
                None => vec![if c.right { scan::pad_left(&c.null, c.width) } else { scan::pad_right(&c.null, c.width) }],
                Some(v) if c.right => {
                    let text = match &c.number_format {
                        Some(f) => number_with_model(v, f, c.width),
                        None => fit_number(v, c.width),
                    };
                    vec![scan::pad_left(&text, c.width)]
                }
                Some(v) => {
                    // Wrapped at the column width.
                    let chars: Vec<char> = v.chars().collect();
                    if chars.is_empty() {
                        return vec![" ".repeat(c.width)];
                    }
                    chars.chunks(c.width.max(1)).map(|ch| scan::pad_right(&ch.iter().collect::<String>(), c.width)).collect()
                }
            }
        };
        let heading = |g: &[usize]| -> Vec<String> {
            let h = g
                .iter()
                .map(|&j| {
                    let c = &cols[j];
                    let text: String = if !c.right && scan::width(&c.heading) > c.width { c.heading.chars().take(c.width).collect() } else { c.heading.clone() };
                    if c.right { scan::pad_left(&text, c.width) } else { scan::pad_right(&text, c.width) }
                })
                .collect::<Vec<_>>()
                .join(" ");
            let u = g.iter().map(|&j| "-".repeat(cols[j].width)).collect::<Vec<_>>().join(" ");
            vec![h, u]
        };
        let per_page = if s.pagesize == 0 { usize::MAX } else { (s.pagesize.saturating_sub(2 * groups.len() + 1) / groups.len()).max(1) };
        let mut out: Vec<String> = Vec::new();
        for (p, page) in t.rows.chunks(per_page.min(t.rows.len().max(1))).enumerate() {
            if p > 0 {
                out.push(String::new());
            }
            if s.pagesize > 0 && s.heading {
                // Headings for the first line group, rows follow per group.
                for (gi, g) in groups.iter().enumerate() {
                    if gi > 0 && groups.len() > 1 {
                        // Later groups' headings come under the first's.
                    }
                    out.extend(heading(g));
                }
            }
            for row in page {
                for g in &groups {
                    let cells: Vec<Vec<String>> = g.iter().map(|&j| render(j, row[j])).collect();
                    let height = cells.iter().map(Vec::len).max().unwrap_or(1);
                    for k in 0..height {
                        out.push(
                            g.iter()
                                .enumerate()
                                .map(|(x, &j)| cells[x].get(k).cloned().unwrap_or_else(|| " ".repeat(cols[j].width)))
                                .collect::<Vec<_>>()
                                .join(" "),
                        );
                    }
                }
            }
        }
        out.join("\n")
    }
}

/// psql's `-[ RECORD n ]----+----` line for widths `hw` (names) and `dw`
/// (values).
fn record_line(n: usize, hw: usize, dw: usize) -> String {
    // psql's print_aligned_vertical_line with border 1: the label counts
    // with its leading rule, and what it overhangs is taken from the rules
    // that follow (checked against psql 16).
    let label = format!("[ RECORD {n} ]");
    let mut s = format!("-{label}");
    let (hw, dw) = (hw as i64, dw as i64);
    let mut r = label.len() as i64 + 1;
    for _ in r..hw {
        s.push('-');
    }
    r -= hw;
    for ch in ['-', '+', '-'] {
        if r <= 0 {
            s.push(ch);
        }
        r -= 1;
    }
    for _ in r.max(0)..dw {
        s.push('-');
    }
    s
}

fn pg_total_width(w: &[usize], border: u8) -> usize {
    let n = w.len();
    let base = match border {
        0 => n,
        1 => (n * 3).saturating_sub(1),
        _ => n * 3 + 1,
    };
    base + w.iter().sum::<usize>()
}

/// psql's command tag for a statement that returned no rows.
fn pg_tag(sql: &str, n: u64) -> String {
    let up = scan::squash_upper(sql);
    let words: Vec<&str> = up.split(' ').collect();
    let first = words.first().copied().unwrap_or("");
    match first {
        "INSERT" => format!("INSERT 0 {n}"),
        "UPDATE" | "DELETE" | "MERGE" | "COPY" | "FETCH" | "MOVE" => format!("{first} {n}"),
        "SELECT" | "WITH" | "TABLE" | "VALUES" => format!("SELECT {n}"),
        "END" => "COMMIT".into(),
        "ABORT" => "ROLLBACK".into(),
        "TRUNCATE" => "TRUNCATE TABLE".into(),
        "LOCK" => "LOCK TABLE".into(),
        "START" => "START TRANSACTION".into(),
        "CREATE" | "DROP" | "ALTER" => {
            let mut rest: Vec<&str> = words[1..].to_vec();
            rest.retain(|w| !matches!(*w, "OR" | "REPLACE" | "UNIQUE" | "TEMP" | "TEMPORARY" | "UNLOGGED" | "GLOBAL" | "LOCAL" | "CONCURRENTLY" | "RECURSIVE" | "TRUSTED" | "PROCEDURAL"));
            let obj = match rest.first().copied() {
                Some("MATERIALIZED") | Some("FOREIGN") | Some("EVENT") | Some("TEXT") | Some("ACCESS") | Some("USER") if rest.len() > 1 && !matches!(rest[1], "IF") => {
                    format!("{} {}", rest[0], rest[1])
                }
                Some(o) => o.to_string(),
                None => String::new(),
            };
            format!("{first} {obj}").trim_end().to_string()
        }
        "" => String::new(),
        other => {
            if other == "SET" && words.get(1) == Some(&"TRANSACTION") {
                return "SET".into();
            }
            other.to_string()
        }
    }
}

/// psql's error text: `ERROR:  message`, the `LINE n:` excerpt with a caret
/// where the error names something found in the statement, then DETAIL and
/// HINT.
fn pg_error(e: &str, sql: &str) -> String {
    let mut lines = e.lines();
    let first = lines.next().unwrap_or("");
    // The driver writes "SEVERITY CODE: message".
    let (sev, msg) = match first.split_once(": ") {
        Some((head, msg)) if head.split(' ').count() == 2 && head.chars().next().is_some_and(|c| c.is_ascii_uppercase()) => {
            (head.split(' ').next().unwrap_or("ERROR").to_string(), msg.to_string())
        }
        _ => return e.to_string(),
    };
    let mut out = vec![format!("{sev}:  {msg}")];
    if let Some(pos) = error_position(&msg, sql) {
        out.extend(line_excerpt(sql, pos));
    }
    for l in lines {
        if let Some((k, v)) = l.split_once(": ")
            && matches!(k, "DETAIL" | "HINT" | "CONTEXT" | "QUERY" | "WHERE")
        {
            out.push(format!("{k}:  {v}"));
        } else {
            out.push(l.to_string());
        }
    }
    out.join("\n")
}

/// Where in `sql` the thing a message names (`relation "x"`, `column "y"`)
/// appears first, outside the message's own quotes: a char offset.
fn error_position(msg: &str, sql: &str) -> Option<usize> {
    let start = msg.find('"')? + 1;
    let end = start + msg[start..].find('"')?;
    let name = &msg[start..end];
    if name.is_empty() {
        return None;
    }
    let low = sql.to_lowercase();
    let at = low.find(&name.to_lowercase()).or_else(|| name.rsplit('.').next().and_then(|n| low.find(&n.to_lowercase())))?;
    Some(sql[..at].chars().count())
}

/// psql's `LINE n: …` and caret lines for char offset `pos` of `sql` (the
/// statement as sent, with its `;`).
fn line_excerpt(sql: &str, pos: usize) -> Vec<String> {
    const DISPLAY: usize = 60;
    const RIGHT_CUT: usize = 10;
    let text = format!("{sql};");
    let mut line_no = 1;
    let mut line_start = 0;
    for (i, c) in text.chars().enumerate() {
        if i >= pos {
            break;
        }
        if c == '\n' {
            line_no += 1;
            line_start = i + 1;
        }
    }
    let line: Vec<char> = text.chars().skip(line_start).take_while(|&c| c != '\n').collect();
    let mut col = pos - line_start;
    let (mut begin, mut end) = (0, line.len());
    let mut lead = "";
    let mut trail = "";
    if line.len() > DISPLAY {
        if col + RIGHT_CUT < DISPLAY {
            end = DISPLAY;
            trail = "...";
        } else {
            end = (col + RIGHT_CUT).min(line.len());
            begin = end.saturating_sub(DISPLAY);
            if begin > 0 {
                lead = "...";
                col = col - begin + 3;
            }
            if end < line.len() {
                trail = "...";
            }
        }
    }
    let shown: String = line[begin..end].iter().collect();
    let prefix = format!("LINE {line_no}: ");
    vec![format!("{prefix}{lead}{shown}{trail}"), format!("{}^", " ".repeat(prefix.len() + col))]
}

fn pg_time(d: Duration) -> String {
    let ms = d.as_secs_f64() * 1000.0;
    if ms < 1000.0 {
        return format!("{ms:.3} ms");
    }
    let total = d.as_secs_f64();
    let secs = total % 60.0;
    let mins = (total / 60.0) as u64;
    let extra = if mins < 60 {
        format!("{mins:02}:{secs:06.3}")
    } else if mins < 24 * 60 {
        format!("{:02}:{:02}:{secs:06.3}", mins / 60, mins % 60)
    } else {
        format!("{} d {:02}:{:02}:{secs:06.3}", mins / (24 * 60), (mins / 60) % 24, mins % 60)
    };
    format!("{ms:.3} ms ({extra})")
}

fn ora_time(d: Duration) -> String {
    let cs = d.as_millis() / 10;
    let (h, m, s, c) = (cs / 360_000, (cs / 6000) % 60, (cs / 100) % 60, cs % 100);
    format!("{h:02}:{m:02}:{s:02}.{c:02}")
}

/// SQL*Plus's feedback for a statement without rows.
fn ora_feedback(sql: &str, n: u64) -> String {
    let up = scan::squash_upper(sql);
    let rows = |verb: &str| format!("{} {verb}.", plural(n as usize, "row", "rows"));
    if super::ora::is_plsql(sql) && !up.starts_with("CREATE") {
        return "PL/SQL procedure successfully completed.".into();
    }
    let words: Vec<&str> = up.split(' ').collect();
    let first = words.first().copied().unwrap_or("");
    match first {
        "INSERT" => rows("created"),
        "UPDATE" => rows("updated"),
        "DELETE" => rows("deleted"),
        "MERGE" => rows("merged"),
        "COMMIT" => "Commit complete.".into(),
        "ROLLBACK" => "Rollback complete.".into(),
        "SAVEPOINT" => "Savepoint created.".into(),
        "CALL" => "Call completed.".into(),
        "GRANT" => "Grant succeeded.".into(),
        "REVOKE" => "Revoke succeeded.".into(),
        "TRUNCATE" => "Table truncated.".into(),
        "LOCK" => "Table(s) Locked.".into(),
        "COMMENT" => "Comment created.".into(),
        "RENAME" => "Table renamed.".into(),
        "ANALYZE" => "Table analyzed.".into(),
        "PURGE" => "Recyclebin purged.".into(),
        "FLASHBACK" => "Flashback complete.".into(),
        "AUDIT" => "Audit succeeded.".into(),
        "NOAUDIT" => "Noaudit succeeded.".into(),
        "SET" if words.get(1) == Some(&"ROLE") => "Role set.".into(),
        "SET" => "Transaction set.".into(),
        "ALTER" if words.get(1) == Some(&"SESSION") => "Session altered.".into(),
        "ALTER" if words.get(1) == Some(&"SYSTEM") => "System altered.".into(),
        "CREATE" | "ALTER" | "DROP" => {
            let mut rest: Vec<&str> = words[1..].to_vec();
            rest.retain(|w| !matches!(*w, "OR" | "REPLACE" | "UNIQUE" | "BITMAP" | "GLOBAL" | "PRIVATE" | "TEMPORARY" | "EDITIONABLE" | "NONEDITIONABLE" | "PUBLIC" | "FORCE" | "NOFORCE"));
            let obj = match (rest.first().copied(), rest.get(1).copied()) {
                (Some("PACKAGE" | "TYPE"), Some("BODY")) => format!("{} body", rest[0]),
                (Some("MATERIALIZED"), Some("VIEW")) => "MATERIALIZED VIEW".into(),
                (Some("DATABASE"), Some("LINK")) => "DATABASE LINK".into(),
                (Some(o), _) => o.to_string(),
                _ => "Statement".into(),
            };
            let verb = match first {
                "CREATE" => "created",
                "ALTER" => "altered",
                _ => "dropped",
            };
            let mut obj = obj.to_ascii_lowercase();
            if let Some(f) = obj.get(..1) {
                obj = f.to_ascii_uppercase() + &obj[1..];
            }
            format!("{obj} {verb}.")
        }
        _ => "Statement processed.".into(),
    }
}

/// The end of the note on a PL/SQL unit created with compilation errors.
pub(crate) const COMPILED_WITH_ERRORS: &str = "created with compilation errors.";

/// "Warning: Procedure created with compilation errors." for the unit
/// `sql` creates (`None`: it creates none).
pub(crate) fn compiled_with_errors(sql: &str) -> Option<String> {
    let (kind, _) = super::ora::created_unit(sql)?;
    let mut k = kind.to_ascii_lowercase();
    if let Some(f) = k.get(..1) {
        k = f.to_ascii_uppercase() + &k[1..];
    }
    Some(format!("Warning: {k} {COMPILED_WITH_ERRORS}"))
}

/// SQL*Plus's error text.
fn ora_error(e: &str, sql: &str) -> String {
    if e.contains("ORA-24344")
        && let Some((kind, _)) = super::ora::created_unit(sql)
    {
        let mut k = kind.to_ascii_lowercase();
        if let Some(f) = k.get(..1) {
            k = f.to_ascii_uppercase() + &k[1..];
        }
        return format!("\nWarning: {k} created with compilation errors.");
    }
    if !e.starts_with("ORA-") && !e.starts_with("SP2-") {
        return e.to_string();
    }
    if sql.lines().count() <= 1 { format!("ERROR at line 1:\n{e}") } else { format!("ERROR:\n{e}") }
}

/// A number in a column of `width` (NUMWIDTH): as is when it fits, else in
/// scientific notation, else `#`s.
fn fit_number(v: &str, width: usize) -> String {
    if v.chars().count() <= width {
        return v.to_string();
    }
    let Ok(x) = v.trim().parse::<f64>() else { return "#".repeat(width) };
    // d.dddE+nn: mantissa digits left for the width.
    let digits = width.saturating_sub(6 + usize::from(x < 0.0));
    let s = format!("{:.*e}", digits, x);
    let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
    let exp: i32 = e.parse().unwrap_or(0);
    let out = format!("{m}E{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs());
    if out.chars().count() <= width { out } else { "#".repeat(width) }
}

/// A number with a SQL*Plus format model: `9`, `0`, `,`, `.`, `$`.
fn number_with_model(v: &str, model: &str, width: usize) -> String {
    let Ok(x) = v.trim().parse::<f64>() else { return v.to_string() };
    let dollar = model.contains('$');
    let m = model.replace('$', "");
    let (int_m, dec_m) = m.split_once('.').unwrap_or((&m, ""));
    let decimals = dec_m.chars().filter(|c| *c == '9' || *c == '0').count();
    let int_digits = int_m.chars().filter(|c| *c == '9' || *c == '0').count();
    let zero_pad = int_m.trim_start_matches(',').starts_with('0');
    let s = format!("{:.*}", decimals, x.abs());
    let (ip, dp) = s.split_once('.').unwrap_or((&s, ""));
    let mut ip = ip.to_string();
    if ip == "0" && int_digits > 0 && !zero_pad && decimals > 0 {
        ip.clear();
    }
    if ip.len() > int_digits {
        return "#".repeat(width);
    }
    if zero_pad {
        ip = format!("{ip:0>int_digits$}");
    }
    if int_m.contains(',') {
        let chars: Vec<char> = ip.chars().collect();
        let mut g = String::new();
        for (i, c) in chars.iter().enumerate() {
            if i > 0 && (chars.len() - i) % 3 == 0 {
                g.push(',');
            }
            g.push(*c);
        }
        ip = g;
    }
    let mut out = String::new();
    if x < 0.0 {
        out.push('-');
    }
    if dollar {
        out.push('$');
    }
    out.push_str(&ip);
    if decimals > 0 {
        out.push('.');
        out.push_str(dp);
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{Column, ResultSet};

    pub(crate) fn rs(cols: &[(&str, &str)], rows: &[&[Option<&str>]]) -> ResultSet {
        ResultSet {
            columns: cols.iter().map(|(n, t)| Column::new(*n, *t)).collect(),
            cells: rows.iter().flat_map(|r| r.iter().map(|c| c.map(Into::into))).collect(),
            truncated: false,
        }
    }

    fn result(sql: &str, outcome: Outcome, ms: u64) -> StatementResult {
        StatementResult {
            sql: sql.into(),
            outcome,
            elapsed: Duration::from_micros(ms),
            error_kind: None,
            note: None,
            kind: crate::engine::StatementKind::Read,
        }
    }

    fn fmt(engine: Engine) -> Formatter {
        Formatter { engine, mariadb: true, settings: Settings::new(engine) }
    }

    #[test]
    fn psql_aligned_with_title_footer_and_timing() {
        let mut f = fmt(Engine::Postgres);
        let r = rs(&[("network", "text"), ("count", "int8"), ("sum", "numeric")], &[
            &[Some("RuPay"), Some("2841"), Some("8812450.00")],
            &[Some("Visa"), Some("1203"), Some("4410920.50")],
            &[Some("Mastercard"), Some("977"), Some("3307114.25")],
        ]);
        f.settings.timing = true;
        let out = f.format(&result("SELECT …", Outcome::Rows(r), 38412), false);
        assert_eq!(
            out,
            "  network   | count |    sum\n------------+-------+------------\n RuPay      |  2841 | 8812450.00\n Visa       |  1203 | 4410920.50\n Mastercard |   977 | 3307114.25\n(3 rows)\nTime: 38.412 ms"
        );
        let t = rs(&[("Schema", "name"), ("Name", "name")], &[&[Some("nfs"), Some("nfs_cbk_raise_log")]]);
        let out = f.pg_rows(&Table::of(&t), Some("List of relations"), false);
        // Centred over the table's 28 columns, as psql 16 prints it.
        assert_eq!(out.lines().next(), Some("     List of relations"));
    }

    #[test]
    fn psql_expanded_record_line() {
        let f = fmt(Engine::Postgres);
        let r = rs(&[("id", "int4"), ("batch_date", "date"), ("settled_at", "timestamptz")], &[&[
            Some("3104"),
            Some("2026-12-03"),
            Some("2026-12-04 06:12:44+05:30"),
        ]]);
        let out = f.format(&result("SELECT …", Outcome::Rows(r), 0), true);
        // Exactly psql 16's lines for the same rows.
        assert_eq!(out, "-[ RECORD 1 ]-------------------------\nid         | 3104\nbatch_date | 2026-12-03\nsettled_at | 2026-12-04 06:12:44+05:30");
        assert_eq!(record_line(1, 20, 3), "-[ RECORD 1 ]--------+----");
        assert_eq!(record_line(1, 6, 3), "-[ RECORD 1 ]", "the label overhangs both columns");
    }

    #[test]
    fn psql_tags_and_errors() {
        let f = fmt(Engine::Postgres);
        assert_eq!(f.format(&result("UPDATE t SET a = 1", Outcome::Affected(42), 0), false), "UPDATE 42");
        assert_eq!(f.format(&result("insert into t values (1)", Outcome::Affected(1), 0), false), "INSERT 0 1");
        assert_eq!(f.format(&result("CREATE TABLE t (a int)", Outcome::Affected(0), 0), false), "CREATE TABLE");
        assert_eq!(f.format(&result("BEGIN", Outcome::Affected(0), 0), false), "BEGIN");
        let e = f.format(&result("SELECT * FROM nfs.disputes", Outcome::Error("ERROR 42P01: relation \"nfs.disputes\" does not exist".into()), 0), false);
        assert_eq!(e, "ERROR:  relation \"nfs.disputes\" does not exist\nLINE 1: SELECT * FROM nfs.disputes;\n                      ^");
        let e = f.format(
            &result(
                "UPDATE nfs.nfs_recon_exception_queue SET reviewd_by = 'mk' WHERE id = 88120",
                Outcome::Error("ERROR 42703: column \"reviewd_by\" of relation \"nfs_recon_exception_queue\" does not exist".into()),
                0,
            ),
            false,
        );
        assert_eq!(
            e,
            "ERROR:  column \"reviewd_by\" of relation \"nfs_recon_exception_queue\" does not exist\nLINE 1: UPDATE nfs.nfs_recon_exception_queue SET reviewd_by = 'mk' W...\n                                                 ^"
        );
    }

    #[test]
    fn mysql_tables_vertical_and_ok() {
        let f = fmt(Engine::MySql);
        let r = rs(&[("Tables_in_shop", "VARCHAR")], &[&[Some("customers")], &[Some("orders")]]);
        assert_eq!(
            f.format(&result("SHOW TABLES", Outcome::Rows(r), 1000), false),
            "+----------------+\n| Tables_in_shop |\n+----------------+\n| customers      |\n| orders         |\n+----------------+\n2 rows in set (0.001 sec)"
        );
        let r = rs(&[("id", "INT"), ("customer_id", "INT")], &[&[Some("1042"), Some("88")]]);
        assert_eq!(
            f.format(&result("SELECT", Outcome::Rows(r), 3000), true),
            "*************************** 1. row ***************************\n         id: 1042\ncustomer_id: 88\n1 row in set (0.003 sec)"
        );
        assert_eq!(f.format(&result("use shop", Outcome::Affected(0), 0), false), "Database changed");
        assert_eq!(f.format(&result("DELETE FROM t", Outcome::Affected(1), 3000), false), "Query OK, 1 row affected (0.003 sec)");
        assert_eq!(f.format(&result("SHOW WARNINGS", Outcome::Rows(rs(&[("Level", "VARCHAR")], &[])), 0), false), "Empty set (0.000 sec)");
    }

    #[test]
    fn sqlplus_columns_and_feedback() {
        let f = fmt(Engine::Oracle);
        let r = rs(&[("MONTH", "VARCHAR2"), ("BATCHES", "NUMBER"), ("AMOUNT", "NUMBER")], &[
            &[Some("2026-12"), Some("3"), Some("153865232")],
            &[Some("2026-11"), Some("30"), Some("1504410921")],
        ]);
        assert_eq!(
            f.format(&result("SELECT …", Outcome::Rows(r), 0), false),
            "MONTH      BATCHES     AMOUNT\n------- ---------- ----------\n2026-12          3  153865232\n2026-11         30 1504410921\n\n2 rows selected."
        );
        assert_eq!(f.format(&result("BEGIN NULL; END;", Outcome::Affected(0), 0), false), "\nPL/SQL procedure successfully completed.");
        assert_eq!(f.format(&result("update t set a = 1", Outcome::Affected(42), 0), false), "\n42 rows updated.");
        assert_eq!(f.format(&result("CREATE TABLE t (a NUMBER)", Outcome::Affected(0), 0), false), "\nTable created.");
        assert_eq!(f.format(&result("CREATE OR REPLACE PACKAGE BODY p AS END;", Outcome::Affected(0), 0), false), "\nPackage body created.");
        assert_eq!(f.format(&result("SELECT 1 FROM t", Outcome::Rows(rs(&[("X", "NUMBER")], &[])), 0), false), "no rows selected");
        assert_eq!(fit_number("12345678901234", 10), "1.2346E+13");
        assert_eq!(number_with_model("1234567.891", "999,999,999.99", 15), "1,234,567.89");
        assert_eq!(number_with_model("5", "0000", 5), "0005");
    }

    #[test]
    fn sqlplus_linesize_wraps_columns() {
        let mut f = fmt(Engine::Oracle);
        f.settings.linesize = 20;
        let r = rs(&[("A", "VARCHAR2"), ("B", "VARCHAR2")], &[&[Some("aaaaaaaaaaaa"), Some("bbbbbbbbbbbb")]]);
        let out = f.format(&result("SELECT", Outcome::Rows(r), 0), false);
        assert_eq!(out, "A\n------------\nB\n------------\naaaaaaaaaaaa\nbbbbbbbbbbbb\n\n1 row selected.");
    }

    #[test]
    fn sqlplus_defaults_one_line_per_row_and_headings_once() {
        let f = fmt(Engine::Oracle);
        assert_eq!((f.settings.linesize, f.settings.pagesize), (32767, 50000));
        let wide = "w".repeat(60);
        let cells: Vec<[Option<&str>; 2]> = (0..30).map(|_| [Some(wide.as_str()), Some(wide.as_str())]).collect();
        let rows: Vec<&[Option<&str>]> = cells.iter().map(|r| &r[..]).collect();
        let r = rs(&[("A", "VARCHAR2"), ("B", "VARCHAR2")], &rows);
        let out = f.format(&result("SELECT", Outcome::Rows(r), 0), false);
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 2 + 30 + 2, "{out}");
        assert_eq!(lines[2], format!("{wide} {wide}"));
        assert_eq!(lines.iter().filter(|l| l.starts_with('-')).count(), 1, "headings once:\n{out}");
    }
}
