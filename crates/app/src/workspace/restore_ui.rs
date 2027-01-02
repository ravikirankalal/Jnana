//! Restore on launch in the window: the connections and tabs that were
//! open come back without connecting, and a Production connection in front
//! waits for a click on the Restore card ("nfs-prod isn’t connected", the
//! restored connections and their states, "Connect all except Production"
//! and "Connect nfs-prod").

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, rems,
};
use jnana_connections::ConnectionRegistry;
use jnana_query::{QueryTab, TableTarget};
use jnana_terminal::RolledBackWhen;
use jnana_ui::status::{ConnState, StatusMark};
use jnana_ui::{AppIcon, AppPrefs};
use uuid::Uuid;

use super::Workspace;
use super::bar_order::BarTab;
use crate::restore::{self, Ended, Remembered, SavedConnection, SavedSession, SavedTab};
use crate::scripts;

/// How the Restore card names a restored connection's state.
pub(crate) fn restore_state_label(state: &ConnState, production: bool) -> &'static str {
    match state {
        ConnState::Idle if production => "Waits for you",
        ConnState::Idle => "Connects on first use",
        other => other.words(),
    }
}

pub(super) fn is_production(id: Uuid, cx: &App) -> bool {
    ConnectionRegistry::global(cx).read(cx).profile(id).and_then(|p| p.environment) == Some(jnana_db::Environment::Production)
}

/// Preferences › General › Reopen a connection's tabs (14l, on by default).
pub(crate) fn reopens_tabs(cx: &App) -> bool {
    AppPrefs::global(cx).prefs().reopen_tabs
}

/// A restored tab: a query tab, or another kind by its entity id.
#[derive(Clone)]
enum Made {
    Query(Entity<QueryTab>),
    Other(u64),
}

/// What is kept of a connection with "Reopen a connection's tabs" off: what
/// was typed and is nowhere else, untitled text and a terminal holding a
/// prompt that wasn't run.
fn typed_only(saved: &SavedConnection, cx: &App) -> SavedConnection {
    let mut kept = saved.clone();
    kept.tabs.retain(|t| match t {
        SavedTab::Draft(_) => true,
        // A schema draft is typed and nowhere else.
        SavedTab::EditSchema { draft, .. } => draft.is_some(),
        SavedTab::Terminal { id, .. } => jnana_terminal::store::has_input(*id, cx),
        _ => false,
    });
    kept
}

/// Lets go of a remembered connection's tabs: its terminals' saved blocks
/// and its drafts.
fn forget_entry(entry: &Remembered, cx: &App) {
    forget_entry_except(entry, &SavedConnection { id: entry.saved.id, tabs: Vec::new() }, cx);
}

/// Lets go of what a remembered connection pointed to that `kept` (what
/// came back instead) doesn't: terminals' saved blocks and drafts. Drafts
/// are removed only inside that connection's drafts folder.
fn forget_entry_except(entry: &Remembered, kept: &SavedConnection, cx: &App) {
    let own = restore::drafts::dir(entry.saved.id, cx);
    let keeps_terminal = |id: &Uuid| kept.tabs.iter().any(|t| matches!(t, SavedTab::Terminal { id: k, .. } if k == id));
    let keeps_draft = |path: &std::path::Path| kept.tabs.iter().any(|t| matches!(t, SavedTab::Draft(p) if p == path));
    for tab in &entry.saved.tabs {
        match tab {
            SavedTab::Terminal { id, .. } if !keeps_terminal(id) => jnana_terminal::store::forget(*id, cx),
            SavedTab::Draft(path) if !keeps_draft(path) && path.parent() == Some(own.as_path()) => restore::drafts::remove(path, cx),
            _ => {}
        }
    }
}

