//! Preferences › Agents › Agents (board AC, approved 16 Dec 2026): one
//! table, one row per allowed client: the bot glyph with its name and
//! program, its status, its Agent mode switch, its one Always allow writes
//! switch with since when (or "Asks"), and Remove. The foot row is the
//! command that adds Jnana to Claude Code. No › and no Jnana's questions
//! (the user, 16 Dec, item 3): Jnana's safety questions never ask on an
//! agent's statement; the write card or Always allow writes decides.
//!
//! An agent's Always allow is Jnana's, not a connection's: one switch
//! covers its writes (code blocks and their commits too) on every
//! connection, Production included; a read-only connection still refuses
//! them. There is no Always allow of the user's own: Jnana never asks the
//! user Allow.

use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::Button,
    h_flex,
    switch::Switch,
    v_flex,
};
use gpui_kit::{AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, div, rems};
use jnana_db::{AllowKind, AllowedClient};
use gpui_kit::base::TestSupportExt as _;
use jnana_ui::{AgentMark, AppPrefs, InfoMark, SettingGroup};

use crate::agents::allow;

/// Remove's tooltip (copy table AC9).
pub const REMOVE_TIP: &str = "Disconnects it and drops its Always allow. It asks again next time.";

/// Always allow writes' ⓘ.
pub const WRITES_INFO: &str =
    "INSERT, UPDATE, MERGE, DELETE, TRUNCATE, CREATE, ALTER, DROP, code blocks, and committing them, on every connection. A read-only connection still refuses them.";

/// Agent mode's ⓘ.
pub const MODE_INFO: &str = "Turns agent mode on for this client on every connection except Production, after restarts too.";

/// The table's column widths: the agent takes the rest.
const STATUS_W: f32 = 6.5;
const MODE_W: f32 = 6.;
const WRITES_W: f32 = 9.;
const ACTION_W: f32 = 4.75;

/// "Since 15:08", "Since 5 Dec".
fn since(stamp: &str) -> String {
    match chrono::DateTime::parse_from_rfc3339(stamp) {
        Ok(at) => {
            let at = at.with_timezone(&chrono::Local);
            if at.date_naive() == chrono::Local::now().date_naive() { format!("Since {}", at.format("%H:%M")) } else { format!("Since {}", at.format("%-d %b")) }
        }
        Err(_) => "On".into(),
    }
}

/// A stored time as a short day: "today", "14 Dec".
fn day(stamp: &str) -> String {
    let Ok(at) = chrono::DateTime::parse_from_rfc3339(stamp) else { return String::new() };
    let at = at.with_timezone(&chrono::Local);
    if at.date_naive() == chrono::Local::now().date_naive() { "today".into() } else { at.format("%-d %b").to_string() }
}

/// The status column: "Connected now", "Last 14 Dec", "Allowed today".
pub fn status_words(connected: bool, c: &AllowedClient) -> String {
    if connected {
        return "Connected now".into();
    }
    match c.last_seen.as_deref() {
        Some(seen) => format!("Last {}", day(seen)),
        None => format!("Allowed {}", day(&c.allowed_at)),
    }
}

/// The head row: Agent, Status, Agent mode ⓘ, Always allow writes ⓘ.
fn head(cx: &App) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let col = |w: Option<f32>| match w {
        Some(w) => h_flex().w(rems(w)).flex_none().gap_1().items_center(),
        None => h_flex().flex_1().min_w_0().gap_1().items_center(),
    };
    h_flex()
        .w_full()
        .gap_3()
        .px_3p5()
        .py_1p5()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(muted)
        .child(col(None).child("Agent"))
        .child(col(Some(STATUS_W)).child("Status"))
        .child(col(Some(MODE_W)).child("Agent mode").child(InfoMark::new("agents-head-mode-info", MODE_INFO)))
        .child(col(Some(WRITES_W)).child("Always allow writes").child(InfoMark::new("agents-head-writes-info", WRITES_INFO)))
        .child(div().w(rems(ACTION_W)).flex_none())
        .into_any_element()
}

