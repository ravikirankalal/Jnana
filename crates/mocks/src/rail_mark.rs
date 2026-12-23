//! Phase 28, the mark in the rail (board "rail-mark"): the wide-lined mark
//! the app draws beside a corrected one with three equal faces, each large
//! under its construction lines and at true size first in the rail.
//!
//! Not here: the mark's drawing (`jnana_ui::BrandMark`), its construction
//! lines (`MarkConstruction`) or the app's rail (the corrected mark is not
//! used there before approval).
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: grey construction lines; amber only for the equal face, the one
//!   thing to compare against.
//! - Type: section headings and short captions of measured numbers.
//! - Layout: two columns, so the top faces stand at one height.
//! - Principles: one bold idea, the same amber face laid over all three of a
//!   drawing's faces; where the ink falls short of it, the face is short.

use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, px, rems};
use jnana_ui::system::{IconButton, MarkConstruction, SectionHeader};
use jnana_ui::{AppIcon, BrandMark, MarkLines};

use crate::{Board, EntryPoint};

const OPENS: &[EntryPoint] = &[EntryPoint { place: "the rail's first item: About Jnana", opens: "Preferences > About", new: false }];

pub const RAIL_MARK: Board = Board {
    id: "rail-mark",
    phase: "28",
    title: "The mark: is its top face as large as its sides?",
    note: "Grey: the three axes, the hexagon and each row's edges. Amber: one face size, laid on all three. Now is in the app; Corrected is not, until approved.",
    entry_points: OPENS,
    size: (860., 780.),
    root: "rail-mark",
    render: rail_mark,
};

/// The rail's head at true size, as `workspace/rail.rs` draws it.
fn rail(lines: MarkLines, key: &str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let id = |part: &str| SharedString::from(format!("{key}-{part}"));
    let mark = BrandMark::new(id("glyph"), px(28.)).lines(lines);
    v_flex()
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
        .border_color(theme.border)
        .child(IconButton::brand_in_rail(id("about"), "About Jnana", mark))
        .child(IconButton::in_rail(id("connections"), AppIcon::Connections, "Connections"))
        .child(IconButton::in_rail(id("database"), AppIcon::Database, "Database").pressed(true))
        .into_any_element()
}

fn option(lines: MarkLines, key: &'static str, title: &'static str, facts: [&'static str; 2], cx: &App) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let fact = |n: usize| div().text_xs().text_color(muted).child(Label::new(facts[n]).id(SharedString::from(format!("{key}-fact-{n}"))));
    v_flex()
        .flex_none()
        .items_center()
        .gap_2()
        .child(SectionHeader::new(SharedString::from(format!("{key}-title")), title))
        .child(MarkConstruction::new(SharedString::from(format!("{key}-plan")), lines))
        .child(fact(0))
        .child(fact(1))
        .child(rail(lines, key, cx))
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
        .child(option(MarkLines::Wide, "rail-mark-wide", "Now (wide lines)", ["Top edge 91.9, side slope 94.5, side height 97.1", "Rows 24.3 thick; all lines 10.5"], cx))
        .child(option(MarkLines::Even, "rail-mark-even", "Corrected (equal faces)", ["Top edge, side slope and side height: all 94.5", "Rows 23.4 thick; all lines 10.5, both gaps in the blue too"], cx))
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

    /// Both columns fit the frame, and each rail's mark is first and whole.
    #[gpui_kit::test]
    fn both_drawings_fit_with_their_rail_marks_whole(cx: &mut TestAppContext) {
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
            for key in ["rail-mark-wide", "rail-mark-even"] {
                let find = |part: &str| window.find(SharedString::from(format!("{key}-{part}"))).bounds();
                let (plan, rail, about, next) = (find("plan"), find("rail"), find("about"), find("connections"));
                assert!(plan.right() <= px(w) && rail.bottom() <= px(h), "{key}: {plan:?} {rail:?}");
                assert!(about.bottom() <= next.top(), "{key}: the mark is first");
                for edge in ["glyph-left-edge", "glyph-right-edge"] {
                    assert!(window.find(SharedString::from(format!("{key}-{edge}"))).visible(), "{key}: the mark is cut");
                }
            }
        })
        .expect("the window is open");
    }
}
