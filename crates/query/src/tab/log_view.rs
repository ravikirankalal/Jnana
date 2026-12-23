//! Activity as a view of its own, embedded cached: a frame provoked elsewhere
//! in the window (typing, a hover or a scroll in another pane) reuses what
//! it last drew. It draws again when the tab changes, when something inside
//! it does (a hover, its scroll, a grid, the find field), when its place
//! changes size and when gpui redraws the whole window (a focus change, a
//! press on something clickable, a tooltip, keys after the pointer).
//!
//! Not here: what it draws ([`super::log_ui`]), what the log holds
//! ([`super::log`]).

use gpui_kit::{AnyElement, Context, Empty, Entity, IntoElement, Render, StyleRefinement, Styled as _, Subscription, WeakEntity, Window};

use super::QueryTab;

pub(super) struct LogView {
    tab: WeakEntity<QueryTab>,
    /// Times it has drawn: a test pins that a frame elsewhere adds none.
    pub(super) renders: usize,
    /// The tab notified since the last draw (`JNANA_TIMING`).
    tab_changed: bool,
    _watch: Subscription,
}

impl LogView {
    pub(super) fn new(tab: &Entity<QueryTab>, cx: &mut Context<Self>) -> Self {
        // A cached view is not drawn for its parent's notify: it watches.
        let watch = cx.observe(tab, |this, _, cx| {
            this.tab_changed = true;
            cx.notify();
        });
        Self { tab: tab.downgrade(), renders: 0, tab_changed: true, _watch: watch }
    }
}

impl Render for LogView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        let why = match (std::mem::take(&mut self.tab_changed), window.is_a11y_active()) {
            (true, _) => "after the tab changed",
            (false, true) => "with the tab unchanged (not cached: the accessibility tree is being read)",
            (false, false) => "with the tab unchanged (something inside it, its size, or a whole-window redraw)",
        };
        let renders = self.renders;
        match self.tab.upgrade() {
            Some(tab) => tab.update(cx, |tab, cx| tab.render_log(renders, why, window, cx)),
            None => Empty.into_any_element(),
        }
    }
}

impl QueryTab {
    /// Activity's place in the output. Not cached while something reads the
    /// accessibility tree (a screen reader, the automation tools): gpui
    /// leaves a reused view's nodes out of the tree.
    pub(super) fn log_element(&self, window: &Window) -> AnyElement {
        if window.is_a11y_active() {
            return self.log_view.clone().into_any_element();
        }
        self.log_view.clone().cached(StyleRefinement::default().size_full().min_h_0()).into_any_element()
    }
}
