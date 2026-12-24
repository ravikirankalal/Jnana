//! EdgeJumps: what waits beyond the edges of a scrolled grid (board
//! `edit-flow`): on an edge with changes past it, a small button with an arrow
//! and what is there, which goes to the nearest; and, when asked, ticks down
//! the right side at the places of the changes in the whole table.
//!
//! It fills its parent and draws on its edges, so the caller puts it over the
//! rows' own area: clear of the header, the pinned columns, the lines under
//! the rows and the scrollbars. Only the buttons take the pointer, and a press
//! on one never reaches the rows beneath; the wheel passes through.
//!
//! Above and below count changed rows, by kind; left and right count changed
//! columns. The caller counts; an edge with nothing past it draws nothing.
//! The ticks of a long table are made once ([`EdgeTrack`]) and drawn from
//! that, however often the caller redraws.
//!
//! Not here: which rows and columns are out of view, and going to one (the
//! grid); the counts on the edit strip (`ChangeCounts`).

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px, relative};

use crate::AppIcon;
use crate::system::{ChangeCounts, DiffKind, Tone};

/// Which edge of the view.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edge {
    Above,
    Below,
    Left,
    Right,
}

type OnGo = Rc<dyn Fn(Edge, &mut Window, &mut App)>;

/// Changed rows past one edge: edits, inserts, deletes.
type Kinds = (usize, usize, usize);

/// The most ticks drawn: rows closer together than this share one.
const BUCKETS: usize = 200;

/// The ticks of a table's changed rows: at most [`BUCKETS`] of them.
pub struct EdgeTrack {
    total: usize,
    changed: usize,
    marks: Vec<(f32, DiffKind)>,
}

impl EdgeTrack {
    /// The changed rows' places in a table of `total` rows.
    pub fn new(total: usize, rows: impl IntoIterator<Item = (usize, DiffKind)>) -> Self {
        let mut changed = 0;
        let marks = ticks(total, rows.into_iter().inspect(|_| changed += 1));
        Self { total, changed, marks }
    }
}

#[derive(IntoElement)]
pub struct EdgeJumps {
    id: SharedString,
    above: Kinds,
    below: Kinds,
    left: usize,
    right: usize,
    track: Option<Rc<EdgeTrack>>,
    on_go: Option<OnGo>,
}

/// The colour of a set of changes: a delete among them is told first.
fn tone((edits, _, deletes): Kinds) -> Tone {
    if deletes > 0 {
        Tone::Danger
    } else if edits > 0 {
        Tone::Warning
    } else {
        Tone::Success
    }
}

/// One tick per bucket of the table, the worst kind in it winning.
fn ticks(total: usize, rows: impl Iterator<Item = (usize, DiffKind)>) -> Vec<(f32, DiffKind)> {
    let rank = |kind: DiffKind| match kind {
        DiffKind::Delete => 2,
        DiffKind::Edit => 1,
        DiffKind::Insert => 0,
    };
    let mut buckets = std::collections::BTreeMap::new();
    for (row, kind) in rows {
        let at = row.min(total.saturating_sub(1)) * BUCKETS / total.max(1);
        let held = buckets.entry(at).or_insert(kind);
        if rank(kind) > rank(*held) {
            *held = kind;
        }
    }
    buckets.into_iter().map(|(at, kind)| (at as f32 / BUCKETS as f32, kind)).collect()
}

