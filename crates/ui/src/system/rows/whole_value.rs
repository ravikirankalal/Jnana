//! WholeValue: one cell's value in full, the body of the panel docked under a
//! grid (board `whole-value`): all of it, wrapped and scrolling, in the font
//! it has in its cell. It is read there, and typed into there when it is too
//! long for its cell. Typed into, it looks as the open cell does (`OpenCell`):
//! the accent ring, a changed value's amber, an agent's bar, danger for a
//! value its column can't take. One line under it says what the value itself
//! can't (only its start is shown, why it takes no typing), with what can be
//! done about it at the line's end.
//!
//! Not here: the field and what it holds (given), the column's name, the
//! value's length and the commands on it (`DockedPanel`), the words about the
//! old value and the keys (`BottomLine`), and a value typed in its cell
//! (`OpenCell`).

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div,
    prelude::FluentBuilder as _, px, rems,
};

use crate::system::{OnClick, Tone, words};

#[derive(IntoElement)]
pub struct WholeValue {
    id: SharedString,
    field: AnyElement,
    code: bool,
    typing: bool,
    changed: bool,
    agent: bool,
    wrong: bool,
    note: Option<SharedString>,
    offers: Vec<(SharedString, OnClick)>,
}

impl WholeValue {
    /// `field` holds the value, with no border or padding of its own; it
    /// scrolls itself. Parts: `{id}-field`, `{id}-note`, `{id}-offer-{n}`.
    pub fn new(id: impl Into<SharedString>, field: impl IntoElement) -> Self {
        Self {
            id: id.into(),
            field: field.into_any_element(),
            code: false,
            typing: false,
            changed: false,
            agent: false,
            wrong: false,
            note: None,
            offers: Vec::new(),
        }
    }

    /// A value its cell draws in the code face (JSON, binary, a number).
    pub fn code(mut self) -> Self {
        self.code = true;
        self
    }

    /// The keyboard is in it and what is typed changes the value.
    pub fn typing(mut self) -> Self {
        self.typing = true;
        self
    }

    /// It differs from what the server has.
    pub fn changed(mut self) -> Self {
        self.changed = true;
        self
    }

    /// An agent set it.
    pub fn agent(mut self) -> Self {
        self.agent = true;
        self
    }

    /// The column can't take what is typed.
    pub fn wrong(mut self) -> Self {
        self.wrong = true;
        self
    }

    /// What the value doesn't say by itself: "The first 262,144 of 1,048,576
    /// characters".
    pub fn note(mut self, note: impl Into<SharedString>) -> Self {
        self.note = Some(note.into());
        self
    }

    /// What can be done here besides typing: "NULL", "default", "Show all".
    pub fn offer(mut self, label: impl Into<SharedString>, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.offers.push((label.into(), Rc::new(on_click)));
        self
    }
}

impl RenderOnce for WholeValue {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let id = self.id;
        let ring = if self.wrong { Tone::Danger.fg(cx) } else { theme.ring };
        let line = (self.note.is_some() || !self.offers.is_empty()).then(|| {
            let offers = self.offers.into_iter().enumerate().map(|(n, (label, on_click))| {
                Button::new(SharedString::from(format!("{id}-offer-{n}")))
                    .ghost()
                    .compact()
                    .xsmall()
                    .flex_none()
                    .label(label)
                    .on_click(move |e, window, cx| on_click(e, window, cx))
            });
            h_flex()
                .flex_none()
                .w_full()
                .gap_2()
                .px(rems(14. / 15.))
                .py_0p5()
                .items_center()
                .child(div().flex_1().min_w_0().children(
                    self.note.map(|note| words(note).id(SharedString::from(format!("{id}-note"))).text_xs().text_color(theme.muted_foreground)),
                ))
                .children(offers)
        });
        v_flex()
            .id(id.clone())
            .test_support()
            .relative()
            .size_full()
            .min_h_0()
            .when(self.changed, |value| value.child(div().absolute().inset_0().bg(theme.warning.opacity(0.16))))
            .when(self.agent, |value| value.child(div().absolute().left_0().top_0().bottom_0().w(px(2.)).bg(Tone::Agent.fg(cx))))
            .child(
                div()
                    .id(SharedString::from(format!("{id}-field")))
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .px(rems(14. / 15.))
                    .py_1()
                    .text_size(rems(13. / 15.))
                    .when(self.code, |field| field.font_family(theme.mono_font_family.clone()).text_size(rems(12. / 15.)))
                    .child(self.field),
            )
            .children(line)
            // Laid over the edges: a border would move the value.
            .when(self.typing || self.wrong, |value| value.child(div().absolute().inset_0().border_2().border_color(ring)))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    /// A value taller than its room is cut at it, and the line under it
    /// keeps its place.
    #[gpui_kit::test]
    fn a_long_value_stays_in_its_room_over_its_line(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 400., 160., |_, _| {
            let tall = div().id("tall").test_support().h(px(900.)).w_full();
            div().h(px(140.)).child(WholeValue::new("value", tall).note("The first 262,144 of 1,048,576 characters")).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let (field, value) = (window.find("value-field").bounds(), window.find("value").bounds());
            assert!(field.bottom() < value.bottom(), "the line has its room: {field:?} in {value:?}");
            assert!(value.size.height <= px(140.));
            assert!(harness::labels(window).iter().any(|w| w.starts_with("The first 262,144")));
        });
    }

    /// Typing into it moves nothing, and what it offers acts.
    #[gpui_kit::test]
    fn typing_moves_nothing_and_its_offers_act(cx: &mut TestAppContext) {
        let set = Rc::new(Cell::new(false));
        let seen = set.clone();
        let window = harness::mount_sized(cx, 400., 300., move |_, _| {
            let seen = seen.clone();
            let field = |id: &'static str| div().id(id).test_support().child("gift");
            v_flex()
                .child(div().h(px(100.)).child(WholeValue::new("read", field("read-text")).offer("Show all", |_, _, _| {})))
                .child(div().h(px(100.)).child(WholeValue::new("typed", field("typed-text")).typing().changed().offer("NULL", move |_, _, _| seen.set(true))))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let place = |value: &'static str, text: &'static str| {
                let (text, value) = (window.find(text).bounds(), window.find(value).bounds());
                (text.left() - value.left(), text.top() - value.top())
            };
            assert_eq!(place("read", "read-text"), place("typed", "typed-text"));
        });
        harness::act(cx, window, |window, cx| window.click("typed-offer-0", cx));
        assert!(set.get());
    }
}
