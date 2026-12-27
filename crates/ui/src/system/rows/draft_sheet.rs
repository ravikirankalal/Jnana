//! DraftSheet: a definition edited like a grid (board `edit-schema`, phase
//! 35): one line for each part (a column, a key, the table itself), one cell
//! for each thing that can be said about it. Everything is a cell: a name, a
//! type, a tick, a table pointed to. What is changed here is a draft, not yet
//! sent, so it has the grid's look for "typed and not run": a changed cell and
//! an added line are dashed, a dropped line stays, struck through, and each
//! says in its margin what will happen to it. Only the lines in view are
//! built. It takes the height its lines need, scrolls when there is less, and
//! its last line offers more.
//!
//! Not here: what the changes run as (`ChangePlan`), the values offered under
//! an open cell (`PickList`), the open field itself (given, in an `OpenCell`),
//! rows of data (the query crate's grid), and what the keys do (the screen).

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, ScrollStrategy, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, UniformListScrollHandle, Window, div, prelude::FluentBuilder as _, relative, rems,
    uniform_list,
};

use crate::system::{DiffKind, EditLook, IconButton, words};
use crate::{Accent, AppIcon};

/// A line's height and the margins' widths, in rem.
const ROW: f32 = 1.7333;
const MARGIN: f32 = 1.9;
const UNDO: f32 = 1.9;

/// How long the values under a heading are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftWidth {
    /// One mark.
    Mark,
    /// A tick, or a word or two.
    Short,
    /// A name, a type, a value.
    Word,
    /// Several names, or a condition.
    Phrase,
    /// Whatever room is left.
    Rest,
}

impl DraftWidth {
    fn rem(self) -> f32 {
        match self {
            DraftWidth::Mark => 2.8,
            DraftWidth::Short => 4.6,
            DraftWidth::Word => 8.2,
            DraftWidth::Phrase => 12.,
            DraftWidth::Rest => 6.,
        }
    }
}

#[derive(Clone)]
enum Value {
    Words(SharedString),
    /// An expression, in the code face.
    Code(SharedString),
    /// The database fills it, or nothing is said: muted.
    Quiet(SharedString),
    Tick(bool),
    /// Part of the primary key.
    Key(bool),
    /// A table and column pointed to.
    Target(SharedString),
}

/// One thing said about a line.
#[derive(Clone)]
pub struct DraftCell {
    value: Value,
    was: Option<SharedString>,
    refused: bool,
    wrong: Option<SharedString>,
}

impl DraftCell {
    fn of(value: Value) -> Self {
        Self { value, was: None, refused: false, wrong: None }
    }

    /// A name, a type, a comment.
    pub fn text(value: impl Into<SharedString>) -> Self {
        Self::of(Value::Words(value.into()))
    }

    /// An expression as the server gets it ("now()", "'new'").
    pub fn code(value: impl Into<SharedString>) -> Self {
        Self::of(Value::Code(value.into()))
    }

    /// Words of Jnana's in place of a value ("identity", "Name the table").
    pub fn quiet(words: impl Into<SharedString>) -> Self {
        Self::of(Value::Quiet(words.into()))
    }

    pub fn empty() -> Self {
        Self::text("")
    }

    pub fn tick(on: bool) -> Self {
        Self::of(Value::Tick(on))
    }

    /// Whether the line is part of the primary key.
    pub fn key(on: bool) -> Self {
        Self::of(Value::Key(on))
    }

    /// The column a foreign key points to ("customers.id").
    pub fn target(column: impl Into<SharedString>) -> Self {
        Self::of(Value::Target(column.into()))
    }

    /// Changed in the draft: what the server still has, "" for nothing.
    pub fn was(mut self, old: impl Into<SharedString>) -> Self {
        self.was = Some(old.into());
        self
    }

    /// The server refused it.
    pub fn refused(mut self) -> Self {
        self.refused = true;
        self
    }

    /// What was typed here can't be kept, and why ("A column needs a name").
    pub fn wrong(mut self, why: impl Into<SharedString>) -> Self {
        self.wrong = Some(why.into());
        self
    }

