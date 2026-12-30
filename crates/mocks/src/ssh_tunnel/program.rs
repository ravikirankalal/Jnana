//! Board `ssh-program`: a server the SSH config reaches through a program
//! (`ProxyCommand`). Jnana shows the command whole, says which file and line
//! it is from, and runs it only once it is allowed for that host. Changed
//! since, it is asked again with both versions. Then the steps while it runs
//! and when it fails, with the program's own words.
//!
//! Not here: the card and the steps (`jnana_ui::system`), or how the waiting
//! places are drawn (the parent).

use std::time::Duration;

use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, TestSupportExt as _, Window, div, rems};
use jnana_ui::system::{ActionCard, Caption, ExactText, LogStep, StatusDot, StepLog, Tone};

use super::{COLUMN, waiting_header};
use crate::connection_form::{key, line, part, small, surface};
use crate::{Board, EntryPoint};

pub const SSH_PROGRAM: Board = Board {
    id: "ssh-program",
    phase: "40",
    title: "A program that opens the way to an SSH server",
    note: "The command is shown whole, however long, as it will run. Nothing runs before it is allowed.",
    entry_points: &[
        EntryPoint { place: "Connect, Reconnect, Test or Test tunnel you pressed, for a host with a ProxyCommand", opens: "the question, the first time and each time the command has changed", new: true },
        EntryPoint { place: "\"Look at it…\" in the connection's header", opens: "the question, during a reconnect by itself or an agent's connect", new: true },
    ],
    size: (960., 1300.),
    root: "ssh-program",
    render,
};

const COMMAND: &str = "/opt/homebrew/bin/cloudflared access ssh --hostname bastion.example.com --log-level info --destination bastion.internal.example.com:22";
const BEFORE: &str = "/opt/homebrew/bin/cloudflared access ssh --hostname bastion.example.com";

/// The file and line, then the command in its box.
fn command(id: &'static str, from: &'static str, text: &'static str) -> AnyElement {
    v_flex().w_full().gap_1().child(Caption::new(key(id, "from"), from)).child(ExactText::new(key(id, "command"), text)).into_any_element()
}

fn asks() -> AnyElement {
    ActionCard::dialog("sp-ask", "Run this program to reach bastion.example.com?")
        .line("Your SSH settings say that a program on this computer opens the way to this server. Jnana runs this program each time it connects to bastion.example.com.")
        .line("Allow it if you, or someone you trust, put it there.")
        .shows(command("sp-ask", "From ~/.ssh/config, line 14", COMMAND))
        .quiet("Not now")
        .primary("Allow for this host")
        .into_any_element()
}

fn changed() -> AnyElement {
    ActionCard::dialog("sp-changed", "The program for bastion.example.com has changed")
        .line("You allowed another command for this server. Jnana runs the new one only if you allow it too.")
        .shows(command("sp-now", "Now, in ~/.ssh/config, line 14", COMMAND))
        .shows(command("sp-before", "Allowed before", BEFORE))
        .quiet("Not now")
        .primary("Allow the new one")
        .into_any_element()
}

/// The line over the steps, then the steps, in the dialog's look.
fn steps(p: &'static str, title: &'static str, failed: bool, button: &'static str, steps: StepLog, cx: &App) -> AnyElement {
    let head = h_flex().w_full().px(rems(1.)).py_1().gap_3().items_center();
    let head = if failed { head.bg(Tone::Danger.faint(cx)).child(StatusDot::new(Tone::Danger)) } else { head };
    let head = head
        .child(Label::new(title).id(key(p, "title")).text_sm().font_weight(FontWeight::MEDIUM))
        .child(div().flex_1())
        .child(small(key(p, "button"), button));
    surface(p, COLUMN, cx).child(head).child(div().w_full().px(rems(1.)).py_3().child(steps)).into_any_element()
}

const PROGRAM: &str = "Run cloudflared";
const SSH: &str = "SSH dana@bastion.example.com";
const TUNNEL: &str = "Tunnel to db.example.com:5432";

fn log(p: &str) -> StepLog {
    StepLog::chain(key(p, "steps"), "Steps of the tunnel")
}

fn running(cx: &App) -> AnyElement {
    let p = "sp-running";
    let log = log(p)
        .step(
            LogStep::running(PROGRAM)
                .detail("no way through yet")
                .time(Duration::from_secs(9))
                .help("It may want you to do something first, such as signing in on a page it opened in your browser.")
                .said("cloudflared said", "A browser window should have opened"),
        )
        .step(LogStep::waiting(SSH))
        .step(LogStep::waiting(TUNNEL));
    steps(p, "Connecting", false, "Stop", log, cx)
}

fn failed(cx: &App) -> AnyElement {
    let p = "sp-failed";
    let log = log(p)
        .step(
            LogStep::failed(PROGRAM)
                .detail("It ended with code 1")
                .time(Duration::from_millis(1240))
                .help("The program couldn’t open the way. Its own words say why; Copy details has them all.")
                .said("cloudflared said", "failed to get token: login expired")
                .fix("Try again", |_, _, _| {}),
        )
        .step(LogStep::waiting(SSH))
        .step(LogStep::waiting(TUNNEL));
    steps(p, "Couldn’t connect", true, "Copy details", log, cx)
}

fn missing(cx: &App) -> AnyElement {
    let p = "sp-missing";
    let log = log(p)
        .step(
            LogStep::failed(PROGRAM)
                .detail("Not found")
                .help("There is no /opt/homebrew/bin/cloudflared on this computer. Install it, or correct ~/.ssh/config, line 14.")
                .fix("Try again", |_, _, _| {}),
        )
        .step(LogStep::waiting(SSH))
        .step(LogStep::waiting(TUNNEL));
    steps(p, "Couldn’t connect", true, "Copy details", log, cx)
}

fn render(_: &mut Window, cx: &mut App) -> AnyElement {
    let cx: &App = cx;
    v_flex()
        .id(SSH_PROGRAM.root)
        .w_full()
        .items_start()
        .bg(cx.theme().background)
        .px(rems(1.))
        .py(rems(0.8))
        .gap(rems(1.2))
        .child(line(vec![part("sp-h-ask", "The first time", asks()), part("sp-h-changed", "The command has changed", changed())]))
        .child(line(vec![part("sp-h-running", "While it runs", running(cx)), part("sp-h-failed", "It failed", failed(cx))]))
        .child(line(vec![
            part("sp-h-missing", "It isn’t installed", missing(cx)),
            part("sp-h-waits", "Nobody pressed Connect: it waits", waiting_header("sp-header", "cloudflared needs your OK", "Look at it…", cx)),
        ]))
        .test_support()
        .into_any_element()
}
