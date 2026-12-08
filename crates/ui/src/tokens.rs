//! Jnana's derived colour tokens: semantic theme colours at the strengths
//! the approved canvases use, so every surface spends them the same way.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, Hsla};

/// The subtle warning tint behind warning text: statements that write, the
/// Uncommitted pill, the Production commit strip (16 % on dark, 12 % on light).
pub fn warning_tint(cx: &App) -> Hsla {
    let theme = cx.theme();
    theme.warning.opacity(if theme.is_dark() { 0.16 } else { 0.12 })
}

/// The selection tint used by notices that are news, not warnings (the
/// "Reconnected" notice): the primary colour, faint.
pub fn primary_tint(cx: &App) -> Hsla {
    let theme = cx.theme();
    theme.primary.opacity(if theme.is_dark() { 0.16 } else { 0.12 })
}

/// The subtle danger tint behind an error icon.
pub fn danger_tint(cx: &App) -> Hsla {
    let theme = cx.theme();
    theme.danger.opacity(if theme.is_dark() { 0.16 } else { 0.12 })
}

/// The agent's own tint (Always allow's box when on, the agent strip):
/// the primary colour, fainter than [`primary_tint`] (8 % on dark, 6 % on
/// light).
pub fn agent_tint(cx: &App) -> Hsla {
    let theme = cx.theme();
    theme.primary.opacity(if theme.is_dark() { 0.08 } else { 0.06 })
}

/// The border that goes with [`agent_tint`] (35 % on dark, 30 % on light).
pub fn agent_line(cx: &App) -> Hsla {
    let theme = cx.theme();
    theme.primary.opacity(if theme.is_dark() { 0.35 } else { 0.30 })
}
