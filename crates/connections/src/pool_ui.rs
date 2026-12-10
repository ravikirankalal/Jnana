//! The query connection pool as the user sees it (phase 5a, approved Shell
//! `p5`): the status bar's Connections segment, the Connections popover,
//! the pin on a tab and the rows of a waiting run's panel. Pure copy first
//! (unit-tested), then the elements; the shell places them.

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Theme, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ElementId, EntityId, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, rems,
};
use jnana_db::{Engine, Link, Pin, PoolSnapshot, PooledConn, TerminalConn};
use uuid::Uuid;

use crate::{ConnectionRegistry, SessionKey, SessionView, session_id_label};

/// What the shell knows of a tab, for the popover's tab links.
#[derive(Debug, Clone)]
pub struct TabInfo {
    pub id: EntityId,
    pub title: SharedString,
}

// ---------------------------------------------------------------------------
// Copy (pure)
// ---------------------------------------------------------------------------

/// "12s", "1m 12s", "5m", "1h 3m".
pub fn short_duration(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..60 => format!("{s}s"),
        60..3600 if s % 60 == 0 => format!("{}m", s / 60),
        60..3600 => format!("{}m {}s", s / 60, s % 60),
        _ => format!("{}h {}m", s / 3600, (s % 3600) / 60),
    }
}

/// A running clock: "0:04", "12:30", "1:02:03".
pub fn clock(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// The status bar segment's words: "Connections 4" · "1 idle", or while a
/// run waits "Connections 4" · "4 of 4 busy · 1 waiting" (ochre).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegmentText {
    pub main: String,
    pub sub: String,
    pub waiting: bool,
    /// The segment's tooltip.
    pub title: String,
}

pub fn segment_text(pool: &PoolSnapshot) -> SegmentText {
    let open = pool.open();
    let waiting = pool.waiting.len();
    let plural = |n: usize, one: &str, many: &str| if n == 1 { format!("{n} {one}") } else { format!("{n} {many}") };
    let schema = "Plus 1 connection for the schema, not counted.";
    if waiting > 0 {
        SegmentText {
            main: format!("Connections {open}"),
            sub: format!("{} of {} busy · {waiting} waiting", pool.busy(), pool.limit),
            waiting: true,
            title: format!(
                "{} of {} query connections busy; {} waiting. {schema}",
                pool.busy(),
                pool.limit,
                plural(waiting, "run", "runs")
            ),
        }
    } else {
        SegmentText {
            main: format!("Connections {open}"),
            sub: format!("{} idle", pool.idle()),
            waiting: false,
            title: format!(
                "{} open, {} idle, up to {}. {schema}",
                plural(open, "query connection", "query connections"),
                pool.idle(),
                pool.limit
            ),
        }
    }
}

/// The popover's count: "4 of 4 open · 1 idle".
pub fn popover_count(pool: &PoolSnapshot) -> String {
    format!("{} of {} open · {} idle", pool.open(), pool.limit, pool.idle())
}

/// What a query connection is doing, for the popover and the waiting panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnState {
    /// Running for this long.
    Running(Duration),
    /// Pinned by its open transaction, with its writes; `None` when the
    /// server holds writes Jnana couldn't count (phase 14n).
    InTransaction(Option<usize>),
    /// Pinned by session state ("SET search_path").
    Pinned(String),
    /// Free for this long.
    Idle(Duration),
    Lost,
}

impl ConnState {
    pub fn text(&self) -> String {
        match self {
            ConnState::Running(d) => format!("Running {}", clock(*d)),
            ConnState::InTransaction(None) => format!("In transaction, {NOT_COUNTED}"),
            ConnState::InTransaction(Some(0)) => "In transaction".into(),
            ConnState::InTransaction(Some(1)) => "In transaction, 1 write".into(),
            ConnState::InTransaction(Some(n)) => format!("In transaction, {n} writes"),
            ConnState::Pinned(why) => format!("Pinned: {why}"),
            ConnState::Idle(d) => format!("Idle {}", short_duration(*d)),
            ConnState::Lost => "Connection lost".into(),
        }
    }

