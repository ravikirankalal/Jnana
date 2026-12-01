//! Edit mode of a table tab's grid: the pending changes ([`EditSession`]),
//! the strip over the grid, the Review dialog with the exact SQL, and the
//! prompt when leaving edit mode with changes.
//!
//! Nothing reaches the server until Review › Apply, which runs every change
//! in one transaction ([`jnana_db::Connection::apply_edits`]); an error rolls
//! it all back and the dialog says so.

use std::collections::{BTreeMap, BTreeSet};

use gpui_kit::base::TestSupportExt as _;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    App, Context, Entity, EventEmitter, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _,
    Window, div, prelude::FluentBuilder as _, px, rems,
};
use jnana_db::Engine;
use jnana_db::sql::{RowChange, TableRef};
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
}

impl EditSession {
    pub fn new(target: TableRef, key_columns: Vec<usize>) -> Self {
        Self { target, key_columns, updates: BTreeMap::new(), deleted: BTreeSet::new(), inserts: Vec::new() }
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
        self.inserts.len() - 1
    }

    pub fn remove_new_row(&mut self, ix: usize) {
        if ix < self.inserts.len() {
            self.inserts.remove(ix);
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
}

/// The Review dialog's body: what will run, and how the last Apply ended.
pub struct ReviewPanel {
    engine: Engine,
    /// "3 changes to public.orders on orders (Production), in one transaction."
    summary: SharedString,
    sql: SharedString,
    applying: bool,
    error: Option<SharedString>,
}

impl EventEmitter<ReviewEvent> for ReviewPanel {}

impl ReviewPanel {
    pub fn new(engine: Engine, summary: impl Into<SharedString>, sql: impl Into<SharedString>) -> Self {
        Self { engine, summary: summary.into(), sql: sql.into(), applying: false, error: None }
    }

    pub fn set_applying(&mut self, applying: bool, cx: &mut Context<Self>) {
        self.applying = applying;
        if applying {
            self.error = None;
        }
        cx.notify();
    }

    /// The server's error after everything was rolled back.
    pub fn set_error(&mut self, error: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.applying = false;
        self.error = Some(error.into());
        cx.notify();
    }


}

impl Render for ReviewPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let keyword = theme.highlight_theme.style("keyword").unwrap_or_default();
        let number = theme.highlight_theme.style("number").unwrap_or_default();
        let string = theme.highlight_theme.style("string").unwrap_or_default();
        let lines: Vec<gpui_kit::AnyElement> = self
            .sql
            .lines()
            .map(|line| {
                let highlights: Vec<_> = jnana_db::sql::tokenize(line, self.engine)
                    .into_iter()
                    .filter_map(|t| match t.kind {
                        jnana_db::sql::TokenKind::Keyword => Some((t.start..t.end, keyword)),
                        jnana_db::sql::TokenKind::Number => Some((t.start..t.end, number)),
                        jnana_db::sql::TokenKind::String => Some((t.start..t.end, string)),
                        _ => None,
                    })
                    .collect();
                div()
                    .whitespace_nowrap()
                    .child(gpui_kit::StyledText::new(SharedString::from(line.to_string())).with_highlights(highlights))
                    .into_any_element()
            })
            .collect();
        v_flex()
            .id("review-changes")
            .gap_4()
            .child(div().text_sm().text_color(theme.muted_foreground).child(self.summary.clone()))
            .child(
                v_flex()
                    .id("review-sql")
                    .max_h(rems(20.))
                    .overflow_y_scroll()
                    .px_3()
                    .py(rems(0.667))
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.background)
                    .font_family(theme.mono_font_family.clone())
                    // 12.5 px on 20 px lines, as the board's SQL box.
                    .text_size(rems(0.8333))
                    .line_height(rems(1.3333))
                    .children(lines),
            )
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
                                .child("Rolled back. Nothing was changed."),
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
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("review-apply")
                            .primary()
                            .label("Apply")
                            .loading(self.applying)
                            .disabled(self.applying)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(ReviewEvent::Apply))),
                    ),
            )
    }
}

/// Opens the Review dialog over `panel`.
pub fn open_review(panel: Entity<ReviewPanel>, window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, move |dialog, _, _| {
        // 640 px, as the board's dialog.
        dialog.w(px(640.)).centered().close_button(false).title("Review changes").child(panel.clone())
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
