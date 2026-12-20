//! Phase 24, the tab strip's overflow indicator: three options for showing,
//! at the strip's edge, that tabs lie out of view. Today nothing does: when
//! the strip scrolls, the only sign is a tab cut by the edge. The board is
//! the strip in one fixed state: the scratch tab pinned in front, nine
//! numbered tabs of which four and a half fit, then the "+" and the tab list
//! beside it; once with the strip at its start (everything hidden lies on the
//! right) and once scrolled to the middle (tabs hidden on both sides).
//!
//! Not here: the live strip (it does not change until one option is approved),
//! the tab list menu itself (the bar end's "Tab list" opens it today), and the
//! tab widths (`tab_widths`, the one policy). The tabs drawn are stand-ins at a
//! fixed width: their look is the real tab's (`tab_prefix`, `tab_label`).
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. The indicator is quiet (the bar's own colour, muted
//!   ink); a chip is the neutral Chip; nothing is the accent, which belongs
//!   to the tab in front and its line.
//! - Type: the strip's own 13 px words; a count is a plain figure.
//! - Layout: the indicator sits on the strip's end edge, inside it, never
//!   over the "+" and the tab list, which keep their place. The scratch tab
//!   stays pinned in front, outside the scrolling part, so it is never what
//!   is hidden.
//! - Principles: one bold idea per option, clearly apart: A says "there is
//!   more" with no words (a fade), B says how much (a count you can click),
//!   C is the plain scroll arrows (lit only when there is more that way).
//!
//! The count is honest in every option that has one: it is the number of
//! tabs not fully in view on that side, so a tab cut by the edge counts as
//! hidden, and the left and right counts add up to every tab that is not
//! whole. It is worked out from the scroll offset in this file, not typed.
//! Left, right or both: each side shows only when tabs lie hidden on it, so
//! at the strip's start there is only a right indicator, scrolled to the end
//! only a left one, and in between both.
//!
//! What a click does (the same in B and C; A is not clickable): scrolls the
//! strip by one page toward the indicator, so the hidden tabs come into view.
//! The count then changes.

use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div,
    prelude::FluentBuilder as _, rems,
};
use jnana_ui::system::{Chip, IconButton, SectionHeader};
use jnana_ui::{ACTIVE_TAB_LINE, AppIcon, TAB_HEIGHT, TabKind, tab_close_button, tab_kind_icon, tab_label, tab_prefix};

use crate::{Board, EntryPoint};

/// Where the indicator is reached from. The indicator is the one new place;
/// the others exist today and are what the user falls back on.
const OPENS: &[EntryPoint] = &[
    EntryPoint { place: "the indicator at the strip's end edge (options B and C)", opens: "scrolls the strip one page toward it, so the hidden tabs come into view", new: true },
    EntryPoint { place: "the bar end's Tab list button", opens: "the list of every tab, hidden ones included (unchanged)", new: false },
    EntryPoint { place: "the trackpad or wheel over the strip", opens: "scrolls the strip (unchanged)", new: false },
    EntryPoint { place: "⌘⇧[ and ⌘⇧] (previous and next tab)", opens: "the neighbouring tab, scrolled into view (unchanged; no new shortcut, none clashes)", new: false },
];

pub const TABS_OVERFLOW: Board = Board {
    id: "tabs-overflow",
    phase: "24",
    title: "Tab strip overflow: three ways to show tabs lie hidden",
    note: "The strip scrolls and the scratch tab is pinned in front. A: a fade at the edge, no words. B: a clickable count per side (‹ 2, 3 ›). C: scroll arrows, lit only toward hidden tabs, their names saying how many. A tab cut by the edge counts as hidden; the counts come from the scroll offset.",
    entry_points: OPENS,
    size: (960., 640.),
    root: "tabs-overflow",
    render: tabs_overflow,
};

const TITLES: [&str; 9] = ["customers", "orders", "order_items", "products", "shipments", "invoices", "payments", "refunds", "audit_log"];
/// How many tabs' width the strip shows (four and a half).
const VIEW_TABS: f32 = 4.5;
/// One tab stand-in's width, in rem (about 140 px: room for a title and, on
/// the front tab, its close button).
const TAB_REMS: f32 = 9.5;