    /// Whether it shows the pin glyph.
    pub fn pinned(&self) -> bool {
        matches!(self, ConnState::InTransaction(_) | ConnState::Pinned(_))
    }

    pub fn color(&self, theme: &Theme) -> Hsla {
        match self {
            ConnState::Running(_) => theme.primary,
            ConnState::InTransaction(_) => theme.warning,
            ConnState::Pinned(_) => theme.foreground,
            ConnState::Idle(_) => theme.muted_foreground,
            ConnState::Lost => theme.danger,
        }
    }
}

/// Wording for writes the server holds but Jnana couldn't count (phase
/// 14n); the same words as `jnana_terminal::prompt::NOT_COUNTED`, which
/// this crate can't depend on (the app's tests check they match).
pub const NOT_COUNTED: &str = "writes not counted";

/// A transaction's counted writes, or `None` when uncounted (phase 14n).
fn txn_writes(txn: &jnana_db::TxnInfo) -> Option<usize> {
    (!txn.uncounted()).then(|| txn.writes.len())
}

/// A query connection's state from the pool and its session (pure).
pub fn conn_state(conn: &PooledConn, view: Option<&SessionView>, now: Instant) -> ConnState {
    if view.and_then(|v| v.state.as_ref()).is_some_and(|s| s.link == Link::Lost) {
        return ConnState::Lost;
    }
    if conn.busy {
        return ConnState::Running(conn.busy_since.map(|t| now.saturating_duration_since(t)).unwrap_or_default());
    }
    match &conn.pin {
        Some(Pin::Transaction) => {
            let writes = view.and_then(|v| v.state.as_ref()).and_then(|s| s.txn.as_ref()).map_or(Some(0), txn_writes);
            ConnState::InTransaction(writes)
        }
        Some(Pin::State(why)) => ConnState::Pinned(why.clone()),
        None => ConnState::Idle(conn.idle_since.map(|t| now.saturating_duration_since(t)).unwrap_or_default()),
    }
}

/// A terminal's own connection's state (pure): lost, running, in a
/// transaction, or idle (the pool keeps no idle time for it, so the row
/// says "Idle" alone, see [`terminal_state_text`]).
pub fn terminal_state(conn: &TerminalConn, view: Option<&SessionView>, now: Instant) -> ConnState {
    let state = view.and_then(|v| v.state.as_ref());
    if state.is_some_and(|s| s.link == Link::Lost) {
        return ConnState::Lost;
    }
    if conn.busy {
        return ConnState::Running(conn.busy_since.map(|t| now.saturating_duration_since(t)).unwrap_or_default());
    }
    match state.and_then(|s| s.txn.as_ref()) {
        Some(txn) => ConnState::InTransaction(txn_writes(txn)),
        None => ConnState::Idle(Duration::ZERO),
    }
}

/// [`terminal_state`]'s words: "Idle" without a time.
pub fn terminal_state_text(state: &ConnState) -> String {
    match state {
        ConnState::Idle(_) => "Idle".into(),
        other => other.text(),
    }
}

/// The pin's tooltip on a tab: ("Pinned to pid 25401: SET search_path.",
/// "Closing the tab releases it.") or ("Pinned to pid 25412: transaction
/// open.", "Commit or Roll back releases it.").
pub fn pin_tip(engine: Engine, session_id: &str, pin: &Pin) -> (String, &'static str) {
    let who = session_id_label(engine, session_id);
    match pin {
        Pin::Transaction => (format!("Pinned to {who}: transaction open."), "Commit or Roll back releases it."),
        Pin::State(why) => (format!("Pinned to {who}: {why}."), "Closing the tab releases it."),
    }
}

/// The status bar pid's tooltip for the front tab's connection.
pub fn pid_title(pin: Option<&Pin>) -> String {
    match pin {
        Some(Pin::Transaction) => "This tab’s connection, pinned by its open transaction".into(),
        Some(Pin::State(why)) => format!("This tab’s connection, pinned by {why}"),
        None => "This tab’s connection while it runs".into(),
    }
}

/// The waiting panel's title: "Waiting for a connection (4 of 4 busy)".
pub fn waiting_title(pool: &PoolSnapshot) -> String {
    format!("Waiting for a connection ({} of {} busy)", pool.busy(), pool.limit)
}

