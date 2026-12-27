//! Board `edit-schema`: a table's definition edited on a page of its own
//! (docs/PHASE35.md), second design (27 Dec 2026, after the user's "Review the
//! edit schema design and improve upon it"). The first state can be used: cells
//! open, columns and indexes are added, dropped and taken back, the SQL is
//! reviewed in the panel at the right and applied there.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new, and less of it. Dashed amber means "typed, not sent", as
//!   in the table tab; an amber triangle only what will be refused, red only
//!   what is lost or was refused; olive a primary key, apricot a foreign one.
//! - Type: Inter, the grid's size and its 22 px lines; the code face only for
//!   expressions and SQL.
//! - Layout: the page is the table and nothing else, at full width. Its name
//!   and comment are the page's title, its columns the page, its indexes the
//!   few lines under them. Columns are as wide as what they hold.
//! - Principle: everything that can be said about the table is a cell, edited
//!   with the keys of the grid, and each fact is said once.
//! - One idea: nothing stands beside the table until it is asked for. The
//!   first change puts three words into the bar that is there; Review SQL opens
//!   the statements where Table details stands in a table tab, and only there
//!   is the button that sends them. That list is plan, progress and report.
//!
//! Reviewed against the defaults it could fall into: a preview always open
//! takes a third of the page to say "nothing"; one that opens by itself moves
//! the table under the typing hand; an Apply in the page would send what isn't
//! in sight; a toolbar with "Add column, Add index, Drop" stands far from the
//! line it is about, so those are at the last line, the line's end and its menu.
//!
//! Not here: the parts (`jnana_ui::system`), the state that can be used
//! (`live`) and the table and SQL behind it (`draft`); the tab bar and the
//! panel's place are the app's, drawn here.

mod draft;
mod live;
#[cfg(test)]
mod live_tests;

use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window, div, prelude::FluentBuilder as _, px, rems,
};
use jnana_ui::system::{
    ApplyBar, Band, BottomLine, ChangePlan, CommitGuard, DiffKind, DraftCell, DraftRow, DraftSheet, DraftStack, DraftStatus, DraftTitle, DraftWidth, IconButton,
    MarkKind, OpenCell, PickList, PlanStep, SectionHeader, Tag, Tone,
};
use jnana_ui::{ACTIVE_TAB_LINE, AppIcon, TAB_HEIGHT, TabKind, tab_close_button, tab_kind_icon, tab_label, tab_prefix};

use crate::{Board, EntryPoint};

pub const EDIT_SCHEMA: Board = Board {
    id: "edit-schema",
    phase: "35",
    title: "Editing a table's schema on a page of its own",
    note: "The first state can be used: double-click a cell or type to edit it, use New column, Index and the button at a line's end, or right-click a line. In Type, \"numeric(10,2) not null default 0\" fills the line. In an index a comma takes the next column. Review SQL (or the secondary key with Enter, or with I) opens what runs; Apply is there. Making note not null will be refused. Everything else is a picture; nothing is ever sent.",
    entry_points: &[
        EntryPoint { place: "a table's right-click menu in the Database panel: \"Edit schema\", under \"Open schema\"", opens: "the table's Edit schema tab, the open one if there is one", new: false },
        EntryPoint { place: "a schema's right-click menu in the Database panel: \"New table…\"", opens: "the same page, empty, its name to be typed", new: false },
        EntryPoint { place: "the schema tab's path row; a table tab's right-click menu; Table details' header and a double click on one of its columns; the palette", opens: "the table's Edit schema tab", new: false },
        EntryPoint { place: "\"Review SQL\" in the page's path row, from the first change; ⌘↵ (Ctrl+Enter off macOS) while the panel is closed", opens: "What runs, in the place of Table details at the right", new: true },
        EntryPoint { place: "⌘I, the panel button at the end of the tab bar, View menu and palette (\"What runs\" in this tab, \"Table details\" in the others)", opens: "the same panel, or closes it; remembered apart from Table details", new: true },
        EntryPoint { place: "\"1 will be refused\" in the path row", opens: "the cell it is about", new: true },
        EntryPoint { place: "⌘↵ while What runs is open; the button at its foot", opens: "Apply, with its question where there is one", new: true },
        EntryPoint { place: "a line's end, while the pointer or the selection is on it; its right-click menu", opens: "Drop; in the menu also Undo changes, Index on this column, Copy name", new: true },
        EntryPoint { place: "\"Show 1 foreign key\" under the indexes", opens: "the foreign keys' own lines, with their rule and name", new: true },
        EntryPoint { place: "\"Show those rows\" at a warning or a refused statement", opens: "the table tab, filtered to the rows in the way", new: false },
        EntryPoint { place: "↵, F2 or a character on a cell; Tab, ↵, Esc while typing; ⌘⌫; ⌘Z; ⌥↑ ⌥↓; ⌘F", opens: "as in the grid; ↵ on the last column adds the next", new: false },
    ],
    size: (1400., 5620.),
    root: "edit-schema",
    render,
};

