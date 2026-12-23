//! Board "light-theme": one working screen (rail, database panel, tabs,
//! editor, results, status bar, a popover), to judge the light palette on.
//!
//! Not here: the candidate palettes (`palettes.rs`) or choosing one (the
//! Mocks window's switch).
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: the shipped neutral paper, ink and lapis; candidates only dim.
//! - Type: Jnana's own, at the app's sizes.
//! - Layout: the app's shell, unchanged.
//! - Principles: the work is the lightest thing on screen. Editor and results
//!   are one paper; rail, panel, tabs and status bar step back from it.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::component::label::Label;
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, AppContext as _, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, px, rems};
use jnana_db::{Column, Environment, ResultSet};
use jnana_query::ResultsGrid;
use jnana_ui::system::{ActionCard, IconButton, ListRow, SectionHeader, StatusDot};
use jnana_ui::{AppIcon, BrandMark, MarkLines, TAB_HEIGHT};

use crate::{Board, EntryPoint};

const OPENS: &[EntryPoint] = &[
    EntryPoint { place: "Preferences › Appearance: Light, or System on a light Mac", opens: "the light theme, on every screen", new: false },
    EntryPoint { place: "this board's Now / A / B switch in the Mocks window", opens: "the whole app in that palette until you leave the board", new: true },
];

pub const LIGHT_THEME: Board = Board {
    id: crate::palettes::PALETTE_BOARD,
    phase: "28",
    title: "Light theme: is it too bright?",
    note: "Switch Now, A and B above and maximise the window. Ink and lapis are the same in all three; only paper, chrome and secondary colours dim.",
    entry_points: OPENS,
    size: (1100., 660.),
    root: "light-theme",
    render: light_theme,
};

const SQL: &str = "-- Orders on hold, oldest first\nSELECT o.id, c.name, o.status, o.total\nFROM orders o\nJOIN customers c ON c.id = o.customer_id\nWHERE o.status = 'held' AND o.total > 500\nORDER BY o.placed_at\nLIMIT 500;";
const COLUMNS: [(&str, &str); 4] = [("id", "bigint"), ("name", "text"), ("status", "text"), ("total", "numeric(10,2)")];
const ROWS: [[&str; 4]; 8] = [
    ["1042", "Asha Rao", "held", "612.50"],
    ["1051", "Meera Iyer", "held", "819.99"],
    ["1064", "Ravi Shah", "held", "507.75"],
    ["1071", "Noor Khan", "held", "922.40"],
    ["1082", "Dev Patel", "held", "714.10"],
    ["1093", "Lena Vogel", "held", "1,018.30"],
    ["1101", "Omar Aziz", "held", "566.60"],
    ["1112", "Ines Costa", "held", "503.45"],
];
const TABLES: [&str; 7] = ["customers", "invoices", "order_items", "orders", "payments", "products", "refunds"];

fn rail(cx: &App) -> AnyElement {
    let theme = cx.theme();
    let mark = BrandMark::new("lt-mark", px(28.)).lines(MarkLines::Even);
    v_flex()
        .flex_none()
        .w(jnana_ui::RAIL_WIDTH)
        .h_full()
        .items_center()
        .gap_1()
        .pt(rems(0.375))
        .bg(theme.sidebar)
        .border_r_1()
        .border_color(theme.sidebar_border)
        .child(IconButton::brand_in_rail("lt-about", "About Jnana", mark))
        .child(IconButton::in_rail("lt-connections", AppIcon::Connections, "Connections"))
        .child(IconButton::in_rail("lt-database", AppIcon::Database, "Database").pressed(true))
        .into_any_element()
}

fn panel(cx: &App) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .flex_none()
        .w(rems(14.))
        .h_full()
        .bg(theme.sidebar)
        .text_color(theme.sidebar_foreground)
        .border_r_1()
        .border_color(theme.sidebar_border)
        .child(SectionHeader::new("lt-tables", "Tables").meta("shop, public"))
        .children(TABLES.iter().map(|name| ListRow::new(SharedString::from(format!("lt-{name}")), *name).selected(*name == "orders")))
        .into_any_element()
}

