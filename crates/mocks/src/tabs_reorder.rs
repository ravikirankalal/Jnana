//! Phase 24, rearranging tabs by dragging (the user: "We cannot rearrange tabs
//! now"): three options for what the strip shows while a tab is dragged, to
//! choose from. A: a thin insertion line between two tabs. B: the tabs open a
//! gap where the dragged one will land. C: the tab under the pointer is
//! highlighted and the two swap. Each option is shown in six states: the tab
//! being dragged with nowhere to land yet, a drop spot between two tabs, a drop
//! at the very end before the "+", the first place after the pinned scratch
//! tab, the pointer on the scratch tab (which is not a drop target), and a
//! strip that scrolls (with the count chips) while the pointer is on its edge.
//!
//! Not here: the move itself (`bar_order`), the live strip (no app wiring until
//! one option is chosen), and the tab list menu. The tabs are the
//! `tabs-overflow` board's stand-ins.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. The drop spot is the accent's ring and `drop_target`
//!   tint the folders panel already uses for a drop; the dragged tab is dimmed
//!   in place, never recoloured; the refusal is the dimmed tab with the refused
//!   mark.
//! - Type: the strip's own 13 px words; the ghost is a small popover card, as
//!   the folders panel's.
//! - Layout: the marks lie over the tabs and take no room (A, C and the edge
//!   hint), except B's gap, which is the point of B. The scratch tab stays
//!   first and fixed. Count chips keep their places; the edge hint lies over the
//!   strip's edge, inside it.
//! - Principles: one bold idea per option, clearly apart: A says where, with
//!   the least ink; B shows the result before you drop (the others move out of
//!   the way); C is the simplest rule (swap with what you are over), at the cost
//!   of no way to land in a gap or at the very end except over the last tab.
//!
//! What a drag does (all options): press and drag a tab; the strip scrolls
//! while the pointer is within 3 rem of its edge and tabs lie hidden that way
//! (the chips count them down as they come in); dropping on the scratch tab or
//! outside the strip puts the tab back; Esc cancels.
//!
//! Without a mouse: "Move left" and "Move right" in the open tab's menu
//! (disabled at the ends, never offered on the scratch tab). Proposed keys,
//! checked against `actions.rs` and found unbound: ⌘⌥← and ⌘⌥→ on macOS,
//! Ctrl+Shift+PageUp and Ctrl+Shift+PageDown elsewhere (as browsers do). Not
//! Alt+← and Alt+→ (Back and Forward off macOS), ⌃- (Back on macOS), ⌘⇧[ and ⌘⇧]
//! (previous and next tab), nor Ctrl+Alt+arrows (desktops use them, and
//! Ctrl+Alt+1-9 are the connection keys).

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::component::label::Label;
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
    Window, div, prelude::FluentBuilder as _, rems,
};
use jnana_ui::system::{HiddenTabsChip, IconButton, SectionHeader, StripSide, TabDropMark};
use jnana_ui::{AppIcon, TAB_HEIGHT, TabKind, tab_kind_icon, tab_prefix};

use crate::tabs_overflow::{TAB_REMS, VIEW_TABS, hidden, tab};
use crate::{Board, EntryPoint};

const OPENS: &[EntryPoint] = &[
    EntryPoint { place: "pressing and dragging a tab", opens: "moves it within its connection's tabs; a drop on the scratch tab or outside the strip puts it back", new: true },
    EntryPoint { place: "the open tab's menu (▾): Move left, Move right", opens: "moves the tab one place; disabled at the first and last place, absent on the scratch tab", new: true },
    EntryPoint { place: "⌘⌥← and ⌘⌥→ (macOS), Ctrl+Shift+PageUp and Ctrl+Shift+PageDown (elsewhere)", opens: "Move left and Move right on the open tab; unbound today, no clash found", new: true },
    EntryPoint { place: "the palette: Move tab left, Move tab right", opens: "the same two commands, for the open tab", new: true },
    EntryPoint { place: "⌘⇧T (reopen a closed tab)", opens: "puts it back where it stood, in the order the user arranged (unchanged)", new: false },
    EntryPoint { place: "the Tab list button and ⌘⇧[ ⌘⇧]", opens: "follow the arranged order (unchanged)", new: false },
];

pub const TABS_REORDER: Board = Board {
    id: "tabs-reorder",
    phase: "24",
    title: "Rearranging tabs: where a dragged tab will land",
    note: "A: an insertion line. B: the tabs open a gap. C: the tab under the pointer is highlighted and swaps. Each in six states: dragging, between two tabs, at the very end, first place after the scratch tab, over the scratch tab (refused), and a scrolling strip with the pointer on its edge.",
    entry_points: OPENS,
    size: (960., 1700.),
    root: "tabs-reorder",
    render: tabs_reorder,
};

const TITLES: [&str; 5] = ["customers", "orders", "order_items", "products", "shipments"];
const LONG: [&str; 9] = ["customers", "orders", "order_items", "products", "shipments", "invoices", "payments", "refunds", "audit_log"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    Line,
    Gap,
    Swap,
}

