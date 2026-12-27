//! The view rail at the window's left edge and the sidebar panel it
//! switches (Connections, Database, Scripts, Agent).
//!
//! Not here: choosing and remembering the shown view (the sidebar methods
//! in workspace.rs), the Agent page's own content (agent_ui.rs), the
//! panels' content (jnana-explorer, scripts).

use super::*;

/// What moves the rail's mark. Most statements end in milliseconds, so it
/// moves in whole turns, not only while one is in flight.
#[derive(Default)]
pub(super) struct RailMark {
    /// Whether a query was in flight when last looked.
    running: Cell<bool>,
    /// The turn going on, until it is over and nothing asks for another.
    turn: Option<gpui_kit::Task<()>>,
    /// A statement started during this turn: one more after it.
    again: bool,
}

impl Workspace {
    /// Whether any tab's statement is at a server now, the user's or an
    /// agent's, on any connection, or a commit or rollback is. Background
    /// schema and catalog reads are not statements of a tab.
    fn query_in_flight(&self, cx: &App) -> bool {
        self.all_query_tabs().iter().any(|t| t.read(cx).statement_in_flight(cx))
            || self.terminals.iter().any(|(_, t)| t.read(cx).statement_in_flight())
            || jnana_query::txn::Transactions::global(cx).read(cx).any_busy()
    }

