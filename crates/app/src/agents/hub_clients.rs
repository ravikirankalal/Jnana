//! The hub's clients and sessions: who is connected, how a client comes in,
//! resumes a session, leaves and expires (`impl Hub`, UI thread).
//!
//! Not here: the sessions' tabs and handles (hub_tabs.rs), the per-connection
//! holds (hub_holds.rs), the socket (socket.rs), the hello and its dialog
//! (hello.rs).

use std::os::unix::net::UnixStream;

use gpui_kit::{App, Context, Entity, WeakEntity};
use jnana_terminal::TerminalTab;
use serde_json::Value;

use super::errors::{self, AgentError};
use super::{ClientId, Client, GlobalHub, Hub, activity, approval, code, identity, record, sessions};

impl Hub {
    pub fn global(cx: &App) -> Entity<Hub> {
        cx.global::<GlobalHub>().0.clone()
    }

    pub(crate) fn try_global(cx: &App) -> Option<Entity<Hub>> {
        cx.try_global::<GlobalHub>().map(|g| g.0.clone())
    }

    /// Phase 15c: the sessions' holds through the merged-into map.
    pub(super) fn follow_merges(&mut self, cx: &mut Context<Self>) {
        let Some(profiles) = jnana_connections::ProfileStore::try_global(cx) else { return };
        let links = profiles.read(cx).links().clone();
        let moved = self.sessions.resolve_connections(|id| links.resolve(id));
        if !moved.is_empty() {
            for (token, was, now) in moved {
                self.merged_since.entry(token).or_default().push((was, now));
            }
            sessions::save(&self.sessions);
            cx.notify();
        }
    }

    /// QA D-A2: the merges `client`'s session hasn't been told of yet,
    /// taken (each is told once).
    pub(crate) fn take_merged_since(&mut self, client: ClientId) -> Vec<(uuid::Uuid, uuid::Uuid)> {
        let Some(token) = self.session_token(client) else { return Vec::new() };
        self.merged_since.remove(&token).unwrap_or_default()
    }

    /// The client's program name ("Claude Code"): how allowed clients,
    /// and Always allow know it.
    pub fn client_name(&self, id: ClientId) -> Option<String> {
        self.clients.iter().find(|c| c.id == id).map(|c| c.name.clone())
    }

    /// 17g: how the app names client `id` to the user: its session's
    /// registered name ("RaviBot"), else its program's name.
    pub fn agent_label(&self, id: ClientId) -> Option<String> {
        match self.sessions.of_client(id) {
            Some(s) => Some(s.label().to_string()),
            None => self.client_name(id),
        }
    }

    /// Phase 23: who an agent's stop names in Activity ("Stopped by
    /// LedgerBot"): its session's **registered** name only, never the
    /// program's. `None` before `register` (every tool is refused then).
    pub(crate) fn cancelled_by(&self, id: ClientId) -> Option<jnana_db::CancelledBy> {
        let name = self.sessions.of_client(id)?.identity.name.clone()?;
        Some(jnana_db::CancelledBy::Agent(name.into()))
    }

    /// 17g: client `id`'s session identity (name, purpose, folder,
    /// start), with its program name and path, for the agent's details.
    pub fn identity_of(&self, id: ClientId) -> Option<(identity::Identity, String, String)> {
        let s = self.sessions.of_client(id)?;
        Some((s.identity.clone(), s.name.clone(), s.path.clone()))
    }

    /// The names of the clients connected now, in the order they came.
    pub fn connected(&self) -> Vec<String> {
        self.clients.iter().map(|c| c.name.clone()).collect()
    }

    /// 17g: the clients connected now as the user knows them (their
    /// registered names), in the order they came.
    pub fn connected_labels(&self) -> Vec<String> {
        self.clients.iter().filter_map(|c| self.agent_label(c.id)).collect()
    }

    /// 17g: the user renames session `token` (AgentDetails' Rename…); the
    /// agent hears it once on its next answer. Why not, in the user's words.
    pub fn rename_session(&mut self, token: &str, name: &str, cx: &mut Context<Self>) -> Result<(), String> {
        identity::rename(&mut self.sessions, token, name, chrono::Utc::now())?;
        sessions::save(&self.sessions);
        cx.notify();
        Ok(())
    }

    pub fn is_connected(&self, name: &str) -> bool {
        self.clients.iter().any(|c| c.name == name)
    }

    /// Who client `id` is, as the database session tells agents apart: by its
    /// session token, so never made without it. The send, the write card and
    /// whoever else asks the session use this one. `None`: Jnana doesn't know
    /// which agent.
    pub fn agent_note(&self, id: ClientId) -> Option<jnana_db::AgentNote> {
        Some(jnana_db::AgentNote {
            name: self.client_name(id)?.into(),
            agent_name: self.agent_label(id).map(Into::into),
            session: self.session_token(id).map(Into::into),
            ..Default::default()
        })
    }

    /// The session token `id` is attached to (14j).
    pub fn session_token(&self, id: ClientId) -> Option<String> {
        self.sessions.of_client(id).map(|s| s.token.clone())
    }

