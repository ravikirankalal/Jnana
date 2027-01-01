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
//! a page's two parts (`DraftSplit`), the tabs over a sheet (`SheetTabs`), the
//! name over all of it (`DraftTitle`), a type's look (`TypeFamily`), rows of
//! data (the query crate's grid), and what the keys do (the screen).

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::base::ElementExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, Context, DragMoveEvent, EmptyView, Entity, FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent,
    MouseButton, ParentElement as _, Pixels, Point, Render, RenderOnce, Role, ScrollHandle, ScrollStrategy, SharedString, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, UniformListDecoration, UniformListScrollHandle, Window, div, point, prelude::FluentBuilder as _, px, rems, uniform_list,
};

use crate::system::{DiffKind, EditLook, IconButton, TabDropMark, Tone, TypeFamily, keep_width, last_width, words, words_width};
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
/// The same on a page made for it ([`DraftSheet::roomy`]): 32 px lines, the
/// app's text size, and how much wider its words are than a sheet's.
const ROOMY_ROW: f32 = 2.1333;
const ROOMY_MARGIN: f32 = 3.4;
const ROOMY_BUTTON: f32 = 2.;
const ROOMY_WORDS: f32 = 1.26;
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

    /// The least and the most it takes where it follows what it holds, on a
    /// page of its own.
    fn limits(self) -> (f32, f32) {
        match self {
            DraftWidth::Mark => (4., 4.),
            DraftWidth::Short => (6., 6.),
            DraftWidth::Word => (8., 22.),
            DraftWidth::Phrase => (11., 28.),
            DraftWidth::Rest => (10., 24.),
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
    /// What the line is, before all else said of it.
    Name(SharedString),
    /// A data type, in the ink and with the glyph of its family.
    Type(SharedString),
    /// In the primary key, and what it points to as a foreign one.
    Keys(bool, SharedString),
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
    if_empty: Option<SharedString>,
}

impl DraftCell {
    fn of(value: Value) -> Self {
        Self { value, was: None, refused: false, wrong: None, fails: None, if_empty: None }
    }

    /// What the line is: the column's name, the columns of an index. The
    /// strongest thing in it.
    pub fn name(value: impl Into<SharedString>) -> Self {
        Self::of(Value::Name(value.into()))
    }

    /// A data type as the server writes it; its family gives it its look.
    pub fn data_type(value: impl Into<SharedString>) -> Self {
        Self::of(Value::Type(value.into()))
    }

    /// Which keys the column is part of: the primary key, and the foreign key
    /// that points to `points_to` ("" for none). One glyph for each.
    pub fn keys(primary: bool, points_to: impl Into<SharedString>) -> Self {
        Self::of(Value::Keys(primary, points_to.into()))
    }

    /// Empty, it shows a dash, and says this under the pointer ("No default").
    pub fn if_empty(mut self, words: impl Into<SharedString>) -> Self {
        self.if_empty = Some(words.into());
        self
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

    /// What it takes to show it whole, in rem, on a page of its own.
    fn needs(&self, window: &mut Window, cx: &App) -> f32 {
        let shown = self.shown();
        let words = match &self.value {
            Value::Code(v) | Value::Type(v) => v.chars().count() as f32 * CODE_LETTER,
            _ => words_width(&shown, window, cx) / window.rem_size(),
        };
        let icon = if matches!(&self.value, Value::Target(v) | Value::Type(v) if !v.is_empty()) { BESIDE } else { 0. };
        let mark = if self.wrong.is_some() || self.fails.is_some() { BESIDE } else { 0. };
        words * ROOMY_WORDS + PADDING + icon + mark
    }

    pub(crate) fn shown(&self) -> SharedString {
        match &self.value {
            Value::Keys(primary, points_to) => match (*primary, &**points_to) {
                (true, "") => "primary key".into(),
                (true, to) => format!("primary key, and foreign key to {to}").into(),
                (false, "") => "none".into(),
                (false, to) => format!("foreign key to {to}").into(),
            },
            Value::Name(v) | Value::Type(v) | Value::Words(v) | Value::Code(v) | Value::Quiet(v) | Value::Target(v) => v.clone(),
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
    /// Sideways, on a page of its own, and the cell it last went to.
    across: ScrollHandle,
    went: Option<(usize, usize)>,
    /// The line whose buttons the pointer is on.
    over: Option<usize>,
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
    /// On a page of its own.
    roomy: bool,
    /// Each column's width in rem, where they follow what they hold.
    fitted: Option<Rc<Vec<f32>>>,
    /// How much of a line is out of sight at its right.
    beyond: Pixels,
}

#[derive(IntoElement)]
pub struct DraftSheet {
    lines: Lines,
    widths: Option<DraftWidths>,
    adds: Vec<SharedString>,
    on_add: Option<OnRow>,
    nothing: Option<SharedString>,
    /// The column that narrows before the one after it is cut.
    gives_way: Option<usize>,
}

impl DraftSheet {
    /// Parts: `{id}-row-{n}`, `{id}-cell-{n}-{c}`, `{id}-undo-{n}`,
    /// `{id}-drop-{n}`, `{id}-add-{n}`, `{id}-nothing`, `{id}-grip-{n}`,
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
                roomy: false,
                fitted: None,
                beyond: px(0.),
            },
            widths: None,
            adds: Vec::new(),
            on_add: None,
            nothing: None,
            gives_way: None,
        }
    }

    /// Where the sheet is too narrow, `column` narrows, down to its least,
    /// before the column after it is cut: a long name gives way to the type
    /// beside it. In a [`Self::roomy`] one only, and not once the user has
    /// set that column's width.
    pub fn gives_way(mut self, column: usize) -> Self {
        self.gives_way = Some(column);
        self
    }

    /// It is what its page is for, not one list among others: a table with a
    /// frame, a head of its own ground, lines between its columns, air, and
    /// columns as wide as what they hold. What can be done with a line stands
    /// at its end all the time.
    pub fn roomy(mut self) -> Self {
        self.lines.roomy = true;
        self
    }

    /// Said while it has no line ("No indexes yet."), in one sentence.
    pub fn nothing(mut self, words: impl Into<SharedString>) -> Self {
        self.nothing = Some(words.into());
        self
    }

    /// The columns can be made wider and narrower by the edges of their
    /// headings, and `widths` remembers it; a double click goes back to what
    /// they hold. In a [`Self::roomy`] one only.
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

    /// Marks a line to be dropped: a bin at its end, red under the pointer. On
    /// a page of its own it is always there; elsewhere while the pointer or
    /// the selection is on the line. A dropped line has its way back there.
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
    /// `room` is the width the sheet was last drawn with.
    fn fit(&mut self, room: Option<Pixels>, window: &mut Window, cx: &App) {
        let (rows, widths) = (self.lines.rows.clone(), self.widths.clone());
        let fitted = self.lines.headings.iter().enumerate().map(|(at, (heading, width))| {
            if let Some(kept) = widths.as_ref().and_then(|widths| widths.of(at)) {
                return kept;
            }
            let (least, most) = width.limits();
            if least == most {
                return least;
            }
            // The longest is measured, not all: two hundred lines stay cheap.
            let longest = rows.iter().filter_map(|row| row.cells.get(at)).max_by_key(|cell| cell.shown().chars().count());
            let heading = words_width(heading, window, cx) / window.rem_size() * ROOMY_WORDS + PADDING;
            longest.map_or(0., |cell| cell.needs(window, cx)).max(heading).clamp(least, most)
        });
        let mut fitted: Vec<f32> = fitted.collect();
        if let (Some(at), Some(room)) = (self.gives_way, room)
            && at + 1 < fitted.len()
            && widths.as_ref().and_then(|widths| widths.of(at)).is_none()
        {
            // What is in sight: the frame's two lines and the buttons at a
            // line's end stand over the rest.
            let in_sight = (room - px(2.)) / window.rem_size() - self.lines.end();
            let over = self.lines.margin_width() + fitted[..=at + 1].iter().sum::<f32>() - in_sight;
            if over > 0. {
                let least = self.lines.headings[at].1.limits().0;
                fitted[at] = (fitted[at] - over).max(least);
            }
        }
        self.lines.fitted = Some(Rc::new(fitted));
    }

    /// Brings the selected cell into view sideways when it is another one.
    fn follow(&self, view: &Entity<View>, window: &Window, cx: &mut App) {
        let (Some((row, at)), Some(widths)) = (self.lines.selected, self.lines.fitted.as_ref()) else { return };
        let scroll = view.read(cx).across.clone();
        let rem = window.rem_size();
        // The line's buttons stand over its right end.
        let room = scroll.bounds().size.width - rems(self.lines.end()).to_pixels(rem);
        if view.read(cx).went == Some((row, at)) || room <= px(0.) {
            return;
        }
        let before = self.lines.margin_width() + widths.iter().take(at).sum::<f32>();
        let right = rems(before + widths.get(at).copied().unwrap_or_default()).to_pixels(rem);
        // The name, and what stands before it, is where a line begins.
        let begins = at <= self.lines.rows.get(row).map_or(0, Lines::name_at) && right <= room;
        let left = if begins { px(0.) } else { rems(before).to_pixels(rem) };
        let now = scroll.offset();
        // A cell wider than the room shows its start.
        if left < -now.x || right - left > room {
            scroll.set_offset(point(-left, now.y));
        } else if right > room - now.x {
            scroll.set_offset(point(room - right, now.y));
        }
        view.update(cx, |view, _| view.went = Some((row, at)));
    }
}

fn value(cell: &DraftCell, struck: bool, cx: &App) -> gpui_kit::Div {
    let theme = cx.theme();
    let text = |v: &SharedString| div().min_w_0().truncate().when(struck, |d| d.line_through()).child(words(v.clone()).id("value"));
    let mark = |on: bool, icon: AppIcon, ink| div().when(on, |d| d.text_color(ink).child(Icon::new(icon).xsmall()));
    let hue = |hue| if struck { theme.muted_foreground } else { hue };
    if cell.if_empty.is_some() && cell.shown().is_empty() {
        return div().text_color(theme.muted_foreground).child(words("—").id("value"));
    }
    match &cell.value {
        Value::Name(v) => text(v).font_weight(FontWeight::SEMIBOLD),
        Value::Type(v) if v.is_empty() => div(),
        Value::Type(v) => {
            let family = TypeFamily::of(v);
            h_flex()
                .min_w_0()
                .gap_1p5()
                .items_center()
                .text_color(hue(family.ink(cx)))
                .child(div().flex_none().child(Icon::new(family.icon()).xsmall()))
                .child(text(v).font_family(theme.mono_font_family.clone()))
        }
        // Two keys, two heads: they tell apart without their colours.
        Value::Keys(primary, points_to) => h_flex()
            .gap_1()
            .items_center()
            .children(primary.then(|| mark(true, AppIcon::PrimaryKey, hue(Accent::PrimaryKey.color(cx)))))
            .children((!points_to.is_empty()).then(|| mark(true, AppIcon::ForeignKey, hue(Accent::ForeignKey.color(cx))))),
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
            // Off as plain to see as on: a field's outline is too faint here.
            .border_color(theme.muted_foreground)
            .text_color(hue(theme.foreground))
            .children(on.then(|| Icon::new(AppIcon::Allowed).xsmall())),
        Value::Key(on) => mark(*on, AppIcon::PrimaryKey, hue(Accent::PrimaryKey.color(cx))),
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
            // The last takes what is left, so what can be done with a line
            // stands at the table's edge.
            Some(widths) if at + 1 == widths.len() => cell.flex_1().min_w(rems(widths[at])),
            Some(widths) => cell.flex_none().w(rems(widths[at])),
            None if class == DraftWidth::Rest => cell.flex_1().min_w(rems(class.rem())),
            None => cell.flex_none().w(rems(class.rem())),
        }
    }

    fn row_height(&self) -> f32 {
        if self.roomy { ROOMY_ROW } else { ROW }
    }

    fn margin_width(&self) -> f32 {
        if self.roomy { ROOMY_MARGIN } else { MARGIN }
    }

    /// What the buttons at a line's end take.
    fn end(&self) -> f32 {
        let button = if self.roomy { ROOMY_BUTTON } else { BUTTON };
        button * (usize::from(self.on_undo.is_some()) + usize::from(self.on_drop_line.is_some())) as f32
    }

    /// The least a line takes.
    fn width(&self) -> f32 {
        let cells: f32 = match &self.fitted {
            Some(widths) => widths.iter().sum(),
            None => self.headings.iter().map(|(_, width)| width.rem()).sum(),
        };
        self.margin_width() + cells + self.end()
    }

    /// What stands at a line's end, on a page of its own: over it at the edge
    /// that is in sight, however far the rest is scrolled. The line keeps as
    /// much room for it, so nothing is under it once scrolled to the end.
    fn at_the_edge(&self, rule: gpui_kit::Hsla) -> gpui_kit::Div {
        h_flex().absolute().top_0().bottom_0().right(self.beyond).w(rems(self.end())).border_l_1().border_color(rule)
    }

    /// Which cell of a line is its name.
    fn name_at(row: &DraftRow) -> usize {
        row.cells.iter().position(|cell| matches!(cell.value, Value::Name(_))).unwrap_or(0)
    }

    /// On a page of its own: the bin is at the end of every line, and in its
    /// place a dropped line has the way back; before it a changed line has its
    /// undo.
    fn roomy_buttons(&self, ix: usize, row: &DraftRow, view: &Entity<View>, cx: &App) -> AnyElement {
        let name = self.name(row);
        let button = |part: &str, icon: AppIcon, label: String, handler: OnRow| {
            IconButton::row_end(SharedString::from(format!("{}-{part}-{ix}", self.id)), icon, label).on_click(move |_, window, cx| handler(ix, window, cx))
        };
        let undo = |label: String| self.on_undo.clone().map(|on_undo| button("undo", AppIcon::Reset, label, on_undo));
        let (first, last) = match row.kind {
            Some(DiffKind::Delete) => (None, undo(format!("Keep {name}"))),
            kind => {
                let drop = self.on_drop_line.clone().map(|on_drop| button("drop", AppIcon::Drop, format!("Drop {name}"), on_drop).tone(Tone::Danger));
                (undo(format!("Undo the changes to {name}")).filter(|_| kind == Some(DiffKind::Edit)), drop)
            }
        };
        let (ground, hover, rule) = (cx.theme().background, cx.theme().table_hover, cx.theme().border);
        // Cells scrolled under it hear nothing of the pointer but the wheel, so
        // it says itself that the pointer is on its line, and selects it for
        // the line's menu.
        let (over, name) = (view.clone(), Self::name_at(row));
        let on_menu = self.on_cell.clone().filter(|_| self.menu.is_some());
        let buttons = self
            .at_the_edge(rule)
            .id(SharedString::from(format!("{}-end-{ix}", self.id)))
            .test_support()
            .block_mouse_except_scroll()
            .on_hover(move |on, _, cx| {
                over.update(cx, |view, cx| {
                    view.over = if *on { Some(ix) } else { view.over.filter(|over| *over != ix) };
                    cx.notify();
                })
            })
            .when_some(on_menu, |edge, on_menu| edge.on_mouse_down(MouseButton::Right, move |_, window, cx| on_menu(ix, name, 0, window, cx)))
            .bg(if view.read(cx).over == Some(ix) { hover } else { ground })
            .group_hover(self.group(ix), move |edge| edge.bg(hover));
        let buttons = buttons.px_1().gap_1().items_center().justify_end().children(first).children(last);
        div().relative().flex_none().h_full().w(rems(self.end())).child(buttons).into_any_element()
    }

    /// Undo for a line with a change, Drop for one that can still go. An added
    /// line has only its undo, which is the same.
    fn buttons(&self, ix: usize, row: &DraftRow, view: &Entity<View>, cx: &App) -> Option<AnyElement> {
        if self.end() == 0. {
            return None;
        }
        if self.roomy {
            return Some(self.roomy_buttons(ix, row, view, cx));
        }
        let undo = self.on_undo.clone().filter(|_| row.kind.is_some()).map(|on_undo| {
            IconButton::new(SharedString::from(format!("{}-undo-{ix}", self.id)), AppIcon::Reset, "Undo this change")
                .on_click(move |_, window, cx| on_undo(ix, window, cx))
        });
        let goes = matches!(row.kind, None | Some(DiffKind::Edit));
        let drop = self.on_drop_line.clone().filter(|_| goes).map(|on_drop| {
            let button = IconButton::new(SharedString::from(format!("{}-drop-{ix}", self.id)), AppIcon::Drop, format!("Drop {}", self.name(row)))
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
        // With room the place in the table stays beside the mark.
        let placed = self.roomy && self.numbered && (row.kind.is_some() || row.refused);
        let mark = h_flex().gap_1().items_center().child(mark).children(placed.then(|| div().text_color(muted).child((ix + 1).to_string())));
        let margin = h_flex().relative().flex_none().h_full().w(rems(self.margin_width())).justify_center();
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
        row.cells.iter().find(|cell| matches!(cell.value, Value::Name(_) | Value::Words(_))).map(DraftCell::shown).unwrap_or_default()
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
        let shown = cell.shown();
        let tip = why.unwrap_or_else(|| if shown.is_empty() { cell.if_empty.clone().unwrap_or_default() } else { shown });
        let marks = matches!(&cell.value, Value::Tick(_) | Value::Key(_)) || matches!(&cell.value, Value::Keys(false, to) if to.is_empty());
        let has_tip = has_why || (!marks && !tip.is_empty());
        let theme = cx.theme();
        let (roomy, rule) = (self.roomy, theme.border);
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
            .when(roomy, |c| c.border_l_1().border_color(rule))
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
            .w_full()
            .h(rems(self.row_height()))
            .border_b_1()
            .border_color(if self.roomy { cx.theme().border } else { cx.theme().table_row_border })
            // The whole of it, up to its bin.
            .when(self.roomy, |line| {
                let hover = cx.theme().table_hover;
                line.when(view.read(cx).over == Some(ix), |line| line.bg(hover)).hover(move |line| line.bg(hover))
            })
            .children(look.and_then(|look| look.wash(cx)))
            .when_some(look.and_then(|look| look.ink(cx)).filter(|_| !row.refused), |line, ink| line.text_color(ink))
            .group(self.group(ix))
            .child(self.margin(ix, row, cx))
            .children(cells)
            .children(self.buttons(ix, row, view, cx))
            .children(self.drop_place(ix, view, cx));
        match menu {
            Some(items) => line.context_menu(move |menu, window, cx| items(ix, menu, window, cx)).into_any_element(),
            None => line.into_any_element(),
        }
    }

    /// A heading, with its edge to drag where the widths are kept.
    fn heading(&self, at: usize, widths: Option<&DraftWidths>, rule: Option<gpui_kit::Hsla>) -> AnyElement {
        let id = &self.id;
        let cell = self.boxed(at).when_some(rule, |cell, rule| cell.border_l_1().border_color(rule)).child(div().min_w_0().truncate().child(words(self.headings[at].0.clone()).id(SharedString::from(format!("{id}-head-{at}")))));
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
            .h(rems(self.lines.row_height()))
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
        let mut sheet = self;
        let roomy = sheet.lines.roomy;
        let (seen_width, room) = last_width(SharedString::from(format!("{}-width", sheet.lines.id)), window, cx);
        if roomy {
            sheet.fit(room, window, cx);
        }
        let id = sheet.lines.id.clone();
        let count = sheet.lines.rows.len();
        // A selection that moved comes into view; scrolling away from it is
        // the user's.
        let view = window.use_keyed_state(SharedString::from(format!("{id}-view")), cx, |_, _| View {
            scroll: UniformListScrollHandle::new(),
            selected: None,
            gap: None,
            across: ScrollHandle::new(),
            went: None,
            over: None,
        });
        sheet.follow(&view, window, cx);
        let mut lines = sheet.lines;
        let (scroll, across) = (view.read(cx).scroll.clone(), view.read(cx).across.clone());
        let beyond = |across: &ScrollHandle| {
            let all = across.max_offset().x.max(px(0.));
            (all + across.offset().x).clamp(px(0.), all)
        };
        lines.beyond = beyond(&across);
        if lines.selected != view.read(cx).selected {
            if let Some((row, _)) = lines.selected {
                scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            }
            view.update(cx, |view, _| view.selected = lines.selected);
        }
        let theme = cx.theme();
        let (least, height, margin) = (lines.width(), lines.row_height(), lines.margin_width());
        let header = h_flex()
            .flex_none()
            .w_full()
            .h(rems(height))
            // On a page of its own the head has a ground nothing else there
            // has, so it reads as a table's head.
            .bg(if roomy { theme.muted } else { theme.table_head })
            .text_color(theme.table_head_foreground)
            .when(roomy, |head| head.font_weight(FontWeight::MEDIUM))
            .border_b_1()
            .border_color(theme.border)
            .child(h_flex().flex_none().w(rems(margin)).justify_center().when(roomy && lines.numbered, |place| place.text_color(theme.muted_foreground).child(words("#").id("place"))))
            .children((0..lines.headings.len()).map(|at| lines.heading(at, sheet.widths.as_ref().filter(|_| roomy), roomy.then_some(theme.border))))
            .child({
                let edge = (roomy && lines.end() > 0.).then(|| lines.at_the_edge(theme.border).bg(theme.muted));
                div().relative().flex_none().h_full().w(rems(lines.end())).children(edge)
            });
        let drawn = lines.beyond;
        let on_add = sheet.on_add;
        let adds = (!sheet.adds.is_empty()).then(|| {
            h_flex()
                .flex_none()
                .w_full()
                .h(rems(height))
                .items_center()
                .child(h_flex().flex_none().w(rems(margin)).justify_center().text_color(theme.muted_foreground).child(Icon::new(AppIcon::Add).xsmall()))
                .children(sheet.adds.into_iter().enumerate().map(|(n, label)| {
                    let on_add = on_add.clone();
                    let button = Button::new(SharedString::from(format!("{id}-add-{n}"))).ghost();
                    let button = if roomy { button.small() } else { button.xsmall() };
                    button.label(label).on_click(move |_, window, cx| {
                        if let Some(on_add) = &on_add {
                            on_add(n, window, cx);
                        }
                    })
                }))
        });
        let nothing = sheet.nothing.filter(|_| count == 0).map(|said| {
            let said = words(said).id(SharedString::from(format!("{id}-nothing")));
            // As high as its words: wrapped, they must not climb over the
            // headings.
            h_flex().flex_none().w_full().min_h(rems(height * 1.5)).px_3().py_1().items_center().text_color(theme.muted_foreground).child(div().min_w_0().child(said))
        });
        let (background, border, radius) = (theme.background, theme.border, theme.radius);
        let keeps = KeepsTheField { lines: lines.clone(), scroll: scroll.clone() };
        let list = (count > 0).then(|| {
            uniform_list(SharedString::from(format!("{id}-rows")), count, move |range, window, cx| {
                range.map(|ix| lines.line(ix, &view, window, cx)).collect::<Vec<_>>()
            })
            .with_decoration(keeps)
            .track_scroll(&scroll)
            // The wheel goes one way at a time: down here, sideways around it.
            .map(|mut list| {
                list.style().restrict_scroll_to_axis = Some(true);
                list
            })
            .w_full()
            .h(rems(height * count as f32))
            .min_h_0()
        });
        let body = v_flex().w_full().min_h_0().min_w(rems(least)).child(header).children(list);
        let sheet = div().id(id.clone()).test_support().flex().flex_col().w_full().min_h_0();
        if !roomy {
            return sheet.overflow_x_scroll().text_xs().child(body.children(adds));
        }
        // What offers another line stays in sight, whichever way the rest is
        // scrolled.
        let table = div().id(SharedString::from(format!("{id}-across"))).flex().flex_col().w_full().min_h_0().overflow_x_scroll().restrict_scroll_to_axis().track_scroll(&across).child(body);
        // How much is out of sight is known once it is laid out: drawn again
        // only where that was another width than the buttons stand by.
        let table = table.on_prepaint(move |_, window, cx| {
            window.defer(cx, move |window, _| {
                if (beyond(&across) - drawn).abs() > px(0.5) {
                    window.refresh();
                }
            })
        });
        // With no lines the headings keep their height, however low the sheet.
        let table = table.when(count == 0, |table| table.flex_none());
        sheet.on_prepaint(keep_width(seen_width)).text_sm().bg(background).border_1().border_color(border).rounded(radius).overflow_hidden().child(table).children(nothing).children(adds)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui_kit::component::input::{Input, InputState};
    use gpui_kit::test::{ClickOptions, TestWindowExt as _};
    use gpui_kit::{Focusable as _, Keystroke, ScrollDelta, TestAppContext, point, px};

    use super::*;
    use crate::system::{OpenCell, PickList, harness};

    fn headings() -> Vec<(&'static str, DraftWidth)> {
        vec![("Column", DraftWidth::Word), ("Type", DraftWidth::Word), ("Not null", DraftWidth::Short), ("Comment", DraftWidth::Rest)]
    }

    fn row(name: &'static str, kind: DraftCell) -> DraftRow {
        DraftRow::new(vec![DraftCell::text(name), kind, DraftCell::tick(name == "id"), DraftCell::empty()])
    }

    /// The words said in an empty sheet stay under its headings, however
    /// narrow and low it is.
    #[gpui_kit::test]
    fn an_empty_sheets_words_never_lie_over_its_headings(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 260., 90., |_, _| {
            DraftSheet::new("keys", headings(), Vec::new())
                .roomy()
                .nothing("No foreign keys: no column has to match a row of another table.")
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let (head, said) = (window.find("keys-head-0").bounds(), window.find("keys-nothing").bounds());
            assert!(said.top() >= head.bottom(), "{said:?} under {head:?}");
        });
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

    fn on_a_page(id: &'static str, kind: &'static str) -> DraftSheet {
        let headings = vec![("Key", DraftWidth::Mark), ("Name", DraftWidth::Word), ("Type", DraftWidth::Word), ("Points to", DraftWidth::Word), ("Comment", DraftWidth::Rest)];
        let cells = |name: &'static str, target: &'static str| {
            vec![DraftCell::keys(name == "id", target), DraftCell::name(name), DraftCell::data_type(kind), DraftCell::target(target).if_empty("Points to no table"), DraftCell::text("When the customer paid")]
        };
        let rows = vec![DraftRow::new(cells("id", "")), DraftRow::new(cells("placed_by", "customers.id")).changed(), DraftRow::new(cells("old", "")).dropped()];
        DraftSheet::new(id, headings, rows).numbered().roomy()
    }

    /// On a page of its own every line has its bin, wherever the selection is;
    /// a dropped line has the way back in the same place.
    #[gpui_kit::test]
    fn every_line_of_a_page_has_its_bin(cx: &mut TestAppContext) {
        let told = Rc::new(RefCell::new(Vec::new()));
        let seen = told.clone();
        let window = harness::mount_sized(cx, 1200., 400., move |_, _| {
            let (drops, undos) = (seen.clone(), seen.clone());
            on_a_page("cols", "bigint")
                .on_drop_line(move |ix, _, _| drops.borrow_mut().push(("drop", ix)))
                .on_undo(move |ix, _, _| undos.borrow_mut().push(("undo", ix)))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let (bin, back) = (window.find("cols-drop-0"), window.find("cols-undo-2"));
            assert_eq!((bin.label(), back.label()), (Some("Drop id"), Some("Keep old")));
            assert_eq!(bin.bounds().left(), back.bounds().left());
            assert!(window.try_find("cols-drop-1").is_some() && window.try_find("cols-undo-1").is_some());
            assert!(window.try_find("cols-undo-0").is_none() && window.try_find("cols-drop-2").is_none());
        });
        for part in ["cols-drop-0", "cols-undo-2"] {
            harness::act(cx, window, |window, cx| window.click(part, cx));
        }
        assert_eq!(*told.borrow(), [("drop", 0), ("undo", 2)]);
    }

    /// A long name narrows before the type beside it is cut.
    #[gpui_kit::test]
    fn a_long_name_gives_way_to_the_type(cx: &mut TestAppContext) {
        // Room for the name's least and the type in a wide fallback font too.
        let window = harness::mount_sized(cx, 480., 300., |_, _| {
            let headings = vec![("Name", DraftWidth::Word), ("Type", DraftWidth::Word), ("Comment", DraftWidth::Rest)];
            let rows = vec![DraftRow::new(vec![
                DraftCell::name("customer_reference_number_of_the_shipping_address"),
                DraftCell::data_type("timestamp(6) with time zone"),
                DraftCell::text("When"),
            ])];
            DraftSheet::new("cols", headings, rows).roomy().gives_way(0).into_any_element()
        });
        // The first frame says the width; the next is drawn for it.
        for _ in 0..3 {
            harness::look(cx, window, |_, _| {});
        }
        harness::look(cx, window, |window, _| {
            let (name, kind, all) = (window.find("cols-cell-0-0").bounds(), window.find("cols-cell-0-1").bounds(), window.find("cols").bounds());
            assert!(kind.right() <= all.right(), "the type is whole: {kind:?} in {all:?}");
            assert!(name.size.width >= px(100.), "the name keeps its least: {name:?}");
        });
    }

    /// Too narrow for its columns, the bins and the way back still stand at
    /// the edge in sight and work, wherever it is scrolled to.
    #[gpui_kit::test]
    fn the_bins_stay_in_sight_on_a_narrow_page(cx: &mut TestAppContext) {
        let told = Rc::new(RefCell::new(Vec::new()));
        let seen = told.clone();
        let window = harness::mount_sized(cx, 500., 400., move |_, _| {
            let (drops, undos, cells) = (seen.clone(), seen.clone(), seen.clone());
            on_a_page("cols", "timestamp(6) with time zone")
                .on_drop_line(move |ix, _, _| drops.borrow_mut().push(("drop", ix)))
                .on_undo(move |ix, _, _| undos.borrow_mut().push(("undo", ix)))
                .on_cell(move |ix, _, _, _, _| cells.borrow_mut().push(("cell", ix)))
                .into_any_element()
        });
        for scrolled in [0., -120., -3_000.] {
            harness::act(cx, window, |window, cx| window.scroll("cols", ScrollDelta::Pixels(point(px(scrolled), px(0.))), cx));
            harness::look(cx, window, |_, _| {});
            harness::look(cx, window, |window, _| {
                for part in ["cols-drop-0", "cols-undo-2"] {
                    let at = window.find(part).bounds();
                    assert!(at.right() <= px(500.) && at.left() >= px(440.), "{part} after {scrolled}: {at:?}");
                }
            });
            for part in ["cols-drop-0", "cols-undo-2"] {
                harness::act(cx, window, |window, cx| window.click(part, cx));
            }
            assert_eq!(told.borrow_mut().split_off(0), [("drop", 0), ("undo", 2)], "and no cell under them");
        }
        // Back by the wheel over the bins: it isn't kept from the table.
        harness::act(cx, window, |window, cx| window.scroll("cols-end-0", ScrollDelta::Pixels(point(px(3_000.), px(0.))), cx));
        harness::look(cx, window, |_, _| {});
        harness::look(cx, window, |window, _| assert!(window.find("cols-cell-0-0").bounds().left() >= px(0.)));
        for press in [ClickOptions::new().with_count(2), ClickOptions::new().with_offset(point(px(1.), px(1.)))] {
            harness::act(cx, window, move |window, cx| window.click_with_options("cols-end-0", press, cx));
        }
        assert!(told.borrow().iter().all(|(what, _)| *what != "cell"), "{told:?}");
    }

    /// The line's menu opens over its buttons too, and the cell a line begins
    /// with, or one past the edge, comes clear of them.
    #[gpui_kit::test]
    fn the_buttons_hide_neither_the_menu_nor_the_selection(cx: &mut TestAppContext) {
        let (at, told) = (Rc::new(RefCell::new(4)), Rc::new(RefCell::new(Vec::new())));
        let (shown, seen) = (at.clone(), told.clone());
        let window = harness::mount_sized(cx, 500., 400., move |_, _| {
            let (cells, menus) = (seen.clone(), seen.clone());
            on_a_page("cols", "timestamp(6) with time zone")
                .selected(0, *shown.borrow())
                .on_drop_line(|_, _, _| {})
                .on_undo(|_, _, _| {})
                .on_cell(move |ix, at, times, _, _| cells.borrow_mut().push(format!("cell {ix} {at} {times}")))
                .menu(move |ix, menu, _, _| {
                    menus.borrow_mut().push(format!("menu {ix}"));
                    menu
                })
                .into_any_element()
        });
        for _ in 0..2 {
            harness::look(cx, window, |_, _| {});
        }
        harness::look(cx, window, |window, _| {
            let (last, end) = (window.find("cols-cell-0-4").bounds(), window.find("cols-end-0").bounds());
            assert!(last.right() <= end.left() + px(1.), "{last:?} beside {end:?}");
        });
        harness::act(cx, window, |window, cx| window.right_click("cols-end-1", cx));
        for said in ["cell 1 1 0", "menu 1"] {
            assert!(told.borrow().iter().any(|told| told == said), "{said} in {told:?}");
        }
        *at.borrow_mut() = 1;
        harness::look(cx, window, |_, _| {});
        harness::look(cx, window, |window, _| assert!(window.find("cols-cell-0-0").bounds().left() >= px(0.), "at its beginning"));
    }

    /// The keys a column is part of are said, not only coloured, and each
    /// value stands under its heading.
    #[gpui_kit::test]
    fn a_page_says_its_keys_and_lines_up(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 1200., 400., |_, _| on_a_page("cols", "bigint").into_any_element());
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("cols-cell-0-0").label(), Some("Key: primary key"));
            assert_eq!(window.find("cols-cell-1-0").label(), Some("Key: foreign key to customers.id"));
            assert_eq!(window.find("cols-cell-2-3").label(), Some("Points to: empty"));
            for at in 0..5 {
                let (head, cell) = (window.find(SharedString::from(format!("cols-head-{at}"))).bounds(), window.find(SharedString::from(format!("cols-cell-1-{at}"))).bounds());
                assert!(head.left() >= cell.left() && head.left() <= cell.left() + px(12.), "{at}: {head:?} over {cell:?}");
            }
        });
    }

    /// A column is as wide as its longest value; its edge, dragged, says
    /// otherwise, and that is kept.
    #[gpui_kit::test]
    fn columns_are_as_wide_as_what_they_hold(cx: &mut TestAppContext) {
        let widths = DraftWidths::default();
        let window = harness::mount_sized(cx, 1400., 400., move |_, _| {
            v_flex().size_full().child(on_a_page("long", "timestamp(6) with time zone").keeps(&widths)).child(on_a_page("short", "date")).into_any_element()
        });
        let wide = |cx: &mut TestAppContext, id: &'static str| harness::look(cx, window, |window, _| window.find(id).bounds().size.width);
        let (long, short) = (wide(cx, "long-cell-0-2"), wide(cx, "short-cell-0-2"));
        assert!(long > short + px(40.), "{long:?} and {short:?}");
        let edge = harness::look(cx, window, |window, _| window.find("long-edge-2").bounds().center());
        harness::act(cx, window, |window, cx| window.drag(edge, point(edge.x + px(60.), edge.y), cx));
        let now = wide(cx, "long-cell-0-2");
        assert!(now > long + px(50.) && now < long + px(70.), "from {long:?} to {now:?}");
    }

    /// Too wide for the page it scrolls sideways, and a cell the selection
    /// goes to comes into view.
    #[gpui_kit::test]
    fn a_selected_cell_comes_into_view_sideways(cx: &mut TestAppContext) {
        let at = Rc::new(RefCell::new(0));
        let shown = at.clone();
        let window = harness::mount_sized(cx, 400., 300., move |_, _| on_a_page("cols", "timestamp(6) with time zone").selected(0, *shown.borrow()).into_any_element());
        let left = |cx: &mut TestAppContext| harness::look(cx, window, |window, _| window.find("cols-cell-0-0").bounds().left());
        let first = left(cx);
        *at.borrow_mut() = 4;
        harness::look(cx, window, |_, _| {});
        harness::look(cx, window, |window, _| {
            let last = window.find("cols-cell-0-4").bounds();
            assert!(last.left() >= px(0.) && last.right() <= px(401.), "{last:?}");
        });
        assert!(left(cx) < first);
        *at.borrow_mut() = 0;
        harness::look(cx, window, |_, _| {});
        assert_eq!(left(cx), first);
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
