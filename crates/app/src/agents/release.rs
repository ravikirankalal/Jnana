//! Release (Phase 14, canvas agent-status, approved 9 Dec 2026): the user
//! frees a connection from the agent that holds it. The hold ends, and
//! its terminals and files there become the user's as they are. Nothing
//! rolls back: an open transaction stays open, now the user's. A question
//! or card of the agent's that waits is cancelled.
//!
//! The agent is told, never silently: a call that was waiting answers
//! `released` at once, and otherwise its next answer carries `released`
//! (taken once): what became the user's, what was cancelled, and that it
//! has to ask for the connection again.

use std::collections::HashMap;
use std::time::Instant;

use chrono::{DateTime, Utc};
use gpui_kit::{App, Entity, Global};
use jnana_terminal::TerminalTab;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{ClientId, Hub};

/// Who holds a connection, and what (`Hub::hold_of`).
pub(crate) struct Hold {
    pub token: String,
    pub agent: String,
    pub since: DateTime<Utc>,
    /// Its client left: when, and when the hold frees.
    pub left: Option<(DateTime<Utc>, DateTime<Utc>)>,
    /// QA Run 11b: it said goodbye with its own transaction open here:
    /// the only reason it still holds this connection.
    pub left_txn: bool,
    /// QA Run 12 (defect 8): it dropped (no goodbye) and can resume until
    /// its hold frees: "dropped · can resume until 02:50", never "Left".
    pub dropped: bool,
    pub terminals: Vec<Entity<TerminalTab>>,
    pub files: Vec<Entity<jnana_query::QueryTab>>,
}

/// One release, as the agent is told it.
#[derive(Clone, Debug)]
pub(crate) struct Released {
    pub connection: Uuid,
    /// The connection's display name.
    pub name: String,
    pub at: DateTime<Utc>,
    /// What became the user's: "Terminal 1", "retest.sql".
    pub became_users: Vec<String>,
    /// The open transaction that stays open, now the user's: "DELETE, 3 rows".
    pub transaction: Option<String>,
    /// What of the agent's waited and was cancelled: "your Run it card in Terminal 1".
    pub cancelled: Vec<String>,
    /// When, for the calls that were waiting.
    pub when: Instant,
}

impl Released {
    pub(crate) fn json(&self) -> Value {
        let at = super::sessions::clock(self.at);
        let mut message = format!(
            "The user released {} from you at {at} (Release). You no longer hold it: the terminals and files you worked in there are the user's now (the ones you opened still say you opened them).",
            self.name
        );
        if let Some(txn) = &self.transaction {
            message.push_str(&format!(" The open transaction ({txn}) stays open and is the user's now: don't commit or roll it back."));
        }
        if !self.cancelled.is_empty() {
            message.push_str(&format!(" Cancelled by the user's release, never run: {}.", self.cancelled.join("; ")));
        }
        message.push_str(" To work on it again, ask for the connection again (open_terminal or open_file on it).");
        json!({
            "status": "released",
            "connection": self.name,
            "by": "user",
            "at": at,
            "became_users": self.became_users,
            "transaction": self.transaction.as_ref().map(|t| json!({ "status": "still_open", "owner": "user", "what": t })),
            "cancelled": self.cancelled,
            "message": message,
        })
    }
}

/// Releases not yet told, per session token.
#[derive(Default)]
struct Pending(HashMap<String, Vec<Released>>);
impl Global for Pending {}

/// Session `token` was released from a connection: told on its next answer.
pub(crate) fn note(token: &str, released: Released, cx: &mut App) {
    cx.default_global::<Pending>().0.entry(token.to_string()).or_default().push(released);
}

/// Every release of session `token` not told yet (taken once), for its
/// next answer (`released`).
pub(super) fn take(token: &str, cx: &mut App) -> Vec<Value> {
    cx.try_global::<Pending>().is_some_and(|p| p.0.contains_key(token)).then(|| cx.global_mut::<Pending>().0.remove(token)).flatten().unwrap_or_default().iter().map(Released::json).collect()
}

/// A call of `client` waiting on `connection` since `since` (a question,
/// a Commit): the release that ended its wait, if the user released the
/// connection meanwhile. Taken: its answer tells it.
pub(super) fn during(client: ClientId, connection: Uuid, since: Instant, cx: &mut App) -> Option<Value> {
    let token = Hub::try_global(cx)?.read(cx).session_token(client)?;
    let pending = cx.try_global::<Pending>()?;
    let ix = pending.0.get(&token)?.iter().position(|r| r.connection == connection && r.when >= since)?;
    let list = cx.global_mut::<Pending>().0.get_mut(&token)?;
    let r = list.remove(ix);
    if list.is_empty() {
        cx.global_mut::<Pending>().0.remove(&token);
    }
    Some(r.json())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_agent_is_told_what_became_the_user_s() {
        let r = Released {
            connection: Uuid::nil(),
            name: "Local Postgres".into(),
            at: DateTime::parse_from_rfc3339("2026-12-09T09:50:00Z").unwrap().with_timezone(&Utc),
            became_users: vec!["Terminal 1".into(), "retest.sql".into()],
            transaction: Some("DELETE, 3 rows".into()),
            cancelled: vec!["your question in Terminal 1".into()],
            when: Instant::now(),
        };
        let v = r.json();
        assert_eq!(v["status"], "released");
        assert_eq!(v["transaction"]["owner"], "user");
        let message = v["message"].as_str().unwrap();
        assert!(message.starts_with(&format!("The user released Local Postgres from you at {}", super::super::sessions::clock(r.at))));
        assert!(message.contains("stays open and is the user's now"));
        assert!(message.contains("Cancelled by the user's release, never run: your question in Terminal 1."));
    }
}
