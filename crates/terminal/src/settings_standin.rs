//! TEMPORARY stand-in for db-owner's console settings API (#76), deleted
//! when it lands: the same shapes as `jnana_db::console::{SettingGroup,
//! SettingValue, SettingInfo}` and the `Console` methods the sheet calls
//! (`setting_list`, `command_for`, `remove_command`, `reset_commands`,
//! `changed_count`), built from the committed `Console::settings()` only.
//! Variables and DEFINEs aren't visible from there, so none are listed.

use jnana_db::Engine;
use jnana_db::console::{Console, Expanded, PgFormat, SqlFormat};

/// Where a setting is listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingGroup {
    Display,
    Output,
    Variables,
    Behaviour,
    /// Oracle's session settings (NLS formats), sent at connect.
    Session,
}

/// A setting's value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingValue {
    Bool(bool),
    Int(i64),
    Text(String),
    Choice { value: String, options: Vec<String> },
}

impl SettingValue {
    fn choice(value: &str, options: &[&str]) -> Self {
        Self::Choice { value: value.to_string(), options: options.iter().map(|o| o.to_string()).collect() }
    }
}

/// One setting of a terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingInfo {
    pub key: String,
    pub group: SettingGroup,
    pub label: String,
    pub value: SettingValue,
    pub default: SettingValue,
    pub command: String,
    /// Why it can't be changed here ("Jnana's", "Fixed"…); `None`: settable.
    pub read_only: Option<String>,
}

fn row(key: &str, group: SettingGroup, label: &str, value: SettingValue, default: SettingValue, command: String) -> SettingInfo {
    SettingInfo { key: key.into(), group, label: label.into(), value, default, command, read_only: None }
}

fn fixed(key: &str, group: SettingGroup, label: &str, value: &str, command: &str, why: &str) -> SettingInfo {
    SettingInfo {
        key: key.into(),
        group,
        label: label.into(),
        value: SettingValue::Text(value.into()),
        default: SettingValue::Text(value.into()),
        command: command.into(),
        read_only: Some(why.into()),
    }
}

fn on_off(b: bool, upper: bool) -> String {
    match (b, upper) {
        (true, true) => "ON".into(),
        (false, true) => "OFF".into(),
        (true, false) => "on".into(),
        (false, false) => "off".into(),
    }
}

