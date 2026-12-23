//! Drawing the cell being typed into (board `cell-editing`, the library's
//! `OpenCell`): the field in the cell's place, grown for a long value, its
//! offers of NULL and default, and the keys that are the grid's while it is
//! open.
//!
//! Not here: what the keys do (`tab_edit`, `editing`), the other cells
//! (`delegate`), the words about the old value under the rows
//! (`crate::table_query`).

use gpui_kit::component::input::{Enter, IndentInline, Input, MoveDown, MoveUp, OutdentInline};
use jnana_ui::system::OpenCell;

use super::*;

/// Characters of a long value the field grows to show.
const GROWS_TO: usize = 80;

impl ResultsGrid {
    pub(super) fn render_open_cell(&self, c: usize, window: &mut Window, cx: &mut Context<TableState<Self>>) -> gpui_kit::AnyElement {
        let (Some(editor), Some(typing)) = (self.editor.as_ref(), self.typing(cx)) else { return div().into_any_element() };
        let input = editor.input.clone();
        let kind = self.columns[c].kind;
        let right = self.right_aligned(kind);
        let mono = cx.theme().mono_font_family.clone();
        // As wide as the value, so a long one grows the field over its
        // neighbours.
        let text: String = input.read(cx).value().chars().take(GROWS_TO).collect();
        let family = if self.mono(kind) { mono.clone() } else { cx.theme().font_family.clone() };
        let run = TextRun { len: text.len(), font: font(family), ..Default::default() };
        let wide = window.text_system().layout_line(&text, rems(COMPACT_TEXT).to_pixels(window.rem_size()), &[run], None).width;
        let wide = whole_pixels(wide + rems(0.4).to_pixels(window.rem_size()), window);
        let field = div().min_w(wide).child(
            Input::new(&input)
                .appearance(false)
                .bordered(false)
                .xsmall()
                .px_0()
                .w_full()
                .aria_label(SharedString::from(format!("Edit {}", self.columns[c].name)))
                .when(right, |i| i.text_right()),
        );
        let mut cell = OpenCell::new("open-cell", field);
        if right {
            cell = cell.numeric();
        }
        if typing.changed {
            cell = cell.changed();
        }
        if typing.misfit.is_some() {
            cell = cell.wrong();
        }
        if typing.empty && !typing.not_null {
            let table = cx.entity().downgrade();
            cell = cell.offer("NULL", move |_, window, cx| _ = table.update(cx, |t, cx| Self::null_here(t, window, cx)));
        }
        if typing.empty && typing.new {
            let table = cx.entity().downgrade();
            cell = cell.offer("default", move |_, window, cx| _ = table.update(cx, |t, cx| Self::default_here(t, window, cx)));
        }
        div()
            .absolute()
            .inset_0()
            .when(self.mono(kind), |this| this.font_family(mono.clone()).text_size(rems(COMPACT_TEXT)))
            // Enter is the grid's: the field passes a plain one on to the
            // platform, which types a newline over the selected value. ⌘↵
            // goes on, to run the query.
            .capture_action(cx.listener(|table, enter: &Enter, window, cx| {
                if enter.secondary {
                    table.delegate_mut().commit_edit(cx);
                    table.focus_handle(cx).focus(window, cx);
                    cx.notify();
                } else {
                    cx.stop_propagation();
                    Self::step_from_cell(table, !enter.shift, window, cx);
                }
            }))
            .capture_action(cx.listener(|table, _: &MoveDown, window, cx| {
                cx.stop_propagation();
                Self::step_from_cell(table, true, window, cx);
            }))
            .capture_action(cx.listener(|table, _: &MoveUp, window, cx| {
                cx.stop_propagation();
                Self::step_from_cell(table, false, window, cx);
            }))
            // Tab and Shift-Tab: ahead of the field and of Root's focus moves.
            .capture_action(cx.listener(|table, _: &IndentInline, window, cx| {
                cx.stop_propagation();
                Self::tab_from_cell(table, false, window, cx);
            }))
            .capture_action(cx.listener(|table, _: &OutdentInline, window, cx| {
                cx.stop_propagation();
                Self::tab_from_cell(table, true, window, cx);
            }))
            // Esc is caught before the field, so it never keeps the text.
            .capture_key_down(cx.listener(|table, e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    table.delegate_mut().cancel_edit();
                    table.focus_handle(cx).focus(window, cx);
                    cx.notify();
                }
            }))
            .child(cell)
            .into_any_element()
    }
}
