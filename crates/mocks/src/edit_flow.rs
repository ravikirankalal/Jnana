//! Board `edit-flow`: editing a table tab's rows, so that nothing is marked
//! for deletion by ticking a box, and what a commit changes is read, cell by
//! cell, before it runs.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. A selection is the selection colour and nothing else;
//!   edit amber, insert green, delete red, on rows, counts and the diff table.
//! - Type: the grid's own.
//! - Layout: the strip, the grid at 22 px rows; the dialogs beside the grids
//!   they come from.
//! - One idea: the dialog is a diff table, only what changes, old → new,
//!   deletes last and so right over a short "Commit". "Commit", the
//!   database's word: "Save" stays for files.
//!
//! Reviewed against the defaults it could fall into: a trash button on every
//! row is noise and one click from a mark; a checkbox that deletes is what
//! this replaces; a wall of UPDATE statements is read by nobody, so the SQL
//! is a tab behind the table, not gone.
//!
//! Not here: the diff table and the counts (`jnana_ui::system::DiffTable`,
//! `ChangeCounts`); the grid, the strip and the dialogs are the query crate's,
//! drawn here.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div,
    prelude::FluentBuilder as _, px, rems,
};
use jnana_ui::AppIcon;
use jnana_ui::system::{ChangeCounts, DiffCell, DiffKind, DiffRow, DiffTable, IconButton, SectionHeader};

use crate::{Board, EntryPoint};

pub const EDIT_FLOW: Board = Board {
    id: "edit-flow",
    phase: "31",
    title: "Select, delete, commit: editing rows by name",
    note: "A ticked row is only selected. Delete is its own act, by name, and can be undone row by row. Commit… opens the diff table: only the rows and columns that change, old → new, deletes last; the SQL is in the next tabs. The dialogs: six mixed changes, two deletes, one edited cell, 500 rows, and a commit the server refused.",
    entry_points: &[
        EntryPoint { place: "a row's checkbox; the header checkbox (rows shown); Shift+click, ⌘+click (Ctrl off macOS)", opens: "selects rows, one selection for all of them; nothing is marked", new: false },
        EntryPoint { place: "the strip's \"Delete 3 rows\" (its tooltip shows ⌘⌫)", opens: "marks the selected rows for deletion", new: true },
        EntryPoint { place: "⌘⌫ or ⌘Delete (Ctrl off macOS) in edit mode, no cell being typed into; unbound in Jnana today", opens: "marks the ticked rows, else the selected cell's row, for the next Commit; again on a marked row does nothing. Plain Delete and Backspace do nothing", new: true },
        EntryPoint { place: "a row's right-click \"Delete row\" (\"Delete 3 rows\" on a selected row), with ⌘⌫ beside it", opens: "the same", new: true },
        EntryPoint { place: "the strip's \"Clear selection\"", opens: "unticks; marks stay", new: true },
        EntryPoint { place: "Undo on a marked row; right-click \"Undo delete\"", opens: "the row is as before; a new unsaved row just goes", new: true },
        EntryPoint { place: "the strip's \"Commit…\"", opens: "the dialog, on its Diff table tab (was Review)", new: false },
        EntryPoint { place: "the dialog's \"SQL and values\" and \"Literal SQL\" tabs", opens: "the statements, as Review shows them today", new: false },
        EntryPoint { place: "an agent's table_review", opens: "the same dialog; the agent hears applied, discarded or cancelled", new: false },
        EntryPoint { place: "Done, or the Edit toggle off, with changes waiting", opens: "\"Commit 6 changes before leaving edit mode?\", its Commit… opening the dialog", new: false },
        EntryPoint { place: "the strip's Discard; a re-run, filter or sort with changes waiting", opens: "drops what waits (the re-run asks first)", new: false },
        EntryPoint { place: "Quit or Close window with changes waiting", opens: "the app's own question, saying the changes are not committed", new: false },
    ],
    size: (1960., 1180.),
    root: "edit-flow",
    render,
};

#[derive(Clone, Copy, PartialEq)]
enum Row {
    Plain,
    Selected,
    /// Its status and total are waiting edits.
    Edited,
    /// Marked for deletion.
    Deleted,
    /// A new row, not committed.
    New,
}

