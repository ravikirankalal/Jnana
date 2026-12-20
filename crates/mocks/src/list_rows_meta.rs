//! Phase 24: two more near-duplicates the screens hand-built, each now one
//! library component: the selectable list row (`ListRow`) and the muted
//! " · "-joined line of facts (`MetaLine`). One board: every state side by
//! side, then each in the place it is used.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. A row is ink on the panel's surface; selection is the
//!   theme's list selection (`list_active`), hover is `list_hover`, and a list
//!   that is not in focus shows its selection in the neutral `secondary_active`.
//!   Meta is 12 px muted ink.
//! - Type: 13 px for the title, 12 px muted for the meta and for trailing
//!   counts; one weight.
//! - Layout: one height (1.625 rem, 26 px), one inset (0.5 rem each end), one
//!   gap (0.375 rem) and one step per tree level (1 rem). The title truncates
//!   first, then the meta; trailing content never shrinks.
//! - Principles: one bold idea, that a list row is told only by its state
//!   (rest, selected, quiet selection), never by the screen it is on, so the
//!   Database tree, Scripts, the palette and the connections page read as one
//!   family; restraint elsewhere.
//!
//! Reviewed against the defaults it could fall into and revised: (1) a row per
//! screen with its own height (the 22 sites run from 1.6 to 2.667 rem, most of
//! the difference being where a row was copied from, not what it holds); (2) a
//! `compact` or `tall` flag: a row that holds a second line of its own is not a
//! list row (the board names those), so the API has no size; (3) a colour per
//! selection (blue in the palette, the list grey elsewhere): selection is one
//! look, and the tint stays for what means "current" (a view, a chosen option).

use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, rems};
use jnana_ui::system::{ListRow, MetaLine, SectionHeader, StatusDot};
use jnana_ui::AppIcon;

use crate::{Board, EntryPoint};

/// Where each piece is shown. All exist today: the board changes what they
/// look like, never how they are reached.
const OPENS: &[EntryPoint] = &[
    EntryPoint { place: "the Database panel's tree (⌘B, then Database): a schema, a table, a view, a column group", opens: "list rows, indented by depth, with a count or meta after the title", new: false },
    EntryPoint { place: "the Scripts panel's tree: a folder, a script", opens: "list rows, a script's location as meta", new: false },
    EntryPoint { place: "the Connections panel and the Start page's connections list: Open, All connections, a group's connections", opens: "list rows with the engine mark, the open dot at the end and the address as meta", new: false },
    EntryPoint { place: "⌘K: a result row, a folder row, a connection row, an action row", opens: "list rows with a leading icon, meta and a keycap or status at the end (the keyboard selection)", new: false },
    EntryPoint { place: "the new connection dialog: its page list, its pickers (engine, file, agent)", opens: "list rows, selected and quiet selection (the dialog's left list loses focus when a field is edited)", new: false },
    EntryPoint { place: "the terminal's and editor's completion list", opens: "stays its own (SuggestionList: two columns of its own, with a keyboard hint)", new: false },
    EntryPoint { place: "the Database inspector's header, its object line and the import table's rows", opens: "the meta line (\"public · table\", \"3 columns · 12 rows\")", new: false },
    EntryPoint { place: "Activity: a statement's connection and pid; the query tab's view summary; a terminal block's timing and transaction notes", opens: "the meta line", new: false },
];

