//! Terminal tabs in the shell (phase 6, decisions 1, 2, 7, 8): they sit in
//! their connection's tab bar among its other tabs, in the order they
//! opened (bar_order, 16 Dec), a connection can have
//! several, ⌃` opens one on the connection in front. Each holds its own
//! connection ([`TerminalTab`]); closing one with a transaction open asks
//! first. Restored terminals reopen their connection when focused (a
//! Production one waits for Connect).
//!
//! A terminal's name is its number, given when it opens ("Terminal", then
//! "Terminal 2", ...: one past the highest open on its connection) and kept
//! for its whole life: closing or reordering others never renames it, so
//! what an agent was told ("Terminal 3") stays true. A name its user or its
//! agent gave shows instead (`TerminalTab::title`). The width of its label in
//! the strip is the row's one policy (tab_widths.rs), as for every tab.
//!
//! Not here: the tab row's widths and scrolling (tab_widths.rs, tab_chrome.rs).

use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::tab::Tab;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme as _, IconName, WindowExt as _, h_flex};
use std::collections::HashMap;

use gpui_kit::{
    App, AppContext as _, Context, Entity, EntityId, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div, prelude::FluentBuilder as _,
};
use jnana_connections::ConnectionRegistry;
use jnana_terminal::{TerminalEvent, TerminalTab};
use jnana_ui::AppIcon;
use jnana_ui::actions::{CloseTab, RenameTab};
use uuid::Uuid;

use super::tab_chrome::{close_others_item, close_right_item};
use super::{Workspace, tab_close};

/// "Terminal" for the first on a connection (number 1), then "Terminal 2",
/// "Terminal 3": the number a terminal got when it opened, which it keeps.
pub(crate) fn terminal_title(number: usize) -> SharedString {
    if number <= 1 { "Terminal".into() } else { format!("Terminal {number}").into() }
}

/// The bar's title for the terminal numbered `number` on its connection: an
/// agent's carries the agent's registered name (live QA 13 Dec: the strip
/// showed the program's, "Claude Code · Terminal 5", while the Agent page
/// said Qa19Bot).
fn bar_title(tab: &Entity<TerminalTab>, number: usize, cx: &gpui_kit::App) -> SharedString {
    let t = tab.read(cx);
    if let Some(given) = t.given_name() {
        return given.text.clone();
    }
    match t.agent() {
        Some(a) => {
            let name = t.agent_identity().map(|i| i.name.to_string()).or_else(|| crate::agents::terminal_owner(t.id(), cx)).unwrap_or_else(|| a.name.to_string());
            // Always numbered, as the terminal's own title and its settings
            // say (Run 5 E2: "Qa21Bot · Terminal 1", never "· Terminal").
            SharedString::from(format!("{name} · Terminal {number}"))
        }
        None => terminal_title(number),
    }
}

/// The session whose open change closing terminal `tab` would end, which is
/// asked about first.
pub(super) fn terminal_close_asks(tab: &Entity<TerminalTab>, cx: &App) -> Option<jnana_connections::SessionKey> {
    let t = tab.read(cx);
    t.session_key().filter(|key| t.txn(cx).is_some() && !jnana_query::txn::is_let_go(*key, cx) && !jnana_query::txn::has_ended(*key, cx))
}

/// The menu of the terminal tab in front (its chevron): Rename…, Close other
/// tabs, Close tabs to the right, Close tab.
fn terminal_tab_menu(menu: PopupMenu, workspace: &WeakEntity<Workspace>, tab: &WeakEntity<TerminalTab>, cx: &App) -> PopupMenu {
    let (rename, close) = (workspace.clone(), workspace.clone());
    let (renamed, closed) = (tab.clone(), tab.clone());
    let right = tab.upgrade().map(|t| close_right_item(workspace, t.entity_id(), cx));
    let others = close_others_item(workspace, cx);
    menu.item(PopupMenuItem::new("Rename…").action(Box::new(RenameTab)).on_click(move |_, window, cx| {
        if let Some(tab) = renamed.upgrade() {
            _ = rename.update(cx, |ws, cx| ws.rename_terminal(tab, window, cx));
        }
    }))
    .separator()
    .item(others)
    .when_some(right, |menu, right| menu.item(right))
    .item(PopupMenuItem::new("Close tab").action(Box::new(CloseTab)).on_click(move |_, window, cx| {
        if let Some(tab) = closed.upgrade() {
            _ = close.update(cx, |ws, cx| ws.request_close_terminal(&tab, window, cx));
        }
    }))
}

