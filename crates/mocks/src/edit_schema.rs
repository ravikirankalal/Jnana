//! Board `edit-schema`: a table's definition edited on a page of its own
//! (docs/PHASE35.md), third design (27 Dec 2026). The user on the second:
//! "Deleting a column is not very easy", "the whole table is way too crammed
//! for no reason", "the columns in the column table are not looking like
//! columns". The first state can be used: columns, foreign keys, indexes,
//! unique rules and checks are added, changed and dropped, the SQL is reviewed
//! in the panel at the right and applied there.
//!
//! What was wrong with the second, so that this one doesn't repeat it: it had
//! the density of a grid of data, where one skims thousands of rows, for a
//! dozen lines one works on; the names were as strong as everything beside
//! them; the theme's rows have no line between them, so nothing said "table";
//! and what can be done showed only once the pointer was there, with a minus
//! for a bin.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour, four meanings, each with a glyph or a word: amber, red and green
//!   for a change, a loss, an addition, as everywhere; olive and apricot for
//!   the two keys, as on the schema map; what a type holds in four hues more
//!   (text is plain ink, unknown is muted); all else is neutral.
//! - Type: the table's name is the biggest thing on the page, a column's name
//!   the strongest in its line, its type in the code face, the rest plain.
//! - Layout: three quarters are the columns, always in view, in a framed table
//!   with a real head, lines between its columns and 32 px lines. The quarter
//!   below stays at the foot: tabs for foreign keys, indexes, unique rules and
//!   checks, each a table of the same make.
//! - Principle: everything that can be said about the table is a cell, edited
//!   with the keys of the grid; what can be done with a line stands at its end.
//! - One idea: nothing stands beside the table until it is asked for. Review
//!   SQL opens the statements where Table details stands in a table tab, and
//!   only there is the button that sends them.
//!
//! Reviewed against the defaults it could fall into: a form for each kind of
//! key hides what belongs together; the lower part coming up under a short
//! table would move with every column added, so it keeps its place; coloured
//! chips on every type would be louder than the changes.
//!
//! Not here: the parts (`jnana_ui::system`), the state that can be used
//! (`live`), the table and SQL behind it (`draft`) and which types fit
//! (`fits`); the tab bar and the panel's place are the app's, drawn here.

mod draft;
mod fits;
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
    ApplyBar, Band, BottomLine, ChangePlan, CommitGuard, DiffKind, DraftCell, DraftRow, DraftShare, DraftSheet, DraftSplit, DraftStatus, DraftTitle, DraftWidth,
    IconButton, MarkKind, OpenCell, PickList, PlanStep, SectionHeader, SheetTab, SheetTabs, Tag, Tone, TypeFamily,
};
use jnana_ui::{ACTIVE_TAB_LINE, Accent, AppIcon, TAB_HEIGHT, TabKind, tab_close_button, tab_kind_icon, tab_label, tab_prefix};

use crate::{Board, EntryPoint};
use draft::Kind;

