//! Board `saved-rows`: a table tab in edit mode after Commit, what was
//! committed still marked until Done. Two moments side by side: "Just
//! committed" (nothing open) and "Editing again" (new changes over the marks).
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. The colour is the kind of change, open or committed:
//!   edit amber, add green, delete red. The agent's violet bar says who set a
//!   cell.
//! - Type: the grid's own; numbers in the code face.
//! - Layout: the edit strip, the grid at 22 px rows, the line under the rows,
//!   which counts what was committed in words.
//! - One idea: open is filled, committed is ticked. A committed edit has a
//!   tick in its cell and no fill (a fainter amber fill read too close to the
//!   open one, all the more in light and without colour); a whole row (added,
//!   deleted) has its tick by the row number, which stays put when the grid
//!   scrolls sideways, so only edited rows need the bar.
//!
//! Reviewed against the defaults it could fall into: a solid green cell reads
//! as "selected" or "new", a toast would be gone while the rows still need
//! telling apart, and a ticked checkbox on a deleted row would offer to take
//! back what is already committed; so none of them.
//!
//! The grid here stands in for the query crate's `ResultsGrid`, with its
//! looks from `jnana_ui::system` (`EditLook`, the committed marks).
//!
//! Not here: the committed marks themselves (`jnana_ui::system::SavedMark`),
//! the strip and the line under the rows (`EditStrip`, `BottomLine`).

use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div,
    prelude::FluentBuilder as _, px, rems,
};
use jnana_ui::system::{BottomLine, EditLook, EditStrip, IconButton, SavedMark, SectionHeader};
use jnana_ui::{AppIcon, Tone};

use crate::{Board, EntryPoint};

pub const SAVED_ROWS: Board = Board {
    id: "saved-rows",
    phase: "31",
    title: "What was committed stays marked until Done",
    note: "Colour is the kind of change, the tick says committed. Just committed: committed edits are ticked amber in their cells, a new row (5010) ticked green by its number, the deleted row (5004) stays, ticked red, struck through and without a checkbox. Editing again: row 5003 has a committed cell, an open one and a committed one edited again; 5002 (committed) and 5005 are ticked for deletion; 5010 is edited; 5011 is new and open. 5006 is selected, 5007's total was set by an agent, find is on 5008.",
    entry_points: &[
        EntryPoint { place: "the strip's Commit (an agent's table_commit)", opens: "Just committed: committed cells and rows are ticked, deleted rows stay struck through, the line counts them", new: true },
        EntryPoint { place: "a cell, a row's checkbox, \"+ Add row\" after that", opens: "Editing again: what is open is amber, red or \"+\"; an edit back to the committed value brings the tick back", new: false },
        EntryPoint { place: "a row the Commit deleted", opens: "nothing: no checkbox, no editing; it stays until Done", new: true },
        EntryPoint { place: "a second Commit in the same edit session", opens: "its cells and rows are ticked too", new: true },
        EntryPoint { place: "the strip's Done, the path row's Edit toggle, palette \"Edit rows\" (no key)", opens: "the ticks and the deleted rows go", new: false },
        EntryPoint { place: "Run, a filter, a sort, a Views row", opens: "new rows, so no ticks", new: false },
        EntryPoint { place: "Load more, Load all", opens: "the ticks stay; the rows loaded are plain", new: false },
        EntryPoint { place: "⌘F in the rows", opens: "a match tints a committed cell; its tick stays", new: false },
    ],
    size: (1280., 500.),
    root: "saved-rows",
    render,
};

/// What a cell holds.
#[derive(Clone, Copy, PartialEq)]
enum Cell {
    Plain,
    /// Changed and not applied (today's amber).
    Unsaved,
    Saved,
    /// Saved, and an agent had set it: the agent's 2 px bar stays on the cell.
    SavedByAgent,
    /// A saved cell that find is on.
    SavedFound,
}

#[derive(Clone, Copy, PartialEq)]
enum Row {
    /// A fetched row: what its cells hold says the rest.
    Fetched,
    Selected,
    /// Ticked for deletion, not applied (today's red).
    Deleted,
    /// Deleted by an Apply: gone from the database, shown until Done.
    Gone,
    /// Added by an Apply.
    Added,
    /// A new row, not applied (today's green and "+").
    Unsaved,
}

