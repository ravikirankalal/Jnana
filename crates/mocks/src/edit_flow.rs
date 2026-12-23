//! Board `edit-flow`: editing a table tab's rows and committing them with no
//! dialog on the way: what waits is counted on the strip and seen in the grid,
//! in place; nothing is marked for deletion by ticking a box.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. A selection is the selection colour and nothing else;
//!   edit amber, insert green, delete red, on rows, counts and the diff table.
//! - Type: the grid's own; SQL in the code face.
//! - Layout: one place. The strip over the grid holds the counts, the three
//!   views (Table, Diff table, SQL) and Commit; what went wrong is a band
//!   under it.
//! - One idea: the grid's place shows the same changes three ways, so there is
//!   nothing left for a dialog to say. A guard (a popover at Commit) stands
//!   only where a slip costs most: a delete, or Production.
//!
//! Reviewed against the defaults it could fall into: a modal that repeats the
//! grid is read by nobody and clicked through; pinned rows leave the order the
//! user is editing in; a toast saying "committed" is gone while the rows still
//! need telling apart.
//!
//! Not here: the diff table, the counts, the popover and the marks
//! (`jnana_ui::system`); the grid and the strip are the query crate's, drawn
//! here.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div,
    prelude::FluentBuilder as _, px, rems,
};
use jnana_ui::system::{
    Band, ChangeCounts, ConfirmPopover, DiffCell, DiffKind, DiffRow, DiffTable, EdgeJumps, IconButton, SavedMark, SectionHeader, SegmentedChoice,
};
use jnana_ui::{AppIcon, Tone};

use crate::{Board, EntryPoint};

pub const EDIT_FLOW: Board = Board {
    id: "edit-flow",
    phase: "31",
    title: "Edit, delete and commit in place",
    note: "No dialog: the strip counts what waits and Commit commits. Past each edge of the grid, a button says what waits there and goes to it, and ticks beside the scrollbar show where. Table, Diff table and SQL are three looks at the same changes. A delete, or Production, asks once at the button.",
    entry_points: &[
        EntryPoint { place: "a row's checkbox; the header checkbox (rows shown); Shift+click, ⌘+click (Ctrl off macOS)", opens: "selects rows, one selection for all of them; nothing is marked", new: false },
        EntryPoint { place: "the strip's \"Delete 3 rows\" (its tooltip shows ⌘⌫)", opens: "marks the selected rows for deletion", new: true },
        EntryPoint { place: "⌘⌫ or ⌘Delete (Ctrl off macOS) in edit mode, no cell being typed into; unbound in Jnana today", opens: "marks the ticked rows, else the selected cell's row; again on a marked row does nothing. Plain Delete and Backspace do nothing", new: true },
        EntryPoint { place: "a row's right-click \"Delete row\" (\"Delete 3 rows\" on a selected row), with ⌘⌫ beside it", opens: "the same", new: true },
        EntryPoint { place: "the strip's \"Clear selection\"; Undo on a marked row (grid or diff table); right-click \"Undo delete\"", opens: "unticks, or the row as before; a new uncommitted row just goes", new: true },
        EntryPoint { place: "the strip's \"Table | Diff table | SQL\"", opens: "the grid, only what changes, or the statements (values or literal) in the grid's place", new: true },
        EntryPoint { place: "a cell in the diff table", opens: "the grid, that cell selected and scrolled into view", new: true },
        EntryPoint { place: "a button on the grid's top or bottom edge (\"2 edits · 1 delete\")", opens: "the nearest changed row that way, its cell selected and scrolled into view; again, the next", new: true },
        EntryPoint { place: "a button on the grid's left or right edge (\"1\")", opens: "the nearest changed column that way, among the rows in view", new: true },
        EntryPoint { place: "⌥↓ and ⌥↑ (Alt off macOS) in edit mode, no cell being typed into; unbound in Jnana today", opens: "the next and previous change in the grid, row by row, then column by column; it wraps at the ends", new: true },
        EntryPoint { place: "the strip's \"1 in a hidden column\" (only then)", opens: "shows the column and goes to the change", new: true },
        EntryPoint { place: "the strip's \"Commit\"", opens: "commits at once; with a delete or on Production, a popover at the button first", new: false },
        EntryPoint { place: "an agent's table_review", opens: "brings the tab forward on the diff table, the strip saying who asks and why", new: false },
        EntryPoint { place: "Done or the Edit toggle off, with changes waiting", opens: "\"Commit 6 changes before leaving edit mode?\"; Commit commits, then leaves", new: false },
        EntryPoint { place: "Run, a filter or a sort with changes waiting", opens: "the question: Commit (then runs), Discard, Keep editing", new: false },
        EntryPoint { place: "closing the tab, the window or Quit with changes waiting", opens: "the app's own question, with Commit in place of Review; a failed commit keeps the tab", new: false },
    ],
    size: (940., 6400.),
    root: "edit-flow",
    render,
};

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Row {
    Plain,
    Selected,
    /// Its status and total are waiting edits.
    Edited,
    /// Marked for deletion.
    Deleted,
    /// A new row, not committed.
    New,
    /// Committed: status and total were edited.
    Ticked,
    /// Committed: added.
    Added,
    /// Committed: deleted.
    Gone,
}

