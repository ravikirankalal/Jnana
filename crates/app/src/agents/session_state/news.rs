//! Where things stand for an agent (`now`) and what happened since its
//! previous answer (`since_last_call`), read at the moment of answering: one
//! collector, one cursor per session.
//!
//! `by` is said only from a source that knows who did it: what was written
//! down where the act was done (`jnana_connections::acts`), the statement's
//! canceller (Activity), how the session ended, the transaction's ender, and
//! the other agent's hold. Where none knows, no `by` is given.
//!
//! Only facts about the connections and tabs the session works in: never its
//! user's SQL or values, and nothing of work elsewhere.
//!
//! Not here: the rest of an answer's state (the parent: `connection_state`,
//! `transaction`, `app_state`), and writing acts down (the parts that act).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::time::{Duration, Instant};

use chrono::{DateTime, Local};
use gpui_kit::{App, Entity, EntityId, Global, Subscription};
use jnana_connections::acts::{self, Act, Did, Subject, Who};
use jnana_connections::{ConnectionRegistry, ProfileStore, SessionKey, StatementLog};
use jnana_query::QueryTab;
use jnana_terminal::TerminalTab;
use jnana_ui::AppPrefs;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::super::handles::Kind as Handle;
use super::super::tools::Res;
use super::super::wait_tools::{Ended, OUTCOME_UNKNOWN};
use super::super::{ClientId, Hub, Target, sessions};

/// Events said in one answer; earlier ones are counted.
const LISTED: usize = 15;
/// Events kept for a session that isn't asking.
const KEPT: usize = 100;
/// Tabs listed in `now`.
const TABS: usize = 6;
/// How long an act written down can explain a change seen later (a Connect
/// that takes its time).
const EXPLAINS: Duration = Duration::from_secs(120);
/// A press made within this of a loss may be what is bringing it back.
const JUST_NOW: Duration = Duration::from_secs(5);

/// What an event changed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum What {
    Closed,
    Reopened,
    Released,
    Renamed,
    Edited,
    Query,
    Shows,
    Connected,
    Connection,
    Access,
    Stopped,
    Card,
    Held,
    Ended,
}

/// Who did it, when a source knows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum By {
    User,
    /// This session's own agent.
    Own,
    Agent,
    Jnana,
    Server,
    Unknown,
}

impl By {
    fn word(self) -> Option<&'static str> {
        match self {
            By::User => Some("user"),
            By::Own | By::Agent => Some("agent"),
            By::Jnana => Some("jnana"),
            By::Server => Some("server"),
            By::Unknown => None,
        }
    }
}

struct Event {
    seq: u64,
    at: DateTime<Local>,
    by: By,
    what: String,
    place: String,
    kind: What,
    /// The tab it happened in; `None` for a connection's.
    tab: Option<u64>,
    /// A code run's step has heard it.
    stepped: bool,
}

#[derive(Clone, PartialEq)]
struct TabSeen {
    title: String,
    connection: Option<Uuid>,
    /// The text's revision and its hash, taken only when the revision moves:
    /// the text itself is never kept.
    revision: u64,
    text: u64,
    /// A hash of a table tab's filters, sort and limit.
    query: u64,
    /// The table a table tab shows.
    shows: Option<String>,
    /// What the tab is, across closing and reopening: its file, or its
    /// table. A terminal or an unsaved tab has none.
    identity: Option<String>,
    /// The session it last held: a lost one is handed back before the loss
    /// is looked at.
    session: Option<SessionKey>,
}

#[derive(Clone, PartialEq)]
struct ConnSeen {
    name: String,
    state: &'static str,
    read_only: bool,
    always: bool,
    mine: bool,
}

#[derive(Default)]
struct Seen {
    tabs: BTreeMap<u64, TabSeen>,
    connections: BTreeMap<Uuid, ConnSeen>,
}

/// A call under way: what it changes itself is no news.
struct Call {
    id: u64,
    tool: String,
    /// An async request's own run: its answer is collected later.
    request: bool,
}

#[derive(Default)]
struct Session {
    seen: Option<Seen>,
    events: Vec<Event>,
    /// Events dropped because the session didn't ask for too long.
    dropped: usize,
    /// Identities of tabs seen closed, to say one is back.
    closed: Vec<String>,
    /// The tab the session last worked in.
    worked: Option<u64>,
    /// The user's tabs a successful call of the session has named.
    used: HashSet<u64>,
    /// Tabs the user released from the session: theirs again, until a call
    /// of it uses one anew.
    released: HashSet<u64>,
    running: Vec<Call>,
    /// Acts already used to explain a change.
    explained: HashMap<(Subject, Did), u64>,
    /// How far the acts and the Activity log have been read.
    acts: u64,
    log: u64,
}

#[derive(Default)]
struct News {
    seq: u64,
    calls: u64,
    sessions: HashMap<String, Session>,
    watched: HashMap<EntityId, Subscription>,
    queued: bool,
    /// Agents' reconnects under way or just done, per connection.
    reconnects: HashMap<Uuid, Reconnect>,
}

/// An agent's own reconnect: the answer to its call says it, so it is never
/// news to it, and to another session it is an agent's, whatever the
/// connection's own record of coming back says.
struct Reconnect {
    token: String,
    at: Instant,
    /// Sessions that have had it.
    heard: HashSet<String>,
}
impl Global for News {}

/// One session that can still hear: connected, or able to resume.
struct Follow {
    token: String,
    /// The program, for its allowances.
    program: String,
    /// The name it is shown by, as cancels name it.
    label: String,
}

/// Follows what can change, so that an event has the time it happened.
/// Called from `agents::start`.
pub(in crate::agents) fn start(t: &Target, cx: &mut App) {
    let registry = ConnectionRegistry::global(cx);
    let target = t.clone();
    cx.observe(&registry, move |_, cx| later(&target, cx)).detach();
    let target = t.clone();
    cx.observe_global::<AppPrefs>(move |cx| later(&target, cx)).detach();
    if let Some(profiles) = ProfileStore::try_global(cx) {
        let target = t.clone();
        cx.observe(&profiles, move |_, cx| later(&target, cx)).detach();
    }
    if let Some(hub) = Hub::try_global(cx) {
        let target = t.clone();
        cx.observe(&hub, move |_, cx| later(&target, cx)).detach();
    }
}

