//! The Agent panel's rows across restarts: what of an entry is written to
//! `history.db` (never a value, never what the agent was told beyond its
//! status, never SQL: statements point at their runs), and how it comes back.
//!
//! Not here: the record in memory (the parent), the table and its upkeep
//! (`jnana_db::history`), and drawing (`workspace/agent_ui`).

use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash as _, Hasher as _};
use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, Local, TimeZone as _};
use gpui_kit::{App, Context, Entity, EntityId};
use jnana_connections::{ConnectionRegistry, StatementLog};
use jnana_db::{ActivityRecord, StoredActivity};
use jnana_query::QueryTab;
use jnana_terminal::{Mark, MarginStatus, RunBy, TerminalTab, TxnState};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::{AgentState, AgentSteps, Connection, Entry, Told};
use crate::agent_log::WAITS_FOR_COMMIT;

/// What a row that was still running, or waiting, says when it comes back.
pub const QUIT_RUNNING: &str = "Jnana quit while it ran: outcome unknown";
/// The firm words, only after a quit that marked the row: Jnana closed with
/// it waiting, or uncommitted (its session ended with Jnana).
pub const QUIT_WAITING: &str = "not run: Jnana quit";
pub const QUIT_UNCOMMITTED: &str = "rolled back: Jnana quit";
/// With no such mark (a crash, a power cut, a full disk), the row is only
/// the last that reached the file: what happened after it is not known.
pub const LOST_WAITING: &str = "was waiting for you when Jnana closed";
pub const LOST_UNCOMMITTED: &str = "not committed when Jnana closed; outcome not known";
/// A write card with no such mark: nothing of it is sent before Allow, so it
/// did not run, and it says so as after a quit.
pub const LOST_CARD: &str = "not run: was waiting for you when Jnana closed";
/// A statement History doesn't hold.
const GONE: &str = "A statement (not kept in History)";

/// Where a restored row's tab was, to link it once that tab is there.
#[derive(Clone, Debug, Default)]
pub(super) struct Place {
    terminal: Option<Uuid>,
    /// The block, and a mark of what was typed in it: a block of the same
    /// number made after the restart is not this one.
    block: Option<(u64, u64)>,
    /// As [`short`] writes it.
    file: Option<String>,
}

