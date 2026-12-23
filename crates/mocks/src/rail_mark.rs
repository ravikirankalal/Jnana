//! Phase 28, the mark in the rail (board "rail-mark"): as it is now at the
//! foot, two proposals there, and one with it first in the rail, each at
//! true size at rest and under the pointer, and enlarged.
//!
//! Not here: the mark's drawing (`jnana_ui::BrandMark`) or the app's rail
//! (not before approval).
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. Ink, paper and lapis, as the brand has them.
//! - Type: section headings and two captions only.
//! - Layout: four columns side by side, so the eye compares across; each is
//!   the rail at true size twice, then the mark's end of it enlarged.
//! - Principles: one bold idea, a centre line through the enlarged view, so
//!   whether the mark sits with the icons beside it can be seen.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, px, rems};
use jnana_ui::system::{IconButton, SectionHeader};
use jnana_ui::{AppIcon, BrandMark, MarkLines};

use crate::{Board, EntryPoint};

const OPENS: &[EntryPoint] = &[
    EntryPoint { place: "the rail's foot: About Jnana", opens: "Preferences > About", new: false },
    EntryPoint { place: "the rail's first item: About Jnana (Top)", opens: "Preferences > About", new: true },
];

pub const RAIL_MARK: Board = Board {
    id: "rail-mark",
    phase: "28",
    title: "The mark in the rail: its lines and its place",
    note: "B2 at 28 px, full strength. As drawn today the lines where faces meet (6 units of 256) are thinner than the gaps between rows (10.5). Wide: all at 10.5, which departs from the brand file. Now is the app's button, which cuts the mark's sides to 17 px. Top: the wide mark as the first item, the same About button; the foot is empty.",
    entry_points: OPENS,
    size: (1440., 640.),
    root: "rail-mark",
    render: rail_mark,
};

#[derive(Clone, Copy, PartialEq)]
enum Way {
    Now,
    /// The bare mark at 28 px, with these lines.
    Bare(MarkLines),
    /// The wide-lined mark as the rail's first item.
    Top,
}

/// The enlarged view's scale: 28 px drawn at 140.
const BIG: f32 = 5.;

/// The mark as `way` draws it, `scale` times its true size.
fn mark(way: Way, id: SharedString, scale: f32, hover: bool, cx: &App) -> BrandMark {
    let theme = cx.theme();
    match way {
        Way::Now => BrandMark::new(id, px(24. * scale)).ink(if hover { theme.foreground } else { theme.muted_foreground }),
        Way::Bare(lines) => BrandMark::new(id, px(28. * scale)).lines(lines),
        Way::Top => BrandMark::new(id, px(28. * scale)).lines(MarkLines::Wide),
    }
}

/// The space under the About button: none of its own at the top, where the
/// rail's gap spaces it like any other item.
fn foot(way: Way) -> f32 {
    match way {
        Way::Now => 12.,
        Way::Bare(_) => 5.,
        Way::Top => 0.,
    }
}

/// The rail at true size, as `workspace/rail.rs` draws it, over a strip
/// standing for the status bar.
fn rail(way: Way, key: &str, hover: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let id = |part: &str| SharedString::from(format!("{key}-{part}"));
    // "Now" is the app's own button, side padding and all, so it shows what
    // the app shows; the proposals are the library's, which cuts nothing.
    let glyph = mark(way, id("mark"), 1., hover, cx);
    let button = match way {
        Way::Now => Button::new(id("about")).ghost().w(jnana_ui::RAIL_BUTTON).h(jnana_ui::RAIL_BUTTON).accessibility_label("About Jnana").child(glyph).into_any_element(),
        Way::Bare(_) | Way::Top => IconButton::brand_in_rail(id("about"), "About Jnana", glyph).into_any_element(),
    };
    let about = div().flex_none().mb(px(foot(way))).rounded(theme.radius).bg(if hover { theme.accent } else { theme.transparent }).child(button);
    let column = v_flex()
        .id(id("rail"))
        .test_support()
        .flex_none()
        .w(jnana_ui::RAIL_WIDTH)
        .h(rems(17.))
        .items_center()
        .gap_1()
        .pt(rems(0.375))
        .bg(theme.sidebar)
        .border_r_1()
        .border_color(theme.border);
    let (first, last) = if way == Way::Top { (Some(about), None) } else { (None, Some(about)) };
    let column = column
        .children(first)
        .child(IconButton::in_rail(id("connections"), AppIcon::Connections, "Connections"))
        .child(IconButton::in_rail(id("database"), AppIcon::Database, "Database").pressed(true))
        .child(IconButton::in_rail(id("scripts"), AppIcon::Scripts, "Scripts"))
        .child(div().flex_1())
        .children(last);
    v_flex()
        .flex_none()
        .items_center()
        .gap_2()
        .child(v_flex().child(column).child(div().w(jnana_ui::RAIL_WIDTH).h_6().bg(theme.sidebar).border_t_1().border_r_1().border_color(theme.border)))
        .child(Label::new(if hover { "Hover" } else { "Rest" }).id(id("caption")).text_xs().text_color(theme.muted_foreground))
        .into_any_element()
}

