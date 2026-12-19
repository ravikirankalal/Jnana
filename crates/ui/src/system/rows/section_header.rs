//! SectionHeader: a panel section's title, with optional quiet words on
//! the right (canvas component SectionHeader). Panel variant only for now.

use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::{App, FontWeight, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, rems};

use crate::system::words;

#[derive(IntoElement)]
pub struct SectionHeader {
    id: SharedString,
    label: SharedString,
    meta: Option<SharedString>,
}

impl SectionHeader {
    /// `id` is unique per header; its words derive theirs from it.
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self { id: id.into(), label: label.into(), meta: None }
    }

    /// Quiet words on the right ("since 16:39").
    pub fn meta(mut self, meta: impl Into<SharedString>) -> Self {
        self.meta = Some(meta.into());
        self
    }
}

impl RenderOnce for SectionHeader {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        h_flex()
            .w_full()
            .items_baseline()
            .gap_2()
            .px(rems(0.875))
            .pt_2()
            .child(words(self.label).id(SharedString::from(format!("{}-label", self.id))).text_sm().font_weight(FontWeight::SEMIBOLD))
            .children(self.meta.map(|m| words(m).id(SharedString::from(format!("{}-meta", self.id))).ml_auto().text_xs().text_color(muted)))
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn it_shows_its_title_and_meta(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| SectionHeader::new("section", "Agent activity").meta("since 16:39").into_any_element());
        harness::look(cx, window, |window, _| assert_eq!(harness::labels(window), ["Agent activity", "since 16:39"]));
        let window = harness::mount(cx, |_, _| SectionHeader::new("section", "Agent activity").into_any_element());
        harness::look(cx, window, |window, _| assert_eq!(harness::labels(window), ["Agent activity"]));
    }
}