/// One look for any number of changes in one update.
fn later(t: &Target, cx: &mut App) {
    if std::mem::replace(&mut cx.default_global::<News>().queued, true) {
        return;
    }
    let t = t.clone();
    cx.defer(move |cx| {
        cx.default_global::<News>().queued = false;
        look(&t, cx);
    });
}

fn follows(cx: &App) -> Vec<Follow> {
    let Some(hub) = Hub::try_global(cx) else { return Vec::new() };
    let now = chrono::Utc::now();
    hub.read(cx)
        .sessions
        .all()
        .iter()
        .filter(|s| !s.expired(now))
        .map(|s| Follow { token: s.token.clone(), program: s.name.clone(), label: s.label().to_string() })
        .collect()
}

/// The tabs the session works in: its own, and those of the user's a call of
/// it has used. Never the rest of the window.
fn tabs_of(token: &str, t: &Target, cx: &App) -> (Vec<Entity<TerminalTab>>, Vec<Entity<QueryTab>>) {
    let Some(hub) = Hub::try_global(cx) else { return Default::default() };
    let hub = hub.read(cx);
    let (mut terminals, mut files): (Vec<_>, Vec<_>) = hub
        .live
        .get(token)
        .map(|l| (l.terminals.iter().filter_map(|w| w.upgrade()).collect(), l.files.iter().filter_map(|w| w.upgrade()).collect()))
        .unwrap_or_default();
    let session = cx.try_global::<News>().and_then(|n| n.sessions.get(token));
    if let (Some(session), Some(ws)) = (session, t.startup.read(cx).workspace()) {
        let ws = ws.read(cx);
        for tab in ws.terminal_tabs() {
            if session.used.contains(&tab.entity_id().as_u64()) && !terminals.contains(&tab) {
                terminals.push(tab);
            }
        }
        for tab in ws.all_query_tabs() {
            if session.used.contains(&tab.entity_id().as_u64()) && !files.contains(&tab) {
                files.push(tab);
            }
        }
        terminals.retain(|x| !session.released.contains(&x.entity_id().as_u64()));
        files.retain(|x| !session.released.contains(&x.entity_id().as_u64()));
    }
    (terminals, files)
}

fn hash(of: impl std::hash::Hash) -> u64 {
    let mut h = DefaultHasher::new();
    of.hash(&mut h);
    h.finish()
}

fn identity(tab: &Entity<QueryTab>, cx: &App) -> Option<String> {
    let f = tab.read(cx);
    if let Some(table) = f.table_target() {
        return Some(format!("table {:?} {}.{}", f.connection(cx), table.schema(), table.name()));
    }
    f.file_path().map(|p| format!("file {}", p.display()))
}

fn terminal_seen(tab: &Entity<TerminalTab>, cx: &App) -> TabSeen {
    let t = tab.read(cx);
    TabSeen { title: t.title().to_string(), connection: Some(t.connection()), revision: 0, text: 0, query: 0, shows: None, identity: None, session: t.session_key() }
}

fn file_seen(tab: &Entity<QueryTab>, was: Option<&TabSeen>, cx: &App) -> TabSeen {
    let f = tab.read(cx);
    let table = f.is_table_tab();
    let revision = f.text_revision();
    let text = match was {
        Some(was) if was.revision == revision => was.text,
        _ if table => 0,
        _ => hash(f.sql(cx)),
    };
    let query = if table {
        let q = f.results_controls().read(cx).query();
        hash(format!("{:?}{}{:?}{:?}", q.filters, q.any, q.sorts, q.limit))
    } else {
        0
    };
    TabSeen {
        title: f.title().to_string(),
        connection: f.connection(cx),
        revision,
        text,
        query,
        shows: f.table_target().map(|t| format!("{}.{}", t.schema(), t.name())),
        identity: identity(tab, cx),
        session: f.session_key(cx).or_else(|| was.and_then(|w| w.session)),
    }
}

fn access(connection: Uuid, program: &str, cx: &App) -> (bool, bool) {
    let read_only = ConnectionRegistry::global(cx).read(cx).profile(connection).is_some_and(|p| p.read_only);
    let always = AppPrefs::global(cx).prefs().agents.allowed(program, jnana_db::AllowKind::Writes).is_some();
    (read_only, always)
}

fn see(who: &Follow, terminals: &[Entity<TerminalTab>], files: &[Entity<QueryTab>], was: Option<&Seen>, cx: &App) -> Seen {
    let mut seen = Seen::default();
    let mut connections = Vec::new();
    for tab in terminals {
        let id = tab.entity_id().as_u64();
        let mut now = terminal_seen(tab, cx);
        now.session = now.session.or_else(|| was.and_then(|w| w.tabs.get(&id)).and_then(|w| w.session));
        seen.tabs.insert(id, now);
        connections.push(tab.read(cx).connection());
    }
    for tab in files {
        let id = tab.entity_id().as_u64();
        seen.tabs.insert(id, file_seen(tab, was.and_then(|w| w.tabs.get(&id)), cx));
        connections.extend(tab.read(cx).connection(cx));
    }
    for id in connections {
        let Some(name) = ConnectionRegistry::global(cx).read(cx).profile(id).map(|p| p.display_name()) else { continue };
        let (read_only, always) = access(id, &who.program, cx);
        let mine = Hub::try_global(cx).is_some_and(|h| h.read(cx).holds(&who.token, id));
        seen.connections.insert(id, ConnSeen { name, state: super::connection_word(id, cx).0, read_only, always, mine });
    }
    seen
}

fn by_who(who: Option<&Who>, token: &str) -> By {
    match who {
        Some(Who::User) => By::User,
        Some(Who::Jnana) => By::Jnana,
        Some(Who::Agent(agent)) if &**agent == token => By::Own,
        Some(Who::Agent(_)) => By::Agent,
        None => By::Unknown,
    }
}

