//! Phase 24: two more near-duplicates the screens hand-built, each now one
//! library component: the menu item the kit's popup cannot draw (`MenuRow`:
//! danger, a hint, a note) and the scan's progress strip (`ScanStrip`). One
//! board: every state side by side, then each in the place it is used.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. A menu row is popover ink on the popover's surface, the
//!   kit's accent fill for the row the pointer or keyboard is on, the danger
//!   colour for what cannot be taken back, muted ink for hints, notes and a
//!   disabled row. A scan strip is muted words with the bar's own fill.
//! - Type: 13 px for a row's label, 12 px muted for hint, note and key; the
//!   strip's words are 12 px muted in the status bar and 13 px under a
//!   headline in the palette.
//! - Layout: one row height (1.625 rem, the kit's), one inset (0.5 rem), one
//!   icon-and-check column that the kit shares across a whole menu; a note
//!   wraps at 15 rem. The strip is words, count and Stop on one line with the
//!   bar under it (stacked), or one quiet line with a 5 rem bar beside it
//!   (compact).
//! - Principles: one bold idea, that a menu row is told only by what it means
//!   (danger, disabled, checked, the one the cursor is on), never by the menu
//!   it is in, and a scan strip only by whether it knows how far it has got;
//!   restraint elsewhere (the kit keeps the popup, the keyboard, the plain
//!   rows, the separators, the headings and the submenus).
//!
//! Reviewed against the defaults it could fall into and revised: (1) a
//! `MenuItem` that replaces the kit's `PopupMenuItem`: the kit already draws
//! the plain item, its shortcut, its check and its icon column, and the
//! keyboard and focus live in `PopupMenu`; replacing it would rebuild all of
//! that to change nothing the user sees, so `MenuRow` only draws what the kit
//! cannot and joins the menu as its element item; (2) a `tone` argument
//! taking any tone: a menu has one meaning that needs a colour, danger, so the
//! API says `danger()`; (3) a determinate flag on `ScanStrip`: the strip
//! takes `progress(fraction)` or nothing, as `ProgressBar` does, so the bar
//! is a share when the scan knows its total and slides when it does not.

use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, rems};
use jnana_ui::AppIcon;
use jnana_ui::system::{MenuRow, ProgressBar, ScanStrip, SectionHeader, divider};

use crate::{Board, EntryPoint};

/// Where each piece is shown. All exist today: the board changes what they
/// look like, never how they are reached.
const OPENS: &[EntryPoint] = &[
    EntryPoint { place: "right-click a connection or a group in the Connections panel (Delete…, Delete group…, Ungroup)", opens: "menu rows: the danger rows, and Ungroup with its hint", new: false },
    EntryPoint { place: "right-click a script or folder in the Scripts panel (Move to Trash, Rename F2)", opens: "menu rows: a danger row and a row with its key", new: false },
    EntryPoint { place: "the query tab's and the terminal tab's agent strip: its ⋯ menu (Release connection…)", opens: "a danger row with its icon, after a separator", new: false },
    EntryPoint { place: "the New connection dialog's ⋯ menu (Delete connection…)", opens: "a danger row", new: false },
    EntryPoint { place: "the Database panel's right-click on a schema (Open in this schema, with its note) and the editor's default-schema menu (Make this the default)", opens: "menu rows with a note under the label", new: false },
    EntryPoint { place: "the query tab's Copy ▾ menu in the Output panel (All rows, Selected rows: select rows first, each format with its hint)", opens: "menu rows with a hint, a check and a disabled state", new: false },
    EntryPoint { place: "⌘K, Connections scope: the strip over the list while Jnana finds and imports databases (Stop; ⌘R after it ends)", opens: "the stacked scan strip", new: false },
    EntryPoint { place: "the status bar, right side, while a scan runs (a click opens the palette at Connections)", opens: "the compact scan strip", new: false },
    EntryPoint { place: "Where Jnana looks (the Connections page's side column) and the New connection dialog's \"Checking localhost and Docker…\" panel", opens: "the same bar, `ProgressBar`, in its own head and panel (no strip: they hold their own title and buttons)", new: false },
];

