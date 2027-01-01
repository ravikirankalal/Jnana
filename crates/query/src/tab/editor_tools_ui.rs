//! The editor's own commands in its top right corner (board `editor-tools`):
//! Format SQL, Wrap long lines and Find in SQL over the editor while it has
//! the keyboard, and whether the line with the caret reaches them.
//!
//! Not here: how they look and fade (`jnana_ui::system::EditorTools`), what
//! they do (`tab_api`), the note that stands left of them (`names_ui`), the
//! path row's run commands (the shell).

use gpui_kit::component::input::{EditorState, RopeExt as _, Search};
use gpui_kit::{AnyElement, Bounds, Pixels};
use jnana_ui::actions::FormatSql;
use jnana_ui::system::EditorTools;
use jnana_ui::{AppIcon, IconButton};

use super::*;
use crate::tab::ghost::{GhostPart, ghost_parts};

/// The commands in the corner.
const TOOLS: usize = 3;
/// About what a suggestion's keycaps and words take, in characters.
const KEYS_CHARS: usize = 8;

impl QueryTab {
    /// The corner over the editor, with `note` left of it; left out while
    /// Find stands there. `ghost`: a grey suggestion follows the caret.
    pub(super) fn render_editor_tools(&mut self, note: Option<AnyElement>, ghost: bool, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let here = self.editor.focus_handle(cx).is_focused(window);
        let grey = if ghost { self.grey_chars(cx) } else { 0 };
        let wrap = self.word_wrap;
        let caret = self.editor.read(cx).cursor();
        let tools = EditorTools::new("query-editor", here)
            .reached(self.tools_reached.then_some(caret))
            .tool(
                IconButton::new("format-sql", AppIcon::Format, "Format SQL")
                    .shortcut(Box::new(FormatSql), Some(QUERY_CONTEXT))
                    .on_click(cx.listener(|this, _, window, cx| this.format_sql(window, cx))),
            )
            .tool(
                IconButton::new("word-wrap", AppIcon::WordWrap, "Word wrap")
                    .pressed(wrap)
                    .tooltip(if wrap { "Stop wrapping long lines" } else { "Wrap long lines" })
                    .named("Word wrap")
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_word_wrap(window, cx))),
            )
            .tool(
                IconButton::new("find-in-sql", AppIcon::Find, "Find in SQL")
                    .shortcut(Box::new(Search), Some("Input"))
                    .on_click(cx.listener(|this, _, window, cx| this.open_find(window, cx))),
            )
            .note(note);
        // Measured after the editor laid itself out in this frame; another
        // frame is drawn only when the answer changes.
        let (editor, tab, was) = (self.editor.clone(), cx.entity().downgrade(), self.tools_reached);
        let measure = gpui_kit::canvas(
            move |bounds, window, cx| {
                let now = line_reaches(editor.read(cx), bounds, grey, window.rem_size());
                if now != was {
                    window.defer(cx, move |_, cx| {
                        _ = tab.update(cx, |tab, cx| {
                            tab.tools_reached = now;
                            cx.notify();
                        });
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        vec![measure.into_any_element(), tools.into_any_element()]
    }

    /// How many characters the grey suggestion after the caret takes.
    fn grey_chars(&mut self, cx: &mut Context<Self>) -> usize {
        let hints = AppPrefs::global(cx).suggestions().key_hints;
        let uses = self.hint_uses(cx);
        ghost_parts(&self.suggest.model, hints, uses, false)
            .iter()
            .map(|part| match part {
                GhostPart::First(text) | GhostPart::Rest(text) => text.chars().count(),
                GhostPart::Key(..) => KEYS_CHARS,
                GhostPart::Label(text) => text.chars().count(),
            })
            .sum()
    }
}

/// Whether the caret's line, wrapped or followed by `grey` characters of a
/// suggestion, lies under the corner of the editor drawn in `bounds`.
fn line_reaches(editor: &EditorState, bounds: Bounds<Pixels>, grey: usize, rem: Pixels) -> bool {
    let corner = EditorTools::corner_reach(TOOLS, rem);
    let (left, foot) = (bounds.right() - corner.width, bounds.top() + corner.height);
    let row = editor.cursor_position().line as usize;
    let (start, end) = (editor.text().line_start_offset(row), editor.text().line_end_offset(row));
    let at = |offset: usize| editor.range_to_bounds(&(offset..offset));
    // With its start scrolled out of sight, the caret's own row stands for it.
    let Some(first) = at(start).or_else(|| at(editor.cursor())) else { return false };
    let last = at(end).unwrap_or(first);
    if first.top() >= foot || last.bottom() <= bounds.top() {
        return false;
    }
    // A wrapped line runs to the editor's edge.
    if last.top() > first.top() {
        return true;
    }
    let chars = end.saturating_sub(start).max(1) as f32;
    let width = if last.left() > first.left() { (last.left() - first.left()) / chars } else { rem * 0.5 };
    last.left() + width * grey as f32 >= left
}
