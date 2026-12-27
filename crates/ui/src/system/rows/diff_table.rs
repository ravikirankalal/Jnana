//! DiffTable: the diff table, only the rows and columns a commit will change,
//! read-only, in the grid's look (board `edit-flow`, in the grid's place). A
//! row can say who changed it and offer Undo; a cell can take you back to
//! it. The
//! key first, then the columns that change: an edited cell is "old → new" (old
//! muted), its other cells muted; a new row says "+" and what was typed,
//! `default` where the database fills it; a row to delete is red and struck
//! through. What fits no column is in a last "also set" one. A value too long
//! is cut, whole on hover. Ten rows show; more scroll under a header that
//! stays, and only the rows in view are built. Many columns scroll sideways.
//!
//! Not here: a text's added and removed lines (`LineDiff`, in `agent/`),
//! editing or undoing itself (the grid's), the counts above it
//! (`ChangeCounts`), and the SQL (beside it).

use std::rc::Rc;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window, div, prelude::FluentBuilder as _, px, relative, rems, uniform_list,
};

use crate::AppIcon;
use crate::system::{IconButton, Tone, words};

/// The grid's compact row (px) and how many show before scrolling.
const ROW: f32 = 22.;
const SHOWN: usize = 10;
/// Widths (rem): the kind's mark, the key, a column, "also set".
const MARK: f32 = 1.6;
const KEY: f32 = 4.;
const COLUMN: f32 = 8.5;
const ALSO: f32 = 9.;
const BY: f32 = 5.;
const UNDO: f32 = 2.;

/// What a row in the commit does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DiffKind {
    Edit,
    Insert,
    Delete,
}

impl DiffKind {
    /// Its mark, its colour and its verb: the same wherever a change is told.
    pub(crate) fn mark(self) -> (AppIcon, Tone, &'static str) {
        match self {
            DiffKind::Edit => (AppIcon::Write, Tone::Warning, "Edit"),
            DiffKind::Insert => (AppIcon::Add, Tone::Success, "Insert"),
            DiffKind::Delete => (AppIcon::Delete, Tone::Danger, "Delete"),
        }
    }
}

/// A cell of a changing row. `None` is NULL.
#[derive(Clone)]
pub enum DiffCell {
    /// A value the commit leaves alone (the key, or a column another row
    /// changes).
    Same(Option<SharedString>),
    Edit { old: Option<SharedString>, new: Option<SharedString> },
    /// A new row's typed value.
    Set(Option<SharedString>),
    /// A new row's column left to the database.
    Default,
}

#[derive(Clone)]
pub struct DiffRow {
    kind: DiffKind,
    cells: Vec<DiffCell>,
    also: Option<SharedString>,
    by: Option<SharedString>,
    failed: bool,
    undo_label: Option<SharedString>,
}

impl DiffRow {
    /// `cells`: one per column of the table.
    pub fn new(kind: DiffKind, cells: Vec<DiffCell>) -> Self {
        Self { kind, cells, also: None, by: None, failed: false, undo_label: None }
    }

    /// Who made the change, where more than one did ("You", "RaviBot").
    pub fn by(mut self, who: impl Into<SharedString>) -> Self {
        self.by = Some(who.into());
        self
    }

    /// What else a new row sets, in columns the table doesn't have.
    pub fn also(mut self, also: impl Into<SharedString>) -> Self {
        self.also = Some(also.into());
        self
    }

    /// What this row's Undo takes back, when it is more than this row.
    pub fn undo_label(mut self, label: impl Into<SharedString>) -> Self {
        self.undo_label = Some(label.into());
        self
    }

    /// The row the server refused.
    pub fn failed(mut self) -> Self {
        self.failed = true;
        self
    }
}

type OnUndo = Rc<dyn Fn(usize, &mut Window, &mut App)>;
type OnCell = Rc<dyn Fn(usize, usize, &mut Window, &mut App)>;

/// What a row's cells and Undo do.
#[derive(Clone, Default)]
struct Handlers {
    undo: Option<OnUndo>,
    cell: Option<OnCell>,
}

#[derive(IntoElement)]
pub struct DiffTable {
    id: SharedString,
    columns: Vec<SharedString>,
    rows: Vec<DiffRow>,
    handlers: Handlers,
}

impl DiffTable {
    /// `columns`: the key, then the columns that change. Parts: `{id}-row-{n}`.
    pub fn new(id: impl Into<SharedString>, columns: Vec<SharedString>) -> Self {
        Self { id: id.into(), columns, rows: Vec::new(), handlers: Handlers::default() }
    }

    pub fn row(mut self, row: DiffRow) -> Self {
        self.rows.push(row);
        self
    }

    /// Undo on each row (`{id}-undo-{n}`), told the row's place.
    pub fn on_undo(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.handlers.undo = Some(Rc::new(handler));
        self
    }

