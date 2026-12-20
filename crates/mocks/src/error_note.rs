//! Phase 24, error board: `ErrorNote`, the error with a way out that a
//! `FormField` already draws under a field, as its own component, so the
//! connection dialog's checklist error (the one error that belongs to no
//! field) is drawn by the same code and looks the same as the field errors.
//!
//! Not here: the field's label and control (`dialog-fields-pages`), and the
//! failure or the retry (the dialog's).
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. The title is the danger tone, the body ink, the fix an
//!   outlined button, the quiet actions the agent tone as text.
//! - Type: 12 px; the title medium.
//! - Layout: title, then body, then one line of actions, 2 px apart; the
//!   same as the field's error today, so a field and the checklist agree.
//! - Principles: one bold idea, that an error always reads the same way
//!   wherever it is (say what failed, what to do, then the buttons);
//!   restraint elsewhere (no box, no icon, no tint).
//!
//! Reviewed against the defaults it could fall into and revised: (1) a
//! danger-tinted box with an icon: the field errors have none, so the
//! checklist's would differ from them; (2) a separate component for the
//! checklist: it is the field's error, extracted, so there is one.
//!
//! What shifts visibly (old to new), by site:
//! - the connection dialog's checklist error (connections/dialog/render.rs):
//!   the same words and buttons, now drawn by the component; ids move from
//!   `error-Checklist`, `fix-and-retry`, `copy-details` to
//!   `checklist-error`, `-error-body`, `-fix`, `-action-0`.
//! - the field errors: no change (they already draw it).

use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, rems};
use jnana_ui::system::{ErrorNote, SectionHeader};

use crate::{Board, EntryPoint};

const OPENS: &[EntryPoint] = &[
    EntryPoint { place: "the connection dialog's checklist (Connect fails with no field to blame)", opens: "the same error, its fix, and Copy details", new: false },
    EntryPoint { place: "the connection dialog's fields (Host, Password, Database, Service name)", opens: "the same error under the field", new: false },
];

pub const ERROR_NOTE: Board = Board {
    id: "error-note",
    phase: "24",
    title: "Error note: what failed, what to do, then the buttons",
    note: "The field error as its own component, so the dialog's checklist error is drawn by the same code.",
    entry_points: OPENS,
    size: (640., 520.),
    root: "error-note",
    render: error_note,
};

fn cell(id: &'static str, caption: &'static str, content: impl IntoElement, cx: &App) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .flex_none()
        .w(rems(24.))
        .gap_1p5()
        .child(div().w_full().overflow_hidden().border_1().border_color(theme.border).rounded(theme.radius).p_2().child(content))
        .child(Label::new(caption).id(SharedString::from(format!("{id}-caption"))).text_xs().text_color(theme.muted_foreground))
        .into_any_element()
}

fn error_note(_: &mut Window, cx: &mut App) -> AnyElement {
    let cx: &App = cx;
    let line = |cells: Vec<AnyElement>| h_flex().w_full().px_4().py_2().gap_4().items_start().flex_wrap().children(cells).into_any_element();
    v_flex()
        .id(ERROR_NOTE.root)
        .w_full()
        .child(SectionHeader::new("en-header", "Error note").meta("the checklist's and the fields'"))
        .child(line(vec![
            cell(
                "en-full",
                "Title, what to do, the fix, Copy details",
                ErrorNote::new("en-full-note", "Can't reach db.prod.internal:5432.")
                    .body("Are you on the VPN?")
                    .fix("Use port 5433 and retry", |_, _, _| {})
                    .quiet_action("Copy details", |_, _, _| {}),
                cx,
            ),
            cell(
                "en-copied",
                "After Copy details",
                ErrorNote::new("en-copied-note", "Login failed for jnana.").body("Check the password.").quiet_action("Copied", |_, _, _| {}),
                cx,
            ),
            cell("en-bare", "Only the title", ErrorNote::new("en-bare-note", "The connection timed out."), cx),
        ]))
        .test_support()
        .into_any_element()
}