    fn shown(&self) -> SharedString {
        match &self.value {
            Value::Words(v) | Value::Code(v) | Value::Quiet(v) | Value::Target(v) => v.clone(),
            Value::Tick(true) | Value::Key(true) => "yes".into(),
            Value::Tick(false) | Value::Key(false) => "no".into(),
        }
    }

    /// "Type: numeric(12,2), was numeric(10,2)".
    fn said(&self, heading: &str) -> String {
        let named = |v: &str| if v.is_empty() { "empty".to_string() } else { v.to_string() };
        let mut said = format!("{heading}: {}", named(&self.shown()));
        if let Some(was) = &self.was {
            said.push_str(&format!(", was {}", named(was)));
        }
        if self.refused {
            said.push_str(", refused by the server");
        }
        if let Some(why) = &self.wrong {
            said.push_str(&format!(". {why}"));
        }
        said
    }
}

/// One part of the definition.
#[derive(Clone)]
pub struct DraftRow {
    cells: Vec<DraftCell>,
    kind: Option<DiffKind>,
    refused: bool,
}

impl DraftRow {
    /// `cells`: one for each heading of the sheet.
    pub fn new(cells: Vec<DraftCell>) -> Self {
        Self { cells, kind: None, refused: false }
    }

    /// Not in the table yet.
    pub fn added(mut self) -> Self {
        self.kind = Some(DiffKind::Insert);
        self
    }

    /// Some of its cells are changed ([`DraftCell::was`]).
    pub fn changed(mut self) -> Self {
        self.kind = Some(DiffKind::Edit);
        self
    }

    /// Marked to be dropped; it stays until it is.
    pub fn dropped(mut self) -> Self {
        self.kind = Some(DiffKind::Delete);
        self
    }

    /// The server refused the statement that makes it.
    pub fn refused(mut self) -> Self {
        self.refused = true;
        self
    }
}

type Draws = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;
type OnCell = Rc<dyn Fn(usize, usize, usize, &mut Window, &mut App)>;
type OnRow = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// What a drawn line needs of its sheet.
#[derive(Clone)]
struct Lines {
    id: SharedString,
    headings: Rc<Vec<(SharedString, DraftWidth)>>,
    rows: Rc<Vec<DraftRow>>,
    numbered: bool,
    selected: Option<(usize, usize)>,
    open: Option<(usize, usize, Draws)>,
    beneath: Option<Draws>,
    on_cell: Option<OnCell>,
    on_undo: Option<OnRow>,
}

#[derive(IntoElement)]
pub struct DraftSheet {
    lines: Lines,
    adds: Vec<SharedString>,
    on_add: Option<OnRow>,
}

