//! Spinner: a turning glyph for work under way, drawn at no more than
//! [`ANIMATION_FPS`] frames a second, and a kit button made busy with it.
//! The kit's own spinner asks for every screen frame: when a frame takes
//! longer than one screen interval, the main queue starves and the loading
//! it stands for can't end. Use this one, never the kit's.
//!
//! Not here: a bar for work under way (`ProgressBar`), a statement's state
//! (`StateMark`), the words beside it (`LoadingRow`), or the Jnana mark's
//! own turn (`brand`).

use std::time::Duration;

use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable, Size};
use gpui_kit::{
    Animation, AnimationExt as _, App, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Transformation, Window, div,
    ease_in_out, percentage, prelude::FluentBuilder as _,
};

use crate::Accent;
use crate::system::Tone;

/// The frames a second of every animation that runs as long as some work
/// does: the window is drawn again for each.
pub const ANIMATION_FPS: f32 = 30.;

/// One turn, the kit's.
const TURN: Duration = Duration::from_millis(800);

/// What the glyph's colour means; with none it takes the words' colour.
#[derive(Clone, Copy)]
enum Ink {
    Tone(Tone),
    Accent(Accent),
    Primary,
}

#[derive(IntoElement)]
pub struct Spinner {
    arc: Option<&'static [u8]>,
    size: Size,
    ink: Option<Ink>,
}

impl Spinner {
    pub fn new() -> Self {
        Self { arc: None, size: Size::Medium, ink: None }
    }

    /// The arc that turns, in place of the usual loader.
    pub fn icon(mut self, arc: &'static [u8]) -> Self {
        self.arc = Some(arc);
        self
    }

    pub fn tone(mut self, tone: Tone) -> Self {
        self.ink = Some(Ink::Tone(tone));
        self
    }

    pub fn accent(mut self, accent: Accent) -> Self {
        self.ink = Some(Ink::Accent(accent));
        self
    }

    /// The colour of what runs on the user's word (Run, a step).
    pub fn primary(mut self) -> Self {
        self.ink = Some(Ink::Primary);
        self
    }
}

impl Default for Spinner {
    fn default() -> Self {
        Self::new()
    }
}

impl Sizable for Spinner {
    fn with_size(mut self, size: impl Into<Size>) -> Self {
        self.size = size.into();
        self
    }
}

impl RenderOnce for Spinner {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = self.ink.map(|ink| match ink {
            Ink::Tone(tone) => tone.fg(cx),
            Ink::Accent(accent) => accent.color(cx),
            Ink::Primary => cx.theme().primary,
        });
        let icon = match self.arc {
            Some(arc) => Icon::empty().data(arc),
            None => Icon::new(IconName::Loader),
        };
        let turn = Animation::new(TURN).repeat().with_easing(ease_in_out).with_max_fps(ANIMATION_FPS);
        div().child(
            icon.with_size(self.size)
                .when_some(color, |icon, color| icon.text_color(color))
                .with_animation("circle", turn, |icon, delta| icon.transform(Transformation::rotate(percentage(delta)))),
        )
    }
}

/// A kit button whose work is under way, in place of the kit's `loading`
/// (which draws the kit's spinner): the spinner where its icon sits, then
/// `words`; a press goes nowhere; dimmed unless it is `off` (disabled)
/// already. Give the button no icon, label or click of its own, and its
/// accessible name by itself.
pub fn busy(button: Button, words: Option<SharedString>, size: Size, off: bool) -> Button {
    button
        .child(Spinner::new().with_size(size))
        .children(words.map(|words| div().min_w_0().whitespace_nowrap().text_ellipsis().child(words)))
        .when(!off, |button| button.opacity(0.8))
        .on_click(|_, _, cx| cx.stop_propagation())
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::v_flex;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AnyElement, TestAppContext};

    use super::*;
    use crate::system::{IconButton, LoadingRow, ProgressBar, harness};
    use crate::AppIcon;

    /// How many next-frame callbacks a drawn window of `content` leaves, with
    /// motion on.
    fn frames_asked(cx: &mut TestAppContext, content: impl Fn() -> AnyElement + 'static) -> usize {
        let window = harness::mount(cx, move |_, _| content());
        cx.update(|cx| cx.set_reduce_motion(false));
        harness::look(cx, window, |window, cx| window.simulate_next_frame(cx));
        harness::look(cx, window, |window, cx| window.simulate_next_frame(cx))
    }

    /// A capped animation is drawn again by a timer: it asks for no screen
    /// frame. An uncapped one does, which shows the count can see it.
    #[gpui_kit::test]
    fn work_under_way_asks_for_no_screen_frame(cx: &mut TestAppContext) {
        let uncapped = frames_asked(cx, || {
            div().child(div().with_animation("uncapped", Animation::new(TURN).repeat(), |el, _| el)).into_any_element()
        });
        assert!(uncapped > 0, "the count sees an uncapped animation");
        let capped = frames_asked(cx, || {
            v_flex()
                .child(Spinner::new())
                .child(IconButton::new("inline", AppIcon::Refresh, "Refresh").loading(true))
                .child(IconButton::in_bar("bar", AppIcon::Refresh, "Refresh").loading(true))
                .child(IconButton::labelled("words", AppIcon::Refresh, "Scan again").loading(true))
                .child(LoadingRow::new("Loading orders…").id("row"))
                .child(ProgressBar::new("run", "Running"))
                .into_any_element()
        });
        assert_eq!(capped, 0);
    }
}
