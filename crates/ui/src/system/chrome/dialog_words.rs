//! DialogWords: a dialog's title, or a line of its text, as a node of the
//! accessibility tree, so a screen reader reads what the user is asked (every
//! question the app asks in a dialog). Plain words handed to a dialog are
//! drawn but are in no tree. It adds no look: the words take the style the
//! dialog gives that place.
//!
//! Not here: the dialog and its buttons (the screen), a card that carries its
//! own title and lines (`ActionCard`), or words with a look of their own
//! (`words`).

use gpui_kit::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, TestSupportExt as _, Window, div,
};

/// Words of a dialog.
#[derive(IntoElement)]
pub struct DialogWords {
    id: SharedString,
    text: SharedString,
}

impl DialogWords {
    /// `text` as the dialog's words; `id` is unique within the dialog.
    pub fn new(id: impl Into<SharedString>, text: impl Into<SharedString>) -> Self {
        Self { id: id.into(), text: text.into() }
    }
}

impl RenderOnce for DialogWords {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div().id(self.id).test_support().role(Role::Label).aria_value(self.text.clone()).child(self.text)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use gpui_kit::component::v_flex;

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn its_words_are_read(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            v_flex()
                .child(DialogWords::new("title", "Run DELETE on every row of orders?"))
                .child(DialogWords::new("text", "The statement has no WHERE clause, so it changes the whole table."))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(harness::labels(window), ["Run DELETE on every row of orders?", "The statement has no WHERE clause, so it changes the whole table."]);
        });
    }
}