impl Workspace {
    /// Every terminal tab, on any connection, in the order they opened.
    pub fn terminal_tabs(&self) -> Vec<Entity<TerminalTab>> {
        self.terminals.iter().map(|(_, t)| t.clone()).collect()
    }

    /// The terminal tabs of `connection`, in strip order.
    pub fn terminals_of(&self, connection: Uuid) -> Vec<Entity<TerminalTab>> {
        self.terminals.iter().filter(|(c, _)| *c == connection).map(|(_, t)| t.clone()).collect()
    }

    /// The user's own terminals: an allowed agent may read, annotate and
    /// run in them, under the same rules as in its own (board AN: no agent
    /// mode).
    pub(crate) fn shared_terminals(&self, cx: &gpui_kit::App) -> Vec<Entity<TerminalTab>> {
        self.terminals.iter().filter(|(_, t)| t.read(cx).agent().is_none()).map(|(_, t)| t.clone()).collect()
    }

    /// The terminal tab in front of the connection in front, if one is.
    pub fn front_terminal(&self) -> Option<Entity<TerminalTab>> {
        let id = self.conns.front_other()?;
        self.terminals.iter().find(|(_, t)| t.entity_id().as_u64() == id).map(|(_, t)| t.clone())
    }

    fn find_terminal(&self, id: EntityId) -> Option<Entity<TerminalTab>> {
        self.terminals.iter().find(|(_, t)| t.entity_id() == id).map(|(_, t)| t.clone())
    }

    /// A terminal's title as the bar shows it: an agent's carries the
    /// agent's name ("Rover · Terminal 2").
    pub(super) fn terminal_bar_title(&self, tab: &Entity<TerminalTab>, cx: &gpui_kit::App) -> SharedString {
        bar_title(tab, self.terminal_number(tab), cx)
    }

    /// A terminal's title in its strip.
    pub(super) fn terminal_title_of(&self, tab: &Entity<TerminalTab>, cx: &gpui_kit::App) -> SharedString {
        tab.read(cx).given_name().map_or_else(|| terminal_title(self.terminal_number(tab)), |n| n.text.clone())
    }

    /// `tab` as its own tab names it: an agent's with the agent's name.
    pub(super) fn bar_title_of(&self, tab: &Entity<TerminalTab>, cx: &gpui_kit::App) -> SharedString {
        bar_title(tab, self.terminal_number(tab), cx)
    }

    /// The number `tab` got when it opened (1 for the first on its
    /// connection). Never recomputed from the strip: closing or moving
    /// another terminal must not rename it.
    fn terminal_number(&self, tab: &Entity<TerminalTab>) -> usize {
        self.terminal_numbers.get(&tab.entity_id()).copied().unwrap_or(1)
    }

    /// The number for a terminal opening on `connection` now: one past the
    /// highest of those open there, 1 for the first.
    fn next_terminal_number(&self, connection: Uuid) -> usize {
        self.terminals_of(connection).iter().map(|t| self.terminal_number(t)).max().map_or(1, |highest| highest + 1)
    }

    /// After terminals joined `connection` from another (a merge, or its
    /// undo): one whose number is taken there already gets the next free
    /// one, so every name on a connection stays unique; the rest keep theirs.
    pub(super) fn renumber_clashes(&mut self, connection: Uuid, cx: &mut Context<Self>) {
        let mut taken: Vec<usize> = Vec::new();
        for tab in self.terminals_of(connection) {
            let mut number = self.terminal_number(&tab);
            if taken.contains(&number) {
                number = taken.iter().copied().max().unwrap_or(0) + 1;
                self.terminal_numbers.insert(tab.entity_id(), number);
            }
            taken.push(number);
        }
        self.number_terminals(connection, cx);
    }

    /// ⌃`, the palette, the tab menu: a new terminal on `connection` (else
    /// the connection in front), opening that connection's tab when needed.
    pub fn open_terminal(&mut self, connection: Option<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = connection.or(self.conns.active_id()) else { return };
        if ConnectionRegistry::global(cx).read(cx).profile(connection).is_none() {
            return;
        }
        if self.conns.position(connection).is_none() {
            self.open_connection(connection, window, cx);
        } else {
            self.conns.activate(connection);
            self.bring_forward(connection, cx);
        }
        let tab = cx.new(|cx| TerminalTab::new(Uuid::new_v4(), connection, false, window, cx));
        self.add_terminal(connection, tab, true, window, cx);
    }

