//! SectionHeader: the heading of a panel section or a group in a list: its
//! title, quiet words on the right (a count, "since 16:39"), optionally
//! with a fold mark that folds the group, or as a muted band across a table
//! (canvas component SectionHeader; board "rows-headers-empty-loading").
//!
//! Not here: a group that is a drag target, renames in place or is the
//! selected row (the Connections list's group row): that is a screen's
//! row, which may hold this header's words but owns its own states.

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::{
    App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    prelude::FluentBuilder as _, rems,
};

use crate::AppIcon;
use crate::system::words;

type OnToggle = Rc<dyn Fn(bool, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct SectionHeader {
    id: SharedString,
    label: SharedString,
    meta: Option<SharedString>,
    fold: Option<(bool, OnToggle)>,
    band: bool,
}

impl SectionHeader {
    /// `id` is unique per header; its words derive theirs from it.
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self { id: id.into(), label: label.into(), meta: None, fold: None, band: false }
    }

    /// Quiet words on the right ("since 16:39", a count).
    pub fn meta(mut self, meta: impl Into<SharedString>) -> Self {
        self.meta = Some(meta.into());
        self
    }

    /// A group that folds: a chevron before the title (right when folded,
    /// down when open) and the whole header is the click target.
    /// `on_toggle` is given the folded state the click asks for.
    pub fn foldable(mut self, folded: bool, on_toggle: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.fold = Some((folded, Rc::new(on_toggle)));
        self
    }

    /// A band across a table or a result list: muted fill with a rule above.
    pub fn band(mut self) -> Self {
        self.band = true;
        self
    }
}

impl RenderOnce for SectionHeader {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let (band_fill, rule, hover) = (theme.muted, theme.border, theme.list_hover);
        let id = self.id;
        let fold = self.fold;
        h_flex()
            .id(id.clone())
            .test_support()
            .w_full()
            .items_center()
            .gap_1p5()
            .px(rems(0.875))
            .when(self.band, |d| d.py_1().bg(band_fill).border_t_1().border_color(rule))
            .when(!self.band, |d| d.pt_2().pb_1())
            .when_some(fold, |d, (folded, on_toggle)| {
                d.cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .aria_label(self.label.clone())
                    .on_click(move |_, window, cx| on_toggle(!folded, window, cx))
                    .child(Icon::new(if folded { AppIcon::Collapsed } else { AppIcon::Expanded }).xsmall().text_color(muted))
            })
            .child(words(self.label).id(SharedString::from(format!("{id}-label"))).text_xs().font_weight(FontWeight::SEMIBOLD))
            .children(self.meta.map(|m| words(m).id(SharedString::from(format!("{id}-meta"))).ml_auto().text_xs().text_color(muted)))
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
    fn it_shows_its_title_and_meta(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| SectionHeader::new("section", "Agent activity").meta("since 16:39").into_any_element());
        harness::look(cx, window, |window, _| assert_eq!(harness::labels(window), ["Agent activity", "since 16:39"]));
        let window = harness::mount(cx, |_, _| SectionHeader::new("section", "Agent activity").into_any_element());
        harness::look(cx, window, |window, _| assert_eq!(harness::labels(window), ["Agent activity"]));
    }

    #[gpui_kit::test]
    fn a_band_says_the_same_words(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| SectionHeader::new("band", "Found on this machine").meta("2").band().into_any_element());
        harness::look(cx, window, |window, _| assert_eq!(harness::labels(window), ["Found on this machine", "2"]));
    }

    #[gpui_kit::test]
    fn a_foldable_header_asks_for_the_opposite_state_when_clicked(cx: &mut TestAppContext) {
        let asked = Rc::new(Cell::new(None));
        for folded in [false, true] {
            let seen = asked.clone();
            let window = harness::mount(cx, move |_, _| {
                let seen = seen.clone();
                SectionHeader::new("group", "Staging").meta("3").foldable(folded, move |to, _, _| seen.set(Some(to))).into_any_element()
            });
            harness::look(cx, window, |window, _| assert_eq!(harness::labels(window), ["Staging", "3"]));
            harness::act(cx, window, |window, cx| window.click("group", cx));
            assert_eq!(asked.get(), Some(!folded));
        }
    }
}
