//! Board `ssh-test-tunnel`: the SSH tunnel page of the connection dialog, with
//! "Test tunnel" beside the switch that turns the tunnel on, and its steps
//! right under it. There it is in sight at every window size, next to what it
//! tests. The footer already has Test, which tries the whole connection: a
//! second test beside it would have to be told from the first.
//!
//! Not here: the dialog's frame and boxes (`connection_form`), the question
//! about a new server (`new_server`), or the steps (`jnana_ui::system`).

use std::time::Duration;

use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, TestSupportExt as _, Window, div, rems};
use jnana_ui::AppIcon;
use jnana_ui::system::{Caption, FormField, IconButton, ListRow, LogStep, SegmentedChoice, StatusDot, StepLog, Tone};

use crate::connection_form::{APART, BODY, Foot, GAP, Look, NAV, PORT, WIDE, column, footer, header, input, key, line, part, rest, small, surface};
use crate::{Board, EntryPoint};

pub const SSH_TEST_TUNNEL: Board = Board {
    id: "ssh-test-tunnel",
    phase: "40",
    title: "SSH tunnel: Test tunnel beside its switch",
    note: "The test stands with what it tests and answers right under it. The fields move down while its steps are open; the page scrolls when it must.",
    entry_points: &[
        EntryPoint { place: "\"Test tunnel\" beside the switch, only while the tunnel is on", opens: "its steps, under the switch", new: true },
        EntryPoint { place: "\"Answer…\" beside a step that asks", opens: "the question again, if its card was closed (boards ssh-new-server, ssh-server-asks, ssh-program)", new: true },
        EntryPoint { place: "Hide steps; a change in any field", opens: "the page without the steps", new: true },
        EntryPoint { place: "SSH tunnel in the dialog's list; \"Edit SSH…\" beside a failed step", opens: "this page", new: false },
    ],
    size: (1760., 1750.),
    root: "ssh-test-tunnel",
    render,
};

/// How the last test stands.
enum Test {
    Off,
    None,
    Running(StepLog),
    Passed(StepLog),
    Failed(StepLog),
}

/// The dialog's pages, this one chosen.
fn pages(p: &str, on: bool, failed: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let row = |id: &str, title: &'static str, held: &'static str| ListRow::new(key(p, id), title).tone(Tone::Muted).summary(Tone::Muted, held);
    let tone = if failed { Tone::Danger } else { Tone::Normal };
    let ssh = ListRow::new(key(p, "page-ssh"), "SSH tunnel").selected(true).tone(tone).summary(tone, if on { "Via bastion.example.com" } else { "Off" });
    let ssh = if failed { ssh.trailing(StatusDot::new(Tone::Danger).label("Failed").id(key(p, "page-failed"))) } else { ssh };
    v_flex()
        .flex_none()
        .w(rems(NAV))
        .h_full()
        .p_2()
        .gap_0p5()
        .bg(theme.sidebar)
        .border_r_1()
        .border_color(theme.border)
        .child(ListRow::new(key(p, "page-connection"), "Connection"))
        .child(row("page-safety", "Safety", "Defaults"))
        .child(ssh)
        .child(row("page-tls", "TLS", "Preferred"))
        .child(row("page-session", "PostgreSQL session", "Default"))
        .child(row("page-connections", "Connections", "Up to 4 for queries"))
        .into_any_element()
}

/// The switch with its words, and the test beside it.
fn top(p: &str, on: bool, running: bool) -> AnyElement {
    let words = v_flex()
        .flex_1()
        .min_w_0()
        .child(Label::new("Connect through an SSH tunnel").id(key(p, "switch-words")).text_sm().font_weight(FontWeight::MEDIUM))
        .child(Caption::new(key(p, "switch-note"), "Jnana opens the tunnel, then reaches the host on the Connection page through it."));
    let test = on.then(|| Button::new(key(p, "test-tunnel")).outline().small().label("Test tunnel").disabled(running));
    h_flex()
        .w_full()
        .gap_3()
        .items_center()
        .child(words)
        .children(test)
        .child(Switch::new(key(p, "switch")).checked(on).accessibility_label("Connect through an SSH tunnel"))
        .into_any_element()
}

/// The test's outcome and its steps, in a box of their own.
fn answer(p: &str, title: &'static str, tone: Option<Tone>, steps: StepLog, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let head = h_flex().w_full().h(rems(1.8)).px_3().gap_2().items_center();
    let head = match tone {
        Some(tone) => head.bg(tone.faint(cx)).child(StatusDot::new(tone)),
        None => head,
    };
    let head = head.child(Label::new(title).id(key(p, "end")).text_sm().font_weight(FontWeight::MEDIUM)).child(div().flex_1());
    let head = match tone {
        Some(_) => head.child(small(key(p, "copy"), "Copy details")).child(IconButton::in_bar(key(p, "hide"), AppIcon::Expanded, "Hide steps")),
        None => head.child(small(key(p, "stop"), "Stop")),
    };
    v_flex()
        .w_full()
        .flex_none()
        .border_1()
        .border_color(theme.border)
        .rounded(theme.radius)
        .overflow_hidden()
        .child(head)
        .child(div().w_full().px_3().py_1().child(steps))
        .into_any_element()
}

