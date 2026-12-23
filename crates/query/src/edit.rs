//! Edit mode of a table tab's grid: the pending changes ([`EditSession`]),
//! the strip over the grid, the Review dialog with the plan that runs (SQL
//! with placeholders and its bound values, plus a literal preview for
//! copying), and the prompt when leaving edit mode with changes.
//!
//! Nothing reaches the server until Review › Apply, which runs the reviewed
//! plan in one transaction ([`jnana_db::UserSession::apply_edits`]); an
//! error rolls it all back and the dialog says so.

use std::collections::{BTreeMap, BTreeSet};

use gpui_kit::base::TestSupportExt as _;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    App, Context, Entity, EventEmitter, FocusHandle, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _,
    Window, div, prelude::FluentBuilder as _, px, rems,
};
use gpui_kit::Task;
use gpui_kit::component::tab::{Tab, TabBar};
use jnana_db::sql::{EditPlan, RowChange, TableRef};
use jnana_db::{BindError, Engine, LiteralStyle};
use jnana_ui::AppIcon;

/// The changes made in edit mode and not yet applied. Rows are data rows
/// of the grid (their order as fetched), columns data columns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditSession {
    target: TableRef,
    /// The primary key's data columns.
    key_columns: Vec<usize>,
    /// Data row → column → new value (`None` is NULL).
    updates: BTreeMap<usize, BTreeMap<usize, Option<String>>>,
    deleted: BTreeSet<usize>,
    /// New rows: column → value; a column left out takes its default.
    inserts: Vec<BTreeMap<usize, Option<String>>>,
    /// Each new row's own number (`new1`, `new2`…), beside `inserts`: never
    /// reused, so an agent's names for them don't shift.
    new_ids: Vec<usize>,
    last_new_id: usize,
}

impl EditSession {
    pub fn new(target: TableRef, key_columns: Vec<usize>) -> Self {
        Self { target, key_columns, updates: BTreeMap::new(), deleted: BTreeSet::new(), inserts: Vec::new(), new_ids: Vec::new(), last_new_id: 0 }
    }

    /// New row `ix`'s own number.
    pub fn new_id(&self, ix: usize) -> Option<usize> {
        self.new_ids.get(ix).copied()
    }

    /// The new row numbered `id`, if it still waits.
    pub fn new_index(&self, id: usize) -> Option<usize> {
        self.new_ids.iter().position(|x| *x == id)
    }

    pub fn target(&self) -> &TableRef {
        &self.target
    }

    pub fn key_columns(&self) -> &[usize] {
        &self.key_columns
    }

    /// Sets a fetched cell; setting it back to `original` drops the edit.
    pub fn set_cell(&mut self, row: usize, col: usize, value: Option<String>, original: Option<&str>) {
        let row_edits = self.updates.entry(row).or_default();
        if value.as_deref() == original {
            row_edits.remove(&col);
        } else {
            row_edits.insert(col, value);
        }
        if row_edits.is_empty() {
            self.updates.remove(&row);
        }
    }

    /// The new value of a fetched cell, if it was edited.
    pub fn edited(&self, row: usize, col: usize) -> Option<&Option<String>> {
        self.updates.get(&row).and_then(|r| r.get(&col))
    }

    /// Every edited cell of a fetched row: (data row, column, new value).
    pub fn edited_cells(&self) -> impl Iterator<Item = (usize, usize, &Option<String>)> {
        self.updates.iter().flat_map(|(r, cols)| cols.iter().map(move |(c, v)| (*r, *c, v)))
    }