/// `Console::setting_list`.
pub fn setting_list(console: &Console) -> Vec<SettingInfo> {
    use SettingGroup::*;
    use SettingValue::*;
    let s = console.settings();
    match console.engine() {
        Engine::Oracle => {
            let feedback = s.feedback.map_or("OFF".to_string(), |n| if n == 1 { "ON".into() } else { n.to_string() });
            let format = if s.sqlformat == SqlFormat::Csv { "csv" } else { "ansiconsole" };
            let mut out = vec![
                row("linesize", Display, "Line size", Int(s.linesize as i64), Int(32767), format!("SET LINESIZE {}", s.linesize)),
                row("pagesize", Display, "Page size", Int(s.pagesize as i64), Int(50000), format!("SET PAGESIZE {}", s.pagesize)),
                row("sqlformat", Display, "Output format", SettingValue::choice(format, &["ansiconsole", "default", "csv"]), SettingValue::choice("ansiconsole", &["ansiconsole", "default", "csv"]), format!("SET SQLFORMAT {format}")),
                row("null", Display, "Null shown as", Text(s.null.clone()), Text("(null)".into()), format!("SET NULL \"{}\"", s.null)),
            ];
            out.extend(s.columns.iter().filter_map(|(name, c)| {
                let f = c.format.clone()?;
                Some(row(&format!("column:{name}"), Display, &format!("Column {name}"), Text(f.clone()), Text(f.clone()), format!("COLUMN {} FORMAT {f}", name.to_ascii_lowercase())))
            }));
            out.extend([
                row("feedback", Output, "Row count feedback", SettingValue::choice(&feedback, &["ON", "OFF"]), SettingValue::choice("ON", &["ON", "OFF"]), format!("SET FEEDBACK {feedback}")),
                row("timing", Output, "Timing", Bool(s.timing), Bool(false), format!("SET TIMING {}", on_off(s.timing, true))),
                row("serveroutput", Output, "Server output", Bool(s.serveroutput), Bool(true), format!("SET SERVEROUTPUT {}", on_off(s.serveroutput, true))),
                fixed("spool", Output, "Spool to a file", "Off", "SPOOL file … SPOOL OFF", "Default"),
                row("define", Variables, "Substitution with &", Bool(s.define.is_some()), Bool(true), format!("SET DEFINE {}", on_off(s.define.is_some(), true))),
                row("verify", Variables, "Print old and new lines", Bool(s.verify), Bool(false), format!("SET VERIFY {}", on_off(s.verify, true))),
                fixed("define:_USER", Variables, "_USER", "", "DEFINE _USER", "Set by Jnana"),
                fixed("autocommit", Behaviour, "Autocommit", "Off", "SET AUTOCOMMIT", "Jnana's"),
                row("nls_date_format", Session, "Date format", Text("YYYY-MM-DD HH24:MI:SS".into()), Text("YYYY-MM-DD HH24:MI:SS".into()), "ALTER SESSION SET NLS_DATE_FORMAT = 'YYYY-MM-DD HH24:MI:SS'".into()),
                row("nls_timestamp_format", Session, "Timestamps", Text("YYYY-MM-DD HH24:MI:SS.FF3".into()), Text("YYYY-MM-DD HH24:MI:SS.FF3".into()), "ALTER SESSION SET NLS_TIMESTAMP_FORMAT = 'YYYY-MM-DD HH24:MI:SS.FF3'".into()),
            ]);
            out
        }
        Engine::Postgres => {
            let x = match s.expanded {
                Expanded::Off => "off",
                Expanded::On => "on",
                Expanded::Auto => "auto",
            };
            let format = match s.format {
                PgFormat::Aligned => "aligned",
                PgFormat::Unaligned => "unaligned",
                PgFormat::Csv => "csv",
            };
            vec![
                row("expanded", Display, "Expanded display", SettingValue::choice(x, &["off", "on", "auto"]), SettingValue::choice("off", &["off", "on", "auto"]), format!("\\x {x}")),
                row("format", Display, "Format", SettingValue::choice(format, &["aligned", "unaligned", "csv"]), SettingValue::choice("aligned", &["aligned", "unaligned", "csv"]), format!("\\pset format {format}")),
                row("border", Display, "Border", SettingValue::choice(&s.border.to_string(), &["0", "1", "2"]), SettingValue::choice("1", &["0", "1", "2"]), format!("\\pset border {}", s.border)),
                row("null", Display, "Null shown as", Text(s.null.clone()), Text("(null)".into()), format!("\\pset null '{}'", s.null)),
                row("footer", Display, "Row count footer", Bool(s.footer), Bool(true), format!("\\pset footer {}", on_off(s.footer, false))),
                fixed("pager", Display, "Pager", "Off", "\\pset pager", "Jnana pages in the block"),
                row("timing", Output, "Timing", Bool(s.timing), Bool(false), format!("\\timing {}", on_off(s.timing, false))),
                fixed("output", Output, "Output to", "This terminal", "\\o file … \\o", "Default"),
                fixed("var:AUTOCOMMIT", Variables, "AUTOCOMMIT", "on", "\\set AUTOCOMMIT", "Jnana's"),
                row("on_error_stop", Behaviour, "Stop a script on error", Bool(false), Bool(false), "\\set ON_ERROR_STOP off".into()),
            ]
        }
        Engine::MySql => vec![
            row("vertical", Display, "Vertical output for every result", Bool(s.expanded == Expanded::On), Bool(false), "--vertical · \\G does it per statement".into()),
            row("auto_vertical", Display, "Vertical when wider than the tab", Bool(s.expanded == Expanded::Auto), Bool(false), "--auto-vertical-output".into()),
            fixed("borders", Display, "Table borders", "+---+ boxes", "fixed by the client", "Fixed"),
            fixed("null", Display, "Null shown as", "NULL", "fixed by the client", "Fixed"),
            row("abort_source_on_error", Behaviour, "Stop source on error", Bool(false), Bool(false), "--abort-source-on-error".into()),
            fixed("autocommit", Behaviour, "Autocommit", "on", "SET autocommit", "Jnana's"),
            row("warnings", Output, "Show warnings after each statement", Bool(true), Bool(true), "warnings".into()),
            fixed("timing", Output, "Timing", "Always", "(0.006 sec) after each result", "Fixed"),
            row("delimiter", Variables, "Delimiter", Text(";".into()), Text(";".into()), "delimiter ;".into()),
        ],
    }
}

