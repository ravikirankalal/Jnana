//! Fixed accents of the master terminal canvas (phase 19): colours with one
//! meaning each that no theme token carries.
//!
//! A documented exception to "tokens only", like [`crate::engine_color`]:
//! the theme's set is the kit's, and these meanings sit beside its tones.
//! They are defined here only, never at a call site. Each is used with its
//! word or glyph, never as colour alone, and none of them may come back as a
//! syntax colour (a theme test checks it).

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, Hsla};

/// What an accent means.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Accent {
    /// The ◷ run time beside the clock: steel blue. It never carries a status.
    RunTime,
    /// ↺ Rolled back: the word, the write's side bar and the Roll back button.
    RolledBack,
    /// The Schema change prompt.
    Schema,
    /// The Code block prompt.
    CodeBlock,
    /// Phase 21 kind hues (decision 10, board KD): a tab's kind icon, the
    /// second cue after its glyph. Terminal tabs: violet.
    TabTerminal,
    /// Query and SQL file tabs: magenta.
    TabQuery,
    /// Table and view tabs: olive.
    TabTable,
}

impl Accent {
    /// Its colour in the current theme.
    pub fn color(self, cx: &App) -> Hsla {
        self.hex(cx.theme().is_dark())
    }

    /// Its colour, dark or light.
    pub fn hex(self, dark: bool) -> Hsla {
        let hex = match (self, dark) {
            (Accent::RunTime, true) => 0x8FB0D6,
            (Accent::RunTime, false) => 0x3E6795,
            (Accent::RolledBack, true) => 0xE79BB8,
            (Accent::RolledBack, false) => 0xA1366A,
            (Accent::Schema, true) => 0xBFA5F2,
            (Accent::Schema, false) => 0x6A44B5,
            (Accent::CodeBlock, true) => 0x67C6CF,
            (Accent::CodeBlock, false) => 0x0F7680,
            (Accent::TabTerminal, true) => 0xC39BF0,
            (Accent::TabTerminal, false) => 0x7444A6,
            (Accent::TabQuery, true) => 0xE89AD8,
            (Accent::TabQuery, false) => 0x962C84,
            (Accent::TabTable, true) => 0xC3D17A,
            (Accent::TabTable, false) => 0x5C6B10,
        };
        gpui_kit::rgb(hex).into()
    }

    /// A background of this accent at the tone strengths' tint (16 % dark,
    /// 12 % light).
    pub fn tint(self, cx: &App) -> Hsla {
        self.color(cx).opacity(if cx.theme().is_dark() { 0.16 } else { 0.12 })
    }

    /// The border that goes with a faint fill (35 % dark, 30 % light).
    pub fn line(self, cx: &App) -> Hsla {
        self.color(cx).opacity(if cx.theme().is_dark() { 0.35 } else { 0.30 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_accent_differs_per_theme_and_from_the_others() {
        let all = [Accent::RunTime, Accent::RolledBack, Accent::Schema, Accent::CodeBlock];
        for dark in [true, false] {
            for (i, a) in all.iter().enumerate() {
                assert_ne!(a.hex(true), a.hex(false), "{a:?}: light and dark");
                for b in &all[i + 1..] {
                    assert_ne!(a.hex(dark), b.hex(dark), "{a:?} vs {b:?}");
                }
            }
        }
    }
}
