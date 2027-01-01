//! The hub's per-session tabs: the terminals and files a session has open,
//! their short handles, and the files' paths (`impl Hub`, UI thread).
//!
//! Not here: clients and session lifecycle (hub_clients.rs), holds per
//! connection (hub_holds.rs).

use gpui_kit::{App, Context, Entity, EntityId, WeakEntity};
use jnana_terminal::TerminalTab;

use super::{ClientId, Hub, Live, allow, details, handles, sessions};

/// Whether some agent's session has query tab `id` open as one of its files.
pub(crate) fn file_held(id: EntityId, cx: &App) -> bool {
    Hub::try_global(cx).is_some_and(|hub| hub.read(cx).live.values().any(|l| l.files.iter().any(|f| f.entity_id() == id)))
}

impl Hub {
    pub(super) fn live_of(&self, id: ClientId) -> Option<&Live> {
        self.live.get(&self.session_token(id)?)
    }

    /// The client's session's terminals still open, oldest first.
    pub fn terminals(&self, id: ClientId) -> Vec<Entity<TerminalTab>> {
        self.live_of(id).map(|l| l.terminals.iter().filter_map(WeakEntity::upgrade).collect()).unwrap_or_default()
    }

    /// Session `token`'s terminals still open (17i: its identity follows it).
    pub(crate) fn session_terminals(&self, token: &str) -> Vec<Entity<TerminalTab>> {
        self.live.get(token).map(|l| l.terminals.iter().filter_map(WeakEntity::upgrade).collect()).unwrap_or_default()
    }

    /// The client's session's files still open, oldest first.
    pub fn files(&self, id: ClientId) -> Vec<Entity<jnana_query::QueryTab>> {
        self.live_of(id).map(|l| l.files.iter().filter_map(WeakEntity::upgrade).collect()).unwrap_or_default()
    }

    /// 14g: tab `id`'s handle for client `client`, numbered now when it has
    /// none (a user's tab the agent is shown gets one too).
    pub(crate) fn handle(&mut self, client: ClientId, kind: handles::Kind, id: u64) -> Option<String> {
        let token = self.session_token(client)?;
        Some(self.live.entry(token).or_default().book.assign(kind, id))
    }

    /// A file tab opened again takes over the closed one's handle for
    /// client `client` (it names the same file). Its handle now.
    pub(crate) fn rebind_file(&mut self, client: ClientId, old: u64, new: u64) -> Option<String> {
        let token = self.session_token(client)?;
        let book = &mut self.live.entry(token).or_default().book;
        book.rebind(handles::Kind::File, old, new);
        Some(book.assign(handles::Kind::File, new))
    }

    /// The handle tab `id` has for client `client`, if any.
    pub(crate) fn handle_of(&self, client: ClientId, kind: handles::Kind, id: u64) -> Option<String> {
        self.live_of(client)?.book.get(kind, id)
    }

    /// The handle tab `id` has in session `token`, if any.
    pub(crate) fn handle_in(&self, token: &str, kind: handles::Kind, id: u64) -> Option<String> {
        self.live.get(token)?.book.get(kind, id)
    }

    /// The handle tab `id` of session `token` would have for client
    /// `client` once it resumes `token` (list_tabs' resumable): the
    /// handles the client has now stay, the resumed session's tabs number
    /// on after them, so no handle names two tabs (live retest 3).
    pub(crate) fn handle_after_resume(&self, client: ClientId, token: &str, kind: handles::Kind, id: u64) -> Option<String> {
        let old = &self.live.get(token)?.book;
        let mut book = self.live_of(client).map(|l| l.book.clone()).unwrap_or_default();
        book.absorb(old);
        book.get(kind, id)
    }

    /// The tab id handle `key` names for client `client`.
    pub(crate) fn resolve_handle(&self, client: ClientId, kind: handles::Kind, key: &str) -> Option<u64> {
        self.live_of(client)?.book.resolve(kind, key)
    }

    /// Whether terminal `tab` is one of session `token`'s open ones.
    pub(crate) fn session_has_terminal(&self, token: &str, tab: &Entity<TerminalTab>) -> bool {
        self.live.get(token).is_some_and(|l| l.terminals.iter().any(|t| t.entity_id() == tab.entity_id()))
    }

