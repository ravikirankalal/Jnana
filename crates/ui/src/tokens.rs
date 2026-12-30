//! Jnana's derived colour tokens, kept by name for today's call sites.
//! Each is a [`Tone`] at one of its three strengths (canvas "Jnana: shared
//! components", board Tone), but [`primary_tint`], the accent's wash: new UI
//! takes a tone from the components, never an opacity.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, Hsla};

use crate::Tone;

/// The subtle warning tint behind warning text: statements that write, the
/// Uncommitted pill, the Production commit strip ([`Tone::Warning`] tint).
pub fn warning_tint(cx: &App) -> Hsla {
    Tone::Warning.tint(cx)
}

/// The accent's wash: the selected or current row (the palette, menus,
/// query rows), at the tones' tint strength (16 % dark, 12 % light). News
/// takes [`Tone::Info`], which is not the accent.
pub fn primary_tint(cx: &App) -> Hsla {
    let theme = cx.theme();
    theme.primary.opacity(if theme.is_dark() { 0.16 } else { 0.12 })
}

/// The subtle danger tint behind an error icon ([`Tone::Danger`] tint).
pub fn danger_tint(cx: &App) -> Hsla {
    Tone::Danger.tint(cx)
}

/// The agent's own tint (Always allow's box when on, the agent strip):
/// [`Tone::Agent`] faint.
pub fn agent_tint(cx: &App) -> Hsla {
    Tone::Agent.faint(cx)
}

/// The border that goes with [`agent_tint`]: [`Tone::Agent`] line.
pub fn agent_line(cx: &App) -> Hsla {
    Tone::Agent.line(cx)
}
