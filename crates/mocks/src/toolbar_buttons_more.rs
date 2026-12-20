//! Phase 24, second toolbar board: what `IconButton` still lacked for the
//! nine buttons the first board left on the kit's `Button` (inspector
//! refresh, find previous, panel fold, the terminal's Settings, Cancel while
//! unavailable, the palette's Scan again, Find local databases). Each is one
//! more meaning on the same component, never a colour or a size: working
//! (`loading`), outlined, a badge, the name apart from the tooltip, a toggle
//! that says whether it is on, and the up chevron.
//!
//! Not here: the buttons the first board already settled (`toolbar-buttons`),
//! and the rows that only look like buttons (the start page's command list
//! is a list of rows, not toolbar buttons).
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. Working is the kit's spinner in the icon's place with
//!   the button dimmed; an outline is the kit's border, quiet until used; a
//!   badge is the warning tone on the words, as the terminal tab shows it
//!   today; a toggle that is on is the accent fill it already had.
//! - Type: 13 px words, the badge 12 px; nothing else.
//! - Layout: the hit targets of the first board stay (20 px icon-only, 24 px
//!   labelled). A badge only lengthens a button; it never changes its height.
//! - Principles: one bold idea, that the button says what is true of it (it
//!   is working, it is on, it has news) and the screen never draws that
//!   itself; restraint elsewhere (no new role, no size, no colour argument).
//!
//! Reviewed against the defaults it could fall into and revised: (1) a rich
//! tooltip built by the screen from elements: the screens would restyle it,
//! so the button takes a title and lines and draws them; (2) a `tab_stop`
//! flag copied from the kit: it says how, not what, so it is
//! `keep_focus_in_place`; (3) the start page's command list as `IconButton`
//! with a width and a shortcut column: that is a list row, so those stay
//! the screen's; (4) a badge that hides the label when narrow: the screen
//! picks the icon-only button when it is narrow, and the badge stays.
//!
//! What shifts visibly (old to new), by site:
//! - inspector-refresh (explorer/inspector.rs): 20 px ghost, now the same
//!   component; its spinner is the kit's, as before; its name is its tooltip.
//! - find-previous (query/find.rs) and panel-fold (query/tab/output_ui.rs):
//!   same look; the up chevron is now `AppIcon::Up`, and panel-fold's key
//!   stays in its tooltip through `shortcut`.
//! - terminal-settings (terminal/tab/settings_ui.rs): 20 px to 24 px tall
//!   when it shows its words; its tooltip's second line moves to
//!   `tooltip_lines`; it is announced as a toggle (the sheet is open or not);
//!   narrow, it is the 20 px icon with the badge after it.
//! - cancel-run-off (app/workspace/tab_chrome.rs): 26 px to 24 px; its
//!   tooltip is `tooltip_lines`, its name "Cancel, unavailable" plus what the
//!   tooltip says (`named`).
//! - palette-scan-again (app/palette/view/conns.rs): 20 px to 24 px outline,
//!   Tab passes it by.
//! - find-local (connections/dialog/start.rs): kit button to labelled, outline
//!   on a first run; while a scan runs it is disabled and its tooltip says why.
//! - word-wrap, raw results, the sidebar toggles: no look change; each now
//!   says to assistive technology that it is a toggle and whether it is on.
//!   Word wrap's name is "Word wrap" again (`named`), its tooltip unchanged.
//! - the start page's command rows (query/tab/output_ui.rs): do not move.

use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, rems};
use jnana_ui::AppIcon;
use jnana_ui::system::{IconButton, SectionHeader};

use crate::{Board, EntryPoint};