pub const EDIT_SCHEMA: Board = Board {
    id: "edit-schema",
    phase: "35",
    title: "Editing a table's schema on a page of its own",
    note: "The first state can be used: double-click a cell or type to edit it; the bin at a line's end drops it, and brings it back from the same place; New column and the button beside the tabs add; the tabs hold foreign keys, indexes, unique rules and checks; the edge between the two parts can be dragged. Double-click a type to see which types fit the values. In Type, \"numeric(10,2) not null default 0\" fills the line; in an index a comma takes the next column. Review SQL (or the secondary key with Enter, or with I) opens what runs; Apply is there. Everything else is a picture; nothing is ever sent.",
    entry_points: &[
        EntryPoint { place: "a table's right-click menu in the Database panel: \"Edit schema\", under \"Open schema\"", opens: "the table's Edit schema tab, the open one if there is one", new: false },
        EntryPoint { place: "a schema's right-click menu in the Database panel: \"New table…\"", opens: "the same page, empty, its name to be typed", new: false },
        EntryPoint { place: "the schema tab's path row; a table tab's right-click menu; Table details' header and a double click on one of its columns; the palette", opens: "the table's Edit schema tab", new: false },
        EntryPoint { place: "\"Review SQL\" in the page's path row, from the first change; ⌘↵ (Ctrl+Enter off macOS) while the panel is closed", opens: "What runs, in the place of Table details at the right", new: true },
        EntryPoint { place: "⌘I, the panel button at the end of the tab bar, View menu and palette (\"What runs\" in this tab, \"Table details\" in the others)", opens: "the same panel, or closes it; remembered apart from Table details", new: true },
        EntryPoint { place: "\"1 will be refused\" in the path row; a change in What runs", opens: "the cell it is about, its tab brought forward", new: true },
        EntryPoint { place: "⌘↵ while What runs is open; the button at its foot", opens: "Apply, with its question where there is one", new: true },
        EntryPoint { place: "the bin at the end of every line; its right-click menu; ⌘⌫", opens: "Drop; a dropped line has the way back in the same place. The menu also has Undo changes, Index on this column, Copy name", new: true },
        EntryPoint { place: "the tabs under the columns; the button at their end", opens: "foreign keys, indexes, unique rules or checks; a new one of the kind in front", new: true },
        EntryPoint { place: "\"Show those rows\" at a warning or a refused statement", opens: "the table tab, filtered to the rows in the way", new: false },
        EntryPoint { place: "↵, F2 or a character on a cell; Tab, ↵, Esc while typing; ⌘Z; ⌥↑ ⌥↓; ⌘F", opens: "as in the grid; ↵ on the last column adds the next", new: false },
    ],
    size: (1400., 7420.),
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
        ("Name", DraftWidth::Word),
        ("Type", DraftWidth::Word),
        ("Not null", DraftWidth::Short),
        ("Default", DraftWidth::Word),
        ("Points to", DraftWidth::Word),
        ("Comment", DraftWidth::Rest),
    ]
}

fn default_cell(value: &str) -> DraftCell {
    let cell = if value == IDENTITY || value == "auto_increment" { DraftCell::quiet(value.to_string()) } else { DraftCell::code(value.to_string()) };
    cell.if_empty("No default")
}

fn target_cell(target: impl Into<SharedString>) -> DraftCell {
    DraftCell::target(target).if_empty("Points to no table")
}

fn comment_cell(comment: impl Into<SharedString>) -> DraftCell {
    DraftCell::text(comment).if_empty("No comment")
}

fn cells((name, kind, not_null, default, target, comment): Col) -> Vec<DraftCell> {
    vec![
        DraftCell::keys(name == "id", target),
        DraftCell::name(name),
        DraftCell::data_type(kind),
        DraftCell::tick(not_null),
        default_cell(default),
        target_cell(target),
        comment_cell(comment),
    ]
}

fn plain(columns: &[Col]) -> Vec<DraftRow> {
    columns.iter().map(|column| DraftRow::new(cells(*column))).collect()
}

/// What each kind of key needs said, what makes it one first.
fn key_headings(kind: Kind) -> Vec<(&'static str, DraftWidth)> {
    match kind {
        Kind::Foreign => vec![("Columns", DraftWidth::Phrase), ("Points to", DraftWidth::Phrase), ("On delete", DraftWidth::Word), ("Name", DraftWidth::Rest)],
        Kind::Index => vec![("Columns", DraftWidth::Phrase), ("Method", DraftWidth::Word), ("Name", DraftWidth::Rest)],
        Kind::Check => vec![("Condition", DraftWidth::Phrase), ("Name", DraftWidth::Rest)],
        Kind::Primary | Kind::Unique => vec![("Columns", DraftWidth::Phrase), ("Name", DraftWidth::Rest)],
    }
}

/// A tab's words: its label, what its button adds, and what it says empty.
fn key_words(kind: Kind) -> (&'static str, &'static str, &'static str) {
    match kind {
        Kind::Foreign => ("Foreign keys", "New foreign key", "No foreign keys: no column has to match a row of another table."),
        Kind::Index => ("Indexes", "New index", "No indexes: one makes finding rows by its columns faster."),
        Kind::Unique | Kind::Primary => ("Unique", "New unique rule", "No unique rules: one refuses a second row with the same values."),
        Kind::Check => ("Checks", "New check", "No checks: one refuses rows its condition isn't true for."),
    }
}

