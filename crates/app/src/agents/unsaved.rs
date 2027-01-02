//! A session's own uncommitted writes that ended unsaved behind its back: the transaction noted per session, and the loss refused once at the tab's next write or COMMIT.
//!
//! Not here: how a transaction ended and the first `transaction_lost` entry (`wait_tools`), a card that closes with its transaction (`approval`), the session's own refusal (`jnana_db::RunRequest::needs_txn`).

use std::collections::HashMap;

use gpui_kit::{App, Entity, EntityId, Global};
use jnana_connections::{ConnectionRegistry, SessionKey};
use jnana_db::{AllowKind, Engine, RollbackCause, TxnId};
use jnana_query::QueryTab;
use serde_json::{Value, json};
use uuid::Uuid;

use super::errors::{AgentError, Code, err};
use super::{ClientId, Hub, Target};

/// Why the rest of a file's run is not sent, as its answer and rows say it.
pub(super) const REST_NOT_SENT: &str = "your earlier changes were rolled back: nothing of them is saved";

/// An agent sent a write into this session.
struct Wrote {
    token: String,
    /// The tab it was sent from: a tab may get another session after this
    /// one's transaction, and the loss stays the tab's.
    tab: EntityId,
    /// The transaction its writes are in, once seen. Only that one's end is
    /// the agent's loss: never a later one the user opens there.
    txn: Option<TxnId>,
    /// A ROLLBACK of the agent's own is on its way to that transaction: the
    /// next rollback that looks like the user's is that one.
    own_rollback: bool,
    /// The text commits: a rollback by the server is that COMMIT's, said by
    /// its own answer.
    commits: bool,
    /// The run `sending` noted is still the one going there: only it may
    /// open a transaction of the agent's, never a later run or the user's.
    live: bool,
}

/// Writes undone that the agent has not been refused for yet.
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

/// A ROLLBACK of the whole transaction.
fn is_rollback(statement: &str) -> bool {
    let words = jnana_db::sql::leading_keywords(statement, 3);
    words.first().is_some_and(|w| w == "ROLLBACK" || w == "ABORT") && !words.iter().any(|w| w == "TO")
}

/// Whether `sql` holds a ROLLBACK of the whole transaction.
pub(super) fn rolls_back(sql: &str, engine: Engine) -> bool {
    jnana_db::sql::split_statements(sql, engine).iter().any(|s| is_rollback(s))
}

fn token_of(client: ClientId, cx: &App) -> Option<String> {
    Hub::try_global(cx).and_then(|h| h.read(cx).session_token(client))
}

/// The transaction open on `key` as the session itself has it: a run's answer
/// can be here before the registry has heard (Oracle opens one only as its
/// first write finishes). The registry's where no session is at hand
/// (headless tests).
fn open_on(key: SessionKey, cx: &App) -> Option<TxnId> {
    let registry = ConnectionRegistry::global(cx).read(cx);
    match registry.user_session(key) {
        Some(session) => session.snapshot().txn.map(|t| t.id),
        None => registry.txn(key).map(|t| t.id),
    }
}

/// `client` is sending `sql`, a write, a COMMIT or a ROLLBACK, from `tab` on
/// its session `key`.
pub(super) fn sending(client: ClientId, tab: EntityId, key: Option<SessionKey>, sql: &str, engine: Engine, cx: &mut App) {
    let (Some(key), Some(token)) = (key, token_of(client, cx)) else { return };
    // With nothing open, the one noted still stands until its end is heard
    // of (`ended` takes it away): rolled back this instant, it is still the
    // agent's to be told of.
    let noted = cx.try_global::<Unsaved>().and_then(|u| u.wrote.get(&key)).filter(|w| w.token == token).and_then(|w| w.txn);
    let txn = open_on(key, cx).or(noted);
    let statements = jnana_db::sql::split_statements(sql, engine);
    let rollback = statements.iter().rposition(|s| is_rollback(s));
    // With nothing open yet, only a ROLLBACK that nothing is written after
    // ends what this run opens: `ROLLBACK; INSERT …` leaves a transaction
    // whose rollback would be someone else's.
    let own_rollback = rollback.is_some_and(|at| txn.is_some() || !statements[at + 1..].iter().any(|s| changes_or_commits(s, engine)));
    let commits = statements.iter().any(|s| AllowKind::is_commit(s, engine));
    cx.default_global::<Unsaved>().wrote.insert(key, Wrote { token, tab, txn, own_rollback, commits, live: true });
}

