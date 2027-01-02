//! WriteCard: an agent's write waiting for the user where its rows are (board
//! `edit-flow`): who wants to change what, each change old → new, the agent's
//! reason, then Deny and Allow, whose menu holds Always allow writes and
//! commits (no single control grants it). Nothing has run while it shows. It takes no
//! keys of its own: the host wraps it in `CardKeys`.
//!
//! The same card asks before an agent ends a transaction that holds changes of
//! yours (board `shared-transaction`): [`WriteCard::commits`] and
//! [`WriteCard::rolls_back`]. A rollback would lose them, so there Deny is the
//! filled button, Allow is danger's outline, and no standing permission is
//! offered.
//!
//! Not here: the changes' own rows (`DiffTable`), whose a transaction's changes
//! are (`TxnParts`), when a write asks and what
//! an answer does (the app), the terminal's card for a statement
//! (`jnana-terminal`).

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _, DropdownButton};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div};

use crate::system::{DiffTable, Tag, Tone, TxnParts, words};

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

/// What is asked.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asks {
    Write,
    Commit,
    RollBack,
}

#[derive(IntoElement)]
pub struct WriteCard {
    id: SharedString,
    title: SharedString,
    asks: Asks,
    changes: Option<DiffTable>,
    parts: Option<(SharedString, TxnParts)>,
    reason: SharedString,
    note: Option<SharedString>,
    blocked: Option<SharedString>,
    on_answer: Option<OnAnswer>,
}

impl WriteCard {
    /// `title`: who wants to change what ("RaviBot wants to edit
    /// public.orders on Shop").
    pub fn new(id: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        Self { id: id.into(), title: title.into(), asks: Asks::Write, changes: None, parts: None, reason: SharedString::default(), note: None, blocked: None, on_answer: None }
    }

    /// It would commit the open transaction that holds `parts`. `does`: what
    /// Allow does, and that it can't be undone.
    pub fn commits(mut self, does: impl Into<SharedString>, parts: TxnParts) -> Self {
        (self.asks, self.parts) = (Asks::Commit, Some((does.into(), parts)));
        self
    }

    /// It would roll it back, and `parts` would be lost. `does`: what Allow
    /// and what Deny does.
    pub fn rolls_back(mut self, does: impl Into<SharedString>, parts: TxnParts) -> Self {
        (self.asks, self.parts) = (Asks::RollBack, Some((does.into(), parts.losing())));
        self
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

    /// Something to know before answering: that what is asked about changed
    /// since, or what Always allow would now cover.
    pub fn note(mut self, note: impl Into<SharedString>) -> Self {
        self.note = Some(note.into());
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
        let (word, tone) = match self.asks {
            Asks::Write => ("Write", Tone::Warning),
            Asks::Commit => ("Commit", Tone::Warning),
            Asks::RollBack => ("Roll back", Tone::Danger),
        };
        let loses = self.asks == Asks::RollBack;
        let deny = Button::new(SharedString::from(format!("{id}-deny"))).xsmall().label("Deny").on_click(answer(WriteAnswer::Deny));
        let deny = if loses { deny } else { deny.outline() };
        let allow = Button::new(SharedString::from(format!("{id}-allow"))).xsmall().label("Allow").disabled(blocked).on_click(answer(WriteAnswer::Allow));
        let allow = if loses { allow.danger().outline() } else { allow.warning() };
        // One kit split button, as on the terminal's card: the chevron only
        // opens the menu, so a standing permission takes two clicks.
        let always = on_answer.clone();
        let allow = if loses {
            allow.into_any_element()
        } else {
            DropdownButton::new(SharedString::from(format!("{id}-always")))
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
                })
                .into_any_element()
        };
        let note = self.note.map(|note| {
            div().id(SharedString::from(format!("{id}-note"))).test_support().role(Role::Label).aria_label(note.clone()).text_color(Tone::Warning.fg(cx)).child(note)
        });
        let (does, parts) = self.parts.unzip();
        let does = does.map(|does| div().id(SharedString::from(format!("{id}-does"))).test_support().role(Role::Label).aria_label(does.clone()).child(does));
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
            .border_color(tone.line(cx))
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_start()
                    .child(div().flex_none().child(Tag::new(word).tone(tone)))
                    // In a narrow pane it wraps.
                    .child(div().flex_1().min_w_0().text_sm().font_weight(FontWeight::SEMIBOLD).child(self.title)),
            )
            .children(note)
            .children(does)
            .children(self.changes)
            .children(parts)
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(v_flex().flex_1().min_w_0().child(words(reason).text_color(theme.muted_foreground)).children(why))
                    .child(div().flex_none().child(deny))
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

    /// Ending a transaction with changes of yours: a rollback says what is
    /// lost and offers no standing permission; a commit keeps the menu.
    #[gpui_kit::test]
    fn ending_your_transaction_is_asked_with_its_parts(cx: &mut TestAppContext) {
        use crate::system::TxnChange;

        let got = Rc::new(RefCell::new(Vec::new()));
        let seen = got.clone();
        let window = harness::mount_sized(cx, 420., 600., move |_, _| {
            let parts = |id: &'static str| TxnParts::new(id).yours([TxnChange::new("DELETE FROM refunds", 3)]);
            let seen = seen.clone();
            v_flex()
                .child(WriteCard::new("commit", "RaviBot wants to commit your change on Shop").commits("Allow saves it for good.", parts("saved")).note("Changed since you were asked"))
                .child(WriteCard::new("back", "RaviBot wants to roll back your change on Shop").rolls_back("Deny keeps it.", parts("lost")).on_answer(move |a, _, _| seen.borrow_mut().push(a)))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("commit-does").label(), Some("Allow saves it for good."));
            assert_eq!(window.find("commit-note").label(), Some("Changed since you were asked"));
            assert!(window.try_find("back-note").is_none());
            assert_eq!(window.find("saved-yours").label(), Some("Yours"));
            assert_eq!(window.find("lost-yours").label(), Some("Yours, would be lost"));
            let menu = |window: &mut Window, id: &'static str| window.within(id).try_find("popup").is_some();
            assert!(menu(window, "commit-always") && !menu(window, "back-always"));
        });
        for click in ["back-deny", "back-allow"] {
            harness::act(cx, window, |window, cx| window.click(click, cx));
        }
        assert_eq!(*got.borrow(), [WriteAnswer::Deny, WriteAnswer::Allow]);
    }
}
