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
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, rems};
use jnana_db::{EngineMark, Environment};
use jnana_ui::system::{IconButton, ListRow, SectionHeader, StatusDot, Tone};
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
           The header is two lines, nothing centred on the pair: the engine mark, the name, the environment word and the ▾ sit on its first line (the mark and the ▾ belong to that line, not to the middle of the header); the second line starts on the text line and ends with the dot, both right-edge marks (▾ and dot) in the same column as the rows' dots. Its second line gives the URL (user, host, port, database) on the text line, then, only when something is wrong, the state in words; under the ▾, at the right edge, the same state dot the rows use (green when connected, with no words: the dot is enough; an ochre ring while the connection is lost and being retried, and then the words say what is happening and, when the user can act, the one action). The header is shared by every panel, so it stands the same over Connections (top, connected) and over Database, Scripts and Agent (below: the Database panel with the connection lost). \
           Under the header, each panel keeps its own title row, as the real app draws it: Connections with Filter, New connection, New group and Look for databases; Database with Filter and Refresh. The bar sits on the same three lines: its title starts on the left line (the marks' column) and its last button's glyph is centred on the right line (the dots' column). (Drawn here as a static look-alike of the panel bar, since the real one holds a live filter field.) \
           Below Connections: the Database panel (connection lost, as before) with its sections: Favorites (exists today, the first folder of the tree), Frequently opened (NEW: the tables and views the user opened most this month, with the number of opens), then Tables and Views of the schema, each row with its mark on the left line, the name on the text line, its count at the right. Then the Scripts panel (connected): the open Scratch script and the connection's script folders with their .sql files, on the same lines; its title row carries Filter, Add folder and Refresh as today. \
           GROUPS AND FOLDERS (added after the user pointed out they were missing): the Connections panel lists, after Open, \"All connections\" (7 in 4 groups) and then the user's groups exactly as the real page lists them: a group's line, its connections, then the next group; a nested group (\"prod / finance\") is its own line carrying its path; a folded group (staging) shows its line only; an empty group (sandbox) says \"Empty. Drag connections here.\"; connections in no group come last. The Scripts panel does the same for script folders and sub-folders (reports, reports / 2024, maintenance, a folded maintenance / old). Decisions for approval: (1) no indent, the invisible-lines way: the folder mark of a group or folder sits on the left line (where the engine marks are), its name on the text line, its count and its fold mark (▾ open, ▸ folded) on the right line, and the members stay on the same three lines under it; what says they belong to it is the line above, and a nested group's path (\"prod / finance\"); today's page indents members by 2 rem, which this removes; (2) the fold mark moves from the left of the folder to the right edge, beside the count; (3) Database's own tree (schemas, tables, views) follows the same rule when it is moved over, not drawn here. \
           Changed from today: the state dot moves from the left (beside the mark) to the right edge; the header gains its second line. The rail is the plain panel buttons, as today.",
    entry_points: OPENS,
    size: (340., 2100.),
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

/// The current connection's header. Line 1: mark, name, environment, ▾ at the
/// right edge. Line 2 (the sub-header): the URL on the text line, then the
/// state in words; at the right edge, under the ▾, the state dot.
fn header(id: &'static str, live: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (tone, words, dot) = if live {
        (Tone::Muted, "postgres@localhost:5432/shop", StatusDot::new(Tone::Success).label("Connected"))
    } else {
        (Tone::Warning, "postgres@localhost:5432/shop · Lost the connection, retrying", StatusDot::new(Tone::Warning).ring().label("Reconnecting"))
    };
    let state = if live { "connected" } else { "reconnecting" };
    // Two lines on the rows' three lines (icon column 1 rem, text, right
    // edge column 1 rem), the rows' inset (0.5 rem) and gap (0.375 rem).
    // Line 1 (1.25 rem tall): the engine mark, the name, the environment, ▾.
    // Line 2: the URL and the state in words, then the state dot. Nothing is
    // centred on the pair: the mark and the ▾ belong to line 1, the dot to line 2.
    let first = h_flex()
        .w_full()
        .h(rems(1.25))
        .items_center()
        .gap_1p5()
        .child(div().flex_none().w(rems(1.)).flex().justify_center().child(engine_icon(EngineMark::Postgres, cx).small()))
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_1p5()
                .items_baseline()
                .child(div().flex_none().text_sm().text_color(theme.foreground).child("shop (local)"))
                .child(div().min_w_0().truncate().text_xs().text_color(environment_color(Environment::Development, theme)).child(Environment::Development.label())),
        )
        .child(edge(div().id(SharedString::from(format!("{id}-switch"))).test_support().role(Role::Image).aria_label("Switch connection").child(Icon::new(AppIcon::Expanded).small())));
    let second = h_flex()
        .w_full()
        .items_center()
        .gap_1p5()
        .child(div().flex_none().w(rems(1.)))
        .child(div().flex_1().min_w_0().truncate().text_xs().text_color(tone.fg(cx)).child(words))
        .child(edge(div().id(SharedString::from(format!("{id}-state"))).test_support().role(Role::Image).aria_label(if live { "Connected" } else { "Reconnecting" }).child(dot)));
    div()
        .id(id)
        .test_support()
        .role(Role::Label)
        .aria_label(format!("Current connection: shop (local), Development, {state}"))
        .border_b_1()
        .border_color(theme.border)
        .px(rems(1.))
        .py_2()
        .child(v_flex().w_full().gap(rems(0.125)).child(first).child(second))
        .into_any_element()
}

