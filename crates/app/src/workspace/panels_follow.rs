//! Which side panels follow who works in which tab (the user's rule): an
//! agent's step in any tab shows the Agent page of that connection; the
//! user in a table tab gets Database (the table revealed) and Table details,
//! in a query tab Scripts (the file revealed), and in a terminal tab both
//! panels stay. A panel follows a change of who works or of which tab is
//! worked in, never every click or step, so a panel the user picks or hides
//! stands until then. An automatic opening is never stored as the user's
//! layout.
//!
//! Each connection also keeps its panels as they stood: one opened for the
//! first time (or with no tab kept) gets an empty query tab beside
//! Database; any other comes back as it was left, when switched to,
//! opened again or restored at launch, and that stands as the user's own
//! choice on the tab in front. The Connections view is no connection's: the
//! last other view is what is kept. Arriving at a connection is not work in
//! its tab.
//!
//! Not here: bringing the tab itself forward (`agent_ui.rs`, `workspace.rs`),
//! revealing the table or file in its panel (`sync_table_context`,
//! `sync_scripts`), drawing the panels (`rail.rs`, `path_bar.rs`), or how
//! they are written for the next start (`restore.rs`).

use gpui_kit::{Context, EntityId, Window};
use jnana_ui::PaneLayout;
use uuid::Uuid;

use super::{SidebarView, Workspace, agent_ui};
use crate::restore::SavedPanels;

/// A connection with nothing kept of it: Database, shown; Table details as
/// the saved layout has it.
fn fresh(details: bool) -> SavedPanels {
    SavedPanels { view: SidebarView::Database, sidebar: true, details, chosen: false }
}

/// What a connection left as `saved` comes back as: the Agent page where the
/// user chose it or an agent works now; one that only followed an agent, else
/// Database.
fn comes_back(saved: SavedPanels, agent_there: bool) -> SavedPanels {
    let view = if saved.view == SidebarView::Agent && !saved.chosen && !agent_there { SidebarView::Database } else { saved.view };
    SavedPanels { view, ..saved }
}

/// The view a connection keeps while `shown` shows: the Connections panel is
/// no connection's, so the `last` one stands (Database when none was seen).
fn kept_view(shown: SidebarView, last: Option<SidebarView>) -> SidebarView {
    match shown {
        SidebarView::Connections => last.unwrap_or(SidebarView::Database),
        view => view,
    }
}

/// Who is working in a tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Who {
    User,
    Agent,
}

/// The kind of tab worked in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Table,
    Query,
    Terminal,
    Schema,
}

/// The panels a change opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Panels {
    /// The view the sidebar shows (opening it); `None`: left as it is.
    pub sidebar: Option<SidebarView>,
    /// Open Table details; false leaves it as it is.
    pub inspector: bool,
}

/// The panels for `who` working in a `kind` tab.
fn panels(who: Who, kind: Kind) -> Panels {
    let (sidebar, inspector) = match (who, kind) {
        (Who::Agent, _) => (Some(SidebarView::Agent), false),
        (Who::User, Kind::Table) => (Some(SidebarView::Database), true),
        (Who::User, Kind::Query) => (Some(SidebarView::Scripts), false),
        (Who::User, Kind::Terminal) => (None, false),
        // Its table in the tree; Table details would take the map's width.
        (Who::User, Kind::Schema) => (Some(SidebarView::Database), false),
    };
    Panels { sidebar, inspector }
}

/// Who was last followed, and where. The user's choice of a panel is kept by
/// it: nothing moves until the tab or the worker changes.
#[derive(Debug)]
pub(crate) struct Following<T> {
    /// `None` as the worker: the tab was put in front without anyone working
    /// in it yet (a restored tab).
    at: Option<(Option<Who>, T)>,
}

impl<T> Default for Following<T> {
    fn default() -> Self {
        Self { at: None }
    }
}

impl<T: Copy + PartialEq> Following<T> {
    /// `who` works in the `kind` tab `tab` now: the panels to open when that
    /// is a change, else `None` (what the user chose stands).
    pub fn work(&mut self, who: Who, kind: Kind, tab: T) -> Option<Panels> {
        if self.at == Some((Some(who), tab)) {
            return None;
        }
        self.at = Some((Some(who), tab));
        Some(panels(who, kind))
    }

    /// Whether `tab` is not the one last followed.
    pub fn is_elsewhere(&self, tab: T) -> bool {
        self.at.is_none_or(|(_, at)| at != tab)
    }

    /// The user picked or hid a panel with `front` in front: it stands there.
    pub fn chose(&mut self, front: T) {
        let who = match self.at {
            Some((who, at)) if at == front => who.unwrap_or(Who::User),
            _ => Who::User,
        };
        self.at = Some((Some(who), front));
    }