/// What was last read from an entry's terminal, kept for when it is closed.
#[derive(Clone, Debug)]
pub(super) struct Seen {
    terminal: Uuid,
    check: Option<u64>,
    title: String,
    /// How its block ended, in an outcome word.
    word: Option<&'static str>,
    uncommitted: bool,
    waiting: bool,
    running: bool,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub(super) struct Row {
    step: Option<u32>,
    by: String,
    actor: Option<String>,
    repeat: u32,
    /// `None` when the title was the statement itself.
    title: Option<String>,
    reason: String,
    outcome: Option<String>,
    name: Option<String>,
    tag: Option<String>,
    /// Whether the entry had a statement of its own, the first of the runs.
    has_sql: bool,
    /// The names of the queries it touched, whose statements follow.
    queries: Vec<String>,
    code: Option<(String, u32)>,
    waited_ms: Option<u64>,
    failed_statements: Option<u32>,
    agent_name: Option<String>,
    terminal: Option<Uuid>,
    block: Option<(u64, u64)>,
    /// As [`short`] writes it: no home folder's name in the file.
    file: Option<String>,
    place: Option<String>,
    /// Jnana's line under the header, and the status words' facts.
    sub: Option<String>,
    status: Option<String>,
    rows_changed: Option<u64>,
    failed: bool,
    /// Still running or waiting when written; waiting; uncommitted.
    open: bool,
    waiting: bool,
    uncommitted: bool,
    /// Written by a quit that ran to its end: open or uncommitted is what
    /// it was when Jnana closed.
    clean: bool,
    /// A write card, kept while it waited.
    card: bool,
}

/// `path` under the Jnana folder ("jnana:…"), else under the home folder
/// ("~/…").
fn short(path: &Path, cx: &App) -> String {
    let jnana = jnana_scripts::Scripts::try_global(cx).map(|s| s.read(cx).root());
    if let Some(rest) = jnana.and_then(|root| path.strip_prefix(root).ok().map(Path::to_path_buf)) {
        return format!("jnana:{}", rest.display());
    }
    match std::env::var_os("HOME").and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

fn by_word(by: RunBy) -> &'static str {
    match by {
        RunBy::You => "user",
        RunBy::Agent => "agent",
        RunBy::Assisted => "assisted",
        RunBy::Jnana => "jnana",
    }
}

fn by_of(word: &str) -> RunBy {
    match word {
        "user" => RunBy::You,
        "assisted" => RunBy::Assisted,
        "jnana" => RunBy::Jnana,
        _ => RunBy::Agent,
    }
}

fn is_statement(title: &str, sql: Option<&str>) -> bool {
    sql.is_some_and(|s| s.trim() == title.trim()) || crate::agent_log::looks_like_sql(title)
}

/// FNV-1a: the same from build to build (an update restarts Jnana).
fn mark_of(input: &str) -> u64 {
    input.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// The history this app writes to, when it has one.
pub(super) fn history(cx: &App) -> Option<std::sync::Arc<jnana_db::History>> {
    StatementLog::try_global(cx).and_then(|l| l.read(cx).history())
}

/// What `tab` says of `block` (none: of nothing but itself).
fn see(tab: &Entity<TerminalTab>, block: Option<u64>, cx: &App) -> Seen {
    let t = tab.read(cx);
    let found = block.and_then(|b| t.block_by_id(b));
    let facts = block.and_then(|b| t.block_facts(b, cx));
    let writes = facts.as_ref().is_some_and(|f| f.writes);
    let word = facts.as_ref().and_then(|f| match f.status {
        MarginStatus::Refused => Some("refused"),
        MarginStatus::NotRun => Some("not run"),
        MarginStatus::Cancelled => Some("cancelled"),
        MarginStatus::Txn(TxnState::RolledBack) => Some("rolled back"),
        MarginStatus::Txn(TxnState::Failed | TxnState::CantCommit) => Some("failed"),
        MarginStatus::Txn(TxnState::Committed) if writes => Some("committed"),
        MarginStatus::Txn(TxnState::Autocommitted) if writes => Some("committed automatically"),
        _ => found.filter(|b| b.mark == Mark::Error).map(|_| "failed"),
    });
    Seen {
        terminal: t.id(),
        check: found.map(|b| mark_of(&b.input)),
        title: t.title().to_string(),
        word,
        uncommitted: facts.as_ref().is_some_and(|f| matches!(f.status, MarginStatus::Txn(TxnState::Uncommitted))),
        waiting: facts.as_ref().is_some_and(|f| matches!(f.status, MarginStatus::Waiting)),
        running: found.is_some_and(|b| b.mark == Mark::Running),
    }
}

/// An entry as it is to be written.
struct Written {
    record: ActivityRecord,
    /// What it says can still change with its terminal.
    unsettled: bool,
    tab: Option<Entity<TerminalTab>>,
    seen: Option<Seen>,
}

fn record(steps: &AgentSteps, connection: Uuid, ix: usize, cx: &App) -> Option<Written> {
    let c = steps.by_connection.get(&connection)?;
    let (e, at, uid) = (c.entries.get(ix)?, c.times.get(ix)?, *c.uids.get(ix)?);
    let told = c.told.get(&ix);
    let tab = e.tab.as_ref().and_then(|t| t.upgrade());
    let file = e.file.as_ref().and_then(|f| f.upgrade());
    // A closed terminal: what it last said, and nothing of it still runs.
    let seen = match &tab {
        Some(tab) => Some(see(tab, e.block, cx)),
        None => c.seen.get(&ix).cloned().map(|s| Seen { running: false, waiting: false, ..s }),
    };
    let outcome = e.outcome.as_deref().map(|o| o.trim().to_lowercase()).unwrap_or_default();
    let commit_wait = e.title == WAITS_FOR_COMMIT && e.outcome.is_none();
    let latest = c.entries.iter().rposition(|e| e.step.is_some()) == Some(ix);
    // The step the agent's call is still in: no word yet of how it ended.
    let under_way = latest && told.is_none() && e.outcome.is_none() && e.block.is_none() && !matches!(c.state, AgentState::Idle | AgentState::JustConnected);
    let asks = latest && matches!(c.state, AgentState::Waiting(_) | AgentState::WaitingOk(_) | AgentState::WaitingCommit(_));
    let waiting = e.tag.as_deref() == Some("waiting")
        || commit_wait
        || outcome.starts_with("waiting")
        || outcome.starts_with("waits")
        || seen.as_ref().is_some_and(|s| s.waiting)
        || (asks && under_way);
    let running = matches!(outcome.as_str(), "running" | "still running") || seen.as_ref().is_some_and(|s| s.running) || under_way;
    let open = waiting || running;
    let uncommitted = !open && seen.as_ref().is_some_and(|s| s.uncommitted);
    let answer: Option<serde_json::Value> = told.and_then(|t| serde_json::from_str(&t.answer).ok());
    let title_is_statement = is_statement(&e.title, e.sql.as_deref());
    let mut statements = Vec::new();
    let own = e.sql.clone().or_else(|| title_is_statement.then(|| e.title.clone()));
    let has_sql = own.is_some();
    statements.extend(own);
    statements.extend(e.queries.iter().map(|(_, sql)| sql.clone()));
    let code = e.code_step.clone().or_else(|| {
        let page = e.step?;
        let head = crate::agents::code::run_of_step(connection, page, cx)?;
        Some((format!("c{}", head.id.0), crate::agents::code::run_step_number(connection, page, cx).unwrap_or(page)))
    });
    // A block that was running or uncommitted is not there (or not the
    // same) after a restart: no link to it.
    let linkable = e.block.is_none() || (!open && !uncommitted && seen.as_ref().is_some_and(|s| s.check.is_some()));
    // A COMMIT under way may still go through after Jnana is gone.
    let session = tab.as_ref().and_then(|t| t.read(cx).session_key()).or_else(|| file.as_ref().and_then(|f| f.read(cx).session_key(cx)));
    let committing = session.is_some_and(|key| jnana_query::txn::commit_under_way(key, cx));
    let row = Row {
        step: e.step,
        by: by_word(e.by).into(),
        actor: e.actor.clone(),
        repeat: e.repeat,
        title: (!title_is_statement).then(|| e.title.clone()),
        reason: e.reason.clone(),
        outcome: e.outcome.clone().or_else(|| seen.as_ref().and_then(|s| s.word).map(str::to_string)),
        name: e.name.clone(),
        tag: e.tag.clone(),
        has_sql,
        queries: e.queries.iter().map(|(name, _)| name.clone()).collect(),
        code,
        waited_ms: e.waited.map(|d| d.as_millis() as u64),
        failed_statements: e.failed_statements,
        agent_name: e.agent_name.clone(),
        terminal: seen.as_ref().filter(|_| linkable).map(|s| s.terminal),
        block: e.block.zip(seen.as_ref().and_then(|s| s.check)).filter(|_| linkable),
        file: file.as_ref().and_then(|f| f.read(cx).file_path().map(|p| short(p, cx))),
        place: file
            .as_ref()
            .map(|f| {
                let f = f.read(cx);
                f.file_path().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| f.title().to_string())
            })
            .or_else(|| seen.as_ref().map(|s| s.title.clone())),
        sub: told.map(|t| t.sub.chars().take(300).collect()).filter(|s: &String| !s.is_empty()),
        status: answer.as_ref().and_then(|a| a.get("status")?.as_str().map(str::to_string)),
        rows_changed: answer.as_ref().and_then(|a| a.get("rows_changed").or_else(|| a.get("changed"))?.as_u64()),
        failed: told.is_some_and(|t| t.failed),
        open,
        waiting,
        uncommitted,
        clean: steps.quitting && (open || uncommitted) && !committing,
        card: false,
    };
    let engine = ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.engine);
    let record = ActivityRecord { connection, uid, at: at.timestamp_micros(), data: serde_json::to_string(&row).ok()?, statements, engine };
    Some(Written { record, unsettled: open || uncommitted, tab, seen })
}

