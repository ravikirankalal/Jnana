//! Board `ssh-server-asks`: an SSH server that wants more than a key: a
//! verification code, several answers, Duo's choices, all in the server's own
//! words inside its frame; and what Jnana itself asks for, a key's passphrase
//! or a password that isn't saved, in Jnana's words, with the offer to save
//! it. A code is never offered for saving. During a reconnect nothing pops up.
//!
//! Not here: the frame (`jnana_ui::system::ServerAsk`), the card
//! (`ActionCard`), or how the waiting places are drawn (the parent).

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{ActiveTheme as _, IconName, Sizable as _, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, TestSupportExt as _, Window, rems};
use jnana_ui::system::{ActionCard, FormField, ServerAsk};

use super::{COLUMN, place, waiting_header, waiting_strip};
use crate::connection_form::{Look, Val, boxed, input, key, line, part};
use crate::{Board, EntryPoint};

pub const SSH_SERVER_ASKS: Board = Board {
    id: "ssh-server-asks",
    phase: "40",
    title: "An SSH server that asks: codes, choices, passphrases",
    note: "What stands in the frame is the server's own text, whole. What is hidden while typed is hidden because the server says so.",
    entry_points: &[
        EntryPoint { place: "Connect, Reconnect, Test or Test tunnel you pressed", opens: "the card, when the server asks", new: true },
        EntryPoint { place: "\"Answer…\" in the connection's header and in a tab's strip", opens: "the card, during a reconnect by itself or an agent's connect", new: true },
        EntryPoint { place: "\"Try again\", once the server has stopped waiting", opens: "a new connect, which asks again", new: false },
    ],
    size: (960., 1700.),
    root: "ssh-server-asks",
    render,
};

const SERVER: &str = "bastion.example.com";
const TITLE: &str = "Sign in to bastion.example.com";
const WHOSE: &str = "The words in the frame come from the server, not from Jnana. Your answer goes only to it.";

/// A box that hides what is typed, with its show button.
fn hidden(id: &str, value: Val, cx: &App) -> AnyElement {
    let show = Button::new(key(id, "show")).ghost().xsmall().icon(IconName::Eye).accessibility_label("Show what is typed").w(rems(1.6)).h(rems(1.6));
    boxed(key(id, "box"), value, Some(show.into_any_element()), cx)
}

fn card(id: &'static str, ask: ServerAsk) -> AnyElement {
    ActionCard::dialog(id, TITLE).line(WHOSE).field(ask).quiet("Cancel").primary("Sign in").into_any_element()
}

fn code(cx: &App) -> AnyElement {
    card("sa-code", ServerAsk::new("sa-code-ask", SERVER).question("Verification code:", hidden("sa-code", ("••••", Look::Focused), cx)))
}

fn again(cx: &App) -> AnyElement {
    let ask = ServerAsk::new("sa-again-ask", SERVER)
        .again("The server asks the same again: the last answer was probably wrong, or too late.")
        .question("Verification code:", hidden("sa-again", ("", Look::Focused), cx));
    card("sa-again", ask)
}

fn several(cx: &App) -> AnyElement {
    let ask = ServerAsk::new("sa-several-ask", SERVER)
        .says("Example Corp gateway. Authorised use only.")
        .question("Token serial number:", input(key("sa-several", "serial"), ("EX-20417", Look::Typed), cx))
        .question("Token code:", hidden("sa-several", ("", Look::Focused), cx));
    card("sa-several", ask)
}

fn duo(cx: &App) -> AnyElement {
    let ask = ServerAsk::new("sa-duo-ask", SERVER)
        .says("Duo two-factor login for dana\n\nEnter a passcode or select one of the following options:\n\n 1. Duo Push to XXX-XXX-0142\n 2. Phone call to XXX-XXX-0142\n 3. SMS passcodes to XXX-XXX-0142\n\n")
        .question("Passcode or option (1-3):", input(key("sa-duo", "option"), ("1", Look::Typed), cx));
    card("sa-duo", ask)
}

/// What Jnana asks by itself: no frame, and it can be saved.
fn own(id: &'static str, title: &'static str, about: &'static str, label: &'static str, primary: &'static str, cx: &App) -> AnyElement {
    let field = v_flex()
        .w_full()
        .gap_2()
        .child(FormField::new(label).child(hidden(id, ("", Look::Focused), cx)))
        .child(Checkbox::new(key(id, "save")).label("Save in the keychain").checked(true));
    ActionCard::dialog(id, title).line(about).field(field).quiet("Cancel").primary(primary).into_any_element()
}

fn reconnecting(cx: &App) -> AnyElement {
    let left = place("sa-w-header", "The connection's header", waiting_header("sa-header", "bastion.example.com asks for a code", "Answer…", cx));
    let right = v_flex()
        .w_full()
        .gap_3()
        .child(place(
            "sa-w-tab",
            "A tab on it",
            waiting_strip("sa-tab", "The connection was lost. To reconnect, bastion.example.com asks for a code.", "Answer…", cx),
        ))
        .child(place(
            "sa-w-late",
            "The same, once the server has stopped waiting",
            waiting_strip("sa-late", "Not connected: bastion.example.com stopped waiting for your answer.", "Try again", cx),
        ));
    line(vec![
        v_flex().flex_none().w(rems(COLUMN)).child(left).into_any_element(),
        v_flex().flex_none().w(rems(COLUMN)).child(right).into_any_element(),
    ])
}

fn render(_: &mut Window, cx: &mut App) -> AnyElement {
    let cx: &App = cx;
    let passphrase = own(
        "sa-key",
        "Unlock your SSH key",
        "The key ~/.ssh/id_ed25519 is protected by a passphrase. It stays on this computer; the server never sees it.",
        "Passphrase",
        "Unlock",
        cx,
    );
    let password = own(
        "sa-password",
        TITLE,
        "Jnana has no SSH password saved for dana on this server.",
        "SSH password for dana",
        "Sign in",
        cx,
    );
    v_flex()
        .id(SSH_SERVER_ASKS.root)
        .w_full()
        .items_start()
        .bg(cx.theme().background)
        .px(rems(1.))
        .py(rems(0.8))
        .gap(rems(1.2))
        .child(line(vec![part("sa-h-code", "One code", code(cx)), part("sa-h-again", "Asked again", again(cx))]))
        .child(line(vec![part("sa-h-duo", "Choices in the server's text", duo(cx)), part("sa-h-several", "Several answers, one of them shown", several(cx))]))
        .child(line(vec![part("sa-h-key", "Jnana asks: a passphrase", passphrase), part("sa-h-password", "Jnana asks: a password", password)]))
        .child(part("sa-h-reconnect", "During a reconnect", reconnecting(cx)))
        .test_support()
        .into_any_element()
}
