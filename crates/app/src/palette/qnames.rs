//! Query names as the palette reads them (phase 12): the `-- jnana: <name>`
//! line directly above a statement, and the name History keeps with each
//! query.
//!
//! The adapters to other owners' parts live here, each in one place:
//! [`above`] reads `jnana_db::names::above` (keeping another comment's
//! text, which the row shows as "Your comment: …"), and [`summary_name`]
//! History's name (schema 4).

use gpui_kit::SharedString;
use jnana_db::{Engine, QuerySummary, RunRecord};

pub use jnana_db::names::PREFIX;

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

/// The comment directly above the statement that starts at byte
/// `stmt_start` of `text` (`jnana_db::names::above`), another comment with
/// its text.
pub fn above(text: &str, stmt_start: usize, engine: Engine) -> Above {
    use jnana_db::names::Above as A;
    match jnana_db::names::above(text, stmt_start.min(text.len()), engine) {
        (A::Nothing, _) => Above::Nothing,
        (A::Jnana(name), _) => Above::Jnana(name),
        (A::OtherComment, range) => {
            let comment = range.and_then(|r| text.get(r)).unwrap_or_default();
            let first = comment.lines().find(|l| !l.trim().is_empty()).unwrap_or_default();
            match comment_line(first) {
                Above::Other(text) => Above::Other(text),
                _ => Above::Other(String::new()),
            }
        }
    }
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

/// The palette's copy of who wrote a name.
pub fn named_by(by: &jnana_db::history::NamedBy) -> NamedBy {
    use jnana_db::history::NamedBy as B;
    match by {
        B::Jnana => NamedBy::Jnana,
        B::User => NamedBy::User,
        B::Agent(agent) => NamedBy::Agent(agent.clone()),
    }
}

/// The name History keeps for a query (schema 4), with the name its latest
/// run replaced; else a name recorded inside the run's own text.
pub fn summary_name(summary: &QuerySummary, last: Option<&RunRecord>) -> Option<QName> {
    let mut q = match (&summary.name, leading(&summary.text).0) {
        (Some(name), _) if !name.trim().is_empty() => {
            QName::new(name.clone(), summary.named_by.as_ref().map(named_by).unwrap_or(NamedBy::Jnana))
        }
        (_, Above::Jnana(name)) => QName::new(name, NamedBy::Jnana),
        _ => return None,
    };
    q.was = last.and_then(|r| r.name_was.clone()).filter(|w| !w.trim().is_empty() && *w != q.name.as_ref()).map(Into::into);
    // An agent's reason for its latest run: the preview's Why.
    q.why = last.and_then(|r| r.reason.clone()).filter(|w| !w.trim().is_empty()).map(Into::into);
    // An agent is named as it registered for the run ("by Qa25Bot"), not
    // by its client's product ("by Claude Code"), as its tab and the
    // Agent page name it (Run 8). Older runs keep what History has.
    if let NamedBy::Agent(agent) = &mut q.by
        && let Some(registered) = last.and_then(|r| r.agent_name.as_deref()).map(str::trim).filter(|n| !n.is_empty())
    {
        *agent = registered.to_string();
    }
    Some(q)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_directly_above_names_the_statement() {
        let text = "select 1;\n\n-- jnana: Orders still open, by status\nselect status from orders;";
        let at = text.find("select status").unwrap();
        let pg = Engine::Postgres;
        assert_eq!(above(text, 0, pg), Above::Nothing, "the first line has nothing above");
        assert_eq!(above(text, at, pg), Above::Jnana("Orders still open, by status".into()), "jnana_db::names reads it the same");
        let note = "-- daily check for support\nselect 1";
        assert_eq!(above(note, note.find("select").unwrap(), pg), Above::Other("daily check for support".into()));
        let marker = "-- jnana: table-tab connection=x\nselect 1";
        assert!(matches!(above(marker, marker.find("select").unwrap(), pg), Above::Other(_)), "the table tab marker");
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

    /// Run 8: "R8 hold wait by Claude Code" named the client, not the agent.
    /// The name the agent registered for its run wins; older runs without
    /// one keep History's name.
    #[test]
    fn an_agent_is_named_as_it_registered() {
        let at = chrono::Local::now();
        let summary = QuerySummary {
            key: jnana_db::QueryKey([1; 16]),
            connection: uuid::Uuid::nil(),
            text: "select 1".into(),
            first_run: at,
            last_run: at,
            run_count: 1,
            last_ok: true,
            source_kind: jnana_db::SourceKind::QueryTab,
            imported: None,
            name: Some("R8 hold wait".into()),
            named_by: Some(jnana_db::history::NamedBy::Agent("Claude Code".into())),
        };
        let run = RunRecord { agent_name: Some("Qa25Bot".into()), ..Default::default() };
        let q = summary_name(&summary, Some(&run)).expect("named");
        assert_eq!(q.note().as_deref(), Some("by Qa25Bot"));
        assert_eq!(q.named_by_line(), "Named by Qa25Bot");
        let older = RunRecord::default();
        assert_eq!(summary_name(&summary, Some(&older)).and_then(|q| q.note()).as_deref(), Some("by Claude Code"));
        assert_eq!(summary_name(&summary, None).and_then(|q| q.note()).as_deref(), Some("by Claude Code"));
        // The user's own name stays theirs, whoever ran it last.
        let mine = QuerySummary { named_by: Some(jnana_db::history::NamedBy::User), ..summary };
        assert_eq!(summary_name(&mine, Some(&run)).and_then(|q| q.note()).as_deref(), Some("your name"));
    }
}
