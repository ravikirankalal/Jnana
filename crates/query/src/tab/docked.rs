//! A tab's own Activity, docked under the grid (phase 22, Q22-7, DS22 part
//! 5, TT11; phase 23 gave the query tab the same panel, q23-activity-open):
//! the bottom line's Activity toggle opens it; ⌘J's Activity stays global.
//!
//! "This tab's" Activity is every statement a run the tab started sent:
//! the user's runs and an agent's runs in the tab (with who ran it, as
//! Activity always says), paging, Load all and its count, grid edits, and
//! Jnana's own statements around them. Each run's request carries the tab's
//! tag ([`QueryTab::activity_tag`]), the log keeps it on every row, and the
//! scoped [`ActivityPane`] keeps the rows with this tag. The toggle's count
//! is the panel's own count: the same set.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::{AnyElement, App, Context, IntoElement, ParentElement as _, Styled as _, Window};
use jnana_db::{ActivityEntry, TxnId};
use jnana_ui::panes::ActivityPane;
use jnana_ui::system::TxnEnding;
use jnana_ui::{AppIcon, DockedPanel, IconButton};

use super::QueryTab;

/// Whether `e` came from a run of the tab tagged `tag`.
fn is_own(tag: u64, e: &ActivityEntry) -> bool {
    e.tab == Some(tag)
}

/// How each transaction this tab saw ended, shared with the closure the
/// docked pane calls per row (phase 23). The tab writes it when the news
/// arrives; the pane reads it while drawing, so there is one copy of the
/// fact and not two that can disagree.
pub(crate) type TxnEndings = Rc<RefCell<HashMap<TxnId, TxnEnding>>>;

impl QueryTab {
    /// A transaction this tab's runs wrote in has ended. Every row of its
    /// panel that ran inside it is marked from here, matched by its
    /// `(connection, txn)` and never by SQL text or by when it ran — a
    /// "rolled back" mark on a statement that actually committed would be a
    /// new false fact invented by the feature meant to remove them.
    pub(super) fn mark_txn_ended(&mut self, txn: TxnId, ending: TxnEnding, cx: &mut Context<Self>) {
        self.txn_endings.borrow_mut().insert(txn, ending);
        cx.notify();
    }

    /// What the docked pane asks of each row it draws: how the transaction
    /// that row ran in ended, if this tab saw it end. `None` for a row in
    /// no transaction, and for one whose transaction is still open.
    pub fn txn_ending_of(&self, e: &ActivityEntry) -> Option<TxnEnding> {
        e.txn.and_then(|txn| self.txn_endings.borrow().get(&txn).copied())
    }
}

impl QueryTab {
    /// The tag every run of this tab carries into Activity. Public since
    /// phase 23: the panel keeps the rows that carry it, so a test that
    /// wants rows in it has to get the tag onto them.
    pub fn activity_tag(&self) -> u64 {
        self.me.as_u64()
    }

    /// The tab's own Activity, made the first time it is asked for.
    fn docked_activity(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<&ActivityPane> {
        if self.docked.is_none() {
            let tag = self.activity_tag();
            let scope: jnana_ui::panes::ActivityScope = Rc::new(move |e: &ActivityEntry| is_own(tag, e));
            // How each transaction ended, read while the pane draws (phase
            // 23). The tab and the pane share one map, so a row's mark and
            // the transaction's own row can never disagree.
            let endings = self.txn_endings.clone();
            let ended: jnana_ui::panes::ActivityEnded =
                Rc::new(move |e: &ActivityEntry| e.txn.and_then(|txn| endings.borrow().get(&txn).copied()));
            self.docked = jnana_ui::panes::activity_for(scope, Some(ended), window, cx);
            // The view reads each new entry at once (it subscribed first);
            // the tab draws again when that changes its count (QA 8).
            if self.docked.is_some()
                && let Some(log) = jnana_connections::StatementLog::try_global(cx)
            {
                self._docked_log = Some(cx.subscribe(&log, |this, _, _: &jnana_connections::LogEvent, cx| {
                    let n = this.docked.as_ref().map_or(0, |pane| (pane.count)(cx));
                    if n != this.docked_seen {
                        this.docked_seen = n;
                        cx.notify();
                    }
                }));
            }
        }
        self.docked.as_ref()
    }

    /// How many statements the tab's own Activity shows (the toggle's count).
    fn docked_count(&mut self, window: &mut Window, cx: &mut Context<Self>) -> usize {
        let n = match self.docked_activity(window, cx) {
            Some(pane) => (pane.count)(cx),
            None => 0,
        };
        // The tab's own rows are in the panel, so they are in its count
        // (phase 23): a connect failure or a rolled-back transaction with
        // no run behind it would otherwise leave the toggle reading 0 with
        // the very row the user needs to see sitting inside.
        let n = n + self.not_sent.len();
        self.docked_seen = n;
        n
    }

    /// Opens the tab's Activity without moving the keyboard (a failed run
    /// opens it on its row, phase 23; the user goes on typing).
    pub(super) fn open_docked(&mut self, cx: &mut Context<Self>) {
        if !self.docked_open {
            self.docked_open = true;
            cx.notify();
        }
    }

    /// Public since phase 23: the shell's Toggle activity used to switch
    /// the lower pane to the Activity destination, which is gone — this
    /// panel is the tab's Activity now, so the command opens it.
    pub fn toggle_docked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.docked_open = !self.docked_open;
        if self.docked_open {
            self.docked_focus.focus(window, cx);
        } else {
            self.focus_handle.focus(window, cx);
        }
        cx.notify();
    }

