//! "What runs" as a view of its own ([`RunsPanel`]), for the window's panel at
//! the right edge: the statements and the foot with Apply. The panel's head is
//! the window's.
//!
//! Not here: what it shows (`runs`), the panel and its button (`jnana`).

use gpui_kit::{Context, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, Styled as _, Subscription, WeakEntity, Window, div};

use super::tab::EditSchemaTab;

pub(super) struct RunsPanel {
    tab: WeakEntity<EditSchemaTab>,
    _subscription: Subscription,
}

impl RunsPanel {
    pub(super) fn new(tab: &gpui_kit::Entity<EditSchemaTab>, cx: &mut Context<Self>) -> Self {
        Self { tab: tab.downgrade(), _subscription: cx.observe(tab, |_, _, cx| cx.notify()) }
    }

    /// ⌘↵ and Esc with the keyboard in the panel mean the same as in the
    /// table.
    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.tab.update(cx, |tab, cx| tab.esc_cancels(event, cx)).unwrap_or(false) {
            return;
        }
        let stroke = &event.keystroke;
        if stroke.key == "enter" && stroke.modifiers.secondary(cx) && !event.is_held {
            cx.stop_propagation();
            _ = self.tab.update(cx, |tab, cx| tab.press_apply(cx));
        }
    }
}

impl Render for RunsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let column = self.tab.upgrade().map(|tab| tab.update(cx, |tab, cx| tab.runs_column(cx)));
        div().id("edit-schema-panel").size_full().on_key_down(cx.listener(Self::key)).children(column)
    }
}