/// The tabs not whole in view on each side, from the scroll offset in tab
/// widths: `(left, right)`.
fn hidden(offset: f32, total: usize) -> (usize, usize) {
    let left = offset.ceil() as usize;
    let right = total.saturating_sub((offset + VIEW_TABS).floor() as usize);
    (left, right)
}

/// A tab as the strip draws it: the 12 px inset and the icon (the prefix,
/// which takes 8 px back), a 4 px gap, then the kit's 16 px title padding, so
/// the title starts 20 px after the icon's box. The front tab's close button
/// follows its title; the others have none (it shows on hover, over the end).
fn tab(scope: &str, title: &'static str, front: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    div()
        .relative()
        .flex_none()
        .w(rems(TAB_REMS))
        .h(TAB_HEIGHT)
        .flex()
        .items_center()
        .overflow_hidden()
        .child(tab_prefix(tab_kind_icon(AppIcon::Table, TabKind::Table, front, cx)))
        .child(div().flex_none().ml(rems(20. / 15.)).child(tab_label(title)))
        .when(front, |tab| {
            tab.child(div().flex_none().ml_1().child(tab_close_button(Button::new(SharedString::from(format!("{scope}-close"))).accessibility_label("Close tab"), AppIcon::Close)))
        })
        // The front tab's line along its foot.
        .when(front, |tab| tab.child(div().absolute().bottom_0().left_0().right_0().h(ACTIVE_TAB_LINE).bg(theme.primary)))
        .into_any_element()
}

/// The edge fade: the bar's colour at rising strength in four steps, over
/// the strip's last (or first) rem and a half.
fn fade(id: &SharedString, at_right: bool, cx: &App) -> AnyElement {
    let bar = cx.theme().title_bar;
    let steps = [0.25, 0.5, 0.75, 0.95];
    let ordered: Vec<f32> = if at_right { steps.to_vec() } else { steps.iter().rev().copied().collect() };
    let row = h_flex().h_full().children(ordered.into_iter().map(|a| div().h_full().w(rems(0.5)).bg(bar.opacity(a))));
    // Not silent: the edge says what it means.
    let side = if at_right { "right" } else { "left" };
    let placed = div()
        .id(SharedString::from(format!("{id}-fade-{side}")))
        .test_support()
        .role(Role::Label)
        .aria_label(format!("tabs hidden to the {side}"))
        .absolute()
        .top_0()
        .bottom_0();
    if at_right { placed.right_0().child(row).into_any_element() } else { placed.left_0().child(row).into_any_element() }
}

/// What each option puts at the strip's edges.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Indicator {
    Fade,
    Count,
    Arrows,
}