pub const MENU_ROWS_SCAN: Board = Board {
    id: "menu-rows-scan-strip",
    phase: "24",
    title: "The menu row the kit cannot draw, and the scan strip",
    note: "Two near-duplicates the screens hand-built, now library components. \
           MenuRow: joins the kit's PopupMenu as its element item (`menu.item(row.into_item(cx))`) so the popup, keyboard, hover fill, check and icon column stay the kit's; it draws the label (ink, the danger colour, or muted when disabled), a hint or a bare key at the end, and a note under the label (wraps at 15 rem). Drawn on its own it is the same row, as on this board. Hover and the keyboard highlight cannot be a still, so the third panel shows the highlighted row. \
           ScanStrip: words for what is being done, a count, Stop and the progress bar under them (stacked: the palette), or one quiet line with the bar beside it (compact: the status bar); the bar fills to the share done, or slides when the scan does not know its total. \
           Stays the kit's or the screen's, on purpose: plain items (97 PopupMenuItem::new sites: 54 label and click only, 20 with a check, 14 with an action whose shortcut the kit shows by itself, 11 disabled, 5 with an icon), separators (45), heading labels (7), submenus (5), the menu's search field (menu_search.rs:58), the connection switcher's rows (header_ui.rs:907) and the tab list's rows (bar_end_ui.rs:239), the schema picker's hover rows (schema_menu.rs:56, :84) and the Output menu's explanatory line (output_ui.rs:390): all of them hold content or behaviour of their own. \
           MenuRow sites (15 hand-built element items found, 9 move, 13 rows): explorer/connections.rs:1114 `danger_item` (Delete… :1209, Delete group… :1317), ui/agent_status.rs:103 `release_menu_item` (terminal/tab/view/agent.rs:307, query/tab/agent_ui.rs:287), connections/dialog/render.rs:109 (Delete connection…), scripts/view/rows.rs:368 (Move to Trash) and :377 (Rename, F2), explorer/connections.rs:1305 (Ungroup, its hint), explorer/lib.rs:1538 (a schema's note), query/default_schema.rs:65 (Make this the default, its note) and query/tab/output_ui.rs:313 `hinted` (All rows, Selected rows, three formats: hint and check). \
           What shifts visibly (old to new), MenuRow: the danger rows (Delete…, Delete group…, Delete connection…, Move to Trash) look the same, and now carry an accessible name (they had none); Release connection…: its icon moves from a 16 px Unplug inside the row to the kit's 12 px icon column, and because the kit gives one icon column to the whole menu, the other rows of the agent strip's ⋯ menu (all plain) step right by that column, about 1 rem; Rename's \"F2\" and the Ungroup hint: same 12 px muted words, the F2 now through Keycap (same text on every platform), nothing moves; the schema note and Make this the default: the note was a fixed 15 rem column, now it wraps at up to 15 rem, so a short note makes the row narrower (the menu's width follows its widest row, as before); the Copy menu's hints: the same 12 px muted words, right-aligned as before. \
           What shifts visibly, ScanStrip (4 raw kit progress bars found; 2 become the strip, 2 become `ProgressBar`): status_bar.rs:51-80: the \"◌\" character becomes the kit's xsmall spinner (it turns) and the bar goes from 4.375 rem to 5 rem; palette/view/conns.rs:143-166: loading row, Stop and bar become one strip, the gap between them goes from 0.4 rem to 0.5 rem (about 1.6 px) and the bar's accessible name goes from \"Places looked in\" to the strip's words (\"Finding and importing\"); the card around it (the palette's tinted frame) stays the screen's. connections/places.rs:105 (\"Places read\") and dialog/start.rs:198 (96 px, indeterminate) take `ProgressBar` for the bar only: the dialog's bar goes from 96 px to the owner's own width, and both bars take the xsmall height they already had; they keep their own head and panel because the places head holds a title in medium ink and a Finished state, and the dialog panel holds a two-line headline, neither of which a strip should decide. `ProgressBar` already takes a fraction (`value`) or slides, so it needed no change.",
    entry_points: OPENS,
    size: (780., 1500.),
    root: "menu-rows-scan-strip",
    render: menu_rows_scan,
};

