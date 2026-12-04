//! Where the shell places the session list, the join picker and the share
//! picker ([`jnana_connections::sessions_ui`] draws them): which one is open,
//! the tabs' titles, and what their buttons do.

use std::rc::Rc;

use gpui_kit::{AnyElement, App, Context, EntityId, Window};
use jnana_connections::sessions_ui::{self, ListActions, TabInfo};
use jnana_connections::LeaveError;
use uuid::Uuid;

use super::Workspace;

pub(crate) use jnana_connections::sessions_ui::{session_tag, sessions_note};

impl Workspace {
    /// Opens or closes the session list of connection `id`.
    pub(super) fn toggle_session_list(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.session_list = if self.session_list == Some(id) { None } else { Some(id) };
        self.share_from = None;
        cx.notify();
    }

    /// The tabs of connection `id`, in strip order, as the list reads them.
    fn tab_infos(&self, id: Uuid, cx: &App) -> Vec<TabInfo> {
        let Some(conn) = self.conns.get(id) else { return Vec::new() };
        conn.queries
            .iter()
            .map(|q| {
                let t = q.read(cx);
                TabInfo { id: q.entity_id(), title: t.title(), running: t.is_running().then(|| t.running_statement().map(|ix| ix + 1)) }
            })
            .collect()
    }

    /// The tag of `tab` on the front connection.
    pub(super) fn tag_for(&self, tab: EntityId, cx: &App) -> Option<(u8, bool, String)> {
        let id = self.conns.active_id()?;
        // One session per connection: no tags, so no titles to gather.
        if jnana_connections::ConnectionRegistry::global(cx).read(cx).session_limit(id) <= 1 {
            return None;
        }
        sessions_ui::tag_for(tab, &self.tab_infos(id, cx), cx)
    }

    /// The session list, the share picker and the join picker, whichever is
    /// open.
    pub(super) fn render_session_overlays(&self, _window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let me = cx.entity().downgrade();
        if let Some(tab) = self.active_tab().cloned()
            && let Some(id) = tab.read(cx).session_pick()
        {
            let (joining, dismissing) = (tab.clone(), tab);
            return Some(sessions_ui::join_picker(
                id,
                &self.tab_infos(id, cx),
                Rc::new(move |key, window, cx| joining.update(cx, |tab, cx| tab.join_session(key, window, cx))),
                Rc::new(move |_, cx| dismissing.update(cx, |tab, cx| tab.dismiss_join(cx))),
                cx,
            ));
        }
        if let Some(key) = self.share_from {
            let tabs = self.tab_infos(key.connection, cx);
            let (picking, cancelling) = (me.clone(), me);
            let pick = Rc::new(move |tab: EntityId, _: &mut Window, cx: &mut App| {
                _ = picking.update(cx, |this, cx| {
                    if let Some(moving) = this.find_query(tab) {
                        moving.update(cx, |t, cx| t.move_to_session(key, cx));
                    }
                    this.share_from = None;
                    cx.notify();
                });
            });
            let cancel = Rc::new(move |_: &mut Window, cx: &mut App| {
                _ = cancelling.update(cx, |this, cx| {
                    this.share_from = None;
                    cx.notify();
                });
            });
            return Some(sessions_ui::share_picker(key, &tabs, pick, cancel, cx));
        }
        let id = self.session_list?;
        let front = self.active_tab().map(|t| t.entity_id());
        let (leaving, sharing, dismissing) = (me.clone(), me.clone(), me);
        let actions = ListActions {
            leave: Rc::new(move |tab, window, cx| _ = leaving.update(cx, |this, cx| this.leave_group(tab, window, cx))),
            share: Rc::new(move |key, _, cx| {
                _ = sharing.update(cx, |this, cx| {
                    this.share_from = Some(key);
                    this.session_list = None;
                    cx.notify();
                });
            }),
            dismiss: Rc::new(move |_, cx| {
                _ = dismissing.update(cx, |this, cx| {
                    this.session_list = None;
                    cx.notify();
                });
            }),
        };
        Some(sessions_ui::session_list(id, front, &self.tab_infos(id, cx), actions, cx))
    }

    /// Leave the group: the tab moves to a fresh session (the group keeps
    /// its session and transaction, so nothing to ask).
    fn leave_group(&mut self, tab: EntityId, _window: &mut Window, cx: &mut Context<Self>) {
        // Through the tab, so its run on the group's session is dropped.
        if let Some(t) = self.active_tab().filter(|t| t.entity_id() == tab).cloned()
            && let Err(LeaveError::AtLimit { .. }) = t.update(cx, |t, cx| t.leave_group(cx))
        {
            // The button is off at the limit; nothing else to say.
        }
        self.session_list = None;
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn segment_copy() {
        assert_eq!(super::super::session_segment_text(2, 2), ("Session 2 · shared by 2 tabs".into(), true));
        assert_eq!(super::super::session_segment_text(1, 1), ("Session 1".into(), false));
    }
}
