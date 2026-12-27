//! Board `edit-schema`: a table's definition edited on a page of its own
//! (docs/PHASE35.md). The first state can be used: cells open, columns are
//! added, dropped and taken back, and the SQL beside them follows.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. Dashed amber means "typed, not sent", as in the table
//!   tab; plus, pencil and minus in green, amber and red say what will happen
//!   to a line; olive for a primary key and apricot for a foreign one, as on
//!   the schema map. Red is kept for what is lost or refused.
//! - Type: Inter, the grid's size; the code face only for expressions and SQL.
//! - Layout: the table on the left as sheets of one make (the table itself,
//!   its columns, its keys and indexes), under each other and with no tabs; on
//!   the right the statements. Both always in sight.
//! - Principle: everything that can be said about the table is a cell, edited
//!   with the keys of the grid.
//! - One idea: the SQL on the right is not a preview. The same list is the
//!   plan, then the progress, then the report of what ran and what did not.
//!
//! Reviewed against the defaults it could fall into: tabs for columns,
//! indexes and keys with a form in each hide what belongs together and what
//! was changed; a dialog with the script comes after the decisions it should
//! inform; coloured whole lines would say "has run", which in the table tab
//! they do, so a draft is dashed instead.
//!
//! Not here: the parts (`jnana_ui::system`: `DraftSheet`, `PickList`,
//! `ChangePlan`, `ApplyBar`), the state that can be used (`live`); the tab bar
//! and the path row are the app's, drawn here.

mod live;
#[cfg(test)]
mod live_tests;

use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div, prelude::FluentBuilder as _, px, rems,
};
use jnana_ui::system::{
    ApplyBar, BottomLine, ChangePlan, CommitGuard, DiffKind, DraftCell, DraftRow, DraftSheet, DraftWidth, IconButton, MarkKind, OpenCell, PickList, PlanStep,
    SectionHeader, SegmentedChoice, Tag, Tone,
};
use jnana_ui::{ACTIVE_TAB_LINE, AppIcon, TAB_HEIGHT, TabKind, tab_close_button, tab_kind_icon, tab_label, tab_prefix};

use crate::{Board, EntryPoint};

pub const EDIT_SCHEMA: Board = Board {
    id: "edit-schema",
    phase: "35",
    title: "Editing a table's schema on a page of its own",
    note: "The first state can be used: click a cell twice or type to edit, types and targets are chosen from a list, Tab and Enter move on, a click on Not null turns it, the button at a line's end takes a change back, and New column adds one. The SQL follows. Everything else is a picture; nothing is ever sent.",
    entry_points: &[
        EntryPoint { place: "a table's right-click menu in the Database panel: \"Edit schema\", under \"Open schema\"", opens: "the table's Edit schema tab, the open one if there is one", new: true },
        EntryPoint { place: "a schema's right-click menu in the Database panel: \"New table…\"", opens: "the same page, empty, its name to be typed", new: true },
        EntryPoint { place: "the schema tab's path row (map and list): \"Edit schema\"", opens: "the table's Edit schema tab", new: true },
        EntryPoint { place: "a table tab's right-click menu, beside \"Show schema\"", opens: "the same", new: true },
        EntryPoint { place: "Table details: \"Edit schema\" in its header; a double click on one of its columns", opens: "the same; from a column, with that column selected", new: true },
        EntryPoint { place: "palette: \"Edit schema of orders\", \"New table in public\", and on a table's own row", opens: "the same, or the empty page", new: true },
        EntryPoint { place: "the page's path row: \"Show schema\" and \"Show rows\"", opens: "the table's schema tab or table tab; the draft stays", new: true },
        EntryPoint { place: "\"Show those rows\" at a refused statement or a warning", opens: "the table tab, filtered to the rows in the way", new: true },
        EntryPoint { place: "↵, F2 or a character on a cell; Tab, ↵, Esc while typing; ⌘⌫; ⌘Z", opens: "as in the grid; ↵ on the last column adds the next, ⌘⌫ drops a column or key, ⌘Z takes the last change back", new: false },
        EntryPoint { place: "⌘↵ (Ctrl+Enter off macOS)", opens: "Apply, with its question where there is one; elsewhere it runs a statement", new: false },
        EntryPoint { place: "⌥↓ and ⌥↑; ⌘F", opens: "the next and previous change; find a column", new: false },
    ],
    size: (1150., 5300.),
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
    ("placed_at", "timestamptz", true, "now()", "", ""),
    ("shipped_at", "timestamptz", false, "", "", ""),
    ("courier_id", "bigint", false, "", "", ""),
    ("note", "text", false, "", "", ""),
    ("legacy_ref", "text", false, "", "", "From the old shop"),
    ("updated_at", "timestamptz", true, "now()", "", ""),
];

