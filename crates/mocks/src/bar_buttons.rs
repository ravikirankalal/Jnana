//! Phase 24, third toolbar board: the bar's icon buttons. The tab bar and the
//! sidebar's heads still build their commands with the `bar_icon_button`
//! helper (a kit button with a 16 px glyph); this board is the same commands
//! as `IconButton::in_bar`, the role the table tabs already use: 24 px
//! square at rest, the glyph at 14 px, and the label sliding out beside it on
//! hover or focus.
//!
//! Not here: the buttons the first two boards settled (`toolbar-buttons`,
//! `toolbar-buttons-more`), and a tab's own close ✕ and the "+" menu's ▾,
//! which belong to the tab and are not commands of the bar.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. Ghost at rest, the accent fill when pressed (a panel
//!   is open), the kit's spinner dimmed while working; the label takes the
//!   foreground.
//! - Type: 13 px words, only while out.
//! - Layout: one 24 px square for every command in the row, so the row
//!   keeps its rhythm whichever is showing its words; the sidebar's heads use
//!   the same square.
//! - Principles: one bold idea, that every bar command names itself the same
//!   way (hover it and it says what it is); restraint elsewhere (no new
//!   role, size or colour argument).
//!
//! Reviewed against the defaults it could fall into and revised: (1) a
//! second, smaller bar role for the sidebar: the same 24 px square serves,
//! so there is one; (2) the two "+" sites kept at 20 px: they grow to 24 px
//! so the row has one size; (3) a per-site hover delay: the component's one
//! intent delay stays.
//!
//! What shifts visibly (old to new), by site:
//! - every bar command (back, forward, sidebar toggle, new tab, Preferences,
//!   tab list, More, the sidebar's sort and refresh, the details toggle):
//!   the glyph drops from 16 px to 14 px, and its label slides out on
//!   hover.
//! - the two new-tab buttons: 20 px to 24 px square.
//! - sidebar refresh and scripts refresh: a spinner while reading (`loading`).
//! - group sort, tab list and More: open a menu, and are shown pressed while
//!   it is open (`on_menu_open_change`).
//! - sidebar toggle and table details: announced as toggles, on or off
//!   (`pressed`).

use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, rems};
use jnana_ui::AppIcon;
use jnana_ui::system::{IconButton, SectionHeader};

use crate::{Board, EntryPoint};

/// Where each button is used. All exist today: the board changes what they
/// look like, never how they are reached.
const OPENS: &[EntryPoint] = &[
    EntryPoint { place: "the tab bar's left: sidebar (⌘B), back and forward (⌘[ ⌘])", opens: "shows or hides the sidebar; goes back or forward", new: false },
    EntryPoint { place: "the tab bar's right: new tab (⌘T), tab list, More, Preferences (⌘,), details", opens: "a new tab; the tab list; the More menu; Preferences; the details panel", new: false },
    EntryPoint { place: "the sidebar's heads: group sort, refresh (databases, scripts)", opens: "the sort menu; reads the list again", new: false },
    EntryPoint { place: "the connection list's head: its commands", opens: "the same actions as today", new: false },
];

pub const BAR_BUTTONS: Board = Board {
    id: "bar-buttons",
    phase: "24",
    title: "Bar buttons: one 24 px square, the label slides out",
    note: "The tab bar's and the sidebar's icon commands move onto IconButton::in_bar. The glyph is 14 px, not 16; the label slides out on hover or focus; refresh shows a spinner while it reads; menus show pressed while open.",
    entry_points: OPENS,
    size: (780., 900.),
    root: "bar-buttons",
    render: bar_buttons,
};

/// A variant in its own bordered frame, with its name beneath it.
fn cell(id: &'static str, width: f32, caption: &'static str, content: impl IntoElement, cx: &App) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .flex_none()
        .w(rems(width))
        .gap_1p5()
        .child(div().w_full().overflow_hidden().border_1().border_color(theme.border).rounded(theme.radius).p_2().child(content))
        .child(Label::new(caption).id(SharedString::from(format!("{id}-caption"))).text_xs().text_color(theme.muted_foreground))
        .into_any_element()
}