/// Where each button is used. All exist today: the board changes what they
/// look like, never how they are reached.
const OPENS: &[EntryPoint] = &[
    EntryPoint { place: "the Details panel's head (refresh, close)", opens: "reads the details again from the server", new: false },
    EntryPoint { place: "the query tab's find bar (⌘F): previous, next, close", opens: "the previous or next match; closes the bar", new: false },
    EntryPoint { place: "the Output panel's head: size, fold (⌘J shows or hides it)", opens: "maximize or restore the panel; hide or show it", new: false },
    EntryPoint { place: "the terminal tab's header: Settings", opens: "the terminal settings sheet", new: false },
    EntryPoint { place: "the query tab's strip over the editor: Cancel while the connection cannot stop statements", opens: "nothing: it is off, and its tooltip says why", new: false },
    EntryPoint { place: "the palette's Connections scope (⌘K): Scan again", opens: "looks for local databases again", new: false },
    EntryPoint { place: "the New connection start page: Find local databases (outlined on a first run)", opens: "the scan for local databases", new: false },
    EntryPoint { place: "the query tab's path row: Word wrap; the Output bar: Raw; the activity rail's sidebar toggles", opens: "the same actions as today", new: false },
];

pub const TOOLBAR_BUTTONS_MORE: Board = Board {
    id: "toolbar-buttons-more",
    phase: "24",
    title: "Toolbar buttons, more meanings: working, outline, badge, toggle, up",
    note: "IconButton gains the meanings the nine remaining toolbar buttons need: loading, outline, a badge, a name apart from the tooltip, a toggle that says whether it is on, and the up chevron. Sizes and colours stay the first board's.",
    entry_points: OPENS,
    size: (780., 980.),
    root: "toolbar-buttons-more",
    render: toolbar_buttons_more,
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

fn working(cx: &App) -> Vec<AnyElement> {
    vec![
        cell(
            "tbm-working",
            14.,
            "Working: at rest, and reading (the spinner takes the icon's place; a click does nothing)",
            h_flex()
                .gap_2()
                .child(IconButton::new("tbm-refresh-rest", AppIcon::Refresh, "Refresh details"))
                .child(IconButton::new("tbm-refresh-busy", AppIcon::Refresh, "Refresh details").loading(true)),
            cx,
        ),
        cell(
            "tbm-working-labelled",
            14.,
            "The labelled role says it too",
            h_flex()
                .gap_2()
                .child(IconButton::labelled("tbm-scan-rest", AppIcon::Refresh, "Scan again"))
                .child(IconButton::labelled("tbm-scan-busy", AppIcon::Refresh, "Scan again").loading(true)),
            cx,
        ),
    ]
}

fn outlined(cx: &App) -> Vec<AnyElement> {
    vec![cell(
        "tbm-outline",
        26.,
        "Labelled, three emphases: quiet, outlined (Scan again, Find local databases on a first run), primary",
        h_flex()
            .gap_2()
            .flex_wrap()
            .child(IconButton::labelled("tbm-ol-quiet", AppIcon::Search, "Find local databases"))
            .child(IconButton::labelled("tbm-ol-outline", AppIcon::Search, "Find local databases").outline())
            .child(IconButton::labelled("tbm-ol-off", AppIcon::Search, "Find local databases").outline().disabled_because("a scan is running"))
            .child(IconButton::labelled("tbm-ol-primary", AppIcon::Run, "Run file").primary()),
        cx,
    )]
}

fn badges(cx: &App) -> Vec<AnyElement> {
    vec![
        cell(
            "tbm-badge",
            20.,
            "Badge: Settings with news, wide; the same, icon-only, when narrow; no news",
            h_flex()
                .gap_2()
                .items_center()
                .child(IconButton::labelled("tbm-badge-wide", AppIcon::Settings, "Settings").badge("2 changed"))
                .child(IconButton::new("tbm-badge-narrow", AppIcon::Settings, "Settings").badge("2 changed"))
                .child(IconButton::labelled("tbm-badge-none", AppIcon::Settings, "Settings")),
            cx,
        ),
        cell(
            "tbm-badge-open",
            14.,
            "Pressed while its sheet is open",
            h_flex().gap_2().child(IconButton::labelled("tbm-badge-pressed", AppIcon::Settings, "Settings").badge("2 changed").pressed(true)),
            cx,
        ),
    ]
}

fn toggles(cx: &App) -> Vec<AnyElement> {
    vec![cell(
        "tbm-toggle",
        26.,
        "Toggles, off and on (the look is the accent fill; assistive technology now hears on or off): word wrap, Raw, the sidebar",
        h_flex()
            .gap_2()
            .items_center()
            .child(IconButton::new("tbm-wrap-off", AppIcon::WordWrap, "Word wrap").tooltip("Wrap long lines").named("Word wrap").pressed(false))
            .child(IconButton::new("tbm-wrap-on", AppIcon::WordWrap, "Word wrap").tooltip("Stop wrapping long lines").named("Word wrap").pressed(true))
            .child(IconButton::labelled("tbm-raw-off", AppIcon::RawText, "Raw").pressed(false))
            .child(IconButton::labelled("tbm-raw-on", AppIcon::RawText, "Raw").pressed(true))
            .child(IconButton::in_rail("tbm-side-on", AppIcon::Sidebar, "Sidebar").pressed(true)),
        cx,
    )]
}

fn chevrons(cx: &App) -> Vec<AnyElement> {
    vec![
        cell(
            "tbm-find",
            18.,
            "The find bar: previous is the up chevron, next the down one",
            h_flex()
                .gap_1()
                .items_center()
                .child(div().flex_1().text_sm().child(Label::new("3 of 12").id("tbm-find-count")))
                .child(IconButton::new("tbm-prev", AppIcon::Up, "Previous match"))
                .child(IconButton::new("tbm-next", AppIcon::Expanded, "Next match"))
                .child(IconButton::new("tbm-find-close", AppIcon::Close, "Close find")),
            cx,
        ),
        cell(
            "tbm-fold",
            18.,
            "The Output panel's head: hide is down, show (folded) is up",
            h_flex()
                .gap_1()
                .items_center()
                .child(IconButton::new("tbm-size", AppIcon::Maximize, "Maximize panel"))
                .child(IconButton::new("tbm-hide", AppIcon::Expanded, "Hide panel"))
                .child(IconButton::new("tbm-show", AppIcon::Up, "Show panel")),
            cx,
        ),
    ]
}

fn unavailable(cx: &App) -> Vec<AnyElement> {
    vec![cell(
        "tbm-off",
        26.,
        "Cancel while the connection cannot stop statements: off, its tooltip a title and lines",
        h_flex()
            .gap_2()
            .child(IconButton::labelled("tbm-cancel-off", AppIcon::Stop, "Cancel").disabled_because("unavailable").tooltip_lines(
                "Shop can't stop statements",
                [SharedString::from("Its connection has no way to cancel a running statement."), SharedString::from("Wait for it to finish, or close the tab.")],
            ))
            .child(IconButton::labelled("tbm-cancel-on", AppIcon::StopFile, "Cancel")),
        cx,
    )]
}

fn toolbar_buttons_more(_: &mut Window, cx: &mut App) -> AnyElement {
    let cx: &App = cx;
    v_flex()
        .id(TOOLBAR_BUTTONS_MORE.root)
        .w_full()
        .child(SectionHeader::new("tbm-working-header", "Working").meta("a spinner in place of the icon"))
        .child(line(working(cx)))
        .child(SectionHeader::new("tbm-outline-header", "Outline").meta("the labelled role"))
        .child(line(outlined(cx)))
        .child(SectionHeader::new("tbm-badge-header", "Badge").meta("news after the words"))
        .child(line(badges(cx)))
        .child(SectionHeader::new("tbm-toggle-header", "Toggles").meta("on and off"))
        .child(line(toggles(cx)))
        .child(SectionHeader::new("tbm-chevron-header", "Up and down").meta("find, panel fold"))
        .child(line(chevrons(cx)))
        .child(SectionHeader::new("tbm-off-header", "Off, with its reason").meta("a title and lines"))
        .child(line(unavailable(cx)))
        .test_support()
        .into_any_element()
}