/// Said in place of an identity column's default.
const IDENTITY: &str = "identity";

/// The cells of a column, in the order of [`column_headings`].
const TYPE: usize = 2;
const TARGET: usize = 5;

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

fn key_headings() -> Vec<(&'static str, DraftWidth)> {
    vec![
        ("Key or index", DraftWidth::Word),
        ("Columns", DraftWidth::Phrase),
        ("Points to", DraftWidth::Word),
        ("On delete", DraftWidth::Word),
        ("Name", DraftWidth::Rest),
    ]
}

fn key_cells(kind: &'static str, over: &'static str, target: &'static str, on_delete: &'static str, name: &'static str) -> Vec<DraftCell> {
    let over = if kind == "Check" { DraftCell::code(over) } else { DraftCell::text(over) };
    vec![DraftCell::text(kind), over, DraftCell::target(target), DraftCell::text(on_delete), DraftCell::text(name)]
}

fn keys() -> Vec<DraftRow> {
    [
        ("Primary key", "id", "", "", "orders_pkey"),
        ("Foreign key", "customer_id", "customers.id", "refuse", "orders_customer_id_fkey"),
        ("Index", "placed_at", "", "", "orders_placed_at_idx"),
        ("Check", "total >= 0", "", "", "orders_total_check"),
    ]
    .into_iter()
    .map(|(kind, over, target, on_delete, name)| DraftRow::new(key_cells(kind, over, target, on_delete, name)))
    .collect()
}

// ---------------------------------------------------------------------------
// The page
// ---------------------------------------------------------------------------

fn part(id: &str, part: &str) -> SharedString {
    format!("{id}-{part}").into()
}

fn table_sheet(id: &str, name: DraftCell, comment: &'static str) -> DraftSheet {
    let headings = vec![("Table", DraftWidth::Phrase), ("Comment", DraftWidth::Rest)];
    DraftSheet::new(part(id, "table"), headings, vec![DraftRow::new(vec![name, DraftCell::text(comment)])])
}

fn column_sheet(id: &str, rows: Vec<DraftRow>) -> DraftSheet {
    DraftSheet::new(part(id, "columns"), column_headings(), rows).numbered().add("New column").on_undo(|_, _, _| {})
}

fn key_sheet(id: &str, rows: Vec<DraftRow>) -> DraftSheet {
    DraftSheet::new(part(id, "keys"), key_headings(), rows).add("Foreign key").add("Index").add("Unique").add("Check").on_undo(|_, _, _| {})
}

/// What stands on the left of a page.
struct Sheets {
    table: DraftSheet,
    columns: DraftSheet,
    keys: DraftSheet,
    count: SharedString,
    hint: SharedString,
}

/// What stands on its right: how many statements, the bar and the plan.
struct Runs {
    count: SharedString,
    bar: ApplyBar,
    plan: ChangePlan,
}

/// "shop / public / orders", with the ways to the other tabs of the table.
fn path(id: &str, table: &'static str, production: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    h_flex()
        .flex_none()
        .w_full()
        .h(jnana_ui::BAR_HEIGHT)
        .px_3()
        .gap_1()
        .items_center()
        .border_b_1()
        .border_color(theme.border)
        .text_xs()
        .child(Label::new("shop / public /").id(part(id, "path")).text_color(theme.muted_foreground))
        .child(Label::new(table).id(part(id, "path-table")))
        .children(production.then(|| Tag::new("Production").tone(Tone::Danger)))
        .child(div().flex_1())
        .child(IconButton::in_bar(part(id, "find"), AppIcon::Search, "Find a column"))
        .child(IconButton::in_bar(part(id, "schema"), AppIcon::SchemaMap, "Show schema"))
        .child(IconButton::in_bar(part(id, "rows"), AppIcon::Table, "Show rows"))
        .into_any_element()
}

