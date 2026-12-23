//! Phase 30, the macOS menu bar: the six menus (Jnana, File, Edit, View,
//! Window, Help) opened, as they are with a connection open, a query tab in
//! front, the SQL editor focused and no agent connected; and File and Window
//! with no connection open (docs/PHASE30.md).
//!
//! Not here: the real menu (macOS draws it from `cx.set_menus`; this is its
//! contents and order in Jnana's components), the actions and their handlers
//! (`jnana_ui::actions`, the app), and the in-app menus.
//!
//! The shortcuts are written as macOS draws them, as each row's hint, so the
//! board reads the same wherever it is rendered. Rows macOS adds by itself are
//! marked "macOS".
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new; popover surface, ink, muted hints, the accent on the
//!   open menu's title.
//! - Type: the menu rows' own 13 px words and quiet hints.
//! - Layout: each menu is one column under its title; three across.
//! - Principles: the order is the Mac's own, so nothing has to be learned; the
//!   only emphasis is which title is open. Greyed rows show what that state
//!   cannot do.

use gpui_kit::component::{ActiveTheme as _, h_flex, label::Label, v_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div, rems,
};
use jnana_ui::system::{MenuRow, divider};

use crate::{Board, EntryPoint};

const OPENS: &[EntryPoint] = &[
    EntryPoint { place: "the macOS menu bar: Jnana, File, Edit, View, Window, Help", opens: "the menus on this board", new: true },
    EntryPoint { place: "⌘H, ⌥⌘H, ⌘M, ⌃⌘F (macOS)", opens: "Hide Jnana, Hide Others, Minimize, Enter Full Screen; unbound today", new: true },
    EntryPoint { place: "⌘K, ⌘, and every other shortcut shown", opens: "the same actions as today; the menu only lists them", new: false },
    EntryPoint { place: "Linux and Windows", opens: "no menu bar; the palette and shortcuts, as today", new: false },
];

pub const MENU_BAR: Board = Board {
    id: "menu-bar",
    phase: "30",
    title: "The macOS menu bar",
    note: "The six menus with a connection open, a query tab in front, the SQL editor focused and no agent connected; then File and Window with no connection open. Greyed rows cannot be used in that state.",
    entry_points: OPENS,
    size: (960., 1960.),
    root: "menu-bar",
    render: menu_bar,
};

/// One line of a menu.
#[derive(Clone, Copy)]
enum Line {
    /// Label and what stands at its end (a shortcut, "▸", "macOS" or "").
    On(&'static str, &'static str),
    /// The same, greyed.
    Off(&'static str, &'static str),
    Sep,
}

use Line::{Off, On, Sep};

const APP: &[Line] = &[
    On("About Jnana", ""),
    On("Check for Updates…", ""),
    Sep,
    On("Preferences…", "⌘,"),
    Sep,
    On("Services", "▸"),
    Sep,
    On("Hide Jnana", "⌘H"),
    On("Hide Others", "⌥⌘H"),
    On("Show All", ""),
    Sep,
    On("Quit Jnana", "⌘Q"),
];

const FILE: &[Line] = &[
    On("New Query Tab", "⌘T"),
    On("Open Table or View…", "⌥⌘T"),
    On("New Terminal", "⌃`"),
    On("New Connection…", "⌘N"),
    Sep,
    On("Open Script…", "⌘O"),
    On("Add Scripts Folder…", ""),
    Sep,
    On("Save", "⌘S"),
    On("Save As…", "⇧⌘S"),
    On("Save All", "⌥⌘S"),
    Sep,
    On("Close Tab", "⌘W"),
    On("Reopen Closed Tab", "⇧⌘T"),
    On("Close Connection…", ""),
    On("Close Window", "⇧⌘W"),
];

const EDIT: &[Line] = &[
    On("Undo", "⌘Z"),
    Off("Redo", "⇧⌘Z"),
    Sep,
    On("Cut", "⌘X"),
    On("Copy", "⌘C"),
    On("Paste", "⌘V"),
    On("Select All", "⌘A"),
    On("Copy Results", "⇧⌘C"),
    Sep,
    On("Find in SQL…", "⌘F"),
    Off("Find in Results…", "⌘F"),
    Off("Filter Panel…", "⌘F"),
    Sep,
    On("Format SQL", "⇧⌘F"),
    On("Show Suggestions", "⌥Esc"),
    On("Rename Tab…", "F2"),
    Sep,
    On("Start Dictation…", "macOS"),
    On("Emoji & Symbols", "macOS"),
];

const VIEW: &[Line] = &[
    On("Command Palette…", "⌘K"),
    On("Queries", "⌘Y"),
    Sep,
    On("Toggle Sidebar", "⌘B"),
    On("Connections", "⇧⌘O"),
    On("Database", "⇧⌘D"),
    On("Scripts", "⇧⌘E"),
    Off("Agent Activity", "⇧⌘A"),
    On("Refresh", "⌘R"),
    Sep,
    On("Show Activity", "⌘J"),
    On("Toggle Results Panel", "⇧⌘J"),
    On("Maximize Results Panel", "⇧⌘M"),
    On("Dock Results Right or Bottom", "⇧⌘\\"),
    On("Raw Results", "⇧⌘R"),
    On("Toggle Table Details", "⌘I"),
    On("Toggle Word Wrap", ""),
    Sep,
    Off("Clear Terminal", "⌘L"),
    Sep,
    On("Appearance", "▸"),
    On("Enter Full Screen", "⌃⌘F"),
];