/// Who did `did` to `subject`, if it was written down lately and not used
/// for an earlier change.
fn explain(acts: &[Act], explained: &mut HashMap<(Subject, Did), u64>, subject: Subject, did: Did, token: &str) -> By {
    let used = explained.get(&(subject, did)).copied().unwrap_or(0);
    let act = acts.iter().rev().find(|a| a.subject == subject && a.did == did && a.seq > used && a.at.elapsed() < EXPLAINS);
    let Some(act) = act else { return By::Unknown };
    explained.insert((subject, did), act.seq);
    by_who(act.by.as_ref(), token)
}

/// How the sessions of `connection`'s lost tabs ended, where that says who:
/// the ones its tabs hold or last held (`seen`), else the ones they would
/// use next.
fn lost_by(connection: Uuid, seen: &Seen, files: &[Entity<QueryTab>], label: &str, cx: &App) -> By {
    let registry = ConnectionRegistry::global(cx).read(cx);
    let held = seen.tabs.values().filter(|t| t.connection == Some(connection)).filter_map(|t| t.session);
    let next = files.iter().filter(|f| f.read(cx).connection(cx) == Some(connection)).filter_map(|f| f.read(cx).session_key_or_primary(cx));
    for key in held.chain(next) {
        use jnana_db::SessionEnd as End;
        match registry.user_session(key).and_then(|s| s.snapshot().ended).or_else(|| registry.snapshot(key).and_then(|s| s.ended.clone())) {
            Some(End::Stop) => return By::User,
            Some(End::AgentStop(name)) if name == label => return By::Own,
            Some(End::AgentStop(_)) => return By::Agent,
            Some(End::JnanaStop | End::TimeLimit) => return By::Jnana,
            Some(End::Server(_)) => return By::Server,
            _ => {}
        }
    }
    By::Unknown
}

/// Who opened a tab again: an agent's tool says so as it opens; with no
/// agent opening one now, it was the user.
fn reopened_by(tab: &Entity<QueryTab>, label: &str, cx: &App) -> By {
    if crate::agents::file_tools::opened_by_an_agent(tab.entity_id(), cx) {
        let own = Hub::try_global(cx).is_some_and(|h| h.read(cx).opened_by(tab.entity_id().as_u64()) == Some(label));
        return if own { By::Own } else { By::Agent };
    }
    let opening = cx
        .try_global::<News>()
        .is_some_and(|n| n.sessions.values().any(|s| s.running.iter().any(|c| matches!(c.tool.as_str(), "open_file" | "open_table" | "codemode"))));
    if opening { By::Unknown } else { By::User }
}

/// The runs stopped since `after` in these tabs, from the Activity log.
fn stops(who: &Follow, terminals: &[Entity<TerminalTab>], files: &[Entity<QueryTab>], after: u64, cx: &App) -> (u64, Vec<(By, u64, String)>) {
    let Some(log) = StatementLog::try_global(cx) else { return (after, Vec::new()) };
    let page = log.read(cx).read(after, 1000);
    let mut found = Vec::new();
    for entry in &page.entries {
        let Some(cancelled) = &entry.cancelled_by else { continue };
        let by = match cancelled {
            jnana_db::CancelledBy::User => By::User,
            jnana_db::CancelledBy::Jnana => By::Jnana,
            jnana_db::CancelledBy::Agent(name) if **name == *who.label => By::Own,
            jnana_db::CancelledBy::Agent(_) => By::Agent,
        };
        let ran_in = |key: Option<SessionKey>| key.is_some_and(|k| Some(k.connection) == entry.connection_id && Some(k.session) == entry.session);
        let tab = files
            .iter()
            .find(|f| entry.tab == Some(f.entity_id().as_u64()) || ran_in(f.read(cx).session_key(cx)))
            .map(|f| (f.entity_id().as_u64(), f.read(cx).title().to_string()))
            .or_else(|| terminals.iter().find(|t| ran_in(t.read(cx).session_key())).map(|t| (t.entity_id().as_u64(), t.read(cx).title().to_string())));
        if let Some((id, place)) = tab {
            found.push((by, id, place));
        }
    }
    (page.entries.last().map_or(after, |e| e.seq), found)
}