fn left(id: &str, sheets: Sheets) -> AnyElement {
    v_flex()
        .id(part(id, "left"))
        .flex_1()
        .min_w_0()
        .h_full()
        .child(
            v_flex()
                .flex_1()
                .min_h_0()
                .gap_3()
                .child(div().flex_none().w_full().child(sheets.table))
                .child(sheets.columns)
                .child(div().flex_none().w_full().child(sheets.keys)),
        )
        .child(BottomLine::new().count(Some(sheets.count)).hint(Some(sheets.hint)))
        .into_any_element()
}

fn right(id: &str, runs: Runs, cx: &App) -> AnyElement {
    v_flex()
        .flex_none()
        .w(rems(26.))
        .h_full()
        .border_l_1()
        .border_color(cx.theme().border)
        .child(SectionHeader::new(part(id, "runs"), "What runs").meta(runs.count))
        .child(runs.bar)
        .child(div().flex_1().min_h_0().child(runs.plan))
        .into_any_element()
}

/// A page, as tall as said: its path row, the table and what runs.
fn page(id: &'static str, head: AnyElement, tall: f32, sheets: Sheets, runs: Runs, cx: &App) -> AnyElement {
    v_flex()
        .id(id)
        .w_full()
        .h(rems(tall))
        .overflow_hidden()
        .border_1()
        .border_color(cx.theme().border)
        .child(head)
        .child(div().flex().flex_1().min_h_0().w_full().child(left(id, sheets)).child(right(id, runs, cx)))
        .into_any_element()
}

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

const TOUCHED: &str = "Click a change to go to it";
const REST: &str = "↵ edit · type to replace · ⌘⌫ drop · ⌘Z undo";
const TYPING: &str = "Tab right · ↵ below · Esc undo";

const ALL_OR_NOTHING: &str = "All or nothing: it runs in one transaction. If a statement fails, the table stays as it was.";
const BEGIN: &str = "BEGIN;\nSET LOCAL lock_timeout = '10s';";
const COMMIT: &str = "COMMIT;";

fn nothing(id: &str) -> Runs {
    let plan = ChangePlan::new(part(id, "plan"), Vec::new()).nothing("Nothing to run", "Change a cell, and the SQL that does it is written here. It runs only when you apply it.");
    Runs { count: "no changes".into(), bar: ApplyBar::new(part(id, "bar"), "Apply").nothing_yet(), plan }
}

// ---------------------------------------------------------------------------
// The states
// ---------------------------------------------------------------------------

/// The table with four changes: one added, changed, renamed and dropped.
fn edited() -> Vec<DraftRow> {
    let mut rows: Vec<DraftRow> = Vec::new();
    for column in ORDERS {
        let mut cells = cells(column);
        rows.push(match column.0 {
            "total" => {
                cells[TYPE] = DraftCell::text("numeric(12,2)").was("numeric(10,2)");
                DraftRow::new(cells).changed()
            }
            "note" => {
                cells[1] = DraftCell::text("customer_note").was("note");
                DraftRow::new(cells).changed()
            }
            "legacy_ref" => DraftRow::new(cells).dropped(),
            _ => DraftRow::new(cells),
        });
    }
    rows.push(DraftRow::new(cells(("gift_wrap", "boolean", true, "false", "", ""))).added());
    rows
}

fn edited_plan(id: &str) -> ChangePlan {
    let steps = vec![
        PlanStep::new("ALTER TABLE public.orders\n  RENAME COLUMN note TO customer_note;").does(DiffKind::Edit, "Rename note to customer_note"),
        PlanStep::new("ALTER TABLE public.orders\n  ALTER COLUMN total TYPE numeric(12,2),\n  ADD COLUMN gift_wrap boolean NOT NULL DEFAULT false;")
            .does(DiffKind::Edit, "Change total from numeric(10,2) to numeric(12,2)")
            .does(DiffKind::Insert, "Add gift_wrap"),
        PlanStep::new("ALTER TABLE public.orders\n  DROP COLUMN legacy_ref;")
            .does(DiffKind::Delete, "Drop legacy_ref")
            .warns(Tone::Danger, "Deletes its values in about 48,200 rows. After COMMIT they can't be brought back."),
    ];
    ChangePlan::new(part(id, "plan"), steps).within(BEGIN, COMMIT).on_go(|_, _, _, _| {})
}

