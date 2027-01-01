//! The agents' status in the shell: whether an agent is connected, and the
//! status bar's pill that says so (mockup "The agent works in a terminal
//! tab"), with Disconnect.
//!
//! Not here: the hub's clients (hub_clients.rs), the connect toast
//! (hello.rs), the agent details (details.rs).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex};
#[cfg(any(test, feature = "test-support"))]
use gpui_kit::AppContext as _;
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div,
    prelude::FluentBuilder as _,
};

use super::labels::shown_name;
use super::Hub;

/// "Claude Code connected" with Disconnect, while an agent is connected.
/// Whether any agent is connected now (the rail's Agent icon and the
/// status bar's top line turn the accent colour).
pub fn any_connected(cx: &App) -> bool {
    Hub::try_global(cx).is_some_and(|h| !h.read(cx).connected().is_empty())
}

/// Board AG: an agent has connected since Jnana started (connected now,
/// or left since).
pub fn ever_connected(cx: &App) -> bool {
    Hub::try_global(cx).is_some_and(|h| h.read(cx).ever_connected)
}

/// The name and connection of a connected agent other than on
/// `connection` (board AG, AGL8: "Qa3Bot is connected, on Maria"): the
/// connection it holds, when it holds one.
pub fn connected_elsewhere(connection: uuid::Uuid, cx: &App) -> Option<(String, Vec<uuid::Uuid>)> {
    let hub = Hub::try_global(cx)?;
    let h = hub.read(cx);
    let s = h.sessions.all().iter().find(|s| s.held_by.is_some())?;
    // QA Run 12 item 5: every connection it is on (what it holds and where
    // its terminals are), in that order, never just the first.
    let mut on: Vec<uuid::Uuid> = Vec::new();
    let terminals = s.held_by.map(|client| h.terminals(client)).unwrap_or_default();
    for c in s.holds.iter().map(|(c, _)| *c).chain(terminals.iter().map(|t| t.read(cx).connection())) {
        if c != connection && !on.contains(&c) {
            on.push(c);
        }
    }
    Some((s.label().to_string(), on))
}

#[doc(hidden)]
/// Tests: as if an agent had connected this run.
#[cfg(any(test, feature = "test-support"))]
pub fn set_ever_connected_for_test(cx: &mut App) {
    let hub = match Hub::try_global(cx) {
        Some(hub) => hub,
        None => {
            let hub = cx.new(|_| Hub::default());
            cx.set_global(super::GlobalHub(hub.clone()));
            hub
        }
    };
    hub.update(cx, |h, cx| {
        h.ever_connected = true;
        cx.notify();
    });
    cx.refresh_windows();
}

/// `session`: the agent status of the connection in front (canvas
/// agent-status: "Claude Code · active on Local Postgres", "… not
/// connected · holds Local Postgres"), which the pill says when given. A
/// session that left still holding shows the pill without Disconnect.
/// `agent_txn`: "Qa21Bot has a transaction open on Shop" while the front
/// connection's agent has its own transaction open (board LN6).
/// The status bar's words for an agent's wait (board LN4/LN7).
pub(crate) fn status_wait_words(agent: &str, conn: &str, commit: bool) -> String {
    if commit { format!("{agent} is waiting for your Commit or Roll back on {conn}") } else { format!("{agent} is waiting for your OK on {conn}") }
}

