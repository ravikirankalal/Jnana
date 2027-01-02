//! A session's own uncommitted writes that ended unsaved behind its back: noted per tab and session, and refused once at its next write or COMMIT.
//!
//! Not here: how a transaction ended and the first `transaction_lost` entry (`wait_tools`), a card that closes with its transaction (`approval`).

use std::collections::HashMap;

use gpui_kit::{App, EntityId, Global};
use jnana_connections::SessionKey;
use jnana_db::{AllowKind, Engine};
use serde_json::{Value, json};

use super::errors::{AgentError, Code, err};
use super::{ClientId, Hub};

/// Why the rest of a file's run is not sent, as its answer and rows say it.
pub(super) const REST_NOT_SENT: &str = "your earlier changes were rolled back: nothing of them is saved";

/// An agent sent a write into this session, and its transaction has not ended.
struct Wrote {
    token: String,
    /// The tab it was sent from: a tab may get another session after this
    /// one's transaction, and the loss stays the tab's.
    tab: EntityId,
    /// The text held a ROLLBACK of the agent's own: the next rollback that
    /// looks like the user's is that one.
    own_rollback: bool,
}

/// Writes undone that their session has not been refused for yet.
struct Lost {
    key: SessionKey,
    writes: Option<usize>,
    at: String,
    why: String,
}

#[derive(Default)]
struct Unsaved {
    wrote: HashMap<SessionKey, Wrote>,
    lost: HashMap<(EntityId, String), Lost>,
}
impl Global for Unsaved {}

/// Whether `sql` changes data or commits: what is not sent over writes the
/// agent doesn't know are gone. Reads and ROLLBACK go through.
pub(super) fn changes_or_commits(sql: &str, engine: Engine) -> bool {
    jnana_db::sql::split_statements(sql, engine).iter().any(|s| {
        AllowKind::is_commit(s, engine) || (jnana_db::safety::is_write(s, engine) && !super::approval::transaction_control(s, engine))
    }) || super::approval::holds_procedural_code(sql, engine)
}

/// Whether `sql` holds a ROLLBACK of the whole transaction.
pub(super) fn rolls_back(sql: &str, engine: Engine) -> bool {
    jnana_db::sql::split_statements(sql, engine).iter().any(|s| {
        let words = jnana_db::sql::leading_keywords(s, 3);
        words.first().is_some_and(|w| w == "ROLLBACK" || w == "ABORT") && !words.iter().any(|w| w == "TO")
    })
}

fn token_of(client: ClientId, cx: &App) -> Option<String> {
    Hub::try_global(cx).and_then(|h| h.read(cx).session_token(client))
}

/// `client` is sending a write (or, `own_rollback`, its ROLLBACK) from `tab`
/// on its session `key`.
pub(super) fn sending(client: ClientId, tab: EntityId, key: Option<SessionKey>, own_rollback: bool, cx: &mut App) {
    let (Some(key), Some(token)) = (key, token_of(client, cx)) else { return };
    cx.default_global::<Unsaved>().wrote.insert(key, Wrote { token, tab, own_rollback });
}

/// The transaction on `key` ended. `running`: the agent's run is still
/// going there, so what it writes next is its own too.
pub(super) fn ended(key: SessionKey, e: &super::wait_tools::Ended, running: bool, cx: &mut App) {
    if !cx.has_global::<Unsaved>() {
        return;
    }
    let all = cx.global_mut::<Unsaved>();
    let Some(wrote) = all.wrote.get_mut(&key) else { return };
    let (token, tab) = (wrote.token.clone(), wrote.tab);
    let own = e.ended_by == "agent" || (e.ended_by == "user" && std::mem::take(&mut wrote.own_rollback));
    if !running {
        all.wrote.remove(&key);
    }
    // A commit saved them; a COMMIT nobody can vouch for is said as that.
    if e.status != "rolled_back" || own || e.writes == Some(0) {
        return;
    }
    let why = match &e.why {
        Some(why) => why.clone(),
        None => "the user rolled them back".into(),
    };
    let at = super::sessions::clock(e.at);
    // Two losses before it was told: both counted.
    let writes = match all.lost.get(&(tab, token.clone())) {
        Some(before) => before.writes.zip(e.writes).map(|(a, b)| a + b),
        None => e.writes,
    };
    all.lost.insert((tab, token), Lost { key, writes, at, why });
}

fn sentence(l: &Lost) -> String {
    let n = l.writes.map(|n| format!(" ({n})")).unwrap_or_default();
    format!("your earlier changes{n} were rolled back at {} ({}): nothing of them is saved; start again", l.at, l.why)
}

fn entry(l: &Lost) -> Value {
    json!({ "status": "rolled_back", "writes": l.writes, "why": l.why, "at": l.at, "message": sentence(l) })
}

/// Whether a write of `client`'s from `tab` would be refused now.
pub(super) fn pending(client: ClientId, tab: EntityId, cx: &App) -> bool {
    let Some(token) = token_of(client, cx) else { return false };
    cx.try_global::<Unsaved>().is_some_and(|u| u.lost.contains_key(&(tab, token)))
}

/// `client` was told of the loss on session `key` some other way (its card
/// closed saying so).
pub(super) fn told(client: ClientId, key: Option<SessionKey>, cx: &mut App) {
    let (Some(key), Some(token)) = (key, token_of(client, cx)) else { return };
    if cx.has_global::<Unsaved>() {
        cx.global_mut::<Unsaved>().lost.retain(|(_, t), l| l.key != key || *t != token);
    }
}

/// The refusal of `client`'s write or COMMIT from `tab`, once: `None` when
/// nothing of its was lost there, or it was refused already. `sql`: what is
/// therefore not run.
pub(super) fn refuse(client: ClientId, tab: EntityId, sql: &str, cx: &mut App) -> Option<AgentError> {
    let token = token_of(client, cx)?;
    if !cx.has_global::<Unsaved>() {
        return None;
    }
    let lost = cx.global_mut::<Unsaved>().lost.remove(&(tab, token.clone()))?;
    // The same loss is not said a second time by the next answer.
    let mut entries = super::wait_tools::take_lost(&token, cx);
    if entries.is_empty() {
        entries.push(entry(&lost));
    }
    let mut e = err(Code::TransactionLost, format!("{}. This was not run.", sentence(&lost)));
    e.extra = Some(json!({ "status": "not_run", "not_run": [sql.trim()], "transaction_lost": entries }));
    Some(e)
}

/// The losses `token` has not been refused for yet: a read carries them.
pub(super) fn carried(token: &str, cx: &App) -> Vec<Value> {
    cx.try_global::<Unsaved>().map(|u| u.lost.iter().filter(|((_, t), _)| t == token).map(|(_, l)| entry(l)).collect()).unwrap_or_default()
}
