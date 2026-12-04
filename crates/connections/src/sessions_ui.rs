//! The session list from the status bar, the picker a new tab shows when all
//! sessions are in use, and "Share with another tab…" (approved Shell
//! `p4="sessions"`, `joinPicker`, `sharePicker`; phase 4 step 7.3 moved them
//! here from the shell, which only places them). The tabs' tags are drawn by
//! the tab strip ([`session_tag`]).

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, Theme, h_flex, tooltip::Tooltip, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ElementId, EntityId, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, rems,
};
use jnana_db::Link;
use uuid::Uuid;

use crate::{ConnectionRegistry, SessionKey, SessionView};

/// What the shell knows of a tab, for the list and the pickers.
#[derive(Debug, Clone)]
pub struct TabInfo {
    pub id: EntityId,
    pub title: SharedString,
    /// Running: the statement number (from 1) when known.
    pub running: Option<Option<usize>>,
}

/// A session's state in the list: "Idle", "Uncommitted · 57 rows",
/// "Running statement 1…", "Session lost".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowState {
    Idle,
    Uncommitted(u64),
    Running(Option<usize>),
    Lost,
}

impl RowState {
    pub fn text(&self) -> String {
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
pub fn tag_title(session: u8, titles: &[SharedString]) -> String {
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
pub fn open_of_limit(open: usize, limit: u8) -> String {
    format!("{open} of {limit}")
}

/// The connection tab's note: "3 of 4 sessions".
pub fn sessions_note(open: usize, limit: u8) -> String {
    format!("{open} of {limit} sessions")
}

/// A session tag: "S2", primary on the selection tint for a group, muted
/// otherwise; `off` (a picker row that can't be chosen) dims it.
pub fn session_tag(session: u8, grouped: bool, off: bool, theme: &Theme, cx: &App) -> gpui_kit::Div {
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


/// A session's state, from its last published state and its tabs.
pub fn row_state(view: &SessionView, tabs: &[TabInfo]) -> RowState {
    let Some(state) = &view.state else { return RowState::Idle };
    if state.link == Link::Lost {
        return RowState::Lost;
    }
    if state.running.is_some() {
        let n = tabs.iter().filter(|t| view.tabs.contains(&t.id)).find_map(|t| t.running).flatten();
        return RowState::Running(n);
    }
    match &state.txn {
        Some(t) => RowState::Uncommitted(t.rows_changed),
        None => RowState::Idle,
    }
}

fn titles_of(view: &SessionView, tabs: &[TabInfo]) -> Vec<SharedString> {
    view.tabs.iter().filter_map(|id| tabs.iter().find(|t| t.id == *id)).map(|t| t.title.clone()).collect()
}

/// The tag of `tab`: its session number, whether it is a group, and the
/// tag's title; `None` with one session per connection.
pub fn tag_for(tab: EntityId, tabs: &[TabInfo], cx: &App) -> Option<(u8, bool, String)> {
    let connections = ConnectionRegistry::global(cx).read(cx);
    let key = connections.session_of(tab)?;
    if connections.session_limit(key.connection) <= 1 {
        return None;
    }
    let attached = connections.tabs_of(key);
    let titles: Vec<SharedString> =
        attached.iter().filter_map(|id| tabs.iter().find(|t| t.id == *id)).map(|t| t.title.clone()).collect();
    Some((key.session.number(), attached.len() > 1, tag_title(key.session.number(), &titles)))
}

/// One row of the list or a picker: tag, main text, state, server id.
#[allow(clippy::too_many_arguments)]
fn session_row(
    id: ElementId,
    view: &SessionView,
    tabs: &[TabInfo],
    main: String,
    highlighted: bool,
    off: bool,
    theme: &Theme,
    cx: &App,
) -> gpui_kit::base::ObservedElement<gpui_kit::Stateful<gpui_kit::Div>> {
    let state = row_state(view, tabs);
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
                .children(engine.map(|e| crate::session_id_label(e, &view.info.session_id))),
        )
}

fn popover_frame(id: &'static str, label: SharedString, theme: &Theme) -> gpui_kit::base::ObservedElement<gpui_kit::Stateful<gpui_kit::Div>> {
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

type Act = Rc<dyn Fn(&mut Window, &mut App)>;

/// What the session list's buttons do (the shell's side).
pub struct ListActions {
    /// Leave the group: the front tab moves to a fresh session.
    pub leave: Rc<dyn Fn(EntityId, &mut Window, &mut App)>,
    /// Share with another tab…: open the share picker for the session.
    pub share: Rc<dyn Fn(SessionKey, &mut Window, &mut App)>,
    /// Clicked outside: close the list.
    pub dismiss: Act,
}

/// The session list of connection `id`; `front` is the tab in front.
pub fn session_list(id: Uuid, front: Option<EntityId>, tabs: &[TabInfo], actions: ListActions, cx: &App) -> AnyElement {
    let theme = cx.theme().clone();
    let connections = ConnectionRegistry::global(cx).read(cx);
    let name = connections.profile(id).map(|p| p.display_name()).unwrap_or_default();
    let limit = connections.session_limit(id);
    let views = connections.sessions(id);
    let front_key = front.and_then(|t| connections.session_of(t));
    let grouped_front = front_key.is_some_and(|k| connections.tabs_of(k).len() > 1);
    let at_limit = views.len() >= limit as usize;
    let rows: Vec<AnyElement> = views
        .iter()
        .map(|v| {
            let titles = titles_of(v, tabs).iter().map(|t| t.to_string()).collect::<Vec<_>>().join(", ");
            session_row(
                ElementId::Name(format!("session-row-{}", v.key.session.number()).into()),
                v,
                tabs,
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
            let act = actions.leave.clone();
            leave = leave.on_click(move |_, window, cx| act(tab, window, cx));
        }
        buttons = buttons.child(leave);
    }
    if let Some(key) = front_key {
        let act = actions.share.clone();
        buttons = buttons.child(
            Button::new("share-session").ghost().small().label("Share with another tab…").on_click(move |_, window, cx| act(key, window, cx)),
        );
    }
    let label: SharedString = format!("Sessions on {name}").into();
    let dismiss = actions.dismiss.clone();
    popover_frame("session-list", label.clone(), &theme)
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
        .child(pop_hint(
            "Each tab has its own session, so Commit in one tab never commits another tab’s writes. Tabs in a group share one session and its transaction."
                .into(),
            &theme,
        ))
        .child(buttons)
        .child(pop_hint(
            format!("With all {limit} in use, a new tab asks which session to join. The limit is in the connection’s Safety settings."),
            &theme,
        ))
        .on_mouse_down_out(move |_, window, cx| dismiss(window, cx))
        .into_any_element()
}

/// "Share session 2 with another tab": the connection's other tabs (`tabs`,
/// in strip order); one whose session would be left with its transaction
/// can't move. `pick` moves the tab onto `key`.
pub fn share_picker(
    key: SessionKey,
    tabs: &[TabInfo],
    pick: Rc<dyn Fn(EntityId, &mut Window, &mut App)>,
    cancel: Act,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme().clone();
    let connections = ConnectionRegistry::global(cx).read(cx);
    let n = key.session.number();
    let views = connections.sessions(key.connection);
    let mut rows: Vec<AnyElement> = Vec::new();
    for t in tabs {
        let tab = t.id;
        let Some(other) = connections.session_of(tab) else { continue };
        if other == key {
            continue;
        }
        let Some(view) = views.iter().find(|v| v.key == other) else { continue };
        // Its session keeps a transaction only it holds: Commit or roll back first.
        let off = view.state.as_ref().is_some_and(|s| s.txn.is_some()) && view.tabs.len() <= 1;
        let row = session_row(
            ElementId::Name(format!("share-row-{}", tab.as_u64()).into()),
            view,
            tabs,
            t.title.to_string(),
            false,
            off,
            &theme,
            cx,
        )
        .role(gpui_kit::Role::ListBoxOption)
        .when(off, |r| r.aria_label(SharedString::from(format!("{}, unavailable: commit or roll back first", t.title))));
        let row = if off {
            row.tooltip(|window, cx| Tooltip::new("Commit or roll back first.").build(window, cx))
        } else {
            let pick = pick.clone();
            row.cursor_pointer().on_click(move |_, window, cx| pick(tab, window, cx))
        };
        rows.push(row.into_any_element());
    }
    let title: SharedString = format!("Share session {n} with another tab").into();
    let (cancel_click, cancel_out) = (cancel.clone(), cancel);
    popover_frame("share-picker", title.clone(), &theme)
        .left(rems(0.6667))
        .bottom(rems(2.0))
        .child(div().px(rems(0.4)).pt(rems(0.1333)).pb(rems(0.4)).font_weight(FontWeight::SEMIBOLD).child(title))
        .children(rows)
        .child(div().my_1().h(gpui_kit::px(1.)).bg(theme.border))
        .child(pop_hint(format!("The tab you pick moves onto session {n} and shares its transaction."), &theme))
        .child(
            h_flex().justify_end().px(rems(0.4)).pt(rems(0.4)).pb(rems(0.2667)).child(
                Button::new("share-cancel").outline().small().label("Cancel").on_click(move |_, window, cx| cancel_click(window, cx)),
            ),
        )
        .on_mouse_down_out(move |_, window, cx| cancel_out(window, cx))
        .into_any_element()
}

/// "All 4 sessions of nfs-prod are in use. Join one:" for the tab in front,
/// which waits for the pick.
pub fn join_picker(
    id: Uuid,
    tabs: &[TabInfo],
    join: Rc<dyn Fn(SessionKey, &mut Window, &mut App)>,
    cancel: Act,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme().clone();
    let connections = ConnectionRegistry::global(cx).read(cx);
    let name = connections.profile(id).map(|p| p.display_name()).unwrap_or_default();
    let limit = connections.session_limit(id);
    let views = connections.sessions(id);
    let rows: Vec<AnyElement> = views
        .iter()
        .enumerate()
        .map(|(ix, v)| {
            let titles = titles_of(v, tabs).iter().map(|t| t.to_string()).collect::<Vec<_>>().join(", ");
            let key = v.key;
            let join = join.clone();
            session_row(ElementId::Name(format!("join-row-{}", key.session.number()).into()), v, tabs, titles, ix == 0, false, &theme, cx)
                .role(gpui_kit::Role::ListBoxOption)
                .cursor_pointer()
                .on_click(move |_, window, cx| join(key, window, cx))
                .into_any_element()
        })
        .collect();
    let title: SharedString = format!("All {limit} sessions of {name} are in use. Join one:").into();
    popover_frame("join-picker", title.clone(), &theme)
        // Under the tab strip, toward its right end.
        .right(rems(12.0))
        .top(rems(4.8))
        .child(div().px(rems(0.4)).pt(rems(0.1333)).pb(rems(0.4)).font_weight(FontWeight::SEMIBOLD).child(title))
        .children(rows)
        .child(div().my_1().h(gpui_kit::px(1.)).bg(theme.border))
        .child(pop_hint(
            "The new tab shares the session you pick, and its transaction. The limit is in the connection’s Safety settings.".into(),
            &theme,
        ))
        .child(
            h_flex().justify_end().px(rems(0.4)).pt(rems(0.4)).pb(rems(0.2667)).child(
                Button::new("join-cancel").outline().small().label("Cancel").on_click(move |_, window, cx| cancel(window, cx)),
            ),
        )
        .into_any_element()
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
    }
}