impl EdgeJumps {
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self { id: id.into(), above: (0, 0, 0), below: (0, 0, 0), left: 0, right: 0, track: None, on_go: None }
    }

    /// Changed rows wholly or partly above the view.
    pub fn above(mut self, edits: usize, inserts: usize, deletes: usize) -> Self {
        self.above = (edits, inserts, deletes);
        self
    }

    /// Changed rows wholly or partly below the view.
    pub fn below(mut self, edits: usize, inserts: usize, deletes: usize) -> Self {
        self.below = (edits, inserts, deletes);
        self
    }

    /// Changed columns, of the rows in view, out of view to the left.
    pub fn left(mut self, columns: usize) -> Self {
        self.left = columns;
        self
    }

    /// Changed columns, of the rows in view, out of view to the right.
    pub fn right(mut self, columns: usize) -> Self {
        self.right = columns;
        self
    }

    /// Ticks at the changed rows' places in a table of `total` rows.
    pub fn track(self, total: usize, rows: impl IntoIterator<Item = (usize, DiffKind)>) -> Self {
        self.track_of(Rc::new(EdgeTrack::new(total, rows)))
    }

    /// [`Self::track`] with the ticks already made.
    pub fn track_of(mut self, track: Rc<EdgeTrack>) -> Self {
        self.track = Some(track);
        self
    }

    /// A button asks to go to the nearest change past its edge.
    pub fn on_go(mut self, handler: impl Fn(Edge, &mut Window, &mut App) + 'static) -> Self {
        self.on_go = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for EdgeJumps {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let on_go = self.on_go;
        let theme = cx.theme().clone();
        let jump = |edge: Edge, icon: AppIcon, said: String, name: String, tone: Tone, cx: &App| {
            let key = match edge {
                Edge::Above => "above",
                Edge::Below => "below",
                Edge::Left => "left",
                Edge::Right => "right",
            };
            let on_go = on_go.clone();
            div().flex_none().block_mouse_except_scroll().rounded(theme.radius).bg(theme.popover).border_1().border_color(tone.fg(cx)).shadow_sm().child(
                Button::new(SharedString::from(format!("{id}-{key}")))
                    .xsmall()
                    .compact()
                    .icon(icon)
                    .label(said)
                    .accessibility_label(name.clone())
                    .tooltip(name)
                    .text_color(tone.fg(cx))
                    .on_click(move |_, window, cx| {
                        if let Some(go) = &on_go {
                            go(edge, window, cx);
                        }
                    }),
            )
        };
        let rows = |edge: Edge, kinds: Kinds, cx: &App| {
            let (edits, inserts, deletes) = kinds;
            (edits + inserts + deletes > 0).then(|| {
                let said = ChangeCounts::text(edits, inserts, deletes);
                let (icon, way) = if edge == Edge::Above { (AppIcon::Up, "above") } else { (AppIcon::Expanded, "below") };
                let name = format!("Go to the next change {way}: {said}");
                jump(edge, icon, said, name, tone(kinds), cx)
            })
        };
        let columns = |edge: Edge, n: usize, cx: &App| {
            (n > 0).then(|| {
                let (icon, way) = if edge == Edge::Left { (AppIcon::Back, "left") } else { (AppIcon::Forward, "right") };
                let name = format!("Go to the next change to the {way}: {n} changed {}", if n == 1 { "column" } else { "columns" });
                jump(edge, icon, n.to_string(), name, Tone::Warning, cx)
            })
        };
        let (above, below) = (rows(Edge::Above, self.above, cx), rows(Edge::Below, self.below, cx));
        let (left, right) = (columns(Edge::Left, self.left, cx), columns(Edge::Right, self.right, cx));
        let track = self.track.map(|track| {
            let EdgeTrack { total, changed, ref marks } = *track;
            let color = |kind: DiffKind| match kind {
                DiffKind::Delete => Tone::Danger,
                DiffKind::Edit => Tone::Warning,
                DiffKind::Insert => Tone::Success,
            };
            div()
                .id(SharedString::from(format!("{id}-track")))
                .test_support()
                .role(Role::Image)
                .aria_label(format!("{changed} changed {} marked along {total}", if changed == 1 { "row" } else { "rows" }))
                .absolute()
                .top_0()
                .bottom_0()
                .right_0()
                .w(px(4.))
                .children(marks.iter().map(|&(at, kind)| div().absolute().left_0().right_0().top(relative(at)).h(px(2.)).bg(color(kind).fg(cx))))
        });
        let row_edge = || h_flex().absolute().left_0().right_0().justify_center();
        let column_edge = || v_flex().absolute().top_0().bottom_0().justify_center();
        div()
            .id(id.clone())
            .test_support()
            .absolute()
            .inset_0()
            .children(track)
            .children(above.map(|b| row_edge().top_0p5().child(b)))
            .children(below.map(|b| row_edge().bottom_0p5().child(b)))
            .children(left.map(|b| column_edge().left_0p5().child(b)))
            // Inside the ticks.
            .children(right.map(|b| column_edge().right_1p5().child(b)))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    /// Only an edge with something past it has a button, each on its own edge,
    /// named with what is there; a click says which.
    #[gpui_kit::test]
    fn each_edge_says_what_is_past_it_and_goes(cx: &mut TestAppContext) {
        let went = Rc::new(RefCell::new(Vec::new()));
        let seen = went.clone();
        let window = harness::mount_sized(cx, 400., 200., move |_, _| {
            let seen = seen.clone();
            div()
                .relative()
                .size_full()
                .child(EdgeJumps::new("e").below(2, 0, 1).right(1).track(1000, [(3, DiffKind::Edit), (900, DiffKind::Delete)]).on_go(move |edge, _, _| seen.borrow_mut().push(edge)))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert!(window.try_find("e-above").is_none() && window.try_find("e-left").is_none(), "nothing there, nothing drawn");
            assert_eq!(window.find("e-below").label(), Some("Go to the next change below: 2 edits · 1 delete"));
            assert_eq!(window.find("e-right").label(), Some("Go to the next change to the right: 1 changed column"));
            assert_eq!(window.find("e-track").label(), Some("2 changed rows marked along 1000"));
            let all = window.find("e").bounds();
            let (below, right) = (window.find("e-below").bounds(), window.find("e-right").bounds());
            assert!(below.bottom() <= all.bottom() && all.bottom() - below.bottom() < px(8.), "on the bottom edge");
            assert!(right.right() <= window.find("e-track").bounds().left() && all.right() - right.right() < px(12.), "on the right edge, inside the ticks");
        });
        harness::act(cx, window, |window, cx| window.click("e-below", cx));
        harness::act(cx, window, |window, cx| window.click("e-right", cx));
        assert_eq!(*went.borrow(), [Edge::Below, Edge::Right]);
    }

    /// A press on a button is the button's alone: the row under it doesn't
    /// hear it, even in the capture phase, where the grid picks rows.
    #[gpui_kit::test]
    fn a_press_on_a_button_never_reaches_what_is_under_it(cx: &mut TestAppContext) {
        let heard = Rc::new(RefCell::new(0));
        let seen = heard.clone();
        let window = harness::mount_sized(cx, 400., 200., move |_, _| {
            let seen = seen.clone();
            div()
                .relative()
                .size_full()
                .child(div().size_full().capture_any_mouse_down(move |_, _, _| *seen.borrow_mut() += 1))
                .child(EdgeJumps::new("e").below(1, 0, 0).on_go(|_, _, _| {}))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| assert!(window.try_find("e-below").is_some()));
        harness::act(cx, window, |window, cx| window.click("e-below", cx));
        assert_eq!(*heard.borrow(), 0);
    }

    /// Rows that share a bucket draw one tick, a delete winning.
    #[gpui_kit::test]
    fn a_long_table_keeps_the_ticks_few(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            div().relative().size_full().child(EdgeJumps::new("e").track(100_000, (0..5_000).map(|row| (row, DiffKind::Edit)))).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("e-track").label(), Some("5000 changed rows marked along 100000"));
            assert!(window.try_find("e-above").is_none() && window.try_find("e-below").is_none());
        });
    }
}
