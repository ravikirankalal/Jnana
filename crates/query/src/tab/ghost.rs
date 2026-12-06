//! Grey text after the caret (phase 13 autocomplete): Jnana's one best next
//! step, drawn by the tab over the editor at the caret's bounds (spike
//! option (a)), with the keys that take it at the points where they stop.
//!
//! The kit's own inline completion draws one colour and takes everything on
//! Tab, so the tab draws its own: the first word in the comment grey, the
//! rest in the line-number grey, and hairline keycaps between and after the
//! runs. It is placed after the editor's layout of the same frame (as the
//! gutter badges are), so it follows scrolling and wrapping without lag.

use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, ContentMask, Entity, Hsla, IntoElement, ParentElement as _, Pixels, SharedString,
    Styled as _, Window, canvas, div, point, px, rems,
};
use gpui_kit::component::input::EditorState;

use super::QueryTab;

/// One piece of the grey text line, in order after the caret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum GhostPart {
    /// What Tab takes: one step darker.
    First(String),
    /// The rest of the suggestion.
    Rest(String),
    /// A keycap at the stop its key leaves the caret at ("Tab", "⌘→").
    Key(String),
}

/// The grey text's colours: the first word in the comment grey, the rest and
/// the keycaps in the line-number grey (board Scene, variant C).
fn colors(cx: &App) -> (Hsla, Hsla) {
    let theme = cx.theme();
    let line_number = theme.highlight_theme.style.editor_line_number.unwrap_or(theme.muted_foreground);
    let comment = theme.highlight_theme.style("comment").and_then(|s| s.color).unwrap_or(theme.muted_foreground);
    (comment, line_number)
}

impl QueryTab {
    /// The spike's scene (`JNANA_SPIKE_GHOST=1`): a two-tone suggestion and
    /// its keycaps after the caret, whatever the text.
    fn spike_parts() -> Option<Vec<GhostPart>> {
        std::env::var_os("JNANA_SPIKE_GHOST")?;
        let all = if cfg!(target_os = "macos") { "⌘→" } else { "Ctrl+→" };
        Some(vec![
            GhostPart::First("status".into()),
            GhostPart::Key("Tab".into()),
            GhostPart::Rest(" = 'paid' and placed_at >= date_trunc('month', now())".into()),
            GhostPart::Key(all.into()),
        ])
    }

    /// The grey text over the editor, at the caret.
    pub(super) fn render_ghost(&self, window: &mut Window, cx: &mut gpui_kit::Context<Self>) -> Option<AnyElement> {
        let parts = Self::spike_parts()?;
        let theme = cx.theme().clone();
        let (first, rest) = colors(cx);
        let font_size = px(jnana_ui::AppPrefs::global(cx).prefs().editor_font_size);
        let mono = theme.mono_font_family.clone();
        let sans = theme.font_family.clone();
        let line = h_flex().flex_none().items_center().font_family(mono).text_size(font_size).whitespace_nowrap();
        let line = parts.into_iter().fold(line, |line, part| match part {
            GhostPart::First(t) => line.child(div().text_color(first).child(SharedString::from(t))),
            GhostPart::Rest(t) => line.child(div().text_color(rest).child(SharedString::from(t))),
            // Inter 11 in a hairline keycap with no fill, 15 px tall, 4 px
            // inside and 5 px either side (the board's measures, in rems of
            // the 15 px base; the 1 px outline is the documented hairline).
            GhostPart::Key(k) => line.child(
                div()
                    .flex_none()
                    .h(rems(1.0))
                    .px(rems(0.2667))
                    .mx(rems(0.3333))
                    .flex()
                    .items_center()
                    .border_1()
                    .border_color(rest.opacity(0.75))
                    .rounded(rems(0.2))
                    .font_family(sans.clone())
                    .text_size(rems(0.7333))
                    .line_height(rems(1.0))
                    .text_color(rest)
                    .child(SharedString::from(k)),
            ),
        });
        let element = line.into_any_element();
        let editor = self.editor.clone();
        let _ = window;
        Some(
            canvas(
                move |bounds, window, cx| place_at_caret(&editor, element, bounds, window, cx),
                |bounds, ghost, window, cx| {
                    window.with_content_mask(Some(ContentMask { bounds }), |window| {
                        if let Some(mut ghost) = ghost {
                            ghost.paint(window, cx);
                        }
                    });
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .into_any_element(),
        )
    }
}

/// Lays the grey line out right after the caret, centred on its line.
fn place_at_caret(
    editor: &Entity<EditorState>,
    mut ghost: AnyElement,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let caret = {
        let state = editor.read(cx);
        let at = state.cursor();
        state.range_to_bounds(&(at..at))?
    };
    if caret.bottom() < bounds.top() || caret.top() > bounds.bottom() {
        return None;
    }
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        let size = ghost.layout_as_root(AvailableSpace::min_size(), window, cx);
        let at = point(caret.origin.x + caret.size.width, caret.origin.y + (caret.size.height - size.height) / 2.);
        ghost.prepaint_at(at, window, cx);
    });
    Some(ghost)
}
