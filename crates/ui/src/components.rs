use gpui_kit::component::{ActiveTheme as _, kbd::Kbd};
use gpui_kit::{
    Action, App, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div,
};
use jnana_db::Engine;

/// Path of one of Jnana's own icons (see [`crate::JnanaAssets`]).
pub fn icon_path(name: &str) -> SharedString {
    format!("icons/{name}.svg").into()
}

/// A neutral badge naming a database engine. Engine identity is never colour-coded.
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
}

impl Shortcut {
    pub fn new(action: Box<dyn Action>, context: Option<&'static str>) -> Self {
        Self { action, context }
    }
}

impl RenderOnce for Shortcut {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        div().flex_none().children(Kbd::binding_for_action(self.action.as_ref(), self.context, window))
    }
}