/// A write card waiting for the user. It has no step until it is answered,
/// so it is kept by itself until then: Jnana ending while it waits must not
/// lose it.
pub struct Card {
    pub connection: Uuid,
    pub sql: String,
    /// The agent's name for the statement.
    pub name: Option<String>,
    pub reason: String,
    pub actor: Option<String>,
    pub agent_name: String,
    pub terminal: Uuid,
    pub place: String,
    pub code: Option<(String, u32)>,
}

pub(super) struct KeptCard {
    connection: Uuid,
    at: i64,
    row: Row,
}

impl KeptCard {
    fn record(&self, uid: u64, clean: bool) -> Option<ActivityRecord> {
        let mut data = serde_json::to_value(&self.row).ok()?;
        data["clean"] = json!(clean);
        Some(ActivityRecord { connection: self.connection, uid, at: self.at, data: data.to_string(), statements: Vec::new(), engine: None })
    }
}

/// A kept row as an entry again, with what it was told and where it was.
fn restore(stored: &StoredActivity) -> Option<(Entry, DateTime<Local>, Option<Told>, Place)> {
    let row: Row = serde_json::from_str(&stored.data).ok()?;
    let at = Local.timestamp_micros(stored.at).single()?;
    let mut statements = stored.statements.iter().cloned();
    let sql = if row.has_sql { statements.next().flatten() } else { None };
    let queries = row.queries.iter().map(|name| (name.clone(), statements.next().flatten().unwrap_or_default())).collect();
    let outcome = if row.open {
        let waiting = match (row.clean, row.card) {
            (true, _) => QUIT_WAITING,
            (false, true) => LOST_CARD,
            (false, false) => LOST_WAITING,
        };
        Some(if row.waiting { waiting } else { QUIT_RUNNING }.to_string())
    } else if row.uncommitted {
        Some(if row.clean { QUIT_UNCOMMITTED } else { LOST_UNCOMMITTED }.to_string())
    } else {
        row.outcome.clone()
    };
    let told = (row.sub.is_some() || row.status.is_some() || row.failed).then(|| {
        // What it was told is not kept: its status alone, for the row's words.
        let status = if row.open || row.uncommitted { None } else { row.status.clone() };
        let answer = json!({ "status": status, "rows_changed": row.rows_changed }).to_string();
        Told { sub: row.sub.clone().unwrap_or_default(), answer, at, failed: row.failed }
    });
    let place = Place { terminal: row.terminal, block: row.block, file: row.file };
    let entry = Entry {
        step: row.step,
        by: by_of(&row.by),
        actor: row.actor,
        repeat: row.repeat,
        title: row.title.unwrap_or_else(|| sql.clone().unwrap_or_else(|| GONE.to_string())),
        reason: row.reason,
        outcome,
        name: row.name,
        sql,
        tag: row.tag.filter(|t| !(row.open && t == "waiting")),
        queries,
        code_step: row.code,
        waited: row.waited_ms.map(Duration::from_millis),
        failed_statements: row.failed_statements,
        agent_name: row.agent_name,
        place: row.place,
        ..Entry::default()
    };
    Some((entry, at, told, place))
}

