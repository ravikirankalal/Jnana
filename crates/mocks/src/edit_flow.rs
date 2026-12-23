//! Board `edit-flow`: editing a table tab's rows, each change run at once in
//! the tab's transaction, then Commit or Roll back: what is open is counted on
//! the strip and seen in the grid in place; an agent's changes run by the same
//! rules as in a terminal (docs/PHASE32.md).
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. Amber edit, green insert, red delete mean run and not
//!   committed; a dashed edge means typed and not run; muted means on its way.
//! - Type: the grid's own.
//! - Layout: one place. The strip holds the counts, the two views, Roll back
//!   and Commit; under it, while a transaction is open, who waits and for how
//!   long; what went wrong is a band there.
//! - One idea: the grid is the transaction. No dialog repeats it; a guard (a
//!   popover at Commit) stands only where a slip costs most.
//!
//! Reviewed against the defaults it could fall into: a spinner over the whole
//! grid makes typing wait for the server; a toast for a rollback is gone while
//! the typed values still need telling; a log of SQL beside the grid says what
//! Activity already says.
//!
//! Not here: the diff table, counts, clock, card and marks
//! (`jnana_ui::system`); the edges of a scrolled grid (`edit_edges`); the grid
//! and the strip are the query crate's, drawn here.

use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div,
    prelude::FluentBuilder as _, px, rems,
};
use jnana_ui::system::{
    AgentLine, AgentMark, Band, ChangeCounts, ConfirmPopover, DiffCell, DiffKind, DiffRow, DiffTable, EntryKind, IconButton, LineWho, MarkKind,
    RollbackClock, SavedMark, SectionHeader, SegmentedChoice, StateMark, WriteCard,
};
use jnana_ui::{AppIcon, Tone};

use crate::{Board, EntryPoint};

