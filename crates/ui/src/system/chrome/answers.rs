//! Answers: how a dialog's buttons take the keyboard (every dialog that draws
//! its own buttons). Enter and Space press the focused button; Enter with
//! the focus anywhere else never says yes to a question.
//!
//! The kit's dialog binds Enter to its own Confirm, which outranks the key
//! press a focused button would take, and its default handler closes the
//! dialog: the button never acts. [`Answers`] takes that binding away for
//! whatever is focused inside it. [`Question`] is a whole yes-or-no or
//! choose-one question: its buttons are inside `Answers`, and Confirm does
//! nothing. [`YesOrNo`] is the two buttons of an alert dialog, which would
//! otherwise be the kit's (and those say yes to Enter from anywhere, Cancel
//! focused included).
//!
//! Not here: what a question says (its screen), or Esc, which stays the
//! dialog's own Cancel. A form whose fields submit on Enter keeps its
//! `on_ok` and puts only its buttons in `Answers`.

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::{AlertDialog, Dialog, DialogFooter};
use gpui_kit::component::WindowExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, InteractiveElement as _, IntoElement, KeyBinding, NoAction, ParentElement as _, RenderOnce, SharedString,
    Styled as _, Window, div,
};

use crate::system::OnClick;

/// Deeper than the kit's "Dialog", so its Enter yields here.
const CONTEXT: &str = "Answers";

/// Called by [`crate::init`].
pub(crate) fn bind_answer_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("enter", NoAction, Some(CONTEXT))]);
}

/// Buttons (and whatever holds them) that Enter and Space press.
#[derive(IntoElement)]
pub struct Answers {
    content: AnyElement,
}

impl Answers {
    pub fn new(content: impl IntoElement) -> Self {
        Self { content: content.into_any_element() }
    }
}

impl RenderOnce for Answers {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div().flex().flex_col().w_full().key_context(CONTEXT).child(self.content)
    }
}

/// A dialog that asks: only a button answers yes.
pub trait Question: Sized {
    /// `buttons` are the dialog's footer.
    fn question(self, buttons: impl IntoElement) -> Self;
}

impl Question for Dialog {
    fn question(self, buttons: impl IntoElement) -> Self {
        self.on_ok(|_, _, _| false).footer(Answers::new(buttons))
    }
}

impl Question for AlertDialog {
    fn question(self, buttons: impl IntoElement) -> Self {
        self.on_ok(|_, _, _| false).footer(Answers::new(buttons))
    }
}

/// The footer of a yes-or-no question: Cancel ("cancel"), then the action
/// ("ok"). Either one closes the dialog, then runs its handler.
#[derive(IntoElement)]
pub struct YesOrNo {
    yes: SharedString,
    no: SharedString,
    dangerous: bool,
    on_yes: Option<OnClick>,
    on_no: Option<OnClick>,
}

impl YesOrNo {
    pub fn new(yes: impl Into<SharedString>) -> Self {
        Self { yes: yes.into(), no: "Cancel".into(), dangerous: false, on_yes: None, on_no: None }
    }

    /// Yes destroys or writes something.
    pub fn dangerous(mut self) -> Self {
        self.dangerous = true;
        self
    }

    /// The words of the safe answer, where they aren't "Cancel".
    pub fn no(mut self, words: impl Into<SharedString>) -> Self {
        self.no = words.into();
        self
    }

    pub fn on_yes(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_yes = Some(Rc::new(handler));
        self
    }

    /// Beyond closing. Esc is the dialog's `on_cancel`.
    pub fn on_no(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_no = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for YesOrNo {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let close_then = |then: Option<OnClick>| {
            move |event: &ClickEvent, window: &mut Window, cx: &mut App| {
                window.close_dialog(cx);
                if let Some(then) = &then {
                    then(event, window, cx);
                }
            }
        };
        DialogFooter::new()
            .child(Button::new("cancel").label(self.no).on_click(close_then(self.on_no)))
            .child(Button::new("ok").label(self.yes).map(|b| if self.dangerous { b.danger() } else { b.primary() }).on_click(close_then(self.on_yes)))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn enter_and_space_press_the_focused_button_and_nothing_else_says_yes(cx: &mut TestAppContext) {
        let (yes, no) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let window = harness::mount(cx, |_, _| div().into_any_element());
        let mut vcx = gpui_kit::VisualTestContext::from_window(window, cx);
        let ask = |vcx: &mut gpui_kit::VisualTestContext| {
            let (yes, no) = (yes.clone(), no.clone());
            vcx.update(|window, cx| {
                window.open_alert_dialog(cx, move |dialog, _, _| {
                    let (yes, no) = (yes.clone(), no.clone());
                    dialog.title("Delete it?").question(
                        YesOrNo::new("Delete")
                            .dangerous()
                            .on_yes(move |_, _, _| yes.set(yes.get() + 1))
                            .on_no(move |_, _, _| no.set(no.get() + 1)),
                    )
                });
                window.render_frame(cx);
            });
            vcx.run_until_parked();
        };
        let press = |vcx: &mut gpui_kit::VisualTestContext, key: &str| {
            vcx.update(|window, cx| window.press(key, cx));
            vcx.run_until_parked();
        };
        let shown = |vcx: &mut gpui_kit::VisualTestContext| {
            vcx.update(|window, cx| {
                window.render_frame(cx);
                window.try_find("ok").is_some()
            })
        };
        // Tab until `id` has the focus.
        let tab_to = |vcx: &mut gpui_kit::VisualTestContext, id: &'static str| {
            for _ in 0..8 {
                if vcx.update(|window, _| window.find(id).focused()) == Some(true) {
                    return;
                }
                press(vcx, "tab");
            }
            panic!("Tab never reaches {id}");
        };

        for (n, key) in ["enter", "space"].into_iter().enumerate() {
            ask(&mut vcx);
            tab_to(&mut vcx, "cancel");
            press(&mut vcx, key);
            assert_eq!((yes.get(), no.get()), (n, n + 1), "{key} on Cancel");
            assert!(!shown(&mut vcx));

            ask(&mut vcx);
            tab_to(&mut vcx, "ok");
            press(&mut vcx, key);
            assert_eq!((yes.get(), no.get()), (n + 1, n + 1), "{key} on the action");
            assert!(!shown(&mut vcx));
        }

        // Enter with the focus on neither button: nothing, and it stays.
        ask(&mut vcx);
        press(&mut vcx, "enter");
        assert_eq!((yes.get(), no.get()), (2, 2));
        assert!(shown(&mut vcx));
        press(&mut vcx, "escape");
        assert!(!shown(&mut vcx));
    }
}