fn edited_sheets(id: &'static str, hint: &'static str) -> Sheets {
    Sheets {
        table: table_sheet(id, DraftCell::text("orders"), "One line per checkout"),
        columns: column_sheet(id, edited()).selected(3, TYPE),
        keys: key_sheet(id, keys()),
        count: "12 columns, 4 changes".into(),
        hint: hint.into(),
    }
}

fn mid_edit(cx: &App) -> AnyElement {
    let id = "es-edit";
    let runs = Runs {
        count: "3 statements".into(),
        bar: ApplyBar::new(part(id, "bar"), "Apply 4 changes").loses_data().says(Tone::Muted, ALL_OR_NOTHING),
        plan: edited_plan(id),
    };
    page(id, path(id, "orders", false, cx), 45.0,edited_sheets(id, "was numeric(10,2) · ↵ edit · ⌘Z undo"), runs, cx)
}

fn pointing(cx: &App) -> AnyElement {
    let id = "es-point";
    let columns = column_sheet(id, plain(&ORDERS)).selected(7, TARGET).open(7, TARGET, |_, cx| typed("es-point-open", "cour", cx)).beneath(|_, _| {
        PickList::new("es-point-list")
            .heading("bigint, like courier_id")
            .item("couriers.id", "primary key")
            .item("courier_contracts.id", "primary key")
            .heading("Another type")
            .item("courier_zones.code", "text, unique")
            .note("Only columns a key can point to are listed.")
            .into_any_element()
    });
    let sheets = Sheets {
        table: table_sheet(id, DraftCell::text("orders"), "One line per checkout"),
        columns,
        keys: key_sheet(id, keys()),
        count: "11 columns".into(),
        hint: TYPING.into(),
    };
    page(id, path(id, "orders", false, cx), 45.0,sheets, nothing(id), cx)
}

/// The columns alone, for what is offered while a type is typed.
fn typing_a_type(cx: &App) -> AnyElement {
    let mut rows = plain(&ORDERS[..4]);
    rows.push(DraftRow::new(cells(("weight", "", false, "", "", ""))).added());
    let sheet = column_sheet("es-type", rows).selected(4, TYPE).open(4, TYPE, |_, cx| typed("es-type-open", "num", cx)).beneath(|_, _| {
        PickList::new("es-type-list")
            .heading("In this table")
            .item("numeric(10,2)", "total")
            .heading("Types")
            .item("numeric", "exact, any size")
            .item("numeric(digits, decimals)", "exact, rounded to fit")
            .item("numrange", "a range of numbers")
            .note("Any type of this server can be typed, its own ones too.")
            .into_any_element()
    });
    v_flex().w_full().h(rems(23.)).border_1().border_color(cx.theme().border).child(sheet).into_any_element()
}

fn before_applying(cx: &App) -> AnyElement {
    let id = "es-ask";
    let guard = CommitGuard {
        question: "Drop legacy_ref and make 3 other changes to public.orders?".into(),
        strong: Some("On shop, which is Production.".into()),
        also: Some("The values in legacy_ref are deleted in about 48,200 rows.".into()),
        open: true,
    };
    let runs = Runs {
        count: "3 statements".into(),
        bar: ApplyBar::new(part(id, "bar"), "Apply 4 changes").loses_data().says(Tone::Muted, ALL_OR_NOTHING).guard(guard),
        plan: edited_plan(id),
    };
    page(id, path(id, "orders", true, cx), 45.0,edited_sheets(id, TOUCHED), runs, cx)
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
    customer[TARGET] = DraftCell::target("customers.id").was("").refused();
    rows[1] = DraftRow::new(customer).changed().refused();
    rows[8] = DraftRow::new(cells(columns[8])).dropped();
    let key_rows = vec![
        DraftRow::new(key_cells("Primary key", "id", "", "", "PRIMARY")),
        DraftRow::new(key_cells("Foreign key", "customer_id", "customers.id", "refuse", "orders_customer_id_fk")).added().refused(),
        DraftRow::new(key_cells("Index", "placed_at", "", "", "orders_placed_at_idx")),
    ];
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
        bar: ApplyBar::new(part(id, "bar"), "Apply the 2 left")
            .loses_data()
            .says(Tone::Warning, "Stopped at the second. MySQL can't undo the first: it is done and stays. The other two are still in your draft."),
        plan: ChangePlan::new(part(id, "plan"), steps).on_go(|_, _, _, _| {}),
    };
    let sheets = Sheets {
        table: table_sheet(id, DraftCell::text("orders"), "One line per checkout"),
        columns: column_sheet(id, rows).selected(1, TARGET),
        keys: key_sheet(id, key_rows),
        count: "9 columns, 2 changes".into(),
        hint: TOUCHED.into(),
    };
    page(id, path(id, "orders", false, cx), 38., sheets, runs, cx)
}

