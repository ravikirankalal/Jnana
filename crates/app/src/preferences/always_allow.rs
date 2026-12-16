//! Preferences › Agents › Always allow (canvas "Allow and Always allow",
//! board Prefs): what runs without asking, per connection. Yours (my
//! commits, statements that commit by themselves, every-row writes, DROP)
//! and each agent's writes (one kind since 16 Dec), each a switch with
//! since when, a Revoke per row, and an agent row that opens which of
//! Jnana's questions its writes cover. Yours never apply on Production; an
//! agent's do (16 Dec), so its Production rows show.

use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, button::Button, h_flex, switch::Switch, v_flex};
use gpui_kit::{
    AnyElement, App, FontWeight, Global, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, div, prelude::FluentBuilder as _, rems,
};
use jnana_connections::ConnectionRegistry;
use jnana_db::{AllowKind, CoveredQuestion, Environment, YourAllow};
use jnana_ui::AppPrefs;
use uuid::Uuid;

use crate::agents::allow;

/// The agent row whose questions are open.
#[derive(Default)]
struct Open(Option<(String, Uuid)>);
impl Global for Open {}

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

const YOURS: [(YourAllow, &str); 4] = [
    (YourAllow::Commits, "My commits"),
    (YourAllow::ImplicitCommits, "Statements that commit by themselves"),
    (YourAllow::EveryRowWrites, "UPDATE or DELETE on every row"),
    (YourAllow::Drop, "DROP"),
];

/// The kinds an agent's row shows: one, its writes (16 Dec: one write
/// card; the agent never asks to commit: a write allowed carries its
/// commit, so there is no Commits switch).
const AGENT_KINDS: [AllowKind; 1] = [AllowKind::Writes];

fn kind_head(kind: AllowKind) -> &'static str {
    match kind {
        AllowKind::Writes => "Writes · INSERT, UPDATE, MERGE, DELETE, TRUNCATE, CREATE, ALTER, DROP, and committing them",
    }
}

fn kind_name(kind: AllowKind) -> &'static str {
    match kind {
        AllowKind::Writes => "Writes",
    }
}

/// A connection Always allow may show: known, and for yours not
/// Production (yours never apply there; an agent's do, 16 Dec).
fn shown(connection: Uuid, agent: bool, cx: &App) -> Option<(String, String)> {
    let profile = ConnectionRegistry::global(cx).read(cx).profile(connection)?.clone();
    if !agent && profile.environment == Some(Environment::Production) {
        return None;
    }
    let env = profile.environment.map_or("No environment", |e| e.label());
    Some((profile.display_name(), env.to_string()))
}

/// One switch cell: the switch, then "Since 16:58" (tinted by its owner)
/// or "Asks".
fn cell(id: SharedString, label: String, on: Option<&String>, agent: bool, cx: &App, change: impl Fn(bool, &mut App) + 'static) -> AnyElement {
    let theme = cx.theme();
    let word = on.map_or_else(|| "Asks".to_string(), |s| since(s));
    let tone = match (on.is_some(), agent) {
        (true, true) => theme.primary,
        (true, false) => theme.foreground,
        _ => theme.muted_foreground,
    };
    h_flex()
        .flex_1()
        .min_w_0()
        .gap_2()
        .child(Switch::new(id).small().checked(on.is_some()).accessibility_label(label).on_change(move |v: &bool, _, cx| change(*v, cx)))
        .child(div().truncate().text_xs().text_color(tone).child(word))
        .into_any_element()
}

fn head_row(first: &'static str, heads: Vec<&'static str>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    h_flex()
        .gap_3()
        .pl_3p5()
        .pr_2p5()
        .py_1p5()
        .bg(theme.muted)
        .text_xs()
        .text_color(theme.muted_foreground)
        .child(div().w(rems(10.5)).flex_none().child(first))
        .children(heads.into_iter().map(|h| div().flex_1().min_w_0().child(h)))
        .child(div().w(rems(5.5)).flex_none())
        .into_any_element()
}

