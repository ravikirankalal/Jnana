//! Phase 28, the mark's ink in the rail (board "rail-mark"): the even mark
//! as it is and in two softer shades, each large and at true size first in
//! the rail. The Mocks window's Light and Dark switch shows both themes.
//!
//! Not here: the mark's drawing or its shades (`jnana_ui::BrandMark`,
//! `MarkShade`), the app's rail (no shade is used there before approval),
//! or the Dock icon and brand files, which this doesn't concern.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: each shade is the theme's ink and primary mixed toward the rail.
//! - Type: section headings and one short line each.
//! - Layout: three equal columns, the large mark over its rail.
//! - Principles: change one thing across the board, so only strength differs.

use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, px, rems};
use jnana_ui::system::{IconButton, SectionHeader};
use jnana_ui::{AppIcon, BrandMark, MarkLines, MarkShade};

use crate::{Board, EntryPoint};

const OPENS: &[EntryPoint] = &[EntryPoint { place: "the rail's first item: About Jnana", opens: "Preferences > About", new: false }];

pub const RAIL_MARK: Board = Board {
    id: "rail-mark",
    phase: "28",
    title: "The mark: softer ink",
    note: "Now is the theme's ink. Soft dulls the ink and eases the blue the other way, keeping them as far apart. Softer goes further, and they close up. Switch Light and Dark above.",
    entry_points: OPENS,
    size: (780., 520.),
    root: "rail-mark",
    render: rail_mark,
};

fn option(shade: MarkShade, key: &'static str, title: &'static str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let id = |part: &str| SharedString::from(format!("{key}-{part}"));
    let mark = |part: &str, height| BrandMark::new(id(part), px(height)).lines(MarkLines::Even).shade(shade);
    let rail = v_flex()
        .id(id("rail"))
        .test_support()
        .flex_none()
        .w(jnana_ui::RAIL_WIDTH)
        .items_center()
        .gap_1()
        .pt(rems(0.375))
        .pb_1()
        .bg(theme.sidebar)
        .border_r_1()
        .border_color(theme.sidebar_border)
        .child(IconButton::brand_in_rail(id("about"), "About Jnana", mark("glyph", 28.)))
        .child(IconButton::in_rail(id("connections"), AppIcon::Connections, "Connections"))
        .child(IconButton::in_rail(id("database"), AppIcon::Database, "Database").pressed(true));
    v_flex()
        .flex_none()
        .items_center()
        .gap_4()
        .child(SectionHeader::new(id("title"), title))
        // On the rail's own colour, as the shades are mixed for it.
        .child(div().p_6().bg(theme.sidebar).child(mark("large", 180.)))
        .child(rail)
        .into_any_element()
}

fn rail_mark(_: &mut Window, cx: &mut App) -> AnyElement {
    v_flex()
        .id("rail-mark")
        .test_support()
        .size_full()
        .p_3()
        .gap_3()
        .child(
            h_flex()
                .w_full()
                .items_start()
                .justify_around()
                .child(option(MarkShade::Full, "rail-mark-now", "Now", cx))
                .child(option(MarkShade::Soft, "rail-mark-soft", "Soft", cx))
                .child(option(MarkShade::Softer, "rail-mark-softer", "Softer", cx)),
        )
        .child(div().text_xs().text_color(cx.theme().muted_foreground).child(Label::new("The app's mark only; the Dock icon and brand files stay.").id("rail-mark-scope")))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, Bounds, Context, Render, TestAppContext, WindowBounds, WindowOptions, size};

    use super::*;

    struct Host;
    impl Render for Host {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(crate::frame(&RAIL_MARK, window, cx))
        }
    }

    /// The three columns fit, and every mark, large and in its rail, is whole.
    #[gpui_kit::test]
    fn each_shade_fits_with_its_marks_whole(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            jnana_ui::init(cx);
        });
        let (w, h) = RAIL_MARK.size;
        let (window, _) = cx
            .update(|cx| {
                let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(Bounds::new(Default::default(), size(px(w), px(h))))), ..Default::default() };
                gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| Host))
            })
            .expect("open the window");
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            for key in ["rail-mark-now", "rail-mark-soft", "rail-mark-softer"] {
                for part in ["large", "glyph"] {
                    for edge in ["left", "right"] {
                        let strip = window.find(SharedString::from(format!("{key}-{part}-{edge}-edge")));
                        assert!(strip.visible(), "{key} {part}: cut on the {edge}");
                        assert!(strip.bounds().right() <= px(w) && strip.bounds().bottom() <= px(h), "{key} {part}: outside the board");
                    }
                }
            }
        })
        .expect("the window is open");
    }
}
