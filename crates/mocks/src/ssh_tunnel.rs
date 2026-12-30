//! The boards of an SSH tunnel that needs the person: a server never seen
//! before (`new_server`), a server that asks (`server_asks`), a program the
//! SSH config runs to reach one (`program`), and the page where a tunnel is
//! set up and tested (`page`). Here only what they share: how a connection
//! that waits for an answer looks where nothing may pop up by itself (its
//! header, its row in a list, the strip in a tab, what an agent is told).
//!
//! Design plan for the four (the frontend-design process, inside Jnana's
//! tokens):
//! - Colour: none new. The two still bars and the warning tone mean "waits
//!   for you"; danger only for what went wrong; the question itself is
//!   neutral, so a first meeting never looks like an alarm.
//! - Type: Jnana's words in the interface's face; whatever comes from outside
//!   (a key, a server, a program, a file) in the code face, in a box.
//! - Layout: one card, one question: what it is, what the answer rests on,
//!   the buttons. Cancel is first and has the keyboard.
//! - One idea: words that aren't Jnana's stand in a box with their owner's
//!   name, so nobody types a password for a stranger's sentence.
//!
//! Reviewed against the defaults it could fall into: a red shield over every
//! new server teaches people to click it away; a "Learn more" link leaves the
//! first-time user without the one sentence that matters.
//!
//! Not here: the card, the steps and the server's frame
//! (`jnana_ui::system`), or the dialog's own frame (`connection_form`).

use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, FontWeight, IntoElement, ParentElement as _, Styled as _, div, rems};
use jnana_db::{EngineMark, Environment};
use jnana_ui::system::{Band, Caption, ExactText, ListRow, MarkColumn, MarkKind, StateMark, Tone};
use jnana_ui::{AppIcon, engine_icon, environment_color};

use crate::connection_form::key;

pub mod new_server;
pub mod page;
pub mod program;
pub mod server_asks;

/// A state's column: a card's width.
const COLUMN: f32 = 28.;

/// The words over one of several places drawn together.
fn place(id: &'static str, words: &'static str, body: AnyElement) -> AnyElement {
    v_flex().w_full().gap_1().child(Caption::new(id, words)).child(body).into_any_element()
}

/// The connection's header over a left panel, while it waits.
fn waiting_header(p: &str, words: &'static str, button: &'static str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let first = h_flex()
        .w_full()
        .gap_1p5()
        .items_center()
        .child(MarkColumn::new(engine_icon(EngineMark::Postgres, cx).small()))
        .child(Label::new("Shop").id(key(p, "name")).text_sm().font_weight(FontWeight::SEMIBOLD))
        .child(Label::new(Environment::Staging.label()).id(key(p, "env")).text_xs().text_color(environment_color(Environment::Staging, theme)))
        .child(div().flex_1())
        .child(MarkColumn::new(Icon::new(AppIcon::Expanded).xsmall().text_color(theme.muted_foreground)));
    let second = h_flex()
        .w_full()
        .gap_1p5()
        .items_center()
        .child(div().flex_none().w(rems(1.)))
        .child(div().flex_1().min_w_0().child(Label::new(words).id(key(p, "words")).truncate().text_xs().text_color(Tone::Warning.fg(cx))))
        .child(Button::new(key(p, "answer")).outline().xsmall().label(button))
        .child(MarkColumn::new(StateMark::new(MarkKind::Waiting).tight()));
    v_flex()
        .w(rems(24.))
        .px_2()
        .py_2()
        .gap_1()
        .bg(theme.sidebar)
        .border_1()
        .border_color(theme.border)
        .child(first)
        .child(second)
        .into_any_element()
}

/// Its row where connections are listed.
fn waiting_row(p: &str, words: &'static str, button: &'static str, cx: &App) -> AnyElement {
    let row = ListRow::new(key(p, "row"), "Shop")
        .leading(engine_icon(EngineMark::Postgres, cx).small())
        .summary(Tone::Warning, words)
        .trailing(Button::new(key(p, "row-answer")).outline().small().label(button));
    div().w_full().child(row).into_any_element()
}

/// The strip over a tab's results while its connection waits.
fn waiting_strip(p: &str, words: &'static str, button: &'static str, cx: &App) -> AnyElement {
    Band::sub_header(key(p, "strip"))
        .tone(Tone::Warning)
        .child(StateMark::new(MarkKind::Waiting).tight())
        .child(div().flex_1().min_w_0().child(Label::new(words).id(key(p, "strip-words")).text_xs().text_color(cx.theme().foreground)))
        .child(Button::new(key(p, "strip-answer")).outline().xsmall().label(button))
        .into_any_element()
}

/// The answer an agent's connect gets meanwhile.
fn agent_told(p: &str, answer: &'static str) -> AnyElement {
    ExactText::new(key(p, "told"), answer).into_any_element()
}
