//! "Close other tabs": keeps the tab in front, whatever its kind, and closes
//! the connection's others of every kind, asking first what closing each one
//! by one would ask (a change open, edits not committed, a save that fails,
//! unsaved text, an Edit schema draft). Cancel stops there.
//!
//! Not here: the menu items and the ⌘K entry that ask for it (tab_chrome.rs,
//! palette), how one tab of each kind closes (workspace.rs, files.rs,
//! terminal_ui.rs, schema_ui.rs, edit_ui.rs), Close tabs to the right
//! (bar_order.rs).

use gpui_kit::{Context, Entity, Window};
use jnana_query::QueryTab;
use uuid::Uuid;

use super::Workspace;
use super::bar_order::BarTab;
use super::files::closing_ends_transaction;
use super::terminal_ui::terminal_close_asks;
use crate::scripts;

impl Workspace {
    /// Closes every tab of the connection in front but the one in front.
    pub(super) fn close_other_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.conns.active_id() else { return };
        let mut others = self.bar_tabs(connection);
        let Some(front) = self.bar_front(connection, &others) else { return };
        let keep = others.remove(front);
        self.close_others(connection, keep, others, window, cx);
    }

    /// `closing` is fixed when the person asks: a tab opened while a question
    /// is up stays. Each answer comes back here, so nothing is taken as
    /// still true.
    fn close_others(&mut self, connection: Uuid, keep: BarTab, mut closing: Vec<BarTab>, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.bar_tabs(connection);
        if !open.contains(&keep) {
            return;
        }
        closing.retain(|t| open.contains(t));
        if self.ask_about_a_change(connection, &keep, &closing, window, cx) {
            return;
        }
        // Each whose save fails, one at a time.
        for q in queries(&closing) {
            let Some(reason) = q.update(cx, |t, cx| t.save_for_close(cx)) else { continue };
            self.bring_tab_forward(&BarTab::Query(q.clone()), window, cx);
            let close = q.clone();
            self.ask_over_failed_save(&q, &reason, window, cx, move |this, window, cx| {
                this.close_query_tab(&close, window, cx);
                this.close_others(connection, keep, closing, window, cx);
            });
            return;
        }
        let unsaved = queries(&closing).into_iter().filter(|q| scripts::needs_close_prompt(q, cx)).collect();
        self.close_others_after_unsaved(connection, keep, closing, unsaved, window, cx);
    }

    /// Asks about the first tab of `closing` with edits not committed or a
    /// change open on a session `keep` doesn't share, with that tab in front;
    /// whether it asked. The answer starts over; Cancel stops.
    fn ask_about_a_change(
        &mut self,
        connection: Uuid,
        keep: &BarTab,
        closing: &[BarTab],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let kept = match keep {
            BarTab::Query(q) => q.read(cx).session_key(cx),
            BarTab::Terminal(t) => t.read(cx).session_key(),
            BarTab::Schema(_) | BarTab::Edit(_) => None,
        };
        let this = cx.entity().downgrade();
        let (again_keep, again_closing) = (keep.clone(), closing.to_vec());
        let again = move |window: &mut Window, cx: &mut gpui_kit::App| {
            _ = this.update(cx, |this, cx| this.close_others(connection, again_keep, again_closing, window, cx));
        };
        for tab in closing {
            let key = match tab {
                BarTab::Query(q) => {
                    let let_go = q.read(cx).session_key(cx).is_some_and(|key| jnana_query::txn::is_let_go(key, cx));
                    if q.read(cx).has_unapplied_edits(cx) && !let_go {
                        self.bring_tab_forward(tab, window, cx);
                        q.update(cx, |t, cx| t.ask_before_closing(again, window, cx));
                        return true;
                    }
                    closing_ends_transaction(q, cx)
                }
                BarTab::Terminal(t) => terminal_close_asks(t, cx),
                BarTab::Schema(_) | BarTab::Edit(_) => None,
            };
            if let Some(key) = key.filter(|key| Some(*key) != kept) {
                self.bring_tab_forward(tab, window, cx);
                jnana_query::txn::guard(key, jnana_query::txn::GuardReason::CloseTab, window, cx, again);
                return true;
            }
        }
        false
    }

    /// Each tab with unsaved text asks (Save, Don't save, Cancel), as closing
    /// it alone does; then the tabs close.
    fn close_others_after_unsaved(
        &mut self,
        connection: Uuid,
        keep: BarTab,
        closing: Vec<BarTab>,
        mut unsaved: Vec<Entity<QueryTab>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A tab saved or closed meanwhile no longer asks.
        unsaved.retain(|q| self.conns.locate(q).is_some() && scripts::needs_close_prompt(q, cx));
        if unsaved.is_empty() {
            self.close_all_of(connection, keep, closing, window, cx);
            return;
        }
        let next = unsaved.remove(0);
        self.bring_tab_forward(&BarTab::Query(next.clone()), window, cx);
        self.unsaved_prompt(
            next,
            window,
            cx,
            Box::new(move |this, go_on, window, cx| {
                if go_on {
                    this.close_others_after_unsaved(connection, keep, closing, unsaved, window, cx);
                }
            }),
        );
    }

    fn close_all_of(&mut self, connection: Uuid, keep: BarTab, closing: Vec<BarTab>, window: &mut Window, cx: &mut Context<Self>) {
        // A change opened while the questions were up is asked about too.
        if self.ask_about_a_change(connection, &keep, &closing, window, cx) {
            return;
        }
        // The kept tab comes back in front first (a question showed others).
        self.bring_tab_forward(&keep, window, cx);
        let mut edits = Vec::new();
        // Each as its own close, so ⌘⇧T brings it back and an agent is told.
        for tab in closing {
            log::info!("tab close asked: Close other tabs");
            match tab {
                BarTab::Query(q) => self.close_query_tab(&q, window, cx),
                BarTab::Terminal(t) => self.close_terminal(&t, window, cx),
                BarTab::Schema(t) => self.close_schema(&t, window, cx),
                BarTab::Edit(t) => edits.push(t),
            }
        }
        // Last: one with a draft asks, and one being applied stays.
        self.close_edit_tabs_back_to(edits, Some(keep), window, cx);
    }

    /// `tab` in front, with its connection.
    pub(super) fn bring_tab_forward(&mut self, tab: &BarTab, window: &mut Window, cx: &mut Context<Self>) {
        match tab {
            BarTab::Query(q) => {
                self.conns.show_query(q);
                self.focus_front(window, cx);
                cx.notify();
            }
            BarTab::Terminal(t) => self.select_terminal(t, window, cx),
            BarTab::Schema(t) => self.select_schema(t, window, cx),
            BarTab::Edit(t) => self.select_edit(t, window, cx),
        }
    }
}

/// The query tabs among `tabs`.
fn queries(tabs: &[BarTab]) -> Vec<Entity<QueryTab>> {
    tabs.iter().filter_map(|t| if let BarTab::Query(q) = t { Some(q.clone()) } else { None }).collect()
}