/// The waiting panel's hint, for statement `n` (from 1).
pub fn waiting_hint(n: usize) -> String {
    format!(
        "Statement {n} runs as soon as a connection is free: when a run ends, or a transaction is committed or rolled back. Waiting runs go in the order they were started."
    )
}

pub const POPOVER_HINT: &str = "Jnana gives each run a free connection and takes it back when the run ends, so you never pick one. Idle connections close after 5 minutes; one stays open.";
pub const CANCEL_NOTE: &str = "Cancel requests use one more short connection of their own.";
pub const UI_ROW: &str = "Schema and completion";
/// A terminal tab's own connection in the popover.
pub const TERMINAL_ROW: &str = "Terminal";
pub const SEGMENT_TITLE_UI: &str = "The app’s own connection for schema browsing and completion, not counted.";

// ---------------------------------------------------------------------------
// The pin on a tab
// ---------------------------------------------------------------------------

/// The pin `tab` shows on connection `id`, with its tooltip lines: when it
/// holds a connection pinned by a transaction or session state.
pub fn tab_pin(tab: EntityId, id: Uuid, cx: &App) -> Option<(Pin, String, &'static str)> {
    let connections = ConnectionRegistry::global(cx).read(cx);
    let key = connections.session_of(tab).filter(|k| k.connection == id)?;
    let conn = connections.pool(id)?.conn(key.session)?;
    let pin = conn.pin.clone()?;
    let engine = connections.profile(id).map_or(Engine::Postgres, |p| p.engine);
    let sid = connections.server_info(key).map(|i| i.session_id.clone()).unwrap_or_default();
    let (title, body) = pin_tip(engine, &sid, &pin);
    Some((pin, title, body))
}

