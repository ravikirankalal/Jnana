//! Fixed accents of the master terminal canvas (phase 19): colours with one
//! meaning each that no theme token carries.
//!
//! A documented exception to "tokens only", like [`crate::engine_color`]:
//! the theme's set is the kit's, and these meanings sit beside its tones.
//! They are defined here only, never at a call site. Each is used with its
//! word or glyph, never as colour alone, and none of them may come back as a
//! syntax colour (a theme test checks it), but for two: the table's is the
//! brand's emerald, as the keywords are, and the primary key's is the olive of
//! the table names in SQL.
//!
//! Two of them are identities, each reserved for one actor and used for
//! nothing else (phase 25, board `identity-colors`): [`Accent::You`] is
//! Emerald (dark 0x5BD68B, light 0x166B38) and [`Accent::Agent`] is Violet
//! (dark 0xA58CFF, light 0x5B38C9); they differ by at least 25° of hue.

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
    /// Table tabs: the brand's emerald, as the logo is a table with an emerald
    /// column (the user, 1 Jan 2027; olive before). In the brand's text shade:
    /// behind the front tab, or on a selected line, the shade for lines and
    /// icons falls under 3:1. You ([`Accent::You`]) share this green on
    /// purpose; the glyphs, a table and a person, tell them apart.
    TabTable,
    /// View and materialized view tabs (phase 37, board `panel-marks`): light
    /// cyan, between done's green and the selection's blue, 25° or more of
    /// hue from either. A column type's sky and cyan are nearer; they stand
    /// inside a schema page, on other glyphs.
    TabView,
    /// A primary key, wherever one is drawn: olive. One rule for both keys: a
    /// key has a key's colour, never its table's. So its glyph in Table details
    /// and Edit schema, "PK" on a schema map and the lines that arrive at it
    /// there are all this, and none of them looks like the table chosen or the
    /// rows pointed at, which are the accent.
    PrimaryKey,
    /// A foreign key, wherever one is drawn: apricot. Its glyph, "FK" on a
    /// schema map (phase 34), the lines that leave by it and the way to the
    /// table it leads to.
    ForeignKey,
    /// Identity (phase 25, board `identity-colors`): you, the person. Emerald.
    /// Reserved for the person's mark and what is yours; used for nothing else.
    /// A table's mark is close to it on purpose ([`Accent::TabTable`]).
    You,
    /// Identity (phase 25): the agent. Violet. Reserved for the agent's mark
    /// and what is the agent's (`Tone::Agent` derives from it); used for
    /// nothing else.
    Agent,
    /// What a column holds (phase 35, board `edit-schema`), always with the
    /// family's glyph (`TypeFamily`): numbers, sky. Text is the page's own ink
    /// and unknown types are muted, so these four are all the hues there are.
    TypeNumber,
    /// Dates and times: orchid, 24° from the agent's violet.
    TypeTime,
    /// True or false: pink.
    TypeBool,
    /// What programs read: JSON, bytes, UUIDs. Cyan, 21° from done's green.
    TypeStructured,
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
            (Accent::RunTime, false) => 0x3A608A,
            (Accent::RolledBack, true) => 0xE79BB8,
            (Accent::RolledBack, false) => 0xA1366A,
            (Accent::Schema, true) => 0xBFA5F2,
            (Accent::Schema, false) => 0x6A44B5,
            (Accent::CodeBlock, true) => 0x67C6CF,
            (Accent::CodeBlock, false) => 0x0D6770,
            (Accent::TabTerminal, true) => 0xC39BF0,
            (Accent::TabTerminal, false) => 0x7444A6,
            (Accent::TabQuery, true) => 0xE89AD8,
            (Accent::TabQuery, false) => 0x962C84,
            (Accent::TabTable, true) => 0x00B85C,
            (Accent::TabTable, false) => 0x006B35,
            (Accent::TabView, true) => 0x78DDFB,
            (Accent::TabView, false) => 0x014867,
            (Accent::PrimaryKey, true) => 0xC3D17A,
            (Accent::PrimaryKey, false) => 0x4B570D,
            (Accent::ForeignKey, true) => 0xF0A37E,
            (Accent::ForeignKey, false) => 0x9A431B,
            (Accent::You, true) => 0x5BD68B,
            (Accent::You, false) => 0x166B38,
            // Known pairing (the user's pick, 20 Dec 2026): in the dark theme
            // this hue is ~7° from Schema (0xBFA5F2) and ~15° from TabTerminal.
            // If they must be told apart side by side, move Schema, not this.
            (Accent::Agent, true) => 0xA58CFF,
            (Accent::Agent, false) => 0x5B38C9,
            (Accent::TypeNumber, true) => 0x7FBDEB,
            (Accent::TypeNumber, false) => 0x1A5580,
            (Accent::TypeTime, true) => 0xD2A3F0,
            (Accent::TypeTime, false) => 0x74338F,
            (Accent::TypeBool, true) => 0xF2A0D6,
            (Accent::TypeBool, false) => 0x8C2070,
            (Accent::TypeStructured, true) => 0x6FCBD0,
            (Accent::TypeStructured, false) => 0x0B5F66,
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

    /// The two identities tell apart by hue, in both themes (25° or more).
    /// Not checked against every other colour: the wheel is full and the
    /// others may change later.
    #[test]
    fn the_two_identities_are_25_degrees_of_hue_apart() {
        for dark in [true, false] {
            let (you, agent) = (Accent::You.hex(dark).h * 360., Accent::Agent.hex(dark).h * 360.);
            let d = (you - agent).abs();
            let d = d.min(360. - d);
            assert!(d >= 25., "You {you}° and Agent {agent}° are only {d}° apart (dark={dark})");
        }
    }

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