/// The tabs under the columns, with how many lines each has and what waits in
/// it.
fn key_tabs(id: &str, front: Kind, tab: impl Fn(Kind) -> (usize, bool, bool), on_select: impl Fn(Kind, &mut Window, &mut App) + 'static) -> SheetTabs {
    let selected = draft::TABS.iter().position(|kind| *kind == front).unwrap_or_default();
    draft::TABS.iter().fold(SheetTabs::new(part(id, "kinds"), selected, move |n, window, cx| on_select(draft::TABS[n], window, cx)), |tabs, kind| {
        let icon = match kind {
            Kind::Foreign => AppIcon::ForeignKey,
            Kind::Index => AppIcon::Index,
            Kind::Unique | Kind::Primary => AppIcon::Unique,
            Kind::Check => AppIcon::Checks,
        };
        let (count, changed, refused) = tab(*kind);
        let tab = SheetTab::new(icon, key_words(*kind).0, count).changed(changed).refused(refused);
        tabs.tab(if *kind == Kind::Foreign { tab.hue(Accent::ForeignKey) } else { tab })
    })
}

// ---------------------------------------------------------------------------
// The page
// ---------------------------------------------------------------------------

fn part(id: &str, part: &str) -> SharedString {
    format!("{id}-{part}").into()
}

fn column_sheet(id: &str, rows: Vec<DraftRow>) -> DraftSheet {
    let sheet = DraftSheet::new(part(id, "columns"), column_headings(), rows).numbered().roomy();
    sheet.add("New column").on_undo(|_, _, _| {}).on_drop_line(|_, _, _| {})
}

fn key_sheet(id: &str, kind: Kind, rows: Vec<DraftRow>) -> DraftSheet {
    let sheet = DraftSheet::new(part(id, "keys"), key_headings(kind), rows).roomy().nothing(key_words(kind).2);
    sheet.on_undo(|_, _, _| {}).on_drop_line(|_, _, _| {})
}

/// What stands on the page itself.
struct Middle {
    title: DraftTitle,
    production: bool,
    status: Option<DraftStatus>,
    count: usize,
    columns: DraftSheet,
    tabs: SheetTabs,
    keys: DraftSheet,
    share: DraftShare,
    hint: SharedString,
}

fn title(id: &str, name: DraftCell) -> DraftTitle {
    DraftTitle::new(part(id, "title"), name, DraftCell::text(TABLE_COMMENT))
}