/// Reads every followed session's tabs and connections and notes what
/// changed since the last look.
fn look(t: &Target, cx: &mut App) {
    let followed = follows(cx);
    let tokens: HashSet<&str> = followed.iter().map(|f| f.token.as_str()).collect();
    cx.default_global::<News>().sessions.retain(|token, _| tokens.contains(token.as_str()));
    let open: HashSet<u64> = t
        .startup
        .read(cx)
        .workspace()
        .map(|ws| {
            let ws = ws.read(cx);
            ws.terminal_tabs().iter().map(|x| x.entity_id().as_u64()).chain(ws.all_query_tabs().iter().map(|x| x.entity_id().as_u64())).collect()
        })
        .unwrap_or_default();
    // A closed tab is not watched any more.
    cx.default_global::<News>().watched.retain(|id, _| open.contains(&id.as_u64()));
    let written = acts::since(0, cx);
    let newest_act = written.last().map_or(0, |a| a.seq);
    for who in &followed {
        let token = who.token.as_str();
        let (terminals, files) = tabs_of(token, t, cx);
        watch(&terminals, &files, t, cx);
        // Taken out while the rest is read, and put back below.
        let session = cx.default_global::<News>().sessions.entry(token.to_string()).or_default();
        let (was, mut closed, mut explained, acts_from, log_from) =
            (session.seen.take(), std::mem::take(&mut session.closed), std::mem::take(&mut session.explained), session.acts, session.log);
        let mut seen = see(who, &terminals, &files, was.as_ref(), cx);
        let at = Local::now();
        let mut found: Vec<(By, String, String, What, Option<u64>)> = Vec::new();
        let mut back = Vec::new();
        let log_read;
        if let Some(was) = was {
            for (id, old) in &was.tabs {
                let (place, subject, tab) = (old.title.clone(), Subject::Tab(*id), Some(*id));
                let Some(new) = seen.tabs.get(id) else {
                    if open.contains(id) {
                        found.push((By::Unknown, "the tab is no longer yours".into(), place, What::Released, tab));
                    } else {
                        closed.extend(old.identity.clone());
                        let by = explain(&written, &mut explained, subject, Did::Closed, token);
                        found.push((by, "the tab was closed".into(), place, What::Closed, tab));
                    }
                    continue;
                };
                // A table tab's title follows the table it shows: said once,
                // as the move, not as a rename too.
                if new.title != old.title && new.shows == old.shows {
                    let by = explain(&written, &mut explained, subject, Did::Renamed, token);
                    found.push((by, format!("the tab was renamed to {}", new.title), place.clone(), What::Renamed, tab));
                }
                if new.text != old.text {
                    let by = explain(&written, &mut explained, subject, Did::Edited, token);
                    found.push((by, "the file was edited".into(), place.clone(), What::Edited, tab));
                }
                if new.shows != old.shows {
                    let table = new.shows.as_deref().unwrap_or("nothing");
                    let followed = explain(&written, &mut explained, subject, Did::Followed, token);
                    let (by, what) = match followed {
                        By::Unknown => (explain(&written, &mut explained, subject, Did::Stepped, token), format!("the table tab moved to {table}")),
                        by => (by, format!("a foreign key was followed to {table}")),
                    };
                    found.push((by, what, place, What::Shows, tab));
                } else if new.query != old.query {
                    let by = explain(&written, &mut explained, subject, Did::Queried, token);
                    found.push((by, "the table's filter, sort or limit changed".into(), place, What::Query, tab));
                }
            }
            // Cards and questions: the answer, as it was given.
            for act in written.iter().filter(|a| a.seq > acts_from) {
                let what = match act.did {
                    Did::Allowed => "a card or question was allowed",
                    Did::Denied => "a card or question was denied",
                    Did::Unanswered => "a card or question closed unanswered",
                    _ => continue,
                };
                let Subject::Tab(id) = act.subject else { continue };
                // In a tab it shares, another agent's card is not this
                // one's: only a session that holds the connection hears.
                let mine = |tab: &&TabSeen| tab.connection.is_some_and(|c| Hub::try_global(cx).is_some_and(|h| h.read(cx).holds(token, c)));
                if let Some(tab) = seen.tabs.get(&id).or_else(|| was.tabs.get(&id)).filter(mine) {
                    found.push((by_who(act.by.as_ref(), token), what.into(), tab.title.clone(), What::Card, Some(id)));
                }
            }
            let (read, stopped) = stops(who, &terminals, &files, log_from, cx);
            log_read = read;
            for (by, id, place) in stopped {
                found.push((by, "a run was stopped".into(), place, What::Stopped, Some(id)));
            }
            // A closed file or table opened again, in whichever tab.
            if !closed.is_empty()
                && let Some(ws) = t.startup.read(cx).workspace()
            {
                for tab in ws.read(cx).all_query_tabs() {
                    let Some(ix) = identity(&tab, cx).and_then(|of| closed.iter().position(|c| *c == of)) else { continue };
                    closed.remove(ix);
                    let id = tab.entity_id().as_u64();
                    found.push((reopened_by(&tab, &who.label, cx), "the tab was reopened".into(), tab.read(cx).title().to_string(), What::Reopened, Some(id)));
                    back.push(id);
                }
            }
            // The tabs' sessions, apart from the connections changed below.
            let sessions = Seen { tabs: seen.tabs.clone(), connections: BTreeMap::new() };
            for (id, new) in &mut seen.connections {
                let Some(old) = was.connections.get(id) else { continue };
                // Connecting is on the way somewhere: said once it gets there.
                if new.state == "connecting" || new.state == "waiting_for_keychain" {
                    new.state = old.state;
                }
                let (place, subject) = (new.name.clone(), Subject::Connection(*id));
                // It was connected and no longer is: a press from before
                // (the connect that got it there) explains nothing that
                // brings it back. Only one made just now can be its cause.
                if old.state == "connected" && new.state != "connected" {
                    let spent = written
                        .iter()
                        .filter(|a| a.subject == subject && a.did == Did::Connected && a.seq <= acts_from && a.at.elapsed() > JUST_NOW)
                        .map(|a| a.seq)
                        .max();
                    if let Some(seq) = spent {
                        let used = explained.entry((subject, Did::Connected)).or_default();
                        *used = (*used).max(seq);
                    }
                }
                if new.state != old.state {
                    let (by, what, kind) = match (old.state, new.state) {
                        (_, "lost") => (lost_by(*id, &sessions, &files, &who.label, cx), "the session was lost".to_string(), What::Connection),
                        (from, "connected") => {
                            let by = match agents_reconnect(*id, token, cx) {
                                Some(true) => By::Own,
                                Some(false) => By::Agent,
                                None => explain(&written, &mut explained, subject, Did::Connected, token),
                            };
                            (by, if from == "lost" { "reconnected" } else { "connected" }.to_string(), What::Connected)
                        }
                        (_, "not_connected") => (explain(&written, &mut explained, subject, Did::Disconnected, token), "disconnected".to_string(), What::Connection),
                        (_, "failed") => (By::Unknown, "connecting failed".to_string(), What::Connection),
                        (_, state) => (By::Unknown, format!("the connection is now {state}"), What::Connection),
                    };
                    // The session's own reconnect is its call's answer.
                    if !(kind == What::Connected && by == By::Own) {
                        found.push((by, what, place.clone(), kind, None));
                    }
                }
                // Both are settings only the user can change.
                if new.read_only != old.read_only {
                    let to = if new.read_only { "on" } else { "off" };
                    found.push((By::User, format!("read-only was switched {to}"), place.clone(), What::Access, None));
                }
                if new.always != old.always {
                    let to = if new.always { "on" } else { "off" };
                    found.push((By::User, format!("Always allow was switched {to}"), place.clone(), What::Access, None));
                }
                if old.mine && !new.mine {
                    let holder = Hub::try_global(cx).and_then(|h| h.read(cx).holder(None, *id));
                    if let Some((other, ..)) = holder.filter(|(other, ..)| *other != who.label) {
                        found.push((By::Agent, format!("another agent ({other}) now holds the connection"), place, What::Held, None));
                    }
                }
            }
        } else {
            // From here on; nothing before is news.
            log_read = StatementLog::try_global(cx).map_or(0, |l| l.read(cx).activity().last_seq());
        }
        for (by, what, place, kind, tab) in found {
            note(token, Event { seq: 0, at, by, what, place, kind, tab, stepped: false }, cx);
        }
        if let Some(session) = cx.default_global::<News>().sessions.get_mut(token) {
            session.seen = Some(seen);
            session.closed = closed;
            session.explained = explained;
            session.acts = newest_act;
            session.log = log_read;
            session.used.extend(back);
        }
    }
}