    /// The data rows marked for deletion.
    pub fn deleted_rows(&self) -> impl Iterator<Item = usize> + '_ {
        self.deleted.iter().copied()
    }

    /// A new row's values set so far: (column, value).
    pub fn new_row_values(&self, ix: usize) -> impl Iterator<Item = (usize, &Option<String>)> {
        self.inserts.get(ix).into_iter().flat_map(|r| r.iter().map(|(c, v)| (*c, v)))
    }

    /// Whether a fetched row has unsaved changes (edited or deleted).
    pub fn row_changed(&self, row: usize) -> bool {
        self.deleted.contains(&row) || self.updates.contains_key(&row)
    }

    pub fn is_deleted(&self, row: usize) -> bool {
        self.deleted.contains(&row)
    }

    pub fn set_deleted(&mut self, row: usize, deleted: bool) {
        if deleted {
            self.deleted.insert(row);
        } else {
            self.deleted.remove(&row);
        }
    }

    /// Adds an empty new row (every column at its default); returns its index.
    pub fn add_row(&mut self) -> usize {
        self.inserts.push(BTreeMap::new());
        self.last_new_id += 1;
        self.new_ids.push(self.last_new_id);
        self.inserts.len() - 1
    }

    pub fn remove_new_row(&mut self, ix: usize) {
        if ix < self.inserts.len() {
            self.inserts.remove(ix);
            self.new_ids.remove(ix);
        }
    }

    pub fn new_rows(&self) -> usize {
        self.inserts.len()
    }

    /// A new row's value: `None` while the column keeps its default.
    pub fn new_value(&self, ix: usize, col: usize) -> Option<&Option<String>> {
        self.inserts.get(ix).and_then(|r| r.get(&col))
    }

    /// Sets a new row's value; `default` puts the column back to its default.
    pub fn set_new_value(&mut self, ix: usize, col: usize, value: Option<String>, default: bool) {
        if let Some(row) = self.inserts.get_mut(ix) {
            if default {
                row.remove(&col);
            } else {
                row.insert(col, value);
            }
        }
    }

    /// One per changed row: an edited row, a deleted one (its edits don't
    /// count) or a new one.
    pub fn change_count(&self) -> usize {
        self.updates.keys().filter(|r| !self.deleted.contains(r)).count() + self.deleted.len() + self.inserts.len()
    }

    pub fn has_changes(&self) -> bool {
        self.change_count() > 0
    }

    pub fn discard(&mut self) {
        self.updates.clear();
        self.deleted.clear();
        self.inserts.clear();
        self.new_ids.clear();
    }

    /// The changes for [`jnana_db::Connection::apply_edits`]; `key_of` gives
    /// a fetched row's key values (in the order of the key columns).
    pub fn changes(&self, key_of: impl Fn(usize) -> Vec<Option<String>>) -> Vec<RowChange> {
        let mut out = Vec::with_capacity(self.change_count());
        for (row, cols) in &self.updates {
            if self.deleted.contains(row) {
                continue;
            }
            out.push(RowChange::Update { key: key_of(*row), values: cols.iter().map(|(c, v)| (*c, v.clone())).collect() });
        }
        for row in &self.deleted {
            out.push(RowChange::Delete { key: key_of(*row) });
        }
        for row in &self.inserts {
            out.push(RowChange::Insert { values: row.iter().map(|(c, v)| (*c, v.clone())).collect() });
        }
        out
    }
}

/// SQL shown as text outside the editor (Review's SQL, a table tab's bar),
/// in the theme's syntax palette, as the editor colours it: keyword (and a
/// type after `::`), function, string, number, comment, operator. Quoted
/// identifiers and names stay in ink. No colour of its own: all from
/// `highlight.syntax`.
pub(crate) fn sql_highlights(sql: &str, engine: Engine, cx: &App) -> Vec<(std::ops::Range<usize>, gpui_kit::HighlightStyle)> {
    use jnana_db::sql::TokenKind;
    let syntax = &cx.theme().highlight_theme;
    let style = |name: &str| syntax.style(name).unwrap_or_default();
    let (keyword, function, string, number, comment, operator) =
        (style("keyword"), style("function"), style("string"), style("number"), style("comment"), style("operator"));
    jnana_db::sql::tokenize(sql, engine)
        .into_iter()
        .filter_map(|t| {
            let s = match t.kind {
                TokenKind::Keyword | TokenKind::Type => keyword,
                TokenKind::Function => function,
                TokenKind::String => string,
                TokenKind::Number => number,
                TokenKind::Comment => comment,
                TokenKind::Operator => operator,
                _ => return None,
            };
            Some((t.start..t.end, s))
        })
        .collect()
}

/// "1 change", "3 changes".
pub fn changes_label(n: usize) -> String {
    if n == 1 { "1 change".to_string() } else { format!("{} changes", jnana_db::fmt::count(n as u64)) }
}

// ---------------------------------------------------------------------------
// Review dialog
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewEvent {
    Apply,
    /// Closed without applying (Cancel or Esc); the changes stay pending.
    Cancel,
}

