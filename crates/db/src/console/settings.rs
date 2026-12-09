//! A terminal's settings as rows the UI can show, set, reset and default
//! (phase 6 decisions 12 and 14):
//! - [`Console::setting_list`]: every setting of this terminal, with the
//!   native command for its value, whether it differs from the terminal's
//!   defaults, and why a value is read-only;
//! - [`Console::command_for`] / [`Console::remove_command`] /
//!   [`Console::reset_commands`]: what the terminal runs in its transcript
//!   (so every change shows as a block);
//! - [`ConsoleDefaults`]: Preferences › Terminal, what a new terminal starts
//!   with ([`Console::new_with`]);
//! - [`ConsoleState`]: a terminal's settings across restarts
//!   ([`Console::snapshot`], [`Console::restore`]).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::format::{Expanded, LineStyle, PgFormat, Settings, SqlFormat};
use super::{BindVar, Console, EndTxn, OnError};
use crate::Engine;

/// Where a setting is listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SettingGroup {
    /// How results look: widths, NULL, borders, COLUMN formats.
    Display,
    /// What is printed besides results: timing, feedback, server output.
    Output,
    /// psql `\set` variables, SQL*Plus DEFINEs, substitution, the delimiter.
    Variables,
    /// What happens on errors.
    Behaviour,
    /// Oracle: the session's NLS formats (sent again on a reconnect).
    Session,
}

/// A setting's value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SettingValue {
    Bool(bool),
    Int(i64),
    Text(String),
    /// One of `options` (as the native command spells them).
    Choice { value: String, options: Vec<String> },
}

impl SettingValue {
    fn choice(value: &str, options: &[&str]) -> Self {
        let mut options: Vec<String> = options.iter().map(|o| o.to_string()).collect();
        if !options.iter().any(|o| o == value) {
            options.push(value.to_string());
        }
        Self::Choice { value: value.to_string(), options }
    }

    /// The value as a word: "on"/"off", the number, the text, the choice.
    fn word(&self) -> String {
        match self {
            Self::Bool(b) => if *b { "on" } else { "off" }.to_string(),
            Self::Int(n) => n.to_string(),
            Self::Text(t) => t.clone(),
            Self::Choice { value, .. } => value.clone(),
        }
    }

    fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            Self::Int(n) => Some(*n != 0),
            Self::Text(t) | Self::Choice { value: t, .. } => match t.trim().to_ascii_lowercase().as_str() {
                "on" | "true" | "yes" | "1" => Some(true),
                "off" | "false" | "no" | "0" => Some(false),
                _ => None,
            },
        }
    }

    fn as_int(&self) -> Option<i64> {
        match self {
            Self::Int(n) => Some(*n),
            Self::Text(t) | Self::Choice { value: t, .. } => t.trim().parse().ok(),
            Self::Bool(_) => None,
        }
    }
}

/// One setting of a terminal (or one default in Preferences › Terminal).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingInfo {
    /// Stable id: "linesize", "null", "nls_date_format", "on_error_stop"…;
    /// entries ([`Console::remove_command`] applies) have a colon:
    /// "column:NAME", "define:NAME", "var:NAME", and "spool:PATH",
    /// "output:PATH", "tee:PATH" while output also goes to a file.
    pub key: String,
    pub group: SettingGroup,
    /// What the UI calls it ("Line size"; a variable's or column's name).
    pub label: String,
    pub value: SettingValue,
    /// What the terminal started with (Preferences › Terminal when it
    /// opened); a dynamic entry's default is empty (it did not exist).
    pub default: SettingValue,
    /// The native command for the current value ("SET LINESIZE 32767",
    /// "\pset null '(null)'", "-- vertical output: on (--vertical)"); for a
    /// read-only value, the command that would set it, for reference.
    pub command: String,
    /// Why it can't be changed here: "Jnana's" (AUTOCOMMIT), "Set by Jnana"
    /// (_USER, _CONNECT_IDENTIFIER), "Jnana pages in the block" (the psql
    /// pager), "Fixed" (mysql boxes, NULL, timing), "Default" (SPOOL, `\o`,
    /// tee while off).
    pub read_only: Option<String>,
}

impl SettingInfo {
    /// Differs from the terminal's defaults (typed commands count too): a
    /// changed value, a COLUMN format, a defined variable; never a
    /// read-only value or output to a file.
    pub fn is_changed(&self) -> bool {
        self.read_only.is_none() && !is_output_entry(&self.key) && (self.key.contains(':') || self.value != self.default)
    }
}

/// "spool:PATH", "output:PATH", "tee:PATH": output also goes to a file.
fn is_output_entry(key: &str) -> bool {
    ["spool:", "output:", "tee:"].iter().any(|p| key.starts_with(p))
}

/// What a new terminal starts with, per engine (Preferences › Terminal);
/// each engine uses its client's fields. Missing fields take Jnana's
/// defaults, so older files load.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConsoleDefaults {
    // Every engine
    /// psql `\timing`, SQL*Plus `SET TIMING` (the block shows its time).
    pub timing: bool,
    /// psql `\pset null`, SQL*Plus `SET NULL` (mysql always prints NULL).
    pub null: String,
    // psql
    pub expanded: Expanded,
    pub format: PgFormat,
    pub border: u8,
    pub linestyle: LineStyle,
    pub footer: bool,
    pub on_error_stop: bool,
    /// `off`, `interactive` or `on`.
    pub on_error_rollback: String,
    pub echo_hidden: bool,
    // SQL*Plus / SQLcl
    pub linesize: usize,
    pub pagesize: usize,
    pub sqlformat: SqlFormat,
    pub heading: bool,
    /// `SET FEEDBACK`: from this many rows; `None`: off.
    pub feedback: Option<usize>,
    pub serveroutput: bool,
    /// `SET DEFINE ON` (`&`) / `OFF`.
    pub define: bool,
    pub verify: bool,
    /// `WHENEVER SQLERROR`.
    pub whenever: OnError,
    /// Sent with ALTER SESSION when the terminal connects (empty: not sent).
    pub nls_date_format: String,
    /// The old default (FF3) loads as the new one (FF).
    #[serde(deserialize_with = "de_timestamp_format")]
    pub nls_timestamp_format: String,
    // mysql client
    pub vertical: bool,
    pub auto_vertical_output: bool,
    pub binary_as_hex: bool,
    pub warnings: bool,
    pub delimiter: String,
    pub abort_source_on_error: bool,
    // Jnana's own (decision 16)
    /// Numbers, booleans, dates and JSON drawn in their colours (on by
    /// default; older files read as on).
    #[serde(default = "colour_results_default")]
    pub colour_results: bool,
}

fn colour_results_default() -> bool {
    true
}

/// The defaults row's command column for "Colour results": Jnana's own
/// setting, not a client command.
pub const COLOUR_RESULTS_COMMAND: &str = "Jnana: numbers, booleans, dates and JSON in their colours";

/// Jnana's "Colour results" row: listed with the defaults only (a
/// terminal's own settings never show it), at the end of Display.
const COLOUR_RESULTS_ROW: Row = row("colour_results", SettingGroup::Display, "Colour results", Kind::Bool);

impl Default for ConsoleDefaults {
    /// Jnana's defaults (decision 14), the same for every engine.
    fn default() -> Self {
        Self {
            timing: false,
            null: "(null)".into(),
            expanded: Expanded::Off,
            format: PgFormat::Aligned,
            border: 1,
            linestyle: LineStyle::Unicode,
            footer: true,
            on_error_stop: false,
            on_error_rollback: "off".into(),
            echo_hidden: false,
            linesize: 32767,
            pagesize: 50000,
            sqlformat: SqlFormat::Ansiconsole,
            heading: true,
            feedback: Some(1),
            serveroutput: true,
            define: true,
            verify: false,
            whenever: OnError::Continue,
            nls_date_format: "YYYY-MM-DD HH24:MI:SS".into(),
            // FF: the column's own precision, as SQL*Plus's default shows
            // it (SYSTIMESTAMP: 6 digits).
            nls_timestamp_format: TIMESTAMP_DEFAULT.into(),
            vertical: false,
            auto_vertical_output: false,
            binary_as_hex: true,
            warnings: true,
            delimiter: ";".into(),
            abort_source_on_error: false,
            colour_results: true,
        }
    }
}

/// `Preferences.terminal`: what a new terminal starts with, per engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerminalDefaults {
    pub postgres: ConsoleDefaults,
    pub mysql: ConsoleDefaults,
    pub oracle: ConsoleDefaults,
}

impl Default for TerminalDefaults {
    fn default() -> Self {
        Self {
            postgres: ConsoleDefaults::jnana(Engine::Postgres),
            mysql: ConsoleDefaults::jnana(Engine::MySql),
            oracle: ConsoleDefaults::jnana(Engine::Oracle),
        }
    }
}

