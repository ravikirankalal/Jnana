//! DraftSheet: a definition edited like a grid (board `edit-schema`, phase
//! 35): one line for each part (a column, a key, the table itself), one cell
//! for each thing that can be said about it. Everything is a cell: a name, a
//! type, a tick, a table pointed to. What is changed here is a draft, not yet
//! sent, so it has the grid's look for "typed and not run": a changed cell and
//! an added line are dashed, a dropped line stays, struck through, and each
//! says in its margin what will happen to it. Only the lines in view are
//! built, and the one typed into: its field lives on out of view, and typing
//! brings it back. It takes the height its lines need, scrolls when there is
//! less, and its last line offers more. Where the order can be changed, lines
//! are dragged by their margin, which shows so under the pointer. What can be
//! done with a line stands at its end while the pointer or the selection is on
//! it, and in its menu.
//!
//! Not here: what the changes run as (`ChangePlan`), the values offered under
//! an open cell (`PickList`), the open field itself (given, in an `OpenCell`),
//! several sheets with columns as wide as what they hold (`DraftStack`), the
//! name over them (`DraftTitle`), rows of data (the query crate's grid), and
//! what the keys do (the screen).

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, Context, DragMoveEvent, EmptyView, Entity, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton,
    ParentElement as _, Pixels, Point, Render, RenderOnce, Role, ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, UniformListDecoration, UniformListScrollHandle, Window, div, prelude::FluentBuilder as _, px, rems, uniform_list,
};

use crate::system::{DiffKind, EditLook, IconButton, TabDropMark, words, words_width};
use crate::{Accent, AppIcon};

/// A line's height (the grid's 22 px), the margin's width and a button's at a
/// line's end, in rem.
const ROW: f32 = 1.4667;
const MARGIN: f32 = 1.9;
const BUTTON: f32 = 1.75;
/// Around a cell's words, and what a mark beside them takes, in rem.
const PADDING: f32 = 1.2;
const BESIDE: f32 = 1.2;
/// A letter of the code face at the sheet's size, in rem.
const CODE_LETTER: f32 = 0.47;
/// What a heading can be dragged to, in rem.
const NARROWEST: f32 = 3.;
const WIDEST: f32 = 60.;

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

    /// The least and the most it takes where it follows what it holds; `None`
    /// for one that holds marks, which are all as wide.
    fn limits(self) -> Option<(f32, f32)> {
        match self {
            DraftWidth::Mark | DraftWidth::Short => None,
            DraftWidth::Word => Some((6., 20.)),
            DraftWidth::Phrase => Some((9., 26.)),
            DraftWidth::Rest => Some((8., 30.)),
        }
    }
}

/// How wide the user made a sheet's columns. The screen keeps it, so they
/// stay while another tab is in front; it says nothing else.
#[derive(Clone, Default)]
pub struct DraftWidths(Rc<RefCell<Vec<Option<f32>>>>);

impl DraftWidths {
    fn of(&self, at: usize) -> Option<f32> {
        self.0.borrow().get(at).copied().flatten()
    }

