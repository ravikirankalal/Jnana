//! Phase 21 (board PL f2, f3): the bar's right end, before Table details
//! and Preferences: the tab count, the tab list and ⋯.
//!
//! - The count: how many tabs the current connection has (scratch, query,
//!   and terminal tabs), so an overflowing bar still says it.
//! - The tab list: "Find a tab on {connection}", then every tab of the
//!   connection with its kind icon and live mark (the front one checked),
//!   then "Recently closed" (what ⌘⇧T reopens, last closed first).
//! - ⋯: one menu for the tab in front, whatever its kind: Rename tab…,
//!   Duplicate tab, Copy SQL, Close other tabs, Close tabs to the right,
//!   Close tab. What doesn't apply to the front tab is disabled. Split and
//!   Pop out are not built (the user, slice 1).

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex};
use gpui_kit::{
    Anchor, AnyElement, App, Context, Entity, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div, px, rems,
};
use jnana_connections::ConnectionRegistry;
use jnana_query::{QueryTab, TableTarget};
use jnana_ui::actions::{CloseTab, ReopenClosedTab};
use jnana_ui::{AppIcon, IconButton, MarkKind, StateMark, TabKind};
use uuid::Uuid;

use super::bar_order::BarTab;
use super::menu_search::{self, matches};
use super::reopen_ui::Closed;
use super::tab_chrome::table_mark;
use super::{ShellCommand, Workspace};

/// A tab in the list, and how to bring it forward.
#[derive(Clone)]
enum Pick {
    Query(Entity<QueryTab>),
    Terminal(Entity<jnana_terminal::TerminalTab>),
    Schema(Entity<jnana_schema::SchemaTab>),
    Edit(Entity<jnana_schema::EditSchemaTab>),
}

#[derive(Clone)]
struct ListRow {
    title: SharedString,
    icon: AppIcon,
    kind: TabKind,
    front: bool,
    mark: Option<MarkKind>,
    pick: Pick,
}

impl Workspace {
    /// The current connection's tabs in bar order.
    fn bar_rows(&self, cx: &App) -> Vec<ListRow> {
        let Some(conn) = self.conns.active() else { return Vec::new() };
        let other_front = conn.other_front;
        let mut rows = Vec::new();
        let front_query = conn.front_query().cloned();
        // The scratch first, then every kind in the bar's one order.
        for tab in conn.scratch.iter().cloned().map(BarTab::Query).chain(self.bar_tabs(conn.id)) {
            let q = match tab {
                BarTab::Query(q) => q,
                BarTab::Terminal(term) => {
                    rows.push(self.terminal_row(&term, other_front, cx));
                    continue;
                }
                BarTab::Schema(schema) => {
                    rows.push(ListRow {
                        title: schema.read(cx).full_title(),
                        icon: AppIcon::SchemaMap,
                        kind: TabKind::Schema,
                        front: other_front == Some(schema.entity_id().as_u64()),
                        mark: None,
                        pick: Pick::Schema(schema.clone()),
                    });
                    continue;
                }
                BarTab::Edit(edit) => {
                    rows.push(ListRow {
                        title: edit.read(cx).full_title(),
                        icon: AppIcon::Write,
                        kind: TabKind::Schema,
                        front: other_front == Some(edit.entity_id().as_u64()),
                        mark: edit.read(cx).is_applying().then_some(MarkKind::Running),
                        pick: Pick::Edit(edit.clone()),
                    });
                    continue;
                }
            };
            let q = &q;
            let t = q.read(cx);
            let scratch = conn.is_scratch(q);
            let (icon, kind) = if scratch {
                (AppIcon::Scratch, TabKind::Scratch)
            } else if let Some(target) = t.home_target() {
                table_mark(conn.id, target, cx)
            } else if t.file_path().is_some() {
                (AppIcon::Scripts, TabKind::File)
            } else {
                (AppIcon::Query, TabKind::Query)
            };
            // Beside its schema tab, a table tab says which it is.
            let title = match t.home_target() {
                Some(target) if self.has_schema_tab(conn.id, target, cx) => format!("{}, rows", t.title()).into(),
                _ => t.title(),
            };
            rows.push(ListRow {
                title,
                icon,
                kind,
                front: front_query.as_ref() == Some(q),
                mark: t.is_running().then_some(MarkKind::Running),
                pick: Pick::Query(q.clone()),
            });
        }
        rows
    }

