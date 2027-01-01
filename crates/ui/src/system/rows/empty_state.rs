//! EmptyState: what a place shows before it has anything, and why
//! (canvas component EmptyState). Center wraps the kit's Empty (header
//! with an Icon media, title, description; the action as its content);
//! Inline is one section of a list, a row. The icon's tone says what the
//! emptiness means (nothing here, ran with nothing to show, failed); the
//! description may hold keycaps. Board "rows-headers-empty-loading".
//!
//! Not here: a drop target or a transcript's welcome text (a screen's own
//! row, which may hold an inline state), and a spinner (`LoadingRow`).

use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::component::empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, ClickEvent, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div};

use crate::system::{OnClick, Tone, words};
use crate::AppIcon;

#[derive(IntoElement)]
pub struct EmptyState {
    id: SharedString,
    icon: AppIcon,
    tone: Tone,
    title: SharedString,
    description: Option<SharedString>,
    rich: Option<AnyElement>,
    action: Option<(SharedString, SharedString, OnClick)>,
    other: Option<(SharedString, SharedString, OnClick)>,
    inline: bool,
}

impl EmptyState {
    /// `id` is unique per state (a list may show several inline ones); its
    /// words derive theirs from it.
    pub fn new(id: impl Into<SharedString>, icon: AppIcon, title: impl Into<SharedString>) -> Self {
        Self { id: id.into(), icon, tone: Tone::Muted, title: title.into(), description: None, rich: None, action: None, other: None, inline: false }
    }

    /// What the icon says: muted by default (nothing here), success for a
    /// statement that ran with nothing to show, danger for one that failed.
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    /// What will show here, and how it gets here.
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// The description as content of its own: words with keycaps in them
    /// ("Press ⌫ to search everything"). It is drawn at the description's
    /// size and colour and wins over [`EmptyState::description`].
    pub fn rich_description(mut self, content: impl IntoElement) -> Self {
        self.rich = Some(content.into_any_element());
        self
    }

    /// The one thing to do about it ("Show all"): an outline button.
    pub fn action(mut self, id: impl Into<SharedString>, label: impl Into<SharedString>, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.action = Some((id.into(), label.into(), Rc::new(handler)));
        self
    }

    /// Another way on, after the first, where there are truly two (no tab
    /// open: a query or a terminal; board "tabs-from-panel").
    pub fn other_action(mut self, id: impl Into<SharedString>, label: impl Into<SharedString>, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.other = Some((id.into(), label.into(), Rc::new(handler)));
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
        let icon_colour = self.tone.fg(cx);
        let title = words(self.title).id(SharedString::from(format!("{}-title", self.id))).text_sm().font_weight(FontWeight::SEMIBOLD);
        let description_id = SharedString::from(format!("{}-description", self.id));
        let description: Option<AnyElement> = match (self.rich, self.description) {
            (Some(rich), _) => Some(div().id(description_id).text_xs().text_color(muted).child(rich).into_any_element()),
            (None, Some(d)) => Some(words(d).id(description_id).text_xs().text_color(muted).into_any_element()),
            (None, None) => None,
        };
        if self.inline {
            return h_flex()
                .w_full()
                .items_start()
                .gap_2()
                .px_1()
                .py_2()
                .child(Icon::new(self.icon).small().text_color(icon_colour))
                .child(v_flex().flex_1().min_w_0().gap_0p5().child(title).children(description))
                .children(self.action.into_iter().chain(self.other).map(action_button))
                .into_any_element();
        }
        let header = EmptyHeader::new()
            .media(EmptyMedia::new().with_variant(EmptyMediaVariant::Icon).child(Icon::new(self.icon).text_color(icon_colour)))
            .title(EmptyTitle::new().child(title));
        let header = match description {
            Some(d) => header.description(EmptyDescription::new().child(d)),
            None => header,
        };
        let empty = Empty::new().header(header);
        let empty: AnyElement = match (self.action, self.other) {
            (None, None) => empty.into_any_element(),
            (Some(action), None) => empty.content(EmptyContent::new().child(action_button(action))).into_any_element(),
            (action, other) => {
                let both = h_flex().gap_2().children(action.into_iter().chain(other).map(action_button));
                empty.content(EmptyContent::new().child(both)).into_any_element()
            }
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
    fn two_ways_on_stand_side_by_side_and_each_acts(cx: &mut TestAppContext) {
        let gone = Rc::new(Cell::new(""));
        let seen = gone.clone();
        let window = harness::mount(cx, move |_, _| {
            let (query, terminal) = (seen.clone(), seen.clone());
            EmptyState::new("empty", AppIcon::Query, "No tabs open")
                .action("new-query", "New query tab", move |_, _, _| query.set("query"))
                .other_action("new-terminal", "New terminal", move |_, _, _| terminal.set("terminal"))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let (first, other) = (window.find("new-query").bounds(), window.find("new-terminal").bounds());
            assert!(first.right() <= other.left() && first.top() == other.top(), "{first:?} then {other:?}");
        });
        harness::act(cx, window, |window, cx| window.click("new-terminal", cx));
        assert_eq!(gone.get(), "terminal");
        harness::act(cx, window, |window, cx| window.click("new-query", cx));
        assert_eq!(gone.get(), "query");
    }

    #[gpui_kit::test]
    fn a_rich_description_keeps_its_words_and_keys(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            EmptyState::new("empty", AppIcon::Search, "No tables match “ord”")
                .tone(Tone::Danger)
                .rich_description(gpui_kit::component::h_flex().gap_1().child(words("Start with")).child(crate::system::Keycap::text("?")).child(words("to see the prefixes.")))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let labels = harness::labels(window);
            assert_eq!(labels.first().map(String::as_str), Some("No tables match “ord”"), "{labels:?}");
            assert!(labels.iter().any(|l| l == "Start with") && labels.iter().any(|l| l == "to see the prefixes."), "{labels:?}");
        });
    }

    #[gpui_kit::test]
    fn inline_is_a_row_with_the_same_words(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| EmptyState::new("empty", AppIcon::Agent, "Nothing needs you").description("Waits show here.").inline().into_any_element());
        harness::look(cx, window, |window, _| assert_eq!(harness::labels(window), ["Nothing needs you", "Waits show here."]));
    }
}
