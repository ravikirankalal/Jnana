//! Board `status-name`: the connection's name at the front of the status bar,
//! at all times (the user approved it on 1 Jan 2027).
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. The name in full ink, the environment's word in the
//!   connection header's colour.
//! - Type: the bar's own size; the name a step stronger.
//! - Layout: after the connection's mark, before the engine.
//! - One idea: the bar reads as a sentence, from which connection to which
//!   user, and is cut from its end.
//!
//! Reviewed against the defaults it could fall into: a chip or a tinted bar for
//! the name shouts all day; the name at the right end is the first thing a
//! narrow window hides.
//!
//! Not here: the bar and what fits it (the shell's `status_bar`); its parts are
//! drawn here.

use gpui_kit::component::button::Button;
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div, rems,
};
use jnana_db::{EngineMark, Environment};
use jnana_ui::status::ConnWord;

use crate::connection_form::part;
use crate::{Board, EntryPoint};

pub const STATUS_NAME: Board = Board {
    id: "status-name",
    phase: "42",
    title: "The connection's name, first in the status bar",
    note: "Mark, name, engine, database, schema, user. Production and Staging stand after the name, as in the connection's header. Short of room the version goes first, then the engine's name, then whole words from the end; the name is cut last of all.",
    entry_points: &[
        EntryPoint { place: "the status bar, whatever tab is in front", opens: "nothing: it is read there; the pointer on it says the whole name and the connection's state", new: true },
        EntryPoint { place: "Reconnect at the bar's right end, once the session is lost", opens: "unchanged", new: false },
    ],
    size: (900., 620.),
    root: "status-name",
    render,
};

/// What is left of the engine.
#[derive(Clone, Copy)]
enum Engine {
    Full,
    Mark,
}

/// One bar: the connection's name and what follows it.
struct Bar {
    name: &'static str,
    environment: Option<Environment>,
    engine: Engine,
    /// Database, schema and user, as far as they fit.
    session: &'static [&'static str],
}

const SHOP: Bar = Bar { name: "Shop", environment: None, engine: Engine::Full, session: &["shop", "public", "postgres"] };

fn key(id: &str, what: &str) -> SharedString {
    format!("{id}-{what}").into()
}

/// The mark and the name, and the environment's word when it is marked.
fn name(id: &'static str, bar: &Bar, word: &ConnWord, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let short = matches!(bar.engine, Engine::Mark);
    let environment = bar.environment.map(|e| {
        div().flex_none().font_weight(FontWeight::MEDIUM).text_color(jnana_ui::environment_color(e, theme)).child(jnana_ui::environment_word(e, short))
    });
    h_flex()
        .id(key(id, "name"))
        .test_support()
        .aria_label(bar.name)
        .min_w_0()
        .px_2()
        .gap_1p5()
        .items_center()
        .text_xs()
        .child(div().flex_none().child(word.mark()))
        .child(div().min_w_0().max_w(rems(16.)).truncate().font_weight(FontWeight::MEDIUM).text_color(theme.foreground).child(bar.name))
        .children(environment)
        .into_any_element()
}

/// The bar in a window `width` rem wide.
fn bar(id: &'static str, width: f32, bar: Bar, word: ConnWord, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let lost = word != ConnWord::Connected;
    let engine = h_flex()
        .flex_none()
        .px_2()
        .gap_1()
        .items_center()
        .text_xs()
        .text_color(theme.foreground)
        .child(jnana_ui::engine_mark(EngineMark::Postgres).size(rems(0.75)).text_color(jnana_ui::engine_color(EngineMark::Postgres, theme.is_dark())))
        .children(matches!(bar.engine, Engine::Full).then_some("PostgreSQL 16.15"));
    let segment = |text: SharedString| div().flex_none().px_2().text_xs().text_color(muted).child(text);
    let left = h_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .overflow_hidden()
        .child(name(id, &bar, &word, cx))
        .children(lost.then(|| div().flex_none().px_2().text_xs().text_color(word.color(cx)).child(word.line(bar.name))))
        .child(engine)
        .children(bar.session.iter().map(|text| segment((*text).into())));
    let reconnect = lost.then(|| div().flex_none().child(Button::new(key(id, "reconnect")).outline().xsmall().label("Reconnect")));
    let status = StatusBar::new().child(left).children(reconnect).child(segment("Limit 500 rows".into()));
    div().id(id).flex_none().w(rems(width)).border_1().border_color(theme.border).child(status).into_any_element()
}

fn render(_: &mut Window, cx: &mut App) -> AnyElement {
    let cx: &App = cx;
    const WIDE: f32 = 56.;
    let long = "Reporting replica for the warehouse team, eu-central";
    let production = || Bar { name: "Shop", environment: Some(Environment::Production), ..SHOP };
    let connected = || ConnWord::Connected;
    v_flex()
        .id(STATUS_NAME.root)
        .w_full()
        .bg(cx.theme().background)
        .px(rems(1.))
        .py(rems(0.8))
        .gap(rems(0.8))
        .child(part("sn-h-connected", "Connected", bar("sn-connected", WIDE, SHOP, connected(), cx)))
        .child(part("sn-h-long", "A long name: cut, whole under the pointer", bar("sn-long", WIDE, Bar { name: long, ..SHOP }, connected(), cx)))
        .child(part("sn-h-production", "Production", bar("sn-production", WIDE, production(), connected(), cx)))
        .child(part("sn-h-lost", "The session lost", bar("sn-lost", WIDE, SHOP, ConnWord::SessionLost { ago: Some("1 min ago".into()) }, cx)))
        .child(part(
            "sn-h-narrow",
            "Narrow: the version and the engine’s name have gone",
            bar("sn-narrow", 30., Bar { engine: Engine::Mark, ..production() }, connected(), cx),
        ))
        .child(part(
            "sn-h-narrower",
            "Narrower: then the user and the schema",
            bar("sn-narrower", 22., Bar { engine: Engine::Mark, session: &["shop"], ..production() }, connected(), cx),
        ))
        .test_support()
        .into_any_element()
}
