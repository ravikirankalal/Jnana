//! Board `panel-marks`: the left panels' lines marked as the tabs they open:
//! the same icon, hue and size as in the tab bar.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: the tab bar's hues: olive for tables, magenta for files, and one
//!   new, light cyan for views (the user's wish on this board). At rest a line has the strength of a tab behind the
//!   front one; the selected line that of the front tab. Folders, a missing
//!   table and a query's line stay without a hue.
//! - Type: unchanged.
//! - Layout: unchanged; the marks grow inside the column they stand in, so no
//!   name moves and no line is taller.
//! - One idea: colour means "this opens as a tab", and the tab that opens has
//!   the same mark.
//!
//! Reviewed against the defaults it could fall into: a hue for every kind of
//! thing would make a rainbow of the folders, the headings and the counts, so
//! only what opens has one; full strength on two hundred tables would shout
//! over their names, so the softer one, which is what most tabs wear too.
//!
//! Not here: the mark (`jnana_ui::system::ObjectMark`), the lines, the menus
//! and hover buttons on them, the header over the panels.

use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div,
    prelude::FluentBuilder as _, rems,
};
use jnana_db::{EngineMark, Environment, ObjectKind};
use jnana_ui::system::{ListRow, MarkColumn, ObjectMark, StatusDot, Tone};
use jnana_ui::{ACTIVE_TAB_LINE, AppIcon, TAB_HEIGHT, TabKind, environment_color, tab_kind_icon, tab_label, tab_prefix};

use crate::{Board, EntryPoint};

pub const PANEL_MARKS: Board = Board {
    id: "panel-marks",
    phase: "37",
    title: "Left panels: the tab bar's icons, colours and size",
    note: "The tab bar, then the Database, Scripts and Connections panels. A table, a view and a file have the icon and hue of the tab they open; views have a hue of their own. The names stay where they are.",
    entry_points: &[
        EntryPoint { place: "a table or view in the Database panel (double-click, its ⋯ menu)", opens: "its tab, with the same icon and hue", new: false },
        EntryPoint { place: "a file in the Scripts panel (click)", opens: "its tab, with the same icon and hue: a table's for a table tab's script, else a file's", new: false },
        EntryPoint { place: "a query under a script (click)", opens: "the file's tab at that line; it has no icon of its own", new: false },
        EntryPoint { place: "Table details' title; a script while it is dragged; a table script's tooltip", opens: "nothing: they carry the same mark", new: false },
    ],
    size: (1080., 520.),
    root: "panel-marks",
    render,
};

fn part(id: &str, what: &str) -> SharedString {
    SharedString::from(format!("{id}-{what}"))
}

/// A tab, as the title bar draws it.
fn tab(id: &'static str, icon: AppIcon, kind: TabKind, title: &'static str, front: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    div()
        .id(id)
        .test_support()
        .role(Role::Tab)
        .aria_label(title)
        .aria_selected(front)
        .relative()
        .flex_none()
        .h(TAB_HEIGHT)
        .pr_3()
        .flex()
        .items_center()
        .child(tab_prefix(tab_kind_icon(icon, kind, front, cx)))
        .child(div().flex_none().ml(rems(20. / 15.)).when(!front, |d| d.text_color(theme.muted_foreground)).child(tab_label(title)))
        .when(front, |tab| tab.child(div().absolute().bottom_0().left_0().right_0().h(ACTIVE_TAB_LINE).bg(theme.primary)))
        .into_any_element()
}

fn tabs(cx: &App) -> AnyElement {
    let theme = cx.theme();
    h_flex()
        .w_full()
        .bg(theme.title_bar)
        .border_b_1()
        .border_color(theme.border)
        .child(tab("pm-tab-orders", AppIcon::Table, TabKind::Table, "orders", true, cx))
        .child(tab("pm-tab-customers", AppIcon::Table, TabKind::Table, "customers", false, cx))
        .child(tab("pm-tab-totals", AppIcon::View, TabKind::View, "order_totals", false, cx))
        .child(tab("pm-tab-revenue", AppIcon::MaterializedView, TabKind::View, "revenue_by_month", false, cx))
        .child(tab("pm-tab-file", AppIcon::Scripts, TabKind::File, "monthly_revenue.sql", false, cx))
        .child(tab("pm-tab-query", AppIcon::Query, TabKind::Query, "Query 3", false, cx))
        .into_any_element()
}

fn count(id: &str, words: &'static str, cx: &App) -> AnyElement {
    div().id(part(id, "count")).flex_none().text_xs().text_color(cx.theme().muted_foreground).child(words).into_any_element()
}

fn chevron(open: bool, cx: &App) -> MarkColumn {
    let icon = if open { AppIcon::Expanded } else { AppIcon::Collapsed };
    MarkColumn::new(Icon::new(icon).xsmall().text_color(cx.theme().muted_foreground))
}

/// The right edge: a dot while it is open in a tab.
fn open_dot(id: &str, open: bool) -> MarkColumn {
    MarkColumn::new(div().children(open.then(|| StatusDot::accent().label("Open in a tab").id(part(id, "open")))))
}

/// A section of the Database panel, open.
fn heading(id: &'static str, title: &'static str, said: &'static str, cx: &App) -> ListRow {
    ListRow::new(id, title).heading().leading(chevron(true, cx)).trailing(count(id, said, cx))
}

/// A table or view.
fn object(id: &'static str, name: &'static str, kind: ObjectKind, said: &'static str, selected: bool, open: bool, cx: &App) -> ListRow {
    ListRow::new(id, name).selected(selected).leading(ObjectMark::table(kind).front(selected)).trailing(count(id, said, cx)).trailing(open_dot(id, open))
}