pub(crate) type Line = (Row, [&'static str; 4]);

const SELECTING: &[Line] = &[
    (Row::Plain, ["5001", "Asha Rao", "paid", "58.20"]),
    (Row::Selected, ["5002", "Ben Ito", "paid", "91.00"]),
    (Row::Selected, ["5003", "Chen Wei", "held", "313.60"]),
    (Row::Selected, ["5005", "Eli Noor", "refunded", "18.90"]),
];

pub(crate) const WAITING: &[Line] = &[
    (Row::Edited, ["5001", "Asha Rao", "shipped", "60.00"]),
    (Row::Deleted, ["5002", "Ben Ito", "paid", "91.00"]),
    (Row::Edited, ["5003", "Chen Wei", "packed", "320.00"]),
    (Row::Plain, ["5004", "Dana Cruz", "paid", "12.40"]),
    (Row::Deleted, ["5005", "Eli Noor", "refunded", "18.90"]),
    (Row::Edited, ["5006", "Gita Sen", "shipped", "150.00"]),
    (Row::New, ["5007", "Lia Moss", "new", "22.00"]),
];

const COMMITTED: &[Line] = &[
    (Row::Ticked, ["5001", "Asha Rao", "shipped", "60.00"]),
    (Row::Gone, ["5002", "Ben Ito", "paid", "91.00"]),
    (Row::Ticked, ["5003", "Chen Wei", "packed", "320.00"]),
    (Row::Added, ["5007", "Lia Moss", "new", "22.00"]),
];

const QUIET: &[Line] = &[(Row::Plain, ["5001", "Asha Rao", "paid", "58.20"]), (Row::Plain, ["5002", "Ben Ito", "paid", "91.00"])];

/// Number, checkbox, id, customer, status, total (rem).
const WIDTHS: [f32; 6] = [3.2, 2.4, 5., 10., 8., 7.];

fn part(id: &str, what: &str, n: usize) -> SharedString {
    SharedString::from(format!("{id}-{what}-{n}"))
}

/// Which of the three the grid's place shows.
pub(crate) const TABLE: usize = 0;
pub(crate) const DIFF: usize = 1;
const SQL: usize = 2;

/// What the strip is about.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum State {
    Selecting,
    Waiting,
    Committing,
    /// A transaction is open on the tab's connection.
    Blocked,
    /// An agent asked for the commit.
    Asked,
    /// Forty changes in a long table.
    Big,
    /// A change is in a column the user hid.
    Hidden,
    Quiet,
}

/// The strip's one line: what is edited, the three views, the counts, then
/// what can be done. Narrow, the words go first and the counts become a total.
pub(crate) fn strip(id: &'static str, state: State, view: usize, narrow: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let hairline = || div().mx_1().w(px(1.)).h(rems(1.0667)).bg(theme.border);
    let changing = !matches!(state, State::Selecting | State::Quiet);
    let mut end = h_flex().flex_none().gap_1p5().items_center();
    if state == State::Selecting {
        end = end
            .child(Button::new(part(id, "delete", 0)).danger().xsmall().label("Delete 3 rows"))
            .child(Button::new(part(id, "clear", 0)).ghost().xsmall().label("Clear selection"))
            .child(hairline());
    }
    if changing {
        let (edits, inserts, deletes) = if state == State::Big { (31, 4, 5) } else { (3, 1, 2) };
        let counts = ChangeCounts::new(part(id, "counts", 0), edits, inserts, deletes);
        end = end.child(div().font_weight(FontWeight::MEDIUM).child(if narrow { counts.brief() } else { counts }));
        // Scrolling can't reach a hidden column, so the strip tells it.
        if state == State::Hidden {
            end = end.child(Button::new(part(id, "hidden", 0)).ghost().compact().xsmall().text_color(theme.warning).label("1 in a hidden column"));
        }
        let commit = Button::new(part(id, "commit", 0))
            .xsmall()
            .label(if state == State::Committing { "Committing…" } else { "Commit" })
            .accessibility_label(ChangeCounts::action(edits, inserts, deletes))
            .loading(state == State::Committing)
            .disabled(matches!(state, State::Committing | State::Blocked))
            // Danger while a delete is among them.
            .danger();
        end = end.child(Button::new(part(id, "discard", 0)).ghost().xsmall().label("Discard").disabled(state == State::Committing));
        if state == State::Asked {
            end = end.child(Button::new(part(id, "later", 0)).ghost().xsmall().label("Not now"));
        }
        end = end.child(commit).child(hairline());
    }
    let done = Button::new(part(id, "done", 0)).outline().xsmall().label("Done").disabled(state == State::Committing);
    let views = changing.then(|| {
        SegmentedChoice::new(part(id, "views", 0), view, |_, _, _| {}).option("Table").option("Diff table").option("SQL")
    });
    h_flex()
        .w_full()
        .h(rems(2.2667))
        .gap_2()
        .pl_3()
        .pr(rems(0.4))
        .text_xs()
        .items_center()
        .bg(theme.primary.opacity(0.16))
        .border_b_1()
        .border_color(theme.border)
        // The words give way first.
        .child(div().flex_1().min_w_0().truncate().child(if narrow { "Editing" } else { "Editing public.orders" }))
        .children(views)
        .child(end.child(done))
        .into_any_element()
}

/// A band under the strip: what happened, or why something can't be done.
fn band(id: &'static str, tone: Tone, words: &'static str, detail: Option<&'static str>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let detail = detail.map(|detail| div().font_family(theme.mono_font_family.clone()).child(detail));
    Band::sub_header(id)
        .tone(tone)
        .child(v_flex().w_full().px_1().py_1().text_xs().child(div().font_weight(FontWeight::MEDIUM).child(words)).children(detail))
        .into_any_element()
}

fn cell_box(column: usize) -> gpui_kit::Div {
    let text = matches!(column, 3 | 4);
    h_flex().relative().flex_none().h_full().w(rems(WIDTHS[column])).px_2().items_center().when(!text, |c| c.justify_end())
}

fn header(id: &'static str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let mut row = h_flex().w_full().h(px(28.)).bg(theme.table_head).border_b_1().border_color(theme.border).text_color(theme.table_head_foreground);
    for (column, name) in ["#", "", "id", "customer", "status", "total"].into_iter().enumerate() {
        let cell = cell_box(column);
        row = row.child(match column {
            1 => cell.justify_center().child(Checkbox::new(part(id, "all", 0)).accessibility_label("Select all shown rows")),
            _ => cell.child(name),
        });
    }
    row.into_any_element()
}

/// One grid row. `failed`: the server refused the commit on this one.
fn line(id: &'static str, at: usize, (row, values): &Line, failed: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let row = *row;
    let tint = match row {
        Row::Deleted => Some(theme.danger.opacity(0.13)),
        Row::New => Some(theme.success.opacity(0.13)),
        Row::Selected => Some(theme.table_active),
        _ if at % 2 == 1 => Some(theme.table_even),
        _ => None,
    };
    let number = match row {
        Row::New => div().text_color(theme.success).child("+").into_any_element(),
        Row::Added => SavedMark::added(part(id, "number", at), at + 1).into_any_element(),
        Row::Gone => SavedMark::deleted(part(id, "number", at), at + 1).into_any_element(),
        _ => div().text_color(theme.muted_foreground).child(SharedString::from((at + 1).to_string())).into_any_element(),
    };
    let mark = match row {
        Row::Deleted => Some(IconButton::new(part(id, "undo", at), AppIcon::Reset, format!("Undo delete of row {}", at + 1)).into_any_element()),
        Row::New | Row::Gone => None,
        _ => Some(Checkbox::new(part(id, "select", at)).checked(row == Row::Selected).into_any_element()),
    };
    let mut line = h_flex()
        .relative()
        .w_full()
        .h(px(22.))
        .border_b_1()
        .border_color(theme.table_row_border)
        .children(tint.map(|tint| div().absolute().inset_0().bg(tint)))
        .child(cell_box(0).child(number))
        .child(cell_box(1).justify_center().children(mark));
    for (i, value) in values.iter().enumerate() {
        let column = i + 2;
        let changed = matches!(column, 4 | 5);
        let value = SharedString::from(*value);
        let cell = cell_box(column)
            .when(!matches!(column, 3 | 4), |c| c.font_family(theme.mono_font_family.clone()))
            .when(matches!(row, Row::Deleted | Row::Gone), |c| c.line_through().text_color(theme.muted_foreground))
            .when(row == Row::Edited && changed, |c| c.bg(theme.warning.opacity(0.16)));
        line = line.child(if row == Row::Ticked && changed {
            let mark = SavedMark::cell(part(id, "cell", at * 10 + i), value);
            cell.child(if column == 5 { mark.numeric() } else { mark })
        } else {
            cell.child(value)
        });
    }
    let bar = if failed {
        Some(div().absolute().left_0().top_0().bottom_0().w(px(2.)).bg(theme.danger).into_any_element())
    } else {
        (row == Row::Ticked).then(|| SavedMark::bar(part(id, "bar", at)).into_any_element())
    };
    line.children(bar).into_any_element()
}

pub(crate) fn rows(id: &'static str, rows: &'static [Line], failed: Option<usize>, cx: &App) -> AnyElement {
    let lines = rows.iter().enumerate().map(|(at, row)| line(id, at, row, failed == Some(at), cx)).collect::<Vec<_>>();
    v_flex().w_full().text_xs().child(header(id, cx)).children(lines).into_any_element()
}

/// The columns that never scroll sideways (number, checkbox, key), in rem.
const PINNED: f32 = WIDTHS[0] + WIDTHS[1] + WIDTHS[2];

/// Eight rows somewhere in a long table.
const MIDDLE: &[Line] = &[
    (Row::Plain, ["5412", "Ivo Brandt", "paid", "42.00"]),
    (Row::Edited, ["5413", "Jun Park", "packed", "77.50"]),
    (Row::Plain, ["5414", "Kai Lund", "paid", "19.90"]),
    (Row::Deleted, ["5415", "Mia Ortiz", "held", "230.00"]),
    (Row::Plain, ["5416", "Noa Weiss", "paid", "8.75"]),
    (Row::Edited, ["5417", "Omar Haddad", "shipped", "115.00"]),
    (Row::Plain, ["5418", "Pia Novak", "paid", "64.10"]),
    (Row::Plain, ["5419", "Ravi Sen", "new", "31.00"]),
];

/// A grid in a window on its table: the header, the rows of the window
/// (numbered from `first`), the scrollbars and "+ Add row", with the edge
/// buttons over the data alone, clear of the header, the pinned columns (number,
/// checkbox, key), the scrollbars and the line under them.
fn scrolled(id: &'static str, view: &'static [Line], first: usize, width: f32, jumps: EdgeJumps, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let lines = view.iter().enumerate().map(|(at, row)| line(id, first + at, row, false, cx)).collect::<Vec<_>>();
    let thumb = || div().absolute().rounded_full().bg(theme.muted_foreground.opacity(0.4));
    let data = div()
        .relative()
        .w_full()
        .child(v_flex().w_full().children(lines))
        .child(div().absolute().top_0().bottom_0().left(rems(PINNED)).right(px(10.)).child(jumps.on_go(|_, _, _| {})))
        .child(thumb().right(px(2.)).top(rems(2.4)).w(px(6.)).h(rems(2.4)));
    let across = div().relative().w_full().h(px(10.)).child(thumb().left(rems(PINNED + 2.)).top(px(2.)).h(px(6.)).w(rems(7.)));
    let add = h_flex().w_full().px_1().py_0p5().child(IconButton::labelled(part(id, "add", 0), AppIcon::Add, "Add row"));
    v_flex().w(rems(width)).max_w_full().overflow_hidden().text_xs().child(header(id, cx)).child(data).child(across).child(add).into_any_element()
}

/// Forty changes in 1,200 rows: sixteen above the window, three in it,
/// twenty-one below.
fn forty() -> EdgeJumps {
    let above = (0..16).map(|i| (i * 23 + 9, if i % 8 == 5 { DiffKind::Delete } else { DiffKind::Edit }));
    let here = [(412, DiffKind::Edit), (414, DiffKind::Delete), (416, DiffKind::Edit)];
    let below = (0..21).map(|i| {
        let kind = match i {
            5 | 15 => DiffKind::Delete,
            17..=20 => DiffKind::Insert,
            _ => DiffKind::Edit,
        };
        (440 + i * 37, kind)
    });
    EdgeJumps::new("ef-forty-jumps").above(14, 0, 2).below(15, 4, 2).left(1).right(2).track(1200, above.chain(here).chain(below))
}

fn text(value: &str) -> Option<SharedString> {
    Some(SharedString::from(value.to_string()))
}

fn same(value: &str) -> DiffCell {
    DiffCell::Same(text(value))
}

fn edit(old: &str, new: &str) -> DiffCell {
    DiffCell::Edit { old: text(old), new: text(new) }
}

/// The six changes as the diff table: edits, the insert, then the deletes.
/// `mixed`: an agent made some of them, so each row says who.
pub(crate) fn diff(id: &'static str, mixed: bool) -> AnyElement {
    let who = |row: DiffRow, who: &'static str| if mixed { row.by(who) } else { row };
    let row = |key: &str, name: &str, status: DiffCell, total: DiffCell| DiffRow::new(DiffKind::Edit, vec![same(key), same(name), status, total]);
    let gone = |key: &str, name: &str, status: &str, total: &str| DiffRow::new(DiffKind::Delete, vec![same(key), same(name), same(status), same(total)]);
    let new = |v: &str| DiffCell::Set(text(v));
    DiffTable::new(id, ["id", "customer", "status", "total"].into_iter().map(SharedString::from).collect())
        .row(who(row("5001", "Asha Rao", edit("paid", "shipped"), edit("58.20", "60.00")), "RaviBot"))
        .row(who(row("5003", "Chen Wei", edit("held", "packed"), edit("313.60", "320.00")), "RaviBot"))
        .row(who(row("5006", "Gita Sen", edit("paid", "shipped"), edit("140.50", "150.00")), "You"))
        .row(who(DiffRow::new(DiffKind::Insert, vec![DiffCell::Default, new("Lia Moss"), new("new"), new("22.00")]), "RaviBot"))
        .row(who(gone("5002", "Ben Ito", "paid", "91.00"), "RaviBot"))
        .row(who(gone("5005", "Eli Noor", "refunded", "18.90"), "RaviBot"))
        .on_undo(|_, _, _| {})
        .on_cell(|_, _, _, _| {})
        .into_any_element()
}

/// The statements, as they will run: deletes before the inserts.
fn sql(cx: &App) -> AnyElement {
    const STATEMENTS: [&str; 8] = [
        "UPDATE public.orders SET status = $1, total = $2 WHERE id = $3",
        "-- $1 status = 'shipped', $2 total = 60.00, $3 id = 5001",
        "…",
        "DELETE FROM public.orders WHERE id = $1",
        "-- $1 id = 5002",
        "…",
        "INSERT INTO public.orders (customer, status, total) VALUES ($1, $2, $3) RETURNING id",
        "-- $1 customer = 'Lia Moss', $2 status = 'new', $3 total = 22.00",
    ];
    let theme = cx.theme();
    let lines = STATEMENTS.map(|s| div().font_family(theme.mono_font_family.clone()).child(s));
    v_flex()
        .w_full()
        .px_3()
        .py_2()
        .gap_1()
        .text_xs()
        .child(
            h_flex().justify_between().child(SegmentedChoice::new("ef-sql-view", 0, |_, _, _| {}).option("SQL and values").option("Literal SQL")).child(
                IconButton::labelled("ef-sql-copy", AppIcon::Copy, "Copy"),
            ),
        )
        .child("BEGIN;")
        .children(lines)
        .child("COMMIT;")
        .into_any_element()
}

/// One state: its title and its frame.
fn frame(id: &'static str, title: &'static str, parts: Vec<AnyElement>, cx: &App) -> AnyElement {
    let body = v_flex().w_full().border_1().border_color(cx.theme().border).children(parts);
    v_flex().w_full().child(SectionHeader::new(id, title)).child(body).into_any_element()
}

/// The guard, open at Commit.
fn guard(cx: &App) -> AnyElement {
    let theme = cx.theme();
    let commit = Button::new("ef-guard-commit").danger().xsmall().label("Commit");
    h_flex()
        .w_full()
        .h(rems(14.))
        .items_start()
        .justify_end()
        .pr_3()
        .pt_1()
        .bg(theme.primary.opacity(0.16))
        .child(
            ConfirmPopover::with_button("ef-guard", "Delete 2 rows from public.orders for good?", commit)
                .strong_line("On orders (Production).")
                .line("3 edits and 1 insert commit with them, in a transaction of their own.")
                .confirm("Commit", AppIcon::Delete)
                .cancel("Keep editing")
                .open(true),
        )
        .into_any_element()
}

/// The question on leaving edit mode, or on Run, with changes waiting.
fn leave_question(cx: &App) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .w(rems(30.))
        .gap_3()
        .p_4()
        .rounded(theme.radius)
        .bg(theme.popover)
        .border_1()
        .border_color(theme.border)
        .child(div().font_weight(FontWeight::SEMIBOLD).child("Commit 6 changes before leaving edit mode?"))
        .child(div().text_sm().child(ChangeCounts::new("ef-leave-counts", 3, 1, 2)))
        .child(
            h_flex()
                .w_full()
                .justify_end()
                .gap_2()
                .child(Button::new("ef-leave-discard").outline().label("Discard"))
                .child(Button::new("ef-leave-keep").outline().label("Keep editing"))
                .child(Button::new("ef-leave-commit").danger().label("Commit")),
        )
        .into_any_element()
}