    /// A terminal for an AI agent on `connection` (docs/AGENTS.md): opened
    /// for `agent`, in front so the user can watch it, its session opened
    /// right away. Its connection's tab opens (and connects) when needed.
    pub(crate) fn open_agent_terminal(
        &mut self,
        connection: Uuid,
        agent: jnana_db::AgentSession,
        identity: Option<jnana_terminal::AgentIdentity>,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<TerminalTab>> {
        // Never in front of a user who is typing, asked for or not.
        let focus = focus && !crate::typing::user_typing(window, cx);
        let tab = self.holding_view(window, cx, |this, window, cx| this.add_agent_terminal(connection, agent, identity, focus, window, cx));
        // Opened in front: the agent works there.
        if focus && let Some(tab) = &tab {
            self.agent_works(tab.entity_id(), window, cx);
        }
        tab
    }

    #[allow(clippy::too_many_arguments)]
    fn add_agent_terminal(
        &mut self,
        connection: Uuid,
        agent: jnana_db::AgentSession,
        identity: Option<jnana_terminal::AgentIdentity>,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<TerminalTab>> {
        ConnectionRegistry::global(cx).read(cx).profile(connection)?;
        // One that waits for the user gets no terminal: nothing is asked or
        // sent in their name (`open_terminal` says so to the agent).
        if self.conns.position(connection).is_none() && jnana_connections::password_prompt::waits_for_the_user(connection, cx) {
            return None;
        }
        // QA Run 11b: an agent never moves the user's view: its terminal
        // opens behind, the front connection and tab stay, unless the call
        // asked for focus.
        let front = self.conns.active_id();
        // A terminal opened behind leaves the first page where it is.
        let page = self.start_page.clone();
        if self.conns.position(connection).is_none() {
            self.open_connection_unasked(connection, window, cx);
        } else if focus {
            self.conns.activate(connection);
            self.bring_forward(connection, cx);
        } else if !self.waits_for_click(connection, cx) {
            self.release_held(connection, cx);
        }
        if !focus && let Some(front) = front.filter(|f| *f != connection) {
            self.conns.activate(front);
            self.point_at(front, cx);
        }
        // QA Run 12 item 8: the agent and its registered name are set
        // before the session opens, so its first open (connect, version,
        // catalog) is already credited to the agent, never to Jnana, and
        // the first run doesn't reopen it.
        let tab = cx.new(|cx| TerminalTab::new_for_agent(Uuid::new_v4(), connection, agent, identity, window, cx));
        // In front in its own connection only when that isn't the user's
        // (or when asked to focus it).
        self.add_terminal(connection, tab.clone(), focus, window, cx);
        // In front within its own connection only: show_other would also
        // bring that connection forward (QA Run 12, item 4).
        if !focus && front != Some(connection) {
            self.conns.set_other_front(connection, tab.entity_id().as_u64());
        }
        if !focus {
            self.start_page = page;
        }
        tab.update(cx, |t, cx| t.open_now(cx));
        Some(tab)
    }

    /// For the headless tests: an agent's open_terminal (new) on
    /// `connection`, as `agent` with its access from Preferences.
    #[doc(hidden)]
    #[cfg(any(test, feature = "test-support"))]
    pub fn open_agent_terminal_for_test(
        &mut self,
        connection: Uuid,
        agent: &str,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<TerminalTab>> {
        let profile = ConnectionRegistry::global(cx).read(cx).profile(connection)?.clone();
        let session = jnana_ui::AppPrefs::global(cx).prefs().agents.session_for(agent, &profile);
        self.open_agent_terminal(connection, session, None, focus, window, cx)
    }

    /// Puts terminal `tab` in `connection`'s strip, in front when `front`.
    pub(super) fn add_terminal(
        &mut self,
        connection: Uuid,
        tab: Entity<TerminalTab>,
        front: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let subscription = cx.subscribe_in(&tab, window, |this, tab, event: &TerminalEvent, window, cx| {
            this.on_terminal_event(tab, event, window, cx)
        });
        self.terminal_subscriptions.insert(tab.entity_id(), subscription);
        cx.observe(&tab, |this, _, cx| this.sync_rail_mark(cx)).detach();
        // Its number now, for its whole life.
        let number = self.next_terminal_number(connection);
        self.terminal_numbers.insert(tab.entity_id(), number);
        self.terminals.push((connection, tab.clone()));
        // After the bar's last tab, like any tab.
        self.place_in_bar(connection, tab.entity_id());
        self.dismiss_closed_note(cx);
        self.number_terminals(connection, cx);
        if front {
            self.leave_start_page(cx);
            self.conns.show_other(connection, tab.entity_id().as_u64());
            self.focus_front(window, cx);
        }
        self.persist_session(cx);
        cx.notify();
    }

    /// Gives `connection`'s terminals their strip titles, which History
    /// names their runs by: each by the number it got when it opened (an
    /// agent's name in front when it has one), so a title only changes when
    /// who owns the terminal does, never because another terminal closed.
    fn number_terminals(&mut self, connection: Uuid, cx: &mut Context<Self>) {
        for tab in self.terminals_of(connection) {
            let number = self.terminal_number(&tab);
            // A restored agent's terminal no agent holds yet keeps its
            // agent's name (QA pass 2: it showed plain "Terminal").
            let (owner, shown) = {
                let t = tab.read(cx);
                let owner = t
                    .agent()
                    .is_none()
                    .then(|| {
                        t.last_agent()
                            .and_then(|a| a.session)
                            .and_then(|token| crate::agents::owner_name(&token, t.id(), cx))
                            // Run 6: the registered name saved with the tab,
                            // when its session isn't known any more.
                            .or_else(|| t.last_agent().and_then(|a| a.display))
                    })
                    .flatten();
                // An agent's terminal before its identity arrived: its
                // session's registered name.
                let shown = t.agent().and_then(|_| crate::agents::terminal_owner(t.id(), cx));
                (owner, shown)
            };
            tab.update(cx, |t, cx| {
                // An agent's terminal carries the agent's name ("Claude Code · Terminal 2").
                // Its registered name once it has one (QA: not the program's).
                // QA pass 3 (17-60): always numbered ("RaviBot · Terminal 1"),
                // in its registered name, never the program's.
                let title = match t.agent() {
                    Some(a) => {
                        let name = t.agent_identity().map(|i| i.name.to_string()).or_else(|| shown.clone()).unwrap_or_else(|| a.name.to_string());
                        SharedString::from(format!("{name} · Terminal {number}"))
                    }
                    None => match &owner {
                        Some(name) => SharedString::from(format!("{name} · Terminal {number}")),
                        None => terminal_title(number),
                    },
                };
                t.set_title(title, cx)
            });
        }
    }

    /// Brings terminal `tab` (with its connection) to the front.
    pub(super) fn select_terminal(&mut self, tab: &Entity<TerminalTab>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.terminals.iter().find(|(_, t)| t == tab).map(|(c, _)| *c) else { return };
        let switched = self.conns.active_id() != Some(connection);
        self.leave_start_page(cx);
        self.conns.show_other(connection, tab.entity_id().as_u64());
        if switched {
            self.bring_forward(connection, cx);
            self.persist_session(cx);
        }
        self.focus_front(window, cx);
        cx.notify();
    }

    /// Brings terminal `tab` to the front and focuses its prompt (the
    /// automation driver's focus_terminal). Built only with the driver
    /// (debug builds), its one caller.
    #[cfg(all(debug_assertions, unix))]
    pub(crate) fn focus_terminal(&mut self, tab: &Entity<TerminalTab>, window: &mut Window, cx: &mut Context<Self>) {
        self.select_terminal(tab, window, cx);
        tab.update(cx, |t, cx| t.focus_prompt(window, cx));
    }

    /// Brings the tab with entity id `id` forward when it is a terminal;
    /// whether it was one.
    pub(super) fn show_terminal(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(tab) = self.find_terminal(id) else { return false };
        self.select_terminal(&tab, window, cx);
        true
    }

    /// Closes terminal `tab`; with a transaction open on its connection it
    /// asks first (Commit, Roll back or Cancel), as a query tab does.
    pub fn request_close_terminal(&mut self, tab: &Entity<TerminalTab>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(key) = terminal_close_asks(tab, cx) {
            let this = cx.entity().downgrade();
            let tab = tab.clone();
            jnana_query::txn::guard(key, jnana_query::txn::GuardReason::CloseTab, window, cx, move |window, cx| {
                _ = this.update(cx, |this, cx| this.request_close_terminal(&tab, window, cx));
            });
            return;
        }
        self.close_terminal(tab, window, cx);
    }

    /// Closes terminal `tab` now: its connection closes and its saved blocks
    /// are forgotten (an agent's `close_terminal`, 14k, too).
    pub(crate) fn close_terminal(&mut self, tab: &Entity<TerminalTab>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.terminals.iter().position(|(_, t)| t == tab) else { return };
        // Build 12, lost tabs: every close says which tab went.
        log::info!("tab closed: terminal \u{201C}{}\u{201D} (close_terminal)", self.terminal_title_of(tab, cx));
        // An agent's write waiting for the user never runs once its
        // terminal is gone (the agent's close says which; none left here).
        crate::agents::cancel_approvals(tab, "its terminal was closed", cx);
        // Closed by the user, not by an agent's close_terminal: a call
        // already running never opens one in its place (`tab_return`).
        if !self.panels_held {
            crate::agents::tab_return::note_closed_terminal(tab.entity_id(), tab.read(cx).connection(), cx);
            super::record_users(jnana_connections::acts::Did::Closed, tab.entity_id(), cx);
        }
        self.remember_agent_blocks(tab, cx);
        crate::agents::tools::forget_tab_rows(tab.entity_id(), cx);
        let next = self.next_front_after_close(tab.entity_id());
        let (connection, _) = self.terminals.remove(ix);
        self.forget_in_bar(tab.entity_id());
        // The others keep their numbers (and so their names).
        self.terminal_numbers.remove(&tab.entity_id());
        self.number_terminals(connection, cx);
        self.terminal_subscriptions.remove(&tab.entity_id());
        self.conns.clear_other(tab.entity_id().as_u64());
        self.nav.remove(tab.entity_id());
        tab.update(cx, |t, cx| t.close(false, cx));
        // Its bar neighbour comes forward, whatever its kind.
        self.bring_forward_after_close(next, window, cx);
        self.recheck_holds(connection, cx);
        self.persist_session(cx);
        self.focus_front(window, cx);
        cx.notify();
    }

    /// QA Run 11b D1: before terminal `tab` goes, the finished blocks the
    /// Agent panel's steps read there, so each keeps its outcome (Failed,
    /// its time) once the terminal is gone.
    pub(crate) fn remember_agent_blocks(&mut self, tab: &Entity<TerminalTab>, cx: &gpui_kit::App) {
        let Some(steps) = crate::agent_steps::AgentSteps::try_global(cx) else { return };
        let t = tab.read(cx);
        let id = tab.entity_id();
        let blocks: Vec<u64> = steps
            .read(cx)
            .entries(t.connection())
            .iter()
            .filter(|e| e.tab.as_ref().is_some_and(|w| w.entity_id() == id))
            .filter_map(|e| e.block)
            .collect();
        for block in blocks {
            if let Some(facts) = t.block_facts(block, cx).filter(|f| f.finished.is_some()) {
                self.agent_block_memo.insert((id, block), facts);
            }
        }
    }

    /// 14i: a tab on `connection` closed; an agent session with no terminal
    /// or file left there lets the connection go.
    pub(crate) fn recheck_holds(&self, connection: Uuid, cx: &mut Context<Self>) {
        let terminals = self.terminals_of(connection);
        let files: Vec<Entity<jnana_query::QueryTab>> =
            self.conns.tabs().iter().filter(|c| c.id == connection).flat_map(|c| c.all().cloned()).collect();
        crate::agents::tabs_closed(connection, &terminals, &files, cx);
    }

    /// QA P20-5: a run the user started in an agent's terminal (the
    /// agent's or one it had) goes into the Agent panel as it starts, as
    /// the agent's steps do; its row reads its block, so it shows Running,
    /// then how it ended. Each block once; only the newest block, so a
    /// terminal's older history isn't added when it becomes an agent's.
    pub(crate) fn record_user_run(&mut self, tab: &Entity<TerminalTab>, cx: &mut Context<Self>) {
        let t = tab.read(cx);
        if t.agent().is_none() && t.last_agent().is_none() {
            return;
        }
        let connection = t.connection();
        let Some(block) = t.blocks().last().filter(|b| b.run_by == jnana_terminal::RunBy::You).map(|b| (b.id, b.input.clone())) else {
            cx.notify();
            return;
        };
        // Your COMMIT or ROLLBACK (typed, or the waiting bar's buttons)
        // adds no row: the write's row reads its block live, so its state
        // changes in place (QA P20-6).
        let ends_txn = matches!(crate::agent_log::txn_control_words(&block.1), Some("Commit" | "Roll back"));
        let seen = self.user_runs_seen.entry(tab.entity_id()).or_default();
        if !ends_txn
            && seen.insert(block.0)
            && let Some(steps) = crate::agent_steps::AgentSteps::try_global(cx)
        {
            let entry = crate::agent_steps::Entry {
                by: jnana_terminal::RunBy::You,
                tab: Some(tab.downgrade()),
                block: Some(block.0),
                sql: Some(block.1).filter(|s| !s.trim().is_empty()),
                ..Default::default()
            };
            steps.update(cx, |s, cx| {
                s.push(connection, entry, cx);
            });
        }
        cx.notify();
    }

    /// 14k: the Agent page's "Close finished agent terminals": agents'
    /// terminals whose session expired and that run nothing.
    pub(crate) fn finished_agent_terminals(&self, connection: Uuid, cx: &gpui_kit::App) -> Vec<Entity<TerminalTab>> {
        self.terminals_of(connection).into_iter().filter(|t| crate::agents::is_finished(t, cx)).collect()
    }

    pub(crate) fn close_finished_agent_terminals(&mut self, connection: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        for tab in self.finished_agent_terminals(connection, cx) {
            log::info!("tab close asked: Close finished agent terminals");
            // Nothing runs there, but a transaction may still be open: ask.
            self.request_close_terminal(&tab, window, cx);
        }
    }

    /// Release on the Agent page (14i, canvas decision 2): the agent holding
    /// `connection` loses its hold; its terminals there stay open as the
    /// user's.
    pub(crate) fn release_agent_on(&mut self, connection: Uuid, cx: &mut Context<Self>) {
        let held: Vec<Entity<TerminalTab>> = self
            .terminals_of(connection)
            .into_iter()
            .filter(|t| crate::agents::holds_terminal(t, cx))
            .collect();
        for tab in held {
            tab.update(cx, |t, cx| t.release_agent(cx));
        }
        crate::agents::release(connection, cx);
    }

    /// Closes the terminals of `connection` (its tab closed, or its profile
    /// was deleted). `keep`: their saved blocks stay, for when the
    /// connection opens again (14l).
    pub(super) fn drop_terminals(&mut self, connection: Uuid, keep: bool, cx: &mut Context<Self>) {
        let tabs = self.terminals_of(connection);
        log::info!("tab closed: {} terminal(s) with their connection (drop_terminals, blocks {})", tabs.len(), if keep { "kept" } else { "forgotten" });
        self.terminals.retain(|(c, _)| *c != connection);
        for tab in tabs {
            crate::agents::tab_return::note_closed_terminal(tab.entity_id(), connection, cx);
            crate::agents::tools::forget_tab_rows(tab.entity_id(), cx);
            self.terminal_subscriptions.remove(&tab.entity_id());
            self.terminal_numbers.remove(&tab.entity_id());
            self.conns.clear_other(tab.entity_id().as_u64());
            // Or Back stays live with nowhere to go.
            self.nav.remove(tab.entity_id());
            tab.update(cx, |t, cx| t.close(keep, cx));
        }
    }

    /// A restored Production connection was connected: its terminals no
    /// longer wait for Connect (they open when focused).
    pub(super) fn release_held_terminals(&mut self, connection: Uuid, cx: &mut Context<Self>) {
        for tab in self.terminals_of(connection) {
            tab.update(cx, |t, cx| t.release_hold(cx));
        }
    }

    fn on_terminal_event(&mut self, tab: &Entity<TerminalTab>, event: &TerminalEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            // Decision 6: only `\e` and EDIT put a statement in a query tab.
            TerminalEvent::EditInQueryTab { connection, text } => self.open_in_new_tab(*connection, text, false, window, cx),
            TerminalEvent::OpenFile(path) => {
                let sql = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("sql"));
                let connection = tab.read(cx).connection();
                if sql && path.is_file() {
                    self.open_script(connection, path, window, cx);
                } else if path.exists() {
                    cx.reveal_path(path);
                }
            }
            TerminalEvent::Quit => {
                log::info!("tab close asked: the terminal quit (its own \\q or exit)");
                let tab = tab.clone();
                cx.defer_in(window, move |this, window, cx| this.request_close_terminal(&tab, window, cx));
            }
            // The settings sheet's "Defaults: Preferences › Terminal" (#76),
            // on the terminal's engine.
            TerminalEvent::OpenTerminalPreferences => {
                let engine = tab.read(cx).engine();
                crate::preferences::open_terminal_preferences_for(engine, window, cx);
            }
            // Phase 9: a block's Step chip (board AN: no Agent mode switch).
            TerminalEvent::ShowStep(step) => {
                let connection = tab.read(cx).connection();
                self.show_agent_step(connection, *step, window, cx);
            }
            // QA P20-5: the user's own runs in an agent's terminal are in
            // the Agent panel too, from the moment they start; the panel
            // redraws as they end.
            TerminalEvent::RunningChanged => {
                if tab.read(cx).is_running() {
                    self.ensure_agent_run_tick(cx);
                    if tab.read(cx).blocks().last().is_some_and(|b| b.run_by == jnana_terminal::RunBy::You) {
                        self.dismiss_closed_note(cx);
                    }
                }
                self.record_user_run(tab, cx)
            }
            // 14l: the user released the agent on the strip; session.txt
            // follows. 14i: the agent loses its hold on the connection and
            // the terminal is the user's (canvas decision 2).
            TerminalEvent::AgentReleased => {
                let connection = tab.read(cx).connection();
                crate::agents::forget_terminal(tab, cx);
                self.release_agent_on(connection, cx);
                self.persist_session(cx);
            }
            // Canvas agent-allow: the chip's switch. Stored (Jnana-wide,
            // board AC), said in Activity, told to the agent (agents::allow).
            TerminalEvent::SetAllowed { agent, kind, on } => {
                let connection = tab.read(cx).connection();
                // The agent's writes; the terminal has no switch of yours.
                if let Some(agent) = agent {
                    crate::agents::allow::set_agent_kind(agent, Some(connection), *kind, *on, cx)
                }
            }
            // #282: an agent ended a transaction the user was in. Said in
            // Activity; unasked or unseen, in front of the user too, until
            // they dismiss it.
            TerminalEvent::SharedEnd { line, in_front } => {
                let connection = tab.read(cx).connection();
                let entry = crate::agent_steps::Entry { by: jnana_terminal::RunBy::Agent, title: line.clone(), ..Default::default() };
                crate::agent_steps::AgentSteps::global(cx).update(cx, |s, cx| {
                    s.push(connection, entry, cx);
                });
                if *in_front {
                    window.push_notification(Notification::warning(line.clone()).autohide(false), cx);
                }
            }
            TerminalEvent::OpenAgentPrefs => crate::preferences::open_agent_preferences(window, cx),
            // Canvas agent-status: the strip's ⋯ menu.
            TerminalEvent::ShowOnAgentPage => {
                let connection = tab.read(cx).connection();
                self.show_agent_page(connection, cx);
            }
            TerminalEvent::RequestRelease => {
                let connection = tab.read(cx).connection();
                self.request_release(connection, window, cx);
            }
            // Canvas terminal-offline: the prompt's Enter password… opens
            // the sidebar's password prompt; on OK the connection opens and
            // the terminal reopens with it.
            // Closed without connecting (Cancel, Esc): the terminal forgets
            // its Connect, so a later connect elsewhere doesn't open it.
            TerminalEvent::EnterPassword { connection } => {
                let terminal = tab.downgrade();
                jnana_connections::password_prompt::enter_password_or(*connection, window, cx, move |cx| {
                    _ = terminal.update(cx, |t, _| t.forget_connect_choice());
                });
            }
            // Stop on the strip or the pill: the agent's attempts end at
            // once and it is told `stopped`.
            TerminalEvent::StopAgentReconnect => {
                crate::agents::reconnect::stop_terminal(tab, cx);
            }
            // 17g: Rename… in AgentDetails (decision 35). The agent is told
            // in its next answer; every tab of the session shows the name.
            TerminalEvent::RenameAgent { session, name } => {
                let result = crate::agents::rename_agent(session, name, cx);
                tab.update(cx, |t, cx| t.set_agent_rename_result(result, cx));
            }
            // 17c: the strip's Stop code run (one click, decision 22).
            TerminalEvent::StopCodeRun { run } => {
                if let Some(id) = jnana_db::CodeRunId::parse(run) {
                    crate::agents::code::stop_run(id, jnana_db::agents::code_runs::StoppedBy::User, cx);
                }
            }
            TerminalEvent::TitleChanged | TerminalEvent::StateChanged => {}
        }
        cx.notify();
    }

    /// The terminal tabs of connection `connection` for its strip, after its
    /// query tabs: the terminal mark (a spinner while running), the
    /// transaction pin, the close button.
    /// `line` is the selected tab's line colour (canvas 6.15 A); `labels`
    /// what the row's width policy shows on each tab (tab_widths.rs), by
    /// tab: the whole name when none is given.
    pub(super) fn render_terminal_tabs(
        &self,
        connection: Uuid,
        line: gpui_kit::Hsla,
        labels: &HashMap<EntityId, SharedString>,
        cx: &mut Context<Self>,
    ) -> Vec<Tab> {
        // Behind the first page no tab is lit.
        let front = self.conns.front_other().filter(|_| !self.start_page_open());
        let theme = cx.theme().clone();
        self.terminals_of(connection)
            .into_iter()
            .map(|tab| {
                // An agent's terminal carries the agent's registered name
                // (live QA 13 Dec: the strip showed the program's, "Claude
                // Code · Terminal 5", while the Agent page said Qa19Bot).
                let is_agent = tab.read(cx).agent().is_some();
                let title = self.terminal_bar_title(&tab, cx);
                let label = labels.get(&tab.entity_id()).cloned().unwrap_or_else(|| title.clone());
                let group: SharedString = format!("terminal-tab-{}", tab.entity_id()).into();
                let (running, txn, pid) = {
                    let t = tab.read(cx);
                    (t.is_running(), t.txn(cx).is_some(), t.pid(cx).map(|p| jnana_connections::session_id_label(t.engine(), &p)))
                };
                let tip: SharedString = match &pid {
                    Some(pid) => format!("{title}\nIts own connection, {pid}").into(),
                    None => format!("{title}\nIts own connection").into(),
                };
                let is_front = front == Some(tab.entity_id().as_u64());
                let close = tab.clone();
                let pin = txn.then(|| {
                    jnana_connections::pool_ui::pin_glyph(&jnana_db::Pin::Transaction, &theme).ml_1().into_any_element()
                });
                Tab::new()
                    .group(group.clone())
                    // Never squeezed to "T" in a narrow window (QA pass 3,
                    // 42): it keeps its icon and its label, and the strip
                    // scrolls. The label is what the row's one width
                    // policy gives it (the whole name while the row fits).
                    .flex_none()
                    // 13px, as a child: the kit's own label is always text_sm.
                    .child(jnana_ui::tab_label(label))
                    // Its one state mark after the title (decision 10): the
                    // spinner while it runs (ER5), else the transaction pin.
                    .child(jnana_ui::tab_title_mark(if running {
                        Some(jnana_ui::StateMark::new(jnana_ui::MarkKind::Running).quiet().into_any_element())
                    } else {
                        pin
                    }))
                    .aria_label(title)
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    // The terminal's kind icon in violet; an agent's tab adds
                    // the bare bot in the agent's violet after it (board PR),
                    // so it reads apart from the user's own.
                    .prefix(
                        jnana_ui::tab_prefix(jnana_ui::tab_kind_icon(AppIcon::Terminal, jnana_ui::TabKind::Terminal, is_front, cx)).when(is_agent, |this| {
                            this.child(div().ml_1().child(jnana_ui::tab_icon_box(jnana_ui::tab_icon(AppIcon::Agent).text_color(jnana_ui::Tone::Agent.fg(cx)))))
                        }),
                    )
                    .suffix(jnana_ui::tab_suffix(
                        h_flex()
                            .items_center()
                            // The tab in front has its menu, as a query tab's.
                            .when(is_front, |row| {
                                let workspace = cx.entity().downgrade();
                                let menu_of = tab.downgrade();
                                row.child(
                                    jnana_ui::bar_chevron_button(("tab-menu", tab.entity_id().as_u64()), IconName::ChevronDown)
                                        .accessibility_label("Tab menu")
                                        .tooltip("Tab menu")
                                        .dropdown_menu(move |menu, _, cx| terminal_tab_menu(menu, &workspace, &menu_of, cx))
                                        .on_open_change(jnana_ui::menu_open_tracker("the tab menu")),
                                )
                            })
                            .child(tab_close(
                                group,
                                is_front,
                                running || txn,
                                theme.title_bar,
                                Button::new(("close-terminal", tab.entity_id().as_u64()))
                                    .accessibility_label("Close terminal")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        // Not a click on the tab itself (see the query tab's).
                                        cx.stop_propagation();
                                        log::info!("tab close asked: the terminal tab's \u{00D7} button");
                                        this.request_close_terminal(&close, window, cx)
                                    })),
                            )),
                        is_front.then_some(line),
                    ))
            })
            .collect()
    }
}

