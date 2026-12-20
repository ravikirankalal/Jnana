//! Phase 24, dots board: the small round marks still built by hand move onto
//! `StatusDot`, the one 7.5 px dot of Jnana (filled, or a ring). Nothing new
//! is added to the library: the board shows the sites as they will look, so
//! the few pixels each one shifts are seen before the screens move.
//!
//! Not here: the dots that carry a state's glyph or animation (`StateMark`,
//! the connecting spinner), the transaction line's rail dots (they are
//! geometry on a line, not marks), and the restore dialog's icon disc.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new; each dot is the tone it already is (success,
//!   warning, accent, text), a ring where it was hollow.
//! - Type: none.
//! - Layout: one size, 7.5 px, beside its words or in its list's trailing
//!   slot, as each is today.
//! - Principles: one bold idea, that a dot is the same dot wherever it
//!   appears; restraint elsewhere (no new size, no halo).
//!
//! Reviewed against the defaults it could fall into and revised: (1) a
//! `size` argument for the dialog's larger colour swatch: that one is a
//! swatch (18 px), not a status dot, so it stays the dialog's; (2) a
//! thicker ring for the commit gutter: a 1 px ring at 7.5 px reads the
//! same as the others, so one ring.
//!
//! What shifts visibly (old to new), by site:
//! - connections list status (connections/status.rs), the start page's
//!   warning line (connections/start_view.rs): none, already 7.5 px.
//! - the status bar's connection mark (ui/status.rs): 7 px to 7.5 px; the
//!   hollow dot's stroke 1.5 px to 1 px.
//! - the Scripts list: unsaved 7 px to 7.5 px; open in a tab 6 px to 7.5 px
//!   in the accent.
//! - the connection dialog's Open chip (connections/dialog/render.rs): 7 px
//!   to 7.5 px.
//! - the commit gutter's pending ring (query/tab/gutter.rs): 8 px with a
//!   1.5 px stroke to 7.5 px with 1 px.

use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, rems};
use jnana_ui::system::{SectionHeader, StatusDot, Tone};

use crate::{Board, EntryPoint};

const OPENS: &[EntryPoint] = &[
    EntryPoint { place: "the Connections list and the status bar: a connection's state", opens: "the same rows and menus as today", new: false },
    EntryPoint { place: "the Scripts list: unsaved changes, open in a tab", opens: "the same tooltips as today", new: false },
    EntryPoint { place: "the connection dialog's header: Open or Not open", opens: "nothing: it is a state", new: false },
    EntryPoint { place: "the results gutter: a statement pending commit", opens: "the same tooltip as today", new: false },
];

pub const DOTS_ADOPTION: Board = Board {
    id: "dots-adoption",
    phase: "24",
    title: "Dots: one 7.5 px dot wherever it appears",
    note: "The hand-built dots (connection status, Scripts, the dialog's Open chip, the commit gutter) become StatusDot. A few pixels shift; the board shows the result.",
    entry_points: OPENS,
    size: (640., 420.),
    root: "dots-adoption",
    render: dots_adoption,
};

/// A dot with its words beside it, as a list row would.
fn row(id: &'static str, dot: StatusDot, text: &'static str, cx: &App) -> AnyElement {
    h_flex()
        .gap_2()
        .items_center()
        .child(dot.id(id))
        .child(Label::new(text).id(SharedString::from(format!("{id}-words"))).text_sm().text_color(cx.theme().foreground))
        .into_any_element()
}

fn dots_adoption(_: &mut Window, cx: &mut App) -> AnyElement {
    let cx: &App = cx;
    let group = |cells: Vec<AnyElement>| v_flex().px_4().py_2().gap_2().children(cells).into_any_element();
    v_flex()
        .id(DOTS_ADOPTION.root)
        .w_full()
        .child(SectionHeader::new("da-conn", "Connections").meta("status"))
        .child(group(vec![
            row("da-connected", StatusDot::new(Tone::Success), "Shop · connected", cx),
            row("da-idle", StatusDot::new(Tone::Muted).ring(), "Staging · not connected", cx),
            row("da-warn", StatusDot::new(Tone::Warning), "Nothing answered on localhost:5432", cx),
        ]))
        .child(SectionHeader::new("da-scripts", "Scripts").meta("trailing"))
        .child(group(vec![
            row("da-dirty", StatusDot::new(Tone::Normal).label("Unsaved changes"), "report.sql · unsaved", cx),
            row("da-open", StatusDot::accent().label("Open in a tab"), "orders.sql · open", cx),
        ]))
        .child(SectionHeader::new("da-dialog", "Connection dialog").meta("Open chip"))
        .child(group(vec![
            row("da-chip-open", StatusDot::new(Tone::Success), "Open", cx),
            row("da-chip-closed", StatusDot::new(Tone::Muted).ring(), "Not open", cx),
        ]))
        .child(SectionHeader::new("da-gutter", "Results gutter").meta("pending commit"))
        .child(group(vec![row("da-pending", StatusDot::new(Tone::Warning).ring().label("Pending commit"), "UPDATE orders … · pending commit", cx)]))
        .child(div().h(rems(1.)))
        .test_support()
        .into_any_element()
}