pub fn render(cx: &App) -> AnyElement {
    let theme = cx.theme().clone();
    let prefs = AppPrefs::global(cx).prefs().agents.clone();
    let muted = theme.muted_foreground;
    let note = |text: &'static str| div().text_sm().text_color(muted).child(text);
    let table = || v_flex().border_1().border_color(theme.border).rounded(theme.radius_lg).overflow_hidden();

    // Yours.
    let yours: Vec<AnyElement> = prefs
        .your_allow
        .iter()
        .filter(|(_, m)| !m.is_empty())
        .filter_map(|(id, m)| shown(*id, false, cx).map(|(name, env)| (*id, name, env, m.clone())))
        .map(|(id, name, env, m)| {
            h_flex()
                .gap_3()
                .min_h(rems(2.75))
                .pl_3p5()
                .pr_2p5()
                .py_1()
                .border_t_1()
                .border_color(theme.border)
                .child(v_flex().w(rems(10.5)).flex_none().child(div().truncate().text_sm().child(name.clone())).child(div().text_xs().text_color(muted).child(env)))
                .children(YOURS.iter().map(|(what, label)| {
                    let what = *what;
                    cell(SharedString::from(format!("allow-you-{id}-{what:?}")), format!("{label}, you on {name}"), m.get(&what), false, cx, move |on, cx| {
                        allow::set_yours(id, what, on, cx)
                    })
                }))
                .child(
                    h_flex().w(rems(5.5)).flex_none().justify_end().child(
                        Button::new(SharedString::from(format!("allow-you-back-{id}"))).outline().xsmall().label("Revoke").on_click(move |_, _, cx| allow::take_back_yours(id, cx)),
                    ),
                )
                .into_any_element()
        })
        .collect();
    let yours_box = v_flex()
        .gap_2()
        .child(h_flex().gap_2().child(div().text_sm().font_weight(FontWeight::MEDIUM).child("Yours")).child(note("Set with Always allow on your own Commit bar or Jnana’s questions.")))
        .map(|d| {
            if yours.is_empty() {
                d.child(note("Nothing yet: your commits and Jnana’s questions ask every time."))
            } else {
                d.child(table().child(head_row("Connection", YOURS.iter().map(|(_, h)| *h).collect(), cx)).children(yours))
            }
        });

    // Agents.
    let open = cx.try_global::<Open>().and_then(|o| o.0.clone());
    let agents: Vec<AnyElement> = prefs
        .agent_allow
        .iter()
        .filter(|a| !a.kinds.is_empty())
        .filter_map(|a| shown(a.connection, true, cx).map(|(name, env)| (a.clone(), name, env)))
        .enumerate()
        .map(|(i, (a, name, env))| {
            let id = a.connection;
            let is_open = open.as_ref().is_some_and(|(n, c)| *n == a.agent && *c == id);
            let key = (a.agent.clone(), id);
            let row = h_flex()
                .gap_3()
                .min_h(rems(2.75))
                .pl_3p5()
                .pr_2p5()
                .py_1()
                .child(
                    h_flex()
                        .id(SharedString::from(format!("allow-agent-open-{i}")))
                        .w(rems(10.5))
                        .flex_none()
                        .gap_1p5()
                        .cursor_pointer()
                        .child(
                            gpui_kit::component::Icon::new(if is_open { gpui_kit::component::IconName::ChevronDown } else { gpui_kit::component::IconName::ChevronRight })
                                .xsmall()
                                .text_color(muted),
                        )
                        .child(v_flex().min_w_0().child(div().truncate().text_sm().text_color(theme.primary).child(a.agent.clone())).child(div().truncate().text_xs().text_color(muted).child(format!("{name} · {env}"))))
                        .on_click(move |_, window, cx| {
                            let next = if cx.try_global::<Open>().and_then(|o| o.0.clone()).as_ref() == Some(&key) { None } else { Some(key.clone()) };
                            cx.set_global(Open(next));
                            window.refresh();
                        }),
                )
                .children(AGENT_KINDS.into_iter().map(|kind| {
                    let agent = a.agent.clone();
                    cell(
                        SharedString::from(format!("allow-agent-{i}-{kind:?}")),
                        format!("{}, {} on {name}", kind_name(kind), a.agent),
                        a.kinds.get(&kind),
                        true,
                        cx,
                        move |on, cx| allow::set_agent_kind(&agent, id, kind, on, cx),
                    )
                }))
                .child({
                    let agent = a.agent.clone();
                    h_flex().w(rems(5.5)).flex_none().justify_end().child(
                        Button::new(SharedString::from(format!("allow-agent-back-{i}"))).outline().xsmall().label("Revoke").on_click(move |_, _, cx| allow::take_back_agent(&agent, id, cx)),
                    )
                });
            v_flex()
                .border_t_1()
                .border_color(theme.border)
                .when(is_open, |d| d.bg(jnana_ui::tokens::agent_tint(cx)))
                .child(row)
                .when(is_open, |d| d.child(questions_panel(i, &a, &name, cx)))
                .into_any_element()
        })
        .collect();
    let agents_box = v_flex()
        .gap_2()
        .child(h_flex().gap_2().child(div().text_sm().font_weight(FontWeight::MEDIUM).child("Agents")).child(note("One agent on one connection. A write allowed carries its commit: the agent never asks to commit.")))
        .map(|d| {
            if agents.is_empty() {
                d.child(note("Nothing yet. An agent’s write card offers Always allow."))
            } else {
                d.child(table().child(head_row("Agent, connection", AGENT_KINDS.into_iter().map(kind_head).collect(), cx)).children(agents))
            }
        });

    v_flex()
        .gap_3()
        .child(
            v_flex()
                .gap_0p5()
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child("Always allow"))
                .child(note("What runs without asking, per connection. Yours and each agent’s are separate. Yours never apply on Production; an agent’s do.")),
        )
        .child(yours_box)
        .child(agents_box)
        .into_any_element()
}

