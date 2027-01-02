//! "Close other tabs" and "Close tabs to the right": closes several tabs of
//! the connection at once, keeping the tab in front, whatever its kind. First
//! one question where something would stop, then what closing each one by one
//! would ask (a COMMIT under way, edits not committed, a change open, a save
//! that fails, unsaved text, an Edit schema draft). Cancel stops there.
//!
//! Not here: the menu items and the ⌘K entry that ask for it (tab_chrome.rs,
//! palette), the question's dialog (disconnect_ui.rs), how one tab of each
//! kind closes (workspace.rs, files.rs, terminal_ui.rs, schema_ui.rs,
//! edit_ui.rs).

use gpui_kit::{Context, Entity, EntityId, Window};
use jnana_query::QueryTab;
use jnana_ui::system::MarkKind;
use uuid::Uuid;

use super::Workspace;
use super::bar_order::BarTab;
use super::disconnect_ui::Stop;
use super::files::closing_ends_transaction;
use super::terminal_ui::terminal_close_asks;
use crate::scripts;

/// Several tabs on their way out.
#[derive(Clone)]
struct Closing {
    connection: Uuid,
    /// The tab in front, which stays.
    keep: BarTab,
    tabs: Vec<BarTab>,
    /// The stop question's title, and what the person has agreed to stop.
    title: String,
    agreed: Vec<Stop>,
}

impl Workspace {
    /// Closes every tab of the connection in front but the one in front.
    pub(super) fn close_other_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.conns.active_id() else { return };
        let mut others = self.bar_tabs(connection);
        let Some(front) = self.bar_front(connection, &others) else { return };
        let keep = others.remove(front);
        let title = match others.len() {
            0 => return,
            1 => "Close 1 other tab?".to_string(),
            n => format!("Close {n} other tabs?"),
        };
        self.close_several(Closing { connection, keep, tabs: others, title, agreed: Vec::new() }, window, cx);
    }

    /// A tab's menu, "Close tabs to the right": the tabs after tab `id`, the
    /// one in front.
    pub(super) fn close_tabs_right_of(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.conns.active_id() else { return };
        let Some(keep) = self.bar_tabs(connection).into_iter().find(|t| t.entity_id() == id) else { return };
        let right = self.tabs_right_of(connection, id);
        let title = match right.len() {
            0 => return,
            1 => "Close 1 tab to the right?".to_string(),
            n => format!("Close {n} tabs to the right?"),
        };
        self.close_several(Closing { connection, keep, tabs: right, title, agreed: Vec::new() }, window, cx);
    }

    /// Asks once where closing them would stop something, then asks tab by
    /// tab and closes them.
    fn close_several(&mut self, closing: Closing, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ask_about_stops(&closing, Self::close_others, window, cx) {
            self.close_others(closing, window, cx);
        }
    }

    /// Asks where something would stop that the person hasn't agreed to yet,
    /// then goes on at `then`; whether it asked.
    fn ask_about_stops(
        &mut self,
        closing: &Closing,
        then: fn(&mut Self, Closing, &mut Window, &mut Context<Self>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let again = closing.clone();
        self.ask_before_stopping(closing.connection, &closing.tabs, &closing.agreed, &closing.title, window, cx, move |this, agreed, window, cx| {
            then(this, Closing { agreed, ..again.clone() }, window, cx)
        })
    }

    /// The tabs are fixed when the person asks: one opened while a question
    /// is up stays. Each answer comes back here, so nothing is taken as
    /// still true.
    fn close_others(&mut self, mut closing: Closing, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.bar_tabs(closing.connection);
        if !open.contains(&closing.keep) {
            return;
        }
        closing.tabs.retain(|t| open.contains(t));
        if self.ask_about_a_change(&closing, window, cx) {
            return;
        }
        // Each whose save fails, one at a time.
        for q in queries(&closing.tabs) {
            // Already answered in the first question: it closes, and ⌘⇧T
            // has its text.
            if closing.agreed.contains(&(q.entity_id(), MarkKind::Failed)) {
                continue;
            }
            let Some(reason) = q.update(cx, |t, cx| t.save_for_close(cx)) else { continue };
            self.bring_tab_forward(&BarTab::Query(q.clone()), window, cx);
            let close = q.clone();
            self.ask_over_failed_save(&q, &reason, window, cx, move |this, window, cx| {
                this.close_query_tab(&close, window, cx);
                this.close_others(closing, window, cx);
            });
            return;
        }
        let unsaved = queries(&closing.tabs).into_iter().filter(|q| scripts::needs_close_prompt(q, cx)).collect();
        self.close_others_after_unsaved(closing, unsaved, window, cx);
    }

    /// Asks about the first tab of `closing` with a COMMIT under way, edits
    /// not committed or a change open on a session `keep` doesn't share, with
    /// that tab in front; whether it asked. The answer starts over; Cancel stops.
    fn ask_about_a_change(&mut self, closing: &Closing, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let kept = match &closing.keep {
            BarTab::Query(q) => q.read(cx).session_key(cx),
            BarTab::Terminal(t) => t.read(cx).session_key(),
            BarTab::Schema(_) | BarTab::Edit(_) => None,
        };
        let this = cx.entity().downgrade();
        let resume = closing.clone();
        let again = move |window: &mut Window, cx: &mut gpui_kit::App| {
            _ = this.update(cx, |this, cx| this.close_others(resume, window, cx));
        };
        for tab in &closing.tabs {
            let key = match tab {
                BarTab::Query(q) => {
                    let own = q.read(cx).session_key(cx);
                    let let_go = own.is_some_and(|key| jnana_query::txn::is_let_go(key, cx));
                    // It can't be taken back: asked first, with no Roll back.
                    let committing = own.filter(|key| !let_go && jnana_query::txn::commit_under_way(*key, cx));
                    if committing.is_none() && q.read(cx).has_unapplied_edits(cx) && !let_go {
                        self.bring_tab_forward(tab, window, cx);
                        q.update(cx, |t, cx| t.ask_before_closing(again, window, cx));
                        return true;
                    }
                    committing.or_else(|| closing_ends_transaction(q, cx))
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
    fn close_others_after_unsaved(&mut self, closing: Closing, mut unsaved: Vec<Entity<QueryTab>>, window: &mut Window, cx: &mut Context<Self>) {
        // A tab saved or closed meanwhile no longer asks.
        unsaved.retain(|q| self.conns.locate(q).is_some() && scripts::needs_close_prompt(q, cx));
        if unsaved.is_empty() {
            self.close_all_of(closing, window, cx);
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
                    this.close_others_after_unsaved(closing, unsaved, window, cx);
                }
            }),
        );
    }

    fn close_all_of(&mut self, closing: Closing, window: &mut Window, cx: &mut Context<Self>) {
        // A change opened, or a statement started, while the questions were
        // up is asked about too.
        if self.ask_about_a_change(&closing, window, cx) || self.ask_about_stops(&closing, Self::close_all_of, window, cx) {
            return;
        }
        let keep = closing.keep;
        // The kept tab comes back in front first (a question showed others).
        self.bring_tab_forward(&keep, window, cx);
        let mut edits = Vec::new();
        // Each as its own close, so ⌘⇧T brings it back and an agent is told.
        for tab in closing.tabs {
            log::info!("tab close asked: with others (Close other tabs, or to the right)");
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