impl TerminalDefaults {
    pub fn for_engine(&self, engine: Engine) -> &ConsoleDefaults {
        match engine {
            Engine::Postgres => &self.postgres,
            Engine::MySql => &self.mysql,
            Engine::Oracle => &self.oracle,
        }
    }

    pub fn for_engine_mut(&mut self, engine: Engine) -> &mut ConsoleDefaults {
        match engine {
            Engine::Postgres => &mut self.postgres,
            Engine::MySql => &mut self.mysql,
            Engine::Oracle => &mut self.oracle,
        }
    }
}

/// A terminal's settings, kept with it across restarts: the display
/// settings (COLUMN formats, NLS formats, mysql options among them), `\set`
/// variables and DEFINEs, VARIABLE declarations, the delimiter, the error
/// behaviour, mysql warnings, the defaults it started with. Not kept: the
/// statement buffer, a failed transaction, SPOOL / `\o` / tee. Opaque; old
/// or unknown fields are ignored.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ConsoleState {
    settings: Option<Settings>,
    defaults: Option<ConsoleDefaults>,
    vars: Option<BTreeMap<String, String>>,
    binds: Option<BTreeMap<String, BindVar>>,
    delimiter: Option<String>,
    on_error: Option<OnError>,
    warnings: Option<bool>,
}

// ---------------------------------------------------------------------------
// The rows
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum Kind {
    Bool,
    Int,
    Text,
    Choice(&'static [&'static str]),
}

struct Row {
    key: &'static str,
    group: SettingGroup,
    label: &'static str,
    kind: Kind,
}

const fn row(key: &'static str, group: SettingGroup, label: &'static str, kind: Kind) -> Row {
    Row { key, group, label, kind }
}

use SettingGroup::{Behaviour, Display, Output, Session, Variables};

const SQLFORMATS: &[&str] = &["ansiconsole", "default", "csv"];
const FEEDBACK: &[&str] = &["ON", "OFF"];
const WHENEVER: &[&str] = &["CONTINUE", "EXIT", "EXIT ROLLBACK"];
const EXPANDED: &[&str] = &["off", "on", "auto"];
const PG_FORMATS: &[&str] = &["aligned", "unaligned", "csv"];
const BORDERS: &[&str] = &["0", "1", "2"];
const LINESTYLES: &[&str] = &["unicode", "ascii"];
const ROLLBACK: &[&str] = &["off", "interactive", "on"];

/// The settable rows per engine, in the canvas's order (Preferences ›
/// Terminal, board 6.9).
const ORACLE: &[Row] = &[
    row("linesize", Display, "Line size", Kind::Int),
    row("pagesize", Display, "Page size", Kind::Int),
    row("sqlformat", Display, "Output format", Kind::Choice(SQLFORMATS)),
    row("null", Display, "Null shown as", Kind::Text),
    row("heading", Display, "Column headings", Kind::Bool),
    row("feedback", Output, "Row count feedback", Kind::Choice(FEEDBACK)),
    row("timing", Output, "Timing", Kind::Bool),
    row("serveroutput", Output, "Server output", Kind::Bool),
    row("define", Variables, "Substitution with &", Kind::Bool),
    row("verify", Variables, "Print old and new lines", Kind::Bool),
    row("whenever", Behaviour, "On SQL error", Kind::Choice(WHENEVER)),
    row("nls_date_format", Session, "Date format", Kind::Text),
    row("nls_timestamp_format", Session, "Timestamps", Kind::Text),
];

const POSTGRES: &[Row] = &[
    row("expanded", Display, "Expanded display", Kind::Choice(EXPANDED)),
    row("format", Display, "Format", Kind::Choice(PG_FORMATS)),
    row("border", Display, "Border", Kind::Choice(BORDERS)),
    row("linestyle", Display, "Line style", Kind::Choice(LINESTYLES)),
    row("null", Display, "Null shown as", Kind::Text),
    row("footer", Display, "Row count footer", Kind::Bool),
    row("timing", Output, "Timing", Kind::Bool),
    row("on_error_stop", Behaviour, "Stop a script on error", Kind::Bool),
    row("on_error_rollback", Behaviour, "Roll back failed statement", Kind::Choice(ROLLBACK)),
    row("echo_hidden", Behaviour, "Show the queries behind \\d", Kind::Bool),
];

/// psql settings a terminal has beyond the defaults' rows.
const POSTGRES_MORE: &[Row] = &[
    row("fieldsep", Output, "Field separator", Kind::Text),
    row("tuples_only", Output, "Rows only", Kind::Bool),
    row("title", Output, "Title", Kind::Text),
];

const MYSQL: &[Row] = &[
    row("vertical", Display, "Vertical output for every result", Kind::Bool),
    row("auto_vertical", Display, "Vertical when wider than the tab", Kind::Bool),
    row("binary_as_hex", Display, "Binary as hex", Kind::Bool),
    row("warnings", Output, "Show warnings", Kind::Bool),
    row("delimiter", Variables, "Delimiter", Kind::Text),
    row("abort_source_on_error", Behaviour, "Stop source on error", Kind::Bool),
];

fn rows(engine: Engine) -> &'static [Row] {
    match engine {
        Engine::Oracle => ORACLE,
        Engine::Postgres => POSTGRES,
        Engine::MySql => MYSQL,
    }
}

fn find_row(engine: Engine, key: &str) -> Option<&'static Row> {
    rows(engine).iter().chain(if engine == Engine::Postgres { POSTGRES_MORE } else { &[] }).find(|r| r.key == key)
}

/// mysql startup options: key, the comment's label, the option.
const STARTUP: &[(&str, &str, &str)] = &[
    ("vertical", "vertical output", "--vertical"),
    ("auto_vertical", "auto-vertical output", "--auto-vertical-output"),
    ("binary_as_hex", "binary as hex", "--binary-as-hex"),
    ("abort_source_on_error", "abort source on error", "--abort-source-on-error"),
];

/// psql variables the settings show as rows, not as `var:` entries.
const PG_ROW_VARS: &[&str] = &["ON_ERROR_STOP", "ON_ERROR_ROLLBACK", "ECHO_HIDDEN", "AUTOCOMMIT"];

/// SQL*Plus DEFINEs Jnana sets (read-only).
const ORA_JNANA_DEFINES: &[&str] = &["_USER", "_CONNECT_IDENTIFIER", "_EDITOR"];

fn feedback_word(f: Option<usize>) -> String {
    match f {
        None => "OFF".into(),
        Some(1) => "ON".into(),
        Some(n) => n.to_string(),
    }
}

fn whenever_word(e: OnError) -> &'static str {
    match e {
        OnError::Continue => "CONTINUE",
        OnError::Stop { then: Some(EndTxn::Rollback) } => "EXIT ROLLBACK",
        OnError::Stop { .. } => "EXIT",
    }
}

fn expanded_word(e: Expanded) -> &'static str {
    match e {
        Expanded::Off => "off",
        Expanded::On => "on",
        Expanded::Auto => "auto",
    }
}

fn pg_format_word(f: PgFormat) -> &'static str {
    match f {
        PgFormat::Aligned => "aligned",
        PgFormat::Unaligned => "unaligned",
        PgFormat::Csv => "csv",
    }
}

fn sql_format_word(f: SqlFormat) -> &'static str {
    match f {
        SqlFormat::Ansiconsole => "ansiconsole",
        SqlFormat::Default => "default",
        SqlFormat::Csv => "csv",
    }
}

fn linestyle_word(l: LineStyle) -> &'static str {
    match l {
        LineStyle::Unicode => "unicode",
        LineStyle::Ascii => "ascii",
    }
}

/// `'text'` with quotes doubled (psql and SQL*Plus both read that).
fn single_quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

fn double_quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

fn on_off(b: bool) -> &'static str {
    if b { "ON" } else { "OFF" }
}

fn pg_truthy(v: Option<&String>) -> bool {
    v.is_some_and(|v| super::truthy(v))
}