impl DraftSheet {
    /// Parts: `{id}-row-{n}`, `{id}-cell-{n}-{c}`, `{id}-undo-{n}`,
    /// `{id}-add-{n}`.
    pub fn new(id: impl Into<SharedString>, headings: Vec<(&'static str, DraftWidth)>, rows: Vec<DraftRow>) -> Self {
        let headings = headings.into_iter().map(|(words, width)| (words.into(), width)).collect();
        Self {
            lines: Lines {
                id: id.into(),
                headings: Rc::new(headings),
                rows: Rc::new(rows),
                numbered: false,
                selected: None,
                open: None,
                beneath: None,
                on_cell: None,
                on_undo: None,
            },
            adds: Vec::new(),
            on_add: None,
        }
    }

    /// The lines stand in an order that means something (columns).
    pub fn numbered(mut self) -> Self {
        self.lines.numbered = true;
        self
    }

    /// The cell the keyboard is on: its line and heading.
    pub fn selected(mut self, row: usize, cell: usize) -> Self {
        self.lines.selected = Some((row, cell));
        self
    }

    /// The cell being typed into, drawn by `field` (an `OpenCell`).
    pub fn open(mut self, row: usize, cell: usize, field: impl Fn(&mut Window, &mut App) -> AnyElement + 'static) -> Self {
        self.lines.open = Some((row, cell, Rc::new(field)));
        self
    }

    /// What is offered under the open cell (a `PickList`).
    pub fn beneath(mut self, list: impl Fn(&mut Window, &mut App) -> AnyElement + 'static) -> Self {
        self.lines.beneath = Some(Rc::new(list));
        self
    }

    /// The last line offers another part ("New column"), or parts of several
    /// kinds.
    pub fn add(mut self, label: impl Into<SharedString>) -> Self {
        self.adds.push(label.into());
        self
    }

    /// A cell was pressed: its line, its heading and how many times.
    pub fn on_cell(mut self, handler: impl Fn(usize, usize, usize, &mut Window, &mut App) + 'static) -> Self {
        self.lines.on_cell = Some(Rc::new(handler));
        self
    }

    /// Takes back everything changed in a line.
    pub fn on_undo(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.lines.on_undo = Some(Rc::new(handler));
        self
    }

    /// One of the [`Self::add`]s was pressed, told its place among them.
    pub fn on_add(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_add = Some(Rc::new(handler));
        self
    }
}

/// A cell's or a heading's box.
fn boxed(width: DraftWidth) -> gpui_kit::Div {
    let cell = h_flex().relative().h_full().px_2().items_center();
    match width {
        DraftWidth::Rest => cell.flex_1().min_w(rems(width.rem())),
        _ => cell.flex_none().w(rems(width.rem())),
    }
}

fn value(cell: &DraftCell, struck: bool, cx: &App) -> gpui_kit::Div {
    let theme = cx.theme();
    let text = |v: &SharedString| div().min_w_0().truncate().when(struck, |d| d.line_through()).child(words(v.clone()).id("value"));
    let mark = |on: bool, icon: AppIcon, ink| div().when(on, |d| d.text_color(ink).child(Icon::new(icon).xsmall()));
    let hue = |hue| if struck { theme.muted_foreground } else { hue };
    match &cell.value {
        Value::Words(v) => text(v),
        Value::Code(v) => text(v).font_family(theme.mono_font_family.clone()),
        Value::Quiet(v) => text(v).text_color(theme.muted_foreground),
        Value::Tick(on) => mark(*on, AppIcon::Allowed, hue(theme.foreground)),
        Value::Key(on) => mark(*on, AppIcon::PrimaryKey, hue(Accent::TabTable.color(cx))),
        Value::Target(v) if v.is_empty() => div(),
        Value::Target(v) => h_flex()
            .min_w_0()
            .gap_1()
            .items_center()
            .child(div().flex_none().text_color(hue(Accent::ForeignKey.color(cx))).child(Icon::new(AppIcon::Follow).xsmall()))
            .child(text(v)),
    }
}

impl Lines {
    /// The line's margin: what will happen to it, else its number.
    fn margin(&self, ix: usize, row: &DraftRow, cx: &App) -> gpui_kit::Div {
        let margin = h_flex().flex_none().w(rems(MARGIN)).justify_center();
        match row.kind {
            _ if row.refused => margin.text_color(cx.theme().danger).child(Icon::new(AppIcon::Error).xsmall()),
            Some(kind) => {
                let (icon, tone, _) = kind.mark();
                margin.text_color(tone.fg(cx)).child(Icon::new(icon).xsmall())
            }
            None => margin.text_color(cx.theme().muted_foreground).children(self.numbered.then(|| (ix + 1).to_string())),
        }
    }

