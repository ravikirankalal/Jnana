//! Phase 24: the toolbar button audit. The icon buttons the screens built by
//! hand from the kit's `Button` (ghost, xsmall, an icon, sometimes a label,
//! sometimes hidden until the row is hovered) become one component,
//! `IconButton`, which takes meaning only: icon, label, pressed, tone,
//! tooltip, disabled and why, a menu, hover-reveal. One board: every state of
//! each role, then each in the place it is used.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. A button is ghost: no fill at rest, the kit's muted
//!   fill under the pointer, the accent fill pressed or selected, the danger
//!   colour on the icon (and the words) for what cannot be taken back,
//!   faint when disabled. The primary fill belongs to the one command that
//!   starts the work (Run file), as `IconButton::primary` already says.
//! - Type: 13 px words in a labelled button (the kit's), none in an
//!   icon-only one; its name lives in the tooltip and the accessibility tree.
//! - Layout: three hit targets only. 20 px square (icon-only, inside a row,
//!   an entry or a panel head), 24 px tall (labelled, and the table tab's
//!   bar buttons, so a toolbar mixing both lines up), 36 px square (the
//!   activity rail, with its 18 px icon). A header command stays the 26 px
//!   outline. Nothing in between.
//! - Principles: one bold idea, that where a button sits decides its size and
//!   a screen only says what it means (pressed, danger, disabled and why,
//!   revealed on hover); restraint elsewhere (text-only buttons, form
//!   buttons, link-looking buttons, the approval gate's Run and Deny, the
//!   palette's scope chips and the status bar's chips keep to their own
//!   components).
//!
//! Reviewed against the defaults it could fall into and revised: (1) a new
//! `ToolbarButton` beside `IconButton`: the labelled button is the same
//! command with its words shown, so it is a role of `IconButton`, as the bar
//! role is (library rule 7); (2) a `size` or `compact` argument for the
//! screens that wanted a smaller or larger one: the role decides, so a call
//! site cannot ask for 22 px; (3) a `hidden` flag for hover-reveal: the row
//! names its group and the button shows itself while that is hovered or while
//! it is pressed (its menu open), so a menu never closes under a vanished
//! button; (4) a selected look for the rail drawn by the screen: `pressed`
//! already is it.

use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, rems,
};
use jnana_ui::AppIcon;
use jnana_ui::system::{IconButton, SectionHeader, Tone};

use crate::{Board, EntryPoint};

/// Where each button is used. All exist today: the board changes what they
/// look like, never how they are reached.
const OPENS: &[EntryPoint] = &[
    EntryPoint { place: "the Database panel's rows: refresh on a connection row and the ⋯ on a table or view row (shown on hover, or while its menu is open)", opens: "the refresh, and the row's menu (same as right-click)", new: false },
    EntryPoint { place: "the Scripts panel: refresh in its head, the ⋯ on a script or folder row (shown on hover, or while its menu is open)", opens: "the Scripts menu (Move to Trash, Rename F2)", new: false },
    EntryPoint { place: "the Output panel's head (⋯, size, fold) and its bar (Raw, Export…, Copy, Copy all)", opens: "the Output panel's menu, the raw/grid switch, the export menu, the copy actions", new: false },
    EntryPoint { place: "the query tab's strip over the editor: Explain, Cancel, Run file (⌘⇧↵)", opens: "the Explain menu, cancelling a file run, running every statement", new: false },
    EntryPoint { place: "the query tab's find bar (⌘F): previous, next, close", opens: "the next or previous match; closes the bar", new: false },
    EntryPoint { place: "the table tab's filter row (Filter, Add condition, remove) and its Add row", opens: "the filter panel; a new row in the grid", new: false },
    EntryPoint { place: "the terminal tab: ⋯ on a block, Copy, Copy as…, Settings, Add, Reset, Close", opens: "the block's menu, copy actions, the settings sheet", new: false },
    EntryPoint { place: "the connection dialog and the New connection start page: Copy, Add jump host, Refresh, Close", opens: "the same actions as today", new: false },
    EntryPoint { place: "the activity rail (⌘B shows or hides what it opens; ⌃⌘1–9 switch connection)", opens: "the Connections, Database, Scripts and Agent panels", new: false },
];