/// The native command that sets `key` to `value` on `engine`; `None` for
/// an unknown key or a value it can't take.
fn command(engine: Engine, key: &str, value: &SettingValue) -> Option<String> {
    let word = value.word();
    let one_of = |options: &[&str]| options.iter().find(|o| o.eq_ignore_ascii_case(word.trim())).map(|o| o.to_string());
    let lower = |b: bool| if b { "on" } else { "off" };
    match engine {
        Engine::Oracle => Some(match key {
            "linesize" => format!("SET LINESIZE {}", value.as_int().filter(|n| (1..=32767).contains(n))?),
            "pagesize" => format!("SET PAGESIZE {}", value.as_int().filter(|n| (0..=50000).contains(n))?),
            "sqlformat" => format!("SET SQLFORMAT {}", one_of(SQLFORMATS)?),
            "null" => format!("SET NULL {}", double_quoted(&word)),
            "heading" => format!("SET HEADING {}", on_off(value.as_bool()?)),
            "feedback" => match (value, value.as_bool()) {
                (SettingValue::Int(n), _) if *n > 1 => format!("SET FEEDBACK {n}"),
                (_, Some(b)) => format!("SET FEEDBACK {}", on_off(b)),
                (_, None) => format!("SET FEEDBACK {}", value.as_int().filter(|n| *n >= 0)?),
            },
            "timing" => format!("SET TIMING {}", on_off(value.as_bool()?)),
            "serveroutput" => match value.as_bool()? {
                true => "SET SERVEROUTPUT ON SIZE UNLIMITED".to_string(),
                false => "SET SERVEROUTPUT OFF".to_string(),
            },
            "define" => format!("SET DEFINE {}", on_off(value.as_bool()?)),
            "verify" => format!("SET VERIFY {}", on_off(value.as_bool()?)),
            "whenever" => format!("WHENEVER SQLERROR {}", one_of(WHENEVER)?),
            "nls_date_format" | "nls_timestamp_format" => {
                let v = word.trim();
                if v.is_empty() {
                    return None;
                }
                format!("ALTER SESSION SET {} = {}", key.to_ascii_uppercase(), single_quoted(v))
            }
            k => {
                if let Some(name) = k.strip_prefix("define:") {
                    format!("DEFINE {name} = {}", single_quoted(&word))
                } else if let Some(name) = k.strip_prefix("column:") {
                    if word.trim().is_empty() { format!("COLUMN {name} CLEAR") } else { format!("COLUMN {name} {}", word.trim()) }
                } else {
                    return None;
                }
            }
        }),
        Engine::Postgres => Some(match key {
            "expanded" => format!("\\x {}", one_of(EXPANDED)?),
            "format" => format!("\\pset format {}", one_of(PG_FORMATS)?),
            "border" => format!("\\pset border {}", value.as_int().filter(|n| (0..=2).contains(n))?),
            "linestyle" => format!("\\pset linestyle {}", one_of(LINESTYLES)?),
            "null" => format!("\\pset null {}", single_quoted(&word)),
            "footer" | "tuples_only" => format!("\\pset {key} {}", lower(value.as_bool()?)),
            "fieldsep" => format!("\\pset fieldsep {}", single_quoted(&word)),
            "title" if word.is_empty() => "\\pset title".to_string(),
            "title" => format!("\\pset title {}", single_quoted(&word)),
            "timing" => format!("\\timing {}", lower(value.as_bool()?)),
            "on_error_stop" | "echo_hidden" => format!("\\set {} {}", key.to_ascii_uppercase(), lower(value.as_bool()?)),
            "on_error_rollback" => format!("\\set ON_ERROR_ROLLBACK {}", one_of(ROLLBACK)?),
            k => {
                let name = k.strip_prefix("var:")?;
                format!("\\set {name} {}", single_quoted(&word))
            }
        }),
        Engine::MySql => Some(match key {
            "warnings" => if value.as_bool()? { "warnings" } else { "nowarning" }.to_string(),
            "delimiter" => {
                let d = word.trim();
                if d.is_empty() || d.contains(char::is_whitespace) || d.contains('\\') {
                    return None;
                }
                format!("delimiter {d}")
            }
            k => {
                let (_, label, option) = STARTUP.iter().find(|(key, ..)| *key == k)?;
                format!("-- {label}: {} ({option})", lower(value.as_bool()?))
            }
        }),
    }
}

/// `ALTER SESSION SET NLS_DATE_FORMAT = '…'` (or NLS_TIMESTAMP_FORMAT):
/// the parameter and its value.
pub(crate) fn nls_setting(sql: &str) -> Option<(&'static str, String)> {
    fn word<'a>(s: &'a str, w: &str) -> Option<&'a str> {
        let s = s.trim_start();
        let head = s.get(..w.len())?;
        let rest = &s[w.len()..];
        (head.eq_ignore_ascii_case(w) && rest.starts_with(char::is_whitespace)).then_some(rest)
    }
    let t = sql.trim().trim_end_matches([';', '/']).trim();
    let rest = word(word(word(t, "ALTER")?, "SESSION")?, "SET")?;
    let (name, value) = rest.split_once('=')?;
    let param = match name.trim().to_ascii_uppercase().as_str() {
        "NLS_DATE_FORMAT" => "NLS_DATE_FORMAT",
        "NLS_TIMESTAMP_FORMAT" => "NLS_TIMESTAMP_FORMAT",
        "NLS_TIMESTAMP_TZ_FORMAT" => "NLS_TIMESTAMP_TZ_FORMAT",
        _ => return None,
    };
    let v = value.trim();
    let inner = v.strip_prefix('\'')?.strip_suffix('\'')?;
    // One literal only (another parameter after it is not ours to read).
    if inner.replace("''", "").contains('\'') {
        return None;
    }
    Some((param, inner.replace("''", "'")))
}

/// A mysql settings comment line ("-- vertical output: on (--vertical)"):
/// sets the option and says so.
pub(crate) fn apply_startup_comment(c: &mut Console, input: &str) -> bool {
    let line = input.trim();
    let Some(rest) = line.strip_prefix("-- ") else { return false };
    for (key, label, option) in STARTUP {
        let Some(tail) = rest.strip_prefix(label).and_then(|t| t.strip_prefix(": ")) else { continue };
        let Some(word) = tail.strip_suffix(&format!(" ({option})")) else { continue };
        let on = match word {
            "on" => true,
            "off" => false,
            _ => return false,
        };
        let s = &mut c.settings;
        match *key {
            "vertical" => s.vertical = on,
            "auto_vertical" => s.auto_vertical = on,
            "binary_as_hex" => s.binary_as_hex = on,
            _ => s.abort_source_on_error = on,
        }
        return true;
    }
    false
}

// ---------------------------------------------------------------------------
// Defaults
// ---------------------------------------------------------------------------

impl ConsoleDefaults {
    /// Jnana's defaults for `engine` ("Restore Jnana's defaults"), what
    /// [`TerminalDefaults::default`] holds for it.
    pub fn jnana(_engine: Engine) -> Self {
        Self::default()
    }

    /// The client's own defaults for `engine` (what [`Console::new`]
    /// starts with).
    pub fn native(engine: Engine) -> Self {
        let s = Settings::new(engine);
        Self {
            timing: s.timing,
            null: s.null,
            expanded: s.expanded,
            format: s.format,
            border: s.border,
            linestyle: s.linestyle,
            footer: s.footer,
            on_error_stop: false,
            on_error_rollback: "off".into(),
            echo_hidden: false,
            linesize: s.linesize,
            pagesize: s.pagesize,
            sqlformat: s.sqlformat,
            heading: s.heading,
            feedback: s.feedback,
            serveroutput: s.serveroutput,
            define: s.define.is_some() || engine != Engine::Oracle,
            verify: s.verify,
            whenever: OnError::Continue,
            nls_date_format: s.nls_date_format,
            nls_timestamp_format: s.nls_timestamp_format,
            vertical: s.vertical,
            auto_vertical_output: s.auto_vertical,
            binary_as_hex: s.binary_as_hex,
            warnings: false,
            delimiter: ";".into(),
            abort_source_on_error: s.abort_source_on_error,
            colour_results: true,
        }
    }

    fn value(&self, key: &str) -> Option<SettingValue> {
        use SettingValue::*;
        Some(match key {
            "timing" => Bool(self.timing),
            "null" => Text(self.null.clone()),
            "expanded" => SettingValue::choice(expanded_word(self.expanded), EXPANDED),
            "format" => SettingValue::choice(pg_format_word(self.format), PG_FORMATS),
            "border" => SettingValue::choice(&self.border.min(2).to_string(), BORDERS),
            "linestyle" => SettingValue::choice(linestyle_word(self.linestyle), LINESTYLES),
            "footer" => Bool(self.footer),
            "on_error_stop" => Bool(self.on_error_stop),
            "on_error_rollback" => SettingValue::choice(&self.on_error_rollback, ROLLBACK),
            "echo_hidden" => Bool(self.echo_hidden),
            "fieldsep" => Text("|".into()),
            "tuples_only" => Bool(false),
            "title" => Text(String::new()),
            "linesize" => Int(self.linesize as i64),
            "pagesize" => Int(self.pagesize as i64),
            "sqlformat" => SettingValue::choice(sql_format_word(self.sqlformat), SQLFORMATS),
            "heading" => Bool(self.heading),
            "feedback" => SettingValue::choice(&feedback_word(self.feedback), FEEDBACK),
            "serveroutput" => Bool(self.serveroutput),
            "define" => Bool(self.define),
            "verify" => Bool(self.verify),
            "whenever" => SettingValue::choice(whenever_word(self.whenever), WHENEVER),
            "nls_date_format" => Text(self.nls_date_format.clone()),
            "nls_timestamp_format" => Text(self.nls_timestamp_format.clone()),
            "vertical" => Bool(self.vertical),
            "auto_vertical" => Bool(self.auto_vertical_output),
            "binary_as_hex" => Bool(self.binary_as_hex),
            "warnings" => Bool(self.warnings),
            "delimiter" => Text(self.delimiter.clone()),
            "abort_source_on_error" => Bool(self.abort_source_on_error),
            "colour_results" => Bool(self.colour_results),
            _ => return None,
        })
    }