fn new_table(cx: &App) -> AnyElement {
    let id = "es-new";
    let sheets = Sheets {
        table: table_sheet(id, DraftCell::empty(), "").selected(0, 0).open(0, 0, |_, cx| typed("es-new-open", "", cx)),
        columns: column_sheet(id, plain(&ORDERS[..1])),
        keys: key_sheet(id, vec![DraftRow::new(key_cells("Primary key", "id", "", "", ""))]),
        count: "1 column".into(),
        hint: "Name the table · Tab to its columns".into(),
    };
    let runs = Runs {
        count: "nothing yet".into(),
        bar: ApplyBar::new(part(id, "bar"), "Create table").nothing_yet().says(Tone::Muted, "Name the table to create it."),
        plan: ChangePlan::new(part(id, "plan"), Vec::new()).nothing("Nothing to run", "The CREATE TABLE is written here as soon as the table has a name."),
    };
    page(id, path(id, "New table", false, cx), 24., sheets, runs, cx)
}

/// No room for both: the table or what runs, and the bar over either.
fn narrow(cx: &App) -> AnyElement {
    let id = "es-narrow";
    let views = SegmentedChoice::new(part(id, "views"), 0, |_, _, _| {}).option("Table").option("What runs (3)");
    v_flex()
        .id(id)
        .w(rems(44.))
        .h(rems(52.))
        .overflow_hidden()
        .border_1()
        .border_color(cx.theme().border)
        .child(path(id, "orders", false, cx))
        .child(h_flex().flex_none().w_full().px_3().pt_2().child(views))
        .child(ApplyBar::new(part(id, "bar"), "Apply 4 changes").loses_data().says(Tone::Danger, "Dropping legacy_ref deletes its values in about 48,200 rows."))
        .child(div().flex().flex_1().min_h_0().w_full().child(left(id, edited_sheets(id, "was numeric(10,2) · ↵ edit · ⌘Z undo"))))
        .into_any_element()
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

/// The three tabs of one table, this one in front.
fn tabs(cx: &App) -> AnyElement {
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
        .into_any_element()
}

/// The page that can be used, alone.
fn live_page(window: &mut Window, cx: &mut App) -> AnyElement {
    window.use_keyed_state("es-live", cx, |_, cx| live::Live::new(cx)).into_any_element()
}

fn render(window: &mut Window, cx: &mut App) -> AnyElement {
    let live = live_page(window, cx);
    let first = v_flex().w_full().child(tabs(cx)).child(live).into_any_element();
    v_flex()
        .id(EDIT_SCHEMA.root)
        .test_support()
        .w_full()
        .px_2()
        .pb_3()
        .gap_4()
        .child(section("es-s1", "Untouched, in its tab", "can be used", first))
        .child(section("es-s2", "Four changes, none sent", "PostgreSQL", mid_edit(cx)))
        .child(section("es-s3", "Choosing what courier_id points to", "", pointing(cx)))
        .child(section("es-s4", "Choosing a type", "", typing_a_type(cx)))
        .child(section("es-s5", "Before it runs: a column goes, on Production", "PostgreSQL", before_applying(cx)))
        .child(section("es-s6", "The second of three refused", "MySQL", failed(cx)))
        .child(section("es-s7", "A new table", "", new_table(cx)))
        .child(section("es-s8", "A narrow window", "", narrow(cx)))
        .into_any_element()
}