pub const LIST_ROWS_META: Board = Board {
    id: "list-rows-meta",
    phase: "24",
    title: "The selectable list row and the line of meta words",
    note: "Two near-duplicates the screens hand-built, now library components. \
           ListRow: one height (1.625 rem), one inset (0.5 rem), one gap (0.375 rem), the title in 13 px ink, an optional leading mark, quiet meta after the title and trailing content at the end. Three looks: at rest (hover fills it with the list's hover grey; a hover cannot be drawn in a still, so the board shows rest), selected (the theme's list selection) and the quiet selection (a neutral fill, for a list that is not in focus). The title truncates first, then the meta; trailing content never shrinks. A tree row steps in 1 rem a level. \
           MetaLine: parts joined by one \" · \", 12 px muted; an empty part is skipped (no \"a ·  · b\", no trailing separator); no part left draws nothing; optionally one line with an ellipsis. \
           Stays a screen concern, on purpose: (1) rows with a second line of their own (the Start page's open row with its details; the connection dialog's page list left this list on 20 Dec 2026, when ListRow gained `summary`, board dialog-fields-pages; a query result with its SQL: a card or a block, not a row); (2) the palette's result row (40 px, 16 px icon, 16 px name, keycap) and its query rows (the SQL preview): the keyboard list is a different density by design, and gets ListRow only when the user asks for it; (3) the completion list (SuggestionList); (4) the inspector's column rows (28 px, hover only, mono type names, a tooltip: a table's rows); (5) the grid's rows. \
           Sites found (hand-built selectable rows, 22): explorer/lib.rs:1276 and :1444 (ListItem, 1.625 rem, kit selected); explorer/connections.rs:781 (a header, not a row), :817 (empty line), :845 (a connection row, 1.625 rem, list_active) and :999 (a group row, 1.625 rem, list_active); scripts/view/rows.rs:61 and :261 (ListItem, 1.625 rem); app/palette/view/rows.rs:88 (2.667 rem), :226, :311, :357 (primary tint); palette/view/conns.rs:242 (folder, 1.6 rem), :283 (connection, 2.0 rem), :356, :435; palette/view/queries.rs:131 and palette/view.rs:821 (chips and headers at 1.6 rem, not rows); palette/view.rs:1046 (an action row, 1.867 rem, primary tint); connections/start_view.rs:749 (list_active, py_2); connections/dialog/render.rs:549 (a page row, selection_tint; now a ListRow with a summary) and pickers.rs:72, :203, :294 (kit ListItem); ui/suggest.rs:451 (secondary_active); ui/query_row.rs:564 (primary tint). \
           What shifts visibly (old to new), ListRow: height 1.6 rem (palette folder and chip rows: palette/view/conns.rs:242), 1.75 rem (inspector columns, left alone) and 1.625 rem (Database, Scripts, connections: 6 sites) to 1.625 rem for every row in the family, so only the palette's 1.6 rem rows (a 0.4 px change) move; the palette's result row (2.667 rem), connection row (2.0 rem) and action row (1.867 rem) keep their height until the user asks (they stay the palette's own); selection: the palette's blue primary tint (rows.rs:226, :311, :357, conns.rs:248, :289, :355, view.rs:1046) to the theme's list selection, a grey in the light theme and a blue-grey in the dark theme, where the palette's selection is today a clearer blue (the one visible shift in the palette; the board shows the new look, ask before moving the palette); the dialog's quiet selection (secondary_active, suggest.rs:451) stays neutral and becomes the one quiet selection; inset: Database and Scripts 0.5 rem start and 0.375 rem end, connections 0.375 rem start (plus indent) and end, palette 0.533 rem both ends, to 0.5 rem both ends (about 1 to 2 px each); gap: 0.25 rem (Database, Scripts) and 0.375 rem (connections, palette folder 0.4 rem) to 0.375 rem; title: Database and Scripts 12 px medium muted ink (section rows) to 13 px ink at one weight where they are rows (the section roots, which are headings, stay SectionHeader); tree indent: connections' 1.6 rem group indent (conns.rs:283) to 1 rem a level. \
           What shifts visibly, MetaLine (about 20 muted-line sites, plus 25 strings that stay strings: tooltips, accessible names, transcript text and the terminal's own lines): import_dbeaver.rs:766 and :984 (what a connection comes with), palette/index.rs:341 (a row's detail), palette/view/rows.rs:98 (\" · conn\" after a header: 12 px normal weight, muted, as before), explorer/inspector.rs:567 (header meta) and :1037 (the footer's size and references), activity/lib.rs:435 and :436 (connection and pid), query/views.rs:121 (the view summary), ui/query_row.rs:579 (a row's meta), terminal/block.rs:732, :734 and :1233 (transaction and timing notes), terminal/tab/view.rs:922 (server line), connections/dialog/logic.rs:327, :493 and :507 (page summaries) and app/preferences.rs:481. Look: the sites already draw 12 px muted words, so the separator and colour do not move; the shifts are that an empty part no longer leaves a doubled or trailing \" · \" (logic.rs keeps its \"Default\" fallback by passing it as the one part), parts are trimmed, and a line that was clipped by its row (inspector.rs:567, palette/index.rs:341) now ends in an ellipsis where truncate() is asked for. Not moved: strings used as tooltips and accessible names (they keep their plain \" · \"; MetaLine draws, it is not a string builder), the status bar's pool words (connections/pool_ui.rs, two coloured parts) and transcript lines.",
    entry_points: OPENS,
    size: (760., 1700.),
    root: "list-rows-meta",
    render: list_rows_meta,
};

