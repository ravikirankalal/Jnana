//! Query names as the palette reads them (phase 12): the `-- jnana: <name>`
//! line directly above a statement, and the name History keeps with each
//! query.
//!
//! The adapters to other owners' parts live here, each in one place:
//! [`above`] (TODO(phase12 12a): `jnana_db::names::above`) and
//! [`summary_name`] (TODO(phase12 schema 4): `QuerySummary::{name,
//! named_by}`, `RunRecord::name_was`).

use gpui_kit::SharedString;
use jnana_db::QuerySummary;

/// The comment prefix (`jnana_db::names::PREFIX`).
pub const PREFIX: &str = "-- jnana:";

/// Who wrote a name (`jnana_db::history::NamedBy`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NamedBy {
    Jnana,
    User,
    /// An agent, by its name ("Claude Code").
    Agent(String),
}

/// A query's name as its row and preview show it.
#[derive(Clone, Debug, PartialEq)]
pub struct QName {
    pub name: SharedString,
    pub by: NamedBy,
    /// The name it had before Jnana renamed it ("was …").
    pub was: Option<SharedString>,
    /// An agent's reason for the query (the preview's Why).
    pub why: Option<SharedString>,
}

impl QName {
    pub fn new(name: impl Into<SharedString>, by: NamedBy) -> Self {
        Self { name: name.into(), by, was: None, why: None }
    }

    /// What the row says after the name: "was …", "by Claude Code" or
    /// "your name"; nothing for a name Jnana wrote and kept.
    pub fn note(&self) -> Option<String> {
        if let Some(was) = &self.was {
            return Some(format!("was {was}"));
        }
        match &self.by {
            NamedBy::Jnana => None,
            NamedBy::User => Some("your name".into()),
            NamedBy::Agent(agent) => Some(format!("by {agent}")),
        }
    }

    /// The preview's first words: "Named by Jnana", "Named by you",
    /// "Named by Claude Code".
    pub fn named_by_line(&self) -> String {
        match &self.by {
            NamedBy::Jnana => "Named by Jnana".into(),
            NamedBy::User => "Named by you".into(),
            NamedBy::Agent(agent) => format!("Named by {agent}"),
        }
    }
}

/// What sits on the line directly above a statement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Above {
    Nothing,
    /// `-- jnana: X` → X.
    Jnana(String),
    /// Any other comment, its text without the comment marks ("daily
    /// check for support"): never a name.
    Other(String),
}

/// The comment on the line directly above the statement that starts at
/// byte `stmt_start` of `text`.
///
/// TODO(phase12 12a): replace with `jnana_db::names::above(text,
/// stmt_start, engine).0` once db-owner's part lands.
pub fn above(text: &str, stmt_start: usize) -> Above {
    let start = stmt_start.min(text.len());
    if !text.is_char_boundary(start) {
        return Above::Nothing;
    }
    // The statement's own line must hold nothing before it.
    let line_start = text[..start].rfind('\n').map(|i| i + 1).unwrap_or(0);
    if !text[line_start..start].trim().is_empty() || line_start == 0 {
        return Above::Nothing;
    }
    let before = &text[..line_start - 1];
    let prev_start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
    comment_line(before[prev_start..].trim_end_matches('\r'))
}

/// One line read as a comment, if it is one.
pub fn comment_line(line: &str) -> Above {
    let line = line.trim();
    if let Some(rest) = line.strip_prefix(PREFIX) {
        let name = rest.trim();
        // A table tab's file marker, not a name.
        if name.is_empty() || name.starts_with("table-tab") {
            return Above::Other(name.to_string());
        }
        return Above::Jnana(name.to_string());
    }
    let other = |s: &str| Above::Other(s.trim().to_string());
    if let Some(rest) = line.strip_prefix("--") {
        return other(rest);
    }
    if let Some(rest) = line.strip_prefix("/*") {
        return other(rest.trim_end_matches("*/"));
    }
    if let Some(rest) = line.strip_prefix('#') {
        return other(rest);
    }
    if line.len() >= 3 && line[..3].eq_ignore_ascii_case("rem") && line[3..].starts_with([' ', '\t']) || line.eq_ignore_ascii_case("rem") {
        return other(&line[3..]);
    }
    if line.ends_with("*/") {
        return other(line.trim_end_matches("*/"));
    }
    Above::Nothing
}