/// [`sending`] for a table tab: `sql` is "COMMIT", "ROLLBACK", or empty for
/// a change.
pub(super) fn sending_table(client: ClientId, tab: &Entity<QueryTab>, sql: &str, cx: &mut App) {
    let f = tab.read(cx);
    let (key, connection) = (f.own_session_key(cx), f.connection(cx));
    let engine = connection.and_then(|id| ConnectionRegistry::global(cx).read(cx).profile(id)).map_or(Engine::Postgres, |p| p.engine);
    sending(client, tab.entity_id(), key, sql, engine, cx);
}

/// The transaction the next write or COMMIT of `client`'s on `key` builds
/// on, for the session to hold it to.
pub(super) fn builds_on(client: ClientId, key: Option<SessionKey>, cx: &App) -> Option<TxnId> {
    let (key, token) = (key?, token_of(client, cx)?);
    cx.try_global::<Unsaved>()?.wrote.get(&key).filter(|w| w.token == token)?.txn
}

/// Transaction `txn` is open on `key`; `running`: an agent's run goes
/// there. The run `sending` noted has its writes in it.
pub(super) fn opened(key: SessionKey, txn: TxnId, running: bool, cx: &mut App) {
    if !cx.has_global::<Unsaved>() {
        return;
    }
    let Some(wrote) = cx.global_mut::<Unsaved>().wrote.get_mut(&key) else { return };
    if !running {
        wrote.live = false;
    } else if wrote.live {
        wrote.txn = Some(txn);
    }
}

/// A write of `client`'s from `tab` came to its answer: what is open on
/// `key` holds it (a tab may take its session only as it runs). With the run
/// over (not `still_running`) and nothing open, nothing of it is left to
/// lose.
pub(super) fn ran(client: ClientId, tab: EntityId, key: Option<SessionKey>, still_running: bool, cx: &mut App) {
    let (Some(key), Some(token)) = (key, token_of(client, cx)) else { return };
    let open = open_on(key, cx);
    let all = cx.default_global::<Unsaved>();
    let Some(txn) = open else {
        if !still_running && all.wrote.get(&key).is_some_and(|w| w.token == token) {
            all.wrote.remove(&key);
        }
        return;
    };
    let wrote = all.wrote.entry(key).or_insert_with(|| Wrote { token: token.clone(), tab, txn: None, own_rollback: false, commits: false, live: false });
    (wrote.token, wrote.tab, wrote.txn, wrote.live) = (token, tab, Some(txn), still_running);
}

/// How many of the noted agent's changes the user's Undo took out of table
/// transaction `txn` on `key`, which has been emptied and closed since.
pub(super) fn undone_by_user(key: SessionKey, txn: TxnId, t: &Target, cx: &App) -> usize {
    let Some(wrote) = cx.try_global::<Unsaved>().and_then(|u| u.wrote.get(&key)) else { return 0 };
    let Some(ws) = t.startup.read(cx).workspace() else { return 0 };
    let tabs = ws.read(cx).all_query_tabs();
    tabs.iter().find(|f| f.entity_id() == wrote.tab).map_or(0, |f| f.read(cx).results_controls().read(cx).agent_changes_the_user_undid(txn, &wrote.token))
}

