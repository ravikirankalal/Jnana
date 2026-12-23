//! DiffTable: the diff table, only the rows and columns a commit will change,
//! read-only, in the grid's look (board `edit-flow`, the commit dialog). The
//! key first, then the columns that change: an edited cell is "old → new" (old
//! muted), its other cells muted; a new row says "+" and what was typed,
//! `default` where the database fills it; a row to delete is red and struck
//! through. What fits no column is in a last "also set" one. A value too long
//! is cut, whole on hover. Ten rows show; more scroll under a header that
//! stays, and only the rows in view are built. Many columns scroll sideways.
//!
//! Not here: a text's added and removed lines (`LineDiff`, in `agent/`),
//! editing or undoing (the grid's), the counts above it (`ChangeCounts`), and
//! the SQL (the dialog's other tabs).

use std::rc::Rc;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window, div, prelude::FluentBuilder as _, px, relative, rems, uniform_list,
};

use crate::AppIcon;
use crate::system::{Tone, words};

/// The grid's compact row (px) and how many show before scrolling.
const ROW: f32 = 22.;
const SHOWN: usize = 10;
/// Widths (rem): the kind's mark, the key, a column, "also set".
const MARK: f32 = 1.6;
const KEY: f32 = 4.;
const COLUMN: f32 = 8.5;
const ALSO: f32 = 9.;

/// What a row in the commit does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DiffKind {
    Edit,
    Insert,
    Delete,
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
    failed: bool,
}

impl DiffRow {
    /// `cells`: one per column of the table.
    pub fn new(kind: DiffKind, cells: Vec<DiffCell>) -> Self {
        Self { kind, cells, also: None, failed: false }
    }

    /// What else a new row sets, in columns the table doesn't have.
    pub fn also(mut self, also: impl Into<SharedString>) -> Self {
        self.also = Some(also.into());
        self
    }

    /// The row the server refused.
    pub fn failed(mut self) -> Self {
        self.failed = true;
        self
    }
}

#[derive(IntoElement)]
pub struct DiffTable {
    id: SharedString,
    columns: Vec<SharedString>,
    rows: Vec<DiffRow>,
}

impl DiffTable {
    /// `columns`: the key, then the columns that change. Parts: `{id}-row-{n}`.
    pub fn new(id: impl Into<SharedString>, columns: Vec<SharedString>) -> Self {
        Self { id: id.into(), columns, rows: Vec::new() }
    }

    pub fn row(mut self, row: DiffRow) -> Self {
        self.rows.push(row);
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
fn value(v: &Option<SharedString>) -> gpui_kit::Div {
    let special = v.as_ref().is_none_or(|v| v.is_empty());
    div().min_w_0().truncate().when(special, |d| d.italic()).child(words(said(v)))
}

fn width(column: usize) -> f32 {
    if column == 0 { KEY } else { COLUMN }
}

fn draw(id: &SharedString, ix: usize, row: &DiffRow, columns: &[SharedString], also: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let deleted = row.kind == DiffKind::Delete;
    let (icon, tone, verb) = match row.kind {
        DiffKind::Edit => (AppIcon::Write, Tone::Warning, "Edit"),
        DiffKind::Insert => (AppIcon::Add, Tone::Success, "Insert"),
        DiffKind::Delete => (AppIcon::Delete, Tone::Danger, "Delete"),
    };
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
            DiffCell::Same(v) => value(v).when(!deleted && column > 0, |d| d.text_color(muted)).into_any_element(),
            DiffCell::Set(v) => value(v).into_any_element(),
            DiffCell::Default => div().italic().text_color(muted).child(words("default")).into_any_element(),
            // The old value gives way first: the new one is what's decided.
            DiffCell::Edit { old, new } => h_flex()
                .min_w_0()
                .gap_1()
                .items_center()
                .child(value(old).max_w(relative(0.4)).text_color(muted))
                .child(div().flex_none().text_color(muted).child("→"))
                .child(value(new))
                .into_any_element(),
        };
        let whole = SharedString::from(full(cell));
        line = line.child(
            h_flex()
                .id(SharedString::from(format!("{id}-cell-{ix}-{column}")))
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
    // The row the server refused stands apart from the rows to delete.
    line.children(row.failed.then(|| div().absolute().left_0().top_0().bottom_0().w(px(2.)).bg(theme.danger))).into_any_element()
}

impl RenderOnce for DiffTable {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let id = self.id;
        let also = self.rows.iter().any(|r| r.also.is_some());
        let total = MARK + KEY + COLUMN * self.columns.len().saturating_sub(1) as f32 + if also { ALSO } else { 0. };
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
            header = header.child(div().flex_none().w(rems(width(column))).px_2().truncate().child(words(name.clone())));
        }
        if also {
            header = header.child(div().flex_none().w(rems(ALSO)).px_2().child(words("also set")));
        }
        let (rows, columns, list_id) = (Rc::new(self.rows), Rc::new(self.columns), id.clone());
        let list = uniform_list(SharedString::from(format!("{id}-rows")), count, move |range, _, cx| {
            range.map(|ix| draw(&list_id, ix, &rows[ix], &columns, also, cx)).collect::<Vec<_>>()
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
}