    pub(crate) fn sessions(&self) -> &sessions::Sessions {
        &self.sessions
    }

    /// The client's name and program.
    pub(crate) fn client_of(&self, id: ClientId) -> Option<(String, String)> {
        self.clients.iter().find(|c| c.id == id).map(|c| (c.name.clone(), c.path.clone()))
    }

    /// A client in: it resumes `session` when that is its own and free
    /// (14j), else it gets a new one. Its id, its token, and whether it
    /// resumed.
    pub(super) fn add(&mut self, name: String, path: String, folder: Option<std::path::PathBuf>, stream: UnixStream, session: Option<String>, cx: &mut Context<Self>) -> (ClientId, String, bool) {
        self.next += 1;
        let id = self.next;
        let now = chrono::Utc::now();
        self.clients.push(Client { id, name: name.clone(), path: path.clone(), stream });
        self.ever_connected = true;
        let resumed = session.as_deref().is_some_and(|token| self.sessions.attach(token, &name, &path, id, now).is_ok());
        let token = if resumed { session.expect("resumed") } else { self.sessions.issue(&name, &path, id, now) };
        // 17g: the folder its program runs in, as read now from its process.
        if let Some(rec) = self.sessions.get_mut(&token) {
            rec.identity.folder = folder.or(rec.identity.folder.take());
        }
        sessions::save(&self.sessions);
        self.recount();
        cx.notify();
        (id, token, resumed)
    }

    /// `resume { session }` (14j): `id` takes `token` over; the session it
    /// had moves into it. Refused with `no_session` (14d).
    pub(crate) fn resume(&mut self, id: ClientId, token: &str) -> Result<(), AgentError> {
        let (name, path) = self.client_of(id).ok_or_else(errors::client_gone)?;
        let old = self.session_token(id).filter(|t| t != token);
        self.sessions.attach(token, &name, &path, id, chrono::Utc::now())?;
        if let Some(old) = old.as_deref() {
            self.requests.move_session(old, token);
        }
        if let Some(old) = old
            && let Some(moved) = self.live.remove(&old)
        {
            let live = self.live.entry(token.to_string()).or_default();
            live.terminals.extend(moved.terminals);
            live.files.extend(moved.files);
            // The handles the agent already has (this connection's) stay;
            // the resumed session's tabs number on after them. Live retest
            // 3: the other way round, the user's terminal went from t1 to t2
            // and t1 named the resumed terminal.
            let mut book = moved.book;
            book.absorb(&live.book);
            live.book = book;
        }
        sessions::save(&self.sessions);
        // Its next answer says where the resumed session stands.
        self.told_state.remove(&id);
        Ok(())
    }

    /// The answer a resumed session gives on its client's next tool call.
    pub(crate) fn set_resumed(&mut self, id: ClientId, answer: Value) {
        self.resumed.insert(id, answer);
    }

    pub(super) fn take_resumed(&mut self, id: ClientId) -> Option<Value> {
        self.resumed.remove(&id)
    }

    /// Whether this is `id`'s first answer since it connected or resumed:
    /// true once.
    pub(super) fn first_answer(&mut self, id: ClientId) -> bool {
        self.told_state.insert(id)
    }

    /// 14m: the activity follows the clients and the calls running.
    pub(super) fn recount(&mut self) {
        let count = self.clients.len() + self.running;
        if count == 0 && self.activity.is_none() {
            return;
        }
        self.activity.get_or_insert_with(|| activity::ActivityGuard::new(activity::system())).follow(count);
    }

    pub(super) fn call_started(&mut self) {
        self.running += 1;
        self.recount();
    }

    pub(super) fn call_ended(&mut self, id: ClientId) {
        self.running = self.running.saturating_sub(1);
        self.sessions.seen(id, chrono::Utc::now());
        self.recount();
    }

    /// The client left (or was disconnected): its session waits for the
    /// grace (decision 8); its terminals stay open for the user to read,
    /// and say it is gone.
    pub(super) fn remove(&mut self, id: ClientId, cx: &mut Context<Self>) {
        let Some(at) = self.clients.iter().position(|c| c.id == id) else { return };
        let client = self.clients.remove(at);
        let _ = client.stream.shutdown(std::net::Shutdown::Both);
        self.client_left(id, &client.name, cx);
    }

