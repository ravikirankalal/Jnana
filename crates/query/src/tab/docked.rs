//! A table tab's own Activity, docked under the grid (phase 22, Q22-7,
//! DS22 part 5, TT11): the paging line's Activity toggle opens it; ⌘J's
//! Activity stays global.
//!
//! "This tab's" Activity is every statement that ran on a query connection
//! while the tab held it: the user's runs, an agent's runs in the tab (with
//! who ran it, as Activity always says), paging and grid edits. The tab
//! notes each connection it takes and the log's position then; a scoped
//! [`ActivityPane`] keeps the entries of those connections from that
//! position on (until the tab moved to another), so a connection handed to
//! another tab later doesn't bring that tab's statements here. The toggle's
//! count is the panel's own count: the same set.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::{AnyElement, App, Context, IntoElement, Window};
use jnana_connections::{SessionKey, StatementLog};
use jnana_db::ActivityEntry;
use jnana_ui::panes::ActivityPane;
use jnana_ui::{AppIcon, DockedPanel, IconButton};

use super::QueryTab;

/// A query connection the tab held, from the log's position when it took it
/// to the position when it moved to another (`None`: still its).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OwnSession {
    key: SessionKey,
    from: u64,
    to: Option<u64>,
}

/// The connections a tab held, shared with its scoped Activity.
pub(crate) type OwnSessions = Rc<RefCell<Vec<OwnSession>>>;

/// Whether `e` ran on a connection the tab held at the time.
fn is_own(sessions: &[OwnSession], e: &ActivityEntry) -> bool {
    let (Some(connection), Some(session)) = (e.connection_id, e.session) else { return false };
    sessions.iter().any(|s| {
        s.key.connection == connection && s.key.session == session && e.seq > s.from && s.to.is_none_or(|to| e.seq <= to)
    })
}

/// Notes that the tab now holds `key` (or none) from the log's newest entry
/// on; the connection it held before is closed there.
fn note(sessions: &OwnSessions, key: Option<SessionKey>, newest: u64) {
    let mut list = sessions.borrow_mut();
    let open = list.iter().position(|s| s.to.is_none());
    if let Some(ix) = open {
        if Some(list[ix].key) == key {
            return;
        }
        list[ix].to = Some(newest);
    }
    if let Some(key) = key {
        list.push(OwnSession { key, from: newest, to: None });
    }
}

impl QueryTab {
    /// The query connection the tab's last run went to; also noted for
    /// the tab's own Activity.
    pub(super) fn set_last_session(&mut self, key: Option<SessionKey>, cx: &mut Context<Self>) {
        self.last_session = key;
        let newest = StatementLog::global(cx).read(cx).read(u64::MAX, 0).last_seq;
        note(&self.own_sessions, key, newest);
    }

    /// The tab's own Activity, made the first time it is asked for.
    fn docked_activity(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<&ActivityPane> {
        if self.docked.is_none() {
            let sessions = self.own_sessions.clone();
            let scope: jnana_ui::panes::ActivityScope = Rc::new(move |e: &ActivityEntry| is_own(&sessions.borrow(), e));
            self.docked = jnana_ui::panes::activity_for(scope, window, cx);
        }
        self.docked.as_ref()
    }

    /// How many statements the tab's own Activity shows (the toggle's count).
    fn docked_count(&mut self, window: &mut Window, cx: &mut Context<Self>) -> usize {
        match self.docked_activity(window, cx) {
            Some(pane) => (pane.count)(cx),
            None => 0,
        }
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
    use jnana_db::SessionId;

    fn entry(connection: uuid::Uuid, session: SessionId, seq: u64) -> ActivityEntry {
        ActivityEntry { connection_id: Some(connection), session: Some(session), seq, ..ActivityEntry::default() }
    }

    /// A connection the tab held counts from when it took it until it moved
    /// on; the same connection held later by another tab doesn't.
    #[test]
    fn own_runs_are_those_on_the_connections_the_tab_held_while_it_held_them() {
        let c = uuid::Uuid::new_v4();
        let (s1, s2) = (SessionId::new(1), SessionId::new(2));
        let sessions: OwnSessions = Rc::default();
        note(&sessions, Some(SessionKey::new(c, s1)), 10);
        note(&sessions, Some(SessionKey::new(c, s1)), 12);
        assert!(is_own(&sessions.borrow(), &entry(c, s1, 11)));
        assert!(is_own(&sessions.borrow(), &entry(c, s1, 13)));
        assert!(!is_own(&sessions.borrow(), &entry(c, s1, 10)), "before the tab took it");
        note(&sessions, Some(SessionKey::new(c, s2)), 20);
        assert!(is_own(&sessions.borrow(), &entry(c, s1, 20)));
        assert!(!is_own(&sessions.borrow(), &entry(c, s1, 21)), "after the tab moved on");
        assert!(is_own(&sessions.borrow(), &entry(c, s2, 21)));
        assert!(!is_own(&sessions.borrow(), &entry(uuid::Uuid::new_v4(), s2, 21)));
    }
}
