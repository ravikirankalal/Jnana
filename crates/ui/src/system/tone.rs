//! Tone: the one list of meanings a component may colour by (canvas
//! "Jnana: shared components", board Tone, approved 11 Dec 2026).
//!
//! Every coloured surface in Jnana's components picks a tone by meaning and
//! one of its three fixed strengths; nothing else types an opacity:
//!
//! | Strength | Dark | Light | Used for |
//! | --- | --- | --- | --- |
//! | [`Tone::tint`] | 16 % | 12 % | a pointer row, a selected entry, a count's chip |
//! | [`Tone::faint`] | 8 % | 6 % | the agent's strip and box, a hovered entry |
//! | [`Tone::line`] | 35 % | 30 % | the border that goes with `faint` |
//!
//! Muted and Normal are neutral: their strengths are the theme's own
//! neutral surfaces (muted, chrome, border), never an opacity of text.

use gpui_kit::component::{ActiveTheme as _, Theme};
use gpui_kit::{App, Hsla};

use crate::AppIcon;

/// What a colour means. Components take a tone, never a colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Tone {
    /// Secondary text, things that are over or quiet (a read, a presence line).
    Muted,
    /// Plain text; no meaning beyond the words.
    #[default]
    Normal,
    /// Done, connected, committed.
    Success,
    /// Waits for the user, refused, not run, needs attention.
    Warning,
    /// An error, a destructive action.
    Danger,
    /// News that is not a warning (Reconnected).
    Info,
    /// The agent: its name, its thread, its strip. Its ink is `Accent::Agent`
    /// (violet), not the theme's primary.
    Agent,
}

impl Tone {
    /// Every tone, in the canvas's order.
    pub const ALL: [Tone; 7] = [Tone::Muted, Tone::Normal, Tone::Success, Tone::Warning, Tone::Danger, Tone::Info, Tone::Agent];

    /// Text and icon colour.
    pub fn fg(self, cx: &App) -> Hsla {
        let theme = cx.theme();
        match self {
            Tone::Muted => theme.muted_foreground,
            Tone::Normal => theme.foreground,
            Tone::Success => theme.success,
            Tone::Warning => theme.warning,
            Tone::Danger => theme.danger,
            Tone::Info => theme.info,
            Tone::Agent => crate::Accent::Agent.color(cx),
        }
    }

    /// The background at tint strength (16 % dark, 12 % light).
    pub fn tint(self, cx: &App) -> Hsla {
        let theme = cx.theme();
        match self {
            Tone::Muted | Tone::Normal => theme.muted,
            _ => self.fg(cx).opacity(Strength::Tint.alpha(theme)),
        }
    }

    /// The background at faint strength (8 % dark, 6 % light).
    pub fn faint(self, cx: &App) -> Hsla {
        let theme = cx.theme();
        match self {
            Tone::Muted | Tone::Normal => theme.sidebar,
            _ => self.fg(cx).opacity(Strength::Faint.alpha(theme)),
        }
    }

    /// The border at line strength (35 % dark, 30 % light).
    pub fn line(self, cx: &App) -> Hsla {
        let theme = cx.theme();
        match self {
            Tone::Muted | Tone::Normal => theme.border,
            _ => self.fg(cx).opacity(Strength::Line.alpha(theme)),
        }
    }

    /// The tone's own status icon, when it has one (status is never told
    /// by colour alone).
    pub fn icon(self) -> Option<AppIcon> {
        match self {
            Tone::Muted | Tone::Normal => None,
            Tone::Success => Some(AppIcon::Success),
            Tone::Warning => Some(AppIcon::Warning),
            Tone::Danger => Some(AppIcon::Error),
            Tone::Info => Some(AppIcon::Info),
            Tone::Agent => Some(AppIcon::Agent),
        }
    }
}

/// The three strengths; the only opacities a tone may use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Strength {
    Tint,
    Faint,
    Line,
}