    /// A click on a cell, told its row and column (to go back to it).
    pub fn on_cell(mut self, handler: impl Fn(usize, usize, &mut Window, &mut App) + 'static) -> Self {
        self.handlers.cell = Some(Rc::new(handler));
        self
    }
}

/// A value as said: NULL and the empty string told apart.
fn said(value: &Option<SharedString>) -> SharedString {
    match value {
        None => "NULL".into(),
        Some(v) if v.is_empty() => "empty".into(),
        Some(v) => v.clone(),
    }
}

fn full(cell: &DiffCell) -> String {
    match cell {
        DiffCell::Same(v) | DiffCell::Set(v) => said(v).to_string(),
        DiffCell::Edit { old, new } => format!("{} → {}", said(old), said(new)),
        DiffCell::Default => "default".into(),
    }
}

/// A value: NULL and empty in italics, so neither reads as text typed.
/// `part`: which of the cell's values it is, so an edit's two are two nodes.
fn value(part: &'static str, v: &Option<SharedString>) -> gpui_kit::Div {
    let special = v.as_ref().is_none_or(|v| v.is_empty());
    div().min_w_0().truncate().when(special, |d| d.italic()).child(words(said(v)).id(part))
}

fn width(column: usize) -> f32 {
    if column == 0 { KEY } else { COLUMN }
}

fn draw(id: &SharedString, ix: usize, row: &DiffRow, columns: &[SharedString], (also, by): (bool, bool), handlers: &Handlers, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let deleted = row.kind == DiffKind::Delete;
    let (icon, tone, verb) = row.kind.mark();
    let (icon, tone) = if row.failed { (AppIcon::Error, Tone::Danger) } else { (icon, tone) };
    let spoken = columns.iter().zip(&row.cells).map(|(name, cell)| format!("{name} {}", full(cell))).collect::<Vec<_>>().join(", ");
    let mut line = h_flex()
        .id(SharedString::from(format!("{id}-row-{ix}")))
        .test_support()
        .aria_label(format!("{}{verb}: {spoken}", if row.failed { "Failed. " } else { "" }))
        .relative()
        .h(px(ROW))
        .border_b_1()
        .border_color(theme.table_row_border)
        .when(deleted, |line| line.bg(theme.danger.opacity(0.13)))
        .child(h_flex().flex_none().w(rems(MARK)).justify_center().text_color(tone.fg(cx)).child(Icon::new(icon).xsmall()));
    for (column, cell) in row.cells.iter().enumerate() {
        let body = match cell {
            DiffCell::Same(v) => value("value", v).when(!deleted && column > 0, |d| d.text_color(muted)).into_any_element(),
            DiffCell::Set(v) => value("value", v).into_any_element(),
            DiffCell::Default => div().italic().text_color(muted).child(words("default")).into_any_element(),
            // The old value gives way first: the new one is what's decided.
            DiffCell::Edit { old, new } => h_flex()
                .min_w_0()
                .gap_1()
                .items_center()
                .child(value("old", old).max_w(relative(0.4)).text_color(muted))
                .child(div().flex_none().text_color(muted).child("→"))
                .child(value("new", new))
                .into_any_element(),
        };
        let whole = SharedString::from(full(cell));
        let go = handlers.cell.clone();
        line = line.child(
            h_flex()
                .id(SharedString::from(format!("{id}-cell-{ix}-{column}")))
                .test_support()
                .when_some(go, |c, go| c.cursor_pointer().on_click(move |_, window, cx| go(ix, column, window, cx)))
                .flex_none()
                .w(rems(width(column)))
                .h_full()
                .px_2()
                .items_center()
                .overflow_hidden()
                .font_family(theme.mono_font_family.clone())
                .when(deleted, |c| c.line_through().text_color(muted))
                .tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
                .child(body),
        );
    }
    if also {
        let text = row.also.clone().unwrap_or_default();
        let whole = text.clone();
        line = line.child(
            h_flex()
                .id(SharedString::from(format!("{id}-also-{ix}")))
                .flex_none()
                .w(rems(ALSO))
                .h_full()
                .px_2()
                .items_center()
                .text_color(muted)
                .tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
                .child(div().min_w_0().truncate().child(words(text))),
        );
    }
    if by {
        line = line.child(div().flex_none().w(rems(BY)).px_2().truncate().text_color(muted).child(words(row.by.clone().unwrap_or_default())));
    }
    if let Some(undo) = handlers.undo.clone() {
        let label = row.undo_label.clone().unwrap_or_else(|| format!("Undo this {}", verb.to_lowercase()).into());
        line = line.child(
            h_flex().flex_none().w(rems(UNDO)).justify_center().child(
                IconButton::new(SharedString::from(format!("{id}-undo-{ix}")), AppIcon::Reset, label)
                    .on_click(move |_, window, cx| undo(ix, window, cx)),
            ),
        );
    }
    // The row the server refused stands apart from the rows to delete.
    line.children(row.failed.then(|| div().absolute().left_0().top_0().bottom_0().w(px(2.)).bg(theme.danger))).into_any_element()
}