/// The page: where it is, what waits in the draft and the ways to the table's
/// other tabs; the table's name; its columns; at the foot its keys.
fn middle(id: &str, page: Middle, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let path = h_flex()
        .flex_none()
        .w_full()
        .h(jnana_ui::BAR_HEIGHT)
        .px_5()
        .gap_2()
        .items_center()
        .border_b_1()
        .border_color(theme.border)
        .text_xs()
        .child(div().flex_none().child(Label::new("shop / public").id(part(id, "path")).text_color(muted)))
        .children(page.production.then(|| Tag::new("Production").tone(Tone::Danger)))
        .child(div().flex_1())
        .children(page.status)
        .child(
            h_flex()
                .flex_none()
                .gap_1()
                .child(IconButton::in_bar(part(id, "find"), AppIcon::Search, "Find a column"))
                .child(IconButton::in_bar(part(id, "schema"), AppIcon::SchemaMap, "Show schema"))
                .child(IconButton::in_bar(part(id, "rows"), AppIcon::Table, "Show rows")),
        );
    let heading = h_flex()
        .flex_none()
        .h(rems(1.9))
        .gap_2()
        .items_center()
        .child(Label::new("Columns").id(part(id, "columns-title")).text_base().font_weight(FontWeight::SEMIBOLD))
        .child(Label::new(page.count.to_string()).id(part(id, "columns-count")).text_sm().text_color(muted));
    let upper = v_flex().size_full().min_h_0().gap_1p5().pb_1().child(heading).child(page.columns);
    let lower = v_flex().size_full().min_h_0().gap_1p5().child(page.tabs).child(page.keys);
    v_flex()
        .size_full()
        .min_w_0()
        .child(path)
        .child(
            v_flex()
                .flex_1()
                .min_h_0()
                .w_full()
                .px_5()
                .pt_3()
                .pb_3()
                .gap_2()
                // The name's own padding, so it starts where the table does.
                .child(div().flex_none().w_full().ml(rems(-0.5)).child(page.title))
                .child(div().flex_1().min_h_0().w_full().child(DraftSplit::new(part(id, "split"), upper, lower, &page.share))),
        )
        .child(BottomLine::new().hint(Some(page.hint)))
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

const REST: &str = "Double-click or ↵ to change any cell · the bin at a line's end drops it";
const TYPING: &str = "Tab right · ↵ below · Esc undo";
const CHOOSING: &str = "↑ ↓ choose · ↵ take it · Esc close the list";

const ALL_OR_NOTHING: &str = "All or nothing: if a statement fails, the table stays as it was.";
const BEGIN: &str = "BEGIN;\nSET LOCAL lock_timeout = '10s';";
const COMMIT: &str = "COMMIT;";
/// The two in one line.
const AROUND: &str = "BEGIN, 10 s lock limit, COMMIT";

const LOST: &str = "Deletes its values in about 48,200 rows. After COMMIT they can't be brought back.";
const NO_NOTE: &str = "212 rows have no note, so this will be refused.";

/// Over the types that every value of the column fits, those that depend on
/// the values, and those the server won't turn them into.
const FIT_WORDS: [&str; 3] = ["Every value fits", "Depends on the values", "Can't be converted as it is"];

fn waits(id: &str, says: &'static str) -> DraftStatus {
    DraftStatus::new(part(id, "draft"), says).on_discard(|_, _, _| {})
}

// ---------------------------------------------------------------------------
// The states
// ---------------------------------------------------------------------------

fn foreign_row(over: &'static str, target: &'static str, name: &'static str) -> DraftRow {
    DraftRow::new(vec![DraftCell::name(over), target_cell(target), DraftCell::text("refuse"), DraftCell::text(name)])
}

fn foreign_rows() -> Vec<DraftRow> {
    vec![foreign_row("customer_id", "customers.id", "orders_customer_id_fkey")]
}

fn index_row(over: &'static str, name: &'static str) -> DraftRow {
    DraftRow::new(vec![DraftCell::name(over), DraftCell::text("btree"), DraftCell::text(name)])
}

/// How many of each kind orders has.
fn counts(kind: Kind) -> usize {
    match kind {
        Kind::Unique | Kind::Primary => 0,
        _ => 1,
    }
}

/// `orders` as it is, on a page called `id`, to be changed for a state.
fn orders(id: &'static str) -> Middle {
    Middle {
        title: title(id, DraftCell::text("orders")),
        production: false,
        status: None,
        count: ORDERS.len(),
        columns: column_sheet(id, plain(&ORDERS)),
        tabs: key_tabs(id, Kind::Foreign, |kind| (counts(kind), false, false), |_, _, _| {}).add("New foreign key", |_, _, _| {}),
        keys: key_sheet(id, Kind::Foreign, foreign_rows()),
        share: DraftShare::default(),
        hint: REST.into(),
    }
}

/// `sql` with one change of it selected.
fn lit(step: PlanStep, change: usize, sql: &str, clause: &str) -> PlanStep {
    let from = sql.find(clause).unwrap_or_default();
    step.lit(change, from..from + clause.len())
}

fn total_changed() -> DraftRow {
    let mut total = cells(ORDERS[3]);
    total[draft::KIND] = DraftCell::data_type("numeric(12,2)").was("numeric(10,2)");
    DraftRow::new(total).changed()
}

/// Nothing but the word itself and three words in the bar above.
fn one_word(cx: &App) -> AnyElement {
    let id = "es-word";
    let mut rows = plain(&ORDERS);
    rows[3] = total_changed();
    let main = Middle {
        status: Some(waits(id, "1 change").review("Review SQL", |_, _, _| {})),
        columns: column_sheet(id, rows).selected(3, draft::KIND),
        hint: "was numeric(10,2) · ↵ edit".into(),
        ..orders(id)
    };
    page(id, 52., main, None, cx)
}

/// Five changes, one of which the server will refuse, one in a tab behind.
fn several_rows() -> Vec<DraftRow> {
    let mut rows = plain(&ORDERS);
    rows[3] = total_changed();
    let mut courier = cells(ORDERS[7]);
    courier[draft::KEY] = DraftCell::keys(false, "couriers.id");
    courier[draft::TARGET] = target_cell("couriers.id").was("");
    rows[7] = DraftRow::new(courier).changed();
    let mut note = cells(ORDERS[8]);
    note[draft::NOT_NULL] = DraftCell::tick(true).was("no").will_be_refused(NO_NOTE);
    rows[8] = DraftRow::new(note).changed();
    rows.push(DraftRow::new(cells(("gift_wrap", "boolean", true, "false", "", ""))).added());
    rows
}

fn several_main(id: &'static str) -> Middle {
    let mut keys = foreign_rows();
    keys.push(foreign_row("courier_id", "couriers.id", "orders_courier_id_fkey").added());
    let tab = |kind| match kind {
        Kind::Foreign => (2, true, false),
        Kind::Index => (2, true, false),
        kind => (counts(kind), false, false),
    };
    Middle {
        count: 12,
        columns: column_sheet(id, several_rows()).selected(8, draft::NOT_NULL),
        tabs: key_tabs(id, Kind::Foreign, tab, |_, _, _| {}).add("New foreign key", |_, _, _| {}),
        keys: key_sheet(id, Kind::Foreign, keys),
        ..orders(id)
    }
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
    let index = PlanStep::new("CREATE INDEX orders_status_idx\n  ON public.orders (status);").does(DiffKind::Insert, "Index status");
    let steps = vec![lit(all, 1, sql, "ALTER COLUMN note SET NOT NULL"), point, index];
    let runs = Runs {
        count: "3 statements".into(),
        plan: ChangePlan::new(part(id, "plan"), steps).within(BEGIN, COMMIT).folded(AROUND).on_go(|_, _, _, _| {}),
        foot: Some(ApplyBar::new(part(id, "bar"), "Apply 5 changes").foot().says(Tone::Muted, ALL_OR_NOTHING)),
    };
    let main = Middle {
        status: Some(waits(id, "5 changes").refusal("1 will be refused", |_, _, _| {})),
        hint: "was no · Space or a click turns it".into(),
        ..several_main(id)
    };
    page(id, 52., main, Some(runs), cx)
}

/// The types for a column that has values: what fits first, what won't do
/// last and with its reason.
fn choosing(cx: &App) -> AnyElement {
    let id = "es-type";
    let columns = column_sheet(id, plain(&ORDERS)).selected(7, draft::KIND).open(7, draft::KIND, |_, cx| typed("es-type-open", "bigint", cx)).beneath(|_, _| {
        let entries = [
            (0, "bigint", "now"),
            (0, "text", "any length"),
            (0, "numeric", "exact, any size"),
            (1, "numeric(10,2)", "too large is refused"),
            (1, "char(3)", "longer values are refused"),
            (1, "integer", "too large is refused"),
            (2, "timestamptz", "needs a USING"),
            (2, "boolean", "needs a USING"),
            (2, "uuid", "needs a USING"),
        ];
        let mut list = PickList::new("es-type-list").lit(None);
        let mut group = None;
        for (fit, kind, detail) in entries {
            if group != Some(fit) {
                group = Some(fit);
                list = list.heading(FIT_WORDS[fit]);
            }
            list = list.item(kind, detail).data_type(TypeFamily::of(kind));
            if fit == 2 {
                list = list.unfit();
            }
        }
        list.note("Any type can be typed.").into_any_element()
    });
    let main = Middle { columns, hint: CHOOSING.into(), ..orders(id) };
    page(id, 52., main, None, cx)
}

fn indexing(cx: &App) -> AnyElement {
    let id = "es-index";
    let new = DraftRow::new(vec![DraftCell::name(""), DraftCell::text("btree"), DraftCell::text("")]).added();
    let keys = key_sheet(id, Kind::Index, vec![index_row("placed_at", "orders_placed_at_idx"), new]);
    let keys = keys.selected(1, 0).open(1, 0, |_, cx| typed("es-index-open", "customer_id, pla", cx)).beneath(|_, _| {
        let list = PickList::new("es-index-list").heading("Columns").item("placed_at", "timestamp with time zone").data_type(TypeFamily::Time);
        list.note("A comma adds the next, ↵ is done. Order counts.").into_any_element()
    });
    let main = Middle {
        tabs: key_tabs(id, Kind::Index, |kind| (counts(kind) + usize::from(kind == Kind::Index), false, false), |_, _, _| {}).add("New index", |_, _, _| {}),
        keys,
        hint: CHOOSING.into(),
        ..orders(id)
    };
    page(id, 52., main, None, cx)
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
        production: true,
        status: Some(waits(id, "2 changes")),
        columns: column_sheet(id, rows).selected(9, draft::NAME),
        hint: "To be dropped · the button at its end keeps it".into(),
        ..orders(id)
    };
    page(id, 52., main, Some(runs), cx)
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
    customer[draft::KEY] = DraftCell::keys(false, "customers.id");
    customer[draft::TARGET] = target_cell("customers.id").was("").refused();
    rows[1] = DraftRow::new(customer).changed();
    rows[8] = DraftRow::new(cells(columns[8])).dropped();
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
    let tab = |kind| match kind {
        Kind::Foreign => (1, true, true),
        Kind::Index => (1, false, false),
        _ => (0, false, false),
    };
    let main = Middle {
        status: Some(waits(id, "2 changes left")),
        count: columns.len(),
        columns: column_sheet(id, rows).selected(1, draft::TARGET),
        tabs: key_tabs(id, Kind::Foreign, tab, |_, _, _| {}).add("New foreign key", |_, _, _| {}),
        keys: key_sheet(id, Kind::Foreign, vec![foreign_row("customer_id", "customers.id", "orders_customer_id_fk").added().refused()]),
        ..orders(id)
    };
    page(id, 52., main, Some(runs), cx)
}

