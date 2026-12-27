//! Rearranging the bar's tabs by dragging (board tabs-reorder, option B): the
//! value a dragged tab carries and its ghost, what the strip shows while one
//! is over it (a gap where the tab will land, the refusal on the pinned
//! scratch tab, the hint on an edge that scrolls) and the drop.
//!
//! Not here: the order itself, the move and where a drop lands
//! (bar_order.rs: `move_bar_tab`, `drop_place`, `gap_before`), the strip's
//! own drawing (tab_chrome.rs, which calls in here), the marks' look
//! (`jnana_ui::system::TabDropMark`).

use gpui_kit::DragMoveEvent;
use jnana_ui::system::{StripSide, TabDropMark};
use jnana_ui::TabKind;

use super::bar_order::{BarTab, drop_place, gap_before};
use super::tab_chrome::table_mark;
use super::*;

/// A bar tab being dragged: which tab, of which connection's bar, and what
/// its ghost shows. A drag from another connection's bar is refused.
#[derive(Clone)]
pub(super) struct DraggedTab {
    pub(super) id: EntityId,
    pub(super) connection: Uuid,
    title: SharedString,
    icon: AppIcon,
    kind: TabKind,
}

impl DraggedTab {
    pub(super) fn new(id: EntityId, connection: Uuid, title: SharedString, icon: AppIcon, kind: TabKind) -> Self {
        Self { id, connection, title, icon, kind }
    }

    /// `tab`, which can be picked up and dragged with this value and a ghost.
    pub(super) fn carried_by(self, tab: Tab) -> Tab {
        tab.on_drag(self, |dragged, _, _, cx| cx.new(|_| DragGhost(dragged.clone())))
    }
}

/// The ghost under the pointer while a tab is dragged, named for the tree.
struct DragGhost(DraggedTab);

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let icon = jnana_ui::tab_kind_icon(self.0.icon, self.0.kind, false, cx);
        h_flex()
            .id("tab-drag-ghost")
            .test_support()
            .role(gpui_kit::Role::Label)
            .aria_label(format!("Dragging {}", self.0.title))
            .gap_1p5()
            .px_2()
            .py_1()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .shadow_md()
            .text_sm()
            .text_color(theme.popover_foreground)
            .child(jnana_ui::tab_icon_box(icon))
            .child(self.0.title.clone())
    }
}

/// Where the pointer is while a tab is dragged over the strip, as of the last
/// move: what the strip draws from it.
#[derive(Clone, Default, PartialEq)]
pub(super) struct TabDrag {
    /// The dragged tab, and its place in the bar.
    pub(super) id: Option<EntityId>,
    pub(super) from: usize,
    title: SharedString,
    /// The place it would land at (`drop_place`); `None`: nowhere (outside
    /// the strip, or on the scratch tab).
    pub(super) to: Option<usize>,
    /// The pointer is on the pinned scratch tab, which takes no drop.
    pub(super) refused: bool,
    /// The strip is scrolling toward this edge.
    edge: Option<StripSide>,
    /// The dragged tab's width: the gap's.
    width: f32,
}

impl TabDrag {
    /// The dragged tab's width in pixels: what the gap takes.
    pub(super) fn width(&self) -> f32 {
        self.width
    }
}

impl Workspace {
    /// The drag as the strip shows it: nothing unless a drag is under way.
    pub(super) fn tab_drag_shown(&self, cx: &App) -> TabDrag {
        if cx.has_active_drag() { self.tab_drag.clone() } else { TabDrag::default() }
    }

    /// The icon and kind a tab's ghost wears.
    pub(super) fn ghost_mark(tab: &BarTab, cx: &App) -> (AppIcon, TabKind) {
        match tab {
            BarTab::Terminal(_) => (AppIcon::Terminal, TabKind::Terminal),
            BarTab::Schema(_) => (AppIcon::SchemaMap, TabKind::Schema),
            BarTab::Edit(_) => (AppIcon::Write, TabKind::Schema),
            BarTab::Query(q) => {
                let q = q.read(cx);
                if let Some(target) = q.home_target() {
                    table_mark(q.connection(cx).unwrap_or_default(), target, cx)
                } else if q.file_path().is_some() {
                    (AppIcon::Scripts, TabKind::File)
                } else {
                    (AppIcon::Query, TabKind::Query)
                }
            }
        }
    }