/// How a Review ended, for an agent that asked for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewResult {
    /// Apply wrote the changes.
    Applied,
    /// The pending changes were discarded (the strip's Discard, Done ›
    /// Discard, or Discard before the table query ran again).
    Discarded,
    /// Review closed without applying; the changes stay pending.
    Cancelled,
    /// The user pressed Apply and it failed; Review is still open.
    ApplyFailed,
}

/// Why the last Apply wrote nothing, or may have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyFailure {
    /// The server's words.
    pub error: String,
    /// The COMMIT's outcome is unknown: it may or may not have been written.
    pub unknown: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewOutcome {
    pub outcome: ReviewResult,
    pub at: chrono::DateTime<chrono::Local>,
    /// Changed rows written (Applied), else 0.
    pub rows_written: usize,
    /// The failed Apply these changes are still waiting after (kept when the
    /// user then cancels or discards).
    pub failure: Option<ApplyFailure>,
}

impl ReviewOutcome {
    pub fn new(outcome: ReviewResult, rows_written: usize) -> Self {
        Self { outcome, at: chrono::Local::now(), rows_written, failure: None }
    }
}

/// What the Review dialog's SQL box shows (copy C2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewView {
    /// What runs: each statement with its placeholders, then its values.
    SqlAndValues,
    /// The literal preview, for copying (never run).
    Literal,
}

/// How long "Copied" stays before Copy comes back (the inspector's pattern).
const COPIED_FOR: std::time::Duration = std::time::Duration::from_secs(2);

/// The Review dialog's body: the plan that runs on Apply, and how the last
/// Apply ended.
pub struct ReviewPanel {
    engine: Engine,
    /// "3 changes to public.orders on orders (Production), in one
    /// transaction. Values are sent separately from the SQL."
    summary: SharedString,
    /// The plan Apply runs; a value that can't be bound stops it here.
    plan: Result<EditPlan, BindError>,
    style: LiteralStyle,
    view: ReviewView,
    copied: Option<Task<()>>,
    applying: bool,
    error: Option<SharedString>,
    /// The error is of a COMMIT whose outcome never came.
    unknown: bool,
    /// Apply's and Cancel's focus: ↵ answers only on the one the user put
    /// the keyboard on (set when the dialog opens).
    keys: Option<(FocusHandle, FocusHandle)>,
    /// The SQL box's text width, measured each frame: long lines wrap to
    /// it with a hanging indent (ReviewBinds). Zero until first drawn.
    sql_width: std::rc::Rc<std::cell::Cell<gpui_kit::Pixels>>,
}

/// Columns a wrapped SQL line's continuation rows are indented by.
const HANGING_INDENT: u32 = 4;

/// The SQL box's text size: 12.5 px on 20 px lines, as the board's SQL box.
const SQL_TEXT_REMS: f32 = 0.8333;

impl EventEmitter<ReviewEvent> for ReviewPanel {}

impl ReviewPanel {
    pub fn new(engine: Engine, summary: impl Into<SharedString>, plan: Result<EditPlan, BindError>, style: LiteralStyle) -> Self {
        Self {
            engine,
            summary: summary.into(),
            plan,
            style,
            view: ReviewView::SqlAndValues,
            copied: None,
            applying: false,
            error: None,
            unknown: false,
            keys: None,
            sql_width: Default::default(),
        }
    }

    /// The plan Apply runs (`None` when a value can't be bound).
    pub fn plan(&self) -> Option<&EditPlan> {
        self.plan.as_ref().ok()
    }

