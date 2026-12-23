//! Tag: a small label that names a kind, a mode or an engine (a terminal
//! card's "Write" or "Production", an index's "UNIQUE", a
//! connection's "PG"). One look, 11 px medium, 1.2 rem tall, in three
//! forms: filled with its tone's tint (the default), outlined with its
//! tone's line, and dashed (an outline that says "only a trial"). Used by
//! the "marks, dots, keycaps and tags" board; [`crate::EngineBadge`] is a Tag.
//!
//! Not here: a chip with a button to remove it (it is a control: a body that
//! acts and a close button, a `chrome/` part), a count on a corner
//! (`CountBadge`: round, accent, placed by its owner), or a state told by a
//! glyph (`StateMark`).

use std::panic::Location;

use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::{App, FontWeight, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, prelude::FluentBuilder as _, rems};

use crate::system::{Tone, words};

/// How the tag is drawn.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    Filled,
    Outlined,
    Dashed,
}

#[derive(IntoElement)]
pub struct Tag {
    text: SharedString,
    tone: Tone,
    form: Form,
    mono: bool,
    /// Where it was made: a tag has no id of its own, so this names its words.
    at: &'static Location<'static>,
}

impl Tag {
    /// A tag with these words, in the neutral tone.
    #[track_caller]
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self { text: text.into(), tone: Tone::Muted, form: Form::Filled, mono: false, at: Location::caller() }
    }

    /// What it means: its words take the tone's colour and, filled, the
    /// tone's tint behind them ([`Tone::Normal`] keeps plain text on the
    /// neutral fill).
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    /// An outline in the tone's line, with no fill.
    pub fn outlined(mut self) -> Self {
        self.form = Form::Outlined;
        self
    }

    /// A dashed outline: a trial, a draft, something not yet real.
    pub fn dashed(mut self) -> Self {
        self.form = Form::Dashed;
        self
    }

    /// Its words are an identifier or an abbreviation (PG, MY, OR): drawn in
    /// the code face.
    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }
}

impl RenderOnce for Tag {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let tone = self.tone;
        let form = self.form;
        let font = if self.mono { theme.mono_font_family.clone() } else { theme.font_family.clone() };
        h_flex()
            .flex_none()
            .h(rems(1.2))
            .px(rems(0.4))
            .items_center()
            .rounded(theme.radius)
            .font_family(font)
            .text_size(rems(11. / 15.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(tone.fg(cx))
            .map(|tag| match form {
                Form::Filled => tag.bg(tone.tint(cx)),
                Form::Outlined => tag.border_1().border_color(tone.line(cx)),
                Form::Dashed => tag.border_1().border_dashed().border_color(tone.line(cx)),
            })
            .child(words(self.text.clone()).id(SharedString::from(format!("tag-{}-{}:{}:{}", self.text, self.at.file(), self.at.line(), self.at.column()))))
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::h_flex;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{InteractiveElement as _, TestAppContext, TestSupportExt as _};

    use super::*;
    use crate::system::harness;

    /// Every form and tone draws its words, and all of them are one height:
    /// a row of tags never jags.
    #[gpui_kit::test]
    fn every_form_shows_its_words_at_one_height(cx: &mut TestAppContext) {
        harness::setup(cx);
        let window = harness::mount(cx, |_, _| {
            let boxed = |id: &'static str, tag: Tag| gpui_kit::div().id(id).test_support().child(tag);
            h_flex()
                .child(boxed("tag-filled", Tag::new("UNIQUE").tone(Tone::Normal)))
                .child(boxed("tag-engine", Tag::new("PG").mono()))
                .child(boxed("tag-write", Tag::new("Write").tone(Tone::Warning)))
                .child(boxed("tag-prod", Tag::new("Production").tone(Tone::Danger)))
                .child(boxed("tag-agent", Tag::new("Agent").tone(Tone::Agent)))
                .child(boxed("tag-outlined", Tag::new("Read").tone(Tone::Info).outlined()))
                .child(boxed("tag-dashed", Tag::new("Draft").dashed()))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let words = harness::labels(window);
            for text in ["UNIQUE", "PG", "Write", "Production", "Agent", "Read", "Draft"] {
                assert!(words.contains(&text.to_string()), "{text} is drawn: {words:?}");
            }
            let height = window.find("tag-filled").bounds().size.height;
            for id in ["tag-engine", "tag-write", "tag-prod", "tag-agent", "tag-outlined", "tag-dashed"] {
                assert_eq!(window.find(id).bounds().size.height, height, "{id}: same height as every tag");
            }
        });
    }
}
