//! Which side panels follow who works in which tab (the user's rule): an
//! agent's step in any tab shows the Agent page of that connection; the
//! user in a table tab gets Database (the table revealed) and Table details,
//! in a query tab Scripts (the file revealed), and in a terminal tab both
//! panels stay. A panel follows a change of who works or of which tab is
//! worked in, never every click or step, so a panel the user picks or hides
//! stands until then. An automatic opening is never stored as the user's
//! layout.
//!
//! Not here: bringing the tab itself forward (`agent_ui.rs`, `workspace.rs`),
//! revealing the table or file in its panel (`sync_table_context`,
//! `sync_scripts`), or drawing the panels (`rail.rs`, `path_bar.rs`).

use gpui_kit::{Context, EntityId, Window};
use uuid::Uuid;

use super::{SidebarView, Workspace, agent_ui};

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

    /// `front` is in front with nobody's work there yet: the next work in it
    /// is a change.
    pub fn settle(&mut self, front: T) {
        self.at = Some((None, front));
    }
}

impl Workspace {
    /// At launch: with no connection restored (a first start, or none was
    /// open when Jnana was left) the sidebar opens on Connections, hidden
    /// last time or not. With one, the panels are as they were left, and the
    /// restored tab in front moves none until someone works in it.
    pub(super) fn start_panels(&mut self, cx: &mut Context<Self>) {
        if self.conns.tabs().is_empty() {
            self.sidebar_view = SidebarView::Connections;
            self.show_sidebar = true;
            self.connections_page.update(cx, |page, cx| page.refresh(cx));
        } else if let Some((_, id, _)) = self.front_tab(cx) {
            self.panels.settle(id);
        }
    }

    /// The tab in front: its kind, id and connection.
    pub(super) fn front_tab(&self, cx: &gpui_kit::App) -> Option<(Kind, EntityId, Uuid)> {
        let connection = self.conns.active_id()?;
        if let Some(terminal) = self.front_terminal() {
            return Some((Kind::Terminal, terminal.entity_id(), connection));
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
        if let Some((_, id, _)) = self.front_tab(cx) {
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
                self.agent_forced = false;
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
    fn a_restored_tab_is_followed_by_the_first_work_in_it() {
        let mut f = Following::default();
        f.settle(1);
        assert!(!f.is_elsewhere(1), "coming back to it is no action");
        assert!(f.work(Who::User, Kind::Table, 1).is_some());
    }
}
