//! Band: a full-width strip inside a panel, set off from the content by one
//! hairline (board "bands-notes-segments", 19 Dec 2026): a panel's header
//! (hairline under it), a sub-header under that (hairline under it) or a
//! footer (hairline over it). The band owns the hairline, the inset and the
//! height; its content (a title, buttons, a line of words) is the owner's.
//!
//! Plain by default (the panel's own surface shows through). `filled()` makes
//! it a caption strip: the muted fill with small muted words; `tone(..)`
//! tints it by meaning (a warning, a note about the agent). Both are one
//! component with a flag, not two (rule 7 of the library): the hairline,
//! inset and place are the same, only the fill differs.
//!
//! Not here: a section's title with its count or fold (`SectionHeader`,
//! whose `band` is a heading across a table), the top row of a list panel
//! with its filter (`PanelBar`), a note under a control (`Caption`), the
//! results' paging line (`BottomLine`) and a free-standing rounded strip
//! (a card the owner draws).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, rems};

use crate::system::Tone;

#[derive(Clone, Copy)]
enum Place {
    Header,
    SubHeader,
    Footer,
}

#[derive(Clone, Copy)]
enum Fill {
    Plain,
    Muted,
    Tone(Tone),
}

/// The one way a strip over or under a panel's top row stands as a bar: a bar
/// high while what is in it fits one line (its hairline included), taller
/// only where it wraps.
pub(crate) fn bar_high<E: gpui_kit::Styled>(strip: E) -> E {
    strip.min_h(crate::BAR_HEIGHT).py(rems(0.0625))
}

/// One band.
#[derive(IntoElement)]
pub struct Band {
    id: SharedString,
    place: Place,
    fill: Fill,
    bar: bool,
    said: Option<(SharedString, Option<SharedString>)>,
    children: Vec<AnyElement>,
}

impl Band {
    fn new(id: impl Into<SharedString>, place: Place) -> Self {
        Self { id: id.into(), place, fill: Fill::Plain, bar: false, said: None, children: Vec::new() }
    }

    /// A sub-header that stands as a bar of its own: exactly a bar high while
    /// its words fit one line, so the line under it meets the line under the
    /// panel beside it.
    pub fn as_bar(mut self) -> Self {
        self.bar = true;
        self
    }

    /// What happened, as a sentence (`{id}-words`, an alert), and under it
    /// the server's own text in the code face (`{id}-detail`). It takes the
    /// band's width; content added with [`Band::child`] stands after it.
    pub fn words(mut self, words: impl Into<SharedString>, detail: Option<SharedString>) -> Self {
        self.said = Some((words.into(), detail));
        self
    }

    /// A panel's header: the bar's height at least, content centred, the
    /// hairline under it. `id` is unique per band.
    pub fn header(id: impl Into<SharedString>) -> Self {
        Self::new(id, Place::Header)
    }

    /// A strip under the header (a note, a mode, a filter's state): the
    /// hairline under it.
    pub fn sub_header(id: impl Into<SharedString>) -> Self {
        Self::new(id, Place::SubHeader)
    }

    /// The panel's last strip (status words, the step's buttons): the
    /// hairline over it.
    pub fn footer(id: impl Into<SharedString>) -> Self {
        Self::new(id, Place::Footer)
    }

    /// A caption strip: the muted fill, small muted words.
    pub fn filled(mut self) -> Self {
        self.fill = Fill::Muted;
        self
    }

    /// A strip tinted by what it says (small words keep the ink).
    pub fn tone(mut self, tone: Tone) -> Self {
        self.fill = Fill::Tone(tone);
        self
    }

    /// Content, left to right.
    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }
}

