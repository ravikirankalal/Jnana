//! The ⌘K palette (phase 5b): one box that finds every action, recent
//! query, file, table (of every open connection), open tab and saved
//! connection.
//!
//! - `index`: the items, the scopes and how they become rows (Recent view,
//!   Top hit and groups, one scope);
//! - `matcher`: fuzzy matching and the matched characters;
//! - `memory`: how often and how recently each item was picked, kept in
//!   `palette.txt` beside the preferences;
//! - `sources`: where the items come from (cached catalogs only; files are
//!   walked in the background);
//! - `commands`: the actions;
//! - `actions`: a row's actions (↵, ⌘↵, the actions panel) and what they do;
//! - `preview`: what the preview pane shows;
//! - `view`: the window content and its keys.

mod actions;
mod commands;
mod index;
mod matcher;
mod memory;
mod preview;
mod sources;
mod view;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, AppContext as _, ParentElement as _, Styled as _, WeakEntity, Window, rems};
use jnana_connections::ConnectionRegistry;
use jnana_ui::PaneLayout;
use jnana_ui::actions::key_binding;

pub use sources::{OpenConnection, OpenTabs};

use crate::workspace::Workspace;
use view::{
    CONTEXT, CloseActions, Confirm, ConfirmSecondary, CopyRow, NextScope, PaletteView, PrevScope, RemoveScope,
    SelectNext, SelectPrev, ShowRowHistory, ToggleActions,
};

/// Registers the palette's key bindings. Call once at startup. They live in
/// the palette's own key context, so ⌘↵ and ⌘K inside it outrank the
/// global Run statement and Command palette bindings, and the box's own
/// keys (↑↓, Tab, ⌫ at the start) reach them because a one-line input
/// passes those on.
pub fn init(cx: &mut App) {
    let context = Some(CONTEXT);
    cx.bind_keys([
        key_binding("up", Box::new(SelectPrev), context, cx),
        key_binding("down", Box::new(SelectNext), context, cx),
        key_binding("enter", Box::new(Confirm), context, cx),
        key_binding("secondary-enter", Box::new(ConfirmSecondary), context, cx),
        key_binding("tab", Box::new(NextScope), context, cx),
        key_binding("shift-tab", Box::new(PrevScope), context, cx),
        key_binding("backspace", Box::new(RemoveScope), context, cx),
        key_binding("secondary-k", Box::new(ToggleActions), context, cx),
        key_binding("escape", Box::new(CloseActions), context, cx),
        key_binding("secondary-c", Box::new(CopyRow), context, cx),
        key_binding(actions::SHOW_HISTORY_KEY, Box::new(ShowRowHistory), context, cx),
    ]);
}

/// Opens the palette over the window. `open` is the window's tabs; the
/// workspace passes them in because it calls this while it is being updated.
pub fn open_palette(workspace: WeakEntity<Workspace>, open: OpenTabs, window: &mut Window, cx: &mut App) {
    let registry = ConnectionRegistry::global(cx).read(cx);
    let front_name = open.active.and_then(|id| registry.profile(id).map(|p| p.display_name()));
    let dock = PaneLayout::global(cx).output_dock();
    let dark = cx.theme().is_dark();
    let commands = commands::all(front_name.as_deref(), dock, dark);
    let view = cx.new(|cx| PaletteView::new(workspace, open, commands, window, cx));
    // 960px, as drawn.
    let width = rems(64.).to_pixels(window.rem_size());
    let first = std::cell::Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            view.read(cx).focus_handle(cx).focus(window, cx);
        }
        dialog.w(width).p_0().close_button(false).child(view.clone())
    });
}