// ---------------------------------------------------------------------------
// The table: name, type, not null, default, points to, comment
// ---------------------------------------------------------------------------

type Col = (&'static str, &'static str, bool, &'static str, &'static str, &'static str);

const ORDERS: [Col; 11] = [
    ("id", "bigint", true, IDENTITY, "", ""),
    ("customer_id", "bigint", true, "", "customers.id", ""),
    ("status", "text", true, "'new'", "", ""),
    ("total", "numeric(10,2)", true, "0", "", "After discount"),
    ("currency", "char(3)", true, "'EUR'", "", ""),
    ("placed_at", "timestamp with time zone", true, "now()", "", ""),
    ("shipped_at", "timestamp with time zone", false, "", "", ""),
    ("courier_id", "bigint", false, "", "", ""),
    ("note", "text", false, "", "", ""),
    ("legacy_ref", "text", false, "", "", "From the old shop"),
    ("updated_at", "timestamp with time zone", true, "now()", "", ""),
];

const TABLE_COMMENT: &str = "One line per checkout";

/// Said in place of an identity column's default.
const IDENTITY: &str = "identity";

fn column_headings() -> Vec<(&'static str, DraftWidth)> {
    vec![
        ("Key", DraftWidth::Mark),
        ("Column", DraftWidth::Word),
        ("Type", DraftWidth::Word),
        ("Not null", DraftWidth::Short),
        ("Default", DraftWidth::Word),
        ("Points to", DraftWidth::Word),
        ("Comment", DraftWidth::Rest),
    ]
}

fn default_cell(value: &str) -> DraftCell {
    if value == IDENTITY || value == "auto_increment" { DraftCell::quiet(value.to_string()) } else { DraftCell::code(value.to_string()) }
}

fn cells((name, kind, not_null, default, target, comment): Col) -> Vec<DraftCell> {
    vec![
        DraftCell::key(name == "id"),
        DraftCell::text(name),
        DraftCell::text(kind),
        DraftCell::tick(not_null),
        default_cell(default),
        DraftCell::target(target),
        DraftCell::text(comment),
    ]
}

fn plain(columns: &[Col]) -> Vec<DraftRow> {
    columns.iter().map(|column| DraftRow::new(cells(*column))).collect()
}

/// Under the columns: what isn't a cell of one of them. The first heading is
/// the sheet's name too. Foreign keys are in "Points to"; asked for, they have
/// lines here, with what happens on a delete.
fn key_headings(foreign: bool) -> Vec<(&'static str, DraftWidth)> {
    let mut headings = vec![("Indexes and other keys", DraftWidth::Phrase), ("Columns", DraftWidth::Phrase)];
    if foreign {
        headings.extend([("Points to", DraftWidth::Word), ("On delete", DraftWidth::Word)]);
    }
    headings.push(("Name", DraftWidth::Phrase));
    headings
}

fn key_cells(kind: &'static str, over: &'static str, name: &'static str) -> Vec<DraftCell> {
    let over = if kind == "Check" { DraftCell::code(over) } else { DraftCell::text(over) };
    vec![DraftCell::text(kind), over, DraftCell::text(name)]
}

fn keys() -> Vec<DraftRow> {
    [("Primary key", "id", "orders_pkey"), ("Index", "placed_at", "orders_placed_at_idx"), ("Check", "total >= 0", "orders_total_check")]
        .into_iter()
        .map(|(kind, over, name)| DraftRow::new(key_cells(kind, over, name)))
        .collect()
}

// ---------------------------------------------------------------------------
// The page
// ---------------------------------------------------------------------------

fn part(id: &str, part: &str) -> SharedString {
    format!("{id}-{part}").into()
}

fn column_sheet(id: &str, rows: Vec<DraftRow>) -> DraftSheet {
    DraftSheet::new(part(id, "columns"), column_headings(), rows).numbered().add("New column").on_undo(|_, _, _| {}).on_drop_line(|_, _, _| {})
}

fn key_sheet(id: &str, rows: Vec<DraftRow>, foreign: bool) -> DraftSheet {
    let sheet = DraftSheet::new(part(id, "keys"), key_headings(foreign), rows).on_undo(|_, _, _| {}).on_drop_line(|_, _, _| {});
    sheet.add("Index").add("Unique").add("Check").add("Foreign key over several columns")
}

/// What stands on the page itself.
struct Middle {
    title: DraftTitle,
    production: bool,
    status: Option<DraftStatus>,
    columns: DraftSheet,
    keys: DraftSheet,
    count: SharedString,
    hint: SharedString,
}

fn title(id: &str, name: DraftCell) -> DraftTitle {
    DraftTitle::new(part(id, "title"), name, DraftCell::text(TABLE_COMMENT))
}

/// The page: the path that ends in the table's own name, what waits in the
/// draft, the ways to its other tabs; the sheets; the line under them.
fn middle(id: &str, page: Middle, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let path = h_flex()
        .flex_none()
        .w_full()
        .h(jnana_ui::BAR_HEIGHT)
        .px_3()
        .gap_1()
        .items_center()
        .border_b_1()
        .border_color(theme.border)
        .text_xs()
        .child(div().flex_none().child(Label::new("shop / public /").id(part(id, "path")).text_color(theme.muted_foreground)))
        .child(page.title)
        .children(page.production.then(|| Tag::new("Production").tone(Tone::Danger)))
        .child(div().flex_1())
        .children(page.status)
        .child(IconButton::in_bar(part(id, "find"), AppIcon::Search, "Find a column"))
        .child(IconButton::in_bar(part(id, "schema"), AppIcon::SchemaMap, "Show schema"))
        .child(IconButton::in_bar(part(id, "rows"), AppIcon::Table, "Show rows"));
    v_flex()
        .size_full()
        .min_w_0()
        .child(path)
        .child(div().flex_1().min_h_0().w_full().child(DraftStack::new(part(id, "sheets")).sheet(page.columns).sheet(page.keys)))
        .child(BottomLine::new().count(Some(page.count)).hint(Some(page.hint)))
        .into_any_element()
}

/// What runs, in the place and with the head of Table details: Copy SQL and ×
/// over the statements, the button that sends them under them.
struct Runs {
    count: SharedString,
    plan: ChangePlan,
    foot: Option<ApplyBar>,
}

fn panel(
    id: &str,
    runs: Runs,
    on_copy: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let head = Band::header(part(id, "runs"))
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_2()
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(Label::new("What runs").id(part(id, "runs-title"))))
                .child(div().text_xs().text_color(muted).child(Label::new(runs.count).id(part(id, "runs-count")))),
        )
        .child(
            h_flex()
                .flex_none()
                .child(IconButton::new(part(id, "copy"), AppIcon::Copy, "Copy SQL").on_click(on_copy))
                .child(IconButton::new(part(id, "close"), AppIcon::Close, "Close What runs").on_click(on_close)),
        );
    v_flex()
        .id(part(id, "panel"))
        .test_support()
        .size_full()
        .bg(theme.sidebar)
        .text_color(theme.sidebar_foreground)
        .child(head)
        .child(div().flex_1().min_h_0().child(runs.plan))
        .children(runs.foot)
        .into_any_element()
}

