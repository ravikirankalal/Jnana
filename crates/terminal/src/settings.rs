//! The terminal settings sheet's model (#76, decision 14, boards 6.4–6.7):
//! the console's settings as rows (label, command, control, tag), the two
//! columns of groups each engine shows, the filter, the "N changed" words
//! and what Reset to defaults runs. Pure, so it is tested without a window.
//!
//! The console describes each setting and the command that sets it; the
//! sheet never changes a value itself: it runs that command in the
//! transcript, so a typed SET and a change in the sheet are the same thing.

use jnana_db::Engine;

pub use jnana_db::console::{SettingGroup, SettingInfo, SettingValue};

/// How a row's value is changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Control {
    /// On or off: a switch.
    Switch(bool),
    /// One of a few words: a menu.
    Choice { value: String, options: Vec<String> },
    /// Typed: a text field (applied with Enter or on leaving it).
    Text(String),
    /// Shown, not changed here.
    ReadOnly(String),
    /// A COLUMN format, a variable, a tee file: shown with a remove button.
    Entry(String),
}

/// The small tag beside a row's label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tag {
    Default,
    /// "Changed · default 32767" (ochre), with a reset arrow.
    Changed { default: String },
    /// A COLUMN format or a tee file set in this terminal.
    SetHere,
    /// A variable defined in this terminal.
    DefinedHere,
    /// Why it is read only ("Jnana's", "Set by Jnana", "Fixed"…).
    ReadOnly(String),
}

impl Tag {
    pub fn text(&self) -> String {
        match self {
            Tag::Default => "Default".into(),
            Tag::Changed { default } => format!("Changed · default {default}"),
            Tag::SetHere => "Set here".into(),
            Tag::DefinedHere => "Defined here".into(),
            Tag::ReadOnly(why) => why.clone(),
        }
    }

    /// Drawn in the warning colour on its tint.
    pub fn is_change(&self) -> bool {
        matches!(self, Tag::Changed { .. } | Tag::SetHere | Tag::DefinedHere)
    }
}

/// One row of the sheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub key: String,
    pub group: SettingGroup,
    pub label: String,
    /// The native command for the value now ("SET LINESIZE 32767").
    pub command: String,
    pub control: Control,
    pub tag: Tag,
    /// What a new terminal starts with, for the reset arrow.
    pub default: SettingValue,
    /// What the ✕ of an entry runs ("UNDEFINE network").
    pub remove: Option<String>,
    /// Counts in "N changed" (the console's [`SettingInfo::is_changed`]):
    /// a SPOOL, `\o` or tee file shows "Set here" but never counts.
    pub counts: bool,
}

impl Row {
    /// Changed from the default, so it counts and the reset arrow shows.
    pub fn can_reset(&self) -> bool {
        matches!(self.tag, Tag::Changed { .. })
    }

    /// A defined variable (kept by Reset unless asked).
    pub fn is_variable(&self) -> bool {
        self.tag == Tag::DefinedHere
    }
}

/// A value as the sheet shows it: "on"/"off" (or "ON"/"OFF" on Oracle),
/// the number, the text, the choice.
pub fn word(value: &SettingValue, engine: Engine) -> String {
    match value {
        SettingValue::Bool(b) => match (b, engine == Engine::Oracle) {
            (true, true) => "ON".into(),
            (false, true) => "OFF".into(),
            (true, false) => "on".into(),
            (false, false) => "off".into(),
        },
        SettingValue::Int(n) => n.to_string(),
        SettingValue::Text(t) => t.clone(),
        SettingValue::Choice { value, .. } => value.clone(),
    }
}

