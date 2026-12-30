//! Room: the width a bar or sheet was drawn with last, and what words would
//! take in it, so it can fit itself to that width.
//!
//! Not here: what each makes of it (the bars' short forms: `EditStrip`,
//! `BottomLine`, `QueryBar`'s one line; a sheet's columns: `DraftSheet`).

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, Bounds, Entity, Pixels, SharedString, TextRun, Window, font, rems};

/// The width last seen under `key`, `None` before the first frame.
pub(crate) fn last_width(key: SharedString, window: &mut Window, cx: &mut App) -> (Entity<Option<Pixels>>, Option<Pixels>) {
    let state = window.use_keyed_state(key, cx, |_, _| None::<Pixels>);
    let width = *state.read(cx);
    (state, width)
}

/// For `on_prepaint`: keeps the width drawn, and draws again when it changed.
/// Only a change asks for a frame, so nothing redraws while it stands.
pub(crate) fn keep_width(state: Entity<Option<Pixels>>) -> impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) + 'static {
    move |bounds, window, cx| {
        let width = bounds.size.width;
        if *state.read(cx) != Some(width) {
            window.defer(cx, move |_, cx| {
                state.update(cx, |kept, cx| {
                    *kept = Some(width);
                    cx.notify();
                });
            });
        }
    }
}

/// What `words` take in a bar's or a sheet's small text.
pub(crate) fn words_width(words: &str, window: &mut Window, cx: &App) -> Pixels {
    let size = rems(0.75).to_pixels(window.rem_size());
    let run = TextRun { len: words.len(), font: font(cx.theme().font_family.clone()), ..Default::default() };
    window.text_system().layout_line(words, size, &[run], None).width
}

/// What one line of code takes at `size`, in the code face.
pub(super) fn code_width(line: &str, size: Pixels, window: &mut Window, cx: &App) -> Pixels {
    let run = TextRun { len: line.len(), font: font(cx.theme().mono_font_family.clone()), ..Default::default() };
    window.text_system().layout_line(line, size, &[run], None).width
}
