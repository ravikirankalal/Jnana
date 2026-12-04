//! Sessions per tab in the window (approved Shell `p4="sessions"`,
//! `joinPicker`, `sharePicker`): the session list from the status bar, the
//! picker a new tab shows when all sessions are in use, and "Share with
//! another tab…". The tabs' tags are drawn by the tab strip
//! ([`session_tag`]).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, Theme, h_flex, tooltip::Tooltip, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, ElementId, EntityId, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, rems,
};
use jnana_connections::{ConnectionRegistry, LeaveError, SessionKey, SessionView};
use jnana_db::Link;
use uuid::Uuid;

use super::Workspace;

/// A session's state in the list: "Idle", "Uncommitted · 57 rows",
/// "Running statement 1…", "Session lost".
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RowState {
    Idle,
    Uncommitted(u64),
    Running(Option<usize>),
    Lost,
}

impl RowState {
    pub(crate) fn text(&self) -> String {
        match self {
            RowState::Idle => "Idle".into(),
            RowState::Uncommitted(rows) => format!("Uncommitted · {} rows", jnana_db::fmt::count(*rows)),
            RowState::Running(Some(n)) => format!("Running statement {n}…"),
            RowState::Running(None) => "Running…".into(),
            RowState::Lost => "Session lost".into(),
        }
    }
}

/// "S2" with its title: "Session 2, this tab only", or for a group
/// "Session 2, shared by a.sql and b.sql".
pub(crate) fn tag_title(session: u8, titles: &[SharedString]) -> String {
    if titles.len() > 1 {
        let names: Vec<&str> = titles.iter().map(|t| t.as_ref()).collect();
        let joined = match names.split_last() {
            Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
            _ => names.join(""),
        };
        format!("Session {session}, shared by {joined}")
    } else {
        format!("Session {session}, this tab only")
    }
}

/// The session list's header count: "3 of 4".
pub(crate) fn open_of_limit(open: usize, limit: u8) -> String {
    format!("{open} of {limit}")
}

/// The connection tab's note: "3 of 4 sessions".
pub(crate) fn sessions_note(open: usize, limit: u8) -> String {
    format!("{open} of {limit} sessions")
}