/// One state of the strip while dragging.
#[derive(Clone, Copy)]
struct Spot {
    key: &'static str,
    caption: &'static str,
    /// The dragged tab's index.
    dragged: usize,
    /// Where it would be inserted (before this index; `len` is the end).
    insert: Option<usize>,
    /// The tab under the pointer, for C's swap.
    hover: Option<usize>,
    /// The pointer is on the scratch tab.
    on_scratch: bool,
    /// The strip scrolls: shown with count chips and the edge hint.
    scrolling: bool,
    /// The ghost's place along the strip, in rem.
    ghost_at: f32,
}

const DRAGGING: Spot = Spot { key: "dragging", caption: "Dragging products: its place in the strip, and its ghost under the pointer; nowhere to land yet", dragged: 3, insert: None, hover: None, on_scratch: false, scrolling: false, ghost_at: 41. };
const BETWEEN: Spot = Spot { key: "between", caption: "The pointer between orders and order_items: where it will land", dragged: 3, insert: Some(2), hover: Some(2), on_scratch: false, scrolling: false, ghost_at: 21. };
const END: Spot = Spot { key: "end", caption: "At the very end, after shipments and before the +", dragged: 1, insert: Some(5), hover: Some(4), on_scratch: false, scrolling: false, ghost_at: 49. };
const FIRST: Spot = Spot { key: "first", caption: "The first place, right after the pinned scratch tab", dragged: 3, insert: Some(0), hover: Some(0), on_scratch: false, scrolling: false, ghost_at: 4. };
const SCRATCH: Spot = Spot { key: "scratch", caption: "The pointer on the scratch tab: it takes no drop (dimmed, refused mark); nothing else marks a landing", dragged: 3, insert: None, hover: None, on_scratch: true, scrolling: false, ghost_at: 1. };
const EDGE: Spot = Spot { key: "edge", caption: "A strip that scrolls, scrolled by 1.5 tabs, with the pointer on its right edge: the strip scrolls that way and the counts fall (2 hidden on the left, 3 on the right)", dragged: 5, insert: Some(4), hover: Some(4), on_scratch: false, scrolling: true, ghost_at: 41. };

/// A tab in the strip: named for a screen reader, dimmed when it is the one
/// being dragged, with `mark` over it.
fn cell(scope: &str, i: usize, title: &'static str, dragged: bool, mark: Option<AnyElement>, cx: &App) -> AnyElement {
    let said = if dragged { format!("{title}, being dragged") } else { title.to_string() };
    div()
        .id(SharedString::from(format!("{scope}-tab-{i}")))
        .test_support()
        .role(Role::Label)
        .aria_label(said)
        .relative()
        .flex_none()
        .when(dragged, |d| d.opacity(0.4))
        .child(tab(&format!("{scope}-{i}"), title, dragged, cx))
        .children(mark)
        .into_any_element()
}

