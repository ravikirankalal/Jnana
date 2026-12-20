//! Caption: one line (or a wrapped paragraph) of small muted words that
//! explains the control or panel it sits by: "Enter to connect · Esc to
//! close", the note under a dialog's step (board "bands-notes-segments").
//!
//! Checked against `FormField::hint` and `SectionHeader` before adding it:
//! a field's hint belongs to a labelled control (it is drawn by the field,
//! under its control) and a section header is a title with a count, so
//! neither fits a free-standing note. This is the same 12 px muted line a
//! field's hint is, for the places that have no field.
//!
//! Not here: a hint under a labelled control (`FormField`), a heading
//! (`SectionHeader`), a status with a tone and an icon (`EmptyState`,
//! `StateMark`) and a filled strip around it (`Band::filled`).

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, IntoElement, RenderOnce, SharedString, Styled as _, Window};

use crate::system::words;

/// A muted note.
#[derive(IntoElement)]
pub struct Caption {
    id: SharedString,
    text: SharedString,
}

impl Caption {
    /// `id` is unique per caption (it names the words in the tree).
    pub fn new(id: impl Into<SharedString>, text: impl Into<SharedString>) -> Self {
        Self { id: id.into(), text: text.into() }
    }
}

impl RenderOnce for Caption {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        words(self.text).id(self.id).text_xs().text_color(cx.theme().muted_foreground)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn it_says_its_words(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| Caption::new("note", "Enter to connect · Esc to close").into_any_element());
        harness::look(cx, window, |window, _| assert_eq!(harness::labels(window), ["Enter to connect · Esc to close"]));
    }
}
