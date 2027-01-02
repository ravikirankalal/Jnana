//! Always allow in a query tab (canvas Agent allow, board AC): what an
//! agent's standing yes covers, and the lines about an agent's commits.
//!
//! Only agents have Always allow: the user grants it per agent, Jnana-wide,
//! in Preferences › Agents (or with Always allow on a write card); the
//! settings are db-owner's. An agent's writes get no safety questions (the
//! write card is its one ask). Jnana never offers the user Allow or Always
//! allow: the user's own safety questions stay "Run anyway", and the
//! user's commits follow the Autocommit tick (Production always confirms).

use gpui_kit::App;
use jnana_db::AllowKind;

/// What `agent` is always allowed, for the strip's chip: "writes" (its
/// commits included); `None` when nothing is.
pub(crate) fn allowed_kinds(agent: &str, cx: &App) -> Option<String> {
    jnana_ui::AppPrefs::global(cx).prefs().agents.allowed(agent, AllowKind::Writes).map(|_| "writes".to_string())
}

fn now() -> String {
    chrono::Local::now().format("%H:%M").to_string()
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
    let waits = match verb.as_str() {
        "COMMIT" | "END" => "waits for your Commit",
        _ => "the open transaction is yours",
    };
    // A procedure or a prepared statement: what it ends can't be read.
    let why = match verb.as_str() {
        "CALL" | "EXECUTE" | "EXEC" | "DO" | "DECLARE" => format!("Jnana can’t tell whether {verb} ends the transaction on {connection}, which also holds writes that aren’t {agent}’s, so it wasn’t sent."),
        _ => format!("The transaction on {connection} also holds writes that aren’t {agent}’s, so {verb} wasn’t sent."),
    };
    (format!("Not run: {agent}’s {verb} · {waits}"), format!("{why} Commit or Roll back with the bar below.{after}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agents_commit_is_named() {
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
