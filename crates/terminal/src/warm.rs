//! Warming the text system's font caches once, off the UI thread, so the
//! first result a terminal draws does not pay for them.
//!
//! Why: the text system loads and matches a font the first time a line
//! uses it, and looks a fallback font up the first time a glyph is missing
//! from the font asked for. A result is the first text to need the mono
//! font (regular, semibold, italic) and the table's rule characters
//! (`─┼│`, `↵`); a fresh terminal's first result was measured at 8.3 s to
//! show, every later one at 2 ms. Doing that work here, on a background
//! thread at start, moves it out of the first frame that draws a result.
//!
//! It also warms the figures' `tnum` variants, the Bold weight and the
//! two named faces of a block's head, which a run's first frame resolved
//! (phase 25).
//!
//! Not here: what a result's lines say or how they are drawn
//! (`tab/view.rs`), the fonts themselves (`jnana_ui`'s theme).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, Font, FontStyle, FontWeight, font, px};

/// The glyphs a result's table draws that a mono font may lack: the
/// Unicode rules and corners, the newline mark, and the ASCII ones.
const RESULT_GLYPHS: &str = "─│┼┌┐└┘├┤┬┴↵═║╔╗╚╝+-|";

/// Set once the warm-up has been started, so a second `init` (tests, a
/// second window) never repeats it.
static STARTED: AtomicBool = AtomicBool::new(false);

/// The fonts a terminal draws: the mono and the interface family, in the
/// weights and styles its results, statements and notes use.
fn fonts(mono: &str, ui: &str) -> Vec<Font> {
    let mut out = Vec::new();
    for family in [mono, ui] {
        for weight in [FontWeight::NORMAL, FontWeight::MEDIUM, FontWeight::SEMIBOLD] {
            for style in [FontStyle::Normal, FontStyle::Italic] {
                let mut f = font(family.to_string());
                f.weight = weight;
                f.style = style;
                out.push(f);
            }
        }
    }
    // Phase 25: a block's head and its grid draw their figures with the
    // `tnum` feature, which is a font of its own to the text system (matched
    // and loaded the first time a figure is drawn: measured once per
    // terminal, ~200 ms, on whichever run first drew one); and the faces the
    // head names outright ("Inter", "JetBrains Mono") in case the theme's
    // families differ.
    for family in [mono, ui, "Inter", "JetBrains Mono"] {
        for weight in [FontWeight::NORMAL, FontWeight::MEDIUM, FontWeight::SEMIBOLD, FontWeight::BOLD] {
            let mut f = font(family.to_string());
            f.weight = weight;
            f.features = jnana_ui::tabular_figures();
            out.push(f);
        }
    }
    for family in ["Inter", "JetBrains Mono"] {
        for weight in [FontWeight::NORMAL, FontWeight::MEDIUM, FontWeight::SEMIBOLD, FontWeight::BOLD] {
            let mut f = font(family.to_string());
            f.weight = weight;
            out.push(f);
        }
    }
    out
}

/// Starts warming the text system's caches for the terminal's fonts, once,
/// on the background executor. Safe to call again: only the first call
/// does anything. Draws nothing and changes nothing the user sees; a
/// failure (a font that cannot load) is left for the first draw to meet as
/// it always did.
pub(crate) fn start(cx: &mut App) {
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let (mono, ui) = (cx.theme().mono_font_family.to_string(), cx.theme().font_family.to_string());
    let text_system = cx.text_system().clone();
    cx.background_executor()
        .spawn(async move {
            // A text system that cannot resolve a font panics; the warm-up
            // is an optimisation and must never take the app down.
            let _ = catch_unwind(AssertUnwindSafe(|| {
                let fonts = fonts(&mono, &ui);
                text_system.prewarm_fonts(&fonts);
                // The glyph fallback is looked up per glyph the first time
                // one is missing from its font: ask for the result's.
                for f in fonts.iter().take(2) {
                    let id = text_system.resolve_font(f);
                    for ch in RESULT_GLYPHS.chars() {
                        text_system.layout_width(id, px(13.), ch);
                    }
                }
            }));
        })
        .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warms_both_families_in_every_weight_and_style() {
        let all = fonts("Mono", "Sans");
        assert!(all.len() >= 12);
        assert!(all.iter().any(|f| f.family == "Mono" && f.features == jnana_ui::tabular_figures()), "the figures' own font too");
        assert!(all.iter().any(|f| f.family == "Mono" && f.weight == FontWeight::SEMIBOLD && f.style == FontStyle::Italic));
        assert!(all.iter().any(|f| f.family == "Sans" && f.weight == FontWeight::NORMAL && f.style == FontStyle::Normal));
        // The first two are the mono regular and italic: the ones whose
        // result glyphs are asked for.
        assert!(all.iter().take(2).all(|f| f.family == "Mono" && f.weight == FontWeight::NORMAL));
    }
}