/// One column, and the lower part where it always is.
fn new_table(cx: &App) -> AnyElement {
    let id = "es-new";
    let main = Middle {
        title: DraftTitle::new(part(id, "title"), DraftCell::quiet("Name the table"), DraftCell::quiet("Add a comment")).selected(0).open(0, typed("es-new-open", "", cx)),
        count: 1,
        columns: column_sheet(id, plain(&ORDERS[..1])),
        tabs: key_tabs(id, Kind::Foreign, |_| (0, false, false), |_, _, _| {}).add("New foreign key", |_, _, _| {}),
        keys: key_sheet(id, Kind::Foreign, Vec::new()),
        hint: "Name the table · ↵ to its first column".into(),
        ..orders(id)
    };
    page(id, 36., main, None, cx)
}

/// Less room both ways: the comment gives way, each table scrolls by itself
/// and what waits stays in sight.
fn narrow(cx: &App) -> AnyElement {
    let id = "es-narrow";
    let main = Middle {
        status: Some(waits(id, "5 changes").refusal("1 will be refused", |_, _, _| {}).review("Review SQL", |_, _, _| {})),
        hint: NO_NOTE.into(),
        ..several_main(id)
    };
    div().w(rems(46.)).child(page(id, 40., main, None, cx)).into_any_element()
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
        .child(section("es-s3", "Five changes, one will be refused", "PostgreSQL", several(cx)))
        .child(section("es-s4", "Another type for a column with values", "PostgreSQL", choosing(cx)))
        .child(section("es-s5", "An index over two columns", "", indexing(cx)))
        .child(section("es-s6", "A column goes, on Production", "PostgreSQL", before_applying(cx)))
        .child(section("es-s7", "The second of three refused", "MySQL", failed(cx)))
        .child(section("es-s8", "A new table", "", new_table(cx)))
        .child(section("es-s9", "A small window", "", narrow(cx)))
        .into_any_element()
}