fn tabs(cx: &App) -> AnyElement {
    let theme = cx.theme();
    h_flex()
        .flex_none()
        .w_full()
        .h(TAB_HEIGHT)
        .bg(theme.title_bar)
        .border_b_1()
        .border_color(theme.title_bar_border)
        .child(div().h_full().bg(theme.tab_active).child(crate::tabs_overflow::tab("lt-t0", "held orders", true, cx)))
        .child(crate::tabs_overflow::tab("lt-t1", "customers", false, cx))
        .child(crate::tabs_overflow::tab("lt-t2", "refunds", false, cx))
        .into_any_element()
}

fn editor(window: &mut Window, cx: &mut App) -> AnyElement {
    let sql = window.use_keyed_state("lt-sql", cx, |window, cx| {
        cx.new(|cx| EditorState::new(window, cx).language("sql").line_number(true).folding(false).default_value(SQL))
    });
    let input = sql.read(cx).clone();
    let theme = cx.theme();
    v_flex()
        .flex_none()
        .w_full()
        .h(rems(14.5))
        .bg(theme.background)
        .border_b_1()
        .border_color(theme.border)
        .child(
            h_flex()
                .flex_none()
                .w_full()
                .gap_2()
                .px_3()
                .py_1()
                .border_b_1()
                .border_color(theme.border)
                .child(Button::new("lt-run").primary().small().label("Run"))
                .child(Button::new("lt-explain").outline().small().label("Explain"))
                .child(div().flex_1())
                .child(Button::new("lt-format").ghost().small().label("Format")),
        )
        .child(div().flex_1().min_h_0().child(Editor::new(&input).bordered(false).h_full()))
        .into_any_element()
}

fn results(window: &mut Window, cx: &mut App) -> AnyElement {
    let table = window.use_keyed_state("lt-grid", cx, |window, cx| {
        let cells = ROWS.iter().flatten().map(|cell| Some((*cell).into())).collect();
        let rows = ResultSet { columns: COLUMNS.iter().map(|(name, ty)| Column::new(*name, *ty)).collect(), cells, truncated: false };
        cx.new(|cx| TableState::new(ResultsGrid::new(rows, window, cx), window, cx))
    });
    let table = table.read(cx).clone();
    let theme = cx.theme();
    v_flex()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(h_flex().flex_none().w_full().px_3().py_1().text_xs().text_color(theme.muted_foreground).child(Label::new("8 rows in 6 ms").id("lt-count")))
        .child(div().flex_1().min_h_0().child(DataTable::new(&table).small().stripe(true).bordered(false).accessibility_label("Result grid")))
        .into_any_element()
}

fn status(cx: &App) -> AnyElement {
    let theme = cx.theme();
    let segment = |id: &'static str, words: &'static str| div().text_xs().child(Label::new(words).id(id));
    let left = h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap_3()
        .child(StatusDot::environment(Environment::Production))
        .child(segment("lt-db", "shop, production"))
        .child(segment("lt-engine", "PostgreSQL 16.15"))
        .child(segment("lt-txn", "2 changes not committed").text_color(theme.warning))
        .child(segment("lt-ok", "Saved").text_color(theme.success));
    StatusBar::new().child(left).child(div().flex_none().child(segment("lt-limit", "Limit 500 rows"))).into_any_element()
}

fn light_theme(window: &mut Window, cx: &mut App) -> AnyElement {
    let editor = editor(window, cx);
    let results = results(window, cx);
    let popover = ActionCard::popover("lt-card", "Commit 2 changes?")
        .line("orders: 2 rows updated on shop, production.")
        .quiet("Roll back")
        .primary("Commit");
    let theme = cx.theme();
    v_flex()
        .id("light-theme")
        .test_support()
        .relative()
        .size_full()
        .bg(theme.background)
        .text_color(theme.foreground)
        .child(
            h_flex()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(rail(cx))
                .child(panel(cx))
                .child(v_flex().id("lt-work").test_support().flex_1().min_w_0().h_full().child(tabs(cx)).child(editor).child(results)),
        )
        .child(status(cx))
        .child(
            div()
                .absolute()
                .right_3()
                .bottom_10()
                .w(rems(20.))
                .rounded(theme.radius_lg)
                .bg(theme.popover)
                .border_1()
                .border_color(theme.border)
                .shadow_md()
                .p_3()
                .child(popover),
        )
        .into_any_element()
}