pub const EDIT_FLOW: Board = Board {
    id: "edit-flow",
    phase: "32",
    title: "Edits run at once; Commit or Roll back ends them",
    note: "Each change runs when its cell is left. Colour: run, not committed. A failure rolls everything back and keeps what you typed. An agent writes by the terminal's rules: its card, or Always allow.",
    entry_points: &[
        EntryPoint { place: "leaving a cell with a new value; leaving a new row", opens: "the statement runs in the tab's transaction", new: true },
        EntryPoint { place: "⌘⌫ or ⌘Delete (Ctrl off macOS), the strip's \"Delete 3 rows\", a row's right-click \"Delete row\"", opens: "the delete runs; plain Delete and Backspace do nothing", new: true },
        EntryPoint { place: "Undo on a changed row (grid or diff table)", opens: "that change is taken back; later ones run again", new: true },
        EntryPoint { place: "the strip's \"Commit\" and \"Roll back\"", opens: "ends the transaction; a delete, or Production, asks once at Commit", new: true },
        EntryPoint { place: "\"Keep open 5 min\" under the strip; typing in a cell", opens: "starts the idle time again", new: true },
        EntryPoint { place: "after a rollback: \"Run again\", \"Forget them\"", opens: "the kept values run in a new transaction, or go", new: true },
        EntryPoint { place: "a lock wait's \"Stop\"", opens: "cancels and rolls back", new: true },
        EntryPoint { place: "an agent's table_edit", opens: "the write card in this tab, unless Always allow writes; held while your transaction is open", new: true },
        EntryPoint { place: "the card's Deny and Allow; Always allow writes in Allow's menu", opens: "answers the agent; no key until you click the card or Tab to a button, then ↵ allows and Esc denies, as on the terminal's card", new: false },
        EntryPoint { place: "an agent's line over the grid (click)", opens: "the Agent panel on that step", new: true },
        EntryPoint { place: "the strip's \"Table | Diff table\"", opens: "the grid, or only what changed", new: false },
        EntryPoint { place: "Run, a filter, a sort, Load more with changes open", opens: "new rows in the same transaction, the changes marked again", new: true },
        EntryPoint { place: "Done, the Edit toggle off, closing the tab, Quit with changes open", opens: "Commit, Roll back or Keep editing", new: false },
    ],
    size: (940., 6600.),
    root: "edit-flow",
    render,
};

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Row {
    Plain,
    Selected,
    /// Status and total: run, not committed.
    Edited,
    /// The same, by an agent.
    ByAgent,
    /// Its update is on its way.
    Sending,
    /// Deleted, not committed.
    Deleted,
    /// Inserted, not committed.
    New,
    /// Rolled back: typed, not run.
    KeptEdit,
    KeptDelete,
    KeptNew,
    /// The change the server refused, kept.
    Failed,
    /// Committed: edited, added, deleted.
    Ticked,
    AgentTicked,
    Added,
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

const SENDING: &[Line] = &[
    (Row::Edited, ["5001", "Asha Rao", "shipped", "60.00"]),
    (Row::Sending, ["5003", "Chen Wei", "packed", "320.00"]),
    (Row::Plain, ["5004", "Dana Cruz", "paid", "12.40"]),
];

const REFUSED: &[Line] = &[
    (Row::KeptEdit, ["5001", "Asha Rao", "shipped", "60.00"]),
    (Row::KeptDelete, ["5002", "Ben Ito", "paid", "91.00"]),
    (Row::Failed, ["5003", "Chen Wei", "packed", "-320.00"]),
    (Row::Plain, ["5004", "Dana Cruz", "paid", "12.40"]),
    (Row::KeptNew, ["", "Lia Moss", "new", "22.00"]),
];

const IDLED: &[Line] = &[
    (Row::KeptEdit, ["5001", "Asha Rao", "shipped", "60.00"]),
    (Row::KeptDelete, ["5002", "Ben Ito", "paid", "91.00"]),
    (Row::KeptNew, ["", "Lia Moss", "new", "22.00"]),
];

const AGENT_AND_YOU: &[Line] = &[
    (Row::ByAgent, ["5001", "Asha Rao", "shipped", "60.00"]),
    (Row::ByAgent, ["5003", "Chen Wei", "packed", "320.00"]),
    (Row::Plain, ["5004", "Dana Cruz", "paid", "12.40"]),
    (Row::Edited, ["5006", "Gita Sen", "shipped", "150.00"]),
];

const AGENT_COMMITTED: &[Line] = &[
    (Row::AgentTicked, ["5001", "Asha Rao", "shipped", "60.00"]),
    (Row::AgentTicked, ["5003", "Chen Wei", "packed", "320.00"]),
    (Row::Plain, ["5004", "Dana Cruz", "paid", "12.40"]),
];

const COMMITTED: &[Line] = &[
    (Row::Ticked, ["5001", "Asha Rao", "shipped", "60.00"]),
    (Row::Gone, ["5002", "Ben Ito", "paid", "91.00"]),
    (Row::Ticked, ["5003", "Chen Wei", "packed", "320.00"]),
    (Row::Added, ["5007", "Lia Moss", "new", "22.00"]),
];

pub(crate) const QUIET: &[Line] = &[(Row::Plain, ["5001", "Asha Rao", "paid", "58.20"]), (Row::Plain, ["5002", "Ben Ito", "paid", "91.00"])];

/// Number, checkbox, id, customer, status, total (rem).
const WIDTHS: [f32; 6] = [3.6, 2.4, 5., 10., 8., 7.];

/// The columns that never scroll sideways (number, checkbox, key), in rem.
pub(crate) const PINNED: f32 = WIDTHS[0] + WIDTHS[1] + WIDTHS[2];

pub(crate) fn part(id: &str, what: &str, n: usize) -> SharedString {
    SharedString::from(format!("{id}-{what}-{n}"))
}

/// Which of the two the grid's place shows.
pub(crate) const TABLE: usize = 0;
pub(crate) const DIFF: usize = 1;

/// What the strip is about.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum State {
    Selecting,
    /// Changes run, not committed.
    Waiting,
    /// One is on its way.
    Sending,
    Committing,
    /// Rolled back: the typed values are kept, not run.
    Kept,
    /// Forty changes in a long table.
    Big,
    /// A change is in a column the user hid.
    Hidden,
    /// Some of the changes are an agent's.
    Mixed,
    /// An agent's write waits for your transaction to end.
    Held,
    Quiet,
}