    /// A terminal's row in the tab list.
    fn terminal_row(&self, term: &Entity<jnana_terminal::TerminalTab>, other_front: Option<u64>, cx: &App) -> ListRow {
        let t = term.read(cx);
        let mark = if t.is_running() {
            Some(MarkKind::Running)
        } else if t.txn(cx).is_some() {
            Some(MarkKind::Uncommitted)
        } else {
            None
        };
        ListRow {
            // As the bar names it ("Rover · Terminal 2"), so the agent's
            // name finds it.
            title: self.terminal_bar_title(term, cx),
            icon: AppIcon::Terminal,
            kind: TabKind::Terminal,
            front: other_front == Some(term.entity_id().as_u64()),
            mark,
            pick: Pick::Terminal(term.clone()),
        }
    }

    fn pick_tab(&mut self, pick: &Pick, window: &mut Window, cx: &mut Context<Self>) {
        match pick {
            Pick::Query(q) => {
                if let Some((_, ix)) = self.conns.locate(q) {
                    self.select_query_tab(ix, window, cx);
                }
            }
            Pick::Terminal(t) => self.select_terminal(t, window, cx),
            Pick::Schema(t) => self.select_schema(t, window, cx),
            Pick::Edit(t) => self.select_edit(t, window, cx),
        }
    }

    /// ⋯'s Close tabs to the right: the query tabs after the front one,
    /// each as its own close (a transaction or unsaved text still asks).
    /// Every kind, in the bar's one order.
    fn close_tabs_to_right(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(front) = self.active_tab().cloned() else { return };
        let Some(id) = self.conns.active_id() else { return };
        // In the bar's order, every kind: what sits right of the front tab.
        let right = self.tabs_right_of(id, &front);
        // Edit schema tabs go last: one with a draft asks.
        let edits: Vec<_> = right.iter().filter_map(|t| if let BarTab::Edit(t) = t { Some(t.clone()) } else { None }).collect();
        for tab in right {
            log::info!("tab close asked: Close tabs to the right");
            match tab {
                BarTab::Query(q) => self.request_close_query_tab(&q, window, cx),
                BarTab::Terminal(t) => self.request_close_terminal(&t, window, cx),
                BarTab::Schema(t) => self.close_schema(&t, window, cx),
                BarTab::Edit(_) => {}
            }
        }
        self.close_edit_tabs(edits, window, cx);
    }

    /// The tabs right of query tab `front` in `connection`'s bar (all of
    /// them when it is the scratch tab).
    fn tabs_right_of(&self, connection: Uuid, front: &Entity<QueryTab>) -> Vec<BarTab> {
        let bar = self.bar_tabs(connection);
        match bar.iter().position(|t| matches!(t, BarTab::Query(q) if q == front)) {
            Some(ix) => bar[ix + 1..].to_vec(),
            None if self.conns.is_scratch(front) => bar,
            None => Vec::new(),
        }
    }