/// A folder of the Scripts panel.
fn folder(id: &'static str, name: &'static str, depth: u8, meta: &'static str, open: bool, cx: &App) -> ListRow {
    ListRow::new(id, name).depth(depth).leading(ObjectMark::folder(false)).meta([meta]).trailing(chevron(open, cx))
}

fn file(id: &'static str, name: &'static str, mark: ObjectMark, selected: bool) -> ListRow {
    ListRow::new(id, name).depth(1).selected(selected).leading(mark.front(selected))
}

/// A query under its script: a place in the file, not a thing of its own.
fn query(id: &'static str, name: &'static str, line: &'static str, cx: &App) -> ListRow {
    ListRow::new(id, name).depth(2).leading(MarkColumn::new(div())).trailing(count(id, line, cx)).trailing(MarkColumn::new(div()))
}

fn connection(id: &'static str, name: &'static str, mark: EngineMark, env: Environment, live: bool, cx: &App) -> ListRow {
    let word = div().min_w_0().truncate().text_xs().text_color(environment_color(env, cx.theme())).child(env.label());
    let dot = live.then(|| StatusDot::new(Tone::Success).label("Connected").id(part(id, "live")));
    ListRow::new(id, name).leading(ObjectMark::engine(mark)).after_title(word).trailing(MarkColumn::new(div().children(dot)))
}

/// One panel: its title, then its lines, on the panels' ground.
fn panel(id: &'static str, title: &'static str, lines: Vec<ListRow>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let bar = h_flex()
        .w_full()
        .h(jnana_ui::BAR_HEIGHT)
        .px(rems(1.))
        .items_center()
        .border_b_1()
        .border_color(theme.border)
        .text_size(rems(14. / 15.))
        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
        .child(title);
    v_flex()
        .id(id)
        .test_support()
        .flex_1()
        .min_w_0()
        .h_full()
        .bg(theme.sidebar)
        .text_color(theme.sidebar_foreground)
        .border_r_1()
        .border_color(theme.border)
        .child(bar)
        .child(v_flex().w_full().p_2().children(lines))
        .into_any_element()
}

fn database(cx: &App) -> AnyElement {
    use ObjectKind::{MaterializedView, Table, View};
    let lines = vec![
        heading("pm-fav", "Favorites", "3", cx),
        object("pm-fav-customers", "customers", Table, "3.2k", false, true, cx),
        object("pm-fav-totals", "order_totals", View, "", false, true, cx),
        ListRow::new("pm-fav-prices", "old_prices").tone(Tone::Muted).leading(ObjectMark::missing(Table)).trailing(MarkColumn::new(div())),
        heading("pm-freq", "Frequently opened", "last 30 days", cx),
        object("pm-freq-refunds", "refunds", Table, "38", false, false, cx),
        object("pm-freq-totals", "order_totals", View, "21", false, true, cx),
        heading("pm-public", "public", "6", cx),
        object("pm-customers", "customers", Table, "3.2k", false, true, cx),
        object("pm-order-lines", "order_lines", Table, "41k", false, false, cx),
        object("pm-totals", "order_totals", View, "", false, true, cx),
        object("pm-orders", "orders", Table, "12k", true, true, cx),
        object("pm-refunds", "refunds", Table, "1.1k", false, false, cx),
        object("pm-revenue", "revenue_by_month", MaterializedView, "36", false, true, cx),
    ];
    panel("pm-database", "Database", lines, cx)
}

fn scripts(cx: &App) -> AnyElement {
    let nothing = || MarkColumn::new(div());
    let unsaved = MarkColumn::new(StatusDot::new(Tone::Normal).label("Unsaved changes").id("pm-refunds-unsaved"));
    let lines = vec![
        folder("pm-root", "shop", 0, "~/sql/shop", true, cx),
        file("pm-orders-sql", "orders.sql", ObjectMark::table(ObjectKind::Table), false).trailing(nothing()),
        file("pm-monthly", "monthly_revenue.sql", ObjectMark::file(), false)
            .trailing(StatusDot::accent().label("Open in a tab").id("pm-monthly-open"))
            .trailing(chevron(true, cx)),
        query("pm-q1", "Revenue by month", "1", cx),
        query("pm-q2", "Refunds by month", "18", cx),
        file("pm-reasons", "refunds_by_reason.sql", ObjectMark::file(), true).trailing(unsaved),
        file("pm-cohorts", "customer_cohorts.sql", ObjectMark::file(), false).trailing(nothing()),
        folder("pm-reports", "reports", 1, "4", false, cx),
        folder("pm-archive", "archive", 1, "", true, cx),
        ListRow::new("pm-archive-error", "Couldn’t read this folder").depth(2).tone(Tone::Danger).leading(ObjectMark::failed()).trailing(nothing()),
    ];
    panel("pm-scripts", "Scripts", lines, cx)
}

fn connections(cx: &App) -> AnyElement {
    let lines = vec![
        connection("pm-shop", "shop (local)", EngineMark::Postgres, Environment::Local, true, cx),
        connection("pm-billing", "billing", EngineMark::MySql, Environment::Staging, false, cx),
        connection("pm-archive-db", "archive", EngineMark::MariaDb, Environment::Development, false, cx),
        folder("pm-finance", "finance", 0, "1", true, cx),
        connection("pm-ledger", "ledger", EngineMark::Oracle, Environment::Production, true, cx).depth(1),
    ];
    panel("pm-connections", "Connections", lines, cx)
}

fn render(_: &mut Window, cx: &mut App) -> AnyElement {
    v_flex()
        .id(PANEL_MARKS.root)
        .w_full()
        .child(tabs(cx))
        .child(h_flex().w_full().h(rems(30.)).items_start().child(database(cx)).child(scripts(cx)).child(connections(cx)))
        .test_support()
        .into_any_element()
}