/// Where the tunnel goes and who signs in.
fn fields(p: &str, cx: &App) -> AnyElement {
    let row = || h_flex().w_full().items_start().gap(rems(GAP));
    let sign_in = SegmentedChoice::new(key(p, "auth"), 0, |_, _, _| {}).option("Key file").option("Agent").option("Password");
    v_flex()
        .w_full()
        .gap(rems(APART))
        .child(
            row()
                .child(rest(FormField::new("SSH host").child(input(key(p, "ssh-host"), ("bastion.example.com", Look::Typed), cx))))
                .child(column(PORT, FormField::new("Port").child(input(key(p, "ssh-port"), ("22", Look::Placeholder), cx)))),
        )
        .child(
            row()
                .child(rest(FormField::new("User").child(input(key(p, "ssh-user"), ("dana", Look::Typed), cx))))
                .child(div().flex_none().child(FormField::new("Sign in with").child(sign_in))),
        )
        .child(FormField::new("Key file").child(input(key(p, "ssh-key"), ("~/.ssh/id_ed25519", Look::Typed), cx)))
        .child(FormField::new("Jump hosts").child(IconButton::labelled(key(p, "add-jump"), AppIcon::Add, "Add jump host")))
        .into_any_element()
}

fn dialog(p: &'static str, test: Test, cx: &App) -> AnyElement {
    let on = !matches!(test, Test::Off);
    let (running, failed) = (matches!(test, Test::Running(_)), matches!(test, Test::Failed(_)));
    let steps = match test {
        Test::Off | Test::None => None,
        Test::Running(steps) => Some(answer(p, "Testing the tunnel", None, steps, cx)),
        Test::Passed(steps) => Some(answer(p, "The tunnel works", Some(Tone::Success), steps, cx)),
        Test::Failed(steps) => Some(answer(p, "The tunnel doesn’t work", Some(Tone::Danger), steps, cx)),
    };
    let page = v_flex()
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_hidden()
        .px(rems(1.))
        .pt(rems(0.8))
        .gap(rems(APART))
        .child(top(p, on, running))
        .children(steps)
        .children(on.then(|| fields(p, cx)));
    let foot = Foot::New(false);
    let body = h_flex().w_full().h(rems(BODY)).items_start().child(pages(p, on, failed, cx)).child(page);
    surface(p, WIDE, cx).child(header(p, &foot, cx)).child(body).child(footer(p, &foot, cx)).into_any_element()
}

fn log(p: &str) -> StepLog {
    StepLog::chain(key(p, "steps"), "Steps of the tunnel")
}

const SSH: &str = "SSH dana@bastion.example.com:22";
const TUNNEL: &str = "Tunnel to db.example.com:5432";

fn asking(cx: &App) -> AnyElement {
    let p = "st-asking";
    let steps = log(p)
        .step(LogStep::asking(SSH).detail("New server").help("Jnana hasn’t met this server before. Nothing secret has been sent to it.").fix("Answer…", |_, _, _| {}))
        .step(LogStep::waiting(TUNNEL));
    dialog(p, Test::Running(steps), cx)
}

fn passed(cx: &App) -> AnyElement {
    let p = "st-passed";
    let steps = log(p)
        .step(LogStep::passed(SSH).detail("New server, now remembered").time(Duration::from_millis(310)))
        .step(LogStep::passed(TUNNEL).time(Duration::from_millis(22)));
    dialog(p, Test::Passed(steps), cx)
}

fn failed(cx: &App) -> AnyElement {
    let p = "st-failed";
    let steps = log(p)
        .step(LogStep::passed(SSH).time(Duration::from_millis(240)))
        .step(LogStep::failed(TUNNEL).detail("Nothing listening").time(Duration::from_millis(18)).help("The SSH server is fine, but it can’t reach the database. Check the host and port on the Connection page."));
    dialog(p, Test::Failed(steps), cx)
}

fn render(_: &mut Window, cx: &mut App) -> AnyElement {
    let cx: &App = cx;
    v_flex()
        .id(SSH_TEST_TUNNEL.root)
        .w_full()
        .items_start()
        .bg(cx.theme().background)
        .px(rems(1.))
        .py(rems(0.8))
        .gap(rems(1.2))
        .child(line(vec![part("st-h-on", "On, not tested", dialog("st-on", Test::None, cx)), part("st-h-asking", "Testing: a new server asks", asking(cx))]))
        .child(line(vec![part("st-h-passed", "It works", passed(cx)), part("st-h-failed", "It doesn’t", failed(cx))]))
        .child(part("st-h-off", "Off", dialog("st-off", Test::Off, cx)))
        .test_support()
        .into_any_element()
}
