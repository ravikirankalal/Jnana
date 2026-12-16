//! History tabs in the shell (phase 7, decision 7): a read-only tab per
//! (connection, query) in the connection's bar, in the order it opened
//! among the other tabs (bar_order).
//! "Show history" (⌘Y, a query tab, a terminal block, the palette, Recent)
//! opens one or brings the open one to the front. A history tab reads
//! History only, never the server, so it needs no session and never waits
//! for Connect.

use gpui_kit::component::button::Button;
use gpui_kit::component::tab::Tab;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::h_flex;
use gpui_kit::{
    App, AppContext as _, Context, Entity, EntityId, Focusable as _, InteractiveElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use jnana_connections::ConnectionRegistry;
use jnana_db::QueryKey;
use jnana_history::{HistoryTab, HistoryTabEvent};
use jnana_ui::AppIcon;
use uuid::Uuid;

use super::{Workspace, tab_close};
use crate::restore::SavedTab;

impl Workspace {
    /// Every history tab, on any connection, in the order they opened.
    pub fn history_tabs(&self) -> Vec<Entity<HistoryTab>> {
        self.histories.iter().map(|(_, t)| t.clone()).collect()
    }

    /// The history tabs of `connection`, in strip order.
    pub fn histories_of(&self, connection: Uuid) -> Vec<Entity<HistoryTab>> {
        self.histories.iter().filter(|(c, _)| *c == connection).map(|(_, t)| t.clone()).collect()
    }

    /// The history tab in front of the connection in front, if one is.
    pub fn front_history(&self) -> Option<Entity<HistoryTab>> {
        let id = self.conns.front_other()?;
        self.histories.iter().find(|(_, t)| t.entity_id().as_u64() == id).map(|(_, t)| t.clone())
    }

    fn find_history(&self, id: EntityId) -> Option<Entity<HistoryTab>> {
        self.histories.iter().find(|(_, t)| t.entity_id() == id).map(|(_, t)| t.clone())
    }

    /// The open history tab of query `key` on `connection`.
    fn history_of(&self, connection: Uuid, key: QueryKey, cx: &App) -> Option<Entity<HistoryTab>> {
        self.histories.iter().find(|(c, t)| *c == connection && t.read(cx).key() == key).map(|(_, t)| t.clone())
    }

    /// Opens the history tab of query `key` on `connection`, or brings the
    /// open one to the front (one tab per connection and query). `sql` is
    /// the statement as written, shown while History has no run of it. The
    /// connection's tab opens (or comes forward) first. The single entry
    /// point: query tabs, terminals, the palette and Recent all come here.
    pub fn show_history(
        &mut self,
        connection: Uuid,
        key: QueryKey,
        sql: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ConnectionRegistry::global(cx).read(cx).profile(connection).is_none() {
            return;
        }
        if self.conns.position(connection).is_none() {
            self.open_connection(connection, window, cx);
        } else {
            self.conns.activate(connection);
            self.bring_forward(connection, cx);
        }
        if let Some(tab) = self.history_of(connection, key, cx) {
            self.select_history(&tab, window, cx);
            return;
        }
        let tab = cx.new(|cx| HistoryTab::new(connection, key, window, cx));
        if let Some(sql) = sql.filter(|s| !s.trim().is_empty()) {
            tab.update(cx, |t, cx| t.set_sql(sql, cx));
        }
        self.add_history(connection, tab, true, window, cx);
    }

    /// Puts a history tab saved in session.txt back in `connection`'s strip,
    /// not in front.
    pub(super) fn restore_history(&mut self, connection: Uuid, key: QueryKey, sql: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.history_of(connection, key, cx).is_some() {
            return;
        }
        let tab = cx.new(|cx| HistoryTab::new(connection, key, window, cx));
        if !sql.trim().is_empty() {
            tab.update(cx, |t, cx| t.set_sql(sql, cx));
        }
        self.add_history(connection, tab, false, window, cx);
    }

    /// `connection`'s history tabs as session.txt keeps them: the query and
    /// its text.
    pub(super) fn saved_histories_of(&self, connection: Uuid, cx: &App) -> Vec<SavedTab> {
        self.histories_of(connection)
            .iter()
            .map(|t| {
                let t = t.read(cx);
                SavedTab::History { key: t.key(), sql: t.sql().to_string() }
            })
            .collect()
    }

    /// Puts history `tab` in `connection`'s strip, in front when `front`.
    fn add_history(&mut self, connection: Uuid, tab: Entity<HistoryTab>, front: bool, window: &mut Window, cx: &mut Context<Self>) {
        let subscription = cx.subscribe_in(&tab, window, |this, _, event: &HistoryTabEvent, window, cx| match event {
            HistoryTabEvent::TitleChanged => {
                this.persist_session(cx);
                cx.notify();
            }
            // Copies the SQL out: a new query tab holding it, not run.
            HistoryTabEvent::OpenInQueryTab { connection, sql } => {
                this.open_sql_on(*connection, sql.clone(), false, window, cx)
            }
        });
        self.history_subscriptions.insert(tab.entity_id(), subscription);
        self.histories.push((connection, tab.clone()));
        // After the bar's last tab, like any tab.
        self.place_in_bar(connection, tab.entity_id());
        if front {
            self.conns.show_other(connection, tab.entity_id().as_u64());
            self.focus_front(window, cx);
        }
        self.persist_session(cx);
        cx.notify();
    }

    /// Brings history `tab` (with its connection) to the front.
    pub(super) fn select_history(&mut self, tab: &Entity<HistoryTab>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.histories.iter().find(|(_, t)| t == tab).map(|(c, _)| *c) else { return };
        let switched = self.conns.active_id() != Some(connection);
        self.conns.show_other(connection, tab.entity_id().as_u64());
        if switched {
            self.bring_forward(connection, cx);
            self.persist_session(cx);
        }
        self.focus_front(window, cx);
        cx.notify();
    }

    /// Brings the tab with entity id `id` forward when it is a history tab;
    /// whether it was one.
    pub(super) fn show_history_tab(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(tab) = self.find_history(id) else { return false };
        self.select_history(&tab, window, cx);
        true
    }

    /// Closes history `tab` (⌘W, its close button). Nothing to ask: it
    /// changes nothing.
    pub fn close_history(&mut self, tab: &Entity<HistoryTab>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.histories.iter().position(|(_, t)| t == tab) else { return };
        // Build 12, lost tabs: every close says which tab went.
        log::info!("tab closed: Result history tab (close_history)");
        let next = self.next_front_after_close(tab.entity_id());
        self.histories.remove(ix);
        self.forget_in_bar(tab.entity_id());
        self.history_subscriptions.remove(&tab.entity_id());
        self.conns.clear_other(tab.entity_id().as_u64());
        self.nav.remove(tab.entity_id());
        // Its bar neighbour comes forward, whatever its kind.
        self.bring_forward_after_close(next, window, cx);
        self.persist_session(cx);
        self.focus_front(window, cx);
        cx.notify();
    }

    /// Closes the history tabs of `connection` (its tab closed, or its
    /// profile was deleted).
    pub(super) fn drop_histories(&mut self, connection: Uuid) {
        let tabs = self.histories_of(connection);
        self.histories.retain(|(c, _)| *c != connection);
        for tab in tabs {
            self.history_subscriptions.remove(&tab.entity_id());
            self.conns.clear_other(tab.entity_id().as_u64());
        }
    }

    /// Gives history `tab` (in front) the keyboard.
    pub(super) fn focus_history(&mut self, tab: &Entity<HistoryTab>, window: &mut Window, cx: &mut Context<Self>) {
        self.cursor = (1, 1);
        tab.focus_handle(cx).focus(window, cx);
    }

    /// The result history tabs of `connection` for its strip, after its
    /// terminals: the stacked-results mark, "Results · " and the query's
    /// first words ("Result history: " and its full text on hover), the
    /// close button.
    /// `line` is the selected tab's line colour (canvas 6.15 A).
    pub(super) fn render_history_tabs(&self, connection: Uuid, line: gpui_kit::Hsla, cx: &mut Context<Self>) -> Vec<Tab> {
        let front = self.conns.front_other();
        self.histories_of(connection)
            .into_iter()
            .map(|tab| {
                let (title, tip) = {
                    let t = tab.read(cx);
                    (t.title(), t.tooltip())
                };
                let group: SharedString = format!("history-tab-{}", tab.entity_id()).into();
                let is_front = front == Some(tab.entity_id().as_u64());
                let close = tab.clone();
                Tab::new()
                    .group(group.clone())
                    // 12px, as a child: the kit's own label is always text_sm.
                    .child(jnana_ui::tab_label(title.clone()))
                    // "Result history: " and the full SQL, as the tooltip.
                    .aria_label(tip.clone())
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    // Its kind icon in ink (decision 10), and an empty state
                    // slot so its title sits as the others' do.
                    .child(jnana_ui::tab_state_slot(None))
                    .prefix(jnana_ui::tab_prefix(jnana_ui::tab_kind_icon(AppIcon::ResultHistory, jnana_ui::TabKind::History, is_front, cx)))
                    .suffix(jnana_ui::tab_suffix(
                        h_flex().items_center().child(tab_close(
                            group,
                            is_front,
                            Button::new(("close-history", tab.entity_id().as_u64()))
                                .accessibility_label("Close result history")
                                .on_click(cx.listener(move |this, _, window, cx| this.close_history(&close, window, cx))),
                        )),
                        is_front.then_some(line),
                    ))
            })
            .collect()
    }
}
