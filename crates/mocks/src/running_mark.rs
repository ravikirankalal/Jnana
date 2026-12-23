//! Phase 28, the rail's mark while a query runs (board "running-mark"): the
//! blue part travels round the cube, live in the rail and in still frames,
//! for the corrected drawing the app's rail draws and the wide-lined one it
//! replaced.
//!
//! Not here: the drawing or its motion (`jnana_ui::BrandMark`), its shades
//! (board "rail-mark") or knowing what runs (the app's rail).
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: the mark's own ink and lit blue; nothing added.
//! - Type: section headings and a time under each frame.
//! - Layout: the two rails running at the left, their frames in a row beside.
//! - Principles: one moving thing on the board's surface per rail; the frames
//!   are the same motion held, so what moves can be checked standing still.

use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, px, rems};
use jnana_ui::system::{IconButton, SectionHeader};
use jnana_ui::{AppIcon, BrandMark, MarkLines};

use crate::{Board, EntryPoint};

/// What starts the motion and what stops it. It is one rule in the app: it
/// moves while any connection's session has a statement in flight, in whole
/// turns, so one that ends in milliseconds is seen too.
const OPENS: &[EntryPoint] = &[
    EntryPoint { place: "Run (⌘↵), run script (⌘⇧↵), Run file, Explain", opens: "starts it, in any tab, front or not", new: true },
    EntryPoint { place: "a table or view tab loading rows", opens: "starts it", new: true },
    EntryPoint { place: "a terminal statement", opens: "starts it", new: true },
    EntryPoint { place: "an agent's query", opens: "starts it, like the user's", new: true },
    EntryPoint { place: "waiting on a row lock (the statement was sent)", opens: "keeps it moving", new: true },
    EntryPoint { place: "waiting for you: a confirmation, a password, Review", opens: "does not move: nothing was sent", new: true },
    EntryPoint { place: "done, an error, cancel (Esc, ⌃C) or a lost connection", opens: "finishes its turn and rests, once no other statement runs", new: true },
    EntryPoint { place: "reduced motion", opens: "stays at rest", new: true },
];

pub const RUNNING_MARK: Board = Board {
    id: "running-mark",
    phase: "28",
    title: "The mark while a query runs",
    note: "One turn in 2 s, at 30 frames a second. Left: running. Right: the same turn held at five moments.",
    entry_points: OPENS,
    size: (820., 460.),
    root: "running-mark",
    render: running_mark,
};

/// The frames' places in the turn, and their times.
const FRAMES: [(f32, &str); 5] = [(0., "0 s: rest"), (0.125, "0.25 s"), (0.25, "0.5 s"), (0.5, "1 s: behind"), (0.75, "1.5 s")];

fn row(lines: MarkLines, key: &'static str, title: &'static str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let id = |part: String| SharedString::from(format!("{key}-{part}"));
    let mark = |part: String| BrandMark::new(id(part), px(28.)).lines(lines);
    let rail = v_flex()
        .id(id("rail".into()))
        .test_support()
        .flex_none()
        .w(jnana_ui::RAIL_WIDTH)
        .items_center()
        .gap_1()
        .py_1()
        .bg(theme.sidebar)
        .border_r_1()
        .border_color(theme.border)
        .child(IconButton::brand_in_rail(id("about".into()), "About Jnana: a query is running", mark("live".into()).loading()))
        .child(IconButton::in_rail(id("connections".into()), AppIcon::Connections, "Connections"));
    let frames = FRAMES.iter().enumerate().map(|(n, &(turn, time))| {
        v_flex()
            .items_center()
            .gap_2()
            .w(rems(5.))
            .child(mark(format!("frame-{n}")).held(turn))
            .child(div().text_xs().text_color(theme.muted_foreground).child(Label::new(time).id(id(format!("time-{n}")))))
    });
    v_flex()
        .gap_2()
        .child(SectionHeader::new(id("title".into()), title))
        .child(h_flex().gap_6().items_center().child(rail).children(frames))
        .into_any_element()
}

fn running_mark(_: &mut Window, cx: &mut App) -> AnyElement {
    v_flex()
        .id("running-mark")
        .test_support()
        .size_full()
        .items_center()
        .gap_4()
        .p_3()
        .child(row(MarkLines::Even, "running-even", "Corrected (equal faces)", cx))
        .child(row(MarkLines::Wide, "running-wide", "Now (wide lines)", cx))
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
            div().size_full().child(crate::frame(&RUNNING_MARK, window, cx))
        }
    }

    /// Both rails and every frame fit, with the marks whole, running or held.
    #[gpui_kit::test]
    fn the_running_marks_and_their_frames_fit_whole(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            jnana_ui::init(cx);
        });
        let (w, h) = RUNNING_MARK.size;
        let (window, _) = cx
            .update(|cx| {
                let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(Bounds::new(Default::default(), size(px(w), px(h))))), ..Default::default() };
                gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| Host))
            })
            .expect("open the window");
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            for key in ["running-even", "running-wide"] {
                for part in ["live", "frame-0", "frame-4"] {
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
