//! The tab list (phase 21, board PL f2; its place from board
//! `tabs-from-panel`): the button before the first tab, at the left panel's
//! line, and its menu: "Find a tab on {connection}", then every tab of the
//! connection with its kind icon and live mark (the front one checked), then
//! "Recently closed" (what ⌘⇧T reopens, last closed first). The button's
//! words say how many tabs there are.
//!
//! Not here: where the button stands (`jnana_ui::system::BarStart`,
//! tab_chrome.rs), each tab's own menu (tab_chrome.rs), Close tabs to the
//! right (bar_order.rs).

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::{
    Anchor, App, Context, Entity, InteractiveElement as _, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    WeakEntity, Window, div, rems,
};
use jnana_connections::ConnectionRegistry;
use jnana_query::{QueryTab, TableTarget};
use jnana_ui::actions::ReopenClosedTab;
use jnana_ui::{AppIcon, IconButton, MarkKind, StateMark, TabKind};
use uuid::Uuid;

use super::Workspace;
use super::bar_order::BarTab;
use super::menu_search::{self, matches};
use super::reopen_ui::Closed;
use super::tab_chrome::table_mark;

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
        // Every kind in the bar's one order.
        for tab in self.bar_tabs(conn.id) {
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
            let (icon, kind) = if let Some(target) = t.home_target() {
                table_mark(conn.id, target, cx)
            } else if t.file_path().is_some() {
                (AppIcon::Scripts, TabKind::File)
            } else {
                (AppIcon::Query, TabKind::Query)
            };
            // Beside its schema tab, a table tab says which it is.
            let named = self.query_tab_title(conn.id, q, cx);
            let title = match t.home_target() {
                Some(target) if self.has_schema_tab(conn.id, target, cx) => format!("{named}, rows").into(),
                _ => named,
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

    /// The button before the first tab; none with no connection.
    pub(super) fn tab_list_button(&self, cx: &mut Context<Self>) -> Option<IconButton> {
        let id = self.conns.active()?.id;
        let said: SharedString = match self.bar_rows(cx).len() {
            0 => "Tab list · no tab open".into(),
            1 => "Tab list · 1 tab".into(),
            count => format!("Tab list · {count} tabs").into(),
        };
        let name = ConnectionRegistry::global(cx).read(cx).profile(id).map(|p| p.display_name()).unwrap_or_default();
        let placeholder: SharedString = format!("Find a tab on {name}").into();
        let ws = cx.entity().downgrade();
        Some(
            IconButton::in_title_bar("tab-list", AppIcon::TabList, "Tab list")
                .tooltip(said)
                .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, window, cx| {
                    let rem = window.rem_size();
                    let menu = menu.min_w(rem * 20.).max_h(rem * 30.).scrollable(true);
                    let ws = ws.clone();
                    let fill: menu_search::Fill = Rc::new(move |menu, search, query, _, cx| tab_list_menu(menu, search, query, &ws, cx));
                    menu_search::searchable(menu, placeholder.clone(), fill, window, cx)
                })
                .on_menu_open_change({
                    let track = jnana_ui::menu_open_tracker("the tab list");
                    move |open, window, cx| track(&open, window, cx)
                }),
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
    for (ix, row) in rows.into_iter().enumerate() {
        let ws = ws.clone();
        let pick = row.pick.clone();
        let shown = row.clone();
        menu = menu.item(
            PopupMenuItem::element(move |_, cx| {
                let r = &shown;
                jnana_ui::system::named_in_menu(h_flex().id(SharedString::from(format!("tab-list-row-{ix}"))), r.title.clone())
                    .test_support()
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
                jnana_ui::system::named_in_menu(h_flex().id(SharedString::from(format!("tab-list-closed-{ix}"))), title.clone())
                    .test_support()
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