/// A variant in its own bordered frame, with its name beneath it.
fn cell(id: &'static str, width: f32, caption: &'static str, content: impl IntoElement, cx: &App) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .flex_none()
        .w(rems(width))
        .gap_1p5()
        .child(div().w_full().overflow_hidden().border_1().border_color(theme.border).rounded(theme.radius).p_1().child(content))
        .child(Label::new(caption).id(SharedString::from(format!("{id}-caption"))).text_xs().text_color(theme.muted_foreground))
        .into_any_element()
}

/// A wrapping line of cells.
fn line(cells: Vec<AnyElement>) -> AnyElement {
    h_flex().w_full().px_4().py_2().gap_4().items_start().flex_wrap().children(cells).into_any_element()
}

fn mark(cx: &App) -> Icon {
    Icon::new(AppIcon::Schema).small().text_color(cx.theme().muted_foreground)
}

fn count(id: &'static str, n: &'static str, cx: &App) -> Label {
    Label::new(n).id(id).text_xs().text_color(cx.theme().muted_foreground)
}

fn rows(cx: &App) -> Vec<AnyElement> {
    vec![
        cell("row-rest", 22., "At rest", ListRow::new("row-rest", "shop-pg"), cx),
        cell("row-selected", 22., "Selected", ListRow::new("row-selected", "shop-pg").selected(true), cx),
        cell("row-quiet", 22., "Selected, the list not in focus", ListRow::new("row-quiet", "shop-pg").selected(true).quiet_selection(), cx),
        cell("row-meta", 22., "With meta after the title", ListRow::new("row-meta", "shop-pg").meta(["Postgres", "localhost:5432"]), cx),
        cell("row-leading", 22., "With a leading mark", ListRow::new("row-leading", "public").leading(mark(cx)), cx),
        cell(
            "row-trailing",
            22.,
            "With trailing content: a count and a dot",
            ListRow::new("row-trailing", "orders").leading(mark(cx)).trailing(count("row-trailing-n", "12", cx)).trailing(StatusDot::accent().label("Open in a tab").id("row-trailing-dot")),
            cx,
        ),
        cell(
            "row-long",
            22.,
            "A long title truncates, then the meta",
            ListRow::new("row-long", "customer_order_line_items_archive_2019").meta(["Postgres", "reporting.internal.example.com:5432"]).trailing(count("row-long-n", "3", cx)),
            cx,
        ),
        cell("row-empty-meta", 22., "Empty meta parts are skipped", ListRow::new("row-empty-meta", "reports").meta(["", "", ""]), cx),
        cell(
            "row-tree",
            22.,
            "A tree: one step in a level",
            v_flex()
                .child(ListRow::new("row-tree-0", "shop").leading(mark(cx)))
                .child(ListRow::new("row-tree-1", "public").depth(1).leading(mark(cx)).selected(true))
                .child(ListRow::new("row-tree-2", "orders").depth(2).meta(["table"])),
            cx,
        ),
    ]
}

fn metas(cx: &App) -> Vec<AnyElement> {
    vec![
        cell("meta-two", 22., "Parts joined by one separator", div().px_2().py_1().child(MetaLine::new("meta-two").items(["public", "table"])), cx),
        cell("meta-many", 22., "Several parts", div().px_2().py_1().child(MetaLine::new("meta-many").items(["3 columns", "12 rows", "1.2 s"])), cx),
        cell("meta-skip", 22., "Empty parts skipped: \"public\", \"\", \"table\", \" \"", div().px_2().py_1().child(MetaLine::new("meta-skip").item("public").item("").item("table").item(" ")), cx),
        cell("meta-one", 22., "One part: no separator", div().px_2().py_1().child(MetaLine::new("meta-one").item("table")), cx),
        cell("meta-none", 22., "No part: nothing drawn (the empty frame)", div().px_2().py_1().h(rems(1.)).child(MetaLine::new("meta-none").item("")), cx),
        cell(
            "meta-truncate",
            22.,
            "One line, cut with an ellipsis",
            div().px_2().py_1().child(MetaLine::new("meta-truncate").items(["reporting.internal.example.com:5432", "Postgres 16.2", "read-only", "Production"]).truncate()),
            cx,
        ),
        cell(
            "meta-wrap",
            22.,
            "Without truncate: wraps like words",
            div().px_2().py_1().child(MetaLine::new("meta-wrap").items(["reporting.internal.example.com:5432", "Postgres 16.2", "read-only", "Production"])),
            cx,
        ),
    ]
}