    /// `front` came back with its panels as left: they are the user's own
    /// choice there, whoever was followed before.
    pub fn restored(&mut self, front: T) {
        self.at = Some((Some(Who::User), front));
    }

    /// `front` is in front with nobody's work there yet (a fresh
    /// connection's first tab): the next work in it is a change.
    pub fn settle(&mut self, front: T) {
        self.at = Some((None, front));
    }
}

impl Workspace {
    /// At launch: with no connection restored (a first start, or none was
    /// open when Jnana was left) the sidebar opens on Connections, hidden
    /// last time or not. With one, the panels of the connection in front are
    /// as it was left.
    pub(super) fn start_panels(&mut self, cx: &mut Context<Self>) {
        if self.conns.tabs().is_empty() {
            let agent = PaneLayout::global(cx).is_agent_page();
            self.sidebar_view = if agent { SidebarView::Agent } else { SidebarView::Connections };
            self.show_sidebar = true;
            self.connections_page.update(cx, |page, cx| page.refresh(cx));
            return;
        }
        self.panels_of = self.conns.active_id();
        if let Some(connection) = self.panels_of
            && let Some(saved) = self.panel_states.get(&connection).copied()
        {
            self.show_saved_panels(connection, saved, cx);
        }
        self.settle_arrival(cx);
    }

    /// The front tab of the connection just arrived at: what came back stands
    /// as the user's choice there; a fresh connection's waits for the user's
    /// first act in it.
    pub(super) fn settle_arrival(&mut self, cx: &gpui_kit::App) {
        let Some((_, tab, connection)) = self.front_tab(cx) else { return };
        if self.fresh_panels.contains(&connection) {
            self.panels.settle(tab);
        } else {
            self.panels.restored(tab);
        }
    }

    /// Connection `id` is being opened with nothing to bring back.
    pub(super) fn panels_start_fresh(&mut self, id: Uuid, cx: &gpui_kit::App) {
        self.fresh_panels.insert(id);
        self.panel_states.insert(id, fresh(PaneLayout::global(cx).is_inspector_visible()));
    }

    /// The user picked connection `id` in the Connections panel: the panel
    /// they come to is that connection's own.
    pub(super) fn leave_connections_panel(&mut self, id: Uuid, cx: &mut Context<Self>) {
        // Another connection's arrival brought its view already; a password
        // still being asked for leaves the panel as it is.
        if self.sidebar_view != SidebarView::Connections || self.conns.active_id() != Some(id) {
            return;
        }
        let kept = self.panel_states.get(&id);
        let view = kept_view(SidebarView::Connections, kept.map(|s| s.view));
        let saved = SavedPanels { view, sidebar: self.show_sidebar, details: self.show_inspector, chosen: kept.is_some_and(|s| s.chosen) };
        self.show_saved_panels(id, saved, cx);
        self.settle_arrival(cx);
    }

    /// Before the Connections panel comes over `connection`'s view: that view
    /// is the one it keeps.
    pub(super) fn keep_view(&mut self, connection: Uuid, cx: &gpui_kit::App) {
        if self.shown_view_for(Some(connection), cx) != SidebarView::Connections {
            let now = self.panels_now(connection, cx);
            self.panel_states.insert(connection, now);
        }
    }

    /// Connection `id` comes back with its tabs: one kept before panels were
    /// (an older file) gets Database and the saved layout.
    pub(super) fn panels_come_back(&mut self, id: Uuid, cx: &gpui_kit::App) {
        let layout = PaneLayout::global(cx);
        let without = SavedPanels { view: SidebarView::Database, sidebar: layout.is_sidebar_visible(), details: layout.is_inspector_visible(), chosen: false };
        self.panel_states.entry(id).or_insert(without);
    }

    /// `connection`'s panels as shown now.
    pub(super) fn panels_now(&self, connection: Uuid, cx: &gpui_kit::App) -> SavedPanels {
        let shown = self.shown_view_for(Some(connection), cx);
        let kept = self.panel_states.get(&connection);
        let view = kept_view(shown, kept.map(|s| s.view));
        let chosen = match shown {
            SidebarView::Connections => kept.is_some_and(|s| s.chosen),
            view => view == SidebarView::Agent && self.agent_chosen.contains(&connection),
        };
        SavedPanels { view, sidebar: self.show_sidebar, details: self.show_inspector, chosen }
    }

    /// The panels of `connection` to keep: as shown when it is the one they
    /// show, else as it was left.
    pub(super) fn panels_to_keep(&self, connection: Uuid, cx: &gpui_kit::App) -> Option<SavedPanels> {
        if self.panels_of == Some(connection) {
            Some(self.panels_now(connection, cx))
        } else {
            self.panel_states.get(&connection).copied()
        }
    }

