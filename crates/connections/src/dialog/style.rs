//! Shared presentation for the dialog: canvas geometry on the rem scale,
//! derived tints, and the small compositions every step repeats (a labelled
//! field, a hint, an inline error, a segmented choice).
//!
//! Not here: a plain labelled field with its hints and message
//! (`jnana_ui::FormField`), or what a step lays out (`render.rs`,
//! `start.rs`).

use gpui_kit::component::{
    Theme, h_flex,
    tab::{Tab, TabBar},
    v_flex,
};
use gpui_kit::{
    AnyElement, App, Div, ElementId, FontWeight, Hsla, IntoElement, ParentElement as _, Rems, SharedString, Styled as _,
    Window, div, rems,
};

/// A length from the approved canvas, drawn at the theme's 15 px base: it
/// lands on the canvas pixel at default zoom and scales with the interface.
pub fn cv(px: f32) -> Rems {
    rems(px / 15.0)
}

/// The dialog's width (880 px on the phase 11 boards).
pub const DIALOG_WIDTH: f32 = 880.0;

/// The body's height between the header and the footer (424 px), the same
/// on every step so the frame doesn't jump.
pub const BODY_HEIGHT: f32 = 424.0;

/// The page list's width at the left of the form (220 px).
pub const NAV_WIDTH: f32 = 220.0;

/// Success at the canvas strength (12 % dark, 10 % light), behind "Connected".
pub fn success_tint(theme: &Theme) -> Hsla {
    theme.success.opacity(if theme.is_dark() { 0.12 } else { 0.10 })
}

/// Warning behind the Production line (16 % dark, 12 % light).
pub fn warning_tint(theme: &Theme) -> Hsla {
    theme.warning.opacity(if theme.is_dark() { 0.16 } else { 0.12 })
}

/// The selection tint (the Edit banner, a picked row).
pub fn selection_tint(theme: &Theme) -> Hsla {
    theme.list_active
}

/// Text quieter than muted (placeholders, a waiting step's ring).
pub fn faint(theme: &Theme) -> Hsla {
    theme.muted_foreground.opacity(0.6)
}

// A plain labelled field is `jnana_ui::FormField`. The helpers below stay
// for the shapes it doesn't take (19 Dec 2026): an inline error with
// actions under the control, a row of controls under one label, a label
// over a list or a section, and a hint outside a field.

/// A field's label: 12 px, medium.
pub fn label(text: impl Into<SharedString>) -> Div {
    div().text_xs().font_weight(FontWeight::MEDIUM).child(text.into())
}

/// A label with a muted suffix, e.g. "Database (optional)".
pub fn label_with(text: impl Into<SharedString>, muted: impl Into<SharedString>, theme: &Theme) -> Div {
    h_flex()
        .gap_1()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .child(text.into())
        .child(div().font_weight(FontWeight::NORMAL).text_color(theme.muted_foreground).child(muted.into()))
}

/// Help under a control: 12 px, muted.
pub fn hint(text: impl Into<SharedString>, theme: &Theme) -> Div {
    div().text_xs().text_color(theme.muted_foreground).child(text.into())
}

/// A label above its control, with an optional hint below (6 px apart).
pub fn field(label: impl IntoElement, control: impl IntoElement) -> Div {
    v_flex().gap(cv(6.)).min_w_0().child(label).child(control)
}

/// A segmented choice: the kit's segmented tab bar. Each option keeps its
/// label's full width (never clipped) and the row's spare width is shared
/// between them.
pub fn segmented(
    id: impl Into<ElementId>,
    options: &[&'static str],
    selected: usize,
    on_change: impl Fn(&usize, &mut Window, &mut App) + 'static,
) -> TabBar {
    TabBar::new(id)
        .segmented()
        .w_full()
        .selected_index(selected)
        .on_click(on_change)
        .children(options.iter().map(|o| Tab::new().label(*o).flex_grow_1().flex_shrink_0()))
}

/// A segmented choice as wide as its labels, for options too long to share a
/// half-width cell (Environment: "Development", "Production").
pub fn segmented_fit(
    id: impl Into<ElementId>,
    options: &[&'static str],
    selected: usize,
    on_change: impl Fn(&usize, &mut Window, &mut App) + 'static,
) -> Div {
    h_flex().child(
        TabBar::new(id)
            .segmented()
            .selected_index(selected)
            .on_click(on_change)
            .children(options.iter().map(|o| Tab::new().label(*o).flex_shrink_0())),
    )
}

/// An inline error under a field: the title in danger, what to do in the
/// body colour, then the actions (fix and retry, Copy details).
pub fn inline_error(title: &str, body: &str, actions: AnyElement, theme: &Theme) -> Div {
    v_flex()
        .gap(cv(2.))
        .text_xs()
        .child(div().font_weight(FontWeight::MEDIUM).text_color(theme.danger).child(title.to_string()))
        .when_body(body, theme)
        .child(actions)
}

trait WhenBody {
    fn when_body(self, body: &str, theme: &Theme) -> Self;
}

impl WhenBody for Div {
    fn when_body(self, body: &str, theme: &Theme) -> Self {
        if body.is_empty() { self } else { self.child(div().text_color(theme.foreground).child(body.to_string())) }
    }
}

/// The rounded box the found rows, lists and checklist sit in.
pub fn panel(theme: &Theme) -> Div {
    v_flex().rounded_lg().border_1().border_color(theme.border).bg(theme.background)
}