/// `front`: the connection in front, whose wait the pill names first.
pub fn status_pill(
    session: Option<(String, jnana_ui::AgentTone)>,
    agent_txn: Option<String>,
    front: Option<uuid::Uuid>,
    open: impl Fn(&mut gpui_kit::Window, &mut App) + 'static,
    cx: &App,
) -> Option<AnyElement> {
    let hub = Hub::try_global(cx)?;
    // 17g: the agents by their registered names.
    let names = hub.read(cx).connected_labels();
    if names.is_empty() {
        let (text, tone) = session.filter(|(_, tone)| *tone == jnana_ui::AgentTone::Left)?;
        let theme = cx.theme();
        return Some(
            h_flex()
                .id("agent-status")
                .role(gpui_kit::Role::Label)
                .aria_label(SharedString::from(text.clone()))
                .aria_value(SharedString::from(text.clone()))
                .px_2()
                .mx_1()
                .gap_1p5()
                .rounded(theme.radius)
                .bg(theme.selection)
                .text_xs()
                .text_color(theme.foreground)
                .child(jnana_ui::agent_status::agent_dot(tone, 0.375, cx))
                .child(text)
                .into_any_element(),
        );
    }
    let first = names.first()?.clone();
    let theme = cx.theme();
    // A write waiting for the user's OK (phase 10) or an agent waiting on
    // the user's Commit (14a, board LN4: the Commit bar's words) says so,
    // and where. Run 6 (LN7): the front connection's wait first, as header
    // line 2 names it; another connection's only when the front has none.
    let waiting = crate::agent_steps::AgentSteps::try_global(cx).and_then(|s| s.read(cx).wait_first(front)).map(|(id, agent, commit)| {
        let conn = jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(id).map(|p| p.display_name()).unwrap_or_default();
        let agent = if agent.is_empty() { first.clone() } else { shown_name(Some(id), &agent, cx) };
        status_wait_words(&agent, &conn, commit)
    });
    // Board LN6: else the agent's own open transaction on the front
    // connection, nobody waiting: the ring, muted words.
    let txn = agent_txn.filter(|_| waiting.is_none());
    // A waiting OK or Commit anywhere comes first; else the front
    // connection's session status.
    let tone = match (&waiting, &session) {
        (Some(_), _) => jnana_ui::AgentTone::Waiting,
        (None, Some((_, tone))) => *tone,
        (None, None) => jnana_ui::AgentTone::Active,
    };
    let text: SharedString = match (waiting.as_ref().or(txn.as_ref()), &session, names.len()) {
        (Some(w), _, _) => w.clone().into(),
        (None, Some((s, _)), 1) => s.clone().into(),
        (None, _, 1) => format!("{first} connected").into(),
        (None, _, n) => format!("{n} agents connected").into(),
    };
    let dot = match &txn {
        Some(_) => jnana_ui::StateMark::new(jnana_ui::MarkKind::Uncommitted).tight().into_any_element(),
        None => jnana_ui::agent_status::agent_dot(tone, 0.375, cx).into_any_element(),
    };
    let muted = cx.theme().muted_foreground;
    // 17g (entry points board): the agent's mark in the pill opens its
    // AgentDetails, when the pill speaks of one agent.
    let details = (names.len() == 1).then(|| jnana_ui::agent_details("agent-pill", &first, cx).trigger(jnana_ui::AgentTrigger::Mark));
    Some(
        h_flex()
            .id("agent-status")
            .px_2()
            .mx_1()
            .gap_1p5()
            .rounded(theme.radius)
            .bg(theme.selection)
            .text_xs()
            .text_color(theme.foreground)
            .children(details)
            // Phase 20 (EP4): the dot and the words open the Agent panel,
            // with the step waiting for the user selected, its terminal in
            // front and its block flashed. Disconnect stays its own button.
            .child(
                h_flex()
                    .id("agent-status-open")
                    .test_support()
                    .role(gpui_kit::Role::Button)
                    .aria_label(text.clone())
                    .gap_1p5()
                    .items_center()
                    .cursor_pointer()
                    .child(dot)
                    .child(div().when(txn.is_some(), |d| d.text_color(muted)).child(text.clone()))
                    .on_click(move |_, window, cx| open(window, cx)),
            )
            .child(Button::new("agent-disconnect").outline().xsmall().label("Disconnect").on_click(move |_, _, cx| {
                Hub::global(cx).update(cx, |h, cx| h.disconnect_all(cx));
            }))
            .into_any_element(),
    )
}

/// Disconnects every client of that name (Preferences › Agents).
pub fn disconnect(name: &str, cx: &mut App) {
    if let Some(hub) = Hub::try_global(cx) {
        hub.update(cx, |h, cx| h.disconnect(name, cx));
    }
}

/// Whether a client of that name is connected now.
pub fn is_connected(name: &str, cx: &App) -> bool {
    Hub::try_global(cx).is_some_and(|h| h.read(cx).is_connected(name))
}