/// A statement's text that starts with its comment line (as some runs
/// were recorded): the name, and the statement after it.
pub fn leading(sql: &str) -> (Above, &str) {
    let trimmed = sql.trim_start();
    let (first, rest) = match trimmed.split_once('\n') {
        Some((first, rest)) => (first, rest),
        None => return (Above::Nothing, sql),
    };
    match comment_line(first) {
        Above::Jnana(name) => (Above::Jnana(name), rest),
        _ => (Above::Nothing, sql),
    }
}

/// The name History keeps for a query.
///
/// TODO(phase12 schema 4): read `summary.name` / `summary.named_by` (and
/// the latest run's `name_was`) once db-owner's History lands; until then
/// only a name recorded inside the run's own text is found.
pub fn summary_name(summary: &QuerySummary) -> Option<QName> {
    match leading(&summary.text).0 {
        Above::Jnana(name) => Some(QName::new(name, NamedBy::Jnana)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_directly_above_names_the_statement() {
        let text = "select 1;\n\n-- jnana: Orders still open, by status\nselect status from orders;";
        let at = text.find("select status").unwrap();
        assert_eq!(above(text, at), Above::Jnana("Orders still open, by status".into()));
        assert_eq!(above(text, 0), Above::Nothing, "the first line has nothing above");
        let gap = "-- jnana: X\n\nselect 1";
        assert_eq!(above(gap, gap.find("select").unwrap()), Above::Nothing, "a blank line between is not above");
        let indented = "  -- jnana: X\n  select 1";
        assert_eq!(above(indented, indented.find("select").unwrap()), Above::Jnana("X".into()));
    }

    #[test]
    fn other_comments_are_never_names() {
        assert_eq!(comment_line("-- daily check for support"), Above::Other("daily check for support".into()));
        assert_eq!(comment_line("-- name: GetOrders :many"), Above::Other("name: GetOrders :many".into()), "sqlc");
        assert_eq!(comment_line("/* totals */"), Above::Other("totals".into()));
        assert_eq!(comment_line("# mysql note"), Above::Other("mysql note".into()));
        assert_eq!(comment_line("REM oracle note"), Above::Other("oracle note".into()));
        assert!(matches!(comment_line("-- jnana: table-tab connection=x table=public.orders"), Above::Other(_)), "the table tab marker");
        assert_eq!(comment_line("select 1"), Above::Nothing);
        assert_eq!(comment_line("remove"), Above::Nothing);
    }

    #[test]
    fn a_run_s_text_may_carry_its_name() {
        let (name, rest) = leading("-- jnana: Top products\nselect 1");
        assert_eq!(name, Above::Jnana("Top products".into()));
        assert_eq!(rest, "select 1");
        assert_eq!(leading("select 1").0, Above::Nothing);
    }

    #[test]
    fn notes_read_as_drawn() {
        let mut q = QName::new("Approved refunds in the last 30 days", NamedBy::Jnana);
        assert_eq!(q.note(), None);
        assert_eq!(q.named_by_line(), "Named by Jnana");
        q.was = Some("Refunds in the last 7 days".into());
        assert_eq!(q.note().as_deref(), Some("was Refunds in the last 7 days"));
        let agent = QName::new("Customers with more than two refunds", NamedBy::Agent("Claude Code".into()));
        assert_eq!(agent.note().as_deref(), Some("by Claude Code"));
        assert_eq!(agent.named_by_line(), "Named by Claude Code");
        assert_eq!(QName::new("x", NamedBy::User).note().as_deref(), Some("your name"));
    }
}