impl Strength {
    pub(crate) fn alpha(self, theme: &Theme) -> f32 {
        match (self, theme.is_dark()) {
            (Strength::Tint, true) => 0.16,
            (Strength::Tint, false) => 0.12,
            (Strength::Faint, true) => 0.08,
            (Strength::Faint, false) => 0.06,
            (Strength::Line, true) => 0.35,
            (Strength::Line, false) => 0.30,
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use jnana_db::ThemeMode;

    use super::*;

    fn setup(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::init(cx);
        });
    }

    fn mode(cx: &mut TestAppContext, mode: ThemeMode) {
        cx.update(|cx| crate::apply_theme_mode(mode, None, cx));
        assert_eq!(cx.update(|cx| cx.theme().is_dark()), mode == ThemeMode::Dark);
    }

    /// Canvas board Tone: three fixed strengths per theme, nothing else.
    #[gpui_kit::test]
    fn each_tone_has_three_fixed_strengths(cx: &mut TestAppContext) {
        setup(cx);
        for (m, tint, faint, line) in [(ThemeMode::Dark, 0.16, 0.08, 0.35), (ThemeMode::Light, 0.12, 0.06, 0.30)] {
            mode(cx, m);
            cx.update(|cx| {
                for tone in [Tone::Success, Tone::Warning, Tone::Danger, Tone::Info, Tone::Agent] {
                    let fg = tone.fg(cx);
                    assert_eq!(tone.tint(cx), fg.opacity(tint), "{tone:?} tint {m:?}");
                    assert_eq!(tone.faint(cx), fg.opacity(faint), "{tone:?} faint {m:?}");
                    assert_eq!(tone.line(cx), fg.opacity(line), "{tone:?} line {m:?}");
                }
                let theme = cx.theme();
                for tone in [Tone::Muted, Tone::Normal] {
                    assert_eq!(tone.tint(cx), theme.muted, "{tone:?} tint is the neutral surface");
                    assert_eq!(tone.faint(cx), theme.sidebar, "{tone:?} faint is chrome");
                    assert_eq!(tone.line(cx), theme.border, "{tone:?} line is the border");
                }
            });
        }
    }

    #[gpui_kit::test]
    fn tones_map_onto_the_themes_meanings(cx: &mut TestAppContext) {
        setup(cx);
        cx.update(|cx| {
            let theme = cx.theme().clone();
            assert_eq!(Tone::Agent.fg(cx), crate::Accent::Agent.color(cx));
            assert_ne!(Tone::Agent.fg(cx), theme.primary, "the agent has a colour of its own");
            assert_eq!(Tone::Info.fg(cx), theme.info);
            assert_eq!(Tone::Danger.fg(cx), theme.danger);
            assert_eq!(Tone::Muted.fg(cx), theme.muted_foreground);
        });
        assert_eq!(Tone::Danger.icon(), Some(AppIcon::Error));
        assert_eq!(Tone::Muted.icon(), None);
        assert_eq!(Tone::ALL.len(), 7);
    }

    /// tokens.rs keeps its names for today's call sites; each is a tone now,
    /// but the accent's wash, which is the accent at the tint strength.
    #[gpui_kit::test]
    fn the_old_tokens_are_tones(cx: &mut TestAppContext) {
        setup(cx);
        for m in [ThemeMode::Dark, ThemeMode::Light] {
            mode(cx, m);
            cx.update(|cx| {
                assert_eq!(crate::tokens::warning_tint(cx), Tone::Warning.tint(cx));
                assert_eq!(crate::tokens::danger_tint(cx), Tone::Danger.tint(cx));
                let strength = Strength::Tint.alpha(cx.theme());
                assert_eq!(crate::tokens::primary_tint(cx), cx.theme().primary.opacity(strength));
                assert_eq!(crate::tokens::agent_tint(cx), Tone::Agent.faint(cx));
                assert_eq!(crate::tokens::agent_line(cx), Tone::Agent.line(cx));
            });
        }
    }
}