/// A variant in its own bordered frame, with its name beneath it.
fn cell(id: &'static str, width: f32, caption: &'static str, content: impl IntoElement, cx: &App) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .flex_none()
        .w(rems(width))
        .gap_1p5()
        .child(div().w_full().overflow_hidden().border_1().border_color(theme.border).rounded(theme.radius).p_1().child(content))
        .child(Label::new(caption).id(SharedString::from(format!("{id}-caption"))).text_xs().text_color(theme.muted_foreground))
        .into_any_element()
}

/// A menu's surface: the popover fill and its border, as the kit draws a
/// popup, with a little room round the rows.
fn popup(content: impl IntoElement, cx: &App) -> AnyElement {
    let theme = cx.theme();
    v_flex().w_full().p_1().gap_0p5().bg(theme.popover).border_1().border_color(theme.border).rounded(theme.radius).child(content).into_any_element()
}

/// A wrapping line of cells.
fn line(cells: Vec<AnyElement>) -> AnyElement {
    h_flex().w_full().px_4().py_2().gap_4().items_start().flex_wrap().children(cells).into_any_element()
}

fn rows(cx: &App) -> Vec<AnyElement> {
    vec![
        cell(
            "mr-states",
            19.,
            "At rest: plain, with its key, with a hint, checked, with an icon",
            popup(
                v_flex()
                    .child(MenuRow::new("mr-plain", "Open in a tab"))
                    .child(MenuRow::new("mr-key", "Rename").keys("f2"))
                    .child(MenuRow::new("mr-hint", "Ungroup").hint("keeps its connections"))
                    .child(MenuRow::new("mr-check", "Raw text").checked(true))
                    .child(MenuRow::new("mr-icon", "Look for databases").icon(AppIcon::Refresh)),
                cx,
            ),
            cx,
        ),
        cell(
            "mr-meaning",
            19.,
            "By meaning: danger, danger with an icon, disabled with its reason, highlighted",
            popup(
                v_flex()
                    .child(MenuRow::new("mr-danger", "Delete group…").danger())
                    .child(MenuRow::new("mr-release", "Release connection…").icon(AppIcon::Release).danger())
                    .child(MenuRow::new("mr-off", "Selected rows").disabled(true).hint("select rows first"))
                    .child(MenuRow::new("mr-hot", "Copy value").icon(AppIcon::Copy).highlighted(true))
                    .child(MenuRow::new("mr-hot-danger", "Delete…").danger().highlighted(true)),
                cx,
            ),
            cx,
        ),
        cell(
            "mr-note",
            19.,
            "A note under the label, wrapped at 15 rem",
            popup(
                v_flex()
                    .child(MenuRow::new("mr-note-a", "Make this the default").note("New tabs and the sidebar start in this schema. Was the server's default."))
                    .child(MenuRow::new("mr-note-b", "public").note("12 objects").checked(true)),
                cx,
            ),
            cx,
        ),
    ]
}