    /// The pointer moved with a tab dragged: where it would land, from the
    /// tabs' places at the last frame, and the strip scrolling when the
    /// pointer is on an edge that has more tabs beyond it.
    pub(super) fn drag_tab_over(&mut self, event: &DragMoveEvent<DraggedTab>, window: &mut Window, cx: &mut Context<Self>) {
        let dragged = event.drag(cx).clone();
        let pos = event.event.position;
        let mut next = TabDrag::default();
        if let Some(connection) = self.conns.active_id().filter(|c| *c == dragged.connection)
            && event.bounds.contains(&pos)
        {
            let bar = self.bar_tabs(connection);
            let scroll = self.query_tabs_scroll.clone();
            let view = scroll.bounds();
            if let Some(from) = bar.iter().position(|t| t.entity_id() == dragged.id) {
                next.id = Some(dragged.id);
                next.from = from;
                next.title = dragged.title.clone();
                let scratch = self.conns.get(connection).is_some_and(|c| c.scratch.is_some());
                if scratch && pos.x < view.left() {
                    next.refused = true;
                } else {
                    let dx = scroll.offset().x.clamp(-scroll.max_offset().x, px(0.));
                    // Tabs from the gap on are laid out one gap further
                    // right than they stand without it: counted back, so
                    // opening the gap does not move where the pointer is.
                    let shift = self.tab_drag.width;
                    let open = (self.tab_drag.id == next.id)
                        .then(|| self.tab_drag.to.and_then(|to| gap_before(from, to, bar.len())))
                        .flatten();
                    let mut mids = Vec::with_capacity(bar.len());
                    for ix in 0..bar.len() {
                        let Some(tab) = scroll.bounds_for_item(ix) else { break };
                        let back = if matches!(open, Some(Some(k)) if ix >= k) { shift } else { 0. };
                        mids.push((tab.left() + dx + tab.size.width / 2.).as_f32() - back);
                    }
                    if mids.len() == bar.len() {
                        next.to = Some(drop_place(&mids, pos.x.as_f32(), from));
                        next.width = scroll.bounds_for_item(from).map(|b| b.size.width.as_f32()).unwrap_or(0.);
                    }
                    // Near an edge with more tabs beyond it, the strip scrolls
                    // that way a step at each move of the pointer.
                    let (band, step, max) = (window.rem_size() * 3., window.rem_size() * 0.5, scroll.max_offset().x);
                    if max > px(0.) {
                        if pos.x < view.left() + band && dx < px(0.) {
                            next.edge = Some(StripSide::Left);
                            scroll.set_offset(gpui_kit::point((dx + step).min(px(0.)), scroll.offset().y));
                        } else if pos.x > view.right() - band && dx > -max {
                            next.edge = Some(StripSide::Right);
                            scroll.set_offset(gpui_kit::point((dx - step).max(-max), scroll.offset().y));
                        }
                    }
                }
            }
        }
        if next != self.tab_drag || next.edge.is_some() {
            self.tab_drag = next;
            cx.notify();
        }
    }

    /// The tab `id` of `connection`'s bar let go over the strip: it moves to
    /// where the last pointer move said, unless that was nowhere, the
    /// scratch tab (which takes no drop), or the drag came from another
    /// connection's bar; then nothing changes. `true`: it moved. Which tab is
    /// in front does not change.
    #[doc(hidden)]
    pub fn finish_tab_drag(&mut self, connection: Uuid, id: EntityId, cx: &mut Context<Self>) -> bool {
        let drag = std::mem::take(&mut self.tab_drag);
        cx.notify();
        if self.conns.active_id() != Some(connection) {
            log::info!("tab drop refused: the tab came from another connection's bar");
            return false;
        }
        if drag.refused {
            log::info!("tab drop refused: the scratch tab takes no drop");
            return false;
        }
        match drag.to {
            Some(to) if drag.id == Some(id) => self.move_bar_tab(connection, id, to, cx),
            _ => false,
        }
    }

    /// For the headless tests, which cannot drag with a pointer: what the
    /// last pointer move over the strip said.
    #[doc(hidden)]
    pub fn hover_tab_drag(&mut self, id: EntityId, from: usize, to: Option<usize>, refused: bool) {
        self.tab_drag = TabDrag { id: Some(id), from, to, refused, ..TabDrag::default() };
    }

    /// What lies over the strip while a tab is dragged: the gap where it
    /// will land (laid out by the tab after it, see tab_chrome.rs) and the
    /// hint on the edge that scrolls. In the strip's own coordinates.
    pub(super) fn drag_overlays(&self, rem: Pixels, cx: &App) -> Vec<AnyElement> {
        let drag = self.tab_drag_shown(cx);
        let Some(connection) = self.conns.active_id() else { return Vec::new() };
        let (scroll, strip_left) = (&self.query_tabs_scroll, self.title_bar_measure.get().strip_left);
        let mut out = Vec::new();
        let dx = scroll.offset().x.clamp(-scroll.max_offset().x, px(0.));
        let count = self.bar_tabs(connection).len();
        if let Some(gap) = drag.to.and_then(|to| gap_before(drag.from, to, count)) {
            // Where the tab before the gap ends (the tabs before it do not
            // move), or the strip's start.
            let left = match gap {
                Some(0) => Some(scroll.bounds().left()),
                Some(k) => scroll.bounds_for_item(k - 1).map(|b| b.right() + dx),
                None => scroll.bounds_for_item(count - 1).map(|b| b.right() + dx),
            };
            if let Some(left) = left {
                let label = format!("Drop here: {} lands in this gap", drag.title);
                out.push(
                    div()
                        .absolute()
                        .left(left - strip_left)
                        .top_0()
                        .bottom_0()
                        .flex()
                        .items_center()
                        .child(TabDropMark::gap("tab-drop-gap", label, px(drag.width)))
                        .into_any_element(),
                );
            }
        }
        if let Some(edge) = drag.edge {
            let scratch = self.conns.get(connection).is_some_and(|c| c.scratch.is_some());
            let band = div().absolute().top_0().bottom_0().w(rems(3.));
            let (placed, label) = match edge {
                StripSide::Left => (band.left(if scratch { rem * QUERY_TAB_SCRATCH_REMS } else { px(0.) }), "Dragging here scrolls the tabs left"),
                StripSide::Right => (band.right(rem * QUERY_TAB_BAR_RESERVED_REMS), "Dragging here scrolls the tabs right"),
            };
            out.push(placed.child(TabDropMark::edge_scroll("tab-drop-edge", label, edge)).into_any_element());
        }
        out
    }
}
