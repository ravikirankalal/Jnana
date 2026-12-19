//! EmptyState: what a place shows before it has anything, and why
//! (canvas component EmptyState). Center wraps the kit's Empty (header
//! with an Icon media, title, description; the action as its content);
//! Inline is one section of a list, a row.

use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::component::empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, ClickEvent, FontWeight, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window};

use crate::system::{OnClick, words};
use crate::AppIcon;

#[derive(IntoElement)]
pub struct EmptyState {
    id: SharedString,
    icon: AppIcon,
    title: SharedString,
    description: Option<SharedString>,
    action: Option<(SharedString, SharedString, OnClick)>,
    inline: bool,
}

impl EmptyState {
    /// `id` is unique per state (a list may show several inline ones); its
    /// words derive theirs from it.
    pub fn new(id: impl Into<SharedString>, icon: AppIcon, title: impl Into<SharedString>) -> Self {
        Self { id: id.into(), icon, title: title.into(), description: None, action: None, inline: false }
    }

    /// What will show here, and how it gets here.
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// The one thing to do about it ("Show all"): an outline button.
    pub fn action(mut self, id: impl Into<SharedString>, label: impl Into<SharedString>, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.action = Some((id.into(), label.into(), Rc::new(handler)));
        self
    }

    /// One section of a list: a row, not the whole place.
    pub fn inline(mut self) -> Self {
        self.inline = true;
        self
    }
}

fn action_button((id, label, handler): (SharedString, SharedString, OnClick)) -> Button {
    Button::new(id).outline().small().label(label).on_click(move |e, w, cx| handler(e, w, cx))
}

impl RenderOnce for EmptyState {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let title = words(self.title).id(SharedString::from(format!("{}-title", self.id))).text_sm().font_weight(FontWeight::SEMIBOLD);
        let description = self.description.map(|d| words(d).id(SharedString::from(format!("{}-description", self.id))).text_xs().text_color(muted));
        if self.inline {
            return h_flex()
                .w_full()
                .items_start()
                .gap_2()
                .px_1()
                .py_2()
                .child(Icon::new(self.icon).small().text_color(muted))
                .child(v_flex().flex_1().min_w_0().gap_0p5().child(title).children(description))
                .children(self.action.map(action_button))
                .into_any_element();
        }
        let header = EmptyHeader::new()
            .media(EmptyMedia::new().with_variant(EmptyMediaVariant::Icon).child(Icon::new(self.icon).text_color(muted)))
            .title(EmptyTitle::new().child(title));
        let header = match description {
            Some(d) => header.description(EmptyDescription::new().child(d)),
            None => header,
        };
        let empty = Empty::new().header(header);
        let empty: AnyElement = match self.action {
            Some(action) => empty.content(EmptyContent::new().child(action_button(action))).into_any_element(),
            None => empty.into_any_element(),
        };
        empty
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
    fn it_says_what_will_show_and_offers_one_action(cx: &mut TestAppContext) {
        let clicks = Rc::new(Cell::new(0));
        let seen = clicks.clone();
        let window = harness::mount(cx, move |_, _| {
            let seen = seen.clone();
            EmptyState::new("empty", AppIcon::Agent, "Nothing yet")
                .description("What Claude Code does on Shop shows here.")
                .action("show-all", "Show all", move |_, _, _| seen.set(seen.get() + 1))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let labels = harness::labels(window);
            assert!(labels.starts_with(&["Nothing yet".into(), "What Claude Code does on Shop shows here.".into()]), "{labels:?}");
            assert_eq!(window.find("show-all").label(), Some("Show all"));
        });
        harness::act(cx, window, |window, cx| window.click("show-all", cx));
        assert_eq!(clicks.get(), 1);
    }

    #[gpui_kit::test]
    fn inline_is_a_row_with_the_same_words(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| EmptyState::new("empty", AppIcon::Agent, "Nothing needs you").description("Waits show here.").inline().into_any_element());
        harness::look(cx, window, |window, _| assert_eq!(harness::labels(window), ["Nothing needs you", "Waits show here."]));
    }
}