/// `connection`'s record as History kept it: nothing of it is running,
/// waiting or counted as this session's.
pub(super) fn load(history: Option<&jnana_db::History>, connection: Uuid, waiting: &HashMap<u64, KeptCard>) -> Connection {
    let mut c = Connection::default();
    let Some(history) = history else { return c };
    let rows = match history.activity(connection) {
        Ok(rows) => rows,
        Err(e) => {
            log::warn!("agents: kept activity: {e:#}");
            return c;
        }
    };
    // A card that still waits now is on screen, not history.
    for stored in rows.iter().filter(|r| !waiting.contains_key(&r.uid)) {
        let Some((entry, at, told, place)) = restore(stored) else { continue };
        let ix = c.entries.len();
        c.last_step = c.last_step.max(entry.step.unwrap_or(0));
        c.entries.push(entry);
        c.times.push(at);
        c.seqs.push(0);
        c.uids.push(stored.uid);
        if let Some(told) = told {
            c.told.insert(ix, told);
        }
        c.places.insert(ix, place);
    }
    c.old = c.entries.len();
    c
}

impl AgentSteps {
    /// Entry `ix` changed: written with the others of this update.
    pub(super) fn keep(&mut self, connection: Uuid, ix: usize, cx: &mut Context<Self>) {
        // Rows of an earlier start stay as they were read.
        if !self.keeps || self.by_connection.get(&connection).is_none_or(|c| ix < c.old || ix < c.forgotten) {
            return;
        }
        let idle = self.dirty.is_empty();
        self.dirty.insert((connection, ix));
        if idle {
            let me = cx.entity();
            cx.defer(move |cx| me.update(cx, |s, cx| s.write_kept(cx)));
        }
    }