fn menus(cx: &App) -> Vec<AnyElement> {
    vec![
        cell(
            "used-conn",
            19.,
            "A connection's right-click menu (Connections panel)",
            popup(
                v_flex()
                    .child(MenuRow::new("used-conn-open", "Open").highlighted(true))
                    .child(MenuRow::new("used-conn-rename", "Rename").keys("secondary-r"))
                    .child(MenuRow::new("used-conn-dup", "Duplicate"))
                    .child(divider(""))
                    .child(MenuRow::new("used-conn-ungroup", "Ungroup").hint("keeps its connections"))
                    .child(MenuRow::new("used-conn-delete", "Delete…").danger()),
                cx,
            ),
            cx,
        ),
        cell(
            "used-agent",
            19.,
            "The agent strip's ⋯ menu: the Release row after a separator",
            popup(
                v_flex()
                    .child(MenuRow::new("used-agent-open", "Show in Activity"))
                    .child(MenuRow::new("used-agent-details", "Agent details"))
                    .child(divider(""))
                    .child(MenuRow::new("used-agent-release", "Release connection…").icon(AppIcon::Release).danger()),
                cx,
            ),
            cx,
        ),
        cell(
            "used-copy",
            19.,
            "The Output panel's Copy menu: checks and hints",
            popup(
                v_flex()
                    .child(MenuRow::new("used-copy-all", "All rows").checked(true))
                    .child(MenuRow::new("used-copy-sel", "Selected rows").disabled(true).hint("select rows first"))
                    .child(divider(""))
                    .child(MenuRow::new("used-copy-tsv", "Tab-separated").hint("⌘C").checked(true))
                    .child(MenuRow::new("used-copy-csv", "CSV")),
                cx,
            ),
            cx,
        ),
    ]
}

fn strips(cx: &App) -> Vec<AnyElement> {
    vec![
        cell(
            "scan-running",
            24.,
            "Stacked, running: words, count, Stop, the bar a share",
            ScanStrip::new("scan-running", "Finding and importing").detail("Looking in DBeaver").count("9 of 17").progress(0.53).on_stop(|_, _, _| {}),
            cx,
        ),
        cell(
            "scan-unknown",
            24.,
            "Stacked, total not known yet: the bar slides",
            ScanStrip::new("scan-unknown", "Finding and importing").count("0 of 0").on_stop(|_, _, _| {}),
            cx,
        ),
        cell("scan-nostop", 24., "Stacked with no Stop (a scan that cannot be ended here)", ScanStrip::new("scan-nostop", "Looking in 17 places").count("5 of 17").progress(0.3), cx),
        cell(
            "scan-compact",
            24.,
            "Compact, as the status bar draws it: one quiet line, the bar beside it",
            div().p_2().child(ScanStrip::new("scan-compact", "Finding databases").count("9 of 17 · 19 found").progress(0.53).compact()),
            cx,
        ),
        cell("scan-bar-only", 24., "The bar alone (ProgressBar), where a head or panel holds its own words", div().p_2().child(ProgressBar::new("scan-bar-only", "Places read").value(1.0)), cx),
    ]
}

fn used(cx: &App) -> Vec<AnyElement> {
    let theme = cx.theme();
    vec![
        cell(
            "used-palette",
            24.,
            "The palette's Connections strip while scanning (the card is the palette's own)",
            div().p_2().m_1().rounded(theme.radius).bg(theme.muted).child(
                ScanStrip::new("used-palette-scan", "Finding and importing").detail("Looking in DBeaver").count("9 of 17").progress(0.53).on_stop(|_, _, _| {}),
            ),
            cx,
        ),
        cell(
            "used-status",
            24.,
            "The status bar's right side while a scan runs",
            h_flex().px_2().py_1().justify_end().gap_4().text_xs().text_color(theme.muted_foreground).child(Label::new("shop-pg · public").id("used-status-conn")).child(
                ScanStrip::new("used-status-scan", "Finding databases").count("9 of 17 · 19 found").progress(0.53).compact(),
            ),
            cx,
        ),
    ]
}

fn menu_rows_scan(_: &mut Window, cx: &mut App) -> AnyElement {
    let cx: &App = cx;
    v_flex()
        .id(MENU_ROWS_SCAN.root)
        .w_full()
        .child(SectionHeader::new("mrs-rows-header", "Menu row").meta("at rest, by meaning, with a note"))
        .child(line(rows(cx)))
        .child(SectionHeader::new("mrs-menus-header", "In the menus they are used in").meta("old hand-built rows, one component"))
        .child(line(menus(cx)))
        .child(SectionHeader::new("mrs-strip-header", "Scan strip").meta("stacked, compact, and the bar alone"))
        .child(line(strips(cx)))
        .child(SectionHeader::new("mrs-used-header", "In the places it is used").meta("palette, status bar"))
        .child(line(used(cx)))
        .test_support()
        .into_any_element()
}