    /// The count, the tab list and ⋯ (board PL f2): nothing with no
    /// connection.
    pub(super) fn render_bar_end(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let conn = self.conns.active()?;
        let id = conn.id;
        let count = self.bar_rows(cx).len();
        let theme = cx.theme();
        let name = ConnectionRegistry::global(cx).read(cx).profile(id).map(|p| p.display_name()).unwrap_or_default();
        let ws = cx.entity().downgrade();
        let list = {
            let ws = ws.clone();
            let placeholder: SharedString = format!("Find a tab on {name}").into();
            IconButton::in_title_bar("tab-list", AppIcon::TabList, "Tab list")
                .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, window, cx| {
                    let rem = window.rem_size();
                    let menu = menu.min_w(rem * 20.).max_h(rem * 30.).scrollable(true);
                    let ws = ws.clone();
                    let fill: menu_search::Fill = Rc::new(move |menu, search, query, _, cx| tab_list_menu(menu, search, query, &ws, cx));
                    menu_search::searchable(menu, placeholder.clone(), fill, window, cx)
                })
                .on_menu_open_change({
                    let track = jnana_ui::menu_open_tracker("the tab list");
                    move |open, window, cx| track(&open, window, cx)
                })
        };
        let more = IconButton::in_title_bar("tab-more", AppIcon::More, "More")
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, cx| pane_menu(menu, &ws, cx))
            .on_menu_open_change({
                let track = jnana_ui::menu_open_tracker("the tab bar's More menu");
                move |open, window, cx| track(&open, window, cx)
            });
        Some(
            h_flex()
                .id("bar-end")
                .test_support()
                .flex_none()
                .items_center()
                .gap_0p5()
                .pl_2()
                // The count, faint, close to the list it opens.
                .child(
                    div()
                        .id("tab-count")
                        .test_support()
                        .aria_label(SharedString::from(if count == 1 { "1 tab".to_string() } else { format!("{count} tabs") }))
                        .text_xs()
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .text_color(theme.muted_foreground)
                        .mr(rems(-0.125))
                        .child(count.to_string()),
                )
                .child(list)
                .child(more)
                // The hairline before Table details and Preferences.
                .child(div().ml_1().w(px(1.)).h(rems(1.125)).bg(theme.border))
                .into_any_element(),
        )
    }
}

/// The tab list's rows for `query`: the connection's tabs, then Recently
/// closed.
fn tab_list_menu(
    menu: PopupMenu,
    search: &Entity<gpui_kit::component::input::InputState>,
    query: &str,
    ws: &WeakEntity<Workspace>,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let mut menu = menu.item(menu_search::search_field(search));
    let Some(workspace) = ws.upgrade() else { return menu };
    let (rows, closed, connection): (Vec<ListRow>, Vec<(usize, Closed)>, Option<Uuid>) = {
        let w = workspace.read(cx);
        let connection = w.conns.active_id();
        (w.bar_rows(cx), connection.map(|c| w.closed_on(c)).unwrap_or_default(), connection)
    };
    let Some(connection) = connection else { return menu };
    let rows: Vec<ListRow> = rows.into_iter().filter(|r| matches(&r.title, query)).collect();
    // What ⌘⇧T reopens: the last closed here, before the search filters.
    let newest = closed.first().map(|(ix, _)| *ix);
    let closed: Vec<(usize, Closed)> = closed.into_iter().filter(|(_, c)| matches(&c.title(), query)).collect();
    if rows.is_empty() && closed.is_empty() {
        return menu.item(PopupMenuItem::new(format!("No tab matches \u{201C}{query}\u{201D}")).disabled(true));
    }
    for row in rows {
        let ws = ws.clone();
        let pick = row.pick.clone();
        let shown = row.clone();
        menu = menu.item(
            PopupMenuItem::element(move |_, cx| {
                let r = &shown;
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap(rems(0.5))
                    .child(jnana_ui::tab_icon_box(jnana_ui::tab_kind_icon(r.icon, r.kind, true, cx)))
                    .child(div().flex_1().min_w_0().truncate().child(r.title.clone()))
                    .children(r.mark.map(|m| StateMark::new(m).tight()))
            })
            .checked(row.front)
            .on_click(move |_, window, cx| {
                _ = ws.update(cx, |ws, cx| ws.pick_tab(&pick, window, cx));
            }),
        );
    }
    if !closed.is_empty() {
        menu = menu.separator().label("Recently closed");
        for (ix, c) in closed {
            let ws = ws.clone();
            // The mark of the tab that comes back. A view is known from the
            // catalog as last read; unknown, it wears a table's.
            let (icon, kind) = match &c {
                Closed::Table { schema, name } => table_mark(connection, &TableTarget::new(schema.clone(), name.clone()), cx),
                Closed::Schema { .. } => (AppIcon::SchemaMap, TabKind::Schema),
                Closed::EditSchema { .. } => (AppIcon::Write, TabKind::Schema),
                Closed::File { .. } | Closed::Unsaved { .. } => (AppIcon::Scripts, TabKind::File),
                Closed::Text { .. } => (AppIcon::Query, TabKind::Query),
            };
            let title = SharedString::from(c.title());
            // What ⌘⇧T reopens: its key shows on the last closed only.
            let last = Some(ix) == newest;
            let entry = (connection, c);
            // Found again on the click: ⌘⇧T may have reopened another
            // since the list was built, moving the places after it.
            // Drawn as an open tab's row, so the icon keeps the tab's size
            // and the names one line; such a row draws its own key.
            let item = PopupMenuItem::element(move |window, cx| {
                let key = last.then(|| Kbd::binding_for_action(&ReopenClosedTab, None, window)).flatten();
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap(rems(0.5))
                    .child(jnana_ui::tab_icon_box(jnana_ui::tab_kind_icon(icon, kind, true, cx)))
                    .child(div().flex_1().min_w_0().truncate().child(title.clone()))
                    .children(key.map(|key| key.appearance(false).text_color(cx.theme().muted_foreground)))
            })
            .on_click(move |_, window, cx| {
                let entry = entry.clone();
                _ = ws.update(cx, |ws, cx| ws.reopen_closed(&entry, window, cx));
            });
            menu = menu.item(item);
        }
    }
    menu
}