/// The strip at `offset` tab widths from its start: scratch tab pinned, the
/// scrolling part (with its indicator for `option`), then "+" and the list.
fn strip(id: &str, offset: f32, option: Indicator, cx: &App) -> AnyElement {
    let id = SharedString::from(id.to_string());
    let theme = cx.theme();
    let (left, right) = hidden(offset, TITLES.len());
    let front = 2;
    let tabs = h_flex()
        .absolute()
        .top_0()
        .bottom_0()
        .left(rems(-offset * TAB_REMS))
        .children(TITLES.iter().enumerate().map(|(i, t)| tab(&format!("{id}-tab{i}"), t, i == front, cx)));
    let scrolling = div().relative().flex_none().w(rems(VIEW_TABS * TAB_REMS)).h(TAB_HEIGHT).overflow_hidden().child(tabs);
    let scrolling = scrolling
        .when(option == Indicator::Fade && left > 0, |s| s.child(fade(&id, false, cx)))
        .when(option == Indicator::Fade && right > 0, |s| s.child(fade(&id, true, cx)));
    let more = |n: usize, side: &str| format!("{n} more {} to the {side}", if n == 1 { "tab" } else { "tabs" });
    // B: a chip with the count, only on a side that has hidden tabs.
    let chip = |n: usize, side: &'static str, word: String| -> Option<AnyElement> {
        (n > 0).then(|| {
            // Named for a screen reader: the chip's words alone ("3 ›") do
            // not say what they count.
            div()
                .id(SharedString::from(format!("{id}-{side}-label")))
                .test_support()
                .role(Role::Label)
                .aria_label(more(n, side))
                .child(Chip::new(SharedString::from(format!("{id}-{side}")), word).tooltip(more(n, side)).on_click(|_, _, _| {}))
                .into_any_element()
        })
    };
    let left_edge = chip(left, "left", format!("\u{2039} {left}"));
    let right_edge = chip(right, "right", format!("{right} \u{203A}"));
    // C: both arrows are always there; one with nothing hidden toward it is
    // off, and says why.
    let arrow = |n: usize, side: &'static str| -> AnyElement {
        let icon = if side == "left" { AppIcon::Back } else { AppIcon::Forward };
        let key = SharedString::from(format!("{id}-{side}-arrow"));
        if n > 0 {
            IconButton::in_bar_end(key, icon, more(n, side)).on_click(|_, _, _| {}).into_any_element()
        } else {
            IconButton::in_bar_end(key, icon, format!("Scroll tabs {side}")).disabled_because(format!("no tabs hidden on the {side}")).into_any_element()
        }
    };
    h_flex()
        .id(id.clone())
        .test_support()
        .w_full()
        .h(TAB_HEIGHT)
        .items_center()
        .gap_1()
        .px_2()
        .bg(theme.title_bar)
        .child(
            h_flex()
                .flex_none()
                .items_center()
                .child(tab_prefix(tab_kind_icon(AppIcon::Scratch, TabKind::Scratch, false, cx)))
                .child(div().ml_2().mr_1().w(rems(1. / 15.)).h(rems(1.)).bg(theme.border)),
        )
        .children(match option {
            Indicator::Arrows => Some(arrow(left, "left")),
            Indicator::Count => left_edge,
            Indicator::Fade => None,
        })
        .child(scrolling)
        .children(match option {
            Indicator::Arrows => Some(arrow(right, "right")),
            Indicator::Count => right_edge,
            Indicator::Fade => None,
        })
        .child(IconButton::in_bar_end(SharedString::from(format!("{id}-new")), AppIcon::Add, "New query tab"))
        .child(IconButton::in_bar_end(SharedString::from(format!("{id}-list")), AppIcon::TabList, "Tab list"))
        .into_any_element()
}

/// A strip with its caption beneath.
fn cell(id: &str, caption: String, strip: AnyElement, cx: &App) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .w_full()
        .gap_1p5()
        .child(div().w_full().overflow_hidden().border_1().border_color(theme.border).rounded(theme.radius).child(strip))
        .child(Label::new(caption).id(SharedString::from(format!("{id}-caption"))).text_xs().text_color(theme.muted_foreground))
        .into_any_element()
}

fn option_block(id: &'static str, title: &'static str, meta: &'static str, option: Indicator, cx: &App) -> AnyElement {
    let (sl, sr) = hidden(0., TITLES.len());
    let (ml, mr) = hidden(1.5, TITLES.len());
    let words = |l: usize, r: usize| format!("{l} hidden on the left, {r} on the right ({} not whole)", l + r);
    v_flex()
        .w_full()
        .child(SectionHeader::new(SharedString::from(format!("{id}-header")), title).meta(meta))
        .child(
            v_flex()
                .w_full()
                .px_4()
                .py_2()
                .gap_3()
                .child(cell(
                    &format!("{id}-start"),
                    format!("Strip at its start: {}", words(sl, sr)),
                    strip(&format!("{id}-start"), 0., option, cx),
                    cx,
                ))
                .child(cell(
                    &format!("{id}-middle"),
                    format!("Scrolled to the middle: {}", words(ml, mr)),
                    strip(&format!("{id}-middle"), 1.5, option, cx),
                    cx,
                )),
        )
        .into_any_element()
}

fn tabs_overflow(_: &mut Window, cx: &mut App) -> AnyElement {
    let cx: &App = cx;
    v_flex()
        .id(TABS_OVERFLOW.root)
        .w_full()
        .child(option_block("to-a", "A: a fade at the edge", "no words, no count", Indicator::Fade, cx))
        .child(option_block("to-b", "B: a count on each side", "click to scroll that way", Indicator::Count, cx))
        .child(option_block("to-c", "C: scroll arrows", "lit only toward hidden tabs", Indicator::Arrows, cx))
        .test_support()
        .into_any_element()
}