/// The row, then its cells: id, customer, status, total, note.
type Line = (Row, [(&'static str, Cell); 5]);

const P: Cell = Cell::Plain;
const S: Cell = Cell::Saved;
const U: Cell = Cell::Unsaved;

/// Right after Apply: seven rows saved, row 5004 deleted.
const JUST_APPLIED: &[Line] = &[
    (Row::Fetched, [("5001", P), ("Asha Rao", P), ("paid", P), ("58.20", P), ("", P)]),
    (Row::Fetched, [("5002", P), ("Ben Ito", P), ("shipped", S), ("91.00", P), ("", P)]),
    (Row::Fetched, [("5003", P), ("Chen Wei", P), ("held", S), ("313.60", S), ("", P)]),
    (Row::Gone, [("5004", P), ("Dana Cruz", P), ("paid", P), ("12.40", P), ("", P)]),
    (Row::Fetched, [("5005", P), ("Eli Noor", P), ("refunded", P), ("18.90", P), ("", P)]),
    (Row::Selected, [("5006", P), ("Gita Sen", P), ("shipped", S), ("140.50", P), ("", P)]),
    (Row::Fetched, [("5007", P), ("Hugo Blanc", P), ("paid", P), ("77.25", Cell::SavedByAgent), ("", P)]),
    (Row::Fetched, [("5008", P), ("Inés Vega", Cell::SavedFound), ("held", P), ("12.00", P), ("", P)]),
    // A narrow column and a long value: cut before the tick.
    (Row::Fetched, [("5009", P), ("Jun Park", P), ("new", P), ("45.00", P), ("leave at the side door", S)]),
    (Row::Added, [("5010", P), ("Kai Lund", P), ("new", P), ("30.00", P), ("", P)]),
];

/// Later in the same edit session: six changes wait.
const EDITING_AGAIN: &[Line] = &[
    (Row::Fetched, [("5001", P), ("Asha Rao", P), ("paid", P), ("60.00", U), ("", P)]),
    (Row::Deleted, [("5002", P), ("Ben Ito", P), ("shipped", S), ("91.00", P), ("", P)]),
    // Saved, waiting, and saved then edited again, side by side.
    (Row::Fetched, [("5003", P), ("Chen W. Li", U), ("held", S), ("320.00", U), ("", P)]),
    (Row::Gone, [("5004", P), ("Dana Cruz", P), ("paid", P), ("12.40", P), ("", P)]),
    (Row::Deleted, [("5005", P), ("Eli Noor", P), ("refunded", P), ("18.90", P), ("", P)]),
    (Row::Fetched, [("5006", P), ("Gita Sen", P), ("shipped", S), ("140.50", P), ("", P)]),
    (Row::Fetched, [("5007", P), ("Hugo Blanc", P), ("paid", P), ("77.25", S), ("", P)]),
    (Row::Fetched, [("5008", P), ("Inés Vega", S), ("held", P), ("12.00", P), ("", P)]),
    (Row::Fetched, [("5009", P), ("Jun Park", P), ("new", P), ("45.00", P), ("leave at the side door", S)]),
    (Row::Added, [("5010", P), ("Kai Lund", P), ("packed", U), ("30.00", P), ("", P)]),
    (Row::Unsaved, [("5011", P), ("Lia Moss", P), ("new", P), ("22.00", P), ("", P)]),
];

/// The columns' widths (rem): number, checkbox, then the data.
const WIDTHS: [f32; 7] = [3.6, 2.2, 4., 8., 6.5, 6., 7.];

/// The columns holding text; the others are numbers, aligned right.
fn is_text(column: usize) -> bool {
    matches!(column, 3 | 4 | 6)
}

fn part(id: &str, what: &str, n: usize) -> SharedString {
    SharedString::from(format!("{id}-{what}-{n}"))
}

/// The app's strip: with nothing open it has only Done; with changes (edited,
/// inserted, deleted rows), the two views, their counts, Roll back and Commit.
fn strip(id: &'static str, changes: Option<(usize, usize, usize)>) -> AnyElement {
    let strip = EditStrip::new(id, "public.orders");
    match changes {
        Some((edits, inserts, deletes)) => strip.views(0, |_, _, _| {}).changes(edits, inserts, deletes),
        None => strip,
    }
    .into_any_element()
}

fn cell_box(column: usize) -> gpui_kit::Div {
    h_flex().relative().flex_none().h_full().w(rems(WIDTHS[column])).px_2().items_center().when(!is_text(column), |c| c.justify_end())
}

fn header(cx: &App) -> AnyElement {
    let theme = cx.theme();
    let mut row = h_flex().w_full().h(px(28.)).bg(theme.table_head).border_b_1().border_color(theme.border).text_color(theme.table_head_foreground);
    for (column, name) in ["#", "", "id", "customer", "status", "total", "note"].into_iter().enumerate() {
        row = row.child(cell_box(column).child(name));
    }
    row.into_any_element()
}

fn line(id: &'static str, at: usize, (row, cells): &Line, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let row = *row;
    // A row ticked for deletion carries no saved marks; unticked, they return.
    let marked = !matches!(row, Row::Deleted | Row::Unsaved);
    let edited = cells.iter().any(|(_, kind)| matches!(kind, Cell::Saved | Cell::SavedByAgent | Cell::SavedFound));
    let tint = match row {
        Row::Selected => Some(theme.table_active),
        _ if at % 2 == 1 => Some(theme.table_even),
        _ => None,
    };
    // Run and not committed: the app's looks.
    let row_look = match row {
        Row::Deleted => Some(EditLook::Deleted),
        Row::Unsaved => Some(EditLook::Inserted),
        _ => None,
    };
    let number = match row {
        Row::Unsaved => div().text_color(theme.success).child("+").into_any_element(),
        Row::Added => SavedMark::added(part(id, "number", at), at + 1).into_any_element(),
        Row::Gone => SavedMark::deleted(part(id, "number", at), at + 1).into_any_element(),
        _ => div().text_color(theme.muted_foreground).child(SharedString::from((at + 1).to_string())).into_any_element(),
    };
    // Nothing to tick on a row the database no longer has; a row to be
    // deleted has its Undo there.
    let checkbox = match row {
        Row::Unsaved | Row::Gone => None,
        Row::Deleted => Some(IconButton::new(part(id, "undo", at), AppIcon::Reset, format!("Undo delete of row {}", at + 1)).into_any_element()),
        _ => Some(Checkbox::new(part(id, "delete", at)).checked(row == Row::Selected).into_any_element()),
    };
    let mut line = h_flex()
        .relative()
        .w_full()
        .h(px(22.))
        .border_b_1()
        .border_color(theme.table_row_border)
        .children(tint.map(|tint| div().absolute().inset_0().bg(tint)))
        .children(row_look.and_then(|look| look.wash(cx)))
        .child(cell_box(0).justify_end().child(number))
        .child(cell_box(1).justify_center().children(checkbox));
    for (i, (value, kind)) in cells.iter().enumerate() {
        let column = i + 2;
        let kind = *kind;
        let value = SharedString::from(*value);
        let saved = marked && matches!(kind, Cell::Saved | Cell::SavedByAgent | Cell::SavedFound);
        let look = match row {
            Row::Deleted | Row::Gone => Some(EditLook::DeleteKept),
            _ => (kind == Cell::Unsaved).then_some(EditLook::Ran),
        };
        let cell = cell_box(column)
            .when(!is_text(column), |c| c.font_family(theme.mono_font_family.clone()))
            .when_some(look.and_then(|l| l.ink(cx)), |c, ink| c.text_color(ink))
            .when(look.is_some_and(EditLook::struck), |c| c.line_through())
            .children(look.and_then(|l| l.wash(cx)))
            .when(kind == Cell::SavedFound, |c| c.bg(theme.warning.opacity(0.5)));
        let cell = if saved {
            let mark = SavedMark::cell(part(id, "cell", at * 10 + i), value);
            cell.child(if is_text(column) { mark } else { mark.numeric() })
        } else {
            cell.child(div().min_w_0().truncate().child(value))
        };
        let agent = (kind == Cell::SavedByAgent).then(|| div().absolute().left_0().top_0().bottom_0().w(px(2.)).bg(Tone::Agent.fg(cx)));
        line = line.child(cell.children(agent));
    }
    // Over the cells, so no tint hides it. Edited rows only: an added or
    // deleted row's tick is in the number column, which never scrolls away.
    let bar = (marked && edited && row != Row::Added).then(|| SavedMark::bar(part(id, "bar", at)));
    line.children(bar).into_any_element()
}

/// One moment: its title, the strip, the grid and the line under it. Both
/// hold nine rows the database has, and say the same of the Commit.
fn moment(id: &'static str, title: &'static str, changes: Option<(usize, usize, usize)>, rows: &'static [Line], cx: &App) -> AnyElement {
    let theme = cx.theme();
    let lines = rows.iter().enumerate().map(|(at, row)| line(id, at, row, cx)).collect::<Vec<_>>();
    let grid = v_flex()
        .w_full()
        .border_1()
        .border_color(theme.border)
        .child(strip(id, changes))
        .child(v_flex().w_full().text_xs().child(header(cx)).children(lines))
        .child(BottomLine::new().count(Some("9 rows".into())).hint(Some("7 rows committed, 1 deleted".into())));
    // The id keeps one moment's line under the rows apart from the other's.
    v_flex().id(id).flex_1().min_w_0().child(SectionHeader::new(part(id, "title", 0), title)).child(grid).into_any_element()
}

fn render(_: &mut Window, cx: &mut App) -> AnyElement {
    h_flex()
        .id(SAVED_ROWS.root)
        .w_full()
        .px_3()
        .pb(rems(1.))
        .gap_3()
        .items_start()
        .child(moment("saved-just", "Just committed", None, JUST_APPLIED, cx))
        .child(moment("saved-again", "Editing again", Some((3, 1, 2)), EDITING_AGAIN, cx))
        .test_support()
        .into_any_element()
}