    /// Another connection is in front: the one left keeps its panels and the
    /// new one's come back.
    pub(super) fn sync_connection_panels(&mut self, cx: &mut Context<Self>) {
        let front = self.conns.active_id();
        if self.restoring || front == self.panels_of {
            return;
        }
        if let Some(was) = self.panels_of
            && self.conns.get(was).is_some()
        {
            let left = self.panels_now(was, cx);
            self.panel_states.insert(was, left);
        }
        self.panels_of = front;
        if let Some(connection) = front
            && let Some(saved) = self.panel_states.get(&connection).copied()
        {
            self.show_saved_panels(connection, saved, cx);
        }
    }

    /// Runs `f`, which brings a connection forward or opens it: arriving
    /// there is not work in its tab, so its panels stay as they came.
    pub(super) fn arriving(&mut self, window: &mut Window, cx: &mut Context<Self>, f: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>)) {
        let was = self.conns.active_id();
        let held = self.panels_held;
        self.holding_panels(|this| f(this, window, cx));
        // An agent's own opening is followed by its work, not settled here.
        if !held && self.conns.active_id() != was {
            self.settle_arrival(cx);
        }
    }

    fn show_saved_panels(&mut self, connection: Uuid, saved: SavedPanels, cx: &mut Context<Self>) {
        let saved = comes_back(saved, crate::agents::holder(connection, cx).is_some());
        self.sidebar_view = saved.view;
        if saved.view == SidebarView::Agent {
            self.agent_page_closed.remove(&connection);
            if saved.chosen {
                self.agent_chosen.insert(connection);
            }
        } else {
            self.agent_chosen.remove(&connection);
            if agent_ui::agent_worked_here(connection, cx) {
                self.agent_page_closed.insert(connection);
            }
        }
        self.show_sidebar = saved.sidebar;
        self.show_inspector = saved.details;
        cx.notify();
    }

    /// The tab in front: its kind, id and connection.
    pub(super) fn front_tab(&self, cx: &gpui_kit::App) -> Option<(Kind, EntityId, Uuid)> {
        let connection = self.conns.active_id()?;
        if let Some(terminal) = self.front_terminal() {
            return Some((Kind::Terminal, terminal.entity_id(), connection));
        }
        if let Some(schema) = self.front_schema() {
            return Some((Kind::Schema, schema.entity_id(), connection));
        }
        // The page takes the width, as the map does.
        if let Some(edit) = self.front_edit() {
            return Some((Kind::Schema, edit.entity_id(), connection));
        }
        let tab = self.conns.front_query()?;
        let kind = if tab.read(cx).is_table_tab() { Kind::Table } else { Kind::Query };
        Some((kind, tab.entity_id(), connection))
    }

    /// A tab came to the front: the user's doing unless an agent is moving
    /// the view or Jnana is restoring.
    pub(super) fn user_came(&mut self, cx: &mut Context<Self>) {
        if self.front_tab(cx).is_some_and(|(_, id, _)| self.panels.is_elsewhere(id)) {
            self.user_acted(cx);
        }
    }

    /// The user acts in the tab in front (chose it, clicked in it, ran).
    pub(super) fn user_acted(&mut self, cx: &mut Context<Self>) {
        if self.panels_held || self.restoring {
            return;
        }
        let Some((kind, id, connection)) = self.front_tab(cx) else { return };
        self.fresh_panels.remove(&connection);
        if let Some(panels) = self.panels.work(Who::User, kind, id) {
            self.open_panels(panels, connection, cx);
        }
    }

    /// An agent works in tab `tab`: nothing unless it is in front, and
    /// nothing while the user types (the agent's next step after a pause
    /// catches up).
    pub(super) fn agent_works(&mut self, tab: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        if crate::typing::user_typing(window, cx) {
            return;
        }
        let Some((kind, id, connection)) = self.front_tab(cx).filter(|(_, id, _)| *id == tab) else { return };
        if let Some(panels) = self.panels.work(Who::Agent, kind, id) {
            self.open_panels(panels, connection, cx);
        }
    }

    /// An agent acts on `connection` while the user types: the sidebar in
    /// view does not turn to the Agent page by itself (it does by default on
    /// a connection an agent worked on).
    pub(crate) fn keep_panels(&mut self, connection: Uuid, cx: &mut Context<Self>) {
        if self.conns.active_id() == Some(connection) && self.shown_sidebar_view(cx) != SidebarView::Agent {
            self.agent_page_closed.insert(connection);
        }
    }

    /// The user picked or hid a panel.
    pub(super) fn panels_chosen(&mut self, cx: &mut Context<Self>) {
        if let Some((_, id, connection)) = self.front_tab(cx) {
            // A panel picked for a fresh connection is its own from now; the
            // Connections panel is no connection's.
            if self.sidebar_view != SidebarView::Connections {
                self.fresh_panels.remove(&connection);
            }
            self.panels.chose(id);
        }
    }

    /// Runs `f` moving no panel: an agent bringing tabs forward, or the user
    /// going to a step from the Agent panel itself.
    pub(crate) fn holding_panels<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let was = std::mem::replace(&mut self.panels_held, true);
        let out = f(self);
        self.panels_held = was;
        out
    }

    /// Opens what a change asks for, without storing it as the user's layout
    /// and without moving the keyboard.
    fn open_panels(&mut self, panels: Panels, connection: Uuid, cx: &mut Context<Self>) {
        if let Some(view) = panels.sidebar {
            self.sidebar_view = view;
            if view == SidebarView::Agent {
                self.agent_page_closed.remove(&connection);
            } else {
                self.agent_chosen.remove(&connection);
                if agent_ui::agent_worked_here(connection, cx) {
                    self.agent_page_closed.insert(connection);
                }
            }
            self.show_sidebar = true;
        }
        if panels.inspector {
            self.show_inspector = true;
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_worker_and_kind_opens_its_panels() {
        let rows = [
            (Who::Agent, Kind::Table, Some(SidebarView::Agent), false),
            (Who::Agent, Kind::Query, Some(SidebarView::Agent), false),
            (Who::Agent, Kind::Terminal, Some(SidebarView::Agent), false),
            (Who::User, Kind::Table, Some(SidebarView::Database), true),
            (Who::User, Kind::Query, Some(SidebarView::Scripts), false),
            (Who::User, Kind::Terminal, None, false),
        ];
        for (who, kind, sidebar, inspector) in rows {
            assert_eq!(Following::default().work(who, kind, 1), Some(Panels { sidebar, inspector }), "{who:?} {kind:?}");
        }
    }

    #[test]
    fn only_a_change_of_worker_or_tab_opens_again() {
        let mut f = Following::default();
        assert!(f.work(Who::Agent, Kind::Query, 1).is_some());
        assert_eq!(f.work(Who::Agent, Kind::Query, 1), None, "the next step");
        assert!(f.work(Who::User, Kind::Query, 1).is_some(), "the user starts there");
        assert_eq!(f.work(Who::User, Kind::Query, 1), None, "the next click");
        assert!(f.work(Who::Agent, Kind::Query, 1).is_some(), "the agent again");
        assert!(f.work(Who::Agent, Kind::Table, 2).is_some(), "another tab");
    }

    #[test]
    fn the_users_choice_stands_until_the_tab_or_worker_changes() {
        let mut f = Following::default();
        f.work(Who::Agent, Kind::Table, 1);
        f.chose(1);
        assert_eq!(f.work(Who::Agent, Kind::Table, 1), None);
        assert!(f.work(Who::User, Kind::Table, 1).is_some());
        f.chose(1);
        assert_eq!(f.work(Who::User, Kind::Table, 1), None);
        assert!(f.work(Who::User, Kind::Query, 2).is_some());
    }

    #[test]
    fn a_connection_comes_back_as_left_and_the_agent_page_only_with_an_agent() {
        assert_eq!(fresh(false), SavedPanels { view: SidebarView::Database, sidebar: true, details: false, chosen: false });
        let left = SavedPanels { view: SidebarView::Scripts, sidebar: false, details: true, chosen: false };
        assert_eq!(comes_back(left, false), left);
        let agent = SavedPanels { view: SidebarView::Agent, ..left };
        assert_eq!(comes_back(agent, true), agent);
        assert_eq!(comes_back(agent, false).view, SidebarView::Database, "it only followed an agent");
        let chosen = SavedPanels { chosen: true, ..agent };
        assert_eq!(comes_back(chosen, false), chosen, "the user's own choice stays");
    }

    #[test]
    fn what_comes_back_stands_until_the_tab_or_worker_changes() {
        let mut f = Following::default();
        f.work(Who::Agent, Kind::Table, 1);
        f.restored(1);
        assert_eq!(f.work(Who::User, Kind::Table, 1), None, "the user's own choice");
        assert!(f.work(Who::Agent, Kind::Table, 1).is_some(), "another starts");
        f.restored(2);
        assert!(f.work(Who::User, Kind::Query, 3).is_some(), "another tab");
    }

    #[test]
    fn a_fresh_tab_is_followed_by_the_first_work_in_it() {
        let mut f = Following::default();
        f.settle(1);
        assert!(!f.is_elsewhere(1), "coming back to it is no action");
        assert!(f.work(Who::User, Kind::Query, 1).is_some());
    }

    #[test]
    fn the_connections_panel_is_no_connections_view() {
        assert_eq!(kept_view(SidebarView::Connections, Some(SidebarView::Scripts)), SidebarView::Scripts);
        assert_eq!(kept_view(SidebarView::Connections, None), SidebarView::Database);
        assert_eq!(kept_view(SidebarView::Agent, Some(SidebarView::Scripts)), SidebarView::Agent);
    }
}
