//! A table tab's own Activity, docked under the grid (phase 22, Q22-7,
//! DS22 part 5, TT11): the paging line's Activity toggle opens it; ⌘J's
//! Activity stays global.
//!
//! "This tab's" Activity is every statement a run the tab started sent:
//! the user's runs and an agent's runs in the tab (with who ran it, as
//! Activity always says), paging, Load all and its count, grid edits, and
//! Jnana's own statements around them. Each run's request carries the tab's
//! tag ([`QueryTab::activity_tag`]), the log keeps it on every row, and the
//! scoped [`ActivityPane`] keeps the rows with this tag. The toggle's count
//! is the panel's own count: the same set.

use std::rc::Rc;

use gpui_kit::{AnyElement, App, Context, IntoElement, Window};
use jnana_db::ActivityEntry;
use jnana_ui::panes::ActivityPane;
use jnana_ui::{AppIcon, DockedPanel, IconButton};

use super::QueryTab;

/// Whether `e` came from a run of the tab tagged `tag`.
fn is_own(tag: u64, e: &ActivityEntry) -> bool {
    e.tab == Some(tag)
}

impl QueryTab {
    /// The tag every run of this tab carries into Activity.
    pub(crate) fn activity_tag(&self) -> u64 {
        self.me.as_u64()
    }

    /// The tab's own Activity, made the first time it is asked for.
    fn docked_activity(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<&ActivityPane> {
        if self.docked.is_none() {
            let tag = self.activity_tag();
            let scope: jnana_ui::panes::ActivityScope = Rc::new(move |e: &ActivityEntry| is_own(tag, e));
            self.docked = jnana_ui::panes::activity_for(scope, window, cx);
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
        self.docked_seen = n;
        n
    }

    pub(super) fn toggle_docked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        IconButton::in_bar("activity", AppIcon::Activity, "Activity")
            .tooltip(format!("Activity for this tab · {rows}"))
            .count(n)
            .pressed(self.docked_open)
            .expanded(self.docked_open)
            .on_click(cx.listener(|this, _, window, cx| this.toggle_docked(window, cx)))
            .into_any_element()
    }

    /// The docked panel while it is open.
    pub(super) fn docked_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<DockedPanel> {
        if !self.docked_open {
            return None;
        }
        let view = self.docked_activity(window, cx)?.view.clone();
        let table = self.table.as_ref().map(|t| format!("{}.{}", t.target.schema(), t.target.name())).unwrap_or_default();
        let me = cx.entity().downgrade();
        Some(
            DockedPanel::new("table-activity", "Activity")
                .context(format!("this tab · {table}"))
                .focus(&self.docked_focus)
                .on_close(move |window, cx: &mut App| {
                    _ = me.update(cx, |this, cx| {
                        this.docked_open = false;
                        this.focus_handle.focus(window, cx);
                        cx.notify();
                    });
                })
                .child(view.into_any_element()),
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