/// `Console::command_for`.
pub fn command_for(console: &Console, key: &str, value: &SettingValue) -> Option<String> {
    let word = match value {
        SettingValue::Bool(b) => on_off(*b, console.engine() == Engine::Oracle),
        SettingValue::Int(n) => n.to_string(),
        SettingValue::Text(t) => t.clone(),
        SettingValue::Choice { value, .. } => value.clone(),
    };
    let label = || setting_list(console).into_iter().find(|s| s.key == key).map(|s| s.label.to_lowercase()).unwrap_or_default();
    Some(match (console.engine(), key) {
        (Engine::Oracle, "null") => format!("SET NULL \"{word}\""),
        (Engine::Oracle, "nls_date_format") => format!("ALTER SESSION SET NLS_DATE_FORMAT = '{word}'"),
        (Engine::Oracle, "nls_timestamp_format") => format!("ALTER SESSION SET NLS_TIMESTAMP_FORMAT = '{word}'"),
        (Engine::Oracle, k) => format!("SET {} {word}", k.to_ascii_uppercase()),
        (Engine::Postgres, "expanded") => format!("\\x {word}"),
        (Engine::Postgres, "timing") => format!("\\timing {word}"),
        (Engine::Postgres, "null") => format!("\\pset null '{word}'"),
        (Engine::Postgres, "on_error_stop") => format!("\\set ON_ERROR_STOP {word}"),
        (Engine::Postgres, k) => format!("\\pset {k} {word}"),
        (Engine::MySql, "warnings") => if word == "on" { "warnings".into() } else { "nowarning".into() },
        (Engine::MySql, "delimiter") => format!("delimiter {word}"),
        (Engine::MySql, k) => format!("-- {}: {word} (--{})", label(), k.replace('_', "-")),
    })
}

/// `Console::remove_command`: what the ✕ beside an entry runs.
pub fn remove_command(console: &Console, key: &str) -> Option<String> {
    let (kind, name) = key.split_once(':')?;
    match (console.engine(), kind) {
        (Engine::Oracle, "define") => Some(format!("UNDEFINE {name}")),
        (Engine::Oracle, "column") => Some(format!("COLUMN {} CLEAR", name.to_ascii_lowercase())),
        (Engine::Postgres, "var") => Some(format!("\\unset {name}")),
        _ => None,
    }
}

/// Whether `info` differs from what a new terminal starts with.
pub fn is_changed(info: &SettingInfo) -> bool {
    info.read_only.is_none() && (info.key.contains(':') || info.value != info.default)
}

/// `Console::changed_count`.
pub fn changed_count(console: &Console) -> usize {
    setting_list(console).iter().filter(|s| is_changed(s)).count()
}

/// `Console::reset_commands`: back to the defaults, COLUMN formats
/// cleared, variables removed only with `also_vars`.
pub fn reset_commands(console: &Console, also_vars: bool) -> Vec<String> {
    setting_list(console)
        .into_iter()
        .filter(is_changed)
        .filter_map(|s| match s.key.split_once(':') {
            Some(("column", _)) => remove_command(console, &s.key),
            Some(_) if also_vars => remove_command(console, &s.key),
            Some(_) => None,
            None => command_for(console, &s.key, &s.default),
        })
        .collect()
}