/// The pin glyph: ochre for a transaction, muted for session state.
pub fn pin_glyph(pin: &Pin, theme: &Theme) -> gpui_kit::Div {
    let color = match pin {
        Pin::Transaction => theme.warning,
        Pin::State(_) => theme.muted_foreground,
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        // 16px square, a 12px glyph, as drawn.
        .size(rems(1.0667))
        .rounded(rems(0.2667))
        .text_color(color)
        .child(Icon::new(gpui_kit::assets::IconName::Pin).xsmall())
}

// ---------------------------------------------------------------------------
// The rows of a waiting run's panel
// ---------------------------------------------------------------------------

/// One busy connection in the waiting panel: pid, state, the tab on it.
#[derive(Debug, Clone)]
pub struct BusyRow {
    pub pid: SharedString,
    pub state: ConnState,
    pub tab: Option<EntityId>,
    pub title: SharedString,
}

/// The connections of `id` that hold a run or a pin, for the waiting panel.
pub fn busy_rows(id: Uuid, cx: &App) -> Vec<BusyRow> {
    let connections = ConnectionRegistry::global(cx).read(cx);
    let Some(pool) = connections.pool(id) else { return Vec::new() };
    let engine = connections.profile(id).map_or(Engine::Postgres, |p| p.engine);
    let views = connections.sessions(id);
    let now = Instant::now();
    pool.conns
        .iter()
        .filter(|c| c.holder.is_some())
        .map(|c| {
            let view = views.iter().find(|v| v.key.session == c.session);
            let tab = c.holder.map(|b| EntityId::from(b.0));
            BusyRow {
                pid: view.map(|v| session_id_label(engine, &v.info.session_id)).unwrap_or_default(),
                state: conn_state(c, view, now),
                tab,
                title: tab.and_then(|t| connections.tab_title(t)).unwrap_or_default(),
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// The status bar segment and the popover
// ---------------------------------------------------------------------------

/// The status bar's Connections segment of `id` (none before the pool's
/// first snapshot): database glyph, "Connections 4 · 1 idle" and the "+ UI"
/// chip. `open`: the popover is showing.
pub fn segment(id: Uuid, open: bool, on_click: Rc<dyn Fn(&mut Window, &mut App)>, cx: &App) -> Option<AnyElement> {
    let theme = cx.theme().clone();
    let connections = ConnectionRegistry::global(cx).read(cx);
    let pool = connections.pool(id)?;
    let text = segment_text(pool);
    let title: SharedString = text.title.clone().into();
    Some(
        h_flex()
            .id("pool-segment")
            .test_support()
            .role(gpui_kit::Role::Button)
            .aria_label(SharedString::from(format!("{} · {}", text.main, text.sub)))
            .aria_expanded(open)
            .gap(rems(0.4))
            .h(rems(1.3333))
            .px(rems(0.4))
            .rounded(rems(0.2667))
            .text_color(theme.muted_foreground)
            .when(open, |s| s.bg(theme.muted))
            .hover(|s| s.bg(theme.muted))
            .child(Icon::new(gpui_kit::assets::IconName::Database).xsmall())
            .child(div().text_color(theme.foreground).child(text.main))
            .child("·")
            .child(div().when(text.waiting, |d| d.text_color(theme.warning)).child(text.sub))
            .child(
                div()
                    .flex()
                    .items_center()
                    // 14px tall, 4px sides, 10px medium, a hairline border.
                    .h(rems(0.9333))
                    .px(rems(0.2667))
                    .rounded(rems(0.2))
                    .text_size(rems(0.6667))
                    .font_weight(FontWeight::MEDIUM)
                    .border_1()
                    .border_color(theme.border)
                    .child("+ UI"),
            )
            .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(title.clone()).build(window, cx))
            .on_click(move |_, window, cx| on_click(window, cx))
            .into_any_element(),
    )
}

/// What the popover's links do (the shell's side).
pub struct PopoverActions {
    /// A row's tab link: switch to that tab.
    pub show_tab: Rc<dyn Fn(EntityId, &mut Window, &mut App)>,
    /// "Change the limit in Edit connection…".
    pub edit_limit: Rc<dyn Fn(&mut Window, &mut App)>,
    /// Clicked outside: close the popover.
    pub dismiss: Rc<dyn Fn(&mut Window, &mut App)>,
}

fn section_head(left: &'static str, right: String, theme: &Theme) -> impl IntoElement {
    h_flex()
        .justify_between()
        .px(rems(0.4))
        .pt(rems(0.4))
        .pb(rems(0.1333))
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.muted_foreground)
        .child(left)
        .child(right)
}

fn tab_link(id: ElementId, tab: EntityId, title: SharedString, act: Rc<dyn Fn(EntityId, &mut Window, &mut App)>, theme: &Theme) -> impl IntoElement {
    let tip: SharedString = format!("Switch to {title}").into();
    div()
        .id(id)
        .min_w_0()
        .truncate()
        .text_xs()
        .text_color(theme.primary)
        .cursor_pointer()
        .role(gpui_kit::Role::Link)
        .aria_label(tip.clone())
        .child(title)
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
        .on_click(move |_, window, cx| act(tab, window, cx))
}

/// The Connections popover of `id`: its query connections (state, tab,
/// pid), the UI connection, how assignment works, and the link to the limit.
/// `tabs`: the window's tabs, for fresh titles.
pub fn popover(id: Uuid, tabs: &[TabInfo], actions: PopoverActions, cx: &App) -> AnyElement {
    let theme = cx.theme().clone();
    let connections = ConnectionRegistry::global(cx).read(cx);
    let name = connections.profile(id).map(|p| p.display_name()).unwrap_or_default();
    let engine = connections.profile(id).map_or(Engine::Postgres, |p| p.engine);
    let pool = connections.pool(id).cloned().unwrap_or_default();
    let views = connections.sessions(id);
    let now = Instant::now();
    let title_of = |tab: EntityId| -> SharedString {
        tabs.iter().find(|t| t.id == tab).map(|t| t.title.clone()).or_else(|| connections.tab_title(tab)).unwrap_or_default()
    };
    let rows: Vec<AnyElement> = pool
        .conns
        .iter()
        .map(|c| {
            let view = views.iter().find(|v| v.key.session == c.session);
            let state = conn_state(c, view, now);
            let (tab, note) = match (c.holder, c.last_holder) {
                (Some(t), _) => (Some(EntityId::from(t.0)), None),
                (None, Some(t)) => (Some(EntityId::from(t.0)), Some("Last used by")),
                (None, None) => (None, None),
            };
            let pid = view.map(|v| session_id_label(engine, &v.info.session_id)).unwrap_or_default();
            let n = c.session.number();
            h_flex()
                .id(ElementId::Name(format!("pool-row-{n}").into()))
                .test_support()
                // 42px rows, 6px sides, 10px gaps, as drawn.
                .min_h(rems(2.8))
                .px(rems(0.4))
                .gap(rems(0.6667))
                .rounded(rems(0.4))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(rems(0.1333))
                        .child(
                            h_flex()
                                .gap(rems(0.4))
                                .when_some(c.pin.as_ref().filter(|_| state.pinned()), |r, pin| r.child(pin_glyph(pin, &theme)))
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(state.color(&theme))
                                        .when(!matches!(state, ConnState::Idle(_)), |d| d.font_weight(FontWeight::MEDIUM))
                                        .child(state.text()),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap(rems(0.2667))
                                .min_w_0()
                                .when_some(note, |r, note| r.child(div().text_xs().text_color(theme.muted_foreground).child(note)))
                                .when_some(tab, |r, tab| {
                                    r.child(tab_link(
                                        ElementId::Name(format!("pool-row-tab-{n}").into()),
                                        tab,
                                        title_of(tab),
                                        actions.show_tab.clone(),
                                        &theme,
                                    ))
                                }),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .text_xs()
                        .font_family(theme.mono_font_family.clone())
                        .text_color(theme.muted_foreground)
                        .child(pid),
                )
                .into_any_element()
        })
        .collect();
    // Terminals · Not counted: each terminal tab's own connection, held for
    // the tab's life (phase 6).
    let terminal_rows: Vec<AnyElement> = pool
        .terminals
        .iter()
        .map(|t| {
            let view = views.iter().find(|v| v.key.session == t.session);
            let state = terminal_state(t, view, now);
            let tab = EntityId::from(t.holder.0);
            let pid = view.map(|v| session_id_label(engine, &v.info.session_id)).unwrap_or_default();
            let n = t.session.number();
            h_flex()
                .id(ElementId::Name(format!("pool-terminal-{n}").into()))
                .test_support()
                .min_h(rems(2.8))
                .px(rems(0.4))
                .gap(rems(0.6667))
                .rounded(rems(0.4))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(rems(0.1333))
                        .child(
                            h_flex()
                                .gap(rems(0.4))
                                .when(state.pinned(), |r| r.child(pin_glyph(&Pin::Transaction, &theme)))
                                .child(TERMINAL_ROW)
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(state.color(&theme))
                                        .when(!matches!(state, ConnState::Idle(_)), |d| d.font_weight(FontWeight::MEDIUM))
                                        .child(terminal_state_text(&state)),
                                ),
                        )
                        .child(h_flex().min_w_0().child(tab_link(
                            ElementId::Name(format!("pool-terminal-tab-{n}").into()),
                            tab,
                            title_of(tab),
                            actions.show_tab.clone(),
                            &theme,
                        ))),
                )
                .child(
                    div()
                        .flex_none()
                        .text_xs()
                        .font_family(theme.mono_font_family.clone())
                        .text_color(theme.muted_foreground)
                        .child(pid),
                )
                .into_any_element()
        })
        .collect();
    let ui = connections.ui_connection(id).cloned().unwrap_or_default();
    let ui_state = if ui.busy {
        "Reading".to_string()
    } else if !ui.open {
        "Opens at the first read".to_string()
    } else {
        format!("Idle {}", short_duration(ui.since.map(|t| now.saturating_duration_since(t)).unwrap_or_default()))
    };
    let ui_pid = ui.session_id.as_deref().map(|s| session_id_label(engine, s)).unwrap_or_default();
    let label: SharedString = format!("Connections to {name}").into();
    let (edit, dismiss) = (actions.edit_limit.clone(), actions.dismiss.clone());
    v_flex()
        .id("pool-popover")
        .test_support()
        .role(gpui_kit::Role::Dialog)
        .aria_label(label.clone())
        .occlude()
        // 420px wide, 8px padding and radius, as drawn.
        .w(rems(28.))
        .p(rems(0.5333))
        .gap(rems(0.1333))
        .rounded(rems(0.5333))
        .text_sm()
        .bg(theme.popover)
        .border_1()
        .border_color(theme.border)
        .shadow_lg()
        .child(
            h_flex()
                .justify_between()
                .px(rems(0.4))
                .pt(rems(0.1333))
                .pb(rems(0.2667))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(label))
                .child(div().text_xs().text_color(theme.muted_foreground).child(popover_count(&pool))),
        )
        .child(section_head("For queries", format!("Up to {}", pool.limit), &theme))
        .children(rows)
        .child(div().my_1().h(gpui_kit::px(1.)).bg(theme.border))
        .child(section_head("For the app", "Not counted".into(), &theme))
        .child(
            h_flex()
                .id("pool-ui-row")
                .test_support()
                .min_h(rems(2.8))
                .px(rems(0.4))
                .gap(rems(0.6667))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(rems(0.1333))
                        .child(UI_ROW)
                        .child(div().text_xs().text_color(theme.muted_foreground).child(ui_state)),
                )
                .child(
                    div()
                        .flex_none()
                        .text_xs()
                        .font_family(theme.mono_font_family.clone())
                        .text_color(theme.muted_foreground)
                        .child(ui_pid),
                ),
        )
        .child(div().px(rems(0.4)).py(rems(0.1333)).text_xs().text_color(theme.muted_foreground).child(CANCEL_NOTE))
        .when(!terminal_rows.is_empty(), |p| {
            p.child(div().my_1().h(gpui_kit::px(1.)).bg(theme.border))
                .child(section_head("Terminals", "Not counted".into(), &theme))
                .children(terminal_rows)
        })
        .child(div().my_1().h(gpui_kit::px(1.)).bg(theme.border))
        .child(div().px(rems(0.4)).py(rems(0.1333)).text_xs().text_color(theme.muted_foreground).child(POPOVER_HINT))
        .child(
            div().px(rems(0.2667)).py(rems(0.1333)).child(
                div()
                    .id("pool-edit-limit")
                    .test_support()
                    .role(gpui_kit::Role::Link)
                    .px(rems(0.1333))
                    .text_xs()
                    .text_color(theme.primary)
                    .cursor_pointer()
                    .child("Change the limit in Edit connection…")
                    .on_click(move |_, window, cx| edit(window, cx)),
            ),
        )
        .on_mouse_down_out(move |_, window, cx| dismiss(window, cx))
        .into_any_element()
}