/// A page that is a picture, as tall as said, with the panel where it is open.
fn page(id: &'static str, tall: f32, main: Middle, runs: Option<Runs>, cx: &App) -> AnyElement {
    let border = cx.theme().border;
    let side = runs.map(|runs| div().flex_none().w(rems(PANEL)).h_full().border_l_1().border_color(border).child(panel(id, runs, |_, _, _| {}, |_, _, _| {}, cx)));
    h_flex()
        .id(id)
        .w_full()
        .h(rems(tall))
        .items_stretch()
        .overflow_hidden()
        .border_1()
        .border_color(border)
        .child(div().flex_1().min_w_0().h_full().child(middle(id, main, cx)))
        .children(side)
        .into_any_element()
}

/// The panel's width when none is remembered, and what it can be dragged to
/// (those of Table details), in rem.
const PANEL: f32 = 26.;
const PANEL_LEAST: f32 = 17.5;
const PANEL_MOST: f32 = 37.5;

fn section(id: &'static str, title: &'static str, meta: &'static str, content: AnyElement) -> AnyElement {
    v_flex().w_full().child(SectionHeader::new(id, title).when(!meta.is_empty(), |head| head.meta(meta))).child(content).into_any_element()
}

/// Text with its caret, as a field draws it.
fn typed(id: &'static str, text: &'static str, cx: &App) -> AnyElement {
    let field = h_flex().items_center().child(text).child(div().w(px(1.)).h(rems(0.9)).bg(cx.theme().foreground));
    let cell = OpenCell::new(id, field);
    let cell = if text.is_empty() { cell } else { cell.changed() };
    cell.into_any_element()
}