    fn cell(&self, ix: usize, at: usize, row: &DraftRow, window: &mut Window, cx: &mut App) -> AnyElement {
        let (heading, width) = &self.headings[at];
        let cell = &row.cells[at];
        let struck = row.kind == Some(DiffKind::Delete);
        let selected = self.selected == Some((ix, at));
        let open = self.open.as_ref().filter(|(r, c, _)| (*r, *c) == (ix, at)).map(|(_, _, field)| field(window, cx));
        let beneath = self.beneath.as_ref().filter(|_| open.is_some()).map(|list| list(window, cx));
        let look = if cell.refused {
            Some(EditLook::Refused)
        } else {
            // An added or a dropped line has its look as a whole.
            (cell.was.is_some() && row.kind == Some(DiffKind::Edit)).then_some(EditLook::NotRun)
        };
        let (on_cell, tip) = (self.on_cell.clone(), cell.wrong.clone().unwrap_or_else(|| cell.shown()));
        let has_tip = cell.wrong.is_some() || (!matches!(cell.value, Value::Tick(_) | Value::Key(_)) && !tip.is_empty());
        let theme = cx.theme();
        let wrong = cell.wrong.is_some().then(|| div().flex_none().ml_auto().pl_1().text_color(theme.danger).child(Icon::new(AppIcon::Error).xsmall()));
        boxed(*width)
            .id(SharedString::from(format!("{}-cell-{ix}-{at}", self.id)))
            .test_support()
            .role(Role::Cell)
            .aria_label(cell.said(heading))
            .aria_selected(selected)
            // The screen holds the keyboard; a screen reader is told the cell.
            .when(selected && open.is_none(), |c| c.aria_active_descendant())
            .when_some(on_cell, |c, on_cell| c.cursor_pointer().on_click(move |event, window, cx| on_cell(ix, at, event.click_count(), window, cx)))
            .when(has_tip && open.is_none(),|c| c.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)))
            .children(look.and_then(|look| look.wash(cx)))
            .when(selected, |c| c.child(div().absolute().inset_0().bg(theme.tokens.table_active).border_1().border_color(theme.table_active_border)))
            .child(value(cell, struck, cx).when(open.is_some(), |v| v.invisible()))
            .children(wrong)
            .children(open.map(|field| div().absolute().inset_0().child(field)))
            .children(beneath.map(|list| div().absolute().left_0().top(relative(1.)).child(list)))
            .into_any_element()
    }

    fn line(&self, ix: usize, window: &mut Window, cx: &mut App) -> AnyElement {
        let row = &self.rows[ix];
        let verb = row.kind.map(|kind| match kind {
            DiffKind::Insert => "To be added. ",
            DiffKind::Edit => "To be changed. ",
            DiffKind::Delete => "To be dropped. ",
        });
        let refused = if row.refused { "Refused by the server. " } else { "" };
        let said = self.headings.iter().zip(&row.cells).map(|((heading, _), cell)| cell.said(heading)).collect::<Vec<_>>().join("; ");
        let look = match row.kind {
            _ if row.refused => Some(EditLook::Refused),
            Some(DiffKind::Insert) => Some(EditLook::NotRun),
            Some(DiffKind::Delete) => Some(EditLook::DeleteKept),
            _ => None,
        };
        let cells: Vec<AnyElement> = (0..self.headings.len().min(row.cells.len())).map(|at| self.cell(ix, at, row, window, cx)).collect();
        let undo = self.on_undo.clone().map(|on_undo| {
            h_flex().flex_none().w(rems(UNDO)).justify_center().when(row.kind.is_some(), |d| {
                d.child(
                    IconButton::new(SharedString::from(format!("{}-undo-{ix}", self.id)), AppIcon::Reset, "Undo this change")
                        .on_click(move |_, window, cx| on_undo(ix, window, cx)),
                )
            })
        });
        h_flex()
            .id(SharedString::from(format!("{}-row-{ix}", self.id)))
            .test_support()
            .role(Role::Row)
            .aria_label(format!("{refused}{}{said}", verb.unwrap_or_default()))
            .relative()
            .w_full()
            .h(rems(ROW))
            .border_b_1()
            .border_color(cx.theme().table_row_border)
            .children(look.and_then(|look| look.wash(cx)))
            .when_some(look.and_then(|look| look.ink(cx)).filter(|_| !row.refused), |line, ink| line.text_color(ink))
            .child(self.margin(ix, row, cx))
            .children(cells)
            .children(undo)
            .into_any_element()
    }
}