    fn set(&self, at: usize, width: Option<f32>) {
        let mut widths = self.0.borrow_mut();
        if widths.len() <= at {
            widths.resize(at + 1, None);
        }
        widths[at] = width.map(|width| width.clamp(NARROWEST, WIDEST));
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
    fails: Option<SharedString>,
}

impl DraftCell {
    fn of(value: Value) -> Self {
        Self { value, was: None, refused: false, wrong: None, fails: None }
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

    /// Kept, and known to be refused when it runs: a sentence that says so and
    /// why ("212 rows have no note, so this will be refused."). Only for that:
    /// what a change costs is said with its statement.
    pub fn will_be_refused(mut self, why: impl Into<SharedString>) -> Self {
        self.fails = Some(why.into());
        self
    }

    /// Whether the draft has it otherwise than the server.
    pub(crate) fn is_changed(&self) -> bool {
        self.was.is_some()
    }

    /// Whether it is Jnana's words in place of a value.
    pub(crate) fn is_quiet(&self) -> bool {
        matches!(self.value, Value::Quiet(_))
    }

    /// What it takes to show it whole, in rem, without the marks' own width.
    fn needs(&self, window: &mut Window, cx: &App) -> f32 {
        let shown = self.shown();
        let words = match &self.value {
            Value::Code(v) => v.chars().count() as f32 * CODE_LETTER,
            _ => words_width(&shown, window, cx) / window.rem_size(),
        };
        let icon = if matches!(&self.value, Value::Target(v) if !v.is_empty()) { BESIDE } else { 0. };
        let mark = if self.wrong.is_some() || self.fails.is_some() { BESIDE } else { 0. };
        words + PADDING + icon + mark
    }

    pub(crate) fn shown(&self) -> SharedString {
        match &self.value {
            Value::Words(v) | Value::Code(v) | Value::Quiet(v) | Value::Target(v) => v.clone(),
            Value::Tick(true) | Value::Key(true) => "yes".into(),
            Value::Tick(false) | Value::Key(false) => "no".into(),
        }
    }

    /// "Type: numeric(12,2), was numeric(10,2)".
    pub(crate) fn said(&self, heading: &str) -> String {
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
        if let Some(why) = &self.fails {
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
type OnMove = Rc<dyn Fn(usize, usize, &mut Window, &mut App)>;
type Menu = Rc<dyn Fn(usize, PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;

/// A heading's edge on its way to another width.
#[derive(Clone)]
struct DragEdge {
    sheet: SharedString,
    at: usize,
}

/// Where a sheet is scrolled to and what it was last shown with.
struct View {
    scroll: UniformListScrollHandle,
    selected: Option<(usize, usize)>,
    /// While a line is dragged: the line it would land before, or their count.
    gap: Option<usize>,
}

/// A line on its way to another place, and its ghost under the pointer.
#[derive(Clone)]
struct Dragged {
    sheet: SharedString,
    from: usize,
    name: SharedString,
}

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .id("draft-drag-ghost")
            .test_support()
            .role(Role::Label)
            .aria_label(format!("Moving {}", self.name))
            .px_2()
            .py_1()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .shadow_md()
            .text_xs()
            .text_color(theme.popover_foreground)
            .child(self.name.clone())
    }
}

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
    on_drop_line: Option<OnRow>,
    on_move: Option<OnMove>,
    menu: Option<Menu>,
    /// Each column's width in rem, where they follow what they hold.
    fitted: Option<Rc<Vec<f32>>>,
}

#[derive(IntoElement)]
pub struct DraftSheet {
    lines: Lines,
    widths: Option<DraftWidths>,
    adds: Vec<SharedString>,
    on_add: Option<OnRow>,
    also: Option<(SharedString, crate::system::OnClick)>,
}

impl DraftSheet {
    /// Parts: `{id}-row-{n}`, `{id}-cell-{n}-{c}`, `{id}-undo-{n}`,
    /// `{id}-drop-{n}`, `{id}-add-{n}`, `{id}-also`, `{id}-grip-{n}`,
    /// `{id}-edge-{c}`.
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
                on_drop_line: None,
                on_move: None,
                menu: None,
                fitted: None,
            },
            widths: None,
            adds: Vec::new(),
            on_add: None,
            also: None,
        }
    }