    /// The text of the view on show: the SQL and values, or the literal preview.
    pub fn text(&self, view: ReviewView) -> Option<String> {
        let plan = self.plan.as_ref().ok()?;
        Some(match view {
            ReviewView::SqlAndValues => plan.bound_script_with(self.style),
            ReviewView::Literal => plan.literal_script(self.style),
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn view(&self) -> ReviewView {
        self.view
    }

    pub fn set_view(&mut self, view: ReviewView, cx: &mut Context<Self>) {
        self.view = view;
        cx.notify();
    }

    /// Whether "Copied" shows in place of Copy.
    #[cfg(any(test, feature = "test-support"))]
    pub fn copied(&self) -> bool {
        self.copied.is_some()
    }

    /// Copies the view on show; Copy reads "Copied" for two seconds.
    pub fn copy(&mut self, cx: &mut Context<Self>) {
        let Some(text) = self.text(self.view) else { return };
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
        self.copied = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            _ = this.update(cx, |this, cx| {
                this.copied = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// The bind error's message, when a value can't be bound (copy C5).
    pub fn bind_error(&self) -> Option<String> {
        self.plan.as_ref().err().map(BindError::message)
    }

    /// Apply is running.
    pub fn is_applying(&self) -> bool {
        self.applying
    }

    pub fn set_applying(&mut self, applying: bool, cx: &mut Context<Self>) {
        self.applying = applying;
        if applying {
            self.error = None;
        }
        cx.notify();
    }

    /// The error of an Apply whose COMMIT's outcome never came: the box says
    /// unknown, never that nothing changed.
    pub fn set_unknown(&mut self, error: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.set_error(error, cx);
        self.unknown = true;
    }

    /// The server's error after everything was rolled back.
    pub fn set_error(&mut self, error: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.applying = false;
        self.unknown = false;
        let error: SharedString = error.into();
        // Not PostgreSQL's "POSITION: n" line (it is for locating, not reading).
        self.error = Some(jnana_db::error::without_position(&error).into_owned().into());
        cx.notify();
    }

    /// One line of the SQL box: SQL highlighted, a values comment muted.
    /// Either wraps to the box with a hanging indent (ReviewBinds).
    fn line(&self, line: &str, window: &Window, cx: &App) -> gpui_kit::AnyElement {
        // The values comment is SQL's comment too: the palette's comment.
        let highlights = sql_highlights(line, self.engine, cx);
        let rows = self.wrap_rows(line, window, cx);
        v_flex()
            .w_full()
            .children(rows.into_iter().map(|(range, indent)| {
                // A row's highlights, moved to its own offsets after the indent.
                let pad = indent as usize;
                let row_highlights: Vec<_> = highlights
                    .iter()
                    .filter_map(|(r, style)| {
                        let (start, end) = (r.start.max(range.start), r.end.min(range.end));
                        (start < end).then(|| (start - range.start + pad..end - range.start + pad, *style))
                    })
                    .collect();
                let text = format!("{}{}", " ".repeat(pad), &line[range]);
                div()
                    .whitespace_nowrap()
                    .child(gpui_kit::StyledText::new(SharedString::from(text)).with_highlights(row_highlights))
            }))
            .into_any_element()
    }

    /// `line`'s rows at the measured width: byte ranges and their indent in
    /// columns (the first row none, the rest [`HANGING_INDENT`]).
    fn wrap_rows(&self, line: &str, window: &Window, cx: &App) -> Vec<(std::ops::Range<usize>, u32)> {
        let width = self.sql_width.get();
        if width <= gpui_kit::px(0.) || line.is_empty() {
            return vec![(0..line.len(), 0)];
        }
        let font = gpui_kit::font(cx.theme().mono_font_family.clone());
        let size = gpui_kit::rems(SQL_TEXT_REMS).to_pixels(window.rem_size());
        let mut wrapper = window.text_system().line_wrapper(font, size);
        let fragments = [gpui_kit::LineFragment::text(line)];
        let mut rows = Vec::new();
        let (mut start, mut indent) = (0, 0);
        for b in wrapper.wrap_line(&fragments, width, gpui_kit::IndentAdjustment::ExtraColumns(HANGING_INDENT)) {
            rows.push((start..b.ix, indent));
            start = b.ix;
            indent = b.next_indent;
        }
        rows.push((start..line.len(), indent));
        rows
    }

    fn sql_box(&self, window: &mut Window, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let text = self.text(self.view).unwrap_or_default();
        let lines: Vec<gpui_kit::AnyElement> = text.lines().map(|l| self.line(l, window, cx)).collect();
        let measured = self.sql_width.clone();
        let theme = cx.theme();
        let selected = if self.view == ReviewView::Literal { 1 } else { 0 };
        let entity = cx.entity().downgrade();
        let copy = if self.copied.is_some() {
            h_flex()
                .id("review-copied")
                .test_support()
                .flex_none()
                .px_2()
                .gap_1p5()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.success)
                .child(Icon::new(AppIcon::Copied).xsmall())
                .child("Copied")
                .into_any_element()
        } else {
            jnana_ui::IconButton::labelled("review-copy", AppIcon::Copy, "Copy")
                .tooltip("Copy the SQL shown")
                .on_click(cx.listener(|this, _, _, cx| this.copy(cx)))
                .into_any_element()
        };
        v_flex()
            .gap(rems(0.375))
            .child(
                v_flex()
                    .id("review-sql")
                    .test_support()
                    .overflow_hidden()
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .pr_1()
                            .bg(theme.tab_bar)
                            .border_b_1()
                            .border_color(theme.border)
                            .child(
                                TabBar::new("review-view")
                                    .small()
                                    .selected_index(selected)
                                    .child(Tab::new().small().label("SQL and values"))
                                    .child(Tab::new().small().label("Literal SQL"))
                                    .on_click(move |ix, _, cx| {
                                        let view = if *ix == 1 { ReviewView::Literal } else { ReviewView::SqlAndValues };
                                        _ = entity.update(cx, |this, cx| this.set_view(view, cx));
                                    }),
                            )
                            .child(copy),
                    )
                    .child(
                        v_flex()
                            .id("review-sql-body")
                            .max_h(rems(20.))
                            .overflow_y_scroll()
                            .px_3()
                            .py(rems(0.667))
                            .bg(theme.background)
                            .font_family(theme.mono_font_family.clone())
                            // 12.5 px on 20 px lines, as the board's SQL box.
                            .text_size(rems(SQL_TEXT_REMS))
                            .line_height(rems(1.3333))
                            .child(
                                v_flex()
                                    .relative()
                                    .w_full()
                                    // Measures the text width the lines wrap to;
                                    // a new width draws again.
                                    .child(
                                        gpui_kit::canvas(
                                            move |bounds, window, _| {
                                                if measured.get() != bounds.size.width {
                                                    measured.set(bounds.size.width);
                                                    window.refresh();
                                                }
                                            },
                                            |_, _, _, _| {},
                                        )
                                        .absolute()
                                        .size_full(),
                                    )
                                    .children(lines),
                            ),
                    ),
            )
            .when(self.view == ReviewView::Literal, |this| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("For copying. Jnana runs the SQL with its values bound, not this text."),
                )
            })
            .into_any_element()
    }
}

impl Render for ReviewPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bind_error = self.bind_error();
        let sql_box = bind_error.is_none().then(|| self.sql_box(window, cx));
        let theme = cx.theme();
        let can_apply = !self.applying && bind_error.is_none();
        v_flex()
            .id("review-changes")
            .gap_4()
            .child(div().text_sm().text_color(theme.muted_foreground).child(self.summary.clone()))
            .children(sql_box)
            .when_some(bind_error, |this, message| {
                this.child(
                    h_flex()
                        .id("review-bind-error")
                        .items_start()
                        .gap_2()
                        .px_3()
                        .py(rems(0.667))
                        .rounded(theme.radius)
                        .bg(theme.danger.opacity(0.12))
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.danger)
                        .child(div().flex_none().mt(rems(0.125)).child(Icon::new(AppIcon::Error).small()))
                        .child(message),
                )
            })
            .when_some(self.error.clone(), |this, error| {
                this.child(
                    v_flex()
                        .id("review-error")
                        .gap_1()
                        .px_3()
                        .py(rems(0.667))
                        .rounded(theme.radius)
                        .bg(theme.danger.opacity(0.12))
                        .text_sm()
                        .text_color(theme.danger)
                        .child(
                            h_flex()
                                .gap_2()
                                .font_weight(FontWeight::MEDIUM)
                                .child(Icon::new(AppIcon::Error).small())
                                .child(if self.unknown { "Outcome unknown. Check the data first." } else { "Rolled back. Nothing was changed." }),
                        )
                        .child(
                            div()
                                .pl(rems(1.4667))
                                .font_family(theme.mono_font_family.clone())
                                .text_xs()
                                .text_color(theme.foreground)
                                .child(error),
                        ),
                )
            })
            .child(
                DialogFooter::new()
                    .child(
                        Button::new("review-cancel")
                            .outline()
                            .label("Cancel")
                            .disabled(self.applying)
                            .when_some(self.keys.clone(), |b, (_, cancel)| b.track_focus(&cancel))
                            .on_click(cx.listener(|_, _, window, cx| {
                                cx.emit(ReviewEvent::Cancel);
                                window.close_dialog(cx);
                            })),
                    )
                    .child(
                        Button::new("review-apply")
                            .primary()
                            .label("Apply")
                            .loading(self.applying)
                            .disabled(!can_apply)
                            .when_some(self.keys.clone(), |b, (apply, _)| b.track_focus(&apply))
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(ReviewEvent::Apply))),
                    ),
            )
    }
}

