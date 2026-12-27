//! RevealLabel: a bar button's icon, with its label sliding out beside it
//! (phase 22, DS22 part 1). The kit Button can't animate its label's
//! width, so this is the button's content: the icon in a 24 px square at
//! rest; revealed, the label (13 px, 500) slides out in 150 ms, ease-out,
//! and goes back in 100 ms. With reduced motion it is simply there.
//!
//! The owner ([`crate::system::IconButton::in_bar`]) decides when it is out (hover
//! after the intent delay, or keyboard focus).

use std::time::Duration;

use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::{
    Animation, AnimationExt as _, App, Div, ElementId, FontWeight, IntoElement, ParentElement as _, Pixels, RenderOnce, SharedString, Styled as _,
    Window, div, ease_in_out, ease_out_quint, prelude::FluentBuilder as _, rems,
};

use crate::AppIcon;

/// How long the label takes to come out, and to go back.
pub const REVEAL_OUT: Duration = Duration::from_millis(150);
pub const REVEAL_IN: Duration = Duration::from_millis(100);

/// The label's text size and the icon's box (DS22: 13 px label, 14 px icon),
/// in rems of Jnana's 15 px.
const LABEL_SIZE: f32 = 13. / 15.;
const ICON_SIZE: f32 = 14. / 15.;
/// Side padding at rest (the icon centred in 24 px) and revealed.
const PAD_REST: f32 = 5. / 15.;
const PAD_OUT: f32 = 8. / 15.;
/// The gap between the icon and the label once out.
const GAP_OUT: f32 = 6. / 15.;

#[derive(IntoElement)]
pub struct RevealLabel {
    id: ElementId,
    icon: AppIcon,
    label: SharedString,
    out: bool,
    strong: bool,
    hue: Option<crate::Accent>,
    glyph: Option<Pixels>,
}

/// What the label showed last frame, so a change starts a new animation.
#[derive(Default)]
struct Shown {
    out: bool,
    turns: u32,
}

impl RevealLabel {
    pub fn new(id: impl Into<ElementId>, icon: AppIcon, label: impl Into<SharedString>) -> Self {
        Self { id: id.into(), icon, label: label.into(), out: false, strong: false, hue: None, glyph: None }
    }

    /// The glyph at another size (the title bar's optical one); the square at
    /// rest stays as wide.
    pub(crate) fn glyph(mut self, size: Option<Pixels>) -> Self {
        self.glyph = size;
        self
    }

    /// The icon in a kind hue (Open as query's query magenta); the label
    /// keeps the button's colour.
    pub fn hue(mut self, hue: Option<crate::Accent>) -> Self {
        self.hue = hue;
        self
    }

    /// Whether the label is out (hover or focus).
    pub fn out(mut self, out: bool) -> Self {
        self.out = out;
        self
    }

    /// The primary button's label (Run): 600 rather than 500.
    pub fn strong(mut self, strong: bool) -> Self {
        self.strong = strong;
        self
    }
}

/// The label's width in the bar's font, so it can slide to exactly that.
fn label_width(label: &str, weight: FontWeight, window: &Window, cx: &App) -> Pixels {
    let size = rems(LABEL_SIZE).to_pixels(window.rem_size());
    let mut run = window.text_style().to_run(label.len());
    run.font.family = cx.theme().font_family.clone();
    run.font.weight = weight;
    window.text_system().shape_line(SharedString::from(label.to_string()), size, &[run], None).width
}

/// The content at `t` (0 at rest, 1 out): padding, gap, the label's width
/// and its opacity all follow `t`; at 1 the label takes its natural width.
fn content(base: Div, label: SharedString, weight: FontWeight, width: Pixels, pad_rest: f32, t: f32) -> Div {
    let lerp = |a: f32, b: f32| rems(a + (b - a) * t);
    let words = div().text_size(rems(LABEL_SIZE)).font_weight(weight).whitespace_nowrap().child(label);
    let slot = div().flex_none().overflow_hidden().ml(lerp(0., GAP_OUT)).opacity(t).child(words);
    let slot = if t >= 1. { slot } else { slot.max_w(width * t).w(width * t) };
    // At rest the square holds the icon alone.
    base.px(lerp(pad_rest, PAD_OUT)).when(t > 0., |b| b.child(slot))
}

impl RenderOnce for RevealLabel {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let weight = if self.strong { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM };
        let width = label_width(&self.label, weight, window, cx);
        let child = |name: String| ElementId::NamedChild(std::sync::Arc::new(self.id.clone()), name.into());
        let shown = window.use_keyed_state(child("reveal".into()), cx, |_, _| Shown::default());
        let turns = shown.update(cx, |s, _| {
            if s.out != self.out {
                s.out = self.out;
                s.turns += 1;
            }
            s.turns
        });
        let usual = rems(ICON_SIZE).to_pixels(window.rem_size());
        let glyph = self.glyph.unwrap_or(usual);
        let pad_rest = PAD_REST - (f32::from(glyph) - f32::from(usual)) / (2. * f32::from(window.rem_size()));
        let icon = Icon::new(self.icon).with_size(glyph);
        let icon = match self.hue {
            Some(hue) => icon.text_color(hue.color(cx)),
            None => icon,
        };
        let base = h_flex().h_full().items_center().justify_center().child(icon);
        let label = self.label.clone();
        let out = self.out;
        // Still: reduced motion, or nothing has changed since it was drawn.
        if cx.reduce_motion() || turns == 0 {
            return content(base, label, weight, width, pad_rest, if out { 1. } else { 0. }).into_any_element();
        }
        let animation = if out {
            Animation::new(REVEAL_OUT).with_easing(ease_out_quint())
        } else {
            Animation::new(REVEAL_IN).with_easing(ease_in_out)
        };
        let key = child(format!("label-{}-{turns}", if out { "out" } else { "in" }));
        base.with_animation(key, animation, move |el, t| {
            let t = if out { t } else { 1. - t };
            content(el, label.clone(), weight, width, pad_rest, t)
        })
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::base::TestSupportExt as _;
    use gpui_kit::{InteractiveElement as _, TestAppContext, px};

    use super::*;
    use crate::system::harness;

    /// At rest the label takes no room; out, it sits beside the icon (with
    /// reduced motion, as the harness runs, it is simply there).
    #[gpui_kit::test]
    fn the_label_comes_out_beside_the_icon(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            h_flex()
                .child(div().id("rest").test_support().child(RevealLabel::new("rest-label", AppIcon::RawText, "Raw")))
                .child(div().id("out").test_support().child(RevealLabel::new("out-label", AppIcon::RawText, "Raw").out(true)))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            use gpui_kit::test::TestWindowExt as _;
            let rest = window.find("rest").bounds().size;
            let out = window.find("out").bounds().size;
            assert!(out.width > rest.width + px(10.), "out {out:?} is wider than rest {rest:?}");
        });
    }
}