    /// The columns can be made wider and narrower by the edges of their
    /// headings, and `widths` remembers it; a double click goes back to what
    /// they hold. In a `DraftStack` only.
    pub fn keeps(mut self, widths: &DraftWidths) -> Self {
        self.widths = Some(widths.clone());
        self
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

    /// The cell being typed into, drawn by `field` (an `OpenCell`). It stays
    /// open, with the keyboard in it, while its line is scrolled out of view.
    pub fn open(mut self, row: usize, cell: usize, field: impl Fn(&mut Window, &mut App) -> AnyElement + 'static) -> Self {
        self.lines.open = Some((row, cell, Rc::new(field)));
        self
    }

    /// What is offered at the open cell (a `PickList`, which places itself),
    /// while that is in view.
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

    /// After those, something about the sheet itself ("Show 1 foreign key").
    pub fn also(mut self, label: impl Into<SharedString>, handler: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.also = Some((label.into(), Rc::new(handler)));
        self
    }

    /// Marks a line to be dropped: a button at its end, while the pointer or
    /// the selection is on it.
    pub fn on_drop_line(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.lines.on_drop_line = Some(Rc::new(handler));
        self
    }

    /// What a right click on a line offers. The cell under it is told too, as
    /// pressed no times.
    pub fn menu(mut self, items: impl Fn(usize, PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static) -> Self {
        self.lines.menu = Some(Rc::new(items));
        self
    }

    /// A cell was pressed: its line, its heading and how many times (none: its
    /// menu opens).
    pub fn on_cell(mut self, handler: impl Fn(usize, usize, usize, &mut Window, &mut App) + 'static) -> Self {
        self.lines.on_cell = Some(Rc::new(handler));
        self
    }

    /// Takes back everything changed in a line.
    pub fn on_undo(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.lines.on_undo = Some(Rc::new(handler));
        self
    }

    /// The lines can change places, by dragging one by its margin. Told the
    /// line and the place it has afterwards. A line to be dropped stays put.
    /// The screen has the keyboard, so it asks [`Self::moves`] of its keys.
    pub fn on_move(mut self, handler: impl Fn(usize, usize, &mut Window, &mut App) + 'static) -> Self {
        self.lines.on_move = Some(Rc::new(handler));
        self
    }

    /// Which way a key moves the selected line: ⌥⇧↑ up (`-1`), ⌥⇧↓ down (`1`).
    pub fn moves(event: &KeyDownEvent) -> Option<isize> {
        let (key, with) = (event.keystroke.key.as_str(), event.keystroke.modifiers);
        if !with.alt || !with.shift || with.control || with.platform {
            return None;
        }
        match key {
            "up" => Some(-1),
            "down" => Some(1),
            _ => None,
        }
    }

    /// One of the [`Self::add`]s was pressed, told its place among them.
    pub fn on_add(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_add = Some(Rc::new(handler));
        self
    }

    /// Makes each column as wide as the user made it, or as what it holds;
    /// gives the width of all of it, in rem.
    pub(crate) fn fit(&mut self, window: &mut Window, cx: &App) -> f32 {
        let (rows, widths) = (self.lines.rows.clone(), self.widths.clone());
        let fitted = self.lines.headings.iter().enumerate().map(|(at, (heading, width))| {
            if let Some(kept) = widths.as_ref().and_then(|widths| widths.of(at)) {
                return kept;
            }
            let Some((least, most)) = width.limits() else { return width.rem() };
            // The longest is measured, not all: two hundred lines stay cheap.
            let longest = rows.iter().filter_map(|row| row.cells.get(at)).max_by_key(|cell| cell.shown().chars().count());
            let heading = words_width(heading, window, cx) / window.rem_size() + PADDING;
            longest.map_or(0., |cell| cell.needs(window, cx)).max(heading).clamp(least, most)
        });
        self.lines.fitted = Some(Rc::new(fitted.collect()));
        self.lines.width()
    }

    /// Where the selected cell stands from the sheet's left edge, in rem, and
    /// which it is. Once fitted.
    pub(crate) fn selection(&self) -> Option<((usize, usize), f32, f32)> {
        let (row, at) = self.lines.selected?;
        let widths = self.lines.fitted.as_ref()?;
        let left = MARGIN + widths.iter().take(at).sum::<f32>();
        // The first is shown with its margin.
        Some(((row, at), if at == 0 { 0. } else { left }, left + widths.get(at)?))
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
        Value::Tick(on) => div()
            .flex()
            .flex_none()
            .size(rems(0.8667))
            .items_center()
            .justify_center()
            .rounded_sm()
            .border_1()
            .border_color(if *on { theme.muted_foreground } else { theme.input })
            .text_color(hue(theme.foreground))
            .children(on.then(|| Icon::new(AppIcon::Allowed).xsmall())),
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
    /// The box of a cell or of its heading.
    fn boxed(&self, at: usize) -> gpui_kit::Div {
        let cell = h_flex().relative().h_full().px_2().items_center();
        let class = self.headings[at].1;
        match &self.fitted {
            Some(widths) => cell.flex_none().w(rems(widths[at])),
            None if class == DraftWidth::Rest => cell.flex_1().min_w(rems(class.rem())),
            None => cell.flex_none().w(rems(class.rem())),
        }
    }

    /// What the buttons at a line's end take.
    fn end(&self) -> f32 {
        BUTTON * (usize::from(self.on_undo.is_some()) + usize::from(self.on_drop_line.is_some())) as f32
    }

    /// The least a line takes.
    fn width(&self) -> f32 {
        let cells: f32 = match &self.fitted {
            Some(widths) => widths.iter().sum(),
            None => self.headings.iter().map(|(_, width)| width.rem()).sum(),
        };
        MARGIN + cells + self.end()
    }

    /// Undo for a line with a change, Drop for one that can still go. An added
    /// line has only its undo, which is the same.
    fn buttons(&self, ix: usize, row: &DraftRow) -> Option<AnyElement> {
        if self.end() == 0. {
            return None;
        }
        let undo = self.on_undo.clone().filter(|_| row.kind.is_some()).map(|on_undo| {
            IconButton::new(SharedString::from(format!("{}-undo-{ix}", self.id)), AppIcon::Reset, "Undo this change")
                .on_click(move |_, window, cx| on_undo(ix, window, cx))
        });
        let goes = matches!(row.kind, None | Some(DiffKind::Edit));
        let drop = self.on_drop_line.clone().filter(|_| goes).map(|on_drop| {
            let button = IconButton::new(SharedString::from(format!("{}-drop-{ix}", self.id)), AppIcon::Delete, format!("Drop {}", self.name(row)))
                .on_click(move |_, window, cx| on_drop(ix, window, cx));
            // Beside the selection it stands still, for the eye to find.
            if self.selected.is_some_and(|(selected, _)| selected == ix) { button } else { button.reveal_on_hover(self.group(ix)) }
        });
        Some(h_flex().flex_none().w(rems(self.end())).px_1().gap_1().children(undo).children(drop).into_any_element())
    }

    /// The line's margin: what will happen to it, else its number; under the
    /// pointer, that it can be moved.
    fn margin(&self, ix: usize, row: &DraftRow, cx: &App) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let mark = div();
        let mark = match row.kind {
            _ if row.refused => mark.text_color(cx.theme().danger).child(Icon::new(AppIcon::Error).xsmall()),
            Some(kind) => {
                let (icon, tone, _) = kind.mark();
                mark.text_color(tone.fg(cx)).child(Icon::new(icon).xsmall())
            }
            None => mark.text_color(muted).children(self.numbered.then(|| (ix + 1).to_string())),
        };
        let margin = h_flex().relative().flex_none().h_full().w(rems(MARGIN)).justify_center();
        if !self.can_move(row) {
            return margin.child(mark).into_any_element();
        }
        let group = self.group(ix);
        let name = self.name(row);
        let keys = if cfg!(target_os = "macos") { "⌥⇧↑ ⌥⇧↓" } else { "Alt+Shift+Up, Alt+Shift+Down" };
        let grip = div().absolute().inset_0().flex().items_center().justify_center().text_color(muted).child(Icon::new(AppIcon::SortIdle).xsmall());
        margin
            .id(SharedString::from(format!("{}-grip-{ix}", self.id)))
            .test_support()
            .role(Role::Button)
            .aria_label(format!("Move {name}"))
            .cursor_grab()
            .tooltip(move |window, cx| Tooltip::new(format!("Drag to move, or {keys}")).build(window, cx))
            .on_drag(Dragged { sheet: self.id.clone(), from: ix, name }, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
            .child(mark.group_hover(group.clone(), |mark| mark.invisible()))
            .child(grip.invisible().group_hover(group, |grip| grip.visible()))
            .into_any_element()
    }

    fn can_move(&self, row: &DraftRow) -> bool {
        self.on_move.is_some() && row.kind != Some(DiffKind::Delete)
    }

    fn group(&self, ix: usize) -> SharedString {
        format!("{}-line-{ix}", self.id).into()
    }

    /// What a line is called: its first words.
    fn name(&self, row: &DraftRow) -> SharedString {
        row.cells.iter().find(|cell| matches!(cell.value, Value::Words(_))).map(DraftCell::shown).unwrap_or_default()
    }

    /// Over a line, the place to drop another one: before it or after it, by
    /// the half the pointer is in.
    fn drop_place(&self, ix: usize, view: &Entity<View>, cx: &App) -> Option<AnyElement> {
        let on_move = self.on_move.clone()?;
        let (count, id) = (self.rows.len(), self.id.clone());
        let (over, dropped) = (view.clone(), view.clone());
        let gap = view.read(cx).gap.filter(|_| cx.has_active_drag());
        // One line for a gap: over the line after it, or under the last.
        let above = match gap {
            Some(gap) if gap == ix => Some(true),
            Some(gap) if gap == count && ix + 1 == count => Some(false),
            _ => None,
        };
        let mark = above.map(|above| {
            let label = format!("Drop here, {} {}", if above { "before" } else { "after" }, self.name(&self.rows[ix]));
            TabDropMark::between_rows(format!("{id}-drop"), label, above)
        });
        let sheet = id.clone();
        let place = div().absolute().inset_0().on_drag_move(move |event: &DragMoveEvent<Dragged>, _, cx| {
            let (at, line) = (event.event.position, event.bounds);
            if !line.contains(&at) || event.drag(cx).sheet != id {
                return;
            }
            let gap = if at.y < line.center().y { ix } else { ix + 1 };
            over.update(cx, |view, cx| {
                // The next one comes into view, so a drag can go on past it.
                let next = if gap > ix { (ix + 1).min(count - 1) } else { ix.saturating_sub(1) };
                view.scroll.scroll_to_item(next, ScrollStrategy::Nearest);
                view.gap = Some(gap);
                cx.notify();
            });
        })
        .on_drop(move |dragged: &Dragged, window, cx| {
            let gap = dropped.update(cx, |view, cx| {
                cx.notify();
                view.gap.take()
            });
            let Some(gap) = gap.filter(|_| dragged.sheet == sheet) else { return };
            // Taken out first, it leaves the places after it one lower.
            let to = if gap > dragged.from { gap - 1 } else { gap };
            if to != dragged.from {
                on_move(dragged.from, to, window, cx);
            }
        });
        Some(place.children(mark).into_any_element())
    }

    fn cell(&self, ix: usize, at: usize, row: &DraftRow, window: &mut Window, cx: &mut App) -> AnyElement {
        let heading = &self.headings[at].0;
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
        let why = cell.wrong.clone().or_else(|| cell.fails.clone());
        let (on_cell, has_why) = (self.on_cell.clone(), why.is_some());
        let on_menu = self.on_cell.clone().filter(|_| self.menu.is_some());
        let tip = why.unwrap_or_else(|| cell.shown());
        let has_tip = has_why || (!matches!(cell.value, Value::Tick(_) | Value::Key(_)) && !tip.is_empty());
        let theme = cx.theme();
        let mark = match (&cell.wrong, &cell.fails) {
            (Some(_), _) => Some((AppIcon::Error, theme.danger)),
            (None, Some(_)) => Some((AppIcon::Warning, theme.warning)),
            _ => None,
        };
        let wrong = mark.map(|(icon, ink)| div().flex_none().ml_auto().pl_1().text_color(ink).child(Icon::new(icon).xsmall()));
        let hover = theme.table_hover;
        self.boxed(at)
            .id(SharedString::from(format!("{}-cell-{ix}-{at}", self.id)))
            .test_support()
            .role(Role::Cell)
            .aria_label(cell.said(heading))
            .aria_selected(selected)
            // The screen holds the keyboard; a screen reader is told the cell.
            .when(selected && open.is_none(), |c| c.aria_active_descendant())
            // Under the pointer each cell shows that it is one to press.
            .when_some(on_cell, |c, on_cell| {
                c.cursor_pointer().hover(move |c| c.bg(hover)).on_click(move |event, window, cx| on_cell(ix, at, event.click_count(), window, cx))
            })
            .when_some(on_menu, |c, on_menu| c.on_mouse_down(MouseButton::Right, move |_, window, cx| on_menu(ix, at, 0, window, cx)))
            .when(has_tip && open.is_none(), |c| c.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)))
            .children(look.and_then(|look| look.wash(cx)))
            .when(selected, |c| c.child(div().absolute().inset_0().bg(theme.tokens.table_active).border_1().border_color(theme.table_active_border)))
            .child(value(cell, struck, cx).when(open.is_some(), |v| v.invisible()))
            .children(wrong)
            .children(open.map(|field| div().absolute().inset_0().child(field)))
            .children(beneath)
            .into_any_element()
    }

    fn line(&self, ix: usize, view: &Entity<View>, window: &mut Window, cx: &mut App) -> AnyElement {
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
        let menu = self.menu.clone();
        let line = h_flex()
            .id(SharedString::from(format!("{}-row-{ix}", self.id)))
            .test_support()
            .role(Role::Row)
            .aria_label(format!("{refused}{}{said}", verb.unwrap_or_default()))
            .relative()
            // It ends with its last column, as the grid's lines do.
            .map(|line| if self.fitted.is_some() { line.w(rems(self.width())) } else { line.w_full() })
            .h(rems(ROW))
            .border_b_1()
            .border_color(cx.theme().table_row_border)
            .children(look.and_then(|look| look.wash(cx)))
            .when_some(look.and_then(|look| look.ink(cx)).filter(|_| !row.refused), |line, ink| line.text_color(ink))
            .group(self.group(ix))
            .child(self.margin(ix, row, cx))
            .children(cells)
            .children(self.buttons(ix, row))
            .children(self.drop_place(ix, view, cx));
        match menu {
            Some(items) => line.context_menu(move |menu, window, cx| items(ix, menu, window, cx)).into_any_element(),
            None => line.into_any_element(),
        }
    }

    /// A heading, with its edge to drag where the widths are kept.
    fn heading(&self, at: usize, widths: Option<&DraftWidths>) -> AnyElement {
        let id = &self.id;
        let cell = self.boxed(at).child(div().min_w_0().truncate().child(words(self.headings[at].0.clone()).id(SharedString::from(format!("{id}-head-{at}")))));
        let Some(widths) = widths else { return cell.into_any_element() };
        let (dragged, reset, sheet) = (widths.clone(), widths.clone(), id.clone());
        let edge = div()
            .id(SharedString::from(format!("{id}-edge-{at}")))
            .test_support()
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .w(rems(0.4))
            .cursor_col_resize()
            .on_click(move |event, window, _| {
                if event.click_count() > 1 {
                    reset.set(at, None);
                    window.refresh();
                }
            })
            .on_drag(DragEdge { sheet: id.clone(), at }, |_, _, _, cx| cx.new(|_| EmptyView));
        cell.child(edge)
            .on_drag_move(move |event: &DragMoveEvent<DragEdge>, window, cx| {
                let edge = event.drag(cx);
                if edge.sheet == sheet && edge.at == at {
                    dragged.set(at, Some((event.event.position.x - event.bounds.left()) / window.rem_size()));
                    window.refresh();
                }
            })
            .into_any_element()
    }
}

/// Draws the open field while its line is out of view, away from the window:
/// what isn't drawn loses the keyboard, and with it what was being typed. A
/// key brings the line back.
struct KeepsTheField {
    lines: Lines,
    scroll: UniformListScrollHandle,
}

impl UniformListDecoration for KeepsTheField {
    fn compute(
        &self,
        visible: std::ops::Range<usize>,
        _: Bounds<Pixels>,
        _: Point<Pixels>,
        _: Pixels,
        _: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let Some((row, at, field)) = self.lines.open.as_ref().filter(|(row, ..)| !visible.contains(row)) else { return div().into_any_element() };
        let (row, scroll) = (*row, self.scroll.clone());
        let fitted = self.lines.fitted.as_ref().and_then(|widths| widths.get(*at).copied());
        let width = fitted.unwrap_or_else(|| self.lines.headings.get(*at).map_or(DraftWidth::Word, |(_, width)| *width).rem());
        let away = div()
            .absolute()
            .top_0()
            .left(px(-10_000.))
            .w(rems(width))
            .h(rems(ROW))
            .capture_key_down(move |_, window, _| {
                scroll.scroll_to_item(row, ScrollStrategy::Nearest);
                window.refresh();
            })
            .child(field(window, cx));
        div().relative().size_full().child(away).into_any_element()
    }
}

impl RenderOnce for DraftSheet {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let lines = self.lines;
        let (id, count) = (lines.id.clone(), lines.rows.len());
        // A selection that moved comes into view; scrolling away from it is
        // the user's.
        let view = window.use_keyed_state(SharedString::from(format!("{id}-view")), cx, |_, _| View { scroll: UniformListScrollHandle::new(), selected: None, gap: None });
        let scroll = view.read(cx).scroll.clone();
        if lines.selected != view.read(cx).selected {
            if let Some((row, _)) = lines.selected {
                scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            }
            view.update(cx, |view, _| view.selected = lines.selected);
        }
        let theme = cx.theme();
        let (least, stacked) = (lines.width(), lines.fitted.is_some());
        let header = h_flex()
            .flex_none()
            .w_full()
            .h(rems(ROW))
            .bg(theme.table_head)
            .text_color(theme.table_head_foreground)
            .border_b_1()
            .border_color(theme.border)
            .child(div().flex_none().w(rems(MARGIN)))
            .children((0..lines.headings.len()).map(|at| lines.heading(at, self.widths.as_ref().filter(|_| stacked))))
            .child(div().flex_none().w(rems(lines.end())));
        let on_add = self.on_add;
        let also = self.also.map(|(label, handler)| {
            let button = Button::new(SharedString::from(format!("{id}-also"))).ghost().xsmall().text_color(theme.muted_foreground);
            button.label(label).on_click(move |event, window, cx| handler(event, window, cx))
        });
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
                .children(also)
        });
        let keeps = KeepsTheField { lines: lines.clone(), scroll: scroll.clone() };
        let list = (count > 0).then(|| {
            uniform_list(SharedString::from(format!("{id}-rows")), count, move |range, window, cx| {
                range.map(|ix| lines.line(ix, &view, window, cx)).collect::<Vec<_>>()
            })
            .with_decoration(keeps)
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
            // In a stack that is what scrolls sideways, all sheets as one.
            .when(!stacked, |sheet| sheet.overflow_x_scroll())
            .text_xs()
            .child(v_flex().w_full().min_h_0().min_w(rems(least)).child(header).children(list).children(adds))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui_kit::component::input::{Input, InputState};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{Focusable as _, Keystroke, ScrollDelta, TestAppContext, point, px};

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

    fn long(count: usize) -> Vec<DraftRow> {
        (0..count).map(|n| DraftRow::new(vec![DraftCell::text(format!("c{n}")), DraftCell::text("text"), DraftCell::tick(false), DraftCell::empty()])).collect()
    }

    /// Of two hundred lines only the ones in view are drawn, wherever the
    /// sheet is scrolled to.
    #[gpui_kit::test]
    fn only_the_lines_in_view_are_drawn(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 700., 300., |_, _| {
            v_flex().size_full().child(DraftSheet::new("cols", headings(), long(200)).add("New column")).into_any_element()
        });
        let drawn = |cx: &mut TestAppContext| {
            harness::look(cx, window, |window, _| {
                let lines: Vec<usize> = (0..200).filter(|n| window.try_find(SharedString::from(format!("cols-row-{n}"))).is_some()).collect();
                (lines.len(), lines[0])
            })
        };
        let (count, first) = drawn(cx);
        // 300 px less the heading and the last line, at 22 px each.
        assert!((11..=14).contains(&count) && first == 0, "{count} lines from {first}");
        harness::act(cx, window, |window, cx| window.scroll("cols-cell-3-1", ScrollDelta::Pixels(point(px(0.), px(-2_600.))), cx));
        let (count, first) = drawn(cx);
        assert!((11..=14).contains(&count) && (110..=120).contains(&first), "{count} lines from {first}");
    }

    /// The selected line offers to be dropped at its end, a dropped or an
    /// added one doesn't; a right press selects without a press, then the menu
    /// is that line's.
    #[gpui_kit::test]
    fn a_line_is_dropped_by_its_button_or_its_menu(cx: &mut TestAppContext) {
        let told = Rc::new(RefCell::new(Vec::new()));
        let seen = told.clone();
        let window = harness::mount_sized(cx, 700., 400., move |_, _| {
            let (drops, cells, menus) = (seen.clone(), seen.clone(), seen.clone());
            let rows = vec![row("id", DraftCell::text("bigint")), row("old", DraftCell::text("text")).dropped(), row("new", DraftCell::text("text")).added()];
            DraftSheet::new("cols", headings(), rows)
                .selected(0, 0)
                .on_undo(|_, _, _| {})
                .on_drop_line(move |ix, _, _| drops.borrow_mut().push(format!("drop {ix}")))
                .on_cell(move |ix, at, times, _, _| cells.borrow_mut().push(format!("cell {ix} {at} {times}")))
                .menu(move |ix, menu, _, _| {
                    menus.borrow_mut().push(format!("menu {ix}"));
                    menu
                })
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert!(window.try_find("cols-drop-1").is_none() && window.try_find("cols-drop-2").is_none());
        });
        harness::act(cx, window, |window, cx| window.click("cols-drop-0", cx));
        assert_eq!(*told.borrow(), ["drop 0"]);
        told.borrow_mut().clear();
        harness::act(cx, window, |window, cx| window.right_click("cols-cell-2-1", cx));
        for said in ["cell 2 1 0", "menu 2"] {
            assert!(told.borrow().iter().any(|told| told == said), "{said} in {told:?}");
        }
    }

    /// What will be refused is said at its cell, beside what the cell holds.
    #[gpui_kit::test]
    fn a_cell_says_that_it_will_be_refused(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 700., 300., |_, _| {
            let kind = DraftCell::tick(true).was("no").will_be_refused("212 rows have no note, so this will be refused.");
            let rows = vec![DraftRow::new(vec![DraftCell::text("note"), DraftCell::text("text"), kind, DraftCell::empty()]).changed()];
            DraftSheet::new("cols", headings(), rows).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("cols-cell-0-2").label(), Some("Not null: yes, was no. 212 rows have no note, so this will be refused."));
        });
    }

    /// A field goes on taking what is typed when its line is scrolled away,
    /// and typing brings the line back.
    #[gpui_kit::test]
    fn the_open_field_outlives_its_line_on_screen(cx: &mut TestAppContext) {
        let kept = Rc::new(RefCell::new(None::<Entity<InputState>>));
        let made = kept.clone();
        let window = harness::mount_sized(cx, 700., 300., move |window, cx| {
            let input = window.use_keyed_state("typed", cx, InputState::new);
            *made.borrow_mut() = Some(input.clone());
            let field = move |_: &mut Window, _: &mut App| OpenCell::new("open", Input::new(&input).appearance(false)).into_any_element();
            v_flex().size_full().child(DraftSheet::new("cols", headings(), long(200)).selected(2, 1).open(2, 1, field)).into_any_element()
        });
        let input = kept.borrow().clone().expect("the field is drawn");
        let value = |cx: &mut TestAppContext| input.read_with(cx, |input, _| input.value().to_string());
        harness::act(cx, window, |window, cx| input.update(cx, |input, cx| input.focus(window, cx)));
        harness::act(cx, window, |window, cx| window.input("num", cx));
        harness::act(cx, window, |window, cx| window.scroll("cols-cell-5-1", ScrollDelta::Pixels(point(px(0.), px(-2_600.))), cx));
        harness::look(cx, window, |window, cx| {
            assert!(window.try_find("cols-row-2").is_none(), "scrolled away");
            assert!(input.read(cx).focus_handle(cx).is_focused(window), "the keyboard is still in it");
        });
        assert_eq!(value(cx), "num");
        harness::act(cx, window, |window, cx| window.input("eric", cx));
        assert_eq!(value(cx), "numeric");
        harness::look(cx, window, |window, _| assert!(window.try_find("cols-row-2").is_some(), "and back in view"));
    }

    /// A line dragged by its margin tells where it was and where it is then;
    /// without leave there is nothing to take hold of.
    #[gpui_kit::test]
    fn a_line_is_dragged_to_another_place(cx: &mut TestAppContext) {
        let moved = Rc::new(RefCell::new(Vec::new()));
        let seen = moved.clone();
        let window = harness::mount_sized(cx, 700., 400., move |_, _| {
            let seen = seen.clone();
            let mut rows = long(4);
            rows[3] = rows[3].clone().dropped();
            let fixed = DraftSheet::new("fixed", headings(), long(2)).numbered();
            let sheet = DraftSheet::new("cols", headings(), rows).numbered().on_move(move |from, to, _, _| seen.borrow_mut().push((from, to)));
            v_flex().size_full().child(sheet).child(fixed).into_any_element()
        });
        let middle = |cx: &mut TestAppContext, id: &'static str| harness::look(cx, window, |window, _| window.find(id).bounds().center());
        let (first, third) = (middle(cx, "cols-grip-0"), middle(cx, "cols-row-2"));
        harness::look(cx, window, |window, _| {
            assert!(window.try_find("fixed-grip-0").is_none(), "it wasn't told it may");
            assert!(window.try_find("cols-grip-3").is_none(), "a line to be dropped stays put");
        });
        // The lower half of the third: after it. The upper: before it.
        harness::act(cx, window, |window, cx| window.drag(first, point(first.x, third.y + px(6.)), cx));
        harness::act(cx, window, |window, cx| window.drag(first, point(first.x, third.y - px(6.)), cx));
        harness::act(cx, window, |window, cx| window.drag(first, point(first.x, first.y + px(6.)), cx));
        assert_eq!(*moved.borrow(), [(0, 2), (0, 1)], "and to its own place is no move");
    }

    #[test]
    fn alt_shift_and_an_arrow_move_a_line() {
        let way = |keys: &'static str| DraftSheet::moves(&KeyDownEvent { keystroke: Keystroke::parse(keys).expect("a key"), is_held: false, prefer_character_input: false });
        assert_eq!((way("alt-shift-up"), way("alt-shift-down")), (Some(-1), Some(1)));
        assert_eq!((way("alt-up"), way("shift-down"), way("alt-shift-left"), way("ctrl-alt-shift-up")), (None, None, None, None));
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
