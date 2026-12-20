//! Phase 25: the Connections panel under the current connection's header,
//! both on three invisible lines. Line 1, at the left: the engine mark
//! (PostgreSQL, MySQL, MariaDB, Oracle) of the header and of every row. Line
//! 2: the names start together, the environment word (in its colour) after
//! each. Line 3, at the right edge: the header's ▾ and every row's state
//! dot, centred in the same column. The rail stays the plain panel buttons.
//!
//! Not here: the header's second line and its switcher (the screens'), the
//! rows' menus, drag and rename, and the rail.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, rems};
use jnana_db::{EngineMark, Environment};
use jnana_ui::system::{ListRow, SectionHeader, StatusDot, Tone};
use jnana_ui::{AppIcon, engine_icon, environment_color};

use crate::{Board, EntryPoint};

const OPENS: &[EntryPoint] = &[
    EntryPoint { place: "the header's ▾ (unchanged)", opens: "the switcher between open connections", new: false },
    EntryPoint { place: "the Connections panel (⌘N adds one)", opens: "the same rows, the engine mark kept at the left", new: false },
];

pub const ROWS: Board = Board {
    id: "connections-rows",
    phase: "25",
    title: "Connections: engine marks kept, three lines shared with the header",
    note: "Top, the current connection's header, then the panel's rows, all on the same three lines. (1) The engine mark of each connection (PostgreSQL, MySQL, MariaDB, Oracle) stands at the left, in its brand colour, in the header and in every row. (2) The names start on one line, with the environment word (Development, Staging, Production) after each in its colour. (3) The right edge holds one column: the header's ▾ and, in the rows, the green dot of a live connection, centred in the same width. A closed connection leaves that column empty. \
           Changed from today: the state dot moves from the left (beside the mark) to the right edge; nothing else moves. The rail is the plain panel buttons, as today.",
    entry_points: OPENS,
    size: (340., 520.),
    root: "connections-rows",
    render: rows,
};

/// The right edge's column: 1 rem wide, content centred, shared by the header's ▾ and the rows' dots.
fn edge(content: impl IntoElement) -> gpui_kit::Div {
    div().flex_none().w(rems(1.)).flex().justify_center().child(content)
}

fn row(id: &'static str, mark: EngineMark, name: &'static str, env: Environment, live: bool, selected: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let line = ListRow::new(id, name)
        .selected(selected)
        .leading(engine_icon(mark, cx).small())
        .after_title(div().min_w_0().truncate().text_xs().text_color(environment_color(env, theme)).child(env.label()));
    let line = if live {
        line.trailing(edge(
            div()
                .id(SharedString::from(format!("{id}-state")))
                .test_support()
                .role(Role::Image)
                .aria_label("Connected")
                .child(StatusDot::new(Tone::Success).id(SharedString::from(format!("{id}-live"))).label("Connected")),
        ))
        .into_any_element()
    } else {
        line.trailing(edge(div())).into_any_element()
    };
    // The row's words for the tree: its title carries no label of its own.
    div().id(SharedString::from(format!("{id}-row"))).test_support().role(Role::Label).aria_label(format!("{name}, {}{}", env.label(), if live { ", connected" } else { ", closed" })).child(line).into_any_element()
}

/// The current connection's header, line 1: mark, name, environment, ▾.
fn header(cx: &App) -> AnyElement {
    let theme = cx.theme();
    let line = ListRow::new("cr-current", "shop (local)")
        .leading(engine_icon(EngineMark::Postgres, cx).small())
        .after_title(div().min_w_0().truncate().text_xs().text_color(environment_color(Environment::Development, theme)).child(Environment::Development.label()))
        .trailing(edge(
            div().id("cr-current-switch").test_support().role(Role::Image).aria_label("Switch connection").child(Icon::new(AppIcon::Expanded).small()),
        ));
    div().id("cr-header").test_support().role(Role::Label).aria_label("Current connection: shop (local), Development").border_b_1().border_color(theme.border).p_2().child(line).into_any_element()
}

fn panel(cx: &App) -> AnyElement {
    v_flex()
        .id("cr-panel")
        .w_full()
        .gap_px()
        .p_2()
        .child(SectionHeader::new("cr-open", "Open"))
        .child(row("cr-pg", EngineMark::Postgres, "shop (local)", Environment::Development, true, true, cx))
        .child(row("cr-maria", EngineMark::MariaDb, "shop (mariadb)", Environment::Development, true, false, cx))
        .child(row("cr-mysql", EngineMark::MySql, "shop (mysql)", Environment::Staging, true, false, cx))
        .child(row("cr-oracle", EngineMark::Oracle, "FREEPDB1", Environment::Staging, true, false, cx))
        .child(div().h(rems(0.5)))
        .child(SectionHeader::new("cr-saved", "Saved"))
        .child(row("cr-reporting", EngineMark::Postgres, "reporting", Environment::Production, false, false, cx))
        .child(row("cr-archive", EngineMark::MariaDb, "archive 2024", Environment::Development, false, false, cx))
        .into_any_element()
}

fn rows(_: &mut Window, cx: &mut App) -> AnyElement {
    v_flex().id(ROWS.root).w_full().child(header(cx)).child(panel(cx)).into_any_element()
}