/// ⋯ (board PL f3): one list for the tab in front, of any kind.
fn pane_menu(menu: PopupMenu, workspace: &WeakEntity<Workspace>, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let Some(ws) = workspace.upgrade() else { return menu };
    let (query_front, table_front, scratch, renames, others, right) = {
        let w = ws.read(cx);
        let other_front = w.front_terminal().is_some();
        let front = (!other_front).then(|| w.active_tab().cloned()).flatten();
        let scratch = front.as_ref().is_some_and(|t| w.is_scratch_tab(t));
        let renames = w.front_can_rename(cx);
        let table_front = front.as_ref().is_some_and(|t| t.read(cx).is_table_tab());
        let (others, right) = match (w.conns.active(), &front) {
            (Some(conn), Some(front)) => {
                let others = conn.queries.iter().any(|q| q != front) || !w.schemas_of(conn.id).is_empty() || !w.edits_of(conn.id).is_empty();
                let right = !w.tabs_right_of(conn.id, front).is_empty();
                (others, right)
            }
            _ => (false, false),
        };
        (front.is_some(), table_front, scratch, renames, others, right)
    };
    let command = |label: &'static str, command: ShellCommand| {
        let ws = workspace.clone();
        PopupMenuItem::new(label).on_click(move |_, window, cx| {
            _ = ws.update(cx, |ws, cx| ws.run_command(command, window, cx));
        })
    };
    let to_right = {
        let ws = workspace.clone();
        PopupMenuItem::new("Close tabs to the right").disabled(!right).on_click(move |_, window, cx| {
            _ = ws.update(cx, |ws, cx| ws.close_tabs_to_right(window, cx));
        })
    };
    // Phase 22: a table tab is never duplicated; Open as query takes the
    // place (its table query in a new query tab, not run).
    let second = if table_front {
        command("Open as query", ShellCommand::OpenAsQuery).icon(Icon::new(AppIcon::Query).text_color(jnana_ui::Accent::TabQuery.color(cx)))
    } else {
        command("Duplicate tab", ShellCommand::DuplicateTab).disabled(!query_front)
    };
    menu.item(command("Rename tab\u{2026}", ShellCommand::RenameTab).action(Box::new(jnana_ui::actions::RenameTab)).disabled(!renames))
        .item(second)
        .item(command("Copy SQL", ShellCommand::CopySql).disabled(!query_front))
        .separator()
        .item(command("Close other tabs", ShellCommand::CloseOtherTabs).disabled(!query_front || !others))
        .item(to_right.disabled(!query_front || !right))
        .item(command("Close tab", ShellCommand::CloseTab).action(Box::new(CloseTab)).disabled(scratch))
}