const WINDOW: &[Line] = &[
    On("Minimize", "⌘M"),
    On("Zoom", ""),
    Sep,
    On("Back", "⌘["),
    Off("Forward", "⌘]"),
    Sep,
    On("Show Previous Tab", "⇧⌘["),
    On("Show Next Tab", "⇧⌘]"),
    On("Move Tab Left", "⌥⌘←"),
    On("Move Tab Right", "⌥⌘→"),
    Sep,
    On("Switch Connection…", ""),
    On("Previous Connection", "⌃⌘["),
    On("Next Connection", "⌃⌘]"),
    Sep,
    On("Jnana", "macOS"),
];

const HELP: &[Line] = &[
    On("Search", "macOS"),
    On("Keyboard Shortcuts", ""),
    On("Release Notes", ""),
    Sep,
    On("Report a Problem…", ""),
];

const FILE_NOTHING_OPEN: &[Line] = &[
    Off("New Query Tab", "⌘T"),
    Off("Open Table or View…", "⌥⌘T"),
    On("New Terminal", "⌃`"),
    On("New Connection…", "⌘N"),
    Sep,
    Off("Open Script…", "⌘O"),
    Off("Add Scripts Folder…", ""),
    Sep,
    Off("Save", "⌘S"),
    Off("Save As…", "⇧⌘S"),
    Off("Save All", "⌥⌘S"),
    Sep,
    Off("Close Tab", "⌘W"),
    Off("Reopen Closed Tab", "⇧⌘T"),
    Off("Close Connection…", ""),
    On("Close Window", "⇧⌘W"),
];

const WINDOW_NOTHING_OPEN: &[Line] = &[
    On("Minimize", "⌘M"),
    On("Zoom", ""),
    Sep,
    Off("Back", "⌘["),
    Off("Forward", "⌘]"),
    Sep,
    Off("Show Previous Tab", "⇧⌘["),
    Off("Show Next Tab", "⇧⌘]"),
    Off("Move Tab Left", "⌥⌘←"),
    Off("Move Tab Right", "⌥⌘→"),
    Sep,
    Off("Switch Connection…", ""),
    Off("Previous Connection", "⌃⌘["),
    Off("Next Connection", "⌃⌘]"),
    Sep,
    On("Jnana", "macOS"),
];

/// One open menu: its title as the bar shows it, then its rows.
fn menu(id: &'static str, title: &'static str, lines: &'static [Line], cx: &App) -> AnyElement {
    let theme = cx.theme();
    let rows = lines.iter().enumerate().map(|(i, line)| match *line {
        Sep => div().px_2().py_1().child(divider("")).into_any_element(),
        On(label, end) => MenuRow::new(SharedString::from(format!("{id}-{i}")), label).hint(end).into_any_element(),
        Off(label, end) => MenuRow::new(SharedString::from(format!("{id}-{i}")), label).hint(end).disabled(true).into_any_element(),
    });
    v_flex()
        .id(SharedString::from(format!("{id}-menu")))
        .role(Role::Menu)
        .aria_label(title)
        .w(rems(19.))
        .gap_1()
        .items_start()
        .child(
            div()
                .px_2()
                .py_0p5()
                .rounded(theme.radius)
                .bg(theme.accent)
                .text_color(theme.accent_foreground)
                .text_sm()
                .child(Label::new(title).id(SharedString::from(format!("{id}-title")))),
        )
        .child(
            v_flex()
                .w_full()
                .p_1()
                .rounded(theme.radius)
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover)
                .shadow_md()
                .children(rows),
        )
        .into_any_element()
}

fn menu_bar(_: &mut Window, cx: &mut App) -> AnyElement {
    let cx: &App = cx;
    let row = |menus: Vec<AnyElement>| h_flex().w_full().items_start().gap_3().children(menus);
    v_flex()
        .id(MENU_BAR.root)
        .w_full()
        .p_3()
        .gap_5()
        .child(row(vec![menu("mb-app", "Jnana", APP, cx), menu("mb-file", "File", FILE, cx), menu("mb-edit", "Edit", EDIT, cx)]))
        .child(row(vec![menu("mb-view", "View", VIEW, cx), menu("mb-window", "Window", WINDOW, cx), menu("mb-help", "Help", HELP, cx)]))
        .child(row(vec![
            menu("mb-file-none", "File (nothing open)", FILE_NOTHING_OPEN, cx),
            menu("mb-window-none", "Window (nothing open)", WINDOW_NOTHING_OPEN, cx),
        ]))
        .test_support()
        .into_any_element()
}