type Line = (Row, [&'static str; 4]);

const SELECTING: &[Line] = &[
    (Row::Plain, ["5001", "Asha Rao", "paid", "58.20"]),
    (Row::Selected, ["5002", "Ben Ito", "paid", "91.00"]),
    (Row::Selected, ["5003", "Chen Wei", "held", "313.60"]),
    (Row::Plain, ["5004", "Dana Cruz", "paid", "12.40"]),
    (Row::Selected, ["5005", "Eli Noor", "refunded", "18.90"]),
    (Row::Plain, ["5006", "Gita Sen", "paid", "140.50"]),
];

const WAITING: &[Line] = &[
    (Row::Edited, ["5001", "Asha Rao", "shipped", "60.00"]),
    (Row::Deleted, ["5002", "Ben Ito", "paid", "91.00"]),
    (Row::Edited, ["5003", "Chen Wei", "packed", "320.00"]),
    (Row::Plain, ["5004", "Dana Cruz", "paid", "12.40"]),
    (Row::Deleted, ["5005", "Eli Noor", "refunded", "18.90"]),
    (Row::Edited, ["5006", "Gita Sen", "shipped", "150.00"]),
    (Row::New, ["5007", "Lia Moss", "new", "22.00"]),
];

const QUIET: &[Line] = &[
    (Row::Plain, ["5001", "Asha Rao", "paid", "58.20"]),
    (Row::Plain, ["5002", "Ben Ito", "paid", "91.00"]),
    (Row::Plain, ["5003", "Chen Wei", "held", "313.60"]),
];

/// Number, checkbox, id, customer, status, total (rem).
const WIDTHS: [f32; 6] = [3.2, 2.4, 5., 10., 8., 7.];

fn part(id: &str, what: &str, n: usize) -> SharedString {
    SharedString::from(format!("{id}-{what}-{n}"))
}

/// What the strip holds between its words and Done.
#[derive(Clone, Copy)]
enum Strip {
    Selecting,
    Waiting,
    Quiet,
}

fn strip(id: &'static str, state: Strip, narrow: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let hairline = || div().mx_1().w(px(1.)).h(rems(1.0667)).bg(theme.border);
    let mut end = h_flex().flex_none().gap_1p5().items_center();
    end = match state {
        Strip::Selecting => end
            .child(Button::new(part(id, "delete", 0)).danger().xsmall().label("Delete 3 rows"))
            .child(Button::new(part(id, "clear", 0)).ghost().xsmall().label("Clear selection"))
            .child(hairline()),
        Strip::Waiting => {
            let counts = ChangeCounts::new(part(id, "counts", 0), 3, 1, 2);
            let commit = Button::new(part(id, "commit", 0)).xsmall().label("Commit…").accessibility_label(ChangeCounts::action(3, 1, 2));
            end.child(div().pr_1().font_weight(FontWeight::MEDIUM).child(if narrow { counts.brief() } else { counts }))
                .child(Button::new(part(id, "discard", 0)).ghost().xsmall().label("Discard"))
                // Danger while a delete is among them.
                .child(commit.danger())
                .child(hairline())
        }
        Strip::Quiet => end,
    };
    h_flex()
        .w_full()
        .h(rems(2.2667))
        .justify_between()
        .gap_2()
        .pl_3()
        .pr(rems(0.4))
        .text_xs()
        .bg(theme.primary.opacity(0.16))
        .border_b_1()
        .border_color(theme.border)
        // The words give way first.
        .child(div().min_w_0().truncate().child("Editing public.orders. Nothing runs until you commit."))
        .child(end.child(Button::new(part(id, "done", 0)).outline().xsmall().label("Done")))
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

fn line(id: &'static str, at: usize, (row, values): &Line, cx: &App) -> AnyElement {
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
        Row::New => div().text_color(theme.success).child("+"),
        _ => div().text_color(theme.muted_foreground).child(SharedString::from((at + 1).to_string())),
    };
    let mark = match row {
        Row::Deleted => Some(IconButton::new(part(id, "undo", at), AppIcon::Reset, format!("Undo delete of row {}", at + 1)).into_any_element()),
        Row::New => None,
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
        let edited = row == Row::Edited && matches!(column, 4 | 5);
        line = line.child(
            cell_box(column)
                .when(!matches!(column, 3 | 4), |c| c.font_family(theme.mono_font_family.clone()))
                .when(row == Row::Deleted, |c| c.line_through().text_color(theme.muted_foreground))
                .when(edited, |c| c.bg(theme.warning.opacity(0.16)))
                .child(SharedString::from(*value)),
        );
    }
    line.into_any_element()
}

fn grid(id: &'static str, title: &'static str, state: Strip, rows: &'static [Line], cx: &App) -> AnyElement {
    let theme = cx.theme();
    let lines = rows.iter().enumerate().map(|(at, row)| line(id, at, row, cx)).collect::<Vec<_>>();
    let body = v_flex()
        .w_full()
        .border_1()
        .border_color(theme.border)
        .child(strip(id, state, false, cx))
        .child(v_flex().w_full().text_xs().child(header(id, cx)).children(lines));
    v_flex().w_full().child(SectionHeader::new(id, title)).child(body).into_any_element()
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

fn set(value: &str) -> DiffCell {
    DiffCell::Set(text(value))
}

fn columns(names: &[&'static str]) -> Vec<SharedString> {
    names.iter().map(|n| SharedString::from(*n)).collect()
}

fn gone(key: &str, rest: &[&str]) -> DiffRow {
    let mut cells = vec![same(key)];
    cells.extend(rest.iter().map(|v| same(v)));
    DiffRow::new(DiffKind::Delete, cells)
}

/// The six changes of the grid: edits, the insert, then the deletes. The name
/// is there to recognise a row by, though none of them changes it.
fn six(id: &'static str, refused: bool) -> DiffTable {
    let row = |key: &str, name: &str, status: DiffCell, total: DiffCell| DiffRow::new(DiffKind::Edit, vec![same(key), same(name), status, total]);
    let second = gone("5002", &["Ben Ito", "paid", "91.00"]);
    DiffTable::new(id, columns(&["id", "customer", "status", "total"]))
        .row(row("5001", "Asha Rao", edit("paid", "shipped"), edit("58.20", "60.00")))
        .row(row("5003", "Chen Wei", edit("held", "packed"), edit("313.60", "320.00")))
        .row(row("5006", "Gita Sen", edit("paid", "shipped"), edit("140.50", "150.00")))
        .row(DiffRow::new(DiffKind::Insert, vec![DiffCell::Default, set("Lia Moss"), set("new"), set("22.00")]).also("region north"))
        .row(if refused { second.failed() } else { second })
        .row(gone("5005", &["Eli Noor", "refunded", "18.90"]))
}

fn two_deletes() -> DiffTable {
    DiffTable::new("ef-two-diff", columns(&["id", "customer"])).row(gone("5002", &["Ben Ito"])).row(gone("5005", &["Eli Noor"]))
}

/// One cell, from NULL to a text longer than its column.
fn one_cell() -> DiffTable {
    let note = DiffCell::Edit { old: None, new: text("leave at the side door and ring twice") };
    DiffTable::new("ef-one-diff", columns(&["id", "customer", "note"])).row(DiffRow::new(DiffKind::Edit, vec![same("5001"), same("Asha Rao"), note]))
}

/// Five hundred rows and more columns than fit: ten show, the rest scroll.
fn long_set() -> DiffTable {
    let names = ["id", "customer", "status", "total", "region", "channel", "carrier", "note"];
    let mut table = DiffTable::new("ef-long-diff", columns(&names));
    for n in 0..500 {
        let key = (6000 + n).to_string();
        let note = DiffCell::Edit { old: text(""), new: None };
        table = table.row(DiffRow::new(
            DiffKind::Edit,
            vec![same(&key), same("Lia Moss"), edit("paid", "shipped"), edit("10.00", "11.00"), edit("north", "south"), same("web"), edit("post", "courier"), note],
        ));
    }
    table
}

/// The commit dialog: the counts, where it runs, the tabs, the diff table (or
/// the SQL) and the two buttons. `error`: the server refused; nothing changed.
fn commit_dialog(id: &'static str, counts: [usize; 3], diff: DiffTable, error: Option<&'static str>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let [edits, inserts, deletes] = counts;
    let confirm = Button::new(part(id, "run", 0)).label("Commit").accessibility_label(ChangeCounts::action(edits, inserts, deletes));
    let confirm = if deletes > 0 { confirm.danger() } else { confirm.primary() };
    let muted = |words: &'static str| div().text_xs().text_color(theme.muted_foreground).child(words);
    let refused = error.map(|error| {
        v_flex()
            .px_3()
            .py_2()
            .rounded(theme.radius)
            .bg(theme.danger.opacity(0.12))
            .text_xs()
            .child(div().font_weight(FontWeight::MEDIUM).text_color(theme.danger).child("Rolled back. Nothing was changed."))
            .child(div().font_family(theme.mono_font_family.clone()).child(error))
    });
    let tabs = TabBar::new(part(id, "view", 0))
        .small()
        .selected_index(0)
        .child(Tab::new().small().label("Diff table"))
        .child(Tab::new().small().label("SQL and values"))
        .child(Tab::new().small().label("Literal SQL"));
    v_flex()
        .id(id)
        .w_full()
        .gap_2()
        .p_4()
        .rounded(theme.radius)
        .bg(theme.popover)
        .border_1()
        .border_color(theme.border)
        .child(div().font_weight(FontWeight::SEMIBOLD).child("Commit to public.orders"))
        .child(div().text_sm().child(ChangeCounts::new(part(id, "counts", 0), edits, inserts, deletes)))
        .child(muted("On orders (Production), in a transaction of its own that commits at once."))
        .child(muted("A transaction open in a query tab or terminal is not part of it."))
        .children(refused)
        .child(tabs)
        .child(diff)
        .child(
            h_flex()
                .w_full()
                .justify_end()
                .gap_2()
                .child(Button::new(part(id, "keep", 0)).outline().label("Keep editing"))
                .child(confirm),
        )
        .into_any_element()
}

fn leave_dialog(cx: &App) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .w_full()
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
                .child(Button::new("ef-leave-commit").primary().label("Commit…")),
        )
        .into_any_element()
}

fn titled(id: &'static str, title: &'static str, content: AnyElement) -> AnyElement {
    v_flex().w_full().child(SectionHeader::new(id, title)).child(content).into_any_element()
}

fn render(_: &mut Window, cx: &mut App) -> AnyElement {
    let narrow = v_flex().w(rems(26.)).border_1().border_color(cx.theme().border).child(strip("ef-narrow", Strip::Waiting, true, cx)).into_any_element();
    let grids = v_flex()
        .w(px(620.))
        .flex_none()
        .gap_3()
        .child(grid("ef-select", "Rows selected, nothing marked", Strip::Selecting, SELECTING, cx))
        .child(grid("ef-waiting", "Six changes waiting", Strip::Waiting, WAITING, cx))
        .child(grid("ef-quiet", "Nothing waiting", Strip::Quiet, QUIET, cx))
        .child(titled("ef-narrow-title", "Narrow window", narrow));
    // 640 px, as the app's dialog.
    let first = v_flex()
        .w(px(640.))
        .flex_none()
        .gap_3()
        .child(titled("ef-d1", "Six mixed changes", commit_dialog("ef-six", [3, 1, 2], six("ef-six-diff", false), None, cx)))
        .child(titled("ef-d2", "Two deletes only", commit_dialog("ef-two", [0, 0, 2], two_deletes(), None, cx)))
        .child(titled("ef-d3", "One edited cell", commit_dialog("ef-one", [1, 0, 0], one_cell(), None, cx)));
    let error = "ERROR: update or delete on table \"orders\" violates foreign key constraint \"refunds_order_id_fkey\"";
    let second = v_flex()
        .w(px(640.))
        .flex_none()
        .gap_3()
        .child(titled("ef-d4", "500 rows", commit_dialog("ef-long", [500, 0, 0], long_set(), None, cx)))
        .child(titled("ef-d5", "The server refused it", commit_dialog("ef-failed", [3, 1, 2], six("ef-failed-diff", true), Some(error), cx)))
        .child(titled("ef-d6", "Done with changes waiting", leave_dialog(cx)));
    h_flex()
        .id(EDIT_FLOW.root)
        .w_full()
        .p_3()
        .gap_4()
        .items_start()
        .child(grids)
        .child(first)
        .child(second)
        .test_support()
        .into_any_element()
}
