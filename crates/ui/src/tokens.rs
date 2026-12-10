//! Jnana's derived colour tokens, kept by name for today's call sites.
//! Each is a [`Tone`] at one of its three strengths (canvas "Jnana: shared
//! components", board Tone): new UI takes a tone from the components, never
//! an opacity.

use gpui_kit::{App, Hsla};

use crate::Tone;

/// The subtle warning tint behind warning text: statements that write, the
/// Uncommitted pill, the Production commit strip ([`Tone::Warning`] tint).
pub fn warning_tint(cx: &App) -> Hsla {
    Tone::Warning.tint(cx)
}

/// The tint of notices that are news, not warnings (the "Reconnected"
/// notice): [`Tone::Info`] tint.
pub fn primary_tint(cx: &App) -> Hsla {
    Tone::Info.tint(cx)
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