impl Workspace {
    /// At launch: brings back the connections that were open (without
    /// connecting them), or, when nothing was ever saved, opens the first
    /// saved connection as before. Either way a Production connection is
    /// never connected without a click.
    pub(super) fn restore_on_launch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // What was open when Jnana quit, and what was closed before, is
        // remembered: each connection's tabs come back when it is opened
        // (14l).
        let mut last_session = None;
        if let Some(file) = restore::load_file(cx) {
            last_session = Some(file.session.clone());
            self.panel_states = file.panels.iter().copied().collect();
            self.remembered = file.remembered_at_launch();
            // Drafts nothing remembers (a quit cut short, a crash) go: the
            // list first, then exactly those paths (connections' drafts
            // folders only).
            let keep: Vec<std::path::PathBuf> = self
                .remembered
                .iter()
                .flat_map(|r| r.saved.tabs.iter())
                .filter_map(|t| if let SavedTab::Draft(p) = t { Some(p.clone()) } else { None })
                .collect();
            restore::drafts::sweep(&keep, cx);
        }
        let connections = ConnectionRegistry::global(cx);
        // `Connections` opens its first profile as it loads; the window
        // decides instead. Dropping that attempt before it ran costs nothing.
        let started = connections.read(cx).active();
        let dev = std::env::var_os("JNANA_DEV_CONNECT").is_some();
        if dev {
            if let Some(id) = started {
                self.open_connection(id, window, cx);
            }
            return;
        }
        if let Some(id) = started {
            connections.update(cx, |c, cx| c.disconnect(id, cx));
        }
        // Phase 21 (contract: restore after restart): the connections open
        // at quit come back with their tabs and front tab, and the current
        // one reconnects. This replaces 11f's start view for the current
        // connection only: a Production one, or one whose password Jnana
        // doesn't keep, waits for the header's Connect; the others wait,
        // held, until they are switched to.
        if let Some(session) = last_session {
            self.restore_at_launch(session, window, cx);
        }
    }

    /// At launch: `session`'s connections and their tabs, held, in their
    /// order; the one that was current in front, connecting unless it must
    /// wait for a click.
    fn restore_at_launch(&mut self, session: SavedSession, window: &mut Window, cx: &mut Context<Self>) {
        let known: Vec<Uuid> = ConnectionRegistry::global(cx).read(cx).profiles().iter().map(|p| p.id).collect();
        // Reopening off: only untitled text comes back (it was never
        // saved anywhere else, and quitting doesn't ask about it).
        let all = reopens_tabs(cx);
        for saved in session.connections.iter().filter(|c| known.contains(&c.id)) {
            let ix = self.remembered.iter().position(|r| r.saved.id == saved.id);
            let has_typed = ix.is_some_and(|ix| !typed_only(&self.remembered[ix].saved, cx).tabs.is_empty());
            if (!all && !has_typed) || !self.conns.open(saved.id) {
                continue;
            }
            // What was remembered of it (its tabs, its front tab) comes back.
            let Some(ix) = ix else {
                self.panels_start_fresh(saved.id, cx);
                self.restore_connection(&SavedConnection { id: saved.id, tabs: Vec::new() }, None, Ended::Quit, window, cx);
                continue;
            };
            let mut entry = self.remembered.remove(ix);
            // A blank tab isn't saved: the panels kept for it still are.
            if !all || (entry.saved.tabs.is_empty() && !self.panel_states.contains_key(&saved.id)) {
                self.panels_start_fresh(saved.id, cx);
            } else {
                self.panels_come_back(saved.id, cx);
            }
            if !all {
                let kept = typed_only(&entry.saved, cx);
                forget_entry_except(&entry, &kept, cx);
                (entry.saved, entry.front) = (kept, None);
            }
            self.restore_connection(&entry.saved, entry.front, entry.ended, window, cx);
        }
        let Some(front) = session.front.filter(|f| self.conns.position(*f).is_some()).or_else(|| self.conns.active_id()) else { return };
        self.conns.activate(front);
        let waits = is_production(front, cx) || jnana_connections::password_prompt::needs_password(front, cx);
        ConnectionRegistry::global(cx).update(cx, |c, cx| {
            c.set_active(front, cx);
            if waits {
                c.disconnect(front, cx);
            }
        });
        if !waits {
            self.release_held(front, cx);
        }
        self.sync_open_tables(cx);
        // A terminal in front opens its connection when focused, and only a
        // Production one is held by the terminal itself: one waiting for
        // its password stays unfocused until the header's Connect asked.
        if waits && !is_production(front, cx) && self.front_terminal().is_some() {
            self.focus_handle.focus(window, cx);
        } else {
            self.focus_front(window, cx);
        }
        self.persist_session(cx);
        cx.notify();
    }

    /// Opens `session`'s connections and tabs, held: nothing connects. The
    /// connection in front connects at once unless it is Production.
    pub fn restore_session(&mut self, session: SavedSession, window: &mut Window, cx: &mut Context<Self>) {
        let known: Vec<Uuid> = ConnectionRegistry::global(cx).read(cx).profiles().iter().map(|p| p.id).collect();
        for saved in session.connections.iter().filter(|c| known.contains(&c.id)) {
            if !self.conns.open(saved.id) {
                continue;
            }
            // What this restores replaces what was remembered of it; the
            // remembered drafts and blocks it doesn't bring back go.
            let (dropped, kept): (Vec<Remembered>, Vec<Remembered>) =
                std::mem::take(&mut self.remembered).into_iter().partition(|r| r.saved.id == saved.id);
            self.remembered = kept;
            for entry in &dropped {
                forget_entry_except(entry, saved, cx);
            }
            self.restore_connection(saved, None, Ended::Quit, window, cx);
        }
        let front = session.front.filter(|f| self.conns.position(*f).is_some()).or_else(|| self.conns.active_id());
        let Some(front) = front else { return };
        self.conns.activate(front);
        // Point the window at it without opening a session (set_active
        // connects; the attempt is dropped at once when this must wait).
        let production = is_production(front, cx);
        ConnectionRegistry::global(cx).update(cx, |c, cx| {
            c.set_active(front, cx);
            if production {
                c.disconnect(front, cx);
            }
        });
        if !production {
            self.release_held(front, cx);
        }
        self.sync_open_tables(cx);
        self.focus_front(window, cx);
        cx.notify();
    }

    /// Brings back one connection's saved tabs, held (nothing runs until
    /// the connection is used; a Production one waits for Connect). Its tab
    /// must be open. The one path for launch restore and for reopening a
    /// connection (14l). `front`: the tab to put in front, an index into
    /// `saved.tabs`. `ended`: how a transaction left open was rolled back.
    /// An untitled tab's draft stays on disk as that tab's until a durable
    /// replacement is written (the next quit's draft, or closing its
    /// connection), so a crash before then still brings the text back.
    pub(super) fn restore_connection(
        &mut self,
        saved: &SavedConnection,
        front: Option<usize>,
        ended: Ended,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = saved.id;
        let was_restoring = std::mem::replace(&mut self.restoring, true);
        self.held.insert(id);
        if !self.restored.contains(&id) {
            self.restored.push(id);
        }
        let when = match ended {
            Ended::Closed => RolledBackWhen::ConnectionClosed,
            Ended::Quit => RolledBackWhen::JnanaQuit,
        };
        let mut any = false;
        let mut front_tab: Option<Made> = None;
        let mut first: Option<Made> = None;
        // Read before any tab is added, which keeps the places afresh.
        let places = crate::places::load(cx);
        for (ix, tab) in saved.tabs.iter().enumerate() {
            let made = match tab {
                // A session from an earlier version may name a scratch file:
                // it comes back as the script it became, in its place; while
                // the move runs, a tab waits there for it.
                SavedTab::File(path) if self.scratch_moving > 0 && crate::scratch_move::is_old(path) => {
                    let query = self.waiting_tab(id, path.clone(), window, cx);
                    Some(Made::Query(self.restore_query(id, query, window, cx)))
                }
                SavedTab::File(path) => {
                    let path = crate::scratch_move::now(path);
                    path.is_file().then(|| {
                        let query = scripts::open_file_tab(&path, id, window, cx);
                        Made::Query(self.restore_query(id, query, window, cx))
                    })
                }
                // An untitled tab's text comes back in an untitled tab; a
                // file tab's, held at quit over a file changed on disk, in
                // its file's tab, asking Reload or Keep mine again.
                SavedTab::Draft(path) => match std::fs::read_to_string(path) {
                    Ok(text) if restore::drafts::file(path).is_some_and(|f| f.is_file()) => {
                        restore::drafts::file(path).map(|file| {
                            let query = scripts::open_file_tab(&file, id, window, cx);
                            self.leave_drafts.insert(query.entity_id(), path.clone());
                            let query = self.restore_query(id, query, window, cx);
                            query.update(cx, |q, cx| q.restore_unwritten(text, true, window, cx));
                            Made::Query(query)
                        })
                    }
                    Ok(text) => {
                        let query = cx.new(|cx| QueryTab::new(Some(id), text, false, window, cx));
                        self.leave_drafts.insert(query.entity_id(), path.clone());
                        if let Some(number) = restore::drafts::number(path) {
                            self.give_number_back(&query, number, cx);
                        }
                        if let Some(name) = restore::drafts::name(path) {
                            query.update(cx, |q, cx| q.set_custom_title(Some(name.into()), cx));
                        }
                        Some(Made::Query(self.restore_query(id, query, window, cx)))
                    }
                    Err(_) => None,
                },
                // Its blocks come back; its connection opens when it is
                // focused, a Production one after Connect (decision 8).
                SavedTab::Terminal { id: terminal, last_agent, open_writes } => {
                    let terminal = *terminal;
                    let tab = cx.new(|cx| jnana_terminal::TerminalTab::new(terminal, id, true, window, cx));
                    let (last_agent, open_writes) = (last_agent.clone(), *open_writes);
                    // Its title ("RaviBot · Terminal") comes from
                    // number_terminals, by the session that owns it.
                    tab.update(cx, |t, cx| {
                        // 14j: who last worked in it, so that agent can take it back.
                        t.set_last_agent(last_agent, cx);
                        if let Some(writes) = open_writes {
                            t.note_rolled_back(when, writes, cx);
                        }
                    });
                    // 14i: Release shows only while that agent holds the connection.
                    crate::agents::sync_holds(&tab, cx);
                    self.add_terminal(id, tab.clone(), false, window, cx);
                    Some(Made::Other(tab.entity_id().as_u64()))
                }
                // It reads only once it is shown; one for each table.
                SavedTab::Schema { schema, name } => {
                    let tab = match self.find_schema_tab(id, schema, name, cx) {
                        Some(tab) => tab,
                        None => self.add_schema_tab(id, schema.clone().into(), name.clone().into(), false, window, cx),
                    };
                    Some(Made::Other(tab.entity_id().as_u64()))
                }
                // The draft is compared with the table when the tab is shown.
                SavedTab::EditSchema { schema, name, draft } => {
                    let tab = match self.find_edit_tab(id, schema, name, cx) {
                        Some(tab) => tab,
                        None => {
                            let tab = self.make_edit_tab(id, schema.clone().into(), Some(name.clone().into()), window, cx);
                            if let Some(draft) = draft {
                                tab.update(cx, |t, cx| t.set_kept_draft(draft, cx));
                            }
                            self.add_edit_tab(id, tab.clone(), false, window, cx);
                            tab
                        }
                    };
                    Some(Made::Other(tab.entity_id().as_u64()))
                }
                SavedTab::Table { schema, name, state } => {
                    // QA pass 2: a tab kept with no schema (an open_table
                    // before names resolved) comes back in the connection's
                    // default schema, never as `"".orders`.
                    let schema = match schema.trim() {
                        "" => ConnectionRegistry::global(cx).read(cx).profile(id).map(crate::agents::default_schema).unwrap_or_default(),
                        s => s.to_string(),
                    };
                    let target = TableTarget::new(schema, name.clone());
                    let query = cx.new(|cx| QueryTab::new_table(id, target, window, cx));
                    let query = self.restore_query(id, query, window, cx);
                    // Its filters, sort, limit and view (14l); no second run.
                    if let Some(state) = state.clone() {
                        query.update(cx, |q, cx| q.set_table_state(state, window, cx));
                    }
                    Some(Made::Query(query))
                }
            };
            // The cursor and the scroll where they stood, now the text is in.
            if let (Some(Made::Query(query)), SavedTab::File(path) | SavedTab::Draft(path)) = (&made, tab)
                && let Some(place) = places.get(path)
            {
                place.put_back(query, cx);
            }
            any |= made.is_some();
            if first.is_none() {
                first = made.clone();
            }
            if front == Some(ix) {
                front_tab = made;
            }
        }
        // Nothing to come back (a blank tab isn't kept; a file may be gone):
        // somewhere to type.
        if !any && self.bar_tabs(id).is_empty() {
            let query = cx.new(|cx| QueryTab::new(Some(id), String::new(), false, window, cx));
            self.restore_query(id, query, window, cx);
        }
        // The front one didn't come back (a blank tab isn't kept) and no
        // query tab is there to show: the first that did, never "No open
        // query tabs" beside open tabs.
        if front_tab.is_none() && self.conns.get(id).is_some_and(|c| c.all().next().is_none()) {
            front_tab = first;
        }
        match front_tab {
            Some(Made::Query(q)) => {
                self.conns.show_query(&q);
            }
            Some(Made::Other(other)) => {
                self.conns.show_other(id, other);
            }
            None => {}
        }
        self.restoring = was_restoring;
    }

    /// Puts a restored query tab in `id`'s strip, held; a table tab reads
    /// the server when it is first shown, not all at once.
    /// An untitled tab that comes back is called by the number it had
    /// ("Query 6"), or by the next one no open tab is called by.
    pub(super) fn give_number_back(&self, tab: &Entity<QueryTab>, number: usize, cx: &mut Context<Self>) {
        let others: Vec<String> = self
            .all_query_tabs()
            .iter()
            .filter(|q| q.entity_id() != tab.entity_id())
            .map(|q| q.read(cx).title().to_string())
            .collect();
        let mut number = number;
        while others.iter().any(|title| *title == format!("Query {number}")) {
            number += 1;
        }
        tab.update(cx, |q, cx| q.restore_number(number, cx));
    }

    fn restore_query(&mut self, id: Uuid, query: Entity<QueryTab>, window: &mut Window, cx: &mut Context<Self>) -> Entity<QueryTab> {
        query.update(cx, |q, cx| {
            q.set_held(true, cx);
            q.run_when_shown();
        });
        self.add_tab(id, query.clone(), window, cx);
        query
    }

    /// Opens `id`'s connection tab, bringing it to the front. When it
    /// wasn't open, the tabs it had when it closed come back (14l), held as
    /// at launch; a connection that isn't Production is released at once.
    /// Every way of opening a connection comes here: the sidebar, ⌘K, ⌘N
    /// recent, an agent's open_terminal, a file, a table.
    /// Whether a tab was added.
    pub(super) fn open_conn_tab(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.conns.open(id) {
            return false;
        }
        // Reopen brings back everything, whatever the preference says.
        let reopening = self.reopening && self.closed_note == Some(id);
        if self.closed_note == Some(id) {
            self.closed_note = None;
            self.reopening = false;
        } else {
            self.dismiss_closed_note(cx);
        }
        let Some(ix) = self.remembered.iter().position(|r| r.saved.id == id) else {
            self.panels_start_fresh(id, cx);
            return true;
        };
        let mut entry = self.remembered.remove(ix);
        if !reopening && !reopens_tabs(cx) {
            // Off: what it had is let go, except what was typed and is
            // nowhere else.
            let kept = typed_only(&entry.saved, cx);
            forget_entry_except(&entry, &kept, cx);
            if kept.tabs.is_empty() {
                self.panels_start_fresh(id, cx);
                return true;
            }
            (entry.saved, entry.front) = (kept, None);
        }
        if entry.saved.tabs.is_empty() && !self.panel_states.contains_key(&id) {
            self.panels_start_fresh(id, cx);
        } else {
            self.panels_come_back(id, cx);
        }
        self.restore_connection(&entry.saved, entry.front, entry.ended, window, cx);
        if !is_production(id, cx) {
            self.release_held(id, cx);
        }
        self.persist_session(cx);
        true
    }

    /// Before connection `id` closes: everything typed in it is put on disk.
    /// Pending edits are written to their files, untitled text to new drafts
    /// (the older draft goes only once the session file names the new one),
    /// so is the text of a file changed on disk, and each terminal with its
    /// unrun prompt. A file whose save fails is left to the question, which
    /// names it. `Err` says what could not be kept: the connection must then
    /// stay open.
    pub(super) fn keep_typed(&mut self, id: Uuid, cx: &mut Context<Self>) -> Result<(), String> {
        let tabs: Vec<Entity<QueryTab>> = self.conns.get(id).map(|c| c.strip()).unwrap_or_default();
        // Drafts no tab has any more: they go once the session file has let
        // go of them.
        let mut replaced = Vec::new();
        for q in tabs {
            q.update(cx, |t, cx| t.check_disk_now(cx));
            let tab = q.read(cx);
            if tab.table_target().is_some() {
                continue;
            }
            let file = scripts::tab_file(&q, cx);
            // A file changed on disk is never written over: as at quit, the
            // draft keeps the text, with the file's path.
            let held = file.clone().filter(|_| tab.holds_text(cx));
            if file.is_some() && held.is_none() {
                if tab.is_unsaved(cx) && !tab.edits_unsavable(cx) {
                    let title = tab.title();
                    scripts::save_now(&q, cx).map_err(|e| format!("{title} couldn\u{2019}t be saved ({e})."))?;
                }
                // Its file has the text now.
                replaced.extend(self.leave_drafts.remove(&q.entity_id()));
                continue;
            }
            let (title, text) = (tab.title(), tab.sql(cx));
            let new = if held.is_none() && text.trim().is_empty() {
                None
            } else {
                let name = tab.custom_title().map(|n| n.to_string());
                let number = tab.number();
                let unsaved = |e: std::io::Error| format!("The text of {title} couldn\u{2019}t be saved ({}).", jnana_ui::io_words(&e));
                let path = restore::drafts::write(id, &text, name.as_deref(), cx).map_err(unsaved)?;
                restore::drafts::set_number(&path, number).map_err(unsaved)?;
                if let Some(file) = &held {
                    restore::drafts::set_file(&path, file).map_err(unsaved)?;
                }
                Some(path)
            };
            replaced.extend(match new {
                Some(path) => self.leave_drafts.insert(q.entity_id(), path),
                None => self.leave_drafts.remove(&q.entity_id()),
            });
        }
        if !replaced.is_empty() && !self.restoring && !self.leaving && self.persist_session(cx) {
            for path in &replaced {
                restore::drafts::remove(path, cx);
            }
        }
        for terminal in self.terminals_of(id) {
            let title = self.bar_title_of(&terminal, cx);
            terminal.update(cx, |t, cx| t.keep_saved(cx)).map_err(|e| format!("{title} couldn\u{2019}t be saved ({}).", jnana_ui::io_words(&e)))?;
        }
        Ok(())
    }

    /// Keeps where the cursor and scroll stand in every open tab whose text
    /// comes back, and what is kept of the remembered ones.
    fn keep_places(&self, cx: &App) {
        let mut before = crate::places::load(cx);
        let mut places = std::collections::HashMap::new();
        for q in self.conns.tabs().iter().flat_map(|c| c.all()) {
            if q.read(cx).table_target().is_some() {
                continue;
            }
            let key = self.held_draft(q, cx).or_else(|| scripts::tab_file(q, cx)).or_else(|| self.leave_drafts.get(&q.entity_id()).cloned());
            let Some(key) = key else { continue };
            let place = crate::places::Place::of(q, before.get(&key), cx);
            places.insert(key, place);
        }
        for tab in self.remembered.iter().flat_map(|r| r.saved.tabs.iter()) {
            if let SavedTab::File(path) | SavedTab::Draft(path) = tab
                && !places.contains_key(path)
                && let Some(place) = before.remove(path)
            {
                places.insert(path.clone(), place);
            }
        }
        crate::places::save(&places, cx);
    }

    /// Remembers `id`'s tabs as they are now, before its tab closes (14l).
    /// [`Self::keep_typed`] has run: untitled text is in its drafts.
    pub(super) fn remember_tabs(&mut self, id: Uuid, cx: &App) {
        // While its tabs are still there to be asked.
        self.keep_places(cx);
        // Its panels as they stand, before anything of it goes.
        let panels = self.panels_to_keep(id, cx);
        // An open connection is remembered too only after a merge brought it
        // a copy's closed tabs: they are kept with its own.
        let brought = self.remembered.iter().position(|r| r.saved.id == id).map(|ix| self.remembered.remove(ix));
        self.forget_remembered(id, cx);
        if let Some(panels) = panels {
            self.panel_states.insert(id, panels);
        }
        if self.panels_of == Some(id) {
            self.panels_of = None;
        }
        if let Some((mut saved, mut front)) = self.saved_connection(id, cx) {
            if let Some(brought) = brought {
                front = restore::join_tabs(&mut saved.tabs, front, brought.saved.tabs, brought.front, false);
            }
            self.remembered.push(Remembered { saved, front, ended: Ended::Closed });
        }
        // The drafts are the remembered tabs' now.
        let tabs: Vec<gpui_kit::EntityId> = self.conns.get(id).map(|c| c.all().map(|q| q.entity_id()).collect()).unwrap_or_default();
        for tab in tabs {
            self.leave_drafts.remove(&tab);
        }
        // What Close connection's question rolled back is now said (or not).
        let terminals: Vec<Uuid> = self.terminals_of(id).iter().map(|t| t.read(cx).id()).collect();
        self.rolled_back_on_close.retain(|t, _| !terminals.contains(t));
        self.close_watch = None;
    }

    /// Before Close connection asks about `id`'s open transactions: each
    /// terminal's uncommitted writes, so that a terminal whose transaction
    /// that question rolls back says so when it comes back (14l).
    pub(super) fn watch_close_rollbacks(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let counts: Vec<(jnana_connections::SessionKey, Uuid, usize)> = self
            .terminals_of(id)
            .iter()
            .filter_map(|t| {
                let t = t.read(cx);
                Some((t.session_key()?, t.id(), t.open_writes(cx)?))
            })
            .collect();
        if counts.is_empty() {
            self.close_watch = None;
            return;
        }
        let transactions = jnana_query::txn::Transactions::ensure(cx);
        self.close_watch = Some(cx.subscribe(&transactions, move |this, _, event: &jnana_query::txn::TxEvent, _| {
            use jnana_query::txn::TxEvent;
            let Some((_, terminal, writes)) = counts.iter().find(|(key, ..)| *key == event.key()) else { return };
            match event {
                TxEvent::RolledBack { .. } | TxEvent::Lost { commit: false, .. } => {
                    this.rolled_back_on_close.insert(*terminal, *writes);
                }
                TxEvent::Committed { .. } => {
                    this.rolled_back_on_close.remove(terminal);
                }
                _ => {}
            }
        }));
    }

    /// Quit (and window close): untitled query tabs with text are written
    /// to drafts, so they come back with their connection next launch
    /// (14l), and so is the text of a file tab whose file changed on disk.
    /// Drafts written by an earlier quit that was cancelled are replaced,
    /// and go only once the session file names the new ones: a crash between
    /// leaves one or the other. Returns how many untitled ones couldn't be
    /// written.
    pub fn keep_drafts_for_leaving(&mut self, cx: &App) -> usize {
        let mut failed = 0;
        let mut replaced = Vec::new();
        let tabs: Vec<(Uuid, Entity<QueryTab>)> =
            self.conns.tabs().iter().flat_map(|c| c.all().map(move |q| (c.id, q.clone()))).collect();
        let mut old = std::mem::take(&mut self.leave_drafts);
        for (connection, q) in tabs {
            let before = old.remove(&q.entity_id());
            let tab = q.read(cx);
            let text = tab.sql(cx);
            // Never written to its file: the draft is where it is kept.
            let held = scripts::tab_file(&q, cx).filter(|_| tab.holds_text(cx));
            if tab.table_target().is_some() || (held.is_none() && (scripts::tab_file(&q, cx).is_some() || text.trim().is_empty())) {
                replaced.extend(before);
                continue;
            }
            let name = tab.custom_title().map(|n| n.to_string());
            let written = restore::drafts::write(connection, &text, name.as_deref(), cx).and_then(|path| match &held {
                Some(file) => restore::drafts::set_file(&path, file).map(|()| path.clone()).inspect_err(|_| restore::drafts::remove(&path, cx)),
                None => Ok(path),
            });
            match written {
                Ok(path) => {
                    self.leave_drafts.insert(q.entity_id(), path);
                    replaced.extend(before);
                }
                Err(e) => {
                    log::warn!("couldn’t keep a tab’s text: {e}");
                    // A file tab's is said by name (`save_for_leaving`).
                    failed += usize::from(held.is_none());
                    if let Some(path) = before {
                        self.leave_drafts.insert(q.entity_id(), path);
                    }
                }
            }
        }
        // Tabs closed since: their drafts too.
        replaced.extend(old.into_values());
        if !replaced.is_empty() && !self.restoring && !self.leaving && self.persist_session(cx) {
            for path in &replaced {
                restore::drafts::remove(path, cx);
            }
        }
        failed
    }

    /// The draft that keeps file tab `q`'s text while its file stands
    /// changed on disk.
    pub(super) fn held_draft(&self, q: &Entity<QueryTab>, cx: &App) -> Option<std::path::PathBuf> {
        let held = q.read(cx).holds_text(cx);
        self.leave_drafts.get(&q.entity_id()).filter(|p| held && p.is_file() && restore::drafts::file(p).is_some()).cloned()
    }

    /// Lets go of the draft that kept `q`'s text, once the file holds what
    /// the tab does: the session file stops naming it, then it goes, so a
    /// crash between can't bring the older text back.
    pub(super) fn drop_held_draft(&mut self, q: &Entity<QueryTab>, cx: &App) {
        let key = q.entity_id();
        let t = q.read(cx);
        if t.file_path().is_none() || t.changed_on_disk() || t.is_unsaved(cx) {
            return;
        }
        let Some(draft) = self.leave_drafts.get(&key).cloned() else { return };
        if self.restoring || self.leaving || !self.persist_session(cx) {
            return;
        }
        self.leave_drafts.remove(&key);
        restore::drafts::remove(&draft, cx);
    }

    /// Whether connection `id` has text typed in it that no file holds, as it
    /// stands now: in an open tab (a query not yet saved or drafted, a file
    /// whose save waits, failed or can't be written, an unrun prompt, a
    /// schema draft), or remembered from a closed one.
    pub(super) fn holds_typed_text(&self, id: Uuid, cx: &App) -> bool {
        let query = |q: &Entity<QueryTab>| {
            let t = q.read(cx);
            match t.file_path() {
                _ if t.table_target().is_some() => false,
                Some(_) => t.changed_on_disk() || t.is_unsaved(cx),
                None => !t.sql(cx).trim().is_empty(),
            }
        };
        self.conns.get(id).is_some_and(|c| c.all().any(query))
            || self.terminals_of(id).iter().any(|t| !t.read(cx).input(cx).trim().is_empty())
            || self.edits_of(id).iter().any(|t| t.read(cx).draft_to_save().is_some())
            || self.remembered.iter().any(|r| r.saved.id == id && !typed_only(&r.saved, cx).tabs.is_empty())
    }

    /// Forgets `id`'s remembered tabs: their saved blocks and drafts go.
    pub(super) fn forget_remembered(&mut self, id: Uuid, cx: &App) {
        let (gone, kept): (Vec<Remembered>, Vec<Remembered>) = std::mem::take(&mut self.remembered).into_iter().partition(|r| r.saved.id == id);
        self.remembered = kept;
        self.panel_states.remove(&id);
        for entry in &gone {
            forget_entry(entry, cx);
        }
    }

    /// Open connection `id`'s tabs in bar order (every kind as the bar
    /// shows them) and the one in front, as
    /// session.txt keeps them. An untitled tab is kept as the draft it has.
    fn saved_connection(&self, id: Uuid, cx: &App) -> Option<(SavedConnection, Option<usize>)> {
        let conn = self.conns.get(id)?;
        let mut tabs = Vec::new();
        let mut front = None;
        let front_query = conn.front_query().cloned();
        // The bar's one order, every kind mixed as it shows.
        for tab in self.bar_tabs(id) {
            let q = match tab {
                BarTab::Query(q) => q,
                BarTab::Terminal(t) => {
                    if conn.other_front == Some(t.entity_id().as_u64()) {
                        front = Some(tabs.len());
                    }
                    let terminal = t.read(cx);
                    // Still open, or rolled back by Close connection's question.
                    let open_writes = terminal.open_writes(cx).or_else(|| self.rolled_back_on_close.get(&terminal.id()).copied());
                    tabs.push(SavedTab::Terminal { id: terminal.id(), last_agent: terminal.last_agent(), open_writes });
                    continue;
                }
                BarTab::Schema(t) => {
                    if conn.other_front == Some(t.entity_id().as_u64()) {
                        front = Some(tabs.len());
                    }
                    let schema = t.read(cx);
                    tabs.push(SavedTab::Schema { schema: schema.schema().to_string(), name: schema.name().to_string() });
                    continue;
                }
                BarTab::Edit(t) => {
                    if conn.other_front == Some(t.entity_id().as_u64()) {
                        front = Some(tabs.len());
                    }
                    let edit = t.read(cx);
                    tabs.push(SavedTab::EditSchema { schema: edit.schema().to_string(), name: edit.name().to_string(), draft: edit.draft_to_save() });
                    continue;
                }
            };
            let q = &q;
            // The home table and its query: the trail isn't kept.
            let saved = if let Some(t) = q.read(cx).home_target() {
                let state = q.read(cx).table_state(cx).filter(|s| !s.is_default());
                Some(SavedTab::Table { schema: t.schema().to_string(), name: t.name().to_string(), state })
            } else if let Some(draft) = self.held_draft(q, cx) {
                Some(SavedTab::Draft(draft))
            } else if let Some(path) = scripts::tab_file(q, cx) {
                Some(SavedTab::File(path))
            } else if let Some(old) = self.waits_for(q, cx) {
                // Still named by its old file: the next launch finds it.
                Some(SavedTab::File(old))
            } else {
                // Written on closing or when Jnana last began to quit (14l),
                // or the draft it came back from.
                self.leave_drafts.get(&q.entity_id()).filter(|p| p.is_file()).cloned().map(SavedTab::Draft)
            };
            if let Some(saved) = saved {
                if front_query.as_ref() == Some(q) {
                    front = Some(tabs.len());
                }
                tabs.push(saved);
            }
        }
        Some((SavedConnection { id, tabs }, front))
    }

    /// Writes which connections and tabs are open, and the remembered ones,
    /// for the next launch.
    pub(super) fn persist_session(&self, cx: &App) -> bool {
        if self.restoring || self.leaving {
            return true;
        }
        let mut connections = Vec::new();
        let mut fronts = Vec::new();
        for c in self.conns.tabs() {
            let Some((saved, front)) = self.saved_connection(c.id, cx) else { continue };
            if let Some(front) = front {
                fronts.push((c.id, front));
            }
            connections.push(saved);
        }
        let panels = connections
            .iter()
            .map(|c| c.id)
            .chain(self.remembered.iter().map(|r| r.saved.id).filter(|id| self.conns.get(*id).is_none()))
            .filter_map(|id| Some((id, self.panels_to_keep(id, cx)?)))
            .collect();
        self.keep_places(cx);
        let file = restore::SessionFile {
            session: SavedSession { connections, front: self.conns.active_id() },
            fronts,
            remembered: self.remembered.clone(),
            panels,
        };
        restore::save_file(&file, cx)
    }

    /// The closed connection whose remembered tabs hold terminal `terminal`
    /// (14j: resuming an agent's session reopens it).
    pub(crate) fn remembered_connection_of_terminal(&self, terminal: Uuid) -> Option<Uuid> {
        self.remembered
            .iter()
            .find(|r| r.saved.tabs.iter().any(|t| matches!(t, SavedTab::Terminal { id, .. } if *id == terminal)))
            .map(|r| r.saved.id)
    }

    /// Whether the remembered tabs of `id` would come back (tests).
    pub fn remembers_tabs_of(&self, id: Uuid) -> bool {
        self.remembered.iter().any(|r| r.saved.id == id)
    }

    /// Remembers `entry` as if the last run saved it (tests: a quit's
    /// session file, which headless tests don't write).
    pub fn remember(&mut self, entry: Remembered) {
        self.remembered.retain(|r| r.saved.id != entry.saved.id);
        self.remembered.push(entry);
    }

    /// What the session file would keep for open connection `id` now
    /// (tests).
    pub fn saved_tabs_of(&self, id: Uuid, cx: &App) -> Option<SavedConnection> {
        self.saved_connection(id, cx).map(|(saved, _)| saved)
    }

    /// Whether Jnana is quitting, so nothing more is written (tests).
    pub fn is_leaving(&self) -> bool {
        self.leaving
    }

    /// Connects every restored connection that is not Production.
    pub fn connect_all_except_production(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<Uuid> = self.restored.iter().copied().filter(|id| !is_production(*id, cx)).collect();
        for id in ids {
            if self.connection_state(id, cx) == ConnState::Idle {
                self.reconnect_now(id, cx);
            }
        }
        cx.notify();
    }

    /// Whether the Restore card shows: the connection in front was restored,
    /// is Production and is still waiting.
    pub fn shows_restore_card(&self, cx: &App) -> bool {
        self.conns.active_id().is_some_and(|id| {
            self.held.contains(&id) && is_production(id, cx) && self.connection_state(id, cx) == ConnState::Idle
        })
    }

    /// The Restore card over the front tab: 460px, centred near the top.
    pub(super) fn render_restore_card(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.shows_restore_card(cx) {
            return None;
        }
        let front = self.conns.active_id()?;
        let theme = cx.theme().clone();
        let connections = ConnectionRegistry::global(cx).read(cx);
        let name = connections.profile(front)?.display_name();
        let rows: Vec<AnyElement> = self
            .restored
            .iter()
            .filter_map(|id| {
                let profile = connections.profile(*id)?;
                let state = crate::session::state_of(connections, *id);
                let production = profile.environment == Some(jnana_db::Environment::Production);
                let env = profile.environment.filter(|e| e.is_marked());
                let env_color = if production { theme.danger } else { theme.warning };
                let label = restore_state_label(&state, production);
                Some(
                    h_flex()
                        .id(SharedString::from(format!("restore-row-{id}")))
                        .test_support()
                        .aria_label(SharedString::from(format!("{} · {label}", profile.display_name())))
                        // 30px rows, as drawn.
                        .h(rems(2.))
                        .px(rems(0.6667))
                        .gap_2()
                        .child(StatusMark::new(state))
                        .child(div().font_weight(FontWeight::MEDIUM).child(profile.display_name()))
                        .children(env.map(|e| div().text_xs().text_color(env_color).child(e.label())))
                        .child(div().flex_1())
                        .child(div().text_xs().text_color(theme.muted_foreground).child(label))
                        .into_any_element(),
                )
            })
            .collect();
        let first = self.restore_focus_first.clone();
        let focus: FocusHandle = self.restore_focus.clone();
        if first.replace(false) {
            focus.focus(window, cx);
        }
        let card = v_flex()
            .id("restore-card")
            .test_support()
            .role(gpui_kit::Role::Dialog)
            .aria_label(SharedString::from(format!("{name} isn’t connected")))
            .w(rems(30.6667))
            .items_center()
            .gap(rems(0.6667))
            .p_6()
            .rounded(theme.radius_lg)
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .border_1()
            .border_color(theme.border)
            .shadow_lg()
            .child(
                div()
                    .size(rems(2.4))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(jnana_ui::tokens::danger_tint(cx))
                    .child(Icon::new(AppIcon::Power).text_color(theme.danger)),
            )
            .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child(format!("{name} isn’t connected")))
            .child(
                div()
                    .text_sm()
                    .text_center()
                    .text_color(theme.muted_foreground)
                    .child("Production never reconnects on its own after a restart. Your tabs and scripts are here."),
            )
            .child(
                v_flex()
                    .w_full()
                    .py_1()
                    .rounded(theme.radius)
                    .bg(theme.background)
                    .border_1()
                    .border_color(theme.border)
                    .text_sm()
                    .children(rows),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("restore-connect-others")
                            .outline()
                            .label("Connect all except Production")
                            .on_click(cx.listener(|this, _, _, cx| this.connect_all_except_production(cx))),
                    )
                    .child(
                        Button::new("restore-connect-front")
                            .primary()
                            .label(format!("Connect {name}"))
                            .track_focus(&focus)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.reconnect_now(front, cx);
                                this.focus_front(window, cx);
                            })),
                    ),
            );
        Some(
            div()
                .absolute()
                .top(rems(8.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(card)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restored_connections_say_when_they_connect() {
        assert_eq!(restore_state_label(&ConnState::Idle, true), "Waits for you");
        assert_eq!(restore_state_label(&ConnState::Idle, false), "Connects on first use");
        assert_eq!(restore_state_label(&ConnState::Connected, false), "Connected");
        assert_eq!(restore_state_label(&ConnState::Connecting, true), "Connecting…");
    }
}
