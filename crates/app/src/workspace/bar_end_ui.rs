//! Phase 21 (board PL f2, f3): the bar's right end, before Table details
//! and Preferences: the tab count, the tab list and ⋯.
//!
//! - The count: how many tabs the current connection has (scratch, query,
//!   terminal and history tabs), so an overflowing bar still says it.
//! - The tab list: "Find a tab on {connection}", then every tab of the
//!   connection with its kind icon and live mark (the front one checked),
//!   then "Recently closed" (what ⌘⇧T reopens, last closed first).
//! - ⋯: one menu for the tab in front, whatever its kind: Rename tab…,
//!   Duplicate tab, Copy SQL, Close other tabs, Close tabs to the right,
//!   Close tab. What doesn't apply to the front tab is disabled. Split and
//!   Pop out are not built (the user, slice 1).

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::{
    Anchor, AnyElement, App, Context, Entity, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div, px, rems,
};
use jnana_connections::ConnectionRegistry;
use jnana_query::QueryTab;
use jnana_ui::actions::{CloseTab, ReopenClosedTab};
use jnana_ui::{AppIcon, MarkKind, StateMark, TabKind};
use uuid::Uuid;

use super::menu_search::{self, matches};
use super::reopen_ui::Closed;
use super::{ShellCommand, Workspace};

/// A tab in the list, and how to bring it forward.
#[derive(Clone)]
enum Pick {
    Query(Entity<QueryTab>),
    Terminal(Entity<jnana_terminal::TerminalTab>),
    History(Entity<jnana_history::HistoryTab>),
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
        for (ix, q) in conn.all().enumerate() {
            let t = q.read(cx);
            let scratch = conn.is_scratch(q);
            let (icon, kind) = if scratch {
                (AppIcon::Scratch, TabKind::Scratch)
            } else if t.table_target().is_some() {
                (AppIcon::Table, TabKind::Table)
            } else if t.file_path().is_some() {
                (AppIcon::Scripts, TabKind::File)
            } else {
                (AppIcon::Query, TabKind::Query)
            };
            rows.push(ListRow {
                title: t.title(),
                icon,
                kind,
                front: ix == conn.front && other_front.is_none(),
                mark: t.is_running().then_some(MarkKind::Running),
                pick: Pick::Query(q.clone()),
            });
        }
        for term in self.terminals_of(conn.id) {
            let t = term.read(cx);
            let mark = if t.is_running() {
                Some(MarkKind::Running)
            } else if t.txn(cx).is_some() {
                Some(MarkKind::Uncommitted)
            } else {
                None
            };
            rows.push(ListRow {
                // As the bar names it ("Rover · Terminal 2"), so the
                // agent's name finds it.
                title: self.terminal_bar_title(&term, cx),
                icon: AppIcon::Terminal,
                kind: TabKind::Terminal,
                front: other_front == Some(term.entity_id().as_u64()),
                mark,
                pick: Pick::Terminal(term.clone()),
            });
        }
        for h in self.histories_of(conn.id) {
            rows.push(ListRow {
                title: h.read(cx).title(),
                icon: AppIcon::ResultHistory,
                kind: TabKind::History,
                front: other_front == Some(h.entity_id().as_u64()),
                mark: None,
                pick: Pick::History(h.clone()),
            });
        }
        rows
    }

    fn pick_tab(&mut self, pick: &Pick, window: &mut Window, cx: &mut Context<Self>) {
        match pick {
            Pick::Query(q) => {
                if let Some((_, ix)) = self.conns.locate(q) {
                    self.select_query_tab(ix, window, cx);
                }
            }
            Pick::Terminal(t) => self.select_terminal(t, window, cx),
            Pick::History(h) => self.select_history(h, window, cx),
        }
    }

    /// ⋯'s Close tabs to the right: the query tabs after the front one,
    /// each as its own close (a transaction or unsaved text still asks).
    fn close_tabs_to_right(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(front) = self.active_tab().cloned() else { return };
        let Some(conn) = self.conns.active() else { return };
        let right: Vec<Entity<QueryTab>> = conn.all().skip_while(|q| **q != front).skip(1).cloned().collect();
        for tab in right {
            log::info!("tab close asked: Close tabs to the right");
            self.request_close_query_tab(&tab, window, cx);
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
            Button::new("tab-list")
                .ghost()
                .small()
                .icon(Icon::new(gpui_kit::assets::IconName::List))
                .accessibility_label("Tab list")
                .tooltip("Tab list")
                .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, window, cx| {
                    let rem = window.rem_size();
                    let menu = menu.min_w(rem * 20.).max_h(rem * 30.).scrollable(true);
                    let ws = ws.clone();
                    let fill: menu_search::Fill = Rc::new(move |menu, search, query, _, cx| tab_list_menu(menu, search, query, &ws, cx));
                    menu_search::searchable(menu, placeholder.clone(), fill, window, cx)
                })
        };
        let more = Button::new("tab-more")
            .ghost()
            .small()
            .icon(Icon::new(AppIcon::More))
            .accessibility_label("More")
            .tooltip("More")
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, cx| pane_menu(menu, &ws, cx));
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
                    .child(jnana_ui::tab_kind_icon(r.icon, r.kind, true, cx).flex_none())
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
            let icon = match &c {
                Closed::Table { .. } => AppIcon::Table,
                Closed::File(_) => AppIcon::Scripts,
                Closed::Text(_) => AppIcon::Query,
            };
            let title = c.title();
            let entry = (connection, c);
            // Found again on the click: ⌘⇧T may have reopened another
            // since the list was built, moving the places after it.
            let item = PopupMenuItem::new(title).icon(Icon::new(icon)).on_click(move |_, window, cx| {
                let entry = entry.clone();
                _ = ws.update(cx, |ws, cx| ws.reopen_closed(&entry, window, cx));
            });
            // The last closed is what ⌘⇧T reopens: its key shows on it only.
            menu = menu.item(if Some(ix) == newest { item.action(Box::new(ReopenClosedTab)) } else { item });
        }
    }
    menu
}

/// ⋯ (board PL f3): one list for the tab in front, of any kind.
fn pane_menu(menu: PopupMenu, workspace: &WeakEntity<Workspace>, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let Some(ws) = workspace.upgrade() else { return menu };
    let (query_front, scratch, others, right) = {
        let w = ws.read(cx);
        let other_front = w.front_terminal().is_some() || w.front_history().is_some();
        let front = (!other_front).then(|| w.active_tab().cloned()).flatten();
        let scratch = front.as_ref().is_some_and(|t| w.is_scratch_tab(t));
        let (others, right) = match (w.conns.active(), &front) {
            (Some(conn), Some(front)) => {
                let others = conn.queries.iter().any(|q| q != front);
                let right = conn.all().skip_while(|q| *q != front).skip(1).count() > 0;
                (others, right)
            }
            _ => (false, false),
        };
        (front.is_some(), scratch, others, right)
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
    menu.item(command("Rename tab\u{2026}", ShellCommand::RenameTab).action(Box::new(jnana_ui::actions::RenameTab)).disabled(!query_front || scratch))
        .item(command("Duplicate tab", ShellCommand::DuplicateTab).disabled(!query_front))
        .item(command("Copy SQL", ShellCommand::CopySql).disabled(!query_front))
        .separator()
        .item(command("Close other tabs", ShellCommand::CloseOtherTabs).disabled(!query_front || !others))
        .item(to_right.disabled(!query_front || !right))
        .item(command("Close tab", ShellCommand::CloseTab).action(Box::new(CloseTab)).disabled(scratch))
}