/// The value a text field's `text` stands for, in the kind of `like` (a
/// number stays a number); `None` when it doesn't parse.
pub fn parse_value(text: &str, like: &SettingValue) -> Option<SettingValue> {
    let text = text.trim();
    match like {
        SettingValue::Int(_) => text.parse().ok().map(SettingValue::Int),
        SettingValue::Text(_) => Some(SettingValue::Text(text.to_string())),
        SettingValue::Bool(_) => match text.to_ascii_lowercase().as_str() {
            "on" | "true" | "1" => Some(SettingValue::Bool(true)),
            "off" | "false" | "0" => Some(SettingValue::Bool(false)),
            _ => None,
        },
        SettingValue::Choice { options, .. } => {
            options.iter().find(|o| o.eq_ignore_ascii_case(text)).map(|o| SettingValue::Choice { value: o.clone(), options: options.clone() })
        }
    }
}

/// The sheet's rows from the console's list; `remove` gives an entry's
/// removal command.
pub fn rows(list: Vec<SettingInfo>, engine: Engine, remove: impl Fn(&str) -> Option<String>) -> Vec<Row> {
    list.into_iter()
        .map(|s| {
            let entry = s.key.contains(':') && s.read_only.is_none();
            let variable = matches!(s.key.split_once(':'), Some(("var" | "define", _)));
            let (control, tag) = match (&s.read_only, entry) {
                (Some(why), _) => (Control::ReadOnly(word(&s.value, engine)), Tag::ReadOnly(why.clone())),
                (None, true) => (Control::Entry(word(&s.value, engine)), if variable { Tag::DefinedHere } else { Tag::SetHere }),
                (None, false) => {
                    let control = match &s.value {
                        SettingValue::Bool(b) => Control::Switch(*b),
                        SettingValue::Choice { value, options } => Control::Choice { value: value.clone(), options: options.clone() },
                        other => Control::Text(word(other, engine)),
                    };
                    let tag = if s.value == s.default { Tag::Default } else { Tag::Changed { default: word(&s.default, engine) } };
                    (control, tag)
                }
            };
            let remove = if entry { remove(&s.key) } else { None };
            let counts = s.is_changed();
            Row { key: s.key, group: s.group, label: s.label, command: s.command, control, tag, default: s.default, remove, counts }
        })
        .collect()
}

/// The key of Jnana's own Colour results row (no client command).
pub const COLOUR_RESULTS: &str = "jnana.colour_results";

/// Jnana's Colour results row, last in the Display group: a switch (its
/// `default` from Preferences › Terminal, on unless changed there); values
/// in their type's tone. It runs no command and doesn't count in "N
/// changed" (that counts the client's settings).
pub fn colour_row(on: bool, default: bool, engine: Engine) -> Row {
    let tag = if on == default { Tag::Default } else { Tag::Changed { default: word(&SettingValue::Bool(default), engine) } };
    let default = SettingValue::Bool(default);
    Row {
        key: COLOUR_RESULTS.into(),
        group: SettingGroup::Display,
        label: "Colour results".into(),
        command: "Jnana: numbers, booleans, dates and JSON in their colours".into(),
        control: Control::Switch(on),
        tag,
        default,
        remove: None,
        counts: false,
    }
}

/// The group's heading.
pub fn group_label(group: SettingGroup) -> &'static str {
    match group {
        SettingGroup::Display => "Display",
        SettingGroup::Output => "Output",
        SettingGroup::Variables => "Variables",
        SettingGroup::Behaviour => "Behaviour",
        SettingGroup::Session => "Session",
    }
}

/// The groups of each of the sheet's two columns, as the canvas draws
/// them per engine.
pub fn columns(engine: Engine) -> [&'static [SettingGroup]; 2] {
    use SettingGroup::*;
    match engine {
        Engine::Oracle => [&[Display, Behaviour, Session], &[Output, Variables]],
        Engine::Postgres => [&[Display], &[Output, Variables, Behaviour]],
        Engine::MySql => [&[Display, Behaviour], &[Output, Variables]],
    }
}

/// "Add a column format" / "Add a variable" under a group, when the
/// client has the command (the button puts its start in the prompt).
pub fn add_action(engine: Engine, group: SettingGroup) -> Option<(&'static str, &'static str)> {
    match (engine, group) {
        (Engine::Oracle, SettingGroup::Display) => Some(("Add a column format", "COLUMN name FORMAT A20")),
        (Engine::Oracle, SettingGroup::Variables) => Some(("Add a variable", "DEFINE name = value")),
        (Engine::Postgres, SettingGroup::Variables) => Some(("Add a variable", "\\set name value")),
        _ => None,
    }
}