    pub(crate) fn add_file(&mut self, id: ClientId, tab: &Entity<jnana_query::QueryTab>, cx: &App) {
        let Some(token) = self.session_token(id) else { return };
        let live = self.live.entry(token.clone()).or_default();
        if !live.files.iter().any(|f| f.entity_id() == tab.entity_id()) {
            live.files.push(tab.downgrade());
        }
        live.book.assign(handles::Kind::File, tab.entity_id().as_u64());
        if let Some(path) = tab.read(cx).file_path().map(std::path::Path::to_path_buf)
            && let Some(rec) = self.sessions.get_mut(&token)
            && !rec.files.contains(&path)
        {
            rec.files.push(path);
        }
        sessions::save(&self.sessions);
    }

    /// The agent's terminal: its session's, and it remembers the session
    /// (14j: `set_last_agent` records the token).
    pub(crate) fn add_terminal(&mut self, id: ClientId, tab: &Entity<TerminalTab>, cx: &mut Context<Self>) {
        let Some(token) = self.session_token(id) else { return };
        let name = self.client_name(id).unwrap_or_default();
        let live = self.live.entry(token.clone()).or_default();
        if !live.terminals.iter().any(|t| t.entity_id() == tab.entity_id()) {
            live.terminals.push(tab.downgrade());
        }
        live.book.assign(handles::Kind::Terminal, tab.entity_id().as_u64());
        let terminal = tab.read(cx).id();
        if let Some(rec) = self.sessions.get_mut(&token)
            && !rec.terminals.contains(&terminal)
        {
            rec.terminals.push(terminal);
        }
        let connection = tab.read(cx).connection();
        let holds = self.holds(&token, connection);
        // Run 6: its registered name goes with it, so a restored or resumed
        // terminal says "Qa21Bot", not the program.
        let display = self.sessions.get(&token).and_then(|s| s.identity.name.clone());
        tab.update(cx, |t, cx| {
            t.set_agent_connected(true, cx);
            t.set_last_agent(Some(jnana_terminal::LastAgent { name, session: Some(token.clone()), display }), cx);
            t.set_agent_holds(holds, cx);
        });
        // 17i: the terminal draws the session's name (after this update).
        cx.defer(move |cx| details::push_identity(&token, cx));
        allow::sync_tab(tab, cx);
        sessions::save(&self.sessions);
        cx.notify();
    }

    /// Re-tags a reopened terminal as session `token`'s (14j).
    pub(crate) fn adopt_terminal(&mut self, token: &str, tab: &Entity<TerminalTab>, terminal: uuid::Uuid) {
        let live = self.live.entry(token.to_string()).or_default();
        if !live.terminals.iter().any(|t| t.entity_id() == tab.entity_id()) {
            live.terminals.push(tab.downgrade());
        }
        live.book.assign(handles::Kind::Terminal, tab.entity_id().as_u64());
        if let Some(rec) = self.sessions.get_mut(token)
            && !rec.terminals.contains(&terminal)
        {
            rec.terminals.push(terminal);
            sessions::save(&self.sessions);
        }
    }

    /// `release_file`: client `id` gives back `tab` (the user's again): it
    /// leaves the session's files, and its agent strip goes. Whether it was
    /// the client's.
    pub(crate) fn release_file(&mut self, id: ClientId, tab: &Entity<jnana_query::QueryTab>, cx: &mut Context<Self>) -> bool {
        let Some(token) = self.session_token(id) else { return false };
        let Some(live) = self.live.get_mut(&token) else { return false };
        let had = live.files.iter().any(|f| f.entity_id() == tab.entity_id());
        live.files.retain(|f| f.entity_id() != tab.entity_id());
        if let Some(path) = tab.read(cx).file_path().map(std::path::Path::to_path_buf)
            && let Some(rec) = self.sessions.get_mut(&token)
        {
            rec.files.retain(|p| *p != path);
        }
        sessions::save(&self.sessions);
        tab.update(cx, |f, cx| f.set_agent_strip(None, cx));
        cx.notify();
        had
    }