/// A session tag: "S2", primary on the selection tint for a group, muted
/// otherwise; `off` (a picker row that can't be chosen) dims it.
pub(crate) fn session_tag(session: u8, grouped: bool, off: bool, theme: &Theme, cx: &App) -> gpui_kit::Div {
    let color = if off {
        theme.muted_foreground.opacity(0.6)
    } else if grouped {
        theme.primary
    } else {
        theme.muted_foreground
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        // 16px tall, 5px sides, 10px semibold, as drawn (15px rem).
        .h(rems(1.0667))
        .px(rems(0.3333))
        .rounded(rems(0.2667))
        .text_size(rems(0.6667))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .bg(if grouped { jnana_ui::tokens::primary_tint(cx) } else { theme.muted })
        .child(format!("S{session}"))
}

impl Workspace {
    /// Opens or closes the session list of connection `id`.
    pub(super) fn toggle_session_list(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.session_list = if self.session_list == Some(id) { None } else { Some(id) };
        self.share_from = None;
        cx.notify();
    }

    fn row_state(&self, view: &SessionView, cx: &App) -> RowState {
        let Some(state) = &view.state else { return RowState::Idle };
        if state.link == Link::Lost {
            return RowState::Lost;
        }
        if state.running.is_some() {
            let n = self.conns.get(view.key.connection).and_then(|c| {
                c.queries
                    .iter()
                    .find(|q| view.tabs.contains(&q.entity_id()) && q.read(cx).is_running())
                    .and_then(|q| q.read(cx).running_statement().map(|ix| ix + 1))
            });
            return RowState::Running(n);
        }
        match &state.txn {
            Some(t) => RowState::Uncommitted(t.rows_changed),
            None => RowState::Idle,
        }
    }

    fn tab_titles(&self, id: Uuid, tabs: &[EntityId], cx: &App) -> Vec<SharedString> {
        let Some(conn) = self.conns.get(id) else { return Vec::new() };
        tabs.iter()
            .filter_map(|t| conn.queries.iter().find(|q| q.entity_id() == *t))
            .map(|q| q.read(cx).title())
            .collect()
    }

    /// The tags' titles of every attached tab of the front connection.
    pub(super) fn tag_for(&self, tab: EntityId, cx: &App) -> Option<(u8, bool, String)> {
        let connections = ConnectionRegistry::global(cx).read(cx);
        let key = connections.session_of(tab)?;
        if connections.session_limit(key.connection) <= 1 {
            return None;
        }
        let tabs = connections.tabs_of(key);
        let titles = self.tab_titles(key.connection, &tabs, cx);
        Some((key.session.number(), tabs.len() > 1, tag_title(key.session.number(), &titles)))
    }

    /// One row of the list or a picker: tag, main text, state, server id.
    #[allow(clippy::too_many_arguments)]
    fn session_row(
        &self,
        id: ElementId,
        view: &SessionView,
        main: String,
        highlighted: bool,
        off: bool,
        theme: &Theme,
        cx: &App,
    ) -> gpui_kit::base::ObservedElement<gpui_kit::Stateful<gpui_kit::Div>> {
        let state = self.row_state(view, cx);
        let state_color = match state {
            RowState::Idle => theme.muted_foreground,
            RowState::Uncommitted(_) => theme.warning,
            RowState::Running(_) => theme.primary,
            RowState::Lost => theme.danger,
        };
        let engine = ConnectionRegistry::global(cx).read(cx).profile(view.key.connection).map(|p| p.engine);
        let grouped = view.tabs.len() > 1;
        h_flex()
            .id(id)
            .test_support()
            // 40px rows, 6px sides, 10px gaps, as drawn.
            .h(rems(2.6667))
            .px(rems(0.4))
            .gap(rems(0.6667))
            .rounded(rems(0.4))
            .when(highlighted, |r| r.bg(theme.accent))
            .when(!off, |r| r.hover(|s| s.bg(theme.accent)))
            .child(session_tag(view.key.session.number(), grouped, off, theme, cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(rems(0.0667))
                    .child(div().truncate().when(off, |d| d.text_color(theme.muted_foreground)).child(main))
                    .child(div().text_size(rems(0.7333)).text_color(state_color).child(state.text())),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(rems(0.7333))
                    .font_family(theme.mono_font_family.clone())
                    .text_color(theme.muted_foreground)
                    .children(engine.map(|e| jnana_connections::session_id_label(e, &view.info.session_id))),
            )
    }

    fn popover_frame(&self, id: &'static str, label: SharedString, theme: &Theme) -> gpui_kit::base::ObservedElement<gpui_kit::Stateful<gpui_kit::Div>> {
        v_flex()
            .id(id)
            .test_support()
            .role(gpui_kit::Role::Dialog)
            .aria_label(label)
            .absolute()
            .occlude()
            // 440px wide, 8px padding and radius, as drawn.
            .w(rems(29.3333))
            .p(rems(0.5333))
            .gap(rems(0.1333))
            .rounded(rems(0.5333))
            .text_sm()
            .bg(theme.popover)
            .border_1()
            .border_color(theme.border)
            .shadow_lg()
    }

    fn pop_hint(text: String, theme: &Theme) -> impl IntoElement {
        div().px(rems(0.4)).py(rems(0.1333)).text_xs().text_color(theme.muted_foreground).child(text)
    }

    /// The session list, the share picker and the join picker, whichever is
    /// open.
    pub(super) fn render_session_overlays(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let _ = window;
        if let Some(tab) = self.active_tab().cloned()
            && let Some(id) = tab.read(cx).session_pick()
        {
            return Some(self.render_join_picker(id, cx));
        }
        if let Some(key) = self.share_from {
            return Some(self.render_share_picker(key, cx));
        }
        let id = self.session_list?;
        Some(self.render_session_list(id, cx))
    }

    fn render_session_list(&self, id: Uuid, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let connections = ConnectionRegistry::global(cx).read(cx);
        let name = connections.profile(id).map(|p| p.display_name()).unwrap_or_default();
        let limit = connections.session_limit(id);
        let views = connections.sessions(id);
        let front = self.active_tab().map(|t| t.entity_id());
        let front_key = front.and_then(|t| connections.session_of(t));
        let grouped_front = front_key.is_some_and(|k| connections.tabs_of(k).len() > 1);
        let at_limit = views.len() >= limit as usize;
        let rows: Vec<AnyElement> = views
            .iter()
            .map(|v| {
                let titles = self.tab_titles(id, &v.tabs, cx).iter().map(|t| t.to_string()).collect::<Vec<_>>().join(", ");
                self.session_row(
                    ElementId::Name(format!("session-row-{}", v.key.session.number()).into()),
                    v,
                    titles,
                    Some(v.key) == front_key,
                    false,
                    &theme,
                    cx,
                )
                .into_any_element()
            })
            .collect();
        let mut buttons = h_flex().gap(rems(0.4)).px(rems(0.4)).pt(rems(0.4)).pb(rems(0.2667));
        if grouped_front && let Some(tab) = front {
            let mut leave = Button::new("leave-group").outline().small().label("Leave the group");
            if at_limit {
                let tip: SharedString = format!("All {limit} sessions are in use. Close a tab, or raise the limit in Safety.").into();
                leave = leave.disabled(true).tooltip(tip);
            } else {
                leave = leave.on_click(cx.listener(move |this, _, window, cx| this.leave_group(tab, window, cx)));
            }
            buttons = buttons.child(leave);
        }
        if let Some(key) = front_key {
            buttons = buttons.child(
                Button::new("share-session")
                    .ghost()
                    .small()
                    .label("Share with another tab…")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.share_from = Some(key);
                        this.session_list = None;
                        cx.notify();
                    })),
            );
        }
        let label: SharedString = format!("Sessions on {name}").into();
        self.popover_frame("session-list", label.clone(), &theme)
            // Above the status bar, at its left end.
            .left(rems(0.6667))
            .bottom(rems(2.0))
            .child(
                h_flex()
                    .justify_between()
                    .px(rems(0.4))
                    .pt(rems(0.1333))
                    .pb(rems(0.4))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(label))
                    .child(div().text_xs().text_color(theme.muted_foreground).child(open_of_limit(views.len(), limit))),
            )
            .children(rows)
            .child(div().my_1().h(gpui_kit::px(1.)).bg(theme.border))
            .child(Self::pop_hint(
                "Each tab has its own session, so Commit in one tab never commits another tab’s writes. Tabs in a group share one session and its transaction."
                    .into(),
                &theme,
            ))
            .child(buttons)
            .child(Self::pop_hint(
                format!("With all {limit} in use, a new tab asks which session to join. The limit is in the connection’s Safety settings."),
                &theme,
            ))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.session_list = None;
                cx.notify();
            }))
            .into_any_element()
    }

    /// "Share session 2 with another tab": the connection's other tabs; one
    /// whose session would be left with its transaction can't move.
    fn render_share_picker(&self, key: SessionKey, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let connections = ConnectionRegistry::global(cx).read(cx);
        let n = key.session.number();
        let Some(conn) = self.conns.get(key.connection) else { return div().into_any_element() };
        let views = connections.sessions(key.connection);
        let mut rows: Vec<AnyElement> = Vec::new();
        for q in &conn.queries {
            let tab = q.entity_id();
            let Some(other) = connections.session_of(tab) else { continue };
            if other == key {
                continue;
            }
            let Some(view) = views.iter().find(|v| v.key == other) else { continue };
            // Its session keeps a transaction only it holds: Commit or roll back first.
            let off = view.state.as_ref().is_some_and(|s| s.txn.is_some()) && view.tabs.len() <= 1;
            let row = self.session_row(
                ElementId::Name(format!("share-row-{}", tab.as_u64()).into()),
                view,
                q.read(cx).title().to_string(),
                false,
                off,
                &theme,
                cx,
            )
            .role(gpui_kit::Role::ListBoxOption)
            .when(off, |r| r.aria_label(SharedString::from(format!("{}, unavailable: commit or roll back first", q.read(cx).title()))));
            let row = if off {
                row.tooltip(|window, cx| Tooltip::new("Commit or roll back first.").build(window, cx))
            } else {
                let moving = q.clone();
                row.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                    moving.update(cx, |t, cx| t.move_to_session(key, cx));
                    this.share_from = None;
                    cx.notify();
                }))
            };
            rows.push(row.into_any_element());
        }
        let title: SharedString = format!("Share session {n} with another tab").into();
        self.popover_frame("share-picker", title.clone(), &theme)
            .left(rems(0.6667))
            .bottom(rems(2.0))
            .child(div().px(rems(0.4)).pt(rems(0.1333)).pb(rems(0.4)).font_weight(FontWeight::SEMIBOLD).child(title))
            .children(rows)
            .child(div().my_1().h(gpui_kit::px(1.)).bg(theme.border))
            .child(Self::pop_hint(format!("The tab you pick moves onto session {n} and shares its transaction."), &theme))
            .child(
                h_flex().justify_end().px(rems(0.4)).pt(rems(0.4)).pb(rems(0.2667)).child(
                    Button::new("share-cancel").outline().small().label("Cancel").on_click(cx.listener(|this, _, _, cx| {
                        this.share_from = None;
                        cx.notify();
                    })),
                ),
            )
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.share_from = None;
                cx.notify();
            }))
            .into_any_element()
    }

    /// "All 4 sessions of nfs-prod are in use. Join one:" for the tab in
    /// front, which waits for the pick.
    fn render_join_picker(&self, id: Uuid, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let connections = ConnectionRegistry::global(cx).read(cx);
        let name = connections.profile(id).map(|p| p.display_name()).unwrap_or_default();
        let limit = connections.session_limit(id);
        let views = connections.sessions(id);
        let tab = self.active_tab().cloned();
        let rows: Vec<AnyElement> = views
            .iter()
            .enumerate()
            .map(|(ix, v)| {
                let titles = self.tab_titles(id, &v.tabs, cx).iter().map(|t| t.to_string()).collect::<Vec<_>>().join(", ");
                let key = v.key;
                let tab = tab.clone();
                self.session_row(ElementId::Name(format!("join-row-{}", key.session.number()).into()), v, titles, ix == 0, false, &theme, cx)
                    .role(gpui_kit::Role::ListBoxOption)
                    .cursor_pointer()
                    .on_click(cx.listener(move |_, _, window, cx| {
                        if let Some(tab) = &tab {
                            tab.update(cx, |tab, cx| tab.join_session(key, window, cx));
                        }
                    }))
                    .into_any_element()
            })
            .collect();
        let title: SharedString = format!("All {limit} sessions of {name} are in use. Join one:").into();
        let dismiss = tab.clone();
        self.popover_frame("join-picker", title.clone(), &theme)
            // Under the tab strip, toward its right end.
            .right(rems(12.0))
            .top(rems(4.8))
            .child(div().px(rems(0.4)).pt(rems(0.1333)).pb(rems(0.4)).font_weight(FontWeight::SEMIBOLD).child(title))
            .children(rows)
            .child(div().my_1().h(gpui_kit::px(1.)).bg(theme.border))
            .child(Self::pop_hint(
                "The new tab shares the session you pick, and its transaction. The limit is in the connection’s Safety settings.".into(),
                &theme,
            ))
            .child(
                h_flex().justify_end().px(rems(0.4)).pt(rems(0.4)).pb(rems(0.2667)).child(
                    Button::new("join-cancel").outline().small().label("Cancel").on_click(move |_, _, cx| {
                        if let Some(tab) = &dismiss {
                            tab.update(cx, |tab, cx| tab.dismiss_join(cx));
                        }
                    }),
                ),
            )
            .into_any_element()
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
    use super::*;

    #[test]
    fn copy() {
        assert_eq!(tag_title(2, &["chargebacks_daily.sql".into(), "recon_cleanup.sql".into()]), "Session 2, shared by chargebacks_daily.sql and recon_cleanup.sql");
        assert_eq!(tag_title(3, &["settlement_mismatch.sql".into()]), "Session 3, this tab only");
        assert_eq!(open_of_limit(3, 4), "3 of 4");
        assert_eq!(sessions_note(3, 4), "3 of 4 sessions");
        assert_eq!(RowState::Uncommitted(57).text(), "Uncommitted · 57 rows");
        assert_eq!(RowState::Running(Some(1)).text(), "Running statement 1…");
        assert_eq!(RowState::Lost.text(), "Session lost");
        assert_eq!(super::super::session_segment_text(2, 2), ("Session 2 · shared by 2 tabs".into(), true));
        assert_eq!(super::super::session_segment_text(1, 1), ("Session 1".into(), false));
    }
}
