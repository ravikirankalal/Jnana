//! The view rail at the window's left edge and the sidebar panel it
//! switches (Connections, Database, Scripts, Agent).
//!
//! Not here: choosing and remembering the shown view (the sidebar methods
//! in workspace.rs), the Agent page's own content (agent_ui.rs), the
//! panels' content (jnana-explorer, scripts).

use super::*;

impl Workspace {
    /// The view rail at the window's left edge: Database and Scripts.
    /// Clicking the view in front again hides the sidebar.
    pub(super) fn render_rail(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let shown = self.shown_sidebar_view(cx);
        // With the panel hidden (⌘B), the rail keeps the connection's engine
        // mark under Jnana's, its state dot overlapping (decision 15); a
        // click opens the header as a popover.
        let connection_mark = if self.show_sidebar { None } else { self.render_rail_connection(cx) };
        // Phase 21 (decision 12): 18px icons in 36px buttons, on the rail's
        // centre line.
        let button = |id: &'static str, icon: AppIcon, label: &'static str, view: SidebarView, action: Box<dyn gpui_kit::Action>| {
            let selected = self.show_sidebar && shown == view;
            IconButton::in_rail(id, icon, label)
                .pressed(selected)
                .shortcut(action, None)
                .on_click(cx.listener(move |this, _, _, cx| this.rail_click(view, cx)))
        };
        // About Jnana first in the rail (board "rail-mark", Top): the brand
        // glyph at 28px, every line as wide as a row gap, full strength.
        let mark = jnana_ui::BrandMark::new("brand-mark-glyph", px(28.)).lines(jnana_ui::MarkLines::Wide);
        let about = IconButton::brand_in_rail("brand-mark", "About Jnana", mark).on_click(|_, window, cx| crate::preferences::open_about(window, cx));
        v_flex()
            .id("sidebar-rail")
            .test_support()
            .flex_none()
            .w(jnana_ui::RAIL_WIDTH)
            .h_full()
            .items_center()
            .gap_1()
            .pt(rems(0.375))
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            .child(about)
            .children(connection_mark)
            .child(button("rail-connections", AppIcon::Connections, "Connections", SidebarView::Connections, Box::new(ShowConnectionsView)))
            .child(button("rail-database", AppIcon::Database, "Database", SidebarView::Database, Box::new(ShowDatabaseView)))
            .child(button("rail-scripts", AppIcon::Scripts, "Scripts", SidebarView::Scripts, Box::new(ShowScriptsView)))
            // The Agent page: once an agent has connected this run, on every
            // connection, for the rest of the run (board AG); before that,
            // while ⌘⇧A shows its empty state (AGL5).
            .when(self.agent_panel_here(cx), |d| {
                let selected = self.show_sidebar && shown == SidebarView::Agent;
                // Blue while an agent is connected, like the status bar's line.
                let connected = crate::agents::any_connected(cx);
                d.child(
                    IconButton::in_rail("rail-agent", AppIcon::Agent, "Agent")
                        .when(connected, |b| b.tone(jnana_ui::Tone::Agent))
                        .pressed(selected)
                        .on_click(cx.listener(|this, _, _, cx| this.rail_click(SidebarView::Agent, cx))),
                )
            })
            .into_any_element()
    }

    /// The sidebar panel. The Database view's header (its name, the
    /// connection, Refresh) sits over the schema tree; the Scripts view draws
    /// its own (with Add folder).
    pub(super) fn render_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let view = self.shown_sidebar_view(cx);
        if view == SidebarView::Agent
            && let Some(connection) = self.conns.active_id().filter(|_| self.agent_panel_here(cx))
        {
            return self.render_agent_page(connection, cx);
        }
        if view == SidebarView::Connections {
            // The page shows which connections have tabs, in tab order.
            let active = self.conns.active_id();
            let open: Vec<jnana_explorer::OpenConnection> = self
                .conns
                .tabs()
                .iter()
                .map(|t| jnana_explorer::OpenConnection { id: t.id, tabs: 1 + t.all().count(), current: Some(t.id) == active })
                .collect();
            self.connections_page.update(cx, |page, cx| page.set_open(open, cx));
            return v_flex()
                .size_full()
                .bg(theme.sidebar)
                .text_color(theme.sidebar_foreground)
                .child(self.connections_page.clone())
                .into_any_element();
        }
        if view == SidebarView::Scripts {
            return v_flex()
                .size_full()
                .bg(theme.sidebar)
                .text_color(theme.sidebar_foreground)
                .child(self.scripts_view.clone())
                .into_any_element();
        }
        // Phase 21b: the explorer draws its own PanelBar ("Database", Filter,
        // Group and sort, Refresh); the connection header above names the
        // connection and its state.
        v_flex()
            .size_full()
            .bg(theme.sidebar)
            .text_color(theme.sidebar_foreground)
            .child(div().flex_1().min_h_0().child(self.explorer.clone()))
            .into_any_element()
    }
}