/// The strip's one line: what is edited, the two views, the counts, then what
/// can be done. Narrow, the words go first and the counts become a total.
pub(crate) fn strip(id: &'static str, state: State, view: usize, narrow: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let hairline = || div().mx_1().w(px(1.)).h(rems(1.0667)).bg(theme.border);
    let changing = !matches!(state, State::Selecting | State::Quiet);
    let muted = |words: &'static str| div().text_color(theme.muted_foreground).child(words);
    let mut end = h_flex().flex_none().gap_1p5().items_center();
    if state == State::Selecting {
        end = end
            .child(Button::new(part(id, "delete", 0)).danger().xsmall().label("Delete 3 rows"))
            .child(Button::new(part(id, "clear", 0)).ghost().xsmall().label("Clear selection"))
            .child(hairline());
    }
    if state == State::Kept {
        end = end
            .child(div().font_weight(FontWeight::MEDIUM).child("5 changes not run"))
            .child(Button::new(part(id, "forget", 0)).ghost().xsmall().label("Forget them"))
            .child(Button::new(part(id, "again", 0)).primary().xsmall().label("Run again"))
            .child(hairline());
    } else if changing {
        let (edits, inserts, deletes) = if state == State::Big { (31, 4, 5) } else { (3, 1, 2) };
        let counts = ChangeCounts::new(part(id, "counts", 0), edits, inserts, deletes);
        end = end.child(div().font_weight(FontWeight::MEDIUM).child(if narrow { counts.brief() } else { counts }));
        match state {
            State::Sending => end = end.child(muted("1 running")),
            State::Mixed => end = end.child(muted("2 by RaviBot")),
            State::Held => end = end.child(div().text_color(theme.warning).child("RaviBot waits for your Commit")),
            // Scrolling can't reach a hidden column, so the strip tells it.
            State::Hidden => end = end.child(Button::new(part(id, "hidden", 0)).ghost().compact().xsmall().text_color(theme.warning).label("1 in a hidden column")),
            _ => {}
        }
        let busy = state == State::Committing;
        let commit = Button::new(part(id, "commit", 0))
            .xsmall()
            .label(if busy { "Committing…" } else { "Commit" })
            .accessibility_label(ChangeCounts::action(edits, inserts, deletes))
            .disabled(busy)
            // Danger while a delete is among them.
            .danger();
        end = end.child(Button::new(part(id, "rollback", 0)).ghost().xsmall().label("Roll back").disabled(busy)).child(commit).child(hairline());
    }
    let done = Button::new(part(id, "done", 0)).outline().xsmall().label("Done").disabled(state == State::Committing);
    let views = changing.then(|| SegmentedChoice::new(part(id, "views", 0), view, |_, _, _| {}).option("Table").option("Diff table"));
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

/// Under the strip while a transaction is open: who waits, and for how long.
fn open_line(id: &'static str, seconds: u64, cx: &App) -> AnyElement {
    let theme = cx.theme();
    h_flex()
        .w_full()
        .gap_3()
        .px_3()
        .py_1()
        .text_xs()
        .items_center()
        .justify_between()
        .border_b_1()
        .border_color(theme.border)
        .child(div().min_w_0().truncate().text_color(theme.warning).child("Not committed: others wait for these rows."))
        .child(RollbackClock::new(part(id, "clock", 0), Duration::from_secs(seconds)).if_left_open().keeps(Duration::from_secs(300), |_, _, _| {}))
        .into_any_element()
}

/// A band under the strip: what happened, in Jnana's words, then the server's.
fn band(id: &'static str, tone: Tone, words: &'static str, detail: Option<&'static str>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let detail = detail.map(|detail| div().font_family(theme.mono_font_family.clone()).child(detail));
    Band::sub_header(id)
        .tone(tone)
        .child(v_flex().w_full().px_1().py_1().text_xs().child(div().font_weight(FontWeight::MEDIUM).child(words)).children(detail))
        .into_any_element()
}

/// An agent's call over the grid, as the Agent panel draws it.
fn call(id: &'static str, what: &'static str, mark: MarkKind, word: &'static str, reason: &'static str, cx: &App) -> AnyElement {
    let line = AgentLine::new(id, EntryKind::Run, what, LineWho::Agent("RaviBot".into()), "14:02:11").writes().state(mark, word).reason(reason);
    div().w_full().bg(Tone::Agent.faint(cx)).border_b_1().border_color(cx.theme().border).child(line).into_any_element()
}

fn cell_box(column: usize) -> gpui_kit::Div {
    let text = matches!(column, 3 | 4);
    h_flex().relative().flex_none().h_full().w(rems(WIDTHS[column])).px_2().items_center().when(!text, |c| c.justify_end())
}

pub(crate) fn header(id: &'static str, cx: &App) -> AnyElement {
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

/// One grid row.
pub(crate) fn line(id: &'static str, at: usize, (row, values): &Line, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let row = *row;
    let tint = match row {
        Row::Deleted => Some(theme.danger.opacity(0.13)),
        Row::New => Some(theme.success.opacity(0.13)),
        Row::Selected => Some(theme.table_active),
        _ if at % 2 == 1 => Some(theme.table_even),
        _ => None,
    };
    let count = || div().text_color(theme.muted_foreground).child(SharedString::from((at + 1).to_string()));
    let number = match row {
        Row::New => div().text_color(theme.success).child("+").into_any_element(),
        Row::KeptNew => div().text_color(theme.muted_foreground).child("+").into_any_element(),
        Row::Added => SavedMark::added(part(id, "number", at), at + 1).into_any_element(),
        Row::Gone => SavedMark::deleted(part(id, "number", at), at + 1).into_any_element(),
        // A still clock: nothing here animates, however long a lock holds it.
        Row::Sending => h_flex().gap_1().items_center().child(StateMark::new(MarkKind::Filler).tight()).child(count()).into_any_element(),
        Row::ByAgent | Row::AgentTicked => h_flex().gap_1().items_center().child(AgentMark::new(part(id, "by", at), "RaviBot").xsmall()).child(count()).into_any_element(),
        _ => count().into_any_element(),
    };
    let mark = match row {
        Row::Deleted | Row::KeptDelete => Some(IconButton::new(part(id, "undo", at), AppIcon::Reset, format!("Undo delete of row {}", at + 1)).into_any_element()),
        Row::New | Row::KeptNew | Row::Gone => None,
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
        let kept = match row {
            Row::KeptEdit => changed,
            Row::KeptNew => column > 2,
            // The refused row: its other cell is only kept.
            Row::Failed => column == 4,
            _ => false,
        };
        let cell = cell_box(column)
            .when(!matches!(column, 3 | 4), |c| c.font_family(theme.mono_font_family.clone()))
            .when(matches!(row, Row::Deleted | Row::KeptDelete | Row::Gone), |c| c.line_through().text_color(theme.muted_foreground))
            .when(matches!(row, Row::Edited | Row::ByAgent) && changed, |c| c.bg(theme.warning.opacity(0.16)))
            .when(row == Row::Sending && changed, |c| c.text_color(theme.muted_foreground))
            .when(kept, |c| c.border_1().border_dashed().border_color(theme.warning))
            .when(row == Row::Failed && column == 5, |c| c.border_1().border_color(theme.danger).text_color(theme.danger));
        line = line.child(if matches!(row, Row::Ticked | Row::AgentTicked) && changed {
            let mark = SavedMark::cell(part(id, "cell", at * 10 + i), value);
            cell.child(if column == 5 { mark.numeric() } else { mark })
        } else {
            cell.child(value)
        });
    }
    let bar = match row {
        Row::Failed => Some(div().absolute().left_0().top_0().bottom_0().w(px(2.)).bg(theme.danger).into_any_element()),
        Row::Ticked | Row::AgentTicked => Some(SavedMark::bar(part(id, "bar", at)).into_any_element()),
        _ => None,
    };
    line.children(bar).into_any_element()
}

pub(crate) fn rows(id: &'static str, rows: &'static [Line], cx: &App) -> AnyElement {
    let lines = rows.iter().enumerate().map(|(at, row)| line(id, at, row, cx)).collect::<Vec<_>>();
    v_flex().w_full().text_xs().child(header(id, cx)).children(lines).into_any_element()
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

fn columns() -> Vec<SharedString> {
    ["id", "customer", "status", "total"].into_iter().map(SharedString::from).collect()
}

fn updated(key: &str, name: &str, status: DiffCell, total: DiffCell) -> DiffRow {
    DiffRow::new(DiffKind::Edit, vec![same(key), same(name), status, total])
}

fn deleted(key: &str, name: &str, status: &str, total: &str) -> DiffRow {
    DiffRow::new(DiffKind::Delete, vec![same(key), same(name), same(status), same(total)])
}

/// The six changes as the diff table: edits, the insert, then the deletes.
/// `mixed`: an agent made some of them, so each row says who.
pub(crate) fn diff(id: &'static str, mixed: bool) -> AnyElement {
    let who = |row: DiffRow, who: &'static str| if mixed { row.by(who) } else { row };
    let new = |v: &str| DiffCell::Set(text(v));
    DiffTable::new(id, columns())
        .row(who(updated("5001", "Asha Rao", edit("paid", "shipped"), edit("58.20", "60.00")), "RaviBot"))
        .row(who(updated("5003", "Chen Wei", edit("held", "packed"), edit("313.60", "320.00")), "RaviBot"))
        .row(who(updated("5006", "Gita Sen", edit("paid", "shipped"), edit("140.50", "150.00")), "You"))
        .row(who(DiffRow::new(DiffKind::Insert, vec![DiffCell::Default, new("Lia Moss"), new("new"), new("22.00")]), "You"))
        .row(who(deleted("5002", "Ben Ito", "paid", "91.00"), "You"))
        .row(who(deleted("5005", "Eli Noor", "refunded", "18.90"), "You"))
        .on_undo(|_, _, _| {})
        .on_cell(|_, _, _, _| {})
        .into_any_element()
}

/// The write card for one table_edit call.
fn card(id: &'static str, changes: &'static str, blocked: bool) -> AnyElement {
    let table = DiffTable::new(changes, columns())
        .row(updated("5001", "Asha Rao", edit("paid", "shipped"), edit("58.20", "60.00")))
        .row(updated("5003", "Chen Wei", edit("held", "packed"), edit("313.60", "320.00")))
        .row(deleted("5005", "Eli Noor", "refunded", "18.90"));
    let card = WriteCard::new(id, "RaviBot wants to change 3 rows of public.orders on orders (Production)")
        .changes(table)
        .reason("The two paid orders shipped on Friday, and 5005 was entered twice")
        .on_answer(|_, _, _| {});
    let card = if blocked { card.blocked("Your changes here are not committed. It can be allowed once you Commit or Roll back.") } else { card };
    div().w_full().p_2().child(card).into_any_element()
}

/// One state: its title and its frame.
pub(crate) fn frame(id: &'static str, title: &'static str, parts: Vec<AnyElement>, cx: &App) -> AnyElement {
    let body = v_flex().w_full().border_1().border_color(cx.theme().border).children(parts);
    // Each state is a scope of its own: nothing in one clashes with another.
    v_flex().id(id).w_full().child(SectionHeader::new(part(id, "title", 0), title)).child(body).into_any_element()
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
                .line("3 edits and 1 insert commit with them.")
                .confirm("Commit", AppIcon::Warning)
                .cancel("Keep editing")
                .open(true),
        )
        .into_any_element()
}

/// The question on leaving edit mode with changes open.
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
                .child(Button::new("ef-leave-rollback").outline().label("Roll back"))
                .child(Button::new("ef-leave-keep").outline().label("Keep editing"))
                .child(Button::new("ef-leave-commit").danger().label("Commit")),
        )
        .into_any_element()
}