/// Opens the Review dialog over `panel`.
pub fn open_review(panel: Entity<ReviewPanel>, window: &mut Window, cx: &mut App) {
    let (apply_key, cancel_key) = panel.update(cx, |p, cx| p.keys.get_or_insert_with(|| (cx.focus_handle(), cx.focus_handle())).clone());
    window.open_dialog(cx, move |dialog, _, _| {
        // 640 px, as the board's dialog.
        let cancelled = panel.clone();
        let (apply_key, cancel_key, answered) = (apply_key.clone(), cancel_key.clone(), panel.clone());
        dialog
            // ↵ never applies by itself (a dialog an agent opens may land in
            // someone's typing): it answers only on the button the user put
            // the keyboard on.
            .on_ok(move |_, window, cx| {
                if apply_key.is_focused(window) {
                    answered.update(cx, |p, cx| {
                        if !p.applying && p.bind_error().is_none() {
                            cx.emit(ReviewEvent::Apply);
                        }
                    });
                    false
                } else if cancel_key.is_focused(window) {
                    answered.update(cx, |_, cx| cx.emit(ReviewEvent::Cancel));
                    true
                } else {
                    false
                }
            })
            .w(px(640.))
            .centered()
            .close_button(false)
            .title("Review changes")
            .child(panel.clone())
            // Esc: the same as Cancel.
            .on_cancel(move |_, _, cx| {
                cancelled.update(cx, |_, cx| cx.emit(ReviewEvent::Cancel));
                true
            })
    });
}