/// Gives a part its words in the accessibility tree.
fn labelled(id: &'static str, label: &'static str, child: impl IntoElement) -> AnyElement {
    div().id(id).test_support().role(Role::Label).aria_label(label).child(child).into_any_element()
}

/// The panel's own title row, as the real `PanelBar` draws it (a static
/// look-alike: the real bar needs a live filter field): the panel's name at
/// the left, then Filter and the panel's buttons.
fn panel_bar(id: &'static str, name: &'static str, buttons: &[(AppIcon, &'static str)], cx: &App) -> AnyElement {
    let theme = cx.theme();
    h_flex()
        .id(id)
        .flex_none()
        .w_full()
        .h(jnana_ui::BAR_HEIGHT)
        .items_center()
        .gap(rems(0.25))
        // The three lines: the title starts on the left line (the marks'
        // column, 1 rem in); the last button's glyph is centred on the right
        // line (the edge column: its centre 1.5 rem in; a 1.6 rem button,
        // so 0.7 rem of padding).
        .pl(rems(1.))
        .pr(rems(0.7))
        .bg(theme.title_bar)
        .border_b_1()
        .border_color(theme.border)
        .child(
            div()
                .id(SharedString::from(format!("{id}-name")))
                .test_support()
                .role(Role::Label)
                .aria_label(name)
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(rems(14. / 15.))
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(theme.foreground)
                .child(name),
        )
        .child(IconButton::in_bar(format!("{id}-filter"), AppIcon::Filter, "Filter"))
        .children(buttons.iter().map(|(icon, tip)| IconButton::in_bar(format!("{id}-{}", tip.to_lowercase().replace(' ', "-")), *icon, *tip)))
        .into_any_element()
}

/// Another panel under the same header (the header is shared by every panel):
/// the Database panel's first rows, here with the connection lost.
fn database_panel(cx: &App) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .id("cr-database")
        .w_full()
        .child(header("cr-db-header", false, cx))
        .child(panel_bar("cr-db-bar", "Database", &[(AppIcon::Refresh, "Refresh")], cx))
        .child(
            v_flex()
                .p_2()
                .gap_px()
                .child(labelled("cr-db-fav-group", "Favorites", SectionHeader::new("cr-db-fav", "Favorites")))
                .child(item("cr-db-fav-orders", "orders", AppIcon::Table, "12,408", "rows", theme.muted_foreground))
                .child(item("cr-db-fav-customers", "customers", AppIcon::Table, "3,271", "rows", theme.muted_foreground))
                .child(div().h(rems(0.5)))
                .child(labelled("cr-db-freq-group", "Frequently opened", SectionHeader::new("cr-db-freq", "Frequently opened").meta("this month")))
                .child(item("cr-db-freq-refunds", "refunds", AppIcon::Table, "38", "opens", theme.muted_foreground))
                .child(item("cr-db-freq-order-totals", "order_totals", AppIcon::View, "21", "opens", theme.muted_foreground))
                .child(item("cr-db-freq-payments", "payments", AppIcon::Table, "14", "opens", theme.muted_foreground))
                .child(div().h(rems(0.5)))
                .child(labelled("cr-db-tables-group", "Tables, schema public", SectionHeader::new("cr-db-tables", "Tables").meta("public")))
                .child(item("cr-db-orders", "orders", AppIcon::Table, "12,408", "rows", theme.muted_foreground))
                .child(item("cr-db-refunds", "refunds", AppIcon::Table, "1,094", "rows", theme.muted_foreground))
                .child(item("cr-db-customers", "customers", AppIcon::Table, "3,271", "rows", theme.muted_foreground))
                .child(div().h(rems(0.5)))
                .child(labelled("cr-db-views-group", "Views, schema public", SectionHeader::new("cr-db-views", "Views").meta("public")))
                .child(item("cr-db-order-totals", "order_totals", AppIcon::View, "", "", theme.muted_foreground)),
        )
        .into_any_element()
}

/// One table or view row of the Database panel: its mark on the left line,
/// the name on the text line, its count at the right.
fn item(id: &'static str, name: &'static str, icon: AppIcon, count: &'static str, unit: &'static str, muted: gpui_kit::Hsla) -> AnyElement {
    let row = ListRow::new(id, name).leading(Icon::new(icon).small().text_color(muted));
    let (row, label) = if count.is_empty() { (row, name.to_string()) } else { (row.meta([count]), format!("{name}, {count} {unit}")) };
    div().id(SharedString::from(format!("{id}-row"))).test_support().role(Role::Label).aria_label(label).child(row).into_any_element()
}

/// The Scripts panel under the same header, the connection live: the
/// connection's script folders and files, on the same three lines.
fn scripts_panel(cx: &App) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    v_flex()
        .id("cr-scripts")
        .w_full()
        .child(header("cr-sc-header", true, cx))
        .child(panel_bar("cr-sc-bar", "Scripts", &[(AppIcon::Add, "Add folder"), (AppIcon::Refresh, "Refresh")], cx))
        .child(
            v_flex()
                .p_2()
                .gap_px()
                .child(labelled("cr-sc-open-group", "Open script", SectionHeader::new("cr-sc-open", "Open")))
                .child(item("cr-sc-scratch", "Scratch", AppIcon::Scratch, "", "", muted))
                .child(div().h(rems(0.5)))
                .child(labelled("cr-sc-root-group", "Script folders in ~/sql/shop", SectionHeader::new("cr-sc-root", "Folders").meta("~/sql/shop")))
                // Folders and sub-folders on the same lines as the groups:
                // the folder on the left line, its name (a sub-folder with
                // its path) on the text line, its count and fold mark; the
                // scripts under it keep the same lines, no indent.
                .child(group("cr-sc-reports", "reports", 3, false, cx))
                .child(item("cr-sc-monthly", "monthly_revenue.sql", AppIcon::Query, "", "", muted))
                .child(item("cr-sc-refunds", "refunds_by_reason.sql", AppIcon::Query, "", "", muted))
                .child(item("cr-sc-cohorts", "customer_cohorts.sql", AppIcon::Query, "", "", muted))
                .child(group("cr-sc-reports-2024", "reports / 2024", 1, false, cx))
                .child(item("cr-sc-q4", "q4_close.sql", AppIcon::Query, "", "", muted))
                .child(group("cr-sc-maintenance", "maintenance", 2, false, cx))
                .child(item("cr-sc-vacuum", "vacuum_analyze.sql", AppIcon::Query, "", "", muted))
                .child(item("cr-sc-archive", "archive_old_orders.sql", AppIcon::Query, "", "", muted))
                .child(group("cr-sc-old", "maintenance / old", 4, true, cx)),
        )
        .into_any_element()
}

