//! Drawing the cell being typed into (board `cell-editing`, the library's
//! `OpenCell`): the field in the cell's place, grown over its neighbours for a
//! long value and down for one of several lines, its offers of NULL and
//! default, and the keys that are the grid's while it is open.
//!
//! Not here: what the keys do (`tab_edit`, `editing`), the field itself
//! (`field`), the other cells (`delegate`), the words about the old value
//! under the rows (`crate::table_query`).

use gpui_kit::component::input::{Enter, Escape, IndentInline, Input, MoveDown, MoveUp, OutdentInline, Paste, Textarea};
use jnana_ui::system::OpenCell;

use super::field::has_breaks;
use super::*;

/// Characters of a long value the field grows to show.
const GROWS_TO: usize = 80;
/// The narrowest field of several lines, in rem.
const LINES_WIDE: f32 = 16.;

impl ResultsGrid {
    pub(super) fn render_open_cell(&self, c: usize, window: &mut Window, cx: &mut Context<TableState<Self>>) -> gpui_kit::AnyElement {
        let (Some(editor), Some(typing)) = (self.editor.as_ref(), self.typing(cx)) else { return div().into_any_element() };
        let shown = editor.field.clone();
        let kind = self.columns[c].kind;
        let right = self.right_aligned(kind) && !typing.lines;
        let mono = cx.theme().mono_font_family.clone();
        // As wide as the value (its longest line), so a long one grows the
        // field over its neighbours.
        let family = if self.mono(kind) { mono.clone() } else { cx.theme().font_family.clone() };
        let size = rems(COMPACT_TEXT).to_pixels(window.rem_size());
        let value = shown.value(cx);
        let widest = value
            .split(['\n', '\r'])
            .take(MOST_LINES_MEASURED)
            .map(|line| {
                let line: String = line.chars().take(GROWS_TO).collect();
                let run = TextRun { len: line.len(), font: font(family.clone()), ..Default::default() };
                window.text_system().layout_line(&line, size, &[run], None).width
            })
            .fold(Pixels::ZERO, |widest, width| if width > widest { width } else { widest });
        let mut wide = widest + rems(0.4).to_pixels(window.rem_size());
        if typing.lines {
            let least = rems(LINES_WIDE).to_pixels(window.rem_size());
            wide = if least > wide { least } else { wide };
        }
        let wide = whole_pixels(wide, window);
        let name = SharedString::from(format!("Edit {}", self.columns[c].name));
        let field = div().min_w(wide).child(match &shown {
            Field::Line(input) => {
                let table = cx.entity().downgrade();
                Input::new(input)
                    .appearance(false)
                    .bordered(false)
                    .xsmall()
                    .px_0()
                    .w_full()
                    .aria_label(name)
                    .when(right, |i| i.text_right())
                    // A paste with line breaks turns the field into several
                    // lines: a one-line field would strip them.
                    .on_paste(move |item, window, cx| {
                        let Some(text) = item.text().filter(|t| has_breaks(t)) else { return false };
                        let table = table.clone();
                        window.defer(cx, move |window, cx| _ = table.update(cx, |t, cx| Self::add_breaking(t, &text, window, cx)));
                        true
                    })
                    .into_any_element()
            }
            Field::Lines(area) => Textarea::new(area).appearance(false).bordered(false).xsmall().px_0().w_full().aria_label(name).into_any_element(),
        });
        let mut cell = OpenCell::new("open-cell", field);
        if right {
            cell = cell.numeric();
        }
        if typing.lines {
            cell = cell.tall();
        }
        if typing.changed {
            cell = cell.changed();
        }
        if typing.misfit.is_some() {
            cell = cell.wrong();
        }
        if typing.agent.is_some() {
            cell = cell.agent();
        }
        if typing.empty && !typing.not_null {
            let table = cx.entity().downgrade();
            cell = cell.offer("NULL", move |_, window, cx| _ = table.update(cx, |t, cx| Self::null_here(t, window, cx)));
        }
        if typing.empty && typing.new {
            let table = cx.entity().downgrade();
            cell = cell.offer("default", move |_, window, cx| _ = table.update(cx, |t, cx| Self::default_here(t, window, cx)));
        }
        let lines = typing.lines;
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
            // The arrows leave a one-line field; in several lines they move
            // the cursor.
            .when(!lines, |this| {
                this.capture_action(cx.listener(|table, _: &MoveDown, window, cx| {
                    cx.stop_propagation();
                    Self::step_from_cell(table, true, window, cx);
                }))
                .capture_action(cx.listener(|table, _: &MoveUp, window, cx| {
                    cx.stop_propagation();
                    Self::step_from_cell(table, false, window, cx);
                }))
            })
            // Tab and Shift-Tab: ahead of the field and of Root's focus moves.
            .capture_action(cx.listener(|table, _: &IndentInline, window, cx| {
                cx.stop_propagation();
                Self::tab_from_cell(table, false, window, cx);
            }))
            .capture_action(cx.listener(|table, _: &OutdentInline, window, cx| {
                cx.stop_propagation();
                Self::tab_from_cell(table, true, window, cx);
            }))
            // A paste with breaks by the keys, ahead of the one-line field.
            .when(!lines, |this| {
                this.capture_action(cx.listener(|table, _: &Paste, window, cx| {
                    let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()).filter(|t| has_breaks(t)) else { return };
                    cx.stop_propagation();
                    Self::add_breaking(table, &text, window, cx);
                }))
            })
            // Esc is caught as the field's own action, ahead of it, so it
            // never keeps the text: a key listener would not see it, as the
            // table's Escape (drop the selection) is bound around the field.
            .capture_action(cx.listener(|table, _: &Escape, window, cx| {
                cx.stop_propagation();
                table.delegate_mut().cancel_edit();
                table.focus_handle(cx).focus(window, cx);
                cx.notify();
            }))
            // Alt-Enter types a line break.
            .capture_key_down(cx.listener(|table, e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "enter" && e.keystroke.modifiers.alt {
                    cx.stop_propagation();
                    Self::add_breaking(table, "\n", window, cx);
                }
            }))
            .child(cell)
            .into_any_element()
    }
}

/// Lines of a value measured for the field's width.
const MOST_LINES_MEASURED: usize = 20;