impl RenderOnce for DraftSheet {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let lines = self.lines;
        let (id, count, undoes) = (lines.id.clone(), lines.rows.len(), lines.on_undo.is_some());
        // A selection that moved comes into view; scrolling away from it is
        // the user's.
        let view = window.use_keyed_state(SharedString::from(format!("{id}-view")), cx, |_, _| (UniformListScrollHandle::new(), None));
        let (scroll, was) = view.read(cx).clone();
        if lines.selected != was {
            if let Some((row, _)) = lines.selected {
                scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            }
            view.update(cx, |view, _| view.1 = lines.selected);
        }
        let theme = cx.theme();
        let least = MARGIN + lines.headings.iter().map(|(_, width)| width.rem()).sum::<f32>() + if undoes { UNDO } else { 0. };
        let header = h_flex()
            .flex_none()
            .w_full()
            .h(rems(ROW))
            .bg(theme.table_head)
            .text_color(theme.table_head_foreground)
            .border_b_1()
            .border_color(theme.border)
            .child(div().flex_none().w(rems(MARGIN)))
            .children(lines.headings.iter().enumerate().map(|(at, (heading, width))| {
                boxed(*width).child(div().min_w_0().truncate().child(words(heading.clone()).id(SharedString::from(format!("{id}-head-{at}")))))
            }))
            .children(undoes.then(|| div().flex_none().w(rems(UNDO))));
        let on_add = self.on_add;
        let adds = (!self.adds.is_empty()).then(|| {
            h_flex()
                .flex_none()
                .w_full()
                .h(rems(ROW))
                .items_center()
                .child(h_flex().flex_none().w(rems(MARGIN)).justify_center().text_color(theme.muted_foreground).child(Icon::new(AppIcon::Add).xsmall()))
                .children(self.adds.into_iter().enumerate().map(|(n, label)| {
                    let on_add = on_add.clone();
                    Button::new(SharedString::from(format!("{id}-add-{n}"))).ghost().xsmall().label(label).on_click(move |_, window, cx| {
                        if let Some(on_add) = &on_add {
                            on_add(n, window, cx);
                        }
                    })
                }))
        });
        let list = (count > 0).then(|| {
            uniform_list(SharedString::from(format!("{id}-rows")), count, move |range, window, cx| {
                range.map(|ix| lines.line(ix, window, cx)).collect::<Vec<_>>()
            })
            .track_scroll(&scroll)
            .w_full()
            .h(rems(ROW * count as f32))
            .min_h_0()
        });
        div()
            .id(id)
            .test_support()
            .flex()
            .flex_col()
            .w_full()
            .min_h_0()
            .overflow_x_scroll()
            .text_xs()
            .child(v_flex().w_full().min_h_0().min_w(rems(least)).child(header).children(list).children(adds))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{TestAppContext, px};

    use super::*;
    use crate::system::{OpenCell, PickList, harness};

    fn headings() -> Vec<(&'static str, DraftWidth)> {
        vec![("Column", DraftWidth::Word), ("Type", DraftWidth::Word), ("Not null", DraftWidth::Short), ("Comment", DraftWidth::Rest)]
    }

    fn row(name: &'static str, kind: DraftCell) -> DraftRow {
        DraftRow::new(vec![DraftCell::text(name), kind, DraftCell::tick(name == "id"), DraftCell::empty()])
    }

    /// Each line says in words what will happen to it and what it was; only a
    /// changed one can be taken back.
    #[gpui_kit::test]
    fn a_line_says_what_will_happen_to_it(cx: &mut TestAppContext) {
        let undone = Rc::new(RefCell::new(Vec::new()));
        let seen = undone.clone();
        let window = harness::mount_sized(cx, 700., 300., move |_, _| {
            let seen = seen.clone();
            let rows = vec![
                row("id", DraftCell::text("bigint")),
                row("total", DraftCell::text("numeric(12,2)").was("numeric(10,2)")).changed(),
                row("legacy_ref", DraftCell::text("text")).dropped(),
                row("gift_note", DraftCell::text("text")).added(),
                row("paid_by", DraftCell::text("bigint").refused()).added().refused(),
            ];
            DraftSheet::new("cols", headings(), rows).numbered().on_undo(move |ix, _, _| seen.borrow_mut().push(ix)).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let said = |ix: usize| window.find(SharedString::from(format!("cols-row-{ix}"))).label().unwrap_or_default().to_string();
            assert_eq!(said(0), "Column: id; Type: bigint; Not null: yes; Comment: empty");
            assert_eq!(said(1), "To be changed. Column: total; Type: numeric(12,2), was numeric(10,2); Not null: no; Comment: empty");
            assert!(said(2).starts_with("To be dropped. Column: legacy_ref"));
            assert!(said(3).starts_with("To be added. "));
            assert!(said(4).starts_with("Refused by the server. To be added. "));
            assert!(window.try_find("cols-undo-0").is_none() && window.try_find("cols-undo-2").is_some());
        });
        harness::act(cx, window, |window, cx| window.click("cols-undo-2", cx));
        assert_eq!(*undone.borrow(), [2]);
    }