fn panel(cx: &App) -> AnyElement {
    v_flex()
        .id("cr-panel")
        .w_full()
        .gap_px()
        .p_2()
        .child(labelled("cr-open-group", "Open connections", SectionHeader::new("cr-open", "Open")))
        .child(row("cr-pg", EngineMark::Postgres, "shop (local)", Environment::Development, true, true, cx))
        .child(row("cr-maria", EngineMark::MariaDb, "shop (mariadb)", Environment::Development, true, false, cx))
        .child(row("cr-mysql", EngineMark::MySql, "shop (mysql)", Environment::Staging, true, false, cx))
        .child(row("cr-oracle", EngineMark::Oracle, "FREEPDB1", Environment::Staging, true, false, cx))
        .child(div().h(rems(0.5)))
        .child(labelled("cr-all-group", "All connections, 7 in 4 groups", SectionHeader::new("cr-all", "All connections").meta("7 in 4 groups")))
        // Groups, as the real page lists them (a nested group is its own line
        // with its path, "prod / finance"): the folder on the left line, the
        // name on the text line, the count, the fold ▾ on the right line.
        // Members stay on the same three lines (no indent): the group's
        // header, bolder and with its folder, is what says they belong to it.
        .child(group("cr-g-prod", "prod", 1, false, cx))
        .child(row("cr-reporting", EngineMark::Postgres, "reporting", Environment::Production, false, false, cx))
        .child(group("cr-g-finance", "prod / finance", 2, false, cx))
        .child(row("cr-ledger", EngineMark::Oracle, "ledger", Environment::Production, false, false, cx))
        .child(row("cr-billing", EngineMark::MySql, "billing", Environment::Production, false, false, cx))
        .child(group("cr-g-staging", "staging", 2, true, cx))
        .child(group("cr-g-sandbox", "sandbox", 0, false, cx))
        .child(
            div()
                .id("cr-g-sandbox-empty")
                .test_support()
                .role(Role::Label)
                .aria_label("sandbox is empty: drag connections here")
                .w_full()
                .px(rems(0.5))
                .child(
                    h_flex()
                        .w_full()
                        .gap_1p5()
                        .child(div().flex_none().w(rems(1.)))
                        .child(div().text_xs().text_color(cx.theme().muted_foreground).child("Empty. Drag connections here.")),
                ),
        )
        .child(div().h(rems(0.5)))
        .child(labelled("cr-loose-group", "In no group", SectionHeader::new("cr-loose", "No group")))
        .child(row("cr-archive", EngineMark::MariaDb, "archive 2024", Environment::Development, false, false, cx))
        .into_any_element()
}