    /// Writes what changed (the history writer's own thread does the file).
    pub(super) fn write_kept(&mut self, cx: &mut Context<Self>) {
        let dirty = std::mem::take(&mut self.dirty);
        let Some(history) = history(cx) else { return };
        let mut records = Vec::new();
        for (connection, ix) in dirty {
            let Some(written) = record(self, connection, ix, cx) else { continue };
            if let Some(tab) = &written.tab
                && written.unsettled
            {
                self.watched.entry(tab.entity_id()).or_insert_with(|| cx.observe(tab, |s: &mut Self, tab, cx| s.tab_changed(tab.entity_id(), cx)));
            }
            let Some(c) = self.by_connection.get_mut(&connection) else { continue };
            if written.unsettled {
                c.unsettled.insert(ix);
            } else {
                c.unsettled.remove(&ix);
            }
            if let Some(seen) = written.seen {
                c.seen.insert(ix, seen);
            }
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (&written.record.data, &written.record.statements).hash(&mut h);
            if c.sent.insert(ix, h.finish()) != Some(h.finish()) {
                records.push(written.record);
            }
        }
        history.record_activity(records);
    }

    /// A terminal with rows that can still change did something.
    fn tab_changed(&mut self, tab: EntityId, cx: &mut Context<Self>) {
        let rows: BTreeSet<(Uuid, usize)> = self
            .by_connection
            .iter()
            .flat_map(|(id, c)| {
                c.unsettled.iter().filter(|ix| c.entries.get(**ix).is_some_and(|e| e.tab.as_ref().is_some_and(|t| t.entity_id() == tab))).map(move |ix| (*id, *ix))
            })
            .collect();
        for (connection, ix) in rows {
            self.keep(connection, ix, cx);
        }
    }

    /// `card` waits for the user from now; written at once. Its number, for
    /// [`Self::card_gone`].
    pub fn card_waits(&mut self, card: Card, cx: &mut Context<Self>) -> Option<u64> {
        let history = history(cx).filter(|_| self.keeps)?;
        // The connection's record first, so this row isn't read back into it.
        self.conn(card.connection);
        let row = Row {
            by: by_word(RunBy::Agent).into(),
            actor: card.actor,
            repeat: 0,
            title: Some("Asked to write".into()),
            reason: card.reason,
            name: card.name.filter(|n| !n.trim().is_empty()).or_else(|| {
                let engine = ConnectionRegistry::global(cx).read(cx).profile(card.connection)?.engine;
                Some(crate::agent_log::kind_words(&card.sql, engine))
            }),
            code: card.code,
            agent_name: Some(card.agent_name),
            terminal: Some(card.terminal),
            place: Some(card.place),
            open: true,
            waiting: true,
            card: true,
            ..Row::default()
        };
        self.uid += 1;
        let uid = self.uid;
        let kept = KeptCard { connection: card.connection, at: Local::now().timestamp_micros(), row };
        history.record_activity(kept.record(uid, false).into_iter().collect());
        self.cards.insert(uid, kept);
        Some(uid)
    }

    /// The card was answered, or taken back: what became of it is a step of
    /// its own. Not at quit: then it did wait when Jnana closed.
    pub fn card_gone(&mut self, uid: u64, cx: &mut Context<Self>) {
        if self.quitting {
            return;
        }
        if let Some(card) = self.cards.remove(&uid)
            && let Some(history) = history(cx)
        {
            history.drop_activity(card.connection, uid);
        }
    }

    /// Reads `connection`'s kept rows when the panel first shows it, and
    /// links the ones whose tab and block are still there.
    pub fn ensure(&mut self, connection: Uuid, terminals: &[Entity<TerminalTab>], files: &[Entity<QueryTab>], cx: &mut Context<Self>) {
        if !self.by_connection.contains_key(&connection) {
            self.history = self.history.take().or_else(|| history(cx));
            let loaded = load(self.history.as_deref().filter(|_| self.keeps), connection, &self.cards);
            let any = !loaded.entries.is_empty();
            self.by_connection.insert(connection, loaded);
            if any {
                cx.notify();
            }
        }
        let Some(c) = self.by_connection.get_mut(&connection) else { return };
        let mut linked = false;
        for (ix, place) in &c.places {
            let Some(e) = c.entries.get_mut(*ix) else { continue };
            if e.tab.is_none()
                && let Some(tab) = place.terminal.and_then(|id| terminals.iter().find(|t| t.read(cx).id() == id))
            {
                let block = place.block.filter(|(b, mark)| tab.read(cx).block_by_id(*b).is_some_and(|b| mark_of(&b.input) == *mark));
                // A row of a block is linked only while that block is there.
                if block.is_some() || place.block.is_none() {
                    e.tab = Some(tab.downgrade());
                    e.block = block.map(|(b, _)| b);
                    linked = true;
                }
            }
            if e.file.is_none()
                && let Some(file) = place.file.as_ref().and_then(|kept| files.iter().find(|f| f.read(cx).file_path().is_some_and(|p| short(p, cx) == *kept)))
            {
                e.file = Some(file.downgrade());
                linked = true;
            }
        }
        if linked {
            cx.notify();
        }
    }

