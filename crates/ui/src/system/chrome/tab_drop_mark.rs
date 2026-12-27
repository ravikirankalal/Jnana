//! TabDropMark: what the tab strip draws while a tab is being dragged to a
//! new place (board `tabs-reorder`): an insertion line on a tab's edge, a
//! highlight on the tab under the pointer, a gap that opens where the tab
//! will land, a refusal on a tab that is not a drop target (the pinned
//! scratch tab), and a hint at the strip's edge that dragging there scrolls
//! it. Every mark is named for a screen reader ("Drop here, after
//! order_items"). `DraftSheet` draws the same line between its rows.
//!
//! The line, the highlight, the refusal and the edge hint lie over the tab or
//! strip they are a child of, which is the positioned parent, and take no
//! room, so no tab moves; only the gap is in the flow, as wide as the tab
//! being dragged.
//!
//! Not here: starting a drag or dropping (the tab's `on_drag` and `on_drop`),
//! the ghost under the pointer (the screen's drag view), the count chips for
//! tabs out of view (`HiddenTabsChip`), and where in the order a drop lands.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, rems,
};

use crate::AppIcon;
use crate::system::{MarkKind, StateMark, StripSide};

#[derive(Clone, Copy)]
enum Kind {
    Line(StripSide),
    Between(bool),
    Target,
    Gap(Pixels),
    Refused,
    EdgeScroll(StripSide),
}

#[derive(IntoElement)]
pub struct TabDropMark {
    id: SharedString,
    label: SharedString,
    kind: Kind,
}

impl TabDropMark {
    /// A line on `edge` of the tab it is a child of: the drop lands there.
    pub fn line(id: impl Into<SharedString>, label: impl Into<SharedString>, edge: StripSide) -> Self {
        Self { id: id.into(), label: label.into(), kind: Kind::Line(edge) }
    }

    /// The same line over (`above`) or under the row it is a child of, in a
    /// list whose rows are dragged up and down.
    pub fn between_rows(id: impl Into<SharedString>, label: impl Into<SharedString>, above: bool) -> Self {
        Self { id: id.into(), label: label.into(), kind: Kind::Between(above) }
    }

    /// The tab under the pointer, which the dragged tab will swap with.
    pub fn target(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self { id: id.into(), label: label.into(), kind: Kind::Target }
    }

    /// A gap in the flow, `width` wide (the dragged tab's), where it will land.
    pub fn gap(id: impl Into<SharedString>, label: impl Into<SharedString>, width: Pixels) -> Self {
        Self { id: id.into(), label: label.into(), kind: Kind::Gap(width) }
    }

    /// A tab that takes no drop (the pinned scratch tab): dimmed, with the
    /// refused mark.
    pub fn refused(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self { id: id.into(), label: label.into(), kind: Kind::Refused }
    }

    /// The strip's `edge` while the pointer is on it: dragging there scrolls
    /// the strip that way.
    pub fn edge_scroll(id: impl Into<SharedString>, label: impl Into<SharedString>, edge: StripSide) -> Self {
        Self { id: id.into(), label: label.into(), kind: Kind::EdgeScroll(edge) }
    }
}

impl RenderOnce for TabDropMark {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (ring, tint, radius, background) = (theme.ring, theme.drop_target, theme.radius, theme.background);
        let named = div().id(self.id).test_support().role(Role::Label).aria_label(self.label);
        match self.kind {
            // 2 px, like the open tab's line.
            Kind::Line(edge) => {
                let line = named.absolute().top_0().bottom_0().w(rems(2. / 15.)).bg(ring);
                match edge {
                    StripSide::Left => line.left(rems(-1. / 15.)),
                    StripSide::Right => line.right(rems(-1. / 15.)),
                }
                .into_any_element()
            }
            Kind::Between(above) => {
                let line = named.absolute().left_0().right_0().h(rems(2. / 15.)).bg(ring);
                if above { line.top(rems(-1. / 15.)) } else { line.bottom(rems(-1. / 15.)) }.into_any_element()
            }
            Kind::Target => named.absolute().top_0().bottom_0().left_0().right_0().rounded(radius).bg(tint).border_1().border_color(ring).into_any_element(),
            Kind::Gap(width) => named.flex_none().w(width).h(rems(2.)).rounded(radius).bg(tint).border_1().border_dashed().border_color(ring).into_any_element(),
            Kind::Refused => named
                .absolute()
                .top_0()
                .bottom_0()
                .left_0()
                .right_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(background.opacity(0.6))
                .child(StateMark::new(MarkKind::Refused).tight())
                .into_any_element(),
            Kind::EdgeScroll(edge) => {
                let band = named.absolute().top_0().bottom_0().w(rems(3.)).flex().items_center().justify_center().bg(tint);
                let (band, icon) = match edge {
                    StripSide::Left => (band.left_0(), AppIcon::Back),
                    StripSide::Right => (band.right_0(), AppIcon::Forward),
                };
                band.child(Icon::new(icon).xsmall()).into_any_element()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::h_flex;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{TestAppContext, px};

    use super::*;
    use crate::system::harness;

    /// Each mark is named, the overlays take no room and fill or edge their
    /// tab, and the gap is as wide as it is told.
    #[gpui_kit::test]
    fn the_marks_are_named_the_overlays_take_no_room_and_the_gap_is_as_wide_as_told(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            h_flex()
                .w(px(600.))
                .h(px(40.))
                .items_center()
                .child(div().id("tab-a").test_support().relative().w(px(120.)).h(px(36.)).child(TabDropMark::line("mark-line", "Drop here, before orders", StripSide::Left)))
                .child(div().id("tab-b").test_support().relative().w(px(120.)).h(px(36.)).child(TabDropMark::target("mark-target", "Swap with orders")))
                .child(TabDropMark::gap("mark-gap", "Drop here, between orders and products", px(100.)))
                .child(div().id("tab-c").test_support().relative().w(px(120.)).h(px(36.)).child(TabDropMark::refused("mark-refused", "Scratch tab takes no drop")))
                .child(div().id("tab-d").test_support().relative().w(px(120.)).h(px(36.)).child(TabDropMark::edge_scroll("mark-edge", "Scrolls the tabs right", StripSide::Right)))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            for (id, label) in [
                ("mark-line", "Drop here, before orders"),
                ("mark-target", "Swap with orders"),
                ("mark-gap", "Drop here, between orders and products"),
                ("mark-refused", "Scratch tab takes no drop"),
                ("mark-edge", "Scrolls the tabs right"),
            ] {
                assert_eq!(window.find(id).label(), Some(label), "{id} is named");
            }
            let (tab_a, line) = (window.find("tab-a").bounds(), window.find("mark-line").bounds());
            assert_eq!((tab_a.size.width, line.size.height), (px(120.), tab_a.size.height), "the line takes no room and runs the tab's height");
            assert!(line.size.width < px(4.) && line.left() <= tab_a.left(), "a thin line on the tab's start edge: {line:?}");
            assert_eq!(window.find("mark-target").bounds(), window.find("tab-b").bounds(), "the highlight fills its tab");
            assert_eq!(window.find("mark-gap").bounds().size.width, px(100.), "the gap is as wide as the dragged tab");
            assert_eq!(window.find("mark-refused").bounds(), window.find("tab-c").bounds(), "the refusal covers its tab");
            let (tab_d, edge) = (window.find("tab-d").bounds(), window.find("mark-edge").bounds());
            assert_eq!(edge.right(), tab_d.right(), "the edge hint lies on the strip's edge");
        });
    }
}