const REST: &str = "Double-click or ↵ to change any cell · right-click for more";
const TYPING: &str = "Tab right · ↵ below · Esc undo";
const CHOOSING: &str = "↑ ↓ choose · ↵ take it · Esc close the list";

const ALL_OR_NOTHING: &str = "All or nothing: if a statement fails, the table stays as it was.";
const BEGIN: &str = "BEGIN;\nSET LOCAL lock_timeout = '10s';";
const COMMIT: &str = "COMMIT;";
/// The two in one line.
const AROUND: &str = "BEGIN, 10 s lock limit, COMMIT";

const LOST: &str = "Deletes its values in about 48,200 rows. After COMMIT they can't be brought back.";
const NO_NOTE: &str = "212 rows have no note, so this will be refused.";

fn waits(id: &str, says: &'static str) -> DraftStatus {
    DraftStatus::new(part(id, "draft"), says).on_discard(|_, _, _| {})
}

// ---------------------------------------------------------------------------
// The states
// ---------------------------------------------------------------------------

/// `sql` with one change of it selected.
fn lit(step: PlanStep, change: usize, sql: &str, clause: &str) -> PlanStep {
    let from = sql.find(clause).unwrap_or_default();
    step.lit(change, from..from + clause.len())
}

fn total_changed() -> DraftRow {
    let mut total = cells(ORDERS[3]);
    total[draft::KIND] = DraftCell::text("numeric(12,2)").was("numeric(10,2)");
    DraftRow::new(total).changed()
}

/// Nothing but the word itself and three words in the bar above.
fn one_word(cx: &App) -> AnyElement {
    let id = "es-word";
    let mut rows = plain(&ORDERS);
    rows[3] = total_changed();
    let main = Middle {
        title: title(id, DraftCell::text("orders")),
        production: false,
        status: Some(waits(id, "1 change").review("Review SQL", |_, _, _| {})),
        columns: column_sheet(id, rows).selected(3, draft::KIND),
        keys: key_sheet(id, keys(), false).also("Show 1 foreign key", |_, _, _| {}),
        count: "11 columns".into(),
        hint: "was numeric(10,2) · ↵ edit".into(),
    };
    page(id, 34., main, None, cx)
}

/// Four changes, one of which the server will refuse.
fn several_rows() -> Vec<DraftRow> {
    let mut rows = plain(&ORDERS);
    rows[3] = total_changed();
    let mut courier = cells(ORDERS[7]);
    courier[draft::TARGET] = DraftCell::target("couriers.id").was("");
    rows[7] = DraftRow::new(courier).changed();
    let mut note = cells(ORDERS[8]);
    note[draft::NOT_NULL] = DraftCell::tick(true).was("no").will_be_refused(NO_NOTE);
    rows[8] = DraftRow::new(note).changed();
    rows.push(DraftRow::new(cells(("gift_wrap", "boolean", true, "false", "", ""))).added());
    rows
}

