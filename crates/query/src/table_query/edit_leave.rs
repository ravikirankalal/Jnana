//! The questions edit mode asks in a dialog: what to do with open changes
//! before leaving them (board `edit-flow`, "Done with changes open"), and
//! whether to run again after a lost COMMIT.
//!
//! Not here: when they are asked and what an answer does (`edit_mode`,
//! `edit_driver`), the guard at Commit's button (`EditStrip`).

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::{WindowExt as _, v_flex};
use gpui_kit::{App, InteractiveElement as _, ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, rems};
use jnana_ui::system::{ChangeCounts, DialogWords, Question as _};

/// An answer beside Keep editing, which every question offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Choice {
    Commit,
    RollBack,
    Forget,
}

pub(super) struct Question {
    pub(super) title: String,
    /// Edits, inserts and deletes, listed under the title.
    pub(super) counts: Option<(usize, usize, usize)>,
    pub(super) offers: &'static [Choice],
}

pub(super) fn open(question: Question, on_choice: impl Fn(Choice, &mut Window, &mut App) + 'static, window: &mut Window, cx: &mut App) {
    let on_choice = Rc::new(on_choice);
    let title = SharedString::from(question.title);
    let (counts, offers) = (question.counts, question.offers);
    // 30rem, as the board's question.
    let width = rems(30.).to_pixels(window.rem_size());
    // Named to an agent that waits for it.
    let asked = jnana_ui::ask_question(title.clone(), cx);
    window.open_dialog(cx, move |dialog, _, _| {
        let _asked = asked.clone();
        let button = |choice: Choice| {
            let on_choice = on_choice.clone();
            let button = match choice {
                Choice::Commit => {
                    // Danger while a delete is among them.
                    let button = Button::new("leave-commit").label("Commit");
                    if counts.is_some_and(|c| c.2 > 0) { button.danger() } else { button.primary() }
                }
                Choice::RollBack => Button::new("leave-rollback").outline().label("Roll back"),
                Choice::Forget => Button::new("leave-forget").outline().label("Forget them"),
            };
            button.on_click(move |_, window, cx| {
                window.close_dialog(cx);
                on_choice(choice, window, cx);
            })
        };
        let mut footer = DialogFooter::new();
        for choice in offers.iter().filter(|c| **c != Choice::Commit) {
            footer = footer.child(button(*choice));
        }
        footer = footer.child(Button::new("leave-keep").outline().label("Keep editing").on_click(|_, window, cx| window.close_dialog(cx)));
        if offers.contains(&Choice::Commit) {
            footer = footer.child(button(Choice::Commit));
        }
        dialog
            .w(width)
            .centered()
            .close_button(false)
            .title(DialogWords::new("leave-title", title.clone()))
            .child(
                v_flex()
                    .id("leave-changes")
                    .test_support()
                    .aria_label(title.clone())
                    .text_sm()
                    .children(counts.map(|(e, i, d)| div().child(ChangeCounts::new("leave-counts", e, i, d)))),
            )
            .question(footer)
    });
}

/// "Run these again?" after a COMMIT whose outcome never came; `cut`: what
/// cut it off ([`jnana_db::commit_cut_by`]).
pub(super) fn open_run_again(cut: &str, on_run: impl Fn(&mut Window, &mut App) + 'static, window: &mut Window, cx: &mut App) {
    let on_run = Rc::new(on_run);
    let title = SharedString::from("Run these changes again?");
    let body = SharedString::from(format!("{cut} during COMMIT, so they may be in the database already. Running them again would apply them twice."));
    let width = rems(30.).to_pixels(window.rem_size());
    let asked = jnana_ui::ask_question(title.clone(), cx);
    window.open_dialog(cx, move |dialog, _, _| {
        let _asked = asked.clone();
        let on_run = on_run.clone();
        dialog
            .w(width)
            .centered()
            .close_button(false)
            .title(DialogWords::new("again-title", title.clone()))
            .child(v_flex().id("again-words").test_support().role(Role::Group).aria_label(body.clone()).text_sm().child(body.clone()))
            .question(
                DialogFooter::new()
                    .child(Button::new("again-cancel").outline().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                    .child(Button::new("again-run").danger().label("Run again").on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        on_run(window, cx);
                    })),
            )
    });
}
