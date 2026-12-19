//! LinkButton: where something happened, named, one click away ("Terminal
//! 2 · block 6 ›"), canvas component LinkButton. Wraps the kit's link
//! Button (xsmall, with the icon); adds the muted detail and the ›.

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{App, ClickEvent, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, prelude::FluentBuilder as _};

use crate::system::{OnClick, Tone, words};
use crate::AppIcon;

#[derive(IntoElement)]
pub struct LinkButton {
    id: SharedString,
    icon: AppIcon,
    label: SharedString,
    detail: Option<SharedString>,
    on_click: Option<OnClick>,
}

impl LinkButton {
    pub fn new(id: impl Into<SharedString>, icon: AppIcon, label: impl Into<SharedString>) -> Self {
        Self { id: id.into(), icon, label: label.into(), detail: None, on_click: None }
    }

    /// Quiet words after the label ("· block 6").
    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into()).filter(|d: &SharedString| !d.is_empty());
        self
    }

    /// Goes there (a tab to the front, its block selected).
    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    /// What a screen reader hears: the label and the detail.
    pub(crate) fn spoken(&self) -> SharedString {
        match &self.detail {
            Some(d) => format!("{} {d}", self.label).into(),
            None => self.label.clone(),
        }
    }
}

impl RenderOnce for LinkButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let link = Tone::Agent.fg(cx);
        let muted = cx.theme().muted_foreground;
        let spoken = self.spoken();
        Button::new(self.id)
            .link()
            .xsmall()
            .icon(Icon::new(self.icon).text_color(link))
            .accessibility_label(spoken)
            // Too long for its place: one line, cut with an ellipsis, never
            // clipped mid-word (QA D2: the header's waiting link).
            .max_w_full()
            .min_w_0()
            .child(words(self.label).min_w_0().truncate().text_xs().text_color(link))
            .children(self.detail.map(|d| words(d).text_xs().text_color(muted)))
            .child(words("›").text_xs().text_color(link))
            .when_some(self.on_click, |b, f| b.on_click(move |e, w, cx| f(e, w, cx)))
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
    fn it_names_the_place_and_goes_there(cx: &mut TestAppContext) {
        let clicks = Rc::new(Cell::new(0));
        let seen = clicks.clone();
        let window = harness::mount(cx, move |_, _| {
            let seen = seen.clone();
            LinkButton::new("where-6", AppIcon::Terminal, "Terminal 2").detail("· block 6").on_click(move |_, _, _| seen.set(seen.get() + 1)).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("where-6").label(), Some("Terminal 2 · block 6"));
            assert_eq!(harness::labels(window), ["Terminal 2", "· block 6", "›"]);
        });
        harness::act(cx, window, |window, cx| window.click("where-6", cx));
        assert_eq!(clicks.get(), 1);
    }

    #[test]
    fn an_empty_detail_is_no_detail() {
        assert_eq!(LinkButton::new("x", AppIcon::Terminal, "Terminal 2").detail("").spoken().as_ref(), "Terminal 2");
    }
}
