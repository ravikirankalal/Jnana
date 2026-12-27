//! "What runs" as a view of its own ([`RunsPanel`]), for the window's panel at
//! the right edge, and the switch that says whether it stands there or in the
//! page.
//!
//! Not here: what it shows (`runs`), the panel and its button (`jnana`).

use gpui_kit::{Context, InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Subscription, WeakEntity, Window, div};

use super::tab::EditSchemaTab;

/// The one switch: `false` until the new layout is approved, and the
/// statements stand at the page's right; `true`, the page is the sheets alone
/// and the window shows [`RunsPanel`] in its panel.
pub(super) const IN_PANEL: bool = false;

pub(super) struct RunsPanel {
    tab: WeakEntity<EditSchemaTab>,
    _subscription: Subscription,
}

impl RunsPanel {
    pub(super) fn new(tab: &gpui_kit::Entity<EditSchemaTab>, cx: &mut Context<Self>) -> Self {
        Self { tab: tab.downgrade(), _subscription: cx.observe(tab, |_, _, cx| cx.notify()) }
    }
}

impl Render for RunsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let column = self.tab.upgrade().map(|tab| tab.update(cx, |tab, cx| tab.runs_column(cx)));
        div().id("edit-schema-panel").size_full().children(column)
    }
}
