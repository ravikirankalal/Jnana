//! What is under the query tab row: the path bar (connection / database /
//! schema, the editor tools, Show schema), the document body with the
//! inspector at its right edge, and what Open as query does.
//!
//! Not here: the title bar and the tab row (tab_chrome.rs), the tab's own
//! editor and output (jnana-query), the inspector's content (jnana-explorer).

use gpui_kit::base::ElementExt as _;

use super::side_panel::SidePanel;
use super::*;

impl Workspace {
    /// Where the tab in front runs its statements, read like a file path:
    /// connection / database / schema, and a table tab's table, the last
    /// part brightest; the schema opens a menu that switches the session's
    /// schema. The editor's tools (Format SQL, Word wrap, Find), then
    /// Cancel, Explain and Run sit at the row's right end.
    fn render_location(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tab = self.active_tab()?.clone();
        let id = tab.read(cx).connection(cx)?;
        let connections = ConnectionRegistry::global(cx).read(cx);
        let profile = connections.profile(id)?;
        let connected = connections.connection(id).is_some();
        let read_only: Option<SharedString> =
            profile.read_only.then(|| format!("{} is read-only: statements that write are refused.", profile.display_name()).into());
        // The tab's own query connection (the first open one until it runs).
        let key = tab.read(cx).session_key_or_primary(cx).unwrap_or(SessionKey::first(id));
        let current = connections.current_schema(key);
        let choices = SchemaMenu::choices(id, current.as_ref(), cx);
        // Run 8: a table or view tab shows the table's own location
        // ("Shop / shop / lab / cart_lines"), never its session's schema
        // (that session may be shared until the tab runs; it isn't switched).
        let target = tab.read(cx).table_target().map(|t| (t.schema().clone(), t.name().clone()));
        let shown_schema = target.as_ref().map(|(s, _)| s.clone()).or_else(|| current.clone());
        let mut parts: Vec<SharedString> = vec![profile.display_name().into()];
        // The database the sessions are on: one saved since applies when the
        // connection is opened again.
        let database = connections.opened_database(id).unwrap_or(&profile.database);
        let database_is_schema = shown_schema.as_ref().is_some_and(|s| s.eq_ignore_ascii_case(database));
        if !database.is_empty() && database != profile.display_name() && !database_is_schema {
            parts.push(database.to_string().into());
        }
        let theme = cx.theme().clone();
        let show_schema = target.is_none() && connected && (current.is_some() || !choices.is_empty());
        let table: Option<SharedString> = target.as_ref().map(|(_, name)| name.clone());
        // Why the schema picked here isn't the one shown.
        // Of the tab's own session alone, never another's.
        let own = tab.read(cx).own_session_key(cx);
        let schema_note = own.filter(|_| show_schema).and_then(|k| ConnectionRegistry::global(cx).read(cx).schema_note(k));
        let last = parts.len() - 1;
        let named = tab.read(cx).location_name().is_some();
        // Short of room the names are cut in turn: the connection first, then
        // what stands between, the last part last. Under 10 rem the editor's
        // tools go to a second line instead.
        let mut path = h_flex().flex_1().min_w(rems(10.)).overflow_hidden().gap_1().items_center();
        let slash = || div().flex_none().child("/");
        // A cut name keeps room for its "…" and says itself on the pointer.
        let name_part = |id: &'static str, name: SharedString, gives: f32| {
            let whole = name.clone();
            div()
                .id(id)
                .test_support()
                .aria_label(name.clone())
                .flex_shrink(gives)
                .map(|d| if name.chars().count() > 3 { d.min_w(rems(1.5)) } else { d.flex_none() })
                .truncate()
                .tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
                .child(name)
        };
        let follows = show_schema || table.is_some() || named;
        for (ix, part) in parts.into_iter().enumerate() {
            if ix > 0 {
                path = path.child(slash());
            }
            let brightest = ix == last && !follows;
            let (id, gives) = match ix {
                0 if last > 0 || follows => ("path-connection", 10_000.),
                0 => ("path-connection", 1.),
                _ => ("path-database", if follows { 100. } else { 1. }),
            };
            path = path.child(name_part(id, part, gives).when(brightest, |d| d.text_color(theme.foreground)));
        }
        if show_schema {
            let label: SharedString = current.clone().unwrap_or_else(|| "Schema".into());
            let workspace = cx.entity().downgrade();
            let hover = self.schema_hover.clone();
            let opened = tab.entity_id();
            path = path.child(slash()).child(
                Button::new("session-schema")
                    .flex_none()
                    .ghost()
                    .xsmall()
                    .label(label)
                    .dropdown_caret(true)
                    .accessibility_label("Schema for this session")
                    .dropdown_menu(move |menu, window, cx| {
                        let menu = menu.min_w(rems(16.25).to_pixels(window.rem_size()));
                        // On the front tab's own session: a tab without one
                        // attaches first, so another tab's session never changes.
                        let ws = workspace.clone();
                        let pick = Rc::new(move |name: SharedString, window: &mut Window, cx: &mut App| {
                            let front = ws.upgrade().and_then(|ws| ws.read(cx).front_query());
                            // Another tab came to the front while the menu
                            // was open: nothing is switched.
                            if let Some(tab) = front.filter(|t| t.entity_id() == opened && t.read(cx).connection(cx) == Some(key.connection)) {
                                tab.update(cx, |tab, cx| tab.set_schema(name, window, cx));
                            }
                            _ = ws.update(cx, |_, cx| cx.notify());
                        });
                        let menu = SchemaMenu::build(menu, key, current.clone(), &choices, &hover, pick);
                        // "Make this the default" (phase 11f): sets Opens in.
                        jnana_query::default_schema::menu_item(menu, key.connection, current.clone(), cx)
                    })
                    .on_open_change(jnana_ui::menu_open_tracker("the schema menu")),
            );
        }
        if let Some(table) = table {
            if let Some((schema, _)) = &target {
                // Not a button: a table tab's schema is its table's own.
                path = path.child(slash()).child(name_part("path-schema", schema.clone(), 100.));
            }
            path = path.child(slash()).child(name_part("path-table", table, 1.).text_color(theme.foreground));
        } else if let Some(name) = tab.read(cx).location_name() {
            // Phase 12: a query or scratch tab's query name (its only
            // statement's, else the one at the cursor), last and brightest.
            path = path.child(slash()).child(name_part("path-query", name, 1.).text_color(theme.foreground));
        } else if let Some(file) = scripts::tab_file(&tab, cx).filter(|_| !self.is_scratch_tab(&tab)) {
            // A script: its file name, the whole path on hover. Not a scratch
            // tab: its file is named by an id, and the row stays
            // `connection / database` (DESIGN.md, module sweep).
            let name: SharedString = file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default().into();
            let full: SharedString = file.display().to_string().into();
            path = path.child(slash()).child(
                div()
                    .id("path-file")
                    .test_support()
                    .aria_label(name.clone())
                    .min_w_0()
                    .truncate()
                    .text_color(theme.foreground)
                    .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
                    .child(name),
            );
        }
        let (wrap, finding) = {
            let tab = tab.read(cx);
            (tab.is_word_wrap(), tab.is_find_open(cx))
        };
        // Phase 22 (TT3): a table tab has no editor, so no editor tools or
        // Run file. Its row ends with what is about the table (phase 36): the
        // result's own commands stand on the result's tabs.
        let tools = if tab.read(cx).is_table_tab() {
            h_flex()
                .flex_none()
                .gap_1()
                .items_center()
                .child(
                    IconButton::in_bar("show-schema", AppIcon::SchemaMap, "Show schema")
                        .on_click(self.listener_for(ShellCommand::ShowSchema, cx)),
                )
        } else {
            self.render_editor_tools(wrap, finding, &theme, cx)
        };
        Some(
            h_flex()
                .id("path-bar")
                .test_support()
                .flex_none()
                // One line wherever it fits.
                .min_h(jnana_ui::BAR_HEIGHT)
                .flex_wrap()
                .justify_end()
                .pl_3()
                .pr_1p5()
                .gap_x_3()
                .items_center()
                .text_sm()
                .text_color(theme.muted_foreground)
                .border_b_1()
                .border_color(theme.border)
                .child(path)
                .children(schema_note.map(|said| {
                    let full = said.clone();
                    div()
                        .id("path-schema-note")
                        .test_support()
                        .aria_label(said.clone())
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(theme.danger)
                        .child(said)
                        .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
                }))
                // A quiet word for a read-only connection, the reason on hover.
                .children(read_only.map(|reason| {
                    div()
                        .id("path-read-only")
                        .test_support()
                        .aria_label("Read-only")
                        .flex_none()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("Read-only")
                        .tooltip(move |window, cx| Tooltip::new(reason.clone()).build(window, cx))
                }))
                .child(tools)
                .into_any_element(),
        )
    }

    /// Open as query (phase 22; the tab's and the bar end's menus, the
    /// palette): the table tab in front's table query in a
    /// new query tab on its connection, not run. A no-op unless a table tab
    /// is in front.
    pub fn open_as_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab().cloned() else { return };
        let (sql, connection) = {
            let tab = tab.read(cx);
            (tab.table_query_sql(), tab.connection(cx))
        };
        let (Some(sql), Some(connection)) = (sql, connection) else { return };
        self.open_sql_on(connection, sql.to_string(), false, window, cx);
    }

    /// A query tab's editor tools in the path row: Format SQL, Word wrap,
    /// Find, then the run commands.
    fn render_editor_tools(&self, wrap: bool, finding: bool, theme: &gpui_kit::component::Theme, cx: &mut Context<Self>) -> gpui_kit::Div {
        h_flex()
            .flex_none()
            .gap_0p5()
            .child(
                IconButton::new("format-sql", AppIcon::Format, "Format SQL")
                    .shortcut(Box::new(FormatSql), Some(QUERY_CONTEXT))
                    .on_click(self.listener_for(ShellCommand::FormatSql, cx)),
            )
            .child(
                IconButton::new("word-wrap", AppIcon::WordWrap, "Word wrap")
                    .pressed(wrap)
                    .tooltip(if wrap { "Stop wrapping long lines" } else { "Wrap long lines" })
                    .named("Word wrap")
                    .on_click(self.listener_for(ShellCommand::ToggleWordWrap, cx)),
            )
            .child(
                IconButton::new("find-in-sql", AppIcon::Find, "Find in SQL")
                    .pressed(finding)
                    .shortcut(Box::new(Search), Some("Input"))
                    .on_click(self.listener_for(ShellCommand::Find, cx)),
            )
            // 1px: the hairline divider between the editor's tools and the run commands.
            .child(div().flex_none().w(px(1.)).h(rems(1.)).mx_1().bg(theme.border))
            .child(self.render_run_commands(cx))
    }

    pub(super) fn render_documents(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let terminal = self.front_terminal();
        // A schema or Edit schema tab draws itself, its path row included.
        let schema = self.front_schema().map(gpui_kit::AnyView::from).or_else(|| self.front_edit().map(gpui_kit::AnyView::from));
        // "New connection…" from the palette: the start view over the tabs,
        // none of their bars (`start_page.rs`).
        if self.start_page_open() {
            return div().id("no-connection").test_support().size_full().child(self.start_view.clone()).into_any_element();
        }
        let body: AnyElement = match (self.conns.active(), self.active_tab()) {
            // No connection tab open (the first run too): the start view.
            (None, _) => div().id("no-connection").test_support().size_full().child(self.start_view.clone()).into_any_element(),
            // A terminal draws its own status header: no path bar above it.
            (Some(_), None) if terminal.is_some() => div().size_full().children(terminal).into_any_element(),
            // So does a schema tab, its path row included.
            (Some(_), None) if schema.is_some() => div().size_full().children(schema).into_any_element(),
            (Some(_), Some(tab)) => div().size_full().child(tab.clone()).into_any_element(),
            (Some(_), None) => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_3()
                .text_color(cx.theme().muted_foreground)
                .child("No open query tabs.")
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("empty-new-tab")
                                .small()
                                .label("New query tab")
                                .children(Kbd::binding_for_action(&NewTab, None, window).map(Kbd::outline))
                                .on_click(self.listener_for(ShellCommand::NewTab, cx)),
                        )
                        .child(
                            Button::new("empty-new-terminal")
                                .small()
                                .label("New terminal")
                                .children(Kbd::binding_for_action(&jnana_terminal::OpenTerminal, None, window).map(Kbd::outline))
                                .on_click(self.listener_for(ShellCommand::NewTerminal, cx)),
                        ),
                )
                .into_any_element(),
        };
        // Phase 21: the tabs are in the title bar (one bar).
        let Some(_) = self.conns.active() else {
            return v_flex().size_full().min_w_0().child(div().flex_1().min_h_0().child(body)).into_any_element();
        };
        // Under the query tab bar, all of it the front tab's: the path bar,
        // editor and output on the left, the inspector at the right edge
        // (its header in line with the path bar).
        let theme = cx.theme().clone();
        let rem = window.rem_size();
        // A tab's own content has its own width, under the same drag limits.
        let side_panel = self.side_panel(cx);
        let own = matches!(side_panel, SidePanel::Page(Some(_)));
        let layout = PaneLayout::global(cx);
        let panel_width = if own {
            layout.page_panel_width().unwrap_or(rems(26.).to_pixels(rem))
        } else {
            layout.inspector_width().unwrap_or(rems(21.25).to_pixels(rem))
        };
        let inspector_min = rems(17.5).to_pixels(rem);
        let mut inspector_max = rems(37.5).to_pixels(rem);
        // A tab's own panel leaves the tab its room (about 500 pt): it gives
        // way down to its least width, and where both don't fit it lies over
        // the tab until closed.
        let keep = rems(33.).to_pixels(rem);
        let covers = own && self.documents_width.is_some_and(|width| width < keep + inspector_min);
        if own && !covers {
            if let Some(width) = self.documents_width {
                inspector_max = inspector_max.min(width - keep);
            }
        }
        let panel_width = panel_width.min(inspector_max);
        let open = self.side_panel_open(cx);
        let restore_card = self.render_restore_card(window, cx);
        // Table details' last drawing is kept until it changes. Not while the
        // accessibility tree is read: gpui leaves a reused view's nodes out.
        let inspector = if window.is_a11y_active() {
            self.inspector.clone().into_any_element()
        } else {
            self.inspector.clone().cached(gpui_kit::StyleRefinement::default().size_full()).into_any_element()
        };
        // At the right edge: Table details, or what the tab brings instead.
        let side = match side_panel {
            SidePanel::Details => Some(inspector),
            SidePanel::Page(page) => page.map(|page| self.render_page_panel(page, cx)),
        };
        let side = side.map(|side| v_flex().size_full().bg(theme.sidebar).text_color(theme.sidebar_foreground).child(side));
        let (beside, over) = if covers { (None, side.filter(|_| open)) } else { (side, None) };
        let over = over.map(|side| {
            let width = self.documents_width.map_or(panel_width, |room| panel_width.min(room));
            div().absolute().top_0().right_0().bottom_0().w(width).border_l_1().border_color(theme.border).occlude().child(side)
        });
        let me = cx.entity();
        let main = v_flex()
            .relative()
            .size_full()
            .min_w_0()
            // A click in the tab is the user acting in it (the panels follow,
            // once the click has done its own work: nothing moves under it).
            .capture_any_mouse_up(cx.listener(|_, _, window, cx| {
                cx.defer_in(window, |this, _, cx| {
                    this.user_acted(cx);
                    this.save_split(cx);
                })
            }))
            // The split's edge is moved with the keys too.
            .on_key_up(cx.listener(|this, _, _, cx| this.save_split(cx)))
            .children(self.render_location(cx))
            .children(self.render_apply_notice(cx))
            .child(div().flex_1().min_h_0().child(body))
            .children(restore_card);
        v_flex()
            .size_full()
            .min_w_0()
            // Esc closes a panel that lies over the tab, once the tab has no
            // use of its own for it.
            .on_key_down(cx.listener(move |this, event: &gpui_kit::KeyDownEvent, window, cx| {
                if covers && open && event.keystroke.key == "escape" {
                    this.toggle_page_panel(window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_prepaint(move |bounds, _, cx| {
                let width = bounds.size.width;
                me.update(cx, |this, cx| {
                    if this.documents_width != Some(width) {
                        this.documents_width = Some(width);
                        cx.notify();
                    }
                });
            })
            .child(
                div().relative().flex_1().min_h_0().child(
                    // A split of its own, so neither content takes the
                    // other's width.
                    h_resizable(if own { "tab-split-page" } else { "tab-split" })
                        // Remember the width the user gives the panel.
                        .on_resize(move |state, _, cx| {
                            if let Some(width) = state.read(cx).sizes().get(1).copied() {
                                PaneLayout::update(cx, |layout| {
                                    if own {
                                        layout.set_page_panel_width(width)
                                    } else {
                                        layout.set_inspector_width(width)
                                    }
                                });
                            }
                        })
                        .child(resizable_panel().child(main))
                        .child(
                            resizable_panel()
                                .visible(open && !covers)
                                .size(panel_width)
                                .size_range(inspector_min..inspector_max.max(inspector_min))
                                .fixed()
                                .children(beside),
                        ),
                )
                .children(over),
            )
            .into_any_element()
    }
}