/// "Discard 3 unsaved changes?" with Discard and Keep editing (the
/// default): before the table query runs again over unsaved grid edits.
pub fn open_discard_prompt(count: usize, on_discard: impl Fn(&mut Window, &mut App) + 'static, window: &mut Window, cx: &mut App) {
    let on_discard = std::rc::Rc::new(on_discard);
    let unsaved = if count == 1 { "1 unsaved change".to_string() } else { format!("{} unsaved changes", jnana_db::fmt::count(count as u64)) };
    let title = SharedString::from(format!("Discard {unsaved}?"));
    window.open_dialog(cx, move |dialog, _, _| {
        let discard = on_discard.clone();
        // 420 px, as the Done prompt.
        dialog.w(px(420.)).centered().close_button(false).title(title.clone()).footer(
            DialogFooter::new()
                .child(Button::new("requery-discard").outline().label("Discard").on_click(move |_, window, cx| {
                    window.close_dialog(cx);
                    discard(window, cx);
                }))
                .child(div().flex_1())
                .child(Button::new("requery-keep").primary().label("Keep editing").on_click(|_, window, cx| window.close_dialog(cx))),
        )
    });
}

/// What to do when Done is pressed with changes pending.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoneChoice {
    Review,
    Discard,
}

/// "Review 3 changes before leaving edit mode?" with Discard, Cancel and Review.
pub fn open_done_prompt(count: usize, on_choice: impl Fn(DoneChoice, &mut Window, &mut App) + 'static, window: &mut Window, cx: &mut App) {
    let on_choice = std::rc::Rc::new(on_choice);
    let title = SharedString::from(format!("Review {} before leaving edit mode?", changes_label(count)));
    window.open_dialog(cx, move |dialog, _, _| {
        let discard = on_choice.clone();
        let review = on_choice.clone();
        // 420 px, as the board's prompt.
        dialog.w(px(420.)).centered().close_button(false).title(title.clone()).footer(
            DialogFooter::new()
                .child(Button::new("done-discard").outline().label("Discard").on_click(move |_, window, cx| {
                    window.close_dialog(cx);
                    discard(DoneChoice::Discard, window, cx);
                }))
                .child(div().flex_1())
                .child(Button::new("done-cancel").outline().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                .child(Button::new("done-review").primary().label("Review").on_click(move |_, window, cx| {
                    window.close_dialog(cx);
                    review(DoneChoice::Review, window, cx);
                })),
        )
    });
}

/// The strip over the grid while editing: what is edited and that changes
/// are reviewed first; with changes, their count, Discard and Review; Done.
pub fn render_strip(
    target: &TableRef,
    changes: usize,
    on_discard: impl Fn(&mut Window, &mut App) + 'static,
    on_review: impl Fn(&mut Window, &mut App) + 'static,
    on_done: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    h_flex()
        .id("edit-strip")
        .test_support()
        .flex_none()
        // 34 px, as the board's strip.
        .h(rems(2.2667))
        .justify_between()
        .gap_2()
        .pl_3()
        .pr(rems(0.4))
        .text_xs()
        .text_color(theme.foreground)
        .bg(theme.primary.opacity(0.16))
        .border_b_1()
        .border_color(theme.border)
        .child(
            h_flex()
                .min_w_0()
                .child("Editing ")
                .child(div().font_family(theme.mono_font_family.clone()).child(SharedString::from(target.display())))
                .child(". Changes are reviewed before they run."),
        )
        .child(
            h_flex()
                .flex_none()
                .gap_1p5()
                .when(changes > 0, |this| {
                    this.child(div().pr_1().font_weight(FontWeight::MEDIUM).child(changes_label(changes)))
                        .child(Button::new("edit-discard").ghost().xsmall().label("Discard").on_click(move |_, w, cx| on_discard(w, cx)))
                        .child(Button::new("edit-review").primary().xsmall().label("Review").on_click(move |_, w, cx| on_review(w, cx)))
                        // A hairline between the changes and Done (1 px by design).
                        .child(div().mx_1().w(px(1.)).h(rems(1.0667)).bg(theme.border))
                })
                .child(Button::new("edit-done").outline().xsmall().label("Done").on_click(move |_, w, cx| on_done(w, cx))),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> EditSession {
        EditSession::new(TableRef::new("public", "orders"), vec![0])
    }

    #[test]
    fn edits_deletes_and_new_rows_count_per_row() {
        let mut s = session();
        assert!(!s.has_changes());
        s.set_cell(1, 2, Some("cancelled".into()), Some("pending"));
        s.set_cell(1, 3, Some("1".into()), Some("2"));
        assert_eq!(s.change_count(), 1, "one row");
        s.set_deleted(4, true);
        let ix = s.add_row();
        s.set_new_value(ix, 1, Some("31677".into()), false);
        assert_eq!(s.change_count(), 3);
        assert_eq!(changes_label(s.change_count()), "3 changes");
        // Back to the original value drops the edit.
        s.set_cell(1, 3, Some("2".into()), Some("2"));
        assert_eq!(s.edited(1, 3), None);
        assert_eq!(s.edited(1, 2), Some(&Some("cancelled".to_string())));
        let changes = s.changes(|row| vec![Some((row * 5).to_string())]);
        assert_eq!(
            changes,
            [
                RowChange::Update { key: vec![Some("5".into())], values: vec![(2, Some("cancelled".into()))] },
                RowChange::Delete { key: vec![Some("20".into())] },
                RowChange::Insert { values: vec![(1, Some("31677".into()))] },
            ]
        );
    }

    #[test]
    fn a_deleted_row_drops_its_edits_and_discard_clears() {
        let mut s = session();
        s.set_cell(2, 1, None, Some("x"));
        s.set_deleted(2, true);
        assert_eq!(s.change_count(), 1);
        assert!(matches!(s.changes(|_| vec![None])[..], [RowChange::Delete { .. }]));
        s.set_deleted(2, false);
        assert!(matches!(s.changes(|_| vec![None])[..], [RowChange::Update { .. }]));
        let ix = s.add_row();
        s.set_new_value(ix, 0, Some("1".into()), false);
        s.set_new_value(ix, 0, None, true);
        assert_eq!(s.new_value(ix, 0), None);
        s.remove_new_row(ix);
        s.discard();
        assert!(!s.has_changes());
        assert_eq!(changes_label(1), "1 change");
    }
}
