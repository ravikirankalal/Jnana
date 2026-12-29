//! Board `ssh-new-server`: an SSH server whose key no known_hosts file has.
//! Jnana asks before anything secret goes to it: remember the key, connect
//! this once, or cancel. A key that has changed is no question: it is
//! refused, and stands beside the question so that the two can be compared.
//! Then the places that wait for the answer when nobody pressed Connect.
//!
//! Not here: the card (`jnana_ui::system::ActionCard`), the question during
//! Test tunnel (`page`), or how the waiting places are drawn (the parent).

use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, TestSupportExt as _, Window, div, rems};
use jnana_ui::system::{ActionCard, Caption, CopyLine, FactList, LogStep, StatusDot, StepLog, Tone};

use super::{COLUMN, agent_told, place, waiting_header, waiting_row, waiting_strip};
use crate::connection_form::{key, line, part, small, surface};
use crate::{Board, EntryPoint};

pub const SSH_NEW_SERVER: Board = Board {
    id: "ssh-new-server",
    phase: "40",
    title: "An SSH server Jnana meets for the first time",
    note: "The question, and beside it the refusal of a changed key: no button there goes on. Below, a connection that waits for the answer.",
    entry_points: &[
        EntryPoint { place: "Connect, Reconnect or Try again you pressed; Connect or Test in the connection dialog", opens: "the question, at the first server that isn't recorded, before a password, key or code goes to it", new: true },
        EntryPoint { place: "\"Test tunnel\" on the SSH page", opens: "the same question (board ssh-test-tunnel)", new: true },
        EntryPoint { place: "\"Answer…\" in the connection's header, its row in a list, and the strip in a tab", opens: "the question, after a reconnect or an agent's connect met the server", new: true },
        EntryPoint { place: "an agent's connect; a reconnect by itself", opens: "nothing by itself: the connection waits", new: true },
    ],
    size: (960., 1500.),
    root: "ssh-new-server",
    render,
};

/// Made up: no server has it.
const NEW_KEY: &str = "SHA256:Zk3v9QmTq0bW7hYxR2dLcN8sUeF5aPjG1oVtXwHn4Ks";
const JUMP_KEY: &str = "SHA256:b7TnYc1LxGq5RzVwM0eKdJ9uPfS3hAoN6iXtQ8vWm2E";
const OLD_KEY: &str = "SHA256:Hw6pUe2XnBt8KsZyC4mQaR1vLgD7jFoT9iNxV3cYq0M";

const ANSWER: &str = "Its key is like an ID card. Once Jnana remembers it, you are warned if another server ever answers under this name.";
const CHECK: &str = "If you can, compare the fingerprint with the one its administrator gives you. Nothing secret has been sent to it yet.";

fn question(id: &'static str, title: &'static str, facts: FactList, fingerprint: &'static str) -> AnyElement {
    ActionCard::dialog(id, title)
        .line("Jnana connects to this SSH server for the first time.")
        .line(ANSWER)
        .shows(facts)
        .shows(CopyLine::new(key(id, "key"), fingerprint).what("fingerprint"))
        .shows(Caption::new(key(id, "check"), CHECK))
        .shows(Caption::new(key(id, "where"), "Trust and remember adds the key to ~/.ssh/known_hosts, as ssh does."))
        .quiet("Cancel")
        .other("Connect once")
        .primary("Trust and remember")
        .into_any_element()
}

fn first() -> AnyElement {
    let facts = FactList::new("sn-first-facts")
        .fact("Server", "bastion.example.com, port 22")
        .fact("Reached", "directly, as the first SSH host")
        .fact("Key", "ED25519");
    question("sn-first", "Do you trust bastion.example.com?", facts, NEW_KEY)
}

fn jump() -> AnyElement {
    let facts = FactList::new("sn-jump-facts")
        .fact("Server", "jump-2.example.com, port 2222")
        .fact("Reached", "through jump-1.example.com, as jump 2 of 3")
        .fact("Key", "ECDSA, 256 bits");
    question("sn-jump", "Do you trust jump-2.example.com?", facts, JUMP_KEY)
}

/// The key on record is another one: refused, with nothing to agree to.
fn changed(cx: &App) -> AnyElement {
    let p = "sn-changed";
    let head = h_flex()
        .w_full()
        .px(rems(1.))
        .py_1()
        .gap_3()
        .items_center()
        .bg(Tone::Danger.faint(cx))
        .child(StatusDot::new(Tone::Danger))
        .child(Label::new("Couldn’t connect").id(key(p, "title")).text_sm().font_weight(FontWeight::MEDIUM))
        .child(div().flex_1())
        .child(small(key(p, "copy"), "Copy details"));
    let steps = StepLog::chain(key(p, "steps"), "Steps of the tunnel")
        .step(
            LogStep::failed("SSH dana@bastion.example.com:22")
                .detail("Host key changed")
                .help("Another server may be answering in its name. Nothing secret was sent to it. Ask whoever runs the server."),
        )
        .step(LogStep::waiting("Tunnel to db.example.com:5432"));
    let keys = FactList::new(key(p, "keys")).fact_mono("Recorded key (~/.ssh/known_hosts, line 12)", OLD_KEY).fact_mono("Key it showed now", NEW_KEY);
    let after = Caption::new(key(p, "after"), "If its administrator confirms the new key, remove line 12 from the file and connect again.");
    surface(p, COLUMN, cx).child(head).child(v_flex().w_full().px(rems(1.)).py_3().gap_3().child(steps).child(keys).child(after)).into_any_element()
}

const TOLD: &str = r#"{
  "status": "waiting_for_user",
  "connected": false,
  "message": "bastion.example.com is an SSH server Jnana has not met before. Only the user can say, in Jnana, whether to trust it. Nothing ran. Connect again once they have answered."
}"#;

fn waits(cx: &App) -> AnyElement {
    let left = v_flex()
        .w(rems(COLUMN))
        .flex_none()
        .gap_3()
        .child(place("sn-w-header", "The connection's header", waiting_header("sn-header", "bastion.example.com is new", "Answer…", cx)))
        .child(place("sn-w-row", "Its row in a list", waiting_row("sn-list", "bastion.example.com is new: do you trust it?", "Answer…", cx)));
    let right = v_flex()
        .w(rems(COLUMN))
        .flex_none()
        .gap_3()
        .child(place("sn-w-tab", "A tab on it", waiting_strip("sn-tab", "Not connected: bastion.example.com is new, and waits for your answer.", "Answer…", cx)))
        .child(place("sn-w-agent", "What an agent is told", agent_told("sn-agent", TOLD)));
    line(vec![left.into_any_element(), right.into_any_element()])
}

fn render(_: &mut Window, cx: &mut App) -> AnyElement {
    let cx: &App = cx;
    v_flex()
        .id(SSH_NEW_SERVER.root)
        .w_full()
        .items_start()
        .bg(cx.theme().background)
        .px(rems(1.))
        .py(rems(0.8))
        .gap(rems(1.2))
        .child(line(vec![part("sn-h-first", "A new server: a question", first()), part("sn-h-changed", "A changed key: a refusal", changed(cx))]))
        .child(line(vec![part("sn-h-jump", "New, as jump 2 of 3", jump())]))
        .child(part("sn-h-waits", "Nobody pressed Connect: it waits", waits(cx)))
        .test_support()
        .into_any_element()
}