    /// Client `id` (agent `name`) is gone, its socket closed: what its
    /// leaving does to its tabs, the log and its session.
    pub(super) fn client_left(&mut self, id: ClientId, name: &str, cx: &mut Context<Self>) {
        // Run 12d: the log and the panel say its registered name ("Qa32Bot
        // left"), never its program's (still attached here: detached below).
        let shown = self.sessions.of_client(id).map(|s| s.label().to_string()).unwrap_or_else(|| name.to_string());
        if let Some(live) = self.live_of(id) {
            let (terminals, files): (Vec<_>, Vec<_>) =
                (live.terminals.iter().filter_map(WeakEntity::upgrade).collect(), live.files.iter().filter_map(WeakEntity::upgrade).collect());
            for tab in terminals {
                // Its write waiting for Run it is cancelled: never run for
                // an agent that left (it hears so when it resumes).
                approval::cancel_approvals(&tab, "the agent disconnected", cx);
                tab.update(cx, |t, cx| {
                    t.set_agent_connected(false, cx);
                    // QA Run 12 (defect 7): a terminal it left never says
                    // it is working in it ("reconnected this terminal …
                    // and is working in it"): its usual "not connected"
                    // copy instead.
                    t.set_strip_note(None, cx);
                });
            }
            for file in files {
                file.update(cx, |f, cx| f.set_agent_strip(None, cx));
            }
        }
        // "Claude Code left (its session ended)" where it was working,
        // unless another client of that name still is.
        if !self.clients.iter().any(|c| c.name == name) {
            // QA Run 11b: a drop can resume until its grace ends; a clean
            // leave (goodbye) cannot.
            let until = (self.ending != Some(id)).then(|| chrono::Local::now() + chrono::Duration::from_std(sessions::GRACE).expect("grace"));
            crate::agent_steps::AgentSteps::global(cx).update(cx, |s, cx| s.left(name, &shown, until, cx));
        }
        self.resumed.remove(&id);
        // The answers kept for its uncollected requests go with it.
        if let Some(token) = self.session_token(id) {
            record::forget_session(&token, cx);
        }
        self.sessions.detach(id, chrono::Utc::now());
        sessions::save(&self.sessions);
        self.recount();
        // 17b (decision 11): its code run stops at once.
        cx.defer(move |cx| code::client_left(id, cx));
        cx.notify();
    }

    /// Run 9: the agent closed its MCP connection (its bridge said
    /// goodbye): its session ends now, not after the grace. Its name is
    /// free again and its connections are no longer held; its terminals
    /// stay the user's. The tokens that ended.
    pub(super) fn end(&mut self, id: ClientId, cx: &mut Context<Self>) -> Vec<String> {
        let token = self.session_token(id);
        // QA Run 11b: a terminal with its own transaction open stays held
        // (the panel and pill say so); every other terminal is the user's.
        let mut txn: Vec<uuid::Uuid> = Vec::new();
        let mut freed: Vec<Entity<TerminalTab>> = Vec::new();
        if let Some(live) = token.as_deref().and_then(|t| self.live.get(t)) {
            for tab in live.terminals.iter().filter_map(WeakEntity::upgrade) {
                let t = tab.read(cx);
                if t.agent_own_txn().is_some() {
                    if !txn.contains(&t.connection()) {
                        txn.push(t.connection());
                    }
                } else {
                    freed.push(tab.clone());
                }
            }
        }
        self.ending = Some(id);
        self.remove(id, cx);
        self.ending = None;
        if let Some(s) = token.as_deref().and_then(|t| self.sessions.get_mut(t)) {
            s.end_clean(chrono::Utc::now(), txn.clone());
        }
        if !txn.is_empty() {
            let freed: Vec<Entity<TerminalTab>> = freed.into_iter().filter(|t| !txn.contains(&t.read(cx).connection())).collect();
            for tab in freed {
                tab.update(cx, |t, cx| t.set_agent_holds(false, cx));
            }
            sessions::save(&self.sessions);
        }
        self.expire(cx)
    }

    /// Sessions past the grace go: their terminals stay the user's, and
    /// no longer offer Release (14i).
    /// The tokens that expired.
    pub(super) fn expire(&mut self, cx: &mut Context<Self>) -> Vec<String> {
        let gone = self.sessions.expire(chrono::Utc::now());
        if gone.is_empty() {
            return Vec::new();
        }
        for s in &gone {
            if let Some(name) = &s.identity.name {
                for (c, _) in &s.holds {
                    self.left_names.insert((s.name.clone(), Some(*c)), name.clone());
                }
                self.left_names.insert((s.name.clone(), None), name.clone());
            }
            self.requests.drop_session(&s.token);
            record::forget_session(&s.token, cx);
            super::tools::forget_session_rows(&s.token, cx);
            if let Some(live) = self.live.remove(&s.token) {
                for tab in live.terminals.iter().filter_map(WeakEntity::upgrade) {
                    tab.update(cx, |t, cx| t.set_agent_holds(false, cx));
                }
            }
            log::info!("agents: session of {} expired", s.name);
        }
        sessions::save(&self.sessions);
        cx.notify();
        gone.into_iter().map(|s| s.token).collect()
    }

    /// Disconnect, from the status bar or Preferences: every client of
    /// that name.
    pub fn disconnect(&mut self, name: &str, cx: &mut Context<Self>) {
        let ids: Vec<ClientId> = self.clients.iter().filter(|c| c.name == name).map(|c| c.id).collect();
        for id in ids {
            self.remove(id, cx);
        }
    }

    pub(super) fn disconnect_all(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<ClientId> = self.clients.iter().map(|c| c.id).collect();
        for id in ids {
            self.remove(id, cx);
        }
    }
}