    /// The rows of Preferences › Terminal for `engine`, in the canvas's
    /// order: value and default are this default; the command is what a
    /// new terminal starts with; `default` is Jnana's ("Restore Jnana's
    /// defaults"). Values Jnana fixes are left out.
    pub fn setting_list(&self, engine: Engine) -> Vec<SettingInfo> {
        let jnana = Self::jnana(engine);
        // Jnana's own "Colour results" closes the Display group.
        let base = rows(engine);
        let at = base.iter().rposition(|r| r.group == SettingGroup::Display).map_or(0, |i| i + 1);
        base[..at]
            .iter()
            .chain(std::iter::once(&COLOUR_RESULTS_ROW))
            .chain(&base[at..])
            .filter_map(|r| {
                let value = self.value(r.key)?;
                let command = match STARTUP.iter().find(|(k, ..)| *k == r.key) {
                    _ if r.key == COLOUR_RESULTS_ROW.key => COLOUR_RESULTS_COMMAND.to_string(),
                    Some((_, _, option)) if r.key == "vertical" => format!("{option} (startup option; \\G per statement)"),
                    Some((_, _, option)) => format!("{option} (startup option)"),
                    None => command(engine, r.key, &value).unwrap_or_default(),
                };
                Some(SettingInfo {
                    key: r.key.to_string(),
                    group: r.group,
                    label: r.label.to_string(),
                    default: jnana.value(r.key).unwrap_or_else(|| value.clone()),
                    value,
                    command,
                    read_only: None,
                })
            })
            .collect()
    }

    /// Sets one default from Preferences › Terminal; the error is shown
    /// under the field.
    pub fn set(&mut self, engine: Engine, key: &str, value: &SettingValue) -> Result<(), String> {
        if key == COLOUR_RESULTS_ROW.key {
            self.colour_results = value.as_bool().ok_or_else(|| "On or off".to_string())?;
            return Ok(());
        }
        let Some(r) = rows(engine).iter().find(|r| r.key == key) else {
            return Err(format!("{key} is not a {} terminal setting", engine.label()));
        };
        let invalid = || -> String {
            match r.kind {
                Kind::Int if key == "linesize" => "A number from 1 to 32767".into(),
                Kind::Int if key == "pagesize" => "A number from 0 to 50000".into(),
                Kind::Int => "A number".into(),
                Kind::Bool => "On or off".into(),
                Kind::Choice(o) if key == "feedback" => format!("{}, or a number of rows", o.join(", ")),
                Kind::Choice(o) => format!("One of {}", o.join(", ")),
                Kind::Text if key.starts_with("nls_") => "A format, e.g. YYYY-MM-DD HH24:MI:SS".into(),
                Kind::Text if key == "delimiter" => "One or more characters, no spaces or backslash".into(),
                Kind::Text => "Text".into(),
            }
        };
        if command(engine, key, value).is_none() {
            return Err(invalid());
        }
        let word = value.word();
        let b = value.as_bool();
        match key {
            "timing" => self.timing = b.ok_or_else(invalid)?,
            "null" => self.null = word,
            "expanded" => {
                self.expanded = match word.to_ascii_lowercase().as_str() {
                    "on" => Expanded::On,
                    "auto" => Expanded::Auto,
                    _ => Expanded::Off,
                }
            }
            "format" => {
                self.format = match word.to_ascii_lowercase().as_str() {
                    "unaligned" => PgFormat::Unaligned,
                    "csv" => PgFormat::Csv,
                    _ => PgFormat::Aligned,
                }
            }
            "border" => self.border = value.as_int().ok_or_else(invalid)? as u8,
            "linestyle" => self.linestyle = if word.eq_ignore_ascii_case("ascii") { LineStyle::Ascii } else { LineStyle::Unicode },
            "footer" => self.footer = b.ok_or_else(invalid)?,
            "on_error_stop" => self.on_error_stop = b.ok_or_else(invalid)?,
            "on_error_rollback" => self.on_error_rollback = word.to_ascii_lowercase(),
            "echo_hidden" => self.echo_hidden = b.ok_or_else(invalid)?,
            "linesize" => self.linesize = value.as_int().ok_or_else(invalid)? as usize,
            "pagesize" => self.pagesize = value.as_int().ok_or_else(invalid)? as usize,
            "sqlformat" => {
                self.sqlformat = match word.to_ascii_lowercase().as_str() {
                    "csv" => SqlFormat::Csv,
                    "default" => SqlFormat::Default,
                    _ => SqlFormat::Ansiconsole,
                }
            }
            "heading" => self.heading = b.ok_or_else(invalid)?,
            "feedback" => {
                self.feedback = match (value, b) {
                    (SettingValue::Int(n), _) if *n > 1 => Some(*n as usize),
                    (_, Some(true)) => Some(1),
                    (_, Some(false)) => None,
                    (_, None) => Some(value.as_int().ok_or_else(invalid)? as usize).filter(|n| *n > 0),
                }
            }
            "serveroutput" => self.serveroutput = b.ok_or_else(invalid)?,
            "define" => self.define = b.ok_or_else(invalid)?,
            "verify" => self.verify = b.ok_or_else(invalid)?,
            "whenever" => {
                self.whenever = match word.trim().to_ascii_uppercase().as_str() {
                    "EXIT" => OnError::Stop { then: Some(EndTxn::Commit) },
                    "EXIT ROLLBACK" => OnError::Stop { then: Some(EndTxn::Rollback) },
                    _ => OnError::Continue,
                }
            }
            "nls_date_format" => self.nls_date_format = word.trim().to_string(),
            "nls_timestamp_format" => self.nls_timestamp_format = word.trim().to_string(),
            "vertical" => self.vertical = b.ok_or_else(invalid)?,
            "auto_vertical" => self.auto_vertical_output = b.ok_or_else(invalid)?,
            "binary_as_hex" => self.binary_as_hex = b.ok_or_else(invalid)?,
            "warnings" => self.warnings = b.ok_or_else(invalid)?,
            "delimiter" => self.delimiter = word.trim().to_string(),
            "abort_source_on_error" => self.abort_source_on_error = b.ok_or_else(invalid)?,
            _ => return Err(invalid()),
        }
        Ok(())
    }

    /// What a new Oracle terminal's session runs when it connects (and on
    /// every reconnect): the NLS formats. Empty for the other engines.
    pub fn session_setup(&self, engine: Engine) -> Vec<String> {
        session_setup(engine, &self.nls_date_format, &self.nls_timestamp_format, &tz_format_for(&self.nls_timestamp_format))
    }
}

/// The NLS_TIMESTAMP_TZ_FORMAT that goes with a terminal's timestamp
/// format: the same, then the offset (empty: the server's).
/// Jnana's timestamp format before 9 Dec (3 digits), written into every
/// preferences file and saved terminal: not a choice the user made.
const OLD_TIMESTAMP_DEFAULT: &str = "YYYY-MM-DD HH24:MI:SS.FF3";
/// Jnana's timestamp format now: the column's own precision.
pub(crate) const TIMESTAMP_DEFAULT: &str = "YYYY-MM-DD HH24:MI:SS.FF";

/// A saved timestamp format as loaded: the old default reads as the new
/// one; anything else (the user's own) as saved.
pub(crate) fn migrate_timestamp_format(saved: String) -> String {
    if saved.trim() == OLD_TIMESTAMP_DEFAULT { TIMESTAMP_DEFAULT.to_string() } else { saved }
}

/// [`migrate_timestamp_format`] for the TIMESTAMP WITH TIME ZONE format.
pub(crate) fn migrate_timestamp_tz_format(saved: String) -> String {
    if saved.trim() == tz_format_for(OLD_TIMESTAMP_DEFAULT) { tz_format_for(TIMESTAMP_DEFAULT) } else { saved }
}

/// serde `deserialize_with` for a saved `nls_timestamp_format`.
pub(crate) fn de_timestamp_format<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    String::deserialize(d).map(migrate_timestamp_format)
}

/// serde `deserialize_with` for a saved `nls_timestamp_tz_format`.
pub(crate) fn de_timestamp_tz_format<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    String::deserialize(d).map(migrate_timestamp_tz_format)
}

pub(crate) fn tz_format_for(timestamp: &str) -> String {
    let t = timestamp.trim();
    if t.is_empty() { String::new() } else { format!("{t} TZH:TZM") }
}