    /// Redraws when the rail's mark no longer says what is so: a tab out of
    /// sight starts or ends a statement without redrawing anything itself. A
    /// statement that starts gives the mark a whole turn, however soon it
    /// ends; one that starts during a turn, the next.
    pub(super) fn sync_rail_mark(&mut self, cx: &mut Context<Self>) {
        let running = self.query_in_flight(cx);
        if self.rail_mark.running.replace(running) == running {
            return;
        }
        cx.notify();
        if !running {
            return;
        }
        if self.rail_mark.turn.is_some() {
            self.rail_mark.again = true;
            return;
        }
        self.rail_mark.turn = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(jnana_ui::LOADING_TURN).await;
                let goes_on = this.update(cx, |this, cx| {
                    let goes_on = std::mem::take(&mut this.rail_mark.again) || this.query_in_flight(cx);
                    if !goes_on {
                        this.rail_mark.turn = None;
                        cx.notify();
                    }
                    goes_on
                });
                if !matches!(goes_on, Ok(true)) {
                    break;
                }
            }
        }));
    }

    /// The view rail at the window's left edge: Database and Scripts.
    /// Clicking the view in front again hides the sidebar.
    pub(super) fn render_rail(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let shown = self.drawn_sidebar_view(cx);
        let visible = self.sidebar_drawn();
        // With the panel hidden (⌘B), the rail keeps the connection's engine
        // mark over the views, its state dot overlapping (decision 15); a
        // click opens the header as a popover.
        let connection_mark = if visible { None } else { self.render_rail_connection(cx) };
        // Phase 21 (decision 12): icons (`RAIL_ICON`) in 36px buttons, on the
        // rail's centre line.
        let button = |id: &'static str, icon: AppIcon, label: &'static str, view: SidebarView, action: Box<dyn gpui_kit::Action>| {
            let selected = visible && shown == view;
            IconButton::in_rail(id, icon, label)
                .pressed(selected)
                .shortcut(action, None)
                .on_click(cx.listener(move |this, _, _, cx| this.rail_click(view, cx)))
        };
        // About Jnana at the rail's foot (board "rail-mark", Soft): the brand
        // glyph at 28px, three equal faces, its ink and blue eased. A query
        // sends the blue part round (board "running-mark"), in whole turns;
        // still with reduced motion. The name says "running" only while one is.
        let running = self.query_in_flight(cx);
        if !running {
            // A tab closed with its statement tells nobody.
            self.rail_mark.running.set(false);
        }
        let moving = running || self.rail_mark.turn.is_some();
        let mark = jnana_ui::BrandMark::new("brand-mark-glyph", px(28.)).lines(jnana_ui::MarkLines::Even).shade(jnana_ui::MarkShade::Soft);
        let mark = if moving && !cx.reduce_motion() { mark.loading() } else { mark };
        let label = if running { "About Jnana: a query is running" } else { "About Jnana" };
        let about = IconButton::brand_in_rail("brand-mark", label, mark).on_click(|_, window, cx| crate::preferences::open_about(window, cx));
        v_flex()
            .id("sidebar-rail")
            .test_support()
            .flex_none()
            .w(jnana_ui::RAIL_WIDTH)
            .h_full()
            .items_center()
            .gap_1()
            .py(rems(0.375))
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            .children(connection_mark)
            .child(button("rail-connections", AppIcon::Connections, "Connections", SidebarView::Connections, Box::new(ShowConnectionsView)))
            .child(button("rail-database", AppIcon::Database, "Database", SidebarView::Database, Box::new(ShowDatabaseView)))
            .child(button("rail-scripts", AppIcon::Scripts, "Scripts", SidebarView::Scripts, Box::new(ShowScriptsView)))
            // The Agent page: once an agent has connected this run, on every
            // connection, for the rest of the run (board AG); before that,
            // while ⌘⇧A shows its empty state (AGL5).
            .when(self.agent_panel_here(cx), |d| {
                let selected = visible && shown == SidebarView::Agent;
                // Blue while an agent is connected, like the status bar's line.
                let connected = crate::agents::any_connected(cx);
                d.child(
                    IconButton::in_rail("rail-agent", AppIcon::Agent, "Agent")
                        .when(connected, |b| b.tone(jnana_ui::Tone::Agent))
                        .pressed(selected)
                        .on_click(cx.listener(|this, _, _, cx| this.rail_click(SidebarView::Agent, cx))),
                )
            })
            .child(div().flex_1())
            .child(about)
            .into_any_element()
    }

    /// The sidebar panel. The Database view's header (its name, the
    /// connection, Refresh) sits over the schema tree; the Scripts view draws
    /// its own (with Add folder).
    pub(super) fn render_sidebar(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let view = self.drawn_sidebar_view(cx);
        if view == SidebarView::Agent
            && let Some(connection) = self.conns.active_id().filter(|_| self.agent_panel_here(cx))
        {
            return self.render_agent_page(connection, cx);
        }
        if view == SidebarView::Connections {
            // The page shows which connections have tabs, in tab order.
            // Behind the first page none is "this tab".
            let active = self.conns.active_id().filter(|_| !self.start_page_open());
            let open: Vec<jnana_explorer::OpenConnection> = self
                .conns
                .tabs()
                .iter()
                .map(|t| jnana_explorer::OpenConnection { id: t.id, tabs: 1 + t.all().count(), current: Some(t.id) == active })
                .collect();
            // Sooner than the header: its rows share the width with a state
            // column and a ✕, and "Payroll Production" needs 250 px.
            let narrow = jnana_ui::PaneLayout::global(cx).sidebar_width().is_some_and(|w| w < px(264.));
            let stale = self.connections_page.update(cx, |page, cx| {
                page.set_open(open, cx);
                page.set_narrow(narrow, cx);
                page.take_stale()
            });
            // The panel's last drawing is kept until the panel itself changes,
            // so a key typed elsewhere builds no row of it. A kept drawing
            // adds nothing to the accessibility tree (gpui 0.3.14), so while
            // that is read the panel is drawn every time.
            let panel = if stale || window.is_a11y_active() {
                self.connections_page.clone().into_any_element()
            } else {
                self.connections_page.clone().cached(gpui_kit::StyleRefinement::default().size_full()).into_any_element()
            };
            return v_flex()
                .size_full()
                .bg(theme.sidebar)
                .text_color(theme.sidebar_foreground)
                .child(panel)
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
        // Its last drawing is kept until it changes, as the Connections
        // page's: a frame for something else in the window lays out no row.
        let explorer = if window.is_a11y_active() {
            self.explorer.clone().into_any_element()
        } else {
            self.explorer.clone().cached(gpui_kit::StyleRefinement::default().size_full()).into_any_element()
        };
        v_flex()
            .size_full()
            .bg(theme.sidebar)
            .text_color(theme.sidebar_foreground)
            .child(div().flex_1().min_h_0().child(explorer))
            .into_any_element()
    }
}
