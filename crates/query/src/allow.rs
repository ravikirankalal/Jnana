//! Always allow in a query tab (phase 14, canvas Agent allow): what the
//! user's standing yeses cover, and the lines that say a run used one.
//!
//! The user decides in Preferences › Agents (and with Always allow on a
//! strip); the settings are db-owner's. This module only reads them, for
//! the tab's run: its writer (`None` the user, `Some(agent)`) and its
//! connection. The user's own (Yours) never covers Production; an agent's
//! is the same on every connection, Production included. The guard
//! (closing or reconnecting with a transaction open) is never covered:
//! the user started that question.

use gpui_kit::App;
use jnana_db::{ConnectionProfile, Environment, Reason};

/// Whether `writer` (`None` the user) may be always allowed on `profile`
/// at all: the user's own never on Production; an agent's everywhere.
pub(crate) fn allowable(profile: &ConnectionProfile, writer: Option<&str>) -> bool {
    writer.is_some() || profile.environment != Some(Environment::Production)
}

/// Whether the commits of `writer` (`None` the user) are always allowed on
/// `profile`: its transaction is committed without asking.
pub(crate) fn commits_allowed(profile: &ConnectionProfile, writer: Option<&str>, cx: &App) -> bool {
    allowable(profile, writer) && settings::commits_allowed(profile, writer, cx)
}

/// Whether Jnana's question with `reasons` (no WHERE, DROP, one that
/// commits by itself) is covered for `writer` on `profile`: every reason
/// must be.
pub(crate) fn question_covered(profile: &ConnectionProfile, writer: Option<&str>, reasons: &[Reason], cx: &App) -> bool {
    allowable(profile, writer) && !reasons.is_empty() && reasons.iter().all(|r| settings::question_covered(profile, writer, r, cx))
}

/// What `writer` is always allowed on `profile`, for the strip's chip:
/// "writes" for an agent (its commits included), "commits" for the user;
/// `None` when nothing is.
pub(crate) fn allowed_kinds(profile: &ConnectionProfile, writer: Option<&str>, cx: &App) -> Option<String> {
    if !allowable(profile, writer) {
        return None;
    }
    let kinds = settings::allowed_kinds(profile, writer, cx);
    (!kinds.is_empty()).then(|| kinds.join(", "))
}

fn now() -> String {
    chrono::Local::now().format("%H:%M").to_string()
}

/// Whose Always allow: "Always allow for Claude Code", "your Always allow".
fn whose(writer: Option<&str>) -> String {
    match writer {
        Some(agent) => format!("Always allow for {agent}"),
        None => "your Always allow".to_string(),
    }
}

/// Messages after a commit Jnana made under an Always allow:
/// "Committed automatically · Always allow for Claude Code · 17:06".
pub(crate) fn committed_line(writer: Option<&str>) -> String {
    format!("Committed automatically · {} · {}", whose(writer), now())
}

/// Messages after an agent's own COMMIT ran on a connection that confirms
/// commits (an agent never asks to commit: the writes it commits were
/// each allowed): "Committed by Claude Code · 17:06".
pub(crate) fn agent_committed_line(agent: &str) -> String {
    format!("Committed by {agent} · {}", now())
}

/// Messages when an agent's own COMMIT (or END) was held because writes
/// that aren't its own are in the transaction: it wasn't sent, the
/// transaction waits for the user's Commit; `rest` statements after it
/// didn't run either.
pub(crate) fn held_commit_line(agent: &str, sql: &str, connection: &str, rest: usize) -> (String, String) {
    let verb = sql.split_whitespace().next().unwrap_or("COMMIT").trim_end_matches(';').to_uppercase();
    let after = match rest {
        0 => String::new(),
        1 => " The statement after it didn’t run either.".to_string(),
        n => format!(" The {n} statements after it didn’t run either."),
    };
    (
        format!("Not run: {agent}’s {verb} · waits for your Commit"),
        format!("The transaction on {connection} also holds writes that aren’t {agent}’s, so {verb} wasn’t sent. Commit or Roll back with the bar below.{after}"),
    )
}

/// Messages when a question was covered and not asked: "Ran without
/// asking · Always allow for Claude Code · 17:06", with the question.
pub(crate) fn covered_line(writer: Option<&str>, reasons: &[Reason]) -> (String, Option<String>) {
    let question = crate::tab::confirmation_question(reasons).map(|(title, _, _)| format!("Not asked: {title}"));
    (format!("Ran without asking · {} · {}", whose(writer), now()), question)
}

/// The settings: Preferences › Agents ([`jnana_db::AgentPrefs`]), which
/// also never allows the user's own on Production.
mod settings {
    use super::*;
    use jnana_db::{AllowKind, YourAllow};

    fn prefs(cx: &App) -> &jnana_db::AgentPrefs {
        &jnana_ui::AppPrefs::global(cx).prefs().agents
    }

    /// Whether Jnana commits `writer`'s open transaction by itself. Only
    /// the user's own Always allow my commits does: an agent commits its
    /// own (its COMMIT never asks), and Jnana never ends an agent's
    /// transaction for it.
    pub(super) fn commits_allowed(profile: &ConnectionProfile, writer: Option<&str>, cx: &App) -> bool {
        match writer {
            Some(_) => false,
            None => prefs(cx).you_allowed(profile, YourAllow::Commits).is_some(),
        }
    }

    pub(super) fn question_covered(profile: &ConnectionProfile, writer: Option<&str>, reason: &Reason, cx: &App) -> bool {
        match writer {
            Some(agent) => prefs(cx).question_covered(agent, profile, reason),
            None => prefs(cx).you_covered(profile, reason),
        }
    }

    pub(super) fn allowed_kinds(profile: &ConnectionProfile, writer: Option<&str>, cx: &App) -> Vec<&'static str> {
        match writer {
            Some(agent) => match prefs(cx).allowed(agent, profile, AllowKind::Writes) {
                Some(_) => vec!["writes"],
                None => Vec::new(),
            },
            None => match prefs(cx).you_allowed(profile, YourAllow::Commits) {
                Some(_) => vec!["commits"],
                None => Vec::new(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_name_whose_always_allow() {
        assert!(committed_line(Some("Claude Code")).starts_with("Committed automatically · Always allow for Claude Code · "));
        assert!(committed_line(None).starts_with("Committed automatically · your Always allow · "));
        let unbounded = Reason::UnboundedWrite { verb: "DELETE".into(), table: Some("orders".into()) };
        let (title, body) = covered_line(Some("Claude Code"), &[unbounded]);
        assert!(title.starts_with("Ran without asking · Always allow for Claude Code · "), "{title}");
        assert_eq!(body.as_deref(), Some("Not asked: Run DELETE on every row of orders?"));
        assert!(agent_committed_line("Claude Code").starts_with("Committed by Claude Code · "));
    }

    #[test]
    fn a_held_commit_says_what_did_not_run() {
        let (title, body) = held_commit_line("Claude Code", "commit;", "shop", 2);
        assert_eq!(title, "Not run: Claude Code’s COMMIT · waits for your Commit");
        assert_eq!(
            body,
            "The transaction on shop also holds writes that aren’t Claude Code’s, so COMMIT wasn’t sent. Commit or Roll back with the bar below. The 2 statements after it didn’t run either."
        );
        assert!(held_commit_line("Claude Code", "END", "shop", 0).1.ends_with("bar below."));
    }
}