    /// Phase 23: the agent other than `id` working in a tab on `path` (or a
    /// file under it) now, by its name as the user knows it. `move_file`
    /// and `rename_file` refuse such a file, as they refuse the user's
    /// typing.
    pub(crate) fn file_held_by_other(&self, id: ClientId, path: &std::path::Path, cx: &App) -> Option<String> {
        let mine = self.session_token(id);
        self.live.iter().filter(|(token, _)| Some(*token) != mine.as_ref()).find_map(|(token, live)| {
            let holds = live.files.iter().filter_map(WeakEntity::upgrade).any(|f| f.read(cx).file_path().is_some_and(|p| p.starts_with(path)));
            holds.then(|| self.sessions.get(token).map(|s| s.label().to_string()).unwrap_or_else(|| "another agent".into()))
        })
    }

    /// Phase 23: a file moved or renamed: the sessions that keep it (to
    /// resume) keep its new path.
    pub(crate) fn file_moved(&mut self, from: &std::path::Path, to: &std::path::Path) {
        let mut changed = false;
        for rec in self.sessions.all_mut() {
            for p in rec.files.iter_mut() {
                if let Ok(rest) = p.strip_prefix(from) {
                    *p = if rest.as_os_str().is_empty() { to.to_path_buf() } else { to.join(rest) };
                    changed = true;
                }
            }
        }
        if changed {
            sessions::save(&self.sessions);
        }
    }

    pub(crate) fn adopt_file(&mut self, token: &str, tab: &Entity<jnana_query::QueryTab>) {
        let live = self.live.entry(token.to_string()).or_default();
        if !live.files.iter().any(|f| f.entity_id() == tab.entity_id()) {
            live.files.push(tab.downgrade());
        }
        live.book.assign(handles::Kind::File, tab.entity_id().as_u64());
    }

    /// Release on a terminal's strip: it is the user's now, no longer the
    /// session's (it can be taken back only while the connection is free).
    pub(crate) fn forget_terminal(&mut self, tab: &Entity<TerminalTab>, cx: &App) {
        let terminal = tab.read(cx).id();
        for live in self.live.values_mut() {
            live.terminals.retain(|w| w.entity_id() != tab.entity_id());
        }
        for s in self.sessions.all_mut() {
            s.terminals.retain(|t| *t != terminal);
        }
        sessions::save(&self.sessions);
    }

    /// The session terminal `tab` is (or was last) the agent's in.
    pub(crate) fn session_of_terminal(&self, tab: &Entity<TerminalTab>, cx: &App) -> Option<String> {
        self.live_session_of(tab).or_else(|| tab.read(cx).last_agent().and_then(|a| a.session))
    }

    /// The session whose open terminals include `tab`.
    pub(crate) fn live_session_of(&self, tab: &Entity<TerminalTab>) -> Option<String> {
        self.live.iter().find(|(_, l)| l.terminals.iter().any(|w| w.entity_id() == tab.entity_id())).map(|(token, _)| token.clone())
    }

    /// The session whose files include the tab with entity `id`.
    pub(crate) fn live_session_of_file(&self, id: gpui_kit::EntityId) -> Option<String> {
        self.live.iter().find(|(_, l)| l.files.iter().any(|w| w.entity_id() == id)).map(|(token, _)| token.clone())
    }

    /// Every live session's terminals open on `connection`.
    pub(crate) fn all_terminals_on(&self, connection: uuid::Uuid, cx: &App) -> Vec<Entity<TerminalTab>> {
        self.live.values().flat_map(|l| l.terminals.iter().filter_map(WeakEntity::upgrade)).filter(|t| t.read(cx).connection() == connection).collect()
    }

    /// Session `token`'s terminals open on `connection`.
    pub(crate) fn session_terminals_on(&self, id: ClientId, connection: uuid::Uuid, cx: &App) -> Vec<Entity<TerminalTab>> {
        self.terminals(id).into_iter().filter(|t| t.read(cx).connection() == connection).collect()
    }

    /// Terminal `id` was opened by agent `name` (open_terminal).
    pub(crate) fn note_opened(&mut self, id: u64, name: &str) {
        self.opened_by_agent.insert(id, name.to_string());
    }

    /// The agent that opened terminal `id`, if one did.
    pub(crate) fn opened_by(&self, id: u64) -> Option<&str> {
        self.opened_by_agent.get(&id).map(String::as_str)
    }
}