fn session_setup(engine: Engine, date: &str, timestamp: &str, tz: &str) -> Vec<String> {
    if engine != Engine::Oracle {
        return Vec::new();
    }
    let mut out: Vec<String> = [("nls_date_format", date), ("nls_timestamp_format", timestamp)]
        .into_iter()
        .filter_map(|(k, v)| command(engine, k, &SettingValue::Text(v.to_string())))
        .collect();
    if !tz.trim().is_empty() {
        out.push(format!("ALTER SESSION SET NLS_TIMESTAMP_TZ_FORMAT = {}", single_quoted(tz.trim())));
    }
    out
}

// ---------------------------------------------------------------------------
// A terminal's settings
// ---------------------------------------------------------------------------

impl Console {
    /// [`Console::new`], starting from `defaults` (Preferences › Terminal,
    /// [`TerminalDefaults::for_engine`]).
    pub fn new_with(engine: Engine, defaults: &ConsoleDefaults) -> Self {
        let mut c = Self::new(engine);
        c.apply_defaults(defaults);
        c
    }

    fn apply_defaults(&mut self, d: &ConsoleDefaults) {
        let engine = self.engine;
        let s = &mut self.settings;
        s.timing = d.timing;
        if engine != Engine::MySql {
            s.null = d.null.clone();
        }
        s.expanded = d.expanded;
        s.format = d.format;
        s.border = d.border.min(2);
        s.linestyle = d.linestyle;
        s.footer = d.footer;
        s.linesize = d.linesize.clamp(1, 32767);
        s.pagesize = d.pagesize.min(50000);
        s.sqlformat = d.sqlformat;
        s.heading = d.heading;
        s.feedback = d.feedback;
        s.serveroutput = d.serveroutput;
        s.verify = d.verify;
        if engine == Engine::Oracle {
            s.define = d.define.then_some('&');
            s.nls_date_format = d.nls_date_format.clone();
            s.nls_timestamp_format = d.nls_timestamp_format.clone();
            s.nls_timestamp_tz_format = tz_format_for(&d.nls_timestamp_format);
            self.on_error = d.whenever;
        }
        s.vertical = d.vertical;
        s.auto_vertical = d.auto_vertical_output;
        s.binary_as_hex = d.binary_as_hex;
        s.abort_source_on_error = d.abort_source_on_error;
        if engine == Engine::MySql {
            self.warnings = d.warnings;
            if !d.delimiter.trim().is_empty() {
                self.delimiter = d.delimiter.trim().to_string();
            }
        }
        if engine == Engine::Postgres {
            for (name, on) in [("ON_ERROR_STOP", d.on_error_stop), ("ECHO_HIDDEN", d.echo_hidden)] {
                if on {
                    self.vars.insert(name.into(), "on".into());
                } else {
                    self.vars.remove(name);
                }
            }
            if d.on_error_rollback != "off" {
                self.vars.insert("ON_ERROR_ROLLBACK".into(), d.on_error_rollback.clone());
            } else {
                self.vars.remove("ON_ERROR_ROLLBACK");
            }
        }
        self.defaults = d.clone();
    }

    /// The defaults this terminal started with.
    pub fn defaults(&self) -> &ConsoleDefaults {
        &self.defaults
    }

    /// Oracle: the predefined DEFINEs `_USER` and `_CONNECT_IDENTIFIER`
    /// (read-only in the settings; `&_USER` substitutes).
    pub fn set_session_names(&mut self, user: &str, connect_identifier: &str) {
        if self.engine == Engine::Oracle {
            self.vars.insert("_USER".into(), user.to_string());
            self.vars.insert("_CONNECT_IDENTIFIER".into(), connect_identifier.to_string());
        }
    }

    /// What the terminal's session runs when it (re)connects: Oracle's NLS
    /// formats as this terminal has them now.
    pub fn session_setup(&self) -> Vec<String> {
        let s = &self.settings;
        session_setup(self.engine, &s.nls_date_format, &s.nls_timestamp_format, &s.nls_timestamp_tz_format)
    }

    /// The settings saved with the terminal (see [`ConsoleState`]).
    pub fn snapshot(&self) -> ConsoleState {
        ConsoleState {
            settings: Some(self.settings.clone()),
            defaults: Some(self.defaults.clone()),
            vars: Some(self.vars.clone()),
            binds: Some(self.binds.clone()),
            delimiter: Some(self.delimiter.clone()),
            on_error: Some(self.on_error),
            warnings: Some(self.warnings),
        }
    }

    /// Puts back what [`Console::snapshot`] saved (the terminal's width
    /// stays as it is now). Run [`Console::session_setup`] on the session
    /// afterwards: the NLS formats are the server's to apply.
    pub fn restore(&mut self, state: ConsoleState) {
        if let Some(d) = state.defaults {
            self.defaults = d;
        }
        if let Some(mut s) = state.settings {
            s.width = self.settings.width;
            // Saved before the terminal set NLS_TIMESTAMP_TZ_FORMAT: the one
            // its session gets now.
            if self.engine == Engine::Oracle && s.nls_timestamp_tz_format.is_empty() {
                s.nls_timestamp_tz_format = tz_format_for(&s.nls_timestamp_format);
            }
            self.settings = s;
        }
        if let Some(v) = state.vars {
            self.vars = v;
        }
        if let Some(b) = state.binds {
            self.binds = b;
        }
        if let Some(d) = state.delimiter.filter(|d| !d.trim().is_empty()) {
            self.delimiter = d;
        }
        if let Some(e) = state.on_error {
            self.on_error = e;
        }
        if let Some(w) = state.warnings {
            self.warnings = w;
        }
    }

    fn value(&self, key: &str) -> Option<SettingValue> {
        use SettingValue::*;
        let s = &self.settings;
        Some(match key {
            "timing" => Bool(s.timing),
            "null" => Text(s.null.clone()),
            "expanded" => SettingValue::choice(expanded_word(s.expanded), EXPANDED),
            "format" => SettingValue::choice(pg_format_word(s.format), PG_FORMATS),
            "border" => SettingValue::choice(&s.border.min(2).to_string(), BORDERS),
            "linestyle" => SettingValue::choice(linestyle_word(s.linestyle), LINESTYLES),
            "footer" => Bool(s.footer),
            "fieldsep" => Text(s.fieldsep.clone()),
            "tuples_only" => Bool(s.tuples_only),
            "title" => Text(s.title.clone().unwrap_or_default()),
            "on_error_stop" | "echo_hidden" => Bool(pg_truthy(self.vars.get(&key.to_ascii_uppercase()))),
            "on_error_rollback" => {
                let v = self.vars.get("ON_ERROR_ROLLBACK").map(|v| v.to_ascii_lowercase()).unwrap_or_else(|| "off".into());
                let v = if v == "interactive" { v } else if super::truthy(&v) { "on".into() } else { "off".into() };
                SettingValue::choice(&v, ROLLBACK)
            }
            "linesize" => Int(s.linesize as i64),
            "pagesize" => Int(s.pagesize as i64),
            "sqlformat" => SettingValue::choice(sql_format_word(s.sqlformat), SQLFORMATS),
            "heading" => Bool(s.heading),
            "feedback" => SettingValue::choice(&feedback_word(s.feedback), FEEDBACK),
            "serveroutput" => Bool(s.serveroutput),
            "define" => Bool(s.define.is_some()),
            "verify" => Bool(s.verify),
            "whenever" => SettingValue::choice(whenever_word(self.on_error), WHENEVER),
            "nls_date_format" => Text(s.nls_date_format.clone()),
            "nls_timestamp_format" => Text(s.nls_timestamp_format.clone()),
            "vertical" => Bool(s.vertical),
            "auto_vertical" => Bool(s.auto_vertical),
            "binary_as_hex" => Bool(s.binary_as_hex),
            "warnings" => Bool(self.warnings),
            "delimiter" => Text(self.delimiter.clone()),
            "abort_source_on_error" => Bool(s.abort_source_on_error),
            _ => return None,
        })
    }

