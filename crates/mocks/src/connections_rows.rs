//! Phase 25: the Connections panel's rows without the engine mark, and the
//! view rail that takes the marks. A row reads name, then the environment in
//! its colour; its state dot stands at the right edge, on the panel's right
//! alignment line, and the name starts on the panel's text line, in line with
//! the section headers. The engine of each open connection moves to the rail,
//! under the four panel buttons, one button per open connection with the
//! shown one pressed.
//!
//! Not here: the rail's panel buttons and the rows' menus, drag and rename
//! (the screens'), and the rail with the sidebar hidden (decision 15).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, rems};
use jnana_db::Environment;
use jnana_ui::system::{ListRow, SectionHeader, StatusDot, Tone};
use jnana_ui::{AppIcon, IconButton, environment_color};

use crate::{Board, EntryPoint};

const OPENS: &[EntryPoint] = &[
    EntryPoint { place: "the rail's connection buttons (new)", opens: "that connection's tabs and its Database panel", new: true },
    EntryPoint { place: "⌃⌘[ ⌃⌘] / ⌃⌘1–9", opens: "the previous, next or Nth open connection (unchanged)", new: false },
    EntryPoint { place: "the Connections panel (⌘N adds one)", opens: "the same rows without the engine mark", new: false },
];

pub const ROWS: Board = Board {
    id: "connections-rows",
    phase: "25",
    title: "Connections: no engine mark in the row, the state dot at the right edge",
    note: "Left, the view rail: the four panel buttons, a hairline, then one button per open connection carrying its engine (PostgreSQL, MariaDB, Oracle); the connection that is shown is pressed. Right, the Connections panel: each row is the name, then the environment in its colour, and the green dot (live) stands at the right edge. With the mark and the dot gone from the left, the names start on the same line as the section headers. Open connections show their dot; saved ones that are closed show none. \
           Decisions for approval: (1) a closed connection has no rail button (the rail lists open connections only, like the tabs); (2) the rail's engine buttons use the rail's ink, not the brand colours the rows used to carry, so the rail stays one tone; (3) the dot on the rail with the panel hidden (today's decision 15) is not needed: the pressed engine button already says which connection is shown.",
    entry_points: OPENS,
    size: (420., 520.),
    root: "connections-rows",
    render: rows,
};

fn rail(cx: &App) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .id("cr-rail")
        .flex_none()
        .w(rems(3.))
        .h_full()
        .items_center()
        .gap_1()
        .py_2()
        .border_r_1()
        .border_color(theme.border)
        .child(IconButton::in_rail("cr-rail-connections", AppIcon::Connections, "Connections").pressed(true))
        .child(IconButton::in_rail("cr-rail-database", AppIcon::Database, "Database"))
        .child(IconButton::in_rail("cr-rail-scripts", AppIcon::Scripts, "Scripts"))
        .child(IconButton::in_rail("cr-rail-agent", AppIcon::Agent, "Agent"))
        .child(div().my_1().w(rems(1.5)).h(gpui_kit::px(1.)).bg(theme.border))
        .child(IconButton::in_rail("cr-rail-pg", AppIcon::EnginePostgres, "shop, PostgreSQL").pressed(true))
        .child(IconButton::in_rail("cr-rail-maria", AppIcon::EngineMariaDb, "shop, MariaDB"))
        .child(IconButton::in_rail("cr-rail-oracle", AppIcon::EngineOracle, "FREEPDB1, Oracle"))
        .into_any_element()
}

fn row(id: &'static str, name: &'static str, env: Environment, live: bool, selected: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let line = ListRow::new(id, name)
        .selected(selected)
        .after_title(div().min_w_0().truncate().text_xs().text_color(environment_color(env, theme)).child(env.label()));
    let line = if live {
        line.trailing(
            div()
                .id(SharedString::from(format!("{id}-state")))
                .test_support()
                .role(Role::Image)
                .aria_label("Connected")
                .child(StatusDot::new(Tone::Success).id(SharedString::from(format!("{id}-live"))).label("Connected")),
        )
        .into_any_element()
    } else {
        line.into_any_element()
    };
    // The row's words for the tree: its title carries no label of its own.
    div().id(SharedString::from(format!("{id}-row"))).test_support().role(Role::Label).aria_label(format!("{name}, {}{}", env.label(), if live { ", connected" } else { ", closed" })).child(line).into_any_element()
}

fn panel(cx: &App) -> AnyElement {
    v_flex()
        .id("cr-panel")
        .flex_1()
        .min_w_0()
        .gap_px()
        .p_2()
        .child(SectionHeader::new("cr-open", "Open"))
        .child(row("cr-pg", "shop (local)", Environment::Development, true, true, cx))
        .child(row("cr-maria", "shop (mariadb)", Environment::Development, true, false, cx))
        .child(row("cr-oracle", "FREEPDB1", Environment::Staging, true, false, cx))
        .child(div().h(rems(0.5)))
        .child(SectionHeader::new("cr-saved", "Saved"))
        .child(row("cr-reporting", "reporting", Environment::Production, false, false, cx))
        .child(row("cr-archive", "archive 2024", Environment::Development, false, false, cx))
        .into_any_element()
}

fn rows(_: &mut Window, cx: &mut App) -> AnyElement {
    h_flex().id(ROWS.root).w_full().h_full().items_stretch().child(rail(cx)).child(panel(cx)).into_any_element()
}