fn render(_: &mut Window, cx: &mut App) -> AnyElement {
    let beyond = |id, title, state, view: &'static [Line], first, jumps| {
        frame(id, title, vec![strip(id, state, TABLE, false, cx), scrolled(id, view, first, 40., jumps, cx)], cx)
    };
    let narrow_grid = v_flex()
        .w(rems(26.))
        .border_1()
        .border_color(cx.theme().border)
        .child(strip("ef-narrow", State::Waiting, TABLE, true, cx))
        .child(scrolled("ef-narrow-grid", MIDDLE, 411, 26., EdgeJumps::new("ef-narrow-jumps").below(1, 0, 1).right(2), cx));
    // One column, in the order one meets the states.
    let column = v_flex()
        .w(px(900.))
        .flex_none()
        .gap_3()
        .child(frame("ef-s1", "Six changes waiting, all in view", vec![strip("ef-wait", State::Waiting, TABLE, false, cx), rows("ef-wait", WAITING, None, cx)], cx))
        .child(beyond("ef-e1", "Forty changes in 1,200 rows, past every edge", State::Big, MIDDLE, 411, forty()))
        .child(beyond(
            "ef-e2",
            "Only below",
            State::Waiting,
            QUIET,
            0,
            EdgeJumps::new("ef-e2-jumps").below(2, 0, 1).track(60, [(31, DiffKind::Edit), (40, DiffKind::Delete), (52, DiffKind::Edit)]),
        ))
        .child(beyond("ef-e3", "Only to the right", State::Waiting, QUIET, 0, EdgeJumps::new("ef-e3-jumps").right(1)))
        .child(beyond(
            "ef-e4",
            "At the end of the table: nothing below",
            State::Waiting,
            MIDDLE,
            1192,
            EdgeJumps::new("ef-e4-jumps").above(2, 0, 0).track(1200, [(310, DiffKind::Edit), (742, DiffKind::Edit), (1193, DiffKind::Edit), (1195, DiffKind::Delete), (1197, DiffKind::Edit)]),
        ))
        .child(beyond("ef-e5", "A change in a column you hid", State::Hidden, QUIET, 0, EdgeJumps::new("ef-e5-jumps")))
        .child(v_flex().w_full().child(SectionHeader::new("ef-e6", "Narrow window")).child(narrow_grid))
        .child(frame("ef-s5", "Rows selected, nothing marked", vec![strip("ef-select", State::Selecting, TABLE, false, cx), rows("ef-select", SELECTING, None, cx)], cx))
        .child(frame("ef-s2", "The changes as the diff table", vec![strip("ef-diff", State::Waiting, DIFF, false, cx), diff("ef-diff-table", false)], cx))
        .child(frame("ef-s4", "The SQL that will run", vec![strip("ef-sql", State::Waiting, SQL, false, cx), sql(cx)], cx))
        .child(frame(
            "ef-s3",
            "An agent asks for the commit",
            vec![
                strip("ef-asked", State::Asked, DIFF, false, cx),
                band("ef-asked-band", Tone::Agent, "RaviBot asks you to commit 5 changes", Some("Reason: the two paid orders shipped on Friday"), cx),
                diff("ef-asked-table", true),
            ],
            cx,
        ))
        .child(frame("ef-r1", "Commit with a delete: asked once", vec![guard(cx)], cx))
        .child(frame("ef-r2", "While it commits", vec![strip("ef-busy", State::Committing, TABLE, false, cx), rows("ef-busy", QUIET, None, cx)], cx))
        .child(frame(
            "ef-r3",
            "Refused",
            vec![
                strip("ef-refused", State::Waiting, TABLE, false, cx),
                band(
                    "ef-refused-band",
                    Tone::Danger,
                    "Nothing was committed. Your changes are all still here.",
                    Some("ERROR: update or delete on table \"orders\" violates foreign key constraint \"refunds_order_id_fkey\""),
                    cx,
                ),
                rows("ef-refused", WAITING, Some(1), cx),
            ],
            cx,
        ))
        .child(frame(
            "ef-r4",
            "Outcome unknown",
            vec![
                strip("ef-unknown", State::Waiting, TABLE, false, cx),
                band(
                    "ef-unknown-band",
                    Tone::Warning,
                    "The connection dropped while your COMMIT ran. It may or may not have committed.",
                    Some("Check the data before you commit again: if it did, committing again applies it twice."),
                    cx,
                ),
            ],
            cx,
        ))
        .child(frame(
            "ef-r5",
            "A transaction is open",
            vec![
                strip("ef-txn", State::Blocked, TABLE, false, cx),
                band("ef-txn-band", Tone::Warning, "Commit waits: a transaction is open on this tab's connection.", Some("Commit it or roll it back first (the bar below)."), cx),
            ],
            cx,
        ))
        .child(frame("ef-r6", "After the commit", vec![strip("ef-after", State::Quiet, TABLE, false, cx), rows("ef-after", COMMITTED, None, cx)], cx))
        .child(frame("ef-r7", "Nothing waiting", vec![strip("ef-quiet", State::Quiet, TABLE, false, cx), rows("ef-quiet", QUIET, None, cx)], cx))
        .child(v_flex().w_full().child(SectionHeader::new("ef-r9", "Done with changes waiting")).child(leave_question(cx)));
    v_flex()
        .id(EDIT_FLOW.root)
        .w_full()
        .p_3()
        .child(column)
        .test_support()
        .into_any_element()
}