/// Watches the sessions' tabs, so what happens in them is timed.
fn watch(terminals: &[Entity<TerminalTab>], files: &[Entity<QueryTab>], t: &Target, cx: &mut App) {
    for tab in terminals {
        let id = tab.entity_id();
        if cx.try_global::<News>().is_none_or(|n| !n.watched.contains_key(&id)) {
            let target = t.clone();
            let watching = cx.observe(tab, move |_, cx| later(&target, cx));
            cx.default_global::<News>().watched.insert(id, watching);
        }
    }
    for tab in files {
        let id = tab.entity_id();
        if cx.try_global::<News>().is_none_or(|n| !n.watched.contains_key(&id)) {
            let target = t.clone();
            let watching = cx.observe(tab, move |_, cx| later(&target, cx));
            cx.default_global::<News>().watched.insert(id, watching);
        }
    }
}

/// Whether a call of `tool` connects what isn't connected.
fn connects(tool: &str) -> bool {
    matches!(tool, "run" | "run_file" | "ask_to_run" | "reconnect" | "open_terminal" | "open_file" | "open_table" | "table_query" | "table_read" | "table_edit" | "table_mark" | "codemode")
}

fn note(token: &str, mut event: Event, cx: &mut App) {
    let denied = event.what.ends_with("was denied");
    // With a request not yet collected the Deny may be its card's, whatever
    // else is under way: news. A call's own Deny is then dropped from its
    // answer (`said_already`).
    let uncollected = denied && Hub::try_global(cx).is_some_and(|h| !h.read(cx).requests.of_session(token).is_empty());
    let news = cx.default_global::<News>();
    news.seq += 1;
    event.seq = news.seq;
    let session = news.sessions.entry(token.to_string()).or_default();
    // What a call under way did itself isn't news, to it or to a call beside
    // it. Only what has it as its source: the rest is said.
    // A write's Allow or Deny is told in that write's answer. A Deny of an
    // async request's card is told now: that answer waits to be collected,
    // and no call under way gives it.
    let allowed = event.kind == What::Card && !uncollected
        && (event.what.ends_with("was allowed") || denied)
        // A code run is not a call that answers a Deny: its own calls are,
        // each counted while it is under way.
        && session.running.iter().any(|c| !(denied && (c.request || c.tool == "codemode")) && matches!(c.tool.as_str(), "run" | "run_file" | "ask_to_run" | "table_edit" | "delete_file" | "codemode" | "wait"));
    let own = !session.running.is_empty()
        && (allowed || event.by == By::Own || (event.kind == What::Connected && event.by == By::Unknown && session.running.iter().any(|c| connects(&c.tool))));
    if own {
        return;
    }
    let events = &mut session.events;
    // One line for a burst of typing.
    if let Some(last) = events.last_mut()
        && event.kind == What::Edited
        && last.kind == What::Edited
        && last.tab == event.tab
        && last.by == event.by
    {
        (last.at, last.seq, last.stepped) = (event.at, event.seq, false);
        return;
    }
    events.push(event);
    if events.len() > KEPT {
        events.remove(0);
        session.dropped += 1;
    }
}

/// `client` is about to reconnect `connection` itself.
pub(in crate::agents) fn agent_reconnects(client: ClientId, connection: Uuid, cx: &mut App) {
    let Some(token) = Hub::try_global(cx).and_then(|h| h.read(cx).session_token(client)) else { return };
    cx.default_global::<News>().reconnects.insert(connection, Reconnect { token, at: Instant::now(), heard: HashSet::new() });
}

/// It didn't connect: what brings `connection` back later is not its doing.
pub(in crate::agents) fn agent_reconnect_failed(connection: Uuid, cx: &mut App) {
    cx.default_global::<News>().reconnects.remove(&connection);
}

/// Whether `connection` just came back by an agent's own reconnect, and if
/// by `token`'s; once for each session.
fn agents_reconnect(connection: Uuid, token: &str, cx: &mut App) -> Option<bool> {
    let reconnect = cx.default_global::<News>().reconnects.get_mut(&connection).filter(|r| r.at.elapsed() < EXPLAINS)?;
    reconnect.heard.insert(token.to_string()).then(|| reconnect.token == token)
}

/// An agent's tool does `did` to `tab`: written down for every session to
/// say, as its own or another agent's.
pub(in crate::agents) fn agent_did(client: ClientId, did: Did, tab: EntityId, cx: &mut App) {
    let Some(token) = Hub::try_global(cx).and_then(|h| h.read(cx).session_token(client)) else { return };
    acts::record(Subject::Tab(tab.as_u64()), did, Some(Who::Agent(token.into())), cx);
}

/// The user released `connection` from session `token`: its tabs there are
/// theirs again and no longer followed. The `released` answer says so, once.
pub(in crate::agents) fn released(token: &str, connection: Uuid, cx: &mut App) {
    let Some(session) = cx.default_global::<News>().sessions.get_mut(token) else { return };
    let Some(seen) = session.seen.as_mut() else { return };
    let theirs: Vec<u64> = seen.tabs.iter().filter(|(_, tab)| tab.connection == Some(connection)).map(|(id, _)| *id).collect();
    for id in theirs {
        seen.tabs.remove(&id);
        session.used.remove(&id);
        session.released.insert(id);
        if session.worked == Some(id) {
            session.worked = None;
        }
    }
    seen.connections.remove(&connection);
}