/// One client's row.
fn client_row(i: usize, c: AllowedClient, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let prefs = &AppPrefs::global(cx).prefs().agents;
    let connected = crate::agents::is_connected(&c.name, cx);
    let writes = prefs.allowed(&c.name, AllowKind::Writes).map(since);
    let (name, path) = (c.name.clone(), c.path.clone());
    let agent = h_flex()
        .id(SharedString::from(format!("agents-agent-{i}")))
        .flex_1()
        .min_w_0()
        .gap_1p5()
        .items_center()
        .child(AgentMark::new(format!("agents-mark-{i}"), c.name.clone()).small())
        .child(div().flex_none().text_sm().child(c.name.clone()))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_xs()
                .font_family(theme.mono_font_family.clone())
                .text_color(muted)
                .child(if c.path.is_empty() { "Program unknown".to_string() } else { c.path.clone() }),
        );
    let mode = {
        let (n, p) = (name.clone(), path.clone());
        Switch::new(SharedString::from(format!("agents-mode-{i}")))
            .small()
            .checked(c.always_allow)
            .accessibility_label(format!("{}: agent mode", c.name))
            .on_change(move |on: &bool, _, cx| {
                let (on, n, p) = (*on, n.clone(), p.clone());
                AppPrefs::update(cx, move |prefs| {
                    crate::agents::turn_on::set_always_allow(&mut prefs.agents, &n, &p, on);
                });
            })
    };
    let writes_cell = {
        let n = name.clone();
        h_flex()
            .w(rems(WRITES_W))
            .flex_none()
            .gap_2()
            .items_center()
            .child(
                Switch::new(SharedString::from(format!("agents-writes-{i}")))
                    .small()
                    .checked(writes.is_some())
                    .accessibility_label(format!("{}: always allow writes", c.name))
                    .on_change(move |on: &bool, _, cx| allow::set_agent_kind(&n, None, AllowKind::Writes, *on, cx)),
            )
            .child(
                div()
                    .id(SharedString::from(format!("agents-writes-since-{i}")))
                    .test_support()
                    .truncate()
                    .text_xs()
                    .text_color(if writes.is_some() { theme.primary } else { muted })
                    .child(writes.clone().unwrap_or_else(|| "Asks".into())),
            )
    };
    let remove = Button::new(SharedString::from(format!("agents-remove-{i}")))
        .outline()
        .xsmall()
        .label("Remove")
        .tooltip(REMOVE_TIP)
        .on_click(move |_, _, cx| remove_client(&name, &path, cx));
    h_flex()
        .id(SharedString::from(format!("agents-row-{i}")))
        .test_support()
        .w_full()
        .min_h(rems(2.75))
        .gap_3()
        .px_3p5()
        .py_1()
        .items_center()
        .child(agent)
        .child(div().w(rems(STATUS_W)).flex_none().truncate().text_xs().text_color(muted).child(status_words(connected, &c)))
        .child(h_flex().w(rems(MODE_W)).flex_none().child(mode))
        .child(writes_cell)
        .child(h_flex().w(rems(ACTION_W)).flex_none().justify_end().child(remove))
        .into_any_element()
}

/// Remove: disconnects the client, forgets it, and drops its Always allow
/// when no other program of that name is still allowed (Remove's tooltip).
pub fn remove_client(name: &str, path: &str, cx: &mut App) {
    crate::agents::disconnect(name, cx);
    let (n, p) = (name.to_string(), path.to_string());
    AppPrefs::update(cx, move |prefs| prefs.agents.clients.retain(|c| !(c.name == n && c.path == p)));
    if !AppPrefs::global(cx).prefs().agents.clients.iter().any(|c| c.name == name) {
        allow::take_back_agent(name, None, cx);
    }
}

/// The foot row: the command that adds Jnana to Claude Code.
fn command_row(cx: &App) -> AnyElement {
    let theme = cx.theme();
    let command: SharedString = super::agents::connect_command().into();
    let copy = command.to_string();
    h_flex()
        .w_full()
        .min_h(rems(2.75))
        .gap_4()
        .px_3p5()
        .py_1p5()
        .items_center()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(div().text_sm().child("Add to Claude Code"))
                .child(
                    div()
                        .id("agents-command")
                        .truncate()
                        .text_xs()
                        .font_family(theme.mono_font_family.clone())
                        .text_color(theme.muted_foreground)
                        .child(command),
                ),
        )
        .child(Button::new("agents-copy-command").outline().small().label("Copy command").on_click(move |_, _, cx| {
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(copy.clone()));
        }))
        .into_any_element()
}

/// The Agents table: first on the page.
pub fn render(cx: &App) -> AnyElement {
    let theme = cx.theme();
    let clients = AppPrefs::global(cx).prefs().agents.clients.clone();
    let mut group = SettingGroup::new("agents-table").title("Agents").lead("Allowed clients, and what each may run without asking").head(head(cx));
    if clients.is_empty() {
        group = group.row(div().px_3p5().py_2p5().text_sm().text_color(theme.muted_foreground).child("None yet. A client appears when you allow it."));
    }
    for (i, c) in clients.into_iter().enumerate() {
        group = group.row(client_row(i, c, cx));
    }
    group.foot(command_row(cx)).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn since_reads_as_a_time_or_a_day() {
        let now = chrono::Utc::now().to_rfc3339();
        assert!(since(&now).starts_with("Since "), "{}", since(&now));
        assert_eq!(since("2020-03-05T10:00:00Z"), "Since 5 Mar");
        assert_eq!(since("not a time"), "On");
    }

    #[test]
    fn the_status_column_is_short() {
        let c = |seen: Option<&str>| AllowedClient {
            name: "Claude Code".into(),
            path: "/opt/claude".into(),
            allowed_at: chrono::Utc::now().to_rfc3339(),
            last_seen: seen.map(str::to_string),
            always_allow: false,
        };
        assert_eq!(status_words(true, &c(None)), "Connected now");
        assert_eq!(status_words(false, &c(None)), "Allowed today");
        assert_eq!(status_words(false, &c(Some("2020-12-14T10:00:00Z"))), "Last 14 Dec");
    }
}