fn several(cx: &App) -> AnyElement {
    let id = "es-several";
    let sql = "ALTER TABLE public.orders\n  ALTER COLUMN total TYPE numeric(12,2),\n  ALTER COLUMN note SET NOT NULL,\n  ADD COLUMN gift_wrap boolean NOT NULL DEFAULT false;";
    let all = PlanStep::new(sql)
        .does(DiffKind::Edit, "Change total from numeric(10,2) to numeric(12,2)")
        .does(DiffKind::Edit, "Require a value in note")
        .does(DiffKind::Insert, "Add gift_wrap")
        .warns(Tone::Warning, NO_NOTE)
        .fix("Show those rows", |_, _, _| {});
    let point = PlanStep::new("ALTER TABLE public.orders\n  ADD FOREIGN KEY (courier_id)\n  REFERENCES public.couriers (id);").does(DiffKind::Insert, "Point courier_id to couriers.id");
    let steps = vec![lit(all, 1, sql, "ALTER COLUMN note SET NOT NULL"), point];
    let runs = Runs {
        count: "2 statements".into(),
        plan: ChangePlan::new(part(id, "plan"), steps).within(BEGIN, COMMIT).folded(AROUND).on_go(|_, _, _, _| {}),
        foot: Some(ApplyBar::new(part(id, "bar"), "Apply 4 changes").foot().says(Tone::Muted, ALL_OR_NOTHING)),
    };
    let main = Middle {
        title: title(id, DraftCell::text("orders")),
        production: false,
        status: Some(waits(id, "4 changes").refusal("1 will be refused", |_, _, _| {})),
        columns: column_sheet(id, several_rows()).selected(8, draft::NOT_NULL),
        keys: key_sheet(id, keys(), false).also("Show 2 foreign keys", |_, _, _| {}),
        count: "12 columns".into(),
        hint: "was no · Space turns it".into(),
    };
    page(id, 36., main, Some(runs), cx)
}

fn choosing(cx: &App) -> AnyElement {
    let id = "es-type";
    let mut rows = plain(&ORDERS);
    rows.push(DraftRow::new(cells(("weight", "", false, "", "", ""))).added());
    let columns = column_sheet(id, rows).selected(11, draft::KIND).open(11, draft::KIND, |_, cx| typed("es-type-open", "num", cx)).beneath(|_, _| {
        PickList::new("es-type-list")
            .heading("In this table")
            .item("numeric(10,2)", "total")
            .heading("Types")
            .item("numeric", "exact, any size")
            .item("numeric(p,s)", "exact, p digits with s after the point")
            .item("numrange", "a range of numbers")
            .note("Any type can be typed, and more: numeric(8,3) not null default 0")
            .into_any_element()
    });
    let main = Middle {
        title: title(id, DraftCell::text("orders")),
        production: false,
        status: Some(waits(id, "1 change").review("Review SQL", |_, _, _| {})),
        columns,
        keys: key_sheet(id, keys(), false).also("Show 1 foreign key", |_, _, _| {}),
        count: "12 columns".into(),
        hint: CHOOSING.into(),
    };
    page(id, 36., main, None, cx)
}

fn indexing(cx: &App) -> AnyElement {
    let id = "es-index";
    let mut rows = keys();
    rows.push(DraftRow::new(key_cells("Index", "", "")).added());
    let keys = key_sheet(id, rows, false).also("Show 1 foreign key", |_, _, _| {});
    let keys = keys.selected(3, 1).open(3, 1, |_, cx| typed("es-index-open", "customer_id, pla", cx)).beneath(|_, _| {
        PickList::new("es-index-list").heading("Columns").item("placed_at", "timestamp with time zone").note("A comma adds the next, ↵ is done. Order counts.").into_any_element()
    });
    let main = Middle {
        title: title(id, DraftCell::text("orders")),
        production: false,
        status: None,
        columns: column_sheet(id, plain(&ORDERS)),
        keys,
        count: "11 columns".into(),
        hint: CHOOSING.into(),
    };
    page(id, 36., main, None, cx)
}

fn before_applying(cx: &App) -> AnyElement {
    let id = "es-ask";
    let mut rows = plain(&ORDERS);
    rows[3] = total_changed();
    rows[9] = DraftRow::new(cells(ORDERS[9])).dropped();
    let drop = "ALTER TABLE public.orders\n  DROP COLUMN legacy_ref;";
    let steps = vec![
        PlanStep::new("ALTER TABLE public.orders\n  ALTER COLUMN total TYPE numeric(12,2);").does(DiffKind::Edit, "Change total from numeric(10,2) to numeric(12,2)"),
        lit(PlanStep::new(drop).does(DiffKind::Delete, "Drop legacy_ref").warns(Tone::Danger, LOST), 0, drop, "DROP COLUMN legacy_ref"),
    ];
    let guard = CommitGuard {
        question: "Drop legacy_ref and make 1 other change to public.orders?".into(),
        strong: Some("On shop, which is Production.".into()),
        also: Some("Its values in about 48,200 rows can't be brought back.".into()),
        open: true,
    };
    let runs = Runs {
        count: "2 statements".into(),
        plan: ChangePlan::new(part(id, "plan"), steps).within(BEGIN, COMMIT).folded(AROUND).on_go(|_, _, _, _| {}),
        foot: Some(ApplyBar::new(part(id, "bar"), "Apply 2 changes").foot().loses_data().says(Tone::Muted, ALL_OR_NOTHING).guard(guard)),
    };
    let main = Middle {
        title: title(id, DraftCell::text("orders")),
        production: true,
        status: Some(waits(id, "2 changes")),
        columns: column_sheet(id, rows).selected(9, draft::NAME),
        keys: key_sheet(id, keys(), false).also("Show 1 foreign key", |_, _, _| {}),
        count: "11 columns".into(),
        hint: "To be dropped · the button at its end takes that back".into(),
    };
    page(id, 36., main, Some(runs), cx)
}