    /// Clear history was used: the rows it took are no longer shown (what
    /// still runs or waits stays), and none is written back.
    pub(super) fn history_cleared(&mut self, cx: &mut Context<Self>) {
        let Some(history) = history(cx) else { return };
        for (connection, c) in &mut self.by_connection {
            if history.activity(*connection).is_ok_and(|rows| rows.is_empty()) {
                let first_open = c.unsettled.first().copied().unwrap_or(c.entries.len());
                c.hidden = first_open;
                c.forgotten = first_open;
                c.sent.clear();
                self.dirty.retain(|(of, ix)| of != connection || *ix >= first_open);
            }
        }
        cx.notify();
    }

    /// A deleted connection's record goes, kept rows too.
    pub fn forget_connection(&mut self, connection: Uuid, cx: &mut Context<Self>) {
        self.by_connection.remove(&connection);
        self.dirty.retain(|(of, _)| *of != connection);
        if let Some(history) = history(cx) {
            history.forget_activity(connection);
        }
        cx.notify();
    }

    /// A merge (or its Undo) moved kept rows: records with nothing of this
    /// start are read again when next shown.
    pub fn reread(&mut self, connections: &[Uuid], cx: &mut Context<Self>) {
        for id in connections {
            if self.by_connection.get(id).is_some_and(|c| !c.live) {
                self.by_connection.remove(id);
            }
        }
        cx.notify();
    }

    /// How many of `connection`'s entries, the first ones, came back from
    /// before this start: they count for nothing of this session.
    pub fn restored(&self, connection: Uuid) -> usize {
        self.by_connection.get(&connection).map_or(0, |c| c.old)
    }

    /// Entries below this are cleared and not shown.
    pub fn hidden(&self, connection: Uuid) -> usize {
        self.by_connection.get(&connection).map_or(0, |c| c.hidden)
    }

    /// Headless tests: off for the suites that share a History, on for
    /// those of the kept rows.
    #[doc(hidden)]
    pub fn set_keeping_for_test(&mut self, keeps: bool) {
        self.keeps = keeps;
    }

    /// A quit: the rows still open or uncommitted are marked as what they
    /// were when Jnana closed, and the file is waited for.
    pub(super) fn quit_kept(&mut self, cx: &mut Context<Self>) {
        self.quitting = true;
        if let Some(history) = history(cx) {
            history.record_activity(self.cards.iter().filter_map(|(uid, card)| card.record(*uid, true)).collect());
        }
        let open: Vec<(Uuid, usize)> = self.by_connection.iter().flat_map(|(id, c)| c.unsettled.iter().map(move |ix| (*id, *ix))).collect();
        self.dirty.extend(open);
        self.flush_kept(cx);
    }

    /// Headless tests: what a quit (`clean`) or a crash, then a start, do to
    /// the record.
    #[doc(hidden)]
    pub fn restart_for_test(&mut self, clean: bool, cx: &mut Context<Self>) {
        if clean {
            self.quit_kept(cx);
        } else {
            self.flush_kept(cx);
        }
        self.quitting = false;
        self.cards.clear();
        self.by_connection.clear();
        self.watched.clear();
        self.selected = None;
        self.pushed = 0;
        cx.notify();
    }

    /// Writes what is pending and waits for the file, for quitting (and
    /// for tests).
    pub fn flush_kept(&mut self, cx: &mut Context<Self>) {
        self.write_kept(cx);
        if let Some(history) = history(cx) {
            history.flush();
        }
    }
}