    /// Two hundred lines take the room there is, build only those in view and
    /// keep the last line, which offers another, in sight.
    #[gpui_kit::test]
    fn a_long_sheet_scrolls_and_still_offers_another_line(cx: &mut TestAppContext) {
        let pressed = Rc::new(RefCell::new(Vec::new()));
        let seen = pressed.clone();
        let window = harness::mount_sized(cx, 700., 300., move |_, _| {
            let (cells, adds) = (seen.clone(), seen.clone());
            let rows = (0..200).map(|n| DraftRow::new(vec![DraftCell::text(format!("c{n}")), DraftCell::text("text"), DraftCell::tick(false), DraftCell::empty()]));
            let sheet = DraftSheet::new("cols", headings(), rows.collect())
                .add("New column")
                .on_cell(move |row, cell, _, _, _| cells.borrow_mut().push((row, cell)))
                .on_add(move |n, _, _| adds.borrow_mut().push((999, n)));
            v_flex().size_full().child(sheet).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert!(window.try_find("cols-row-5").is_some() && window.try_find("cols-row-150").is_none());
            assert!(window.find("cols-add-0").bounds().bottom() <= px(300.));
        });
        harness::act(cx, window, |window, cx| window.click("cols-cell-3-1", cx));
        harness::act(cx, window, |window, cx| window.click("cols-add-0", cx));
        assert_eq!(*pressed.borrow(), [(3, 1), (999, 0)]);
    }

    /// A selection that moves out of view is brought back into it, and a cell
    /// says what is wrong with it.
    #[gpui_kit::test]
    fn the_selected_line_comes_into_view(cx: &mut TestAppContext) {
        let at = Rc::new(RefCell::new(0));
        let shown = at.clone();
        let window = harness::mount_sized(cx, 700., 300., move |_, _| {
            let rows = (0..200).map(|n| DraftRow::new(vec![DraftCell::text(format!("c{n}")).wrong("In use"), DraftCell::text("text"), DraftCell::tick(false), DraftCell::empty()]));
            let sheet = DraftSheet::new("cols", headings(), rows.collect()).selected(*shown.borrow(), 0);
            v_flex().size_full().child(sheet).into_any_element()
        });
        harness::look(cx, window, |window, _| assert_eq!(window.find("cols-cell-0-0").label(), Some("Column: c0. In use")));
        *at.borrow_mut() = 150;
        harness::look(cx, window, |_, _| {});
        harness::look(cx, window, |window, _| assert!(window.try_find("cols-row-150").is_some() && window.try_find("cols-row-0").is_none()));
    }

    /// The open cell is where the cell was, and what it offers is under it.
    #[gpui_kit::test]
    fn the_field_and_what_it_offers_stand_at_their_cell(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 700., 300., |_, _| {
            DraftSheet::new("cols", headings(), vec![row("id", DraftCell::text("bigint")), row("note", DraftCell::text("te"))])
                .selected(1, 1)
                .open(1, 1, |_, _| OpenCell::new("open", "te").into_any_element())
                .beneath(|_, _| PickList::new("types").item("text", "").into_any_element())
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let bounds = |id: &'static str| window.find(id).bounds();
            assert_eq!(bounds("open").origin, bounds("cols-cell-1-1").origin);
            assert!(bounds("types").top() >= bounds("open").bottom() - px(1.));
        });
    }
}