pub const TOOLBAR_BUTTONS: Board = Board {
    id: "toolbar-buttons",
    phase: "24",
    title: "Toolbar buttons: one IconButton, three hit targets",
    note: "The toolbar button audit: the screens hand-built about 64 buttons from the kit's Button (272 Button::new sites outside the library, 41 icon-only and 23 icon-and-label of them, the rest words only or forms) and 12 already use IconButton (path_bar.rs:134, views_ui.rs:183, table_query/render.rs:34, :435, :449, output_ui.rs:272, :276, :283, docked.rs:137, table_tab.rs:91, :281, :288). IconButton gets two roles and four meanings, so those 64 can take it. \
           Roles: inline (20 px, ghost: icon-only inside a row, entry or panel head; it already was), labelled (new: 24 px tall, icon and words, ghost or primary), rail (new: 36 px square, 18 px icon), the 24 px bar and the 26 px header as before. Meanings on every role: pressed (selected or toggled), tone (danger on a Delete, success on Copied), disabled_because (faint, and the tooltip says why), shortcut in the tooltip, a menu with on_menu_open_change; and on the inline role reveal_on_hover(group). \
           Hover cannot be a still: the hover-reveal panel shows the button revealed, as it is drawn while its menu is open (pressed). \
           Sites by variant. Icon-only ghost, 20 px (inline, 36): explorer/inspector.rs:588, :598, :840, :852; explorer/lib.rs:1264; terminal/tab/settings_ui.rs:344, :435, :495; terminal/tab/view.rs:737, :1499, :1487; terminal/tab/view/agent.rs:296; app/workspace/path_bar.rs:192, :201 (toggle), :212 (toggle); app/workspace/connection.rs:255; query/find.rs:222, :231, :240; query/table_query/filter_panel.rs:246; query/tab/output_ui.rs:79, :113, :122; query/tab/names_ui.rs:283; query/tab/session_ui.rs:995, :1173, :1223; query/tab/statements_dialog.rs:223; query/tab/agent_ui.rs:271; query/grid/delegate.rs:206; connections/dialog/start.rs:299; connections/dialog/render.rs:132 (small, 26 px), :963, :1078, :1312; connections/start_view.rs:599; scripts/view/rows.rs:42. \
           Toggle or selected (7, inside the above and below): path_bar.rs:201, :212; terminal/tab/settings_ui.rs:231; query/tab/output_ui.rs:188 (Raw); table_query/render.rs:330 (Filter); rail.rs:25, :84. \
           Hover-reveal (5): explorer/lib.rs:1264 (refresh), :1469 (⋯ on a row), scripts/view/rows.rs:42, :328 (⋯), query/grid/delegate.rs:206 (column menu). \
           Menu (⋯, 9): explorer/lib.rs:1469, terminal/tab/view.rs:737, :1499, terminal/tab/view/agent.rs:296, query/tab/output_ui.rs:79, names_ui.rs:283, statements_dialog.rs:223, agent_ui.rs:271, scripts/view/rows.rs:328. \
           Labelled (23): explorer/inspector.rs:737; terminal/tab/settings_ui.rs:231, :296; terminal/tab/view.rs:1481 (Copied, success), :1487; app/workspace/tab_chrome.rs:105 (Explain with its menu), :156, :181 (Cancel file run), :192 (Run file, primary); app/palette/view/conns.rs:501; query/edit.rs:437; table_query/filter_panel.rs:296; table_query/render.rs:330, :484; query/tab/output_ui.rs:188, :217, :240 (Copied), :253, :442, :561; connections/dialog/start.rs:168, :175; connections/dialog/render.rs:1094. \
           Rail (3): app/workspace/rail.rs:25 (the closure behind Connections, Database, Scripts), :84 (Agent, its icon blue while an agent is connected). \
           Danger or toned (3): app/workspace/status_bar.rs:32 (the save-failed line, danger icon and words), output_ui.rs:240 and terminal/tab/view.rs:1481 (Copied, success). \
           Stays the screen's, on purpose (about 190 sites): form buttons (Save, Cancel, Connect, OK in dialogs and pages), link-looking text buttons with the primary colour (palette/view/conns.rs:159, rows.rs:107, merge.rs:682, table_query/render.rs:137, connections/dialog/render.rs:168, :455, settings_ui.rs:398: LinkButton's job), the approval gate's Run and Deny (terminal/tab/approval.rs:848, :914: the user's decision, with its own colours), the palette's scope chips (palette/view.rs:862), the table row-limit chip (table_query/render.rs:344), the connection chips in the header (header_ui.rs:735, :814) and the start page's two big buttons. \
           What shifts visibly (old to new). (1) Sizes: every icon-only button is 20 px, every labelled one 24 px tall, the rail 36 px. Old labelled buttons: xsmall (20 px) at inspector.rs:737, settings_ui.rs:231, :296, edit.rs:437, filter_panel.rs:296, table_query/render.rs:330, :484, output_ui.rs:442, dialog/render.rs:1094 grow to 24 px (4 px taller, their toolbars take 4 px more, or the line gives it); small (26 px) at tab_chrome.rs:105, :156, :181, :192, output_ui.rs:188, :217, :240, :253 shrink to 24 px (2 px shorter, now level with the 24 px bar buttons beside them). dialog/render.rs:132 (small, 26 px) shrinks to 20 px. (2) Ink: a labelled button's words and icon take the muted ink while at rest only where the screen set text_color(muted_foreground) by hand (table_query/render.rs:330, :484); under this board they take the kit's ghost ink like the others, so those two read a step stronger. (3) Tone: Copied (output_ui.rs:240, view.rs:1481) keeps its success colour through tone(Success) on icon and words, so no change; the save-failed button keeps its danger colour, now through tone(Danger) on the icon and words, no change. (4) Rail: its icon ink was the kit's ghost colour; it stays the kit's (tone Normal sets nothing on the rail), the blue connected Agent icon becomes tone(Agent). (5) Hover-reveal: the button is faint-hidden by opacity as today; a pressed button (its menu open) is always drawn, as today; no change. A keyboard focus on a hidden button is not drawn, as today (a known gap, not new). (6) Accessible names: the icon-only buttons that had no accessibility label (tooltip only, about 20 of the 36) now say their label, so the accessibility tree lists them by name. (7) Disabled: a disabled button now says why in its tooltip and accessible name (\"Add row, a view can't be edited\") where it had said nothing; the screens that disable one pass the reason or none. Not shifted: the 12 bar buttons, the header Release button, the text-only and form buttons. \
           Screens move only after the user approves this board.",
    entry_points: OPENS,
    size: (780., 1400.),
    root: "toolbar-buttons",
    render: toolbar_buttons,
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

fn icon_only(cx: &App) -> Vec<AnyElement> {
    vec![
        cell(
            "tb-inline",
            12.,
            "Icon-only, 20 px: at rest, pressed (a toggle), danger, disabled with its reason",
            h_flex()
                .gap_2()
                .child(IconButton::new("tb-in-rest", AppIcon::Copy, "Copy"))
                .child(IconButton::new("tb-in-pressed", AppIcon::WordWrap, "Wrap lines").pressed(true))
                .child(IconButton::new("tb-in-danger", AppIcon::Close, "Remove").tone(Tone::Danger))
                .child(IconButton::new("tb-in-off", AppIcon::Refresh, "Refresh").disabled_because("not connected")),
            cx,
        ),
        cell(
            "tb-menu",
            12.,
            "With a menu (⋯ on a row): at rest, and pressed while its menu is open",
            h_flex()
                .gap_2()
                .child(IconButton::new("tb-menu-rest", AppIcon::More, "More actions").dropdown_menu(|menu, _, _| menu.label("Open in a tab")))
                .child(IconButton::new("tb-menu-open", AppIcon::More, "More actions").pressed(true).dropdown_menu(|menu, _, _| menu.label("Open in a tab"))),
            cx,
        ),
        cell(
            "tb-reveal",
            19.,
            "Hover-reveal, shown revealed: the row's ⋯ and refresh appear while it is hovered or its menu is open",
            h_flex()
                .group("tb-reveal-row")
                .w_full()
                .gap_2()
                .px_2()
                .py_1()
                .rounded(cx.theme().radius)
                .bg(cx.theme().muted)
                .child(div().flex_1().child(Label::new("orders").id("tb-reveal-name")))
                .child(IconButton::new("tb-reveal-refresh", AppIcon::Refresh, "Refresh").reveal_on_hover("tb-reveal-row").pressed(true))
                .child(IconButton::new("tb-reveal-more", AppIcon::More, "More actions").reveal_on_hover("tb-reveal-row").pressed(true)),
            cx,
        ),
    ]
}

fn labelled(cx: &App) -> Vec<AnyElement> {
    vec![
        cell(
            "tb-labelled",
            24.,
            "Labelled, 24 px: at rest, pressed, danger, disabled with its reason",
            h_flex()
                .gap_2()
                .flex_wrap()
                .child(IconButton::labelled("tb-lb-rest", AppIcon::Copy, "Copy all"))
                .child(IconButton::labelled("tb-lb-pressed", AppIcon::RawText, "Raw").pressed(true))
                .child(IconButton::labelled("tb-lb-danger", AppIcon::Close, "Delete…").tone(Tone::Danger))
                .child(IconButton::labelled("tb-lb-off", AppIcon::Add, "Add row").disabled_because("a view can't be edited")),
            cx,
        ),
        cell(
            "tb-primary",
            24.,
            "The one command that starts the work is primary; Cancel beside it is quiet; Explain keeps its menu",
            h_flex()
                .gap_2()
                .child(IconButton::labelled("tb-pr-explain", AppIcon::Explain, "Explain").dropdown_menu(|menu, _, _| menu.label("Explain")))
                .child(IconButton::labelled("tb-pr-cancel", AppIcon::StopFile, "Cancel"))
                .child(IconButton::labelled("tb-pr-run", AppIcon::Run, "Run file").primary()),
            cx,
        ),
    ]
}

fn rail(cx: &App) -> Vec<AnyElement> {
    vec![cell(
        "tb-rail",
        12.,
        "Rail, 36 px with an 18 px icon: at rest, the shown view pressed, the Agent in the agent's tone",
        h_flex()
            .gap_1()
            .child(IconButton::in_rail("tb-rail-conns", AppIcon::Query, "Connections"))
            .child(IconButton::in_rail("tb-rail-db", AppIcon::Explain, "Database").pressed(true))
            .child(IconButton::in_rail("tb-rail-agent", AppIcon::Agent, "Agent").tone(Tone::Agent)),
        cx,
    )]
}

fn used(cx: &App) -> Vec<AnyElement> {
    let theme = cx.theme();
    vec![
        cell(
            "tb-used-bar",
            24.,
            "The Output panel's bar: a bar button, a labelled one and the ⋯ share one 24 px line",
            h_flex()
                .gap_2()
                .items_center()
                .child(IconButton::in_bar("tb-used-copy", AppIcon::Copy, "Copy"))
                .child(IconButton::labelled("tb-used-copyall", AppIcon::Copy, "Copy all"))
                .child(IconButton::new("tb-used-more", AppIcon::More, "More actions")),
            cx,
        ),
        cell(
            "tb-used-find",
            24.,
            "The find bar: previous, next, close (icon-only, 20 px)",
            h_flex()
                .gap_1()
                .items_center()
                .child(div().flex_1().text_sm().text_color(theme.muted_foreground).child(Label::new("3 of 12").id("tb-used-find-count")))
                .child(IconButton::new("tb-used-prev", AppIcon::Expanded, "Previous match"))
                .child(IconButton::new("tb-used-next", AppIcon::Expanded, "Next match"))
                .child(IconButton::new("tb-used-close", AppIcon::Close, "Close")),
            cx,
        ),
    ]
}

fn toolbar_buttons(_: &mut Window, cx: &mut App) -> AnyElement {
    let cx: &App = cx;
    v_flex()
        .id(TOOLBAR_BUTTONS.root)
        .w_full()
        .child(SectionHeader::new("tb-icon-header", "Icon-only").meta("20 px: states, a menu, hover-reveal"))
        .child(line(icon_only(cx)))
        .child(SectionHeader::new("tb-labelled-header", "Labelled").meta("24 px: icon and words"))
        .child(line(labelled(cx)))
        .child(SectionHeader::new("tb-rail-header", "Rail").meta("36 px square"))
        .child(line(rail(cx)))
        .child(SectionHeader::new("tb-used-header", "In the places they are used").meta("Output bar, find bar"))
        .child(line(used(cx)))
        .test_support()
        .into_any_element()
}