impl RenderOnce for Band {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (muted_fill, muted_ink) = (theme.muted, theme.muted_foreground);
        let tinted = match self.fill {
            Fill::Tone(tone) => Some((tone.tint(cx), tone.line(cx))),
            _ => None,
        };
        let line = theme.border;
        let mono = theme.mono_font_family.clone();
        let said = self.said.map(|(words, detail)| {
            let detail = detail.map(|detail| {
                div()
                    .id(SharedString::from(format!("{}-detail", self.id)))
                    .test_support()
                    .role(Role::Label)
                    .aria_label(detail.clone())
                    .font_family(mono.clone())
                    .child(detail)
            });
            v_flex()
                .flex_1()
                .min_w_0()
                .px_1()
                .py_1()
                .text_xs()
                .child(
                    div()
                        .id(SharedString::from(format!("{}-words", self.id)))
                        .test_support()
                        .role(Role::Alert)
                        .aria_label(words.clone())
                        .font_weight(FontWeight::MEDIUM)
                        .child(words),
                )
                .children(detail)
        });
        h_flex()
            .id(self.id)
            .test_support()
            .w_full()
            .flex_none()
            .items_center()
            .gap_2()
            .px(rems(0.75))
            .map(|d| match self.place {
                Place::Header => d.min_h(crate::BAR_HEIGHT).border_b_1(),
                Place::SubHeader if self.bar => bar_high(d).border_b_1(),
                Place::SubHeader => d.py(rems(0.375)).border_b_1(),
                Place::Footer => d.py(rems(0.375)).border_t_1(),
            })
            .border_color(line)
            .map(|d| match (self.fill, tinted) {
                (Fill::Plain, _) => d,
                (_, Some((tint, edge))) => d.bg(tint).border_color(edge).text_xs(),
                (_, None) => d.bg(muted_fill).text_xs().text_color(muted_ink),
            })
            .children(said)
            .children(self.children)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{TestAppContext, div};

    use super::*;
    use crate::system::{harness, words};

    #[gpui_kit::test]
    fn each_place_draws_its_content_left_to_right(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            gpui_kit::component::v_flex()
                .child(Band::header("band-h").child(words("shop").id("h-1")).child(words("12 tables").id("h-2")))
                .child(Band::sub_header("band-s").filled().child(words("Not saved").id("s-1")))
                .child(Band::footer("band-f").tone(Tone::Warning).child(words("Enter to connect").id("f-1")).child(div()))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(harness::labels(window), ["shop", "12 tables", "Not saved", "Enter to connect"]);
            assert!(window.find("h-1").bounds().origin.x < window.find("h-2").bounds().origin.x);
        });
    }

    #[gpui_kit::test]
    fn the_servers_text_stands_under_the_sentence(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| Band::sub_header("band-w").tone(Tone::Danger).words("Row 2 was refused.", Some("ERROR: too long".into())).into_any_element());
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("band-w-words").label(), Some("Row 2 was refused."));
            assert_eq!(window.find("band-w-detail").label(), Some("ERROR: too long"));
            assert!(window.find("band-w-detail").bounds().top() >= window.find("band-w-words").bounds().bottom());
        });
    }

    #[gpui_kit::test]
    fn a_header_is_at_least_the_bars_height_and_spans_the_panel(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| Band::header("band-h").child(words("shop").id("h-1")).into_any_element());
        harness::look(cx, window, |window, _| {
            let band = window.find("band-h").bounds();
            assert!(band.size.height >= crate::BAR_HEIGHT, "the bar's height, as the panel's top row");
            assert_eq!(band.size.width, window.bounds().size.width, "across the panel");
        });
    }

    #[gpui_kit::test]
    fn a_strip_as_a_bar_is_a_bar_high_with_a_button(cx: &mut TestAppContext) {
        use gpui_kit::component::{Sizable as _, button::Button};
        let window = harness::mount(cx, |_, _| {
            Band::sub_header("band-bar").tone(Tone::Danger).as_bar().child(words("Session lost.")).child(Button::new("band-bar-go").small().label("Reconnect")).into_any_element()
        });
        harness::look(cx, window, |window, _| assert_eq!(window.find("band-bar").bounds().size.height, crate::BAR_HEIGHT));
    }

    #[gpui_kit::test]
    fn a_footer_is_only_as_tall_as_its_words_need(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| Band::footer("band-f").filled().child(words("Enter to connect").id("f-1")).into_any_element());
        harness::look(cx, window, |window, _| {
            let band = window.find("band-f").bounds();
            assert!(band.size.height < crate::BAR_HEIGHT * 1.5, "a strip, not a bar");
            assert!(band.size.height > window.find("f-1").bounds().size.height, "room around the words");
        });
    }
}