    /// The paging line's Activity toggle, with this tab's count.
    pub(super) fn render_docked_toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let n = self.docked_count(window, cx);
        let rows = if n == 1 { "1 row".to_string() } else { format!("{n} rows") };
        // Not "activity": that is the ActivityView's own root, and the
        // toggle is always on screen while the panel is not, so a test
        // looking for "activity" could land on the toggle and pass with the
        // panel shut (phase 23).
        IconButton::in_bar("activity-toggle", AppIcon::Activity, "Activity")
            .tooltip(format!("Activity for this tab · {rows}"))
            .count(n)
            .pressed(self.docked_open)
            .expanded(self.docked_open)
            .on_click(cx.listener(|this, _, window, cx| this.toggle_docked(window, cx)))
            .into_any_element()
    }

    /// Whose runs the panel holds, after its title: "this tab ·
    /// lab.cart_lines" in a table tab, "this tab · orders.sql" in a query
    /// tab (its file, else the tab's own name).
    fn docked_context(&self) -> String {
        let what = match &self.table {
            Some(t) => format!("{}.{}", t.target.schema(), t.target.name()),
            None => match self.file_path().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()) {
                Some(name) => name,
                None => self.title.to_string(),
            },
        };
        format!("this tab · {what}")
    }

    /// The docked panel while it is open.
    pub(super) fn docked_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<DockedPanel> {
        if !self.docked_open {
            return None;
        }
        let own = self.render_not_sent(cx);
        // The pane is the shell's; a bare test app has none, and the tab's
        // own rows still show.
        let view = self.docked_activity(window, cx).map(|pane| pane.view.clone());
        if own.is_empty() && view.is_none() {
            return None;
        }
        let me = cx.entity().downgrade();
        Some(
            DockedPanel::new("table-activity", "Activity")
                .context(self.docked_context())
                .focus(&self.docked_focus)
                .on_close(move |window, cx: &mut App| {
                    _ = me.update(cx, |this, cx| {
                        this.docked_open = false;
                        this.focus_handle.focus(window, cx);
                        cx.notify();
                    });
                })
                // The tab's own rows first: they belong to the newest run,
                // and the pane under them is newest-first, so this is the
                // order, not an exception to it (phase 23).
                .child(
                    gpui_kit::component::v_flex()
                        .size_full()
                        .min_h_0()
                        .children(own)
                        .children(view.map(|view| gpui_kit::div().flex_1().min_h_0().child(view)))
                        .into_any_element(),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only the rows a run of this tab logged: another tab's, or an
    /// untagged one (the sidebar's reads), stay out.
    #[test]
    fn own_rows_are_those_tagged_with_the_tab() {
        let row = |tab| ActivityEntry { tab, ..ActivityEntry::default() };
        assert!(is_own(7, &row(Some(7))));
        assert!(!is_own(7, &row(Some(8))));
        assert!(!is_own(7, &row(None)));
    }
}