/// Whether `row` matches the sheet's filter (label, command or value, any
/// case); an empty filter matches all.
pub fn matches(row: &Row, filter: &str) -> bool {
    let f = filter.trim().to_lowercase();
    if f.is_empty() {
        return true;
    }
    let value = match &row.control {
        Control::Switch(b) => if *b { "on" } else { "off" }.to_string(),
        Control::Choice { value, .. } => value.clone(),
        Control::Text(t) | Control::ReadOnly(t) | Control::Entry(t) => t.clone(),
    };
    [row.label.as_str(), row.command.as_str(), value.as_str()].iter().any(|s| s.to_lowercase().contains(&f))
}

/// How many settings differ from the defaults: changed values, COLUMN
/// formats and defined variables (not Jnana's read-only values, not output
/// to a file).
pub fn changed(rows: &[Row]) -> usize {
    rows.iter().filter(|r| r.counts).count()
}

/// The status header's "2 changed" (empty at the defaults) and the sheet's
/// "2 changed in this terminal" / "All defaults".
pub fn changed_words(n: usize) -> (String, String) {
    if n == 0 { (String::new(), "All defaults".into()) } else { (format!("{n} changed"), format!("{n} changed in this terminal")) }
}

/// The reset dialog's checkbox: "Also remove the variable network" / "Also
/// remove 2 variables: network, region".
pub fn also_remove_text(names: &[String]) -> String {
    match names {
        [one] => format!("Also remove the variable {one}"),
        many => format!("Also remove {} variables: {}", many.len(), many.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(key: &str, value: SettingValue, default: SettingValue, read_only: Option<&str>) -> SettingInfo {
        SettingInfo { key: key.into(), group: SettingGroup::Display, label: key.into(), value, default, command: format!("SET {key}"), read_only: read_only.map(Into::into) }
    }

    #[test]
    fn rows_get_their_control_and_tag() {
        let list = vec![
            info("linesize", SettingValue::Int(80), SettingValue::Int(32767), None),
            info("timing", SettingValue::Bool(false), SettingValue::Bool(false), None),
            info("autocommit", SettingValue::Text("Off".into()), SettingValue::Text("Off".into()), Some("Jnana's")),
            info("column:REMARKS", SettingValue::Text("A40".into()), SettingValue::Text("A40".into()), None),
            info("define:network", SettingValue::Text("NFS".into()), SettingValue::Text("NFS".into()), None),
            info("spool:/tmp/out.txt", SettingValue::Text("/tmp/out.txt".into()), SettingValue::Text(String::new()), None),
        ];
        let rows = rows(list, Engine::Oracle, |k| Some(format!("remove {k}")));
        assert_eq!(rows[0].control, Control::Text("80".into()));
        assert_eq!(rows[0].tag.text(), "Changed · default 32767");
        assert!(rows[0].can_reset());
        assert_eq!((rows[1].control.clone(), rows[1].tag.clone()), (Control::Switch(false), Tag::Default));
        assert_eq!(rows[2].tag, Tag::ReadOnly("Jnana's".into()));
        assert_eq!((rows[3].tag.text(), rows[3].remove.as_deref()), ("Set here".into(), Some("remove column:REMARKS")));
        assert!(rows[4].is_variable() && rows[4].tag.text() == "Defined here");
        assert_eq!((rows[5].tag.text(), rows[5].remove.as_deref(), rows[5].counts), ("Set here".into(), Some("remove spool:/tmp/out.txt"), false));
        assert_eq!(changed(&rows), 3, "linesize, the COLUMN format and the variable; never the spool file");
        assert_eq!(changed_words(3), ("3 changed".into(), "3 changed in this terminal".into()));
        assert_eq!(changed_words(0).1, "All defaults");
    }

    #[test]
    fn colour_results_is_a_switch_on_by_default_that_never_counts() {
        let on = colour_row(true, true, Engine::Postgres);
        assert_eq!((on.group, on.control.clone(), on.tag.clone(), on.counts), (SettingGroup::Display, Control::Switch(true), Tag::Default, false));
        assert_eq!(colour_row(false, false, Engine::MySql).tag, Tag::Default, "off in Preferences");
        let off = colour_row(false, true, Engine::Oracle);
        assert_eq!(off.tag, Tag::Changed { default: "ON".into() });
        assert!(off.can_reset());
        assert!(matches(&off, "colour"));
        assert_eq!(changed(&[on, off]), 0);
    }

    #[test]
    fn the_filter_reads_labels_commands_and_values() {
        let rows = rows(vec![info("null", SettingValue::Text("(null)".into()), SettingValue::Text("(null)".into()), None)], Engine::Postgres, |_| None);
        assert!(matches(&rows[0], "NULL") && matches(&rows[0], "set n") && matches(&rows[0], "") && !matches(&rows[0], "border"));
    }

    #[test]
    fn typed_values_keep_their_kind() {
        assert_eq!(parse_value(" 200 ", &SettingValue::Int(80)), Some(SettingValue::Int(200)));
        assert_eq!(parse_value("wide", &SettingValue::Int(80)), None);
        let c = SettingValue::Choice { value: "off".into(), options: vec!["off".into(), "auto".into()] };
        assert_eq!(parse_value("AUTO", &c), Some(SettingValue::Choice { value: "auto".into(), options: vec!["off".into(), "auto".into()] }));
        assert_eq!(also_remove_text(&["network".into()]), "Also remove the variable network");
        assert_eq!(also_remove_text(&["a".into(), "b".into()]), "Also remove 2 variables: a, b");
    }

    #[test]
    fn switches_take_the_clients_words_and_bad_text_is_refused() {
        let b = SettingValue::Bool(false);
        for (text, want) in [("on", Some(true)), (" TRUE ", Some(true)), ("1", Some(true)), ("Off", Some(false)), ("0", Some(false)), ("yes", None)] {
            assert_eq!(parse_value(text, &b), want.map(SettingValue::Bool), "{text}");
        }
        let c = SettingValue::Choice { value: "off".into(), options: vec!["off".into(), "auto".into()] };
        assert_eq!(parse_value("sometimes", &c), None);
        assert_eq!(parse_value(" 12abc", &SettingValue::Int(1)), None);
        assert_eq!(parse_value("  (none) ", &SettingValue::Text(String::new())), Some(SettingValue::Text("(none)".into())));
        // Oracle says ON/OFF, the others on/off.
        assert_eq!((word(&SettingValue::Bool(true), Engine::Oracle), word(&SettingValue::Bool(false), Engine::MySql)), ("ON".into(), "off".into()));
    }

    #[test]
    fn the_sheets_counts_columns_and_add_buttons() {
        assert_eq!(changed_words(0), (String::new(), "All defaults".into()));
        assert_eq!(changed_words(2), ("2 changed".into(), "2 changed in this terminal".into()));
        // Every group shows in exactly one column, on every engine.
        for engine in [Engine::Postgres, Engine::MySql, Engine::Oracle] {
            let [left, right] = columns(engine);
            assert!(left.iter().all(|g| !right.contains(g)), "{engine:?}");
        }
        assert_eq!(add_action(Engine::Postgres, SettingGroup::Variables), Some(("Add a variable", "\\set name value")));
        assert_eq!(add_action(Engine::MySql, SettingGroup::Variables), None);
        assert_eq!(add_action(Engine::Oracle, SettingGroup::Display).map(|a| a.0), Some("Add a column format"));
        // A switch matches its on/off word.
        let rows = rows(vec![info("timing", SettingValue::Bool(true), SettingValue::Bool(false), None)], Engine::Postgres, |_| None);
        assert!(matches(&rows[0], "ON") && !matches(&rows[0], "off"));
    }
}