/// The agent's own `release_file`: the tab is the user's again, which the
/// call's answer says.
pub(in crate::agents) fn gave_back(client: ClientId, tab: EntityId, cx: &mut App) {
    let Some(token) = Hub::try_global(cx).and_then(|h| h.read(cx).session_token(client)) else { return };
    let id = tab.as_u64();
    let Some(session) = cx.default_global::<News>().sessions.get_mut(&token) else { return };
    session.used.remove(&id);
    session.released.insert(id);
    if let Some(seen) = session.seen.as_mut() {
        seen.tabs.remove(&id);
    }
}

/// A transaction ended in one of the sessions' tabs (`wait_tools` records
/// how, and by whom).
pub(in crate::agents) fn transaction_ended(key: SessionKey, holder: Option<EntityId>, e: &Ended, t: &Target, cx: &mut App) {
    let writes = match e.writes {
        Some(1) => "1 write".to_string(),
        Some(n) => format!("{n} writes"),
        None => "writes".to_string(),
    };
    let written = acts::since(0, cx);
    for who in follows(cx) {
        let (terminals, files) = tabs_of(&who.token, t, cx);
        let terminal = terminals.iter().find(|x| x.read(cx).session_key() == Some(key));
        // A file or table tab hands its session back when it is done with
        // it: the one that held it while the transaction was open, and with
        // none known, the one whose next run would use it.
        let file = files.iter().find(|x| {
            let f = x.read(cx);
            f.session_key(cx) == Some(key)
                || match holder {
                    Some(holder) => x.entity_id() == holder,
                    None => f.session_key_or_primary(cx) == Some(key),
                }
        });
        let (id, place) = match (terminal, file) {
            (Some(x), _) => (x.entity_id().as_u64(), x.read(cx).title().to_string()),
            (None, Some(x)) => (x.entity_id().as_u64(), x.read(cx).title().to_string()),
            (None, None) => continue,
        };
        let server = e.why.as_deref().is_some_and(|w| super::super::wait_tools::done_by_server(w).is_some());
        // One agent per connection: an agent's statement there is this
        // session's only if the connection is this session's.
        let holds = Hub::try_global(cx).is_some_and(|h| h.read(cx).holds(&who.token, key.connection));
        let agents = || if holds { By::Own } else { By::Agent };
        // A terminal's own COMMIT or ROLLBACK says who typed or pressed it.
        let typed = terminal.is_some_and(|x| {
            x.read(cx).blocks().last().is_some_and(|b| b.run_by == jnana_terminal::RunBy::You && super::super::tools::last_ending(&b.input).is_some())
        });
        let by = match e.ended_by {
            "jnana" if server => By::Server,
            "jnana" => By::Jnana,
            _ => {
                // What was written down in the tab for this end (the user's
                // press, an agent's rollback), each once.
                let mut explained = cx.default_global::<News>().sessions.get_mut(&who.token).map(|s| std::mem::take(&mut s.explained)).unwrap_or_default();
                let said = explain(&written, &mut explained, Subject::Tab(id), Did::Ended, &who.token);
                if let Some(session) = cx.default_global::<News>().sessions.get_mut(&who.token) {
                    session.explained = explained;
                }
                let agent_run = e.ended_by == "agent" || file.is_some_and(|f| f.read(cx).is_agent_run());
                match said {
                    By::Unknown if agent_run => agents(),
                    By::Unknown if typed => By::User,
                    said => said,
                }
            }
        };
        let what = match e.status {
            OUTCOME_UNKNOWN => format!("whether {writes} were committed is not known"),
            status => {
                let verb = if status == "committed" { "committed" } else { "rolled back" };
                let why = e.why.as_deref().map(|w| format!(": {w}")).unwrap_or_default();
                format!("the open transaction was {verb} ({writes}){why}")
            }
        };
        note(&who.token, Event { seq: 0, at: e.at, by, what, place, kind: What::Ended, tab: Some(id), stepped: false }, cx);
    }
}

/// The tabs a call names, or its answer does, that are there.
fn named(client: ClientId, args: &Value, result: Option<&Value>, t: &Target, cx: &App) -> Vec<u64> {
    let Some(hub) = Hub::try_global(cx) else { return Vec::new() };
    let hub = hub.read(cx);
    let there: HashSet<u64> = t
        .startup
        .read(cx)
        .workspace()
        .map(|ws| {
            let ws = ws.read(cx);
            ws.terminal_tabs().iter().map(|x| x.entity_id().as_u64()).chain(ws.all_query_tabs().iter().map(|x| x.entity_id().as_u64())).collect()
        })
        .unwrap_or_default();
    [Some(args), result]
        .into_iter()
        .flatten()
        .flat_map(|v| {
            [("terminal", Handle::Terminal), ("file", Handle::File)].iter().filter_map(|(key, kind)| {
                let said = v.get(*key)?;
                said.as_u64().or_else(|| hub.resolve_handle(client, *kind, said.as_str()?))
            })
        })
        .filter(|id| there.contains(id))
        .collect()
}

/// A call of `tool` begins: what happened until now is news. The call's
/// number, for [`after`].
pub(in crate::agents) fn before(client: ClientId, tool: &str, args: &Value, t: &Target, cx: &mut App) -> u64 {
    look(t, cx);
    let Some(token) = Hub::try_global(cx).and_then(|h| h.read(cx).session_token(client)) else { return 0 };
    let news = cx.default_global::<News>();
    news.calls += 1;
    let id = news.calls;
    news.sessions.entry(token).or_default().running.push(Call { id, tool: tool.to_string(), request: args.get("_request").is_some() });
    id
}

/// The call ended. One that ran (never a refused one, so a guessed number is
/// no way in) is a sign the session works in the tabs it named.
pub(in crate::agents) fn after(client: ClientId, args: &Value, result: &Res, call: u64, t: &Target, cx: &mut App) {
    let Some(token) = Hub::try_global(cx).and_then(|h| h.read(cx).session_token(client)) else { return };
    if let Ok(answer) = result {
        let tabs = named(client, args, Some(answer), t, cx);
        let session = cx.default_global::<News>().sessions.entry(token.clone()).or_default();
        if let Some(id) = tabs.first() {
            session.worked = Some(*id);
        }
        for id in &tabs {
            session.released.remove(id);
        }
        session.used.extend(tabs);
    }
    // Looked at while the call still counts as under way.
    look(t, cx);
    if let Some(session) = cx.default_global::<News>().sessions.get_mut(&token) {
        session.running.retain(|c| c.id != call);
    }
}

