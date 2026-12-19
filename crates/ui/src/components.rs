//! The two small components that name something by data: [`EngineBadge`]
//! (which database engine) and [`Shortcut`] (which keys an action has). Each
//! is a thin wrapper that decides what to say and leaves the look to the
//! library's [`Tag`] and [`Keycap`].
//!
//! Not here: any look of their own (`system/marks/tag.rs`, `keycap.rs`).

use gpui_kit::{Action, App, IntoElement, ParentElement as _, RenderOnce, Styled as _, Window, div};
use jnana_db::Engine;

use crate::system::{Keycap, Tag}; // `system::Keycap`, not `crate::Keycap` (the ghost-text hint)

/// A neutral badge naming a database engine. Engine identity is never
/// colour-coded and never drawn: the vendors' marks are theirs, and an invented
/// pictogram would have to be learned, so the engine is told apart by its name.
/// It is a [`Tag`] in the neutral tone.
#[derive(IntoElement)]
pub struct EngineBadge {
    engine: Engine,
    short: bool,
}

impl EngineBadge {
    pub fn new(engine: Engine) -> Self {
        Self { engine, short: false }
    }

    /// Use the two-letter form (PG, MY, OR) for dense rows.
    pub fn short(mut self) -> Self {
        self.short = true;
        self
    }
}

impl RenderOnce for EngineBadge {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        if self.short { Tag::new(self.engine.short()).mono() } else { Tag::new(self.engine.label()) }
    }
}

/// The key binding of an action, as a [`Keycap`]; renders nothing when the action is unbound.
#[derive(IntoElement)]
pub struct Shortcut {
    action: Box<dyn Action>,
    context: Option<&'static str>,
    plain: bool,
}

impl Shortcut {
    pub fn new(action: Box<dyn Action>, context: Option<&'static str>) -> Self {
        Self { action, context, plain: false }
    }

    /// The keys as quiet text with no key caps, for inside a button.
    pub fn plain(mut self) -> Self {
        self.plain = true;
        self
    }
}

impl RenderOnce for Shortcut {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let plain = self.plain;
        let cap = Keycap::for_action(self.action.as_ref(), self.context, window).map(|cap| if plain { cap.plain() } else { cap });
        div().flex_none().children(cap)
    }
}