fn render(_: &mut Window, cx: &mut App) -> AnyElement {
    let open = |id, title, state, seconds, view: &'static [Line]| {
        frame(id, title, vec![strip(id, state, TABLE, false, cx), open_line(id, seconds, cx), rows(id, view, cx)], cx)
    };
    // One column, in the order one meets the states.
    let column = v_flex()
        .w(px(900.))
        .flex_none()
        .gap_3()
        .child(open("ef-s1", "Six changes run, not committed", State::Waiting, 272, WAITING))
        .child(open("ef-sending", "One on its way", State::Sending, 299, SENDING))
        .child(frame("ef-last", "The last minute before the idle rollback", vec![strip("ef-last", State::Waiting, TABLE, false, cx), open_line("ef-last", 48, cx)], cx))
        .child(frame(
            "ef-refused",
            "Refused: everything rolled back, what you typed kept",
            vec![
                strip("ef-refused", State::Kept, TABLE, false, cx),
                band(
                    "ef-refused-band",
                    Tone::Danger,
                    "Rolled back: nothing in this table is changed. Row 5003, total was refused. Your changes are kept here, not run.",
                    Some("ERROR: new row for relation \"orders\" violates check constraint \"orders_total_check\""),
                    cx,
                ),
                rows("ef-refused", REFUSED, cx),
            ],
            cx,
        ))
        .child(frame(
            "ef-idled",
            "Rolled back after 5 minutes without activity",
            vec![
                strip("ef-idled", State::Kept, TABLE, false, cx),
                band("ef-idled-band", Tone::Warning, "Rolled back after 5 minutes without activity. Your changes are kept here, not run.", None, cx),
                rows("ef-idled", IDLED, cx),
            ],
            cx,
        ))
        .child(frame(
            "ef-unknown",
            "COMMIT's reply was lost",
            vec![
                strip("ef-unknown", State::Kept, TABLE, false, cx),
                band("ef-unknown-band", Tone::Warning, "The connection dropped during COMMIT. It may or may not have committed.", Some("Check the data before you run these again."), cx),
            ],
            cx,
        ))
        .child(frame(
            "ef-lock",
            "Someone else holds the row",
            vec![
                strip("ef-lock", State::Sending, TABLE, false, cx),
                Band::sub_header("ef-lock-band")
                    .tone(Tone::Warning)
                    .child(
                        h_flex()
                            .w_full()
                            .px_1()
                            .py_1()
                            .gap_3()
                            .text_xs()
                            .items_center()
                            .justify_between()
                            .child("Waiting for a lock held by another session.")
                            .child(Button::new("ef-lock-stop").outline().xsmall().label("Stop and roll back")),
                    )
                    .into_any_element(),
            ],
            cx,
        ))
        .child(frame("ef-card", "An agent asks to write (no Always allow)", vec![strip("ef-card", State::Quiet, TABLE, false, cx), card("ef-write", "ef-write-changes", false)], cx))
        .child(frame(
            "ef-card-off",
            "You edit while its card waits",
            vec![strip("ef-card-off", State::Waiting, TABLE, false, cx), card("ef-write-off", "ef-write-off-changes", true)],
            cx,
        ))
        .child(frame(
            "ef-held",
            "Your transaction is open: the agent waits",
            vec![
                strip("ef-held", State::Held, TABLE, false, cx),
                open_line("ef-held", 251, cx),
                call("ef-held-call", "RaviBot waits to edit 2 cells", MarkKind::Waiting, "Waiting for your Commit or Roll back", "The two paid orders shipped on Friday", cx),
            ],
            cx,
        ))
        .child(frame(
            "ef-agent",
            "An agent's changes, then yours on top: you end the transaction",
            vec![
                strip("ef-agent", State::Mixed, TABLE, false, cx),
                open_line("ef-agent", 263, cx),
                call("ef-agent-call", "RaviBot edited 4 cells", MarkKind::Uncommitted, "Not committed", "The two paid orders shipped on Friday", cx),
                rows("ef-agent", AGENT_AND_YOU, cx),
            ],
            cx,
        ))
        .child(frame(
            "ef-agent-done",
            "An agent's changes, committed by the agent",
            vec![
                strip("ef-agent-done", State::Quiet, TABLE, false, cx),
                call("ef-agent-done-call", "RaviBot committed 4 cells", MarkKind::Committed, "Committed", "The two paid orders shipped on Friday", cx),
                rows("ef-agent-done", AGENT_COMMITTED, cx),
            ],
            cx,
        ))
        .child(frame(
            "ef-agent-failed",
            "An agent's edit fails: only its own transaction rolls back",
            vec![
                strip("ef-agent-failed", State::Quiet, TABLE, false, cx),
                call("ef-agent-failed-call", "RaviBot’s edit failed; rolled back", MarkKind::RolledBack, "Rolled back", "Round the totals the carrier sent", cx),
                band("ef-agent-failed-band", Tone::Danger, "Row 5003, total was refused. Nothing of yours was in the transaction.", Some("ERROR: numeric field overflow"), cx),
            ],
            cx,
        ))
        .child(frame("ef-select", "Rows selected, nothing deleted", vec![strip("ef-select", State::Selecting, TABLE, false, cx), rows("ef-select", SELECTING, cx)], cx))
        .child(frame("ef-diff", "The changes as the diff table", vec![strip("ef-diff", State::Waiting, DIFF, false, cx), diff("ef-diff-table", false)], cx))
        .child(frame("ef-diff-mixed", "The diff table with an agent's", vec![strip("ef-diff-mixed", State::Mixed, DIFF, false, cx), diff("ef-mixed-table", true)], cx))
        .child(frame("ef-guard-frame", "Commit with a delete: asked once", vec![guard(cx)], cx))
        .child(frame("ef-busy", "While it commits", vec![strip("ef-busy", State::Committing, TABLE, false, cx), rows("ef-busy", QUIET, cx)], cx))
        .child(frame("ef-after", "After the commit", vec![strip("ef-after", State::Quiet, TABLE, false, cx), rows("ef-after", COMMITTED, cx)], cx))
        .child(frame("ef-quiet", "Nothing open", vec![strip("ef-quiet", State::Quiet, TABLE, false, cx), rows("ef-quiet", QUIET, cx)], cx))
        .child(v_flex().w_full().child(SectionHeader::new("ef-leave", "Done with changes open")).child(leave_question(cx)));
    v_flex()
        .id(EDIT_FLOW.root)
        .w_full()
        .p_3()
        .child(column)
        .test_support()
        .into_any_element()
}