fn said(e: &Event) -> Value {
    let mut out = json!({ "at": sessions::clock_s(e.at), "what": e.what, "where": e.place });
    if let Some(by) = e.by.word() {
        out["by"] = json!(by);
    }
    out
}

/// For a code run's step: what happened in the tab it works in since `since`
/// (the run's start), each said to one step. The run's own answer still says
/// it all.
pub(in crate::agents) fn for_step(client: ClientId, args: &Value, result: &Res, since: DateTime<Local>, t: &Target, cx: &mut App) -> Option<Value> {
    look(t, cx);
    let token = Hub::try_global(cx)?.read(cx).session_token(client)?;
    let tabs = named(client, args, result.as_ref().ok(), t, cx);
    let events: Vec<Value> = cx
        .default_global::<News>()
        .sessions
        .get_mut(&token)?
        .events
        .iter_mut()
        .filter(|e| !e.stepped && e.at >= since && e.tab.is_some_and(|id| tabs.contains(&id)))
        .map(|e| {
            e.stepped = true;
            said(e)
        })
        .collect();
    (!events.is_empty()).then_some(Value::Array(events))
}

/// Whether the user wrote in a file tab's open transaction, by its runs'
/// record (`None` the user's).
fn writer_of(tab: &Entity<QueryTab>, cx: &App) -> Option<&'static str> {
    let key = tab.read(cx).session_key(cx)?;
    let transactions = jnana_query::txn::Transactions::try_global(cx)?;
    let users = transactions.read(cx).open(key)?.writers().iter().any(Option::is_none);
    users.then_some("user")
}

/// A table tab's open transaction as its own answers tell it (the table's
/// edits, `table_tools::state`), so that `now` and `table_read` never
/// disagree on whose it is or how it ends.
fn table_open(client: ClientId, tab: &Entity<QueryTab>, cx: &App) -> Option<Value> {
    let mut open = super::super::table_tools::listed_transaction(client, tab, cx)?;
    let changes = open["changes"].as_object()?;
    let by = if changes.contains_key("user") {
        "user"
    } else if changes.keys().all(|k| k == "you") {
        "agent"
    } else {
        "another_agent"
    };
    let writes: u64 = changes.values().filter_map(Value::as_u64).sum();
    open["opened_by"] = json!(by);
    open["writes"] = json!(writes);
    Some(open)
}

/// `now`: the connections, tabs, transactions and questions of `client`'s
/// session. `listed`: the answer's `app_state` already lists connections and
/// tabs, so they aren't said twice.
fn now(client: ClientId, listed: bool, t: &Target, cx: &mut App) -> Value {
    let Some(hub) = Hub::try_global(cx) else { return Value::Null };
    let (token, program) = {
        let h = hub.read(cx);
        (h.session_token(client).unwrap_or_default(), h.client_name(client).unwrap_or_default())
    };
    let (terminals, files) = tabs_of(&token, t, cx);
    let mut out = Map::new();

    let mut connections: Vec<Uuid> = terminals.iter().map(|x| x.read(cx).connection()).chain(files.iter().filter_map(|x| x.read(cx).connection(cx))).collect();
    connections.sort();
    connections.dedup();
    let entries: Vec<Value> = connections
        .into_iter()
        .filter_map(|id| {
            let p = ConnectionRegistry::global(cx).read(cx).profile(id)?.clone();
            let (read_only, always) = access(id, &program, cx);
            let mut e = json!({
                "name": p.display_name(),
                "engine": format!("{:?}", p.engine).to_lowercase(),
                "state": super::connection_word(id, cx).0,
                "access": if read_only { "read_only" } else if always { "always_allow" } else { "ask_writes" },
            });
            if read_only {
                e["read_only"] = json!(true);
            }
            if p.environment == Some(jnana_db::Environment::Production) {
                e["production"] = json!(true);
            }
            Some(e)
        })
        .collect();

    struct Tab {
        id: u64,
        handle: Handle,
        title: String,
        kind: &'static str,
        running: bool,
        open: Option<Value>,
        waits: Option<&'static str>,
        /// Its own session's loss, whatever the connection says.
        session: Option<&'static str>,
    }
    let mut tabs: Vec<Tab> = Vec::new();
    for tab in &terminals {
        let x = tab.read(cx);
        tabs.push(Tab {
            id: tab.entity_id().as_u64(),
            handle: Handle::Terminal,
            title: x.title().to_string(),
            kind: "terminal",
            running: x.is_running(),
            open: super::super::tools::transaction_in(x, cx),
            waits: if x.awaits_approval() { Some("a write card") } else { x.confirming().then_some("a confirmation") },
            session: (x.link_state() == jnana_terminal::LinkState::Lost).then_some("lost"),
        });
    }
    for tab in &files {
        let f = tab.read(cx);
        let waits = if f.confirming().is_some() {
            Some("a confirmation")
        } else if f.delete_asking().is_some() || f.results_controls().read(cx).agent_asking() {
            Some("a write card")
        } else {
            None
        };
        let session = if f.is_reconnecting() {
            Some("reconnecting")
        } else if f.waits_for_users_reconnect(cx) {
            Some("lost, waits for the user's Reconnect")
        } else {
            f.session_is_lost().then_some("lost")
        };
        tabs.push(Tab {
            id: tab.entity_id().as_u64(),
            handle: Handle::File,
            title: f.title().to_string(),
            kind: if f.is_table_tab() { "table" } else { "file" },
            running: f.is_running(),
            open: f
                .is_table_tab()
                .then(|| table_open(client, tab, cx))
                .flatten()
                // With no session of its own and the primary held by no
                // tab, an open transaction there is the one its next run
                // would join.
                .or_else(|| {
                    let connection = f.connection(cx)?;
                    let registry = ConnectionRegistry::global(cx).read(cx);
                    let key = f.session_key(cx).or_else(|| f.session_key_or_primary(cx).filter(|k| registry.holder_of(*k).is_none()));
                    super::super::tools::transaction_of(key, connection, cx)
                }),
            waits,
            session,
        });
    }

    let transactions: Vec<Value> = tabs
        .iter()
        .filter_map(|tab| {
            let open = tab.open.as_ref().filter(|o| o["open"] == true)?;
            let by = match open["opened_by"].as_str() {
                Some("agent") => "you",
                Some("user") => "user",
                Some("another_agent") => "agent",
                // A file tab: by who wrote in it.
                _ => files.iter().find(|f| f.entity_id().as_u64() == tab.id).and_then(|f| writer_of(f, cx)).unwrap_or("not known"),
            };
            let next = open["next"].as_str().unwrap_or("COMMIT or ROLLBACK");
            Some(json!({ "where": tab.title, "by": by, "writes": open["writes"], "rows": open["rows_changed"], "next": next }))
        })
        .collect();
    let waiting: Vec<Value> = tabs.iter().filter_map(|tab| tab.waits.map(|w| json!(format!("{w} in {}", tab.title)))).collect();
    let lost: Vec<Value> = tabs.iter().filter_map(|tab| tab.session.map(|s| json!({ "where": tab.title, "session": s }))).collect();
    let running = tabs.iter().any(|tab| tab.running);

    if listed {
        out.insert("connections_and_tabs".into(), json!("in app_state"));
        if !lost.is_empty() {
            out.insert("sessions".into(), Value::Array(lost));
        }
    } else {
        if !entries.is_empty() {
            out.insert("connections".into(), Value::Array(entries));
        }
        let worked = cx.try_global::<News>().and_then(|n| n.sessions.get(&token)).and_then(|s| s.worked);
        // The one worked in is always listed.
        tabs.sort_by_key(|tab| Some(tab.id) != worked);
        let more = tabs.len().saturating_sub(TABS);
        let listed: Vec<Value> = tabs
            .iter()
            .take(TABS)
            .map(|tab| {
                let handle = Hub::global(cx).update(cx, |h, _| h.handle(client, tab.handle, tab.id));
                let mut e = json!({ "handle": handle, "title": tab.title, "kind": tab.kind });
                if tab.running {
                    e["running"] = json!(true);
                }
                if let Some(session) = tab.session {
                    e["session"] = json!(session);
                }
                e
            })
            .collect();
        if let (Some(first), Some(worked)) = (listed.first(), worked)
            && tabs.first().is_some_and(|tab| tab.id == worked)
        {
            out.insert("worked_in".into(), first["handle"].clone());
        }
        if !listed.is_empty() {
            out.insert("tabs".into(), Value::Array(listed));
        }
        if more > 0 {
            out.insert("more_tabs".into(), json!(more));
        }
    }
    let transactions = match (transactions.is_empty(), running) {
        (true, false) => json!("none"),
        (true, true) => json!("none open; a statement is still running"),
        (false, _) => Value::Array(transactions),
    };
    out.insert("transactions".into(), transactions);
    if !waiting.is_empty() {
        out.insert("waits_for_user".into(), Value::Array(waiting));
    }
    Value::Object(out)
}

