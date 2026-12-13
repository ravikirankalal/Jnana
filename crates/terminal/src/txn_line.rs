//! The transaction line (phase 18 board TransactionLine TL1–TL14, phase 20
//! ST23; the user's call, 13 Dec): one left line per transaction, drawn as
//! each block's (or Agent page row's) piece of it, so the pieces join into
//! one unbroken line. Its centre sits 4 px in; 3 px on writes, 1.5 px at
//! 55 % on everything else; a 6 px dot where it starts (a hollow ring
//! while the transaction is open, the line stopping at its edge) and where
//! it ends. The hairline between blocks is drawn under it.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{AnyElement, App, Hsla, InteractiveElement as _, IntoElement as _, ParentElement as _, Rems, SharedString, StatefulInteractiveElement as _, Styled as _, div, px};

use crate::block::{LineTone, TxnSeg};

/// Where a piece sits in its row: the start dot's centre from the row's top
/// (level with the margin's first line) and the end dot's from its foot.
#[derive(Debug, Clone, Copy)]
pub struct Place {
    pub first_mid: Rems,
    pub foot: Rems,
}

impl Place {
    /// A terminal block: the margin's first line 21 px down, the end dot
    /// 16 px above the foot.
    pub const BLOCK: Place = Place { first_mid: Rems(1.4), foot: Rems(1.0667) };
}

/// The span's full colour (its writes and dots): ochre, red, or rose at
/// 70 %; a failed write is red whatever its span.
pub fn ink(tone: LineTone, failed: bool, cx: &App) -> Hsla {
    let theme = cx.theme();
    match tone {
        _ if failed => theme.danger,
        LineTone::Open | LineTone::Saved => theme.warning,
        LineTone::Failed => theme.danger,
        LineTone::RolledBack => jnana_ui::Accent::RolledBack.color(cx).opacity(0.7),
    }
}

/// The thin stretches (BEGIN, reads, COMMIT or ROLLBACK, the open tail):
/// the span's colour at 55 %.
pub fn thin_ink(tone: LineTone, cx: &App) -> Hsla {
    ink(tone, false, cx).opacity(0.55)
}

const DOT: Rems = Rems(0.4);
const HALF_DOT: Rems = Rems(0.2);
const WIDE: Rems = Rems(0.2);
const THIN: Rems = Rems(0.1);
/// The line's centre, 4 px in.
const CENTRE: Rems = Rems(0.2667);
/// The prompt tail: solid past the margin's engine, user and "txn 1"
/// lines, then four fading steps.
const SOLID: Rems = Rems(4.2);
const STEP: Rems = Rems(0.45);

/// Block `id`'s piece of its transaction's line, laid over its row
/// (absolute; the row is `relative`). `id` names it for tests and carries
/// `seg.label`; its dots are `{id}-start`, `{id}-ring` (open) and
/// `{id}-end`.
pub fn piece(id: impl Into<SharedString>, seg: &TxnSeg, place: Place, cx: &App) -> AnyElement {
    let id: SharedString = id.into();
    let full = ink(seg.tone, seg.failed, cx);
    let line_ink = if seg.write { full } else { thin_ink(seg.tone, cx) };
    let w = if seg.write { WIDE } else { THIN };
    // Hollow only while open and committable; a failed open span is red
    // and solid.
    let ring = seg.open && seg.start && seg.tone == LineTone::Open;
    let mut line = div().absolute().left(CENTRE - w * 0.5).w(w).bg(line_ink);
    // A continuing piece starts over the hairline above it, so the line
    // never breaks (the 1 px hairline, as documented in DESIGN.md).
    line = if seg.start { line.top(place.first_mid + if ring { HALF_DOT } else { Rems(0.) }) } else { line.top(px(-1.)) };
    line = if seg.end { line.bottom(place.foot) } else { line.bottom_0() };
    let dot = |name: &str| {
        div()
            .id(SharedString::from(format!("{id}-{name}")))
            .test_support()
            .absolute()
            .left(CENTRE - HALF_DOT)
            .size(DOT)
            .rounded_full()
    };
    let start = seg.start.then(|| {
        let d = if ring { dot("ring").border_1().border_color(full) } else { dot("start").bg(full) };
        d.top(place.first_mid - HALF_DOT)
    });
    let end = seg.end.then(|| dot("end").bg(full).bottom(place.foot - HALF_DOT));
    div()
        .id(id.clone())
        .test_support()
        .aria_label(SharedString::from(seg.label.clone()))
        .absolute()
        .left_0()
        .top_0()
        .bottom_0()
        .w(DOT + CENTRE)
        .child(line)
        .children(start)
        .children(end)
        .into_any_element()
}

/// The open transaction's tail in the prompt's margin (TL): the thin line
/// runs on beside "txn 1" and fades out. `label`: "Transaction 1 open, 2
/// writes, 3 rows".
pub fn tail(id: impl Into<SharedString>, tone: LineTone, label: String, cx: &App) -> AnyElement {
    let c = thin_ink(tone, cx);
    // Built as a block's piece is (which paints in the app): an absolute
    // column over the row, its stretches absolute at fixed lengths. Solid
    // beside the engine, user and "txn 1" lines, then fading out in plain
    // solid steps (builds 6–7: neither a gradient nor flex stretches sized
    // by percentage painted in the app).
    let stretch = |top: Rems, h: Rems, o: f32| div().absolute().left(CENTRE - THIN * 0.5).w(THIN).top(top).h(h).bg(c.opacity(o));
    let fade = [0.8, 0.6, 0.4, 0.2].into_iter().enumerate().map(move |(k, o)| stretch(SOLID + STEP * k as f32, STEP, o));
    div()
        .id(id.into())
        .test_support()
        .aria_label(SharedString::from(label))
        .absolute()
        .left_0()
        .top_0()
        .bottom_0()
        .w(DOT + CENTRE)
        // From over the hairline above (as a continuing piece starts).
        .child(div().absolute().left(CENTRE - THIN * 0.5).w(THIN).top(px(-1.)).h(SOLID).bg(c))
        .children(fade)
        .into_any_element()
}
