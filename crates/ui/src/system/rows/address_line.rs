//! AddressLine: a connection spelled out as one line, its connection string,
//! in the code face with its copy button (board "connection-form"). The part
//! a user changed is lit in the accent, as the mark lights the part a query
//! found. Empty, it shows what it takes. Where a string is typed or pasted,
//! the owner hands it the input (`field`) and the line is its frame.
//!
//! Not here: a command to run elsewhere (`CopyLine`), text shown whole over
//! several lines (`ExactText`), the input's state and what a string does to a
//! form, or how the string is built and what it leaves out (the owner's: it
//! passes the password already masked).

use std::ops::Range;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, FontWeight, HighlightStyle, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledText, Window, div, prelude::FluentBuilder as _, rems,
};

use crate::AppIcon;
use crate::system::{IconButton, OnClick};

/// One connection string.
#[derive(IntoElement)]
pub struct AddressLine {
    id: SharedString,
    text: String,
    lit: Vec<Range<usize>>,
    placeholder: SharedString,
    on_copy: Option<OnClick>,
    field: Option<AnyElement>,
}

impl AddressLine {
    /// `id` names the line's parts: "{id}-text" and "{id}-copy".
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self { id: id.into(), text: String::new(), lit: Vec::new(), placeholder: SharedString::default(), on_copy: None, field: None }
    }

    /// The input the string is typed or pasted into, drawn in the line's place
    /// for words. The parts still say whether there is anything to copy.
    pub fn field(mut self, input: impl IntoElement) -> Self {
        self.field = Some(input.into_any_element());
        self
    }

    /// The next part of the string, as it is.
    pub fn part(mut self, text: impl Into<SharedString>) -> Self {
        self.text.push_str(&text.into());
        self
    }

    /// The next part of the string, one the user changed.
    pub fn changed(mut self, text: impl Into<SharedString>) -> Self {
        let start = self.text.len();
        self.text.push_str(&text.into());
        if self.text.len() > start {
            self.lit.push(start..self.text.len());
        }
        self
    }

    /// The words of a line with no part yet ("Paste a connection string").
    pub fn placeholder(mut self, text: impl Into<SharedString>) -> Self {
        self.placeholder = text.into();
        self
    }

    /// The copy button was pressed. It is off while the line is empty.
    pub fn on_copy(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_copy = Some(std::rc::Rc::new(handler));
        self
    }
}

impl RenderOnce for AddressLine {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let empty = self.text.is_empty();
        let said: SharedString = if empty { self.placeholder } else { self.text.into() };
        let style = HighlightStyle { color: Some(theme.primary), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
        let lit: Vec<(Range<usize>, HighlightStyle)> = if empty { Vec::new() } else { self.lit.into_iter().map(|range| (range, style)).collect() };
        let id = self.id;
        let on_copy = self.on_copy;
        // Its word beside the icon: a 24 px target.
        let copy = IconButton::labelled(format!("{id}-copy"), AppIcon::Copy, "Copy")
            .tooltip("Copy connection string · password left out")
            .when(empty, |b| b.disabled_because("nothing to copy yet"))
            .when_some(on_copy, |b, f| b.on_click(move |e, w, cx| f(e, w, cx)));
        h_flex()
            .id(id.clone())
            .test_support()
            .w_full()
            .min_w_0()
            .h(rems(2.))
            .gap_2()
            .pl(rems(10. / 15.))
            .pr_1()
            .items_center()
            .rounded(theme.radius)
            .bg(theme.group_box)
            .border_1()
            .border_color(theme.border)
            .child(match self.field {
                Some(input) => div().flex_1().min_w_0().text_xs().font_family(theme.mono_font_family.clone()).child(input).into_any_element(),
                None => div()
                    .id(SharedString::from(format!("{id}-text")))
                    .test_support()
                    .role(Role::Label)
                    .aria_value(said.clone())
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .font_family(theme.mono_font_family.clone())
                    .text_color(if empty { theme.muted_foreground } else { theme.foreground })
                    .child(StyledText::new(said).with_highlights(lit))
                    .into_any_element(),
            })
            .child(copy)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use gpui_kit::component::v_flex;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn its_parts_read_as_one_line_and_an_empty_one_says_what_it_takes(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            v_flex()
                .child(AddressLine::new("full").part("postgres://app@").changed("db.example.com").part(":5432/shop"))
                .child(AddressLine::new("empty").placeholder("Paste a connection string").changed(""))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let said = harness::labels(window);
            for line in ["postgres://app@db.example.com:5432/shop", "Paste a connection string"] {
                assert!(said.iter().any(|w| w == line), "{line}: {said:?}");
            }
            assert_eq!(window.find("full").bounds().size.height, window.find("empty").bounds().size.height, "the same height empty or full");
            assert!(window.try_find("full-copy").is_some() && window.try_find("empty-copy").is_some(), "the button keeps its place");
        });
    }

    #[gpui_kit::test]
    fn an_input_takes_the_words_place_and_keeps_the_height(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            v_flex()
                .child(AddressLine::new("typed").placeholder("never drawn").field(gpui_kit::div().child(crate::system::words("an input").id("typed-input"))))
                .child(AddressLine::new("read").part("postgres://app@db:5432/shop"))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert!(!harness::labels(window).iter().any(|w| w == "never drawn"));
            assert!(harness::labels(window).iter().any(|w| w == "an input"));
            assert_eq!(window.find("typed").bounds().size.height, window.find("read").bounds().size.height);
        });
    }

    #[gpui_kit::test]
    fn copy_reaches_the_owner(cx: &mut TestAppContext) {
        use std::cell::Cell;
        use std::rc::Rc;

        let clicks = Rc::new(Cell::new(0));
        let seen = clicks.clone();
        let window = harness::mount(cx, move |_, _| {
            let seen = seen.clone();
            AddressLine::new("line").part("oracle://app@SHOPPROD").on_copy(move |_, _, _| seen.set(seen.get() + 1)).into_any_element()
        });
        harness::look(cx, window, |_, _| {});
        harness::act(cx, window, |window, cx| window.click("line-copy", cx));
        assert_eq!(clicks.get(), 1);
    }
}