fn failed(cx: &App) -> AnyElement {
    let id = "es-failed";
    let columns: [Col; 9] = [
        ("id", "bigint", true, "auto_increment", "", ""),
        ("customer_id", "bigint", true, "", "", ""),
        ("status", "varchar(20)", true, "'new'", "", ""),
        ("total", "decimal(12,2)", true, "0.00", "", "After discount"),
        ("currency", "char(3)", true, "'EUR'", "", ""),
        ("placed_at", "datetime", true, "CURRENT_TIMESTAMP", "", ""),
        ("courier_id", "bigint", false, "", "", ""),
        ("note", "text", false, "", "", ""),
        ("legacy_ref", "varchar(64)", false, "", "", "From the old shop"),
    ];
    let mut rows = plain(&columns);
    let mut customer = cells(columns[1]);
    customer[draft::TARGET] = DraftCell::target("customers.id").was("").refused();
    rows[1] = DraftRow::new(customer).changed().refused();
    rows[8] = DraftRow::new(cells(columns[8])).dropped();
    let key_rows = vec![DraftRow::new(key_cells("Primary key", "id", "PRIMARY")), DraftRow::new(key_cells("Index", "placed_at", "orders_placed_at_idx"))];
    let steps = vec![
        PlanStep::new("ALTER TABLE shop.orders\n  MODIFY COLUMN total decimal(12,2) NOT NULL DEFAULT 0.00 COMMENT 'After discount',\n  ADD COLUMN courier_id bigint NULL AFTER placed_at;")
            .does(DiffKind::Edit, "Change total from decimal(10,2) to decimal(12,2)")
            .does(DiffKind::Insert, "Add courier_id")
            .state(MarkKind::Committed),
        PlanStep::new("ALTER TABLE shop.orders\n  ADD CONSTRAINT orders_customer_id_fk\n  FOREIGN KEY (customer_id) REFERENCES shop.customers (id);")
            .does(DiffKind::Insert, "Point customer_id to customers.id")
            .refused("Cannot add or update a child row: a foreign key constraint fails (1452)", "3 orders have a customer_id that no customer has.")
            .fix("Show those rows", |_, _, _| {}),
        PlanStep::new("ALTER TABLE shop.orders\n  DROP COLUMN legacy_ref;")
            .does(DiffKind::Delete, "Drop legacy_ref")
            .warns(Tone::Danger, "Deletes its values in about 48,200 rows. They can't be brought back.")
            .state(MarkKind::NotRun),
    ];
    let runs = Runs {
        count: "1 of 3 done".into(),
        plan: ChangePlan::new(part(id, "plan"), steps).on_go(|_, _, _, _| {}),
        foot: Some(
            ApplyBar::new(part(id, "bar"), "Apply the 2 left")
                .foot()
                .loses_data()
                .says(Tone::Warning, "Stopped at the second. MySQL can't undo the first: it is done and stays."),
        ),
    };
    let main = Middle {
        title: title(id, DraftCell::text("orders")),
        production: false,
        status: Some(waits(id, "2 changes left")),
        columns: column_sheet(id, rows).selected(1, draft::TARGET),
        keys: key_sheet(id, key_rows, false),
        count: "9 columns".into(),
        hint: REST.into(),
    };
    page(id, 38., main, Some(runs), cx)
}