impl RenderOnce for DiffTable {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let id = self.id;
        let also = self.rows.iter().any(|r| r.also.is_some());
        let by = self.rows.iter().any(|r| r.by.is_some());
        let handlers = self.handlers;
        let total = MARK
            + KEY
            + COLUMN * self.columns.len().saturating_sub(1) as f32
            + if also { ALSO } else { 0. }
            + if by { BY } else { 0. }
            + if handlers.undo.is_some() { UNDO } else { 0. };
        let count = self.rows.len();
        let mut header = h_flex()
            .h(px(24.))
            .flex_none()
            .bg(theme.table_head)
            .border_b_1()
            .border_color(theme.border)
            .text_color(theme.table_head_foreground)
            .child(div().flex_none().w(rems(MARK)));
        for (column, name) in self.columns.iter().enumerate() {
            header = header.child(div().flex_none().w(rems(width(column))).px_2().truncate().child(words(name.clone()).id(SharedString::from(format!("{id}-head-{column}")))));
        }
        if also {
            header = header.child(div().flex_none().w(rems(ALSO)).px_2().child(words("also set")));
        }
        if by {
            header = header.child(div().flex_none().w(rems(BY)).px_2().child(words("by")));
        }
        let (rows, columns, list_id) = (Rc::new(self.rows), Rc::new(self.columns), id.clone());
        let list = uniform_list(SharedString::from(format!("{id}-rows")), count, move |range, _, cx| {
            range.map(|ix| draw(&list_id, ix, &rows[ix], &columns, (also, by), &handlers, cx)).collect::<Vec<_>>()
        })
        .h(px(ROW * count.min(SHOWN) as f32));
        div()
            .id(id)
            .test_support()
            .w_full()
            .overflow_x_scroll()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .text_xs()
            .child(v_flex().w(rems(total)).child(header).child(list))
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::TestAppContext;

    use super::*;
    use crate::system::harness;

    fn row(kind: DiffKind, key: usize, cell: DiffCell) -> DiffRow {
        DiffRow::new(kind, vec![DiffCell::Same(Some(key.to_string().into())), cell])
    }

    /// Each row says what it does, NULL and empty apart; a long set keeps ten
    /// rows' height and builds only what is in view.
    #[gpui_kit::test]
    fn it_shows_only_the_changes_and_builds_only_what_is_in_view(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 600., 600., |_, _| {
            let columns = || vec![SharedString::from("id"), SharedString::from("note")];
            let edit = DiffCell::Edit { old: None, new: Some("".into()) };
            let mut long = DiffTable::new("long", columns());
            for n in 0..500 {
                long = long.row(row(DiffKind::Delete, n, DiffCell::Same(Some("x".into()))));
            }
            v_flex()
                .child(DiffTable::new("few", columns()).row(row(DiffKind::Edit, 1, edit)).row(row(DiffKind::Insert, 2, DiffCell::Default)))
                .child(long)
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("few-row-0").label(), Some("Edit: id 1, note NULL → empty"));
            assert_eq!(window.find("few-row-1").label(), Some("Insert: id 2, note default"));
            assert!(window.try_find("long-row-0").is_some());
            assert!(window.try_find("long-row-400").is_none(), "out of view, not built");
            assert!(window.find("long").bounds().size.height < px(ROW * 13.));
        });
    }

    /// Undo and a cell say which row and column; who changed a row is shown.
    #[gpui_kit::test]
    fn a_row_can_be_undone_and_a_cell_gone_to(cx: &mut TestAppContext) {
        let (undone, gone) = (Rc::new(std::cell::Cell::new(None)), Rc::new(std::cell::Cell::new(None)));
        let (u, g) = (undone.clone(), gone.clone());
        let window = harness::mount_sized(cx, 600., 200., move |_, _| {
            let (u, g) = (u.clone(), g.clone());
            DiffTable::new("t", vec![SharedString::from("id"), SharedString::from("note")])
                .row(row(DiffKind::Edit, 1, DiffCell::Same(Some("x".into()))).by("RaviBot"))
                .row(row(DiffKind::Delete, 2, DiffCell::Same(None)).undo_label("Undo this delete, and 1 more"))
                .on_undo(move |ix, _, _| u.set(Some(ix)))
                .on_cell(move |ix, column, _, _| g.set(Some((ix, column))))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert!(harness::labels(window).iter().any(|l| l == "RaviBot"));
            assert_eq!(window.find("t-undo-0").label(), Some("Undo this edit"));
            assert_eq!(window.find("t-undo-1").label(), Some("Undo this delete, and 1 more"));
        });
        harness::act(cx, window, |window, cx| {
            window.click("t-undo-0", cx);
            window.click("t-cell-0-1", cx);
        });
        assert_eq!((undone.get(), gone.get()), (Some(0), Some((0, 1))));
    }
}