/// How transaction `txn` on `key` ended. `writes`: how many statements it
/// held, `None` where the server holds some that weren't counted.
/// `running`: the agent's run is still going there. `undone`: the agent's
/// changes the user's Undo took as it ([`undone_by_user`]).
#[allow(clippy::too_many_arguments)]
pub(super) fn ended(key: SessionKey, e: &super::wait_tools::Ended, cause: Option<RollbackCause>, writes: Option<usize>, undone: usize, running: bool, committing: bool, cx: &mut App) {
    if !cx.has_global::<Unsaved>() {
        return;
    }
    let all = cx.global_mut::<Unsaved>();
    let Some(wrote) = all.wrote.get_mut(&key) else { return };
    // The agent's is the one noted, or one its run opened and ended at once.
    if !(wrote.txn == Some(e.txn) || (wrote.txn.is_none() && wrote.live && running)) {
        return;
    }
    wrote.txn = None;
    let own = e.ended_by == "agent"
        || (e.ended_by == "user" && std::mem::take(&mut wrote.own_rollback))
        || ((committing || wrote.commits) && matches!(cause, Some(RollbackCause::Server | RollbackCause::Failed)));
    let (token, tab) = (wrote.token.clone(), wrote.tab);
    if !running {
        all.wrote.remove(&key);
    }
    // A commit saved them; a COMMIT nobody can vouch for is said as that.
    // A transaction an Undo emptied holds no write, and the change is gone
    // all the same.
    if e.status != "rolled_back" || (undone == 0 && (own || writes == Some(0))) {
        return;
    }
    let why = match &e.why {
        _ if undone > 0 => "the user took them back with Undo".into(),
        Some(why) => why.clone(),
        None => "the user rolled them back".into(),
    };
    let writes = if undone > 0 { Some(undone) } else { writes };
    let at = super::sessions::clock(e.at);
    // Two losses before it was told: both counted.
    let writes = match all.lost.get(&(tab, token.clone())) {
        Some(before) => before.writes.zip(writes).map(|(a, b)| a + b),
        None => writes,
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

/// Whether `tab` is still open.
fn is_open(tab: EntityId, t: &Target, cx: &App) -> bool {
    let Some(ws) = t.startup.read(cx).workspace() else { return false };
    let ws = ws.read(cx);
    ws.terminal_tabs().iter().any(|o| o.entity_id() == tab) || ws.all_query_tabs().iter().any(|o| o.entity_id() == tab)
}

/// The loss a write of `token`'s from `tab` is refused for: the tab's own,
/// or else one of a tab since closed on the same `connection`.
fn lost_for(all: &Unsaved, token: &str, tab: EntityId, connection: Option<Uuid>, t: &Target, cx: &App) -> Option<(EntityId, String)> {
    let own = (tab, token.to_string());
    if all.lost.contains_key(&own) {
        return Some(own);
    }
    all.lost.iter().find(|((id, tk), l)| tk == token && Some(l.key.connection) == connection && !is_open(*id, t, cx)).map(|(k, _)| k.clone())
}

/// Whether a write of `client`'s from `tab` would be refused now.
pub(super) fn pending(client: ClientId, tab: EntityId, connection: Option<Uuid>, t: &Target, cx: &App) -> bool {
    let Some(token) = token_of(client, cx) else { return false };
    cx.try_global::<Unsaved>().is_some_and(|u| lost_for(u, &token, tab, connection, t, cx).is_some())
}

/// `client` was told of the loss on session `key` some other way (its card
/// closed, or its answer said the rollback).
pub(super) fn told(client: ClientId, key: Option<SessionKey>, cx: &mut App) {
    let (Some(key), Some(token)) = (key, token_of(client, cx)) else { return };
    if cx.has_global::<Unsaved>() {
        cx.global_mut::<Unsaved>().lost.retain(|(_, t), l| l.key != key || *t != token);
    }
}

/// The refusal of `client`'s write or COMMIT from `tab`, once: `None` when
/// nothing of its was lost there, or it was refused already. `sql`: what is
/// therefore not run.
pub(super) fn refuse(client: ClientId, tab: EntityId, connection: Option<Uuid>, sql: &str, t: &Target, cx: &mut App) -> Option<AgentError> {
    let token = token_of(client, cx)?;
    let found = lost_for(cx.try_global::<Unsaved>()?, &token, tab, connection, t, cx)?;
    let lost = cx.global_mut::<Unsaved>().lost.remove(&found)?;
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