    /// Every setting of this terminal, by engine, in the canvas's groups:
    /// the Preferences rows, then this terminal's own entries (COLUMN
    /// formats, DEFINEs / `\set` variables, output to a file) and the
    /// values Jnana fixes (read-only, with the reason).
    pub fn setting_list(&self) -> Vec<SettingInfo> {
        let engine = self.engine;
        let mut out: Vec<SettingInfo> = Vec::new();
        let setting = |r: &Row| -> Option<SettingInfo> {
            let value = self.value(r.key)?;
            let default = self.defaults.value(r.key).unwrap_or_else(|| value.clone());
            Some(SettingInfo {
                key: r.key.to_string(),
                group: r.group,
                label: r.label.to_string(),
                command: command(engine, r.key, &value).unwrap_or_default(),
                value,
                default,
                read_only: None,
            })
        };
        let fixed = |key: &str, group: SettingGroup, label: &str, value: &str, cmd: &str, why: &str| SettingInfo {
            key: key.to_string(),
            group,
            label: label.to_string(),
            value: SettingValue::Text(value.to_string()),
            default: SettingValue::Text(value.to_string()),
            command: cmd.to_string(),
            read_only: Some(why.to_string()),
        };
        let entry = |key: String, group: SettingGroup, label: &str, value: String, cmd: String| SettingInfo {
            key,
            group,
            label: label.to_string(),
            value: SettingValue::Text(value),
            default: SettingValue::Text(String::new()),
            command: cmd,
            read_only: None,
        };
        let spool = self.spool.as_ref().map(|p| p.display().to_string());
        // The rows of one group, then what this terminal adds to it.
        for group in [Display, Output, Variables, Behaviour, Session] {
            let more: &[Row] = if engine == Engine::Postgres { POSTGRES_MORE } else { &[] };
            out.extend(rows(engine).iter().chain(more).filter(|r| r.group == group).filter_map(setting));
            match (engine, group) {
                (Engine::Oracle, Display) => {
                    for (name, f) in &self.settings.columns {
                        let value = column_options(f);
                        out.push(entry(format!("column:{name}"), Display, &format!("Column {name}"), value.clone(), format!("COLUMN {name} {value}")));
                    }
                }
                (Engine::Oracle, Output) => out.push(match &spool {
                    Some(p) => entry(format!("spool:{p}"), Output, "Spool to a file", p.clone(), format!("SPOOL {p}")),
                    None => fixed("spool", Output, "Spool to a file", "Off", "SPOOL file … SPOOL OFF", "Default"),
                }),
                (Engine::Oracle, Variables) => {
                    for (name, v) in self.vars.iter().filter(|(n, _)| !ORA_JNANA_DEFINES.contains(&n.as_str())) {
                        out.push(entry(format!("define:{name}"), Variables, name.as_str(), v.clone(), format!("DEFINE {name} = {}", single_quoted(v))));
                    }
                    for name in ORA_JNANA_DEFINES.iter().copied() {
                        if let Some(v) = self.vars.get(name) {
                            out.push(fixed(&format!("define:{name}"), Variables, name, v.as_str(), &format!("DEFINE {name}"), "Set by Jnana"));
                        }
                    }
                }
                (Engine::Oracle, Behaviour) => out.push(fixed("autocommit", Behaviour, "Autocommit", "OFF", "SET AUTOCOMMIT", "Jnana's")),
                (Engine::Postgres, Display) => out.push(fixed("pager", Display, "Pager", "off", "\\pset pager", "Jnana pages in the block")),
                (Engine::Postgres, Output) => out.push(match &spool {
                    Some(p) => entry(format!("output:{p}"), Output, "Output to", p.clone(), format!("\\o {p}")),
                    None => fixed("output", Output, "Output to", "This terminal", "\\o file … \\o", "Default"),
                }),
                (Engine::Postgres, Variables) => {
                    for (name, v) in self.vars.iter().filter(|(n, _)| !PG_ROW_VARS.contains(&n.as_str())) {
                        out.push(entry(format!("var:{name}"), Variables, name.as_str(), v.clone(), format!("\\set {name} {}", single_quoted(v))));
                    }
                    out.push(fixed("var:AUTOCOMMIT", Variables, "AUTOCOMMIT", "on", "\\set AUTOCOMMIT", "Jnana's"));
                }
                (Engine::MySql, Display) => {
                    out.push(fixed("borders", Display, "Table borders", "+---+ boxes", "fixed by the client", "Fixed"));
                    out.push(fixed("null", Display, "Null shown as", "NULL", "fixed by the client", "Fixed"));
                }
                (Engine::MySql, Output) => {
                    out.push(fixed("timing", Output, "Timing", "Always", "(0.006 sec) after each result", "Fixed"));
                    out.push(match &spool {
                        Some(p) => entry(format!("tee:{p}"), Output, "Tee to a file", p.clone(), format!("tee {p}")),
                        None => fixed("tee", Output, "Tee to a file", "Off", "tee file … notee", "Default"),
                    });
                }
                (Engine::MySql, Behaviour) => out.push(fixed("autocommit", Behaviour, "Autocommit", "on", "SET autocommit", "Jnana's")),
                _ => {}
            }
        }
        out
    }

    /// How many settings differ from this terminal's defaults: changed
    /// settings, COLUMN formats and defined variables, never read-only
    /// values (the Settings button's "2 changed").
    pub fn changed_count(&self) -> usize {
        self.setting_list().iter().filter(|s| s.is_changed()).count()
    }

    /// The native command that sets `key` to `value` (the terminal runs it
    /// in its transcript, like a typed command); `None` for an unknown key,
    /// a read-only value, or a value the setting can't take. A mysql startup
    /// option gives its comment line ("-- vertical output: on
    /// (--vertical)"), which sets it when run.
    pub fn command_for(&self, key: &str, value: &SettingValue) -> Option<String> {
        if self.engine == Engine::Oracle && ORA_JNANA_DEFINES.iter().any(|n| key.strip_prefix("define:") == Some(n)) {
            return None;
        }
        if self.engine == Engine::Postgres && key.strip_prefix("var:").is_some_and(|n| PG_ROW_VARS.contains(&n)) {
            return None;
        }
        let known = find_row(self.engine, key).is_some() || key.starts_with("define:") || key.starts_with("column:") || key.starts_with("var:");
        if !known {
            return None;
        }
        command(self.engine, key, value)
    }

    /// The command that removes a dynamic entry: "define:X" → `UNDEFINE X`,
    /// "column:X" → `COLUMN X CLEAR`, "var:X" → `\unset X`, and output to a
    /// file ("spool:…", "output:…", "tee:…") → `SPOOL OFF`, `\o`, `notee`.
    /// `None` for a read-only value or an entry that isn't there.
    pub fn remove_command(&self, key: &str) -> Option<String> {
        let spooling = self.spool.is_some();
        match self.engine {
            Engine::Oracle => {
                if let Some(name) = key.strip_prefix("define:") {
                    (self.vars.contains_key(name) && !ORA_JNANA_DEFINES.contains(&name)).then(|| format!("UNDEFINE {name}"))
                } else if let Some(name) = key.strip_prefix("column:") {
                    self.settings.columns.contains_key(name).then(|| format!("COLUMN {name} CLEAR"))
                } else {
                    (key.starts_with("spool:") && spooling).then(|| "SPOOL OFF".to_string())
                }
            }
            Engine::Postgres => {
                if let Some(name) = key.strip_prefix("var:") {
                    (self.vars.contains_key(name) && !PG_ROW_VARS.contains(&name)).then(|| format!("\\unset {name}"))
                } else {
                    (key.starts_with("output:") && spooling).then(|| "\\o".to_string())
                }
            }
            Engine::MySql => (key.starts_with("tee:") && spooling).then(|| "notee".to_string()),
        }
    }

    /// Reset to the defaults, as commands the terminal runs in its
    /// transcript: for each changed setting, the command that sets it back;
    /// the removal of every COLUMN format; with `also_vars`, the removal of
    /// every defined variable. Bind VARIABLEs are never included; output to
    /// a file stays.
    pub fn reset_commands(&self, also_vars: bool) -> Vec<String> {
        let list = self.setting_list();
        let mut out: Vec<String> = list
            .iter()
            .filter(|s| s.is_changed() && !s.key.contains(':'))
            .filter_map(|s| command(self.engine, &s.key, &s.default))
            .collect();
        out.extend(list.iter().filter(|s| s.key.starts_with("column:")).filter_map(|s| self.remove_command(&s.key)));
        if also_vars {
            out.extend(list.iter().filter(|s| s.key.starts_with("define:") || s.key.starts_with("var:")).filter_map(|s| self.remove_command(&s.key)));
        }
        out
    }
}

