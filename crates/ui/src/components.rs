use gpui_kit::component::{ActiveTheme as _, kbd::Kbd};
use gpui_kit::{Action, App, IntoElement, ParentElement as _, RenderOnce, Styled as _, Window, div};
use jnana_db::Engine;

/// A neutral badge naming a database engine. Engine identity is never
/// colour-coded and never drawn: the vendors' marks are theirs, and an invented
/// pictogram would have to be learned, so the engine is told apart by its name.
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
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let label = if self.short { self.engine.short() } else { self.engine.label() };
        div()
            .flex_none()
            .px_1()
            .rounded(cx.theme().radius)
            .bg(cx.theme().muted)
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .when_short(self.short, cx)
            .child(label)
    }
}

trait ShortFont {
    fn when_short(self, short: bool, cx: &App) -> Self;
}

impl ShortFont for gpui_kit::Div {
    fn when_short(self, short: bool, cx: &App) -> Self {
        if short { self.font_family(cx.theme().mono_font_family.clone()) } else { self }
    }
}

/// The key binding of an action, as Kbd keys; renders nothing when the action is unbound.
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
        div().flex_none().children(
            Kbd::binding_for_action(self.action.as_ref(), self.context, window).map(|kbd| kbd.appearance(!plain)),
        )
    }
}