/// The front tab's connection for the status bar: its key and pin, when
/// the tab holds one (running, or pinned).
pub fn front_connection(tab: EntityId, id: Uuid, cx: &App) -> Option<(SessionKey, Option<Pin>)> {
    let connections = ConnectionRegistry::global(cx).read(cx);
    let key = connections.session_of(tab).filter(|k| k.connection == id)?;
    let pin = connections.pool(id)?.conn(key.session)?.pin.clone();
    Some((key, pin))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jnana_db::{Borrower, SessionId};

    fn conn(n: u8, holder: Option<u64>, busy: bool, pin: Option<Pin>) -> PooledConn {
        PooledConn {
            session: SessionId::new(n),
            holder: holder.map(Borrower),
            last_holder: holder.map(Borrower),
            busy,
            busy_since: None,
            pin,
            idle_since: None,
        }
    }

    fn pool(conns: Vec<PooledConn>, waiting: usize) -> PoolSnapshot {
        PoolSnapshot { limit: 4, conns, waiting: (0..waiting as u64).map(|n| Borrower(100 + n)).collect(), opening: 0, terminals: Vec::new() }
    }

    #[test]
    fn segment_copy() {
        let p = pool(
            vec![
                conn(1, Some(1), true, None),
                conn(2, Some(2), false, Some(Pin::Transaction)),
                conn(3, Some(3), false, Some(Pin::State("SET search_path".into()))),
                conn(4, None, false, None),
            ],
            0,
        );
        let t = segment_text(&p);
        assert_eq!((t.main.as_str(), t.sub.as_str(), t.waiting), ("Connections 4", "1 idle", false));
        assert_eq!(t.title, "4 query connections open, 1 idle, up to 4. Plus 1 connection for the schema, not counted.");
        assert_eq!(popover_count(&p), "4 of 4 open · 1 idle");
        let mut busy = p.clone();
        busy.conns[3].holder = Some(Borrower(9));
        busy.waiting = vec![Borrower(10)];
        let t = segment_text(&busy);
        assert_eq!((t.sub.as_str(), t.waiting), ("4 of 4 busy · 1 waiting", true));
        assert_eq!(t.title, "4 of 4 query connections busy; 1 run waiting. Plus 1 connection for the schema, not counted.");
        assert_eq!(waiting_title(&busy), "Waiting for a connection (4 of 4 busy)");
    }

    #[test]
    fn state_copy() {
        assert_eq!(ConnState::Running(Duration::from_secs(4)).text(), "Running 0:04");
        assert_eq!(ConnState::InTransaction(Some(2)).text(), "In transaction, 2 writes");
        assert_eq!(ConnState::InTransaction(Some(1)).text(), "In transaction, 1 write");
        assert_eq!(ConnState::InTransaction(None).text(), "In transaction, writes not counted", "never \"0 writes\"");
        assert_eq!(ConnState::Pinned("SET search_path".into()).text(), "Pinned: SET search_path");
        assert_eq!(ConnState::Idle(Duration::from_secs(72)).text(), "Idle 1m 12s");
        assert_eq!(ConnState::Idle(Duration::from_secs(12)).text(), "Idle 12s");
        assert_eq!(short_duration(Duration::from_secs(300)), "5m");
        assert_eq!(clock(Duration::from_secs(7)), "0:07");
        assert_eq!(clock(Duration::from_secs(3723)), "1:02:03");
    }

    #[test]
    fn states_from_the_pool() {
        let now = Instant::now();
        let mut c = conn(1, Some(1), true, Some(Pin::Transaction));
        c.busy_since = Some(now - Duration::from_secs(4));
        assert_eq!(conn_state(&c, None, now), ConnState::Running(Duration::from_secs(4)), "running wins over its pin");
        c.busy = false;
        assert_eq!(conn_state(&c, None, now), ConnState::InTransaction(Some(0)));
        let idle = PooledConn { idle_since: Some(now - Duration::from_secs(72)), ..conn(2, None, false, None) };
        assert_eq!(conn_state(&idle, None, now), ConnState::Idle(Duration::from_secs(72)));
    }

    #[test]
    fn a_terminal_row_says_running_or_idle_without_a_time() {
        let now = Instant::now();
        let mut t = TerminalConn { session: SessionId::new(101), holder: Borrower(7), busy: true, busy_since: Some(now - Duration::from_secs(3)) };
        let running = terminal_state(&t, None, now);
        assert_eq!(running, ConnState::Running(Duration::from_secs(3)));
        assert_eq!(terminal_state_text(&running), "Running 0:03");
        t.busy = false;
        assert_eq!(terminal_state_text(&terminal_state(&t, None, now)), "Idle");
    }

    #[test]
    fn pin_tooltips() {
        let (t, b) = pin_tip(Engine::Postgres, "25401", &Pin::State("SET search_path".into()));
        assert_eq!((t.as_str(), b), ("Pinned to pid 25401: SET search_path.", "Closing the tab releases it."));
        let (t, b) = pin_tip(Engine::Postgres, "25412", &Pin::Transaction);
        assert_eq!((t.as_str(), b), ("Pinned to pid 25412: transaction open.", "Commit or Roll back releases it."));
        assert_eq!(
            waiting_hint(1),
            "Statement 1 runs as soon as a connection is free: when a run ends, or a transaction is committed or rolled back. Waiting runs go in the order they were started."
        );
    }

    #[test]
    fn the_status_bar_pid_says_what_pins_it() {
        assert_eq!(pid_title(Some(&Pin::State("SET search_path".into()))), "This tab’s connection, pinned by SET search_path");
        assert_eq!(pid_title(Some(&Pin::Transaction)), "This tab’s connection, pinned by its open transaction");
    }
}