/// A group's header line: its folder on the left line, its name on the text
/// line (semibold), the number of connections, and its fold mark (▾ open, ▸
/// folded) on the right line; the whole line is where a connection is dropped.
fn group(id: &'static str, path: &'static str, count: usize, folded: bool, cx: &App) -> AnyElement {
    // The Scripts panel's folders hold scripts; the Connections panel's groups, connections.
    let (kind, noun) = if id.starts_with("cr-sc-") { ("Folder", "script") } else { ("Group", "connection") };
    let count_words = if count == 1 { format!("1 {noun}") } else { format!("{count} {noun}s") };
    let theme = cx.theme();
    let fold = if folded { AppIcon::Collapsed } else { AppIcon::Expanded };
    let line = ListRow::new(id, path)
        .leading(Icon::new(AppIcon::Schema).small().text_color(theme.muted_foreground))
        .meta([count.to_string()])
        .trailing(edge(Icon::new(fold).small().text_color(theme.muted_foreground)));
    let state = if folded { "folded" } else { "open" };
    div().id(SharedString::from(format!("{id}-row"))).test_support().role(Role::Label).aria_label(format!("{kind} {path}, {count_words}, {state}")).child(line).into_any_element()
}

fn rows(_: &mut Window, cx: &mut App) -> AnyElement {
    v_flex()
        .id(ROWS.root)
        .w_full()
        .child(header("cr-header", true, cx))
        .child(panel_bar("cr-bar", "Connections", &[(AppIcon::Add, "New connection"), (AppIcon::NewGroup, "New group"), (AppIcon::Refresh, "Look for databases")], cx))
        .child(panel(cx)).child(div().h(rems(1.))).child(database_panel(cx)).child(div().h(rems(1.))).child(scripts_panel(cx)).into_any_element()
}