/// A wrapping line of cells.
fn line(cells: Vec<AnyElement>) -> AnyElement {
    h_flex().w_full().px_4().py_2().gap_4().items_start().flex_wrap().children(cells).into_any_element()
}

fn tab_bar(cx: &App) -> Vec<AnyElement> {
    vec![
        cell(
            "bb-left",
            16.,
            "The bar's left: sidebar (on), back, forward (nothing to go forward to)",
            h_flex()
                .gap_1()
                .child(IconButton::in_bar("bb-sidebar", AppIcon::Sidebar, "Sidebar").pressed(true))
                .child(IconButton::in_bar("bb-back", AppIcon::Back, "Back"))
                .child(IconButton::in_bar("bb-forward", AppIcon::Forward, "Forward").disabled_because("nothing to go forward to")),
            cx,
        ),
        cell(
            "bb-right",
            24.,
            "The bar's right: new tab, tab list, More, Preferences, details (open)",
            h_flex()
                .gap_1()
                .child(IconButton::in_bar("bb-new", AppIcon::Add, "New tab"))
                .child(IconButton::in_bar("bb-list", AppIcon::TabList, "Tab list").dropdown_menu(|menu, _, _| menu.label("Orders")))
                .child(IconButton::in_bar("bb-more", AppIcon::More, "More").dropdown_menu(|menu, _, _| menu.label("Close other tabs")))
                .child(IconButton::in_bar("bb-prefs", AppIcon::Preferences, "Preferences"))
                .child(IconButton::in_bar("bb-details", AppIcon::Inspector, "Details").pressed(true)),
            cx,
        ),
    ]
}

fn hovered(cx: &App) -> Vec<AnyElement> {
    vec![cell(
        "bb-out",
        26.,
        "A menu open (pressed), the same row with the label out, and a menu part",
        h_flex()
            .gap_1()
            .items_center()
            .child(IconButton::in_bar("bb-sort-open", AppIcon::GroupSort, "Group by").pressed(true))
            .child(IconButton::in_bar("bb-sort", AppIcon::GroupSort, "Group by"))
            .child(IconButton::in_bar("bb-refresh-label", AppIcon::Refresh, "Refresh")),
        cx,
    )]
}

fn sidebar(cx: &App) -> Vec<AnyElement> {
    vec![
        cell(
            "bb-side-heads",
            18.,
            "The sidebar's head: group sort, refresh at rest",
            h_flex()
                .gap_1()
                .items_center()
                .child(div().flex_1().text_sm().child(Label::new("Databases").id("bb-side-title")))
                .child(IconButton::in_bar("bb-side-sort", AppIcon::GroupSort, "Group by").dropdown_menu(|menu, _, _| menu.label("By database")))
                .child(IconButton::in_bar("bb-side-refresh", AppIcon::Refresh, "Refresh")),
            cx,
        ),
        cell(
            "bb-side-busy",
            18.,
            "Refresh while it reads: a spinner, dimmed, clicks ignored",
            h_flex()
                .gap_1()
                .items_center()
                .child(div().flex_1().text_sm().child(Label::new("Scripts").id("bb-busy-title")))
                .child(IconButton::in_bar("bb-busy-refresh", AppIcon::Refresh, "Refresh").loading(true)),
            cx,
        ),
    ]
}

fn bar_buttons(_: &mut Window, cx: &mut App) -> AnyElement {
    let cx: &App = cx;
    v_flex()
        .id(BAR_BUTTONS.root)
        .w_full()
        .child(SectionHeader::new("bb-bar-header", "Tab bar").meta("one 24 px square each"))
        .child(line(tab_bar(cx)))
        .child(SectionHeader::new("bb-menu-header", "Menus").meta("pressed while open"))
        .child(line(hovered(cx)))
        .child(SectionHeader::new("bb-side-header", "Sidebar heads").meta("sort, refresh"))
        .child(line(sidebar(cx)))
        .test_support()
        .into_any_element()
}
