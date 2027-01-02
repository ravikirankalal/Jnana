//! WriteCard: an agent's write waiting for the user where its rows are (board
//! `edit-flow`): who wants to change what, each change old → new, the agent's
//! reason, then Deny and Allow, whose menu holds Always allow writes and
//! commits (no single control grants it). Nothing has run while it shows. It takes no
//! keys of its own: the host wraps it in `CardKeys`.
//!
//! Not here: the changes' own rows (`DiffTable`), when a write asks and what
//! an answer does (the app), the terminal's card for a statement
//! (`jnana-terminal`).

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _, DropdownButton};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div};

use crate::system::{DiffTable, Tag, Tone, words};

const ALWAYS_ALLOW: &str = "Always allow writes and commits";

/// What the user chose.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WriteAnswer {
    Deny,
    Allow,
    /// Allow this one, and the agent's later writes without asking.
    Always,
}

type OnAnswer = Rc<dyn Fn(WriteAnswer, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct WriteCard {
    id: SharedString,
    title: SharedString,
    changes: Option<DiffTable>,
    reason: SharedString,
    blocked: Option<SharedString>,
    on_answer: Option<OnAnswer>,
}

impl WriteCard {
    /// `title`: who wants to change what ("RaviBot wants to edit
    /// public.orders on Shop").
    pub fn new(id: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        Self { id: id.into(), title: title.into(), changes: None, reason: SharedString::default(), blocked: None, on_answer: None }
    }

    /// The call's changes, by row.
    pub fn changes(mut self, changes: DiffTable) -> Self {
        self.changes = Some(changes);
        self
    }

    /// The agent's reason; none says "No reason given".
    pub fn reason(mut self, reason: impl Into<SharedString>) -> Self {
        self.reason = reason.into();
        self
    }

    /// Why it can't be allowed now: Allow is off and this says why.
    pub fn blocked(mut self, why: impl Into<SharedString>) -> Self {
        self.blocked = Some(why.into());
        self
    }

    pub fn on_answer(mut self, handler: impl Fn(WriteAnswer, &mut Window, &mut App) + 'static) -> Self {
        self.on_answer = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for WriteCard {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let id = self.id;
        let blocked = self.blocked.is_some();
        let on_answer = self.on_answer;
        let answer = |choice: WriteAnswer| {
            let on_answer = on_answer.clone();
            move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                if let Some(handler) = &on_answer {
                    handler(choice, window, cx);
                }
            }
        };
        let reason: SharedString = if self.reason.trim().is_empty() { "No reason given".into() } else { format!("“{}”", self.reason).into() };
        let why = self.blocked.map(|why| {
            div().id(SharedString::from(format!("{id}-blocked"))).test_support().role(Role::Label).aria_label(why.clone()).text_color(Tone::Warning.fg(cx)).child(why)
        });
        let allow = Button::new(SharedString::from(format!("{id}-allow"))).warning().xsmall().label("Allow").disabled(blocked).on_click(answer(WriteAnswer::Allow));
        // One kit split button, as on the terminal's card: the chevron only
        // opens the menu, so a standing permission takes two clicks.
        let always = on_answer.clone();
        let allow = DropdownButton::new(SharedString::from(format!("{id}-always")))
            .button(allow)
            .xsmall()
            .disabled(blocked)
            .menu_accessibility_label(ALWAYS_ALLOW)
            .dropdown_menu(move |menu, _, _| {
                let always = always.clone();
                menu.item(PopupMenuItem::new(ALWAYS_ALLOW).on_click(move |_, window, cx| {
                    if let Some(handler) = &always {
                        handler(WriteAnswer::Always, window, cx);
                    }
                }))
            });
        v_flex()
            .id(id.clone())
            .test_support()
            .aria_label(self.title.clone())
            .w_full()
            .gap_2()
            .p_3()
            .text_xs()
            .rounded(theme.radius)
            .border_1()
            .border_color(Tone::Warning.line(cx))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(Tag::new("Write").tone(Tone::Warning))
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(self.title)),
            )
            .children(self.changes)
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(v_flex().flex_1().min_w_0().child(words(reason).text_color(theme.muted_foreground)).children(why))
                    .child(Button::new(SharedString::from(format!("{id}-deny"))).outline().xsmall().label("Deny").on_click(answer(WriteAnswer::Deny)))
                    .child(div().flex_none().child(allow)),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};

    use super::*;
    use crate::system::harness;

    /// The answers reach the caller; a blocked card says why and cannot be
    /// allowed.
    #[gpui_kit::test]
    fn it_answers_and_a_blocked_card_cannot_be_allowed(cx: &mut TestAppContext) {
        let got = Rc::new(RefCell::new(Vec::new()));
        let seen = got.clone();
        let window = harness::mount_sized(cx, 600., 400., move |_, _| {
            let card = |id: &'static str| {
                let seen = seen.clone();
                WriteCard::new(id, "RaviBot wants to edit public.orders").reason("They shipped").on_answer(move |a, _, _| seen.borrow_mut().push((id, a)))
            };
            v_flex().child(card("open")).child(card("shut").blocked("Your changes here are not committed")).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("open").label(), Some("RaviBot wants to edit public.orders"));
            assert!(window.try_find("open-blocked").is_none());
            assert_eq!(window.find("shut-blocked").label(), Some("Your changes here are not committed"));
        });
        for click in ["open-allow", "shut-allow", "shut-deny"] {
            harness::act(cx, window, |window, cx| window.click(click, cx));
        }
        assert_eq!(*got.borrow(), [("open", WriteAnswer::Allow), ("shut", WriteAnswer::Deny)]);
        // The chevron alone grants nothing: it opens the menu.
        harness::act(cx, window, |window, cx| window.within("open-always").click("popup", cx));
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find_all_by_role(Role::Menu).len(), 1, "the menu opened");
        });
        assert_eq!(got.borrow().len(), 2, "nothing answered");
    }
}
