//! A button that opens a popover or a menu, as a screen reader finds it. The
//! kit opens the popup from the press on the trigger's surroundings, so the
//! button itself needs no click handler; but GPUI offers "press" only on what
//! handles clicks, so VoiceOver would find a button it can't press. An
//! accessible press arrives as a pointer's, at the button's middle: it is
//! enough that the button takes clicks.
//!
//! Not here: the popups (the kit's `Popover` and `dropdown_menu`,
//! `ConfirmPopover`), `IconButton`, which does this by itself.

/// For a button given to a popover as its trigger or a menu of its own, with
/// no `on_click`.
pub trait PopupTrigger {
    /// It can be pressed by a screen reader too.
    fn opens_a_popup(self) -> Self;
}

impl PopupTrigger for gpui_kit::component::button::Button {
    fn opens_a_popup(self) -> Self {
        self.on_click(|_, _, _| {})
    }
}

impl PopupTrigger for gpui_kit::base::Button {
    fn opens_a_popup(self) -> Self {
        self.on_click(|_, _, _| {})
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui_kit::base::Button;
    use gpui_kit::{AccessibleAction, Element as _, IntoElement as _, RenderOnce as _, Role, Styled as _, TestAppContext, accesskit, canvas};

    use super::*;
    use crate::system::harness;

    /// What the accessibility tree is told of a button that only opens a
    /// popup: that it can be pressed. Without it, it isn't: the fault this is
    /// for.
    #[gpui_kit::test]
    fn a_trigger_can_be_pressed_by_a_screen_reader(cx: &mut TestAppContext) {
        let told = Rc::new(RefCell::new(Vec::new()));
        let seen = told.clone();
        let window = harness::mount(cx, move |_, _| {
            let seen = seen.clone();
            let look = move |_, window: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
                let mut can_be_pressed = |button: Button| {
                    let mut node = accesskit::Node::new(Role::Button);
                    button.render(window, cx).into_element().write_a11y_info(&mut node);
                    node.supports_action(AccessibleAction::Click)
                };
                *seen.borrow_mut() = vec![can_be_pressed(Button::new("plain")), can_be_pressed(Button::new("trigger").opens_a_popup())];
            };
            canvas(look, |_, _, _, _| {}).size_full().into_any_element()
        });
        harness::look(cx, window, |_, _| {});
        assert_eq!(*told.borrow(), [false, true]);
    }
}
