//! StatusDot: the one small round mark of Jnana, 7.5 px, filled or a ring
//! (canvas component StatusDot; unified with the screens' hand-built dots in
//! the "marks, dots, keycaps and tags" board). A ring is a state that isn't
//! live (Idle, Left, a reconnect under way). It is coloured by a [`Tone`], by
//! the accent (something is open or new here) or by a connection's
//! environment; and it can carry a label, which is its tooltip and its
//! accessible name, for a dot that has no words beside it.
//!
//! Not here: a state that needs a glyph or an animation (`StateMark`), the
//! agent's own mark (`agent/`), or a count (`CountBadge`).

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    App, ElementId, Hsla, InteractiveElement as _, IntoElement, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div, prelude::FluentBuilder as _,
};
use jnana_db::Environment;

use crate::system::Tone;
use crate::environment_color;

/// What colours the dot.
#[derive(Clone, Copy)]
enum Ink {
    Tone(Tone),
    /// The theme's accent: a table open in a tab, a query finished here.
    Accent,
    Environment(Environment),
}

#[derive(IntoElement)]
pub struct StatusDot {
    ink: Ink,
    ring: bool,
    label: Option<SharedString>,
    id: Option<ElementId>,
}

impl StatusDot {
    /// A dot in a tone's colour ([`Tone::Normal`] is plain text colour: an
    /// edit not yet saved).
    pub fn new(tone: Tone) -> Self {
        Self { ink: Ink::Tone(tone), ring: false, label: None, id: None }
    }

    /// A dot in the accent colour: something is open or new here.
    pub fn accent() -> Self {
        Self { ink: Ink::Accent, ring: false, label: None, id: None }
    }

    /// A dot in a connection's environment colour (red on Production,
    /// yellow on Staging, muted otherwise).
    pub fn environment(environment: Environment) -> Self {
        Self { ink: Ink::Environment(environment), ring: false, label: None, id: None }
    }

    /// A ring instead of a filled dot: a state that isn't live.
    pub fn ring(mut self) -> Self {
        self.ring = true;
        self
    }

    /// What the dot says, as its tooltip and its accessible name. Give one
    /// whenever no words sit beside it.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// The element id, for a list that draws several (tests find the dot by
    /// it; the default is `status-dot`).
    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }

    fn color(&self, cx: &App) -> Hsla {
        match self.ink {
            Ink::Tone(tone) => tone.fg(cx),
            Ink::Accent => cx.theme().primary,
            Ink::Environment(environment) => environment_color(environment, cx.theme()),
        }
    }
}

impl RenderOnce for StatusDot {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = self.color(cx);
        let ring = self.ring;
        let dot = div().flex_none().size_2().rounded_full().map(|d| if ring { d.border_1().border_color(color) } else { d.bg(color) });
        // A dot with neither an id nor words is plain decoration: it has no
        // accessibility node, so many of them in a list never collide.
        if self.id.is_none() && self.label.is_none() {
            return dot.into_any_element();
        }
        let id = self.id.unwrap_or_else(|| "status-dot".into());
        dot.id(id)
            .test_support()
            .when_some(self.label, |d, label| {
                let tip = label.clone();
                d.aria_label(label).tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::h_flex;
    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
    use gpui_kit::{ParentElement as _, TestAppContext};

    use super::*;
    use crate::system::harness;

    /// Every variant draws, all at one size; a label is the dot's accessible
    /// name, and a dot without one has none.
    #[gpui_kit::test]
    fn every_dot_is_one_size_and_a_label_names_it(cx: &mut TestAppContext) {
        harness::setup(cx);
        let window = harness::mount(cx, |_, _| {
            h_flex()
                .child(StatusDot::new(Tone::Success).id("dot-success"))
                .child(StatusDot::new(Tone::Warning).ring().id("dot-ring"))
                .child(StatusDot::new(Tone::Normal).label("Unsaved changes").id("dot-unsaved"))
                .child(StatusDot::accent().label("Open in a tab").id("dot-open"))
                .child(StatusDot::environment(Environment::Production).id("dot-env"))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let side = window.find("dot-success").bounds().size;
            assert_eq!(side.width, side.height, "a dot is round: as wide as tall");
            for id in ["dot-ring", "dot-unsaved", "dot-open", "dot-env"] {
                assert_eq!(window.find(id).bounds().size, side, "{id}: every dot is the same size, filled or ring");
            }
            assert_eq!(window.find("dot-unsaved").label(), Some("Unsaved changes"));
            assert_eq!(window.find_by_label("Open in a tab").bounds().size, side);
            assert_eq!(window.find("dot-success").label(), None, "no label, no name: it sits beside words");
        });
    }
}
