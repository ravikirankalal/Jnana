//! Which of Jnana's questions is on screen in a dialog, by its title, so an
//! agent that waits for the user can be told which one it is. The dialog's
//! builder holds what [`ask_question`] gives, so the question counts as open
//! exactly as long as its dialog does: nothing has to say it closed.
//!
//! Not here: dropdown menus (`open_menus.rs`), or the dialogs themselves (the
//! screens that ask).

use std::rc::{Rc, Weak};

use gpui_kit::{App, Global, SharedString};

/// The titles of the questions asked, the latest last.
#[derive(Default)]
struct Questions(Vec<Weak<SharedString>>);

impl Global for Questions {}

/// Notes the question titled `title`. Move the result into the dialog's
/// builder closure.
pub fn ask_question(title: impl Into<SharedString>, cx: &mut App) -> Rc<SharedString> {
    let asked = Rc::new(title.into());
    let open = &mut cx.default_global::<Questions>().0;
    open.retain(|q| q.strong_count() > 0);
    open.push(Rc::downgrade(&asked));
    asked
}

/// The title of the question on screen (the latest), if any.
pub fn question_open(cx: &App) -> Option<SharedString> {
    cx.try_global::<Questions>()?.0.iter().rev().find_map(Weak::upgrade).map(|q| (*q).clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui_kit::test]
    fn a_question_is_open_while_its_dialog_holds_it(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            assert_eq!(question_open(cx), None);
            let asked = ask_question("Query 3 isn’t saved yet", cx);
            assert_eq!(question_open(cx).as_deref(), Some("Query 3 isn’t saved yet"));
            drop(asked);
            assert_eq!(question_open(cx), None);
        });
    }
}