/// The tabs in the strip for `choice` in `spot`.
fn tabs_row(scope: &str, choice: Choice, spot: Spot, titles: &[&'static str], cx: &App) -> Vec<AnyElement> {
    let n = titles.len();
    let mark_id = |what: &str| SharedString::from(format!("{scope}-{what}"));
    match choice {
        Choice::Line => (0..n)
            .map(|i| {
                let mark = match spot.insert {
                    Some(at) if at == i => Some(
                        TabDropMark::line(mark_id("line"), format!("Drop here, before {}", titles[i]), StripSide::Left).into_any_element(),
                    ),
                    Some(at) if at == n && i == n - 1 => {
                        Some(TabDropMark::line(mark_id("line"), format!("Drop here, after {}", titles[i]), StripSide::Right).into_any_element())
                    }
                    _ => None,
                };
                cell(scope, i, titles[i], i == spot.dragged, mark, cx)
            })
            .collect(),
        Choice::Gap => {
            // The gap is where it will land; with no spot yet, its own place.
            let at = spot.insert.unwrap_or(spot.dragged);
            let width = rems(TAB_REMS).to_pixels(gpui_kit::px(15.));
            let mut out = Vec::new();
            for i in 0..=n {
                if i == at {
                    let said = match spot.insert {
                        Some(_) => "Drop here: a gap where the tab will land".to_string(),
                        None => "The dragged tab's own place".to_string(),
                    };
                    out.push(TabDropMark::gap(mark_id("gap"), said, width).into_any_element());
                }
                if i < n && i != spot.dragged {
                    out.push(cell(scope, i, titles[i], false, None, cx));
                }
            }
            out
        }
        Choice::Swap => {
            let mut order: Vec<usize> = (0..n).collect();
            if let Some(over) = spot.hover.filter(|_| !spot.on_scratch) {
                order.swap(spot.dragged, over);
            }
            order
                .into_iter()
                .map(|orig| {
                    let mark = (spot.hover == Some(orig) && !spot.on_scratch)
                        .then(|| TabDropMark::target(mark_id("target"), format!("Swap with {}", titles[orig])).into_any_element());
                    cell(scope, orig, titles[orig], orig == spot.dragged, mark, cx)
                })
                .collect()
        }
    }
}

/// The scratch tab: pinned first, never a drop target.
fn scratch(scope: &str, refused: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    div()
        .id(SharedString::from(format!("{scope}-scratch")))
        .test_support()
        .role(Role::Group)
        .aria_label(if refused { "Scratch tab, pinned, takes no drop" } else { "Scratch tab, pinned" })
        .relative()
        .flex_none()
        .h(TAB_HEIGHT)
        .flex()
        .items_center()
        .child(tab_prefix(tab_kind_icon(AppIcon::Scratch, TabKind::Scratch, false, cx)))
        .child(div().ml_2().mr_1().w(rems(1. / 15.)).h(rems(1.)).bg(theme.border))
        .when(refused, |d| d.child(TabDropMark::refused(SharedString::from(format!("{scope}-refused")), "Scratch tab takes no drop")))
        .into_any_element()
}

/// The ghost under the pointer: a small card with the tab's icon and name.
fn ghost(scope: &str, title: &'static str, at: f32, cx: &App) -> AnyElement {
    let theme = cx.theme();
    h_flex()
        .id(SharedString::from(format!("{scope}-ghost")))
        .test_support()
        .role(Role::Label)
        .aria_label(format!("Dragging {title}"))
        .absolute()
        .top(rems(1.9))
        .left(rems(at))
        .gap_1p5()
        .px_2()
        .py_1()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .bg(theme.popover)
        .shadow_md()
        .text_sm()
        .text_color(theme.popover_foreground)
        .child(tab_kind_icon(AppIcon::Table, TabKind::Table, false, cx))
        .child(Label::new(title).id(SharedString::from(format!("{scope}-ghost-name"))))
        .into_any_element()
}

/// The strip for `choice` in `spot`, with its caption beneath.
fn strip(scope: &str, choice: Choice, spot: Spot, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let titles: &[&'static str] = if spot.scrolling { &LONG } else { &TITLES };
    let row = tabs_row(scope, choice, spot, titles, cx);
    let plus = IconButton::in_bar_end(SharedString::from(format!("{scope}-new")), AppIcon::Add, "New query tab");
    let body = if spot.scrolling {
        let offset = 1.5;
        let (left, right) = hidden(offset, titles.len());
        let viewport = div()
            .id(SharedString::from(format!("{scope}-viewport")))
            .test_support()
            .role(Role::Group)
            .aria_label("Tabs, scrolled")
            .relative()
            .flex_none()
            .w(rems(VIEW_TABS * TAB_REMS))
            .h(TAB_HEIGHT)
            .overflow_hidden()
            .child(h_flex().absolute().top_0().bottom_0().left(rems(-offset * TAB_REMS)).children(row))
            .child(TabDropMark::edge_scroll(SharedString::from(format!("{scope}-edge")), "Dragging here scrolls the tabs right", StripSide::Right));
        h_flex()
            .items_center()
            .child(scratch(scope, spot.on_scratch, cx))
            .child(HiddenTabsChip::new(SharedString::from(format!("{scope}-left")), StripSide::Left, left))
            .child(viewport)
            .child(HiddenTabsChip::new(SharedString::from(format!("{scope}-right")), StripSide::Right, right))
            .child(plus)
            .into_any_element()
    } else {
        h_flex().items_center().child(scratch(scope, spot.on_scratch, cx)).children(row).child(plus).into_any_element()
    };
    v_flex()
        .w_full()
        .gap_1p5()
        .child(
            div()
                .relative()
                .w_full()
                .h(rems(4.))
                .border_1()
                .border_color(theme.border)
                .rounded(theme.radius)
                .bg(theme.title_bar)
                .child(div().w_full().h(TAB_HEIGHT).child(body))
                .child(ghost(scope, titles[spot.dragged], spot.ghost_at, cx)),
        )
        .child(Label::new(spot.caption).id(SharedString::from(format!("{scope}-caption"))).text_xs().text_color(theme.muted_foreground))
        .into_any_element()
}

fn option_block(id: &'static str, title: &'static str, meta: &'static str, choice: Choice, cx: &App) -> AnyElement {
    v_flex()
        .w_full()
        .child(SectionHeader::new(SharedString::from(format!("{id}-header")), title).meta(meta))
        .child(v_flex().w_full().px_4().py_2().gap_3().children([DRAGGING, BETWEEN, END, FIRST, SCRATCH, EDGE].map(|spot| strip(&format!("{id}-{}", spot.key), choice, spot, cx))))
        .into_any_element()
}

fn tabs_reorder(_: &mut Window, cx: &mut App) -> AnyElement {
    let cx: &App = cx;
    v_flex()
        .id(TABS_REORDER.root)
        .w_full()
        .child(option_block("tr-a", "A: an insertion line", "thin, over the edge between two tabs; nothing moves", Choice::Line, cx))
        .child(option_block("tr-b", "B: the tabs open a gap", "the others move aside; the dragged tab's place closes", Choice::Gap, cx))
        .child(option_block("tr-c", "C: the hovered tab is highlighted and swaps", "no line, no gap: the two trade places", Choice::Swap, cx))
        .test_support()
        .into_any_element()
}