fn new_table(cx: &App) -> AnyElement {
    let id = "es-new";
    let main = Middle {
        title: DraftTitle::new(part(id, "title"), DraftCell::quiet("Name the table"), DraftCell::quiet("Add a comment")).selected(0).open(0, typed("es-new-open", "", cx)),
        production: false,
        status: None,
        columns: column_sheet(id, plain(&ORDERS[..1])),
        keys: key_sheet(id, vec![DraftRow::new(key_cells("Primary key", "id", ""))], false),
        count: "1 column".into(),
        hint: "Name the table · ↵ to its first column".into(),
    };
    page(id, 20., main, None, cx)
}

/// The same page with less room: the comment gives way, the sheets scroll
/// sideways as one, and what waits stays in sight.
fn narrow(cx: &App) -> AnyElement {
    let id = "es-narrow";
    let main = Middle {
        title: title(id, DraftCell::text("orders")),
        production: false,
        status: Some(waits(id, "4 changes").refusal("1 will be refused", |_, _, _| {}).review("Review SQL", |_, _, _| {})),
        columns: column_sheet(id, several_rows()).selected(8, draft::NOT_NULL),
        keys: key_sheet(id, keys(), false).also("Show 2 foreign keys", |_, _, _| {}),
        count: "12 columns".into(),
        hint: NO_NOTE.into(),
    };
    div().w(rems(46.)).child(page(id, 36., main, None, cx)).into_any_element()
}

// ---------------------------------------------------------------------------
// The board
// ---------------------------------------------------------------------------

/// A tab of the bar. Its kind is in its name, not in its icon alone.
fn tab(id: &'static str, icon: AppIcon, said: &'static str, front: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    div()
        .id(id)
        .test_support()
        .role(Role::Tab)
        .aria_label(said)
        .aria_selected(front)
        .relative()
        .flex_none()
        .h(TAB_HEIGHT)
        .pr_2()
        .flex()
        .items_center()
        .child(tab_prefix(tab_kind_icon(icon, TabKind::Table, front, cx)))
        .child(div().flex_none().ml(rems(20. / 15.)).when(!front, |d| d.text_color(theme.muted_foreground)).child(tab_label("orders")))
        .when(front, |tab| {
            tab.child(div().flex_none().ml_1().child(tab_close_button(Button::new(part(id, "close")).accessibility_label("Close tab"), AppIcon::Close)))
                .child(div().absolute().bottom_0().left_0().right_0().h(ACTIVE_TAB_LINE).bg(theme.primary))
        })
        .into_any_element()
}

/// The three tabs of one table, this one in front, and at the bar's end the
/// button of the panel at the right.
fn tabs(open: bool, on_panel: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static, cx: &App) -> AnyElement {
    let theme = cx.theme();
    h_flex()
        .flex_none()
        .w_full()
        .bg(theme.title_bar)
        .border_b_1()
        .border_color(theme.border)
        .child(tab("es-tab-rows", AppIcon::Table, "orders, rows", false, cx))
        .child(tab("es-tab-schema", AppIcon::SchemaMap, "orders, schema", false, cx))
        .child(tab("es-tab-edit", AppIcon::Write, "orders, edit schema", true, cx))
        .child(div().flex_1())
        .child(div().px_2().child(IconButton::in_bar_end("es-tab-panel", AppIcon::Inspector, "What runs").pressed(open).on_click(on_panel)))
        .into_any_element()
}

/// The page that can be used, alone.
fn live_page(window: &mut Window, cx: &mut App) -> AnyElement {
    window.use_keyed_state("es-live", cx, |_, cx| live::Live::new(cx)).into_any_element()
}

fn render(window: &mut Window, cx: &mut App) -> AnyElement {
    let live = live_page(window, cx);
    v_flex()
        .id(EDIT_SCHEMA.root)
        .test_support()
        .w_full()
        .px_2()
        .pb_3()
        .gap_4()
        .child(section("es-s1", "Untouched, in its tab", "can be used", live))
        .child(section("es-s2", "One word changed", "", one_word(cx)))
        .child(section("es-s3", "Four changes, one will be refused", "PostgreSQL", several(cx)))
        .child(section("es-s4", "Choosing a type", "", choosing(cx)))
        .child(section("es-s5", "An index over two columns", "", indexing(cx)))
        .child(section("es-s6", "A column goes, on Production", "PostgreSQL", before_applying(cx)))
        .child(section("es-s7", "The second of three refused", "MySQL", failed(cx)))
        .child(section("es-s8", "A new table", "", new_table(cx)))
        .child(section("es-s9", "A narrow window", "", narrow(cx)))
        .into_any_element()
}