/// What the answer itself tells is not told again beside it: its own
/// reconnect (the agent's, never also Jnana's), and the user's Deny.
fn said_already(events: &mut Vec<Event>, result: &Res) {
    let field = |key: &str| match result {
        Ok(v) => v.get(key).cloned(),
        Err(e) => e.extra.as_ref().and_then(|x| x.get(key)).cloned(),
    };
    let reconnected = field("reconnected").is_some_and(|v| v.is_object()) || (field("connected") == Some(json!(true)) && field("attempts").is_some());
    if reconnected {
        events.retain(|e| e.kind != What::Connected);
    }
    let declined = matches!(result, Err(e) if e.code == super::super::errors::Code::Declined)
        || field("status") == Some(json!("declined"))
        || field("result").is_some_and(|r| r["status"] == json!("declined"));
    if declined && let Some(ix) = events.iter().rposition(|e| e.kind == What::Card && e.what.ends_with("was denied")) {
        events.remove(ix);
    }
}

/// Puts `since_last_call` (taken once, and only by an answer that can carry
/// it) and `now` on an answer or refusal.
pub(in crate::agents) fn stamp(client: ClientId, result: &mut Res, t: &Target, cx: &mut App) {
    if matches!(result, Ok(v) if !v.is_object()) {
        return;
    }
    look(t, cx);
    let listed = match result {
        Ok(v) => v.get("app_state").is_some(),
        Err(e) => e.extra.as_ref().is_some_and(|x| x.get("app_state").is_some()),
    };
    let token = Hub::try_global(cx).and_then(|h| h.read(cx).session_token(client));
    let (mut events, dropped) = token
        .and_then(|token| cx.default_global::<News>().sessions.get_mut(&token).map(|s| (std::mem::take(&mut s.events), std::mem::take(&mut s.dropped))))
        .unwrap_or_default();
    events.sort_by_key(|e| (e.at, e.seq));
    said_already(&mut events, result);
    let over = events.len().saturating_sub(LISTED);
    let since: Vec<Value> = events.iter().skip(over).map(said).collect();
    let earlier = over + dropped;
    let now = now(client, listed, t, cx);
    let fill = |out: &mut Map<String, Value>| {
        if !since.is_empty() {
            out.insert("since_last_call".into(), Value::Array(since.clone()));
            if earlier > 0 {
                out.insert("earlier_not_listed".into(), json!(earlier));
            }
        }
        if !now.is_null() {
            out.insert("now".into(), now.clone());
        }
    };
    match result {
        Ok(Value::Object(out)) => fill(out),
        Ok(_) => {}
        Err(e) => {
            let mut extra = match e.extra.take() {
                Some(Value::Object(o)) => o,
                _ => Map::new(),
            };
            fill(&mut extra);
            e.extra = Some(Value::Object(extra));
        }
    }
}