/// The mark and the icon next to it, enlarged, on one centre line: the
/// rail's last icon above it, or at the top its first icon below.
fn enlarged(way: Way, key: &str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let cell = px(36. * BIG);
    let top = way == Way::Top;
    let icon = Icon::new(if top { AppIcon::Connections } else { AppIcon::Scripts }).size(px(18. * BIG)).text_color(theme.foreground);
    let icon = h_flex().flex_none().size(cell).justify_center().child(icon).into_any_element();
    let glyph = h_flex().flex_none().size(cell).mb(px(foot(way) * BIG)).justify_center().child(mark(way, format!("{key}-big").into(), BIG, false, cx)).into_any_element();
    let cells = if top { [glyph, icon] } else { [icon, glyph] };
    // The middle of the column inside its right border, as the rail's.
    let centre = div().absolute().top_0().bottom_0().left(px(22. * BIG - 1.)).w(px(1.)).bg(theme.border);
    v_flex()
        .flex_none()
        .w(px(44. * BIG))
        .h(rems(30.))
        .relative()
        .items_center()
        // The rail's own top padding and gap, enlarged.
        .when(top, |this| this.pt(rems(0.375 * BIG)).gap(rems(0.25 * BIG)))
        .when(!top, |this| this.justify_end())
        .bg(theme.sidebar)
        .border_r_1()
        .border_b_1()
        .border_color(theme.border)
        .child(centre)
        .children(cells)
        .into_any_element()
}

fn option(way: Way, key: &'static str, title: &'static str, cx: &App) -> AnyElement {
    v_flex()
        .flex_none()
        .gap_2()
        .child(SectionHeader::new(SharedString::from(format!("{key}-title")), title))
        .child(
            h_flex()
                .items_start()
                .gap_3()
                .px_2()
                .child(rail(way, &format!("{key}-rest"), false, cx))
                .child(rail(way, &format!("{key}-hover"), true, cx))
                .child(enlarged(way, key, cx)),
        )
        .into_any_element()
}

fn rail_mark(_: &mut Window, cx: &mut App) -> AnyElement {
    h_flex()
        .id("rail-mark")
        .test_support()
        .size_full()
        .items_start()
        .justify_around()
        .p_3()
        .child(option(Way::Now, "rail-mark-now", "Now", cx))
        .child(option(Way::Bare(MarkLines::Brand), "rail-mark-b2", "B2", cx))
        .child(option(Way::Bare(MarkLines::Wide), "rail-mark-wide", "B2 wide", cx))
        .child(option(Way::Top, "rail-mark-top", "Top", cx))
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

    /// Each option's mark sits on the rail icons' centre line, as far from
    /// the rail's bottom as from its sides, and all four fit the frame.
    #[gpui_kit::test]
    fn the_proposed_marks_are_centred_and_evenly_placed(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            jnana_ui::init(cx);
        });
        let (window, _) = cx
            .update(|cx| {
                let (w, h) = RAIL_MARK.size;
                let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(Bounds::new(Default::default(), size(px(w), px(h))))), ..Default::default() };
                gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| Host))
            })
            .expect("open the window");
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            for key in ["now", "b2", "wide"] {
                let find = |part: &str| window.find(SharedString::from(format!("rail-mark-{key}-rest-{part}"))).bounds();
                let (icon, mark, rail) = (find("scripts"), find("mark"), find("rail"));
                let off = f32::from(mark.center().x - icon.center().x);
                assert!(off.abs() <= 0.5, "{key}: {off} off the centre line");
                let (side, below) = (f32::from(mark.left() - rail.left()), f32::from(rail.bottom() - mark.bottom()));
                eprintln!("{key}: mark {:?}, {side} beside, {below} below", mark.size);
                if key != "now" {
                    assert!((side - below).abs() <= 1.5, "{key}: {side} beside, {below} below");
                    for edge in ["mark-left-edge", "mark-right-edge"] {
                        assert!(window.find(SharedString::from(format!("rail-mark-{key}-rest-{edge}"))).visible(), "{key}: the mark's sides are cut off");
                    }
                    let big = window.find(SharedString::from(format!("rail-mark-{key}-big"))).bounds();
                    assert!(big.size.height >= px(128.), "{key}: enlarged to {:?}", big.size);
                }
            }
            // Top: first in the rail, whole, on the centre line, spaced like
            // the items under it, and nothing left at the foot.
            for state in ["rest", "hover"] {
                let find = |part: &str| window.find(SharedString::from(format!("rail-mark-top-{state}-{part}"))).bounds();
                let (rail, about, mark) = (find("rail"), find("about"), find("mark"));
                let (connections, database, scripts) = (find("connections"), find("database"), find("scripts"));
                assert!(about.bottom() <= connections.top(), "{state}: the mark is first");
                assert_eq!(connections.top() - about.bottom(), database.top() - connections.bottom(), "{state}: the rail's own gap");
                assert!(rail.bottom() - scripts.bottom() > about.size.height, "{state}: the foot is empty");
                assert!((f32::from(mark.center().x - connections.center().x)).abs() <= 0.5, "{state}: centred");
                for edge in ["mark-left-edge", "mark-right-edge"] {
                    assert!(window.find(SharedString::from(format!("rail-mark-top-{state}-{edge}"))).visible(), "{state}: the mark is cut");
                }
                eprintln!("top {state}: {:?} above the mark, {:?} beside, button to icons {:?}", mark.top() - rail.top(), mark.left() - rail.left(), connections.top() - about.bottom());
            }
            let last = window.find("rail-mark-top-title").bounds();
            assert!(last.right() <= px(RAIL_MARK.size.0), "the last column ends at {:?}", last.right());
            let big = window.find("rail-mark-top-big").bounds();
            assert!(big.right() <= px(RAIL_MARK.size.0) && big.bottom() <= px(RAIL_MARK.size.1), "the enlarged view fits: {big:?}");
        })
        .expect("the window is open");
    }
}