/// Which of Jnana's questions each kind covers, for one agent on one
/// connection: a switch each (off by default, needs its kind), and the
/// ones that always ask.
fn questions_panel(i: usize, a: &jnana_db::AgentAllow, conn: &str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let row = |q: SharedString, by: SharedString, control: Option<AnyElement>, dim: bool| {
        h_flex()
            .gap_3()
            .py_1()
            .child(div().flex_1().min_w_0().text_sm().when(dim, |d| d.text_color(muted)).child(q))
            .child(div().w(rems(16.)).flex_none().text_xs().text_color(muted).child(by))
            .child(div().w(rems(2.5)).flex_none().children(control))
    };
    let switches = CoveredQuestion::ALL.into_iter().map(|q| {
        let kind_on = a.kinds.contains_key(&q.kind());
        let on = a.questions.contains_key(&q);
        let (agent, id) = (a.agent.clone(), a.connection);
        let control = Switch::new(SharedString::from(format!("allow-q-{i}-{q:?}")))
            .small()
            .checked(on)
            .disabled(!kind_on)
            .accessibility_label(format!("{} for {} on {conn}", allow::question_label(q), a.agent))
            .on_change(move |v: &bool, _, cx| {
                allow::set_agent_question(&agent, id, q, *v, cx);
            })
            .into_any_element();
        row(allow::question_label(q).into(), format!("Covered by {} when on", kind_name(q.kind())).into(), Some(control), false).into_any_element()
    });
    let fixed = [
        ("Statements that commit by themselves", "Included in Writes: no switch of its own"),
        ("PL/SQL, DO blocks, procedure calls", "Included in Writes: no switch of their own"),
        ("A transaction with your writes in it", "Always asks: it’s yours too"),
        ("Closing or reconnecting with a transaction open", "Always asks: you started it"),
    ]
    .into_iter()
    .enumerate()
    .map(|(n, (q, by))| row(q.into(), by.into(), None, n > 0).into_any_element());
    v_flex()
        .mx_2p5()
        .mb_2p5()
        .ml_3p5()
        .px_3()
        .py_2p5()
        .gap_1()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .bg(theme.popover)
        .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(format!("Jnana’s questions for {} on {conn}", a.agent)))
        .child(div().text_xs().text_color(muted).child("Off: Jnana asks with Run anyway, even when the kind is always allowed. A switch needs its kind on."))
        .children(switches)
        .children(fixed)
        .into_any_element()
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
        assert_eq!(kind_name(AllowKind::Writes), "Writes");
        assert_eq!(AGENT_KINDS, [AllowKind::Writes], "one Writes column per agent");
    }
}