fn used(cx: &App) -> Vec<AnyElement> {
    vec![
        cell(
            "used-connections",
            24.,
            "Connections panel: Open, then a group",
            v_flex()
                .child(SectionHeader::new("used-connections-open", "Open").meta("2 tabs"))
                .child(ListRow::new("used-connections-a", "shop-pg").leading(mark(cx)).selected(true).meta(["localhost:5432"]).trailing(StatusDot::accent().label("Open in a tab").id("used-connections-a-dot")))
                .child(ListRow::new("used-connections-b", "shop-maria").leading(mark(cx)).meta(["localhost:3306"]))
                .child(SectionHeader::new("used-connections-all", "Staging").meta("2 connections"))
                .child(ListRow::new("used-connections-c", "staging-pg").depth(1).leading(mark(cx)).meta(["staging.internal:5432"]))
                .child(ListRow::new("used-connections-d", "staging-oracle").depth(1).leading(mark(cx)).meta(["staging.internal:1521"])),
            cx,
        ),
        cell(
            "used-database",
            24.,
            "Database tree: schema, tables",
            v_flex()
                .child(ListRow::new("used-database-s", "public").leading(mark(cx)).trailing(count("used-database-s-n", "6", cx)))
                .child(ListRow::new("used-database-t1", "orders").depth(1).leading(mark(cx)).selected(true).meta(["table"]))
                .child(ListRow::new("used-database-t2", "order_lines").depth(1).leading(mark(cx)).meta(["table"]))
                .child(ListRow::new("used-database-t3", "revenue_by_month").depth(1).leading(mark(cx)).meta(["view"])),
            cx,
        ),
        cell(
            "used-scripts",
            24.,
            "Scripts: a folder, scripts with their location",
            v_flex()
                .child(ListRow::new("used-scripts-f", "reports").leading(mark(cx)))
                .child(ListRow::new("used-scripts-a", "monthly_revenue.sql").depth(1).meta(["shop-pg"]))
                .child(ListRow::new("used-scripts-b", "refresh_cache.sql").depth(1).selected(true).quiet_selection().meta(["shop-pg"])),
            cx,
        ),
        cell(
            "used-pages",
            24.,
            "New connection dialog: the page list (selected, list not in focus)",
            v_flex()
                .child(ListRow::new("used-pages-a", "Connection").selected(true).quiet_selection())
                .child(ListRow::new("used-pages-b", "Security"))
                .child(ListRow::new("used-pages-c", "Agent").meta(["Default"])),
            cx,
        ),
        cell(
            "used-inspector",
            24.,
            "Inspector: the object line and its footer's facts",
            v_flex()
                .gap_1()
                .px_2()
                .py_1()
                .child(Label::new("shop_orders").id("used-inspector-name").text_sm())
                .child(MetaLine::new("used-inspector-meta").items(["public", "table"]))
                .child(MetaLine::new("used-inspector-facts").items(["12 columns", "48 KB", "2 indexes"])),
            cx,
        ),
        cell(
            "used-activity",
            24.,
            "Activity: a statement's connection and pid, then a view's summary",
            v_flex()
                .gap_1()
                .px_2()
                .py_1()
                .child(MetaLine::new("used-activity-pid").items(["shop-pg", "pid 4821", "idle in transaction"]))
                .child(MetaLine::new("used-activity-view").items(["qty >= 2", "sort cart_id ↑", "2 hidden", "id, note pinned"]).truncate()),
            cx,
        ),
    ]
}

fn list_rows_meta(_: &mut Window, cx: &mut App) -> AnyElement {
    let cx: &App = cx;
    v_flex()
        .id(LIST_ROWS_META.root)
        .w_full()
        .child(SectionHeader::new("lrm-row-header", "List row").meta("rest, selected, quiet selection"))
        .child(line(rows(cx)))
        .child(SectionHeader::new("lrm-meta-header", "Meta line").meta("one separator, empty parts skipped"))
        .child(line(metas(cx)))
        .child(SectionHeader::new("lrm-used-header", "In the places they are used").meta("old sites, one component"))
        .child(line(used(cx)))
        .test_support()
        .into_any_element()
}