/// COLUMN's options as typed after the name ("FORMAT A20 HEADING 'Name'").
fn column_options(f: &super::format::ColumnFormat) -> String {
    let mut parts = Vec::new();
    if let Some(v) = &f.format {
        parts.push(format!("FORMAT {v}"));
    }
    if let Some(v) = &f.heading {
        parts.push(format!("HEADING {}", single_quoted(v)));
    }
    if let Some(v) = &f.null {
        parts.push(format!("NULL {}", single_quoted(v)));
    }
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::console::{Step, TerminalDefaults};
    use crate::{Outcome, StatementResult};

    fn find<'a>(list: &'a [SettingInfo], key: &str) -> &'a SettingInfo {
        list.iter().find(|s| s.key == key).unwrap_or_else(|| panic!("no setting {key}: {:?}", list.iter().map(|s| &s.key).collect::<Vec<_>>()))
    }

    fn jnana(engine: Engine) -> Console {
        Console::new_with(engine, &ConsoleDefaults::jnana(engine))
    }

    #[test]
    fn oracle_defaults_and_commands() {
        let mut c = jnana(Engine::Oracle);
        assert_eq!(c.changed_count(), 0);
        let list = c.setting_list();
        let keys: Vec<&str> = list.iter().filter(|s| s.read_only.is_none()).map(|s| s.key.as_str()).collect();
        assert_eq!(
            keys,
            ["linesize", "pagesize", "sqlformat", "null", "heading", "feedback", "timing", "serveroutput", "define", "verify", "whenever", "nls_date_format", "nls_timestamp_format"]
        );
        assert_eq!(find(&list, "null").command, "SET NULL \"(null)\"");
        assert_eq!(find(&list, "serveroutput").command, "SET SERVEROUTPUT ON SIZE UNLIMITED");
        assert_eq!(find(&list, "sqlformat").command, "SET SQLFORMAT ansiconsole");
        assert_eq!(find(&list, "verify").command, "SET VERIFY OFF");
        assert_eq!(find(&list, "nls_date_format").group, SettingGroup::Session);
        assert_eq!(find(&list, "nls_date_format").command, "ALTER SESSION SET NLS_DATE_FORMAT = 'YYYY-MM-DD HH24:MI:SS'");
        assert_eq!(find(&list, "autocommit").read_only.as_deref(), Some("Jnana's"));
        assert_eq!(find(&list, "spool").read_only.as_deref(), Some("Default"));
        assert_eq!(c.session_setup(), [
            "ALTER SESSION SET NLS_DATE_FORMAT = 'YYYY-MM-DD HH24:MI:SS'",
            "ALTER SESSION SET NLS_TIMESTAMP_FORMAT = 'YYYY-MM-DD HH24:MI:SS.FF'",
            "ALTER SESSION SET NLS_TIMESTAMP_TZ_FORMAT = 'YYYY-MM-DD HH24:MI:SS.FF TZH:TZM'",
        ]);

        // A typed SET counts as changed; its command is the normal path.
        assert!(c.parse("SET FEEDBACK 6").is_empty());
        let cmd = c.command_for("linesize", &SettingValue::Int(120)).expect("command");
        assert_eq!(cmd, "SET LINESIZE 120");
        assert!(c.parse(&cmd).is_empty());
        assert_eq!(c.parse("SHOW LINESIZE"), vec![Step::Output("linesize 120".into())]);
        assert!(c.parse("SET HEADING OFF").is_empty());
        assert!(c.parse("COLUMN remarks FORMAT a40").is_empty());
        assert!(c.parse("DEFINE network = NFS").is_empty());
        c.set_session_names("NFS", "PODIMPL");
        let list = c.setting_list();
        assert_eq!(find(&list, "feedback").value, SettingValue::choice("6", FEEDBACK));
        assert!(find(&list, "feedback").is_changed());
        assert_eq!(find(&list, "column:REMARKS").command, "COLUMN REMARKS FORMAT A40");
        assert_eq!(find(&list, "define:NETWORK").command, "DEFINE NETWORK = 'NFS'");
        assert_eq!(find(&list, "define:_USER").read_only.as_deref(), Some("Set by Jnana"));
        // feedback, linesize, heading, the column and the variable.
        assert_eq!(c.changed_count(), 5);
        assert_eq!(c.remove_command("define:NETWORK").as_deref(), Some("UNDEFINE NETWORK"));
        assert_eq!(c.remove_command("define:_USER"), None);
        assert_eq!(c.remove_command("column:REMARKS").as_deref(), Some("COLUMN REMARKS CLEAR"));
        assert_eq!(c.reset_commands(false), ["SET LINESIZE 32767", "SET HEADING ON", "SET FEEDBACK ON", "COLUMN REMARKS CLEAR"]);
        assert_eq!(c.reset_commands(true).last().map(String::as_str), Some("UNDEFINE NETWORK"));
        for cmd in c.reset_commands(true) {
            c.parse(&cmd);
        }
        assert_eq!(c.changed_count(), 0);
        assert_eq!(c.command_for("define:_USER", &SettingValue::Text("x".into())), None);
        assert_eq!(c.command_for("nope", &SettingValue::Bool(true)), None);
        assert_eq!(c.command_for("linesize", &SettingValue::Int(0)), None);
    }

    #[test]
    fn oracle_nls_follows_alter_session() {
        let mut c = jnana(Engine::Oracle);
        let ok = |sql: &str| StatementResult {
            sql: sql.into(),
            outcome: Outcome::Affected(0),
            elapsed: Default::default(),
            error_kind: None,
            note: None,
            kind: crate::engine::StatementKind::Ddl,
            warnings: 0,
            sent: None,
        };
        c.observe(&ok("alter session set nls_date_format = 'DD-MON-RR'"), false);
        assert_eq!(c.settings().nls_date_format, "DD-MON-RR");
        assert!(find(&c.setting_list(), "nls_date_format").is_changed());
        assert_eq!(c.session_setup()[0], "ALTER SESSION SET NLS_DATE_FORMAT = 'DD-MON-RR'");
        assert_eq!(nls_setting("ALTER SESSION SET NLS_TIMESTAMP_FORMAT='HH24''x'''"), Some(("NLS_TIMESTAMP_FORMAT", "HH24'x'".into())));
        assert_eq!(nls_setting("alter session set nls_language = 'GERMAN'"), None);
    }

    #[test]
    fn postgres_settings() {
        let mut c = jnana(Engine::Postgres);
        assert_eq!(c.changed_count(), 0);
        let list = c.setting_list();
        assert_eq!(find(&list, "null").command, "\\pset null '(null)'");
        assert_eq!(find(&list, "linestyle").command, "\\pset linestyle unicode");
        assert_eq!(find(&list, "on_error_rollback").command, "\\set ON_ERROR_ROLLBACK off");
        assert_eq!(find(&list, "pager").read_only.as_deref(), Some("Jnana pages in the block"));
        assert_eq!(find(&list, "var:AUTOCOMMIT").read_only.as_deref(), Some("Jnana's"));
        assert_eq!(c.remove_command("var:AUTOCOMMIT"), None);
        c.parse("\\set status pending");
        c.parse("\\set ON_ERROR_STOP on");
        c.parse("\\pset linestyle ascii");
        let list = c.setting_list();
        assert_eq!(find(&list, "on_error_stop").value, SettingValue::Bool(true));
        assert_eq!(find(&list, "var:status").command, "\\set status 'pending'");
        assert!(list.iter().all(|s| s.key != "var:ON_ERROR_STOP"));
        assert_eq!(c.changed_count(), 3);
        assert_eq!(c.reset_commands(true), ["\\pset linestyle unicode", "\\set ON_ERROR_STOP off", "\\unset status"]);
        for cmd in c.reset_commands(true) {
            c.parse(&cmd);
        }
        assert_eq!(c.changed_count(), 0);
        c.parse("\\o out.txt");
        let output = c.setting_list().into_iter().find(|s| s.key.starts_with("output:")).expect("output entry");
        assert_eq!(c.remove_command(&output.key).as_deref(), Some("\\o"));
        assert_eq!(c.changed_count(), 0, "output to a file is not a changed setting");
    }

    #[test]
    fn mysql_startup_options_are_comment_lines() {
        let mut c = jnana(Engine::MySql);
        let list = c.setting_list();
        assert_eq!(find(&list, "warnings").value, SettingValue::Bool(true));
        assert_eq!(find(&list, "timing").read_only.as_deref(), Some("Fixed"));
        assert_eq!(find(&list, "null").read_only.as_deref(), Some("Fixed"));
        assert_eq!(find(&list, "tee").read_only.as_deref(), Some("Default"));
        let cmd = c.command_for("vertical", &SettingValue::Bool(true)).expect("command");
        assert_eq!(cmd, "-- vertical output: on (--vertical)");
        assert!(c.parse(&cmd).is_empty());
        assert!(c.settings().vertical);
        assert_eq!(c.changed_count(), 1);
        assert_eq!(c.reset_commands(false), ["-- vertical output: off (--vertical)"]);
        assert_eq!(c.command_for("delimiter", &SettingValue::Text("a b".into())), None);
        c.parse("tee out.txt");
        let tee = c.setting_list().into_iter().find(|s| s.key.starts_with("tee:")).expect("tee entry");
        assert_eq!(c.remove_command(&tee.key).as_deref(), Some("notee"));
    }

    #[test]
    fn preferences_rows_and_set() {
        let d = ConsoleDefaults::jnana(Engine::Oracle);
        let rows = d.setting_list(Engine::Oracle);
        // SQL*Plus's 13 and Jnana's "Colour results" (decision 16).
        assert_eq!(rows.len(), 14);
        assert_eq!(rows[0].command, "SET LINESIZE 32767");
        assert_eq!(rows[5].key, "colour_results", "the last Display row");
        assert!(rows.iter().all(|r| r.read_only.is_none()));
        let my = ConsoleDefaults::jnana(Engine::MySql).setting_list(Engine::MySql);
        assert_eq!(my[0].command, "--vertical (startup option; \\G per statement)");
        let mut d = d;
        assert_eq!(d.set(Engine::Oracle, "linesize", &SettingValue::Int(0)), Err("A number from 1 to 32767".into()));
        assert_eq!(d.set(Engine::Oracle, "linesize", &SettingValue::Text("200".into())), Ok(()));
        assert_eq!(d.linesize, 200);
        assert_eq!(d.set(Engine::Oracle, "feedback", &SettingValue::Text("6".into())), Ok(()));
        assert_eq!(d.feedback, Some(6));
        assert_eq!(d.set(Engine::Oracle, "whenever", &SettingValue::Text("exit rollback".into())), Ok(()));
        assert_eq!(d.whenever, OnError::Stop { then: Some(EndTxn::Rollback) });
        assert!(d.set(Engine::Oracle, "linestyle", &SettingValue::Text("ascii".into())).is_err());
        assert_eq!(TerminalDefaults::default().oracle, ConsoleDefaults::jnana(Engine::Oracle));
        let t: TerminalDefaults = serde_json::from_str(r#"{"oracle":{"linesize":200}}"#).expect("parse");
        assert_eq!((t.oracle.linesize, t.oracle.pagesize), (200, 50000));
        assert_eq!(Console::new_with(Engine::Oracle, &t.oracle).settings().linesize, 200);
        assert!(!ConsoleDefaults::native(Engine::Oracle).serveroutput, "SQL*Plus starts with SERVEROUTPUT off");
    }

    #[test]
    fn colour_results_is_a_display_default_on_everywhere() {
        // Decision 16: on by default; files saved before it read as on.
        let old: TerminalDefaults = serde_json::from_str(r#"{"oracle":{"linesize":200},"mysql":{}}"#).expect("parse");
        assert!(old.oracle.colour_results && old.mysql.colour_results && old.postgres.colour_results);
        for engine in [Engine::Oracle, Engine::Postgres, Engine::MySql] {
            let mut d = ConsoleDefaults::jnana(engine);
            assert!(d.colour_results, "{engine:?}");
            let list = d.setting_list(engine);
            let at = list.iter().position(|s| s.key == "colour_results").unwrap_or_else(|| panic!("{engine:?}: no row"));
            let row = &list[at];
            assert_eq!((row.group, row.label.as_str()), (SettingGroup::Display, "Colour results"));
            assert_eq!((&row.value, &row.default), (&SettingValue::Bool(true), &SettingValue::Bool(true)));
            assert_eq!(row.command, COLOUR_RESULTS_COMMAND);
            // The last Display row: the group stays in one piece.
            assert!(list[..at].iter().all(|s| s.group == SettingGroup::Display), "{engine:?}");
            assert!(list[at + 1..].iter().all(|s| s.group != SettingGroup::Display), "{engine:?}");
            // Switched off, per engine, and shown as changed.
            assert_eq!(d.set(engine, "colour_results", &SettingValue::Bool(false)), Ok(()));
            assert!(!d.colour_results);
            assert!(find(&d.setting_list(engine), "colour_results").is_changed());
            assert!(d.set(engine, "colour_results", &SettingValue::Text("blue".into())).is_err());
            // A terminal's own settings never list it, nor take it.
            let c = Console::new_with(engine, &d);
            assert!(c.setting_list().iter().all(|s| s.key != "colour_results"), "{engine:?}");
            assert_eq!(c.command_for("colour_results", &SettingValue::Bool(true)), None);
        }
        let mut t = TerminalDefaults::default();
        t.for_engine_mut(Engine::MySql).colour_results = false;
        let back: TerminalDefaults = serde_json::from_str(&serde_json::to_string(&t).expect("serialize")).expect("parse");
        assert!(!back.mysql.colour_results && back.oracle.colour_results);
    }

    /// Live 9 Dec: preferences.json held the old default timestamp format
    /// (FF3), written out by Jnana for every engine, so SYSTIMESTAMP still
    /// showed 3 digits. A saved old default loads as the new one (FF); a
    /// user's own format stays.
    #[test]
    fn the_old_default_timestamp_format_loads_as_the_new_one() {
        let old = r#"{"postgres":{"nls_timestamp_format":"YYYY-MM-DD HH24:MI:SS.FF3"},
            "mysql":{"nls_timestamp_format":"YYYY-MM-DD HH24:MI:SS.FF3"},
            "oracle":{"nls_timestamp_format":"YYYY-MM-DD HH24:MI:SS.FF3","linesize":200}}"#;
        let t: TerminalDefaults = serde_json::from_str(old).expect("parse");
        for d in [&t.postgres, &t.mysql, &t.oracle] {
            assert_eq!(d.nls_timestamp_format, "YYYY-MM-DD HH24:MI:SS.FF");
        }
        assert_eq!(t.oracle.linesize, 200, "the rest as saved");
        // A terminal opened with them sets the new formats.
        assert_eq!(Console::new_with(Engine::Oracle, &t.oracle).session_setup(), ConsoleDefaults::jnana(Engine::Oracle).session_setup(Engine::Oracle));
        // The user's own formats stay, FF3 among them when it isn't exactly the old default.
        for own in ["DD-MON-RR HH.MI.SSXFF3 AM", "YYYY-MM-DD HH24:MI:SS.FF3 TZR", "YYYY-MM-DD HH24:MI:SS", ""] {
            let json = format!(r#"{{"oracle":{{"nls_timestamp_format":{}}}}}"#, serde_json::to_string(own).expect("json"));
            let t: TerminalDefaults = serde_json::from_str(&json).expect("parse");
            assert_eq!(t.oracle.nls_timestamp_format, own);
        }
        // A saved terminal's own settings, the TZ variant too.
        assert_eq!(migrate_timestamp_tz_format("YYYY-MM-DD HH24:MI:SS.FF3 TZH:TZM".into()), "YYYY-MM-DD HH24:MI:SS.FF TZH:TZM");
        assert_eq!(migrate_timestamp_tz_format("HH24:MI TZR".into()), "HH24:MI TZR");
        let s: Settings = serde_json::from_str(
            r#"{"nls_timestamp_format":"YYYY-MM-DD HH24:MI:SS.FF3","nls_timestamp_tz_format":"YYYY-MM-DD HH24:MI:SS.FF3 TZH:TZM"}"#,
        )
        .expect("parse");
        assert_eq!((s.nls_timestamp_format.as_str(), s.nls_timestamp_tz_format.as_str()), ("YYYY-MM-DD HH24:MI:SS.FF", "YYYY-MM-DD HH24:MI:SS.FF TZH:TZM"));
        let s: Settings = serde_json::from_str(r#"{"nls_timestamp_tz_format":"DD-MON-RR HH.MI.SSXFF3 AM TZR"}"#).expect("parse");
        assert_eq!(s.nls_timestamp_tz_format, "DD-MON-RR HH.MI.SSXFF3 AM TZR");
        // Saved again, the new default is written.
        let back = serde_json::to_string(&t_default_oracle()).expect("serialize");
        assert!(back.contains("\"nls_timestamp_format\":\"YYYY-MM-DD HH24:MI:SS.FF\""), "{back}");
    }

    fn t_default_oracle() -> ConsoleDefaults {
        let t: TerminalDefaults = serde_json::from_str(r#"{"oracle":{"nls_timestamp_format":"YYYY-MM-DD HH24:MI:SS.FF3"}}"#).expect("parse");
        t.oracle
    }

    #[test]
    fn snapshot_and_restore() {
        let mut c = jnana(Engine::Oracle);
        c.set_width(140);
        for line in ["SET PAGESIZE 30", "COLUMN amount FORMAT 999,999.99", "DEFINE x = 'y'", "VARIABLE n NUMBER", "WHENEVER SQLERROR EXIT ROLLBACK"] {
            c.parse(line);
        }
        let json = serde_json::to_string(&c.snapshot()).expect("serialize");
        let mut r = Console::new(Engine::Oracle);
        r.set_width(90);
        r.restore(serde_json::from_str(&json).expect("deserialize"));
        assert_eq!(r.settings().pagesize, 30);
        assert_eq!(r.settings().width, Some(90), "the width is the terminal's own");
        assert_eq!(r.setting_list(), c.setting_list());
        assert_eq!(r.changed_count(), c.changed_count());
        assert_eq!(find(&r.setting_list(), "whenever").command, "WHENEVER SQLERROR EXIT ROLLBACK");
        // Unknown and missing fields are fine.
        let mut e = Console::new(Engine::Oracle);
        e.restore(serde_json::from_str(r#"{"future":1}"#).expect("deserialize"));
        assert_eq!(e.settings().linesize, 32767);
    }
}
