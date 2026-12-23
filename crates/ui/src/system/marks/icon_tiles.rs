//! IconTiles: a few things named by a large glyph and a word each, in one
//! centred row (board "crash-reports", phase 27): what goes with a report,
//! or, struck with the ban mark, what never does.
//!
//! Not here: a list with a value per item (`FactList`), or a small mark
//! inside a line (the other marks).

use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div, prelude::FluentBuilder as _, rems,
};

use crate::AppIcon;
use crate::system::words;

/// One row of tiles.
#[derive(IntoElement)]
pub struct IconTiles {
    id: SharedString,
    caption: Option<SharedString>,
    tiles: Vec<(AppIcon, SharedString)>,
    never: bool,
}

impl IconTiles {
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self { id: id.into(), caption: None, tiles: Vec::new(), never: false }
    }

    /// What the row is ("Never sent"): also its accessible name.
    pub fn caption(mut self, caption: impl Into<SharedString>) -> Self {
        self.caption = Some(caption.into());
        self
    }

    /// One thing, by its glyph and a word.
    pub fn tile(mut self, icon: AppIcon, label: impl Into<SharedString>) -> Self {
        self.tiles.push((icon, label.into()));
        self
    }

    /// These are left out: each glyph carries the ban mark.
    pub fn never(mut self) -> Self {
        self.never = true;
        self
    }
}

impl RenderOnce for IconTiles {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, ink, face, back, radius) = (theme.muted_foreground, theme.foreground, theme.muted, theme.popover, theme.radius_lg);
        let id = self.id;
        let never = self.never;
        let part = |p: String| SharedString::from(format!("{id}-{p}"));
        let tiles = self.tiles.into_iter().enumerate().map(|(i, (icon, label))| {
            let ban = never.then(|| {
                div()
                    .id(part(format!("{i}-never")))
                    .test_support()
                    .absolute()
                    .right(rems(-0.375))
                    .bottom(rems(-0.375))
                    .rounded_full()
                    .bg(back)
                    .p_0p5()
                    .child(Icon::new(AppIcon::Refused).size_4().text_color(ink))
            });
            v_flex()
                .w(rems(4.5))
                .items_center()
                .gap_1p5()
                .child(
                    h_flex()
                        .relative()
                        .size(rems(3.))
                        .justify_center()
                        .rounded(radius)
                        .bg(face)
                        .child(Icon::new(icon).size_6().text_color(if never { muted } else { ink }))
                        .children(ban),
                )
                .child(words(label).id(part(format!("{i}"))).text_xs().text_color(muted))
        });
        v_flex()
            .id(id.clone())
            .role(Role::Group)
            .when_some(self.caption.clone(), |d, c| d.aria_label(c))
            .test_support()
            .w_full()
            .items_center()
            .gap_2()
            .children(self.caption.map(|c| words(c).id(part("caption".into())).text_xs().text_color(muted)))
            .child(h_flex().flex_wrap().justify_center().items_start().gap_2().children(tiles))
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn it_names_each_thing_and_marks_what_is_left_out(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            v_flex()
                .child(IconTiles::new("never").caption("Never sent").tile(AppIcon::Query, "SQL").tile(AppIcon::Lock, "Passwords").never())
                .child(IconTiles::new("with").tile(AppIcon::Computer, "macOS"))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("never").label(), Some("Never sent"));
            assert_eq!(harness::labels(window), ["Never sent", "SQL", "Passwords", "macOS"]);
            assert!(window.try_find("never-1-never").is_some(), "struck");
            assert!(window.try_find("with-0-never").is_none(), "what is sent is not");
        });
    }
}
