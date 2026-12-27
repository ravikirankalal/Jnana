//! What the workspace answers for the menu bar and its shortcuts, registered
//! only while it can do something, so macOS greys the menu item otherwise
//! (phase 30, docs/PHASE30.md).
//!
//! Not here: the menus themselves (`menus.rs`), quitting and closing the
//! window (`leaving.rs`), what a query tab or a terminal handles itself.

use gpui_kit::{Context, Window, prelude::FluentBuilder as _};
use jnana_ui::actions::*;

use super::{ShellCommand, Workspace};

impl Workspace {
    /// The workspace root's menu handlers, added to `root` for this frame.
    pub(super) fn menu_handlers<E: gpui_kit::InteractiveElement + gpui_kit::IntoElement>(
        &self,
        root: E,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> E {
        let _ = window;
        let connected = self.conns.active_id().is_some();
        // Behind the first page a tab's commands are greyed: nothing runs or
        // saves in a tab the user can't see. ⌘W closes the page.
        let covered = self.start_page_open();
        let terminal = !covered && self.front_terminal().is_some();
        let schema = !covered && (self.front_schema().is_some() || self.front_edit().is_some());
        let query = !covered && !terminal && self.front_query().is_some();
        let scratch = query && self.front_query().is_some_and(|t| self.is_scratch_tab(&t));
        let renames = !covered && self.front_can_rename(cx);
        let (left, right) = if covered { (false, false) } else { self.front_tab_can_move() };
        let tabs = self.conns.active().map_or(0, |c| self.bar_tabs(c.id).len() + usize::from(c.scratch.is_some()));
        let connections = self.conns.tabs().len();
        macro_rules! command {
            ($root:expr, $when:expr, $action:ty, $command:ident) => {
                $root.when($when, |el| {
                    el.on_action(cx.listener(|this, _: &$action, window, cx| this.run_command(ShellCommand::$command, window, cx)))
                })
            };
        }
        let root = command!(root, connected, NewTab, NewTab);
        let root = command!(root, connected, NewTableTab, NewTableTab);
        let root = command!(root, connected, OpenScriptFile, OpenScriptFile);
        let root = command!(root, connected, AddFolder, AddFolder);
        let root = command!(root, connected && !covered, SaveAll, SaveAll);
        let root = command!(root, connected && !covered, CloseConnection, CloseConnection);
        let root = root.when(connected, |el| {
            el.on_action(cx.listener(|this, _: &jnana_terminal::OpenTerminal, window, cx| this.run_command(ShellCommand::NewTerminal, window, cx)))
        });
        let root = command!(root, connected && !covered, RefreshSidebar, RefreshSidebar);
        let root = command!(root, connected && !covered && self.has_side_panel(cx), ToggleDetails, ToggleDetails);
        let root = command!(root, connected && !covered && !self.details_unavailable(), ChooseDetailsTable, ChooseDetailsTable);
        let root = command!(root, query, ToggleActivity, ToggleActivity);
        // The switcher lists saved connections: it is a way in with none open.
        let root = command!(root, true, OpenSwitcher, OpenSwitcher);
        // With no connection these two views say how to get one (and the
        // rail's buttons dispatch them).
        let root = command!(root, true, ShowDatabaseView, ShowDatabaseView);
        let root = command!(root, true, ShowScriptsView, ShowScriptsView);
        let root = command!(root, connected, ShowAgentActivity, ShowAgentActivity);
        // ⌘T on the connection in front; with none, it has a note to show.
        let root = command!(root, connected, ReopenClosedTab, ReopenClosedTab);
        let root = command!(root, query, SaveScript, SaveScript);
        let root = command!(root, query && !scratch, SaveScriptAs, SaveScriptAs);
        let root = command!(root, query || terminal || schema || covered, CloseTab, CloseTab);
        let root = command!(root, renames, RenameTab, RenameTab);
        let root = command!(root, query, ToggleOutput, ToggleOutput);
        let root = command!(root, query, MaximizeOutput, MaximizeOutput);
        let root = command!(root, query, DockOutput, DockOutput);
        let root = command!(root, query, ToggleWordWrap, ToggleWordWrap);
        let root = command!(root, tabs > 1, PrevQueryTab, PrevQueryTab);
        let root = command!(root, tabs > 1, NextQueryTab, NextQueryTab);
        let root = command!(root, left, MoveTabLeft, MoveTabLeft);
        let root = command!(root, right, MoveTabRight, MoveTabRight);
        let root = command!(root, connections > 1, PrevConnectionTab, PrevConnectionTab);
        let root = command!(root, connections > 1, NextConnectionTab, NextConnectionTab);
        let root = command!(root, self.can_navigate(false, cx), NavigateBack, NavigateBack);
        let root = command!(root, self.can_navigate(true, cx), NavigateForward, NavigateForward);
        let root = command!(root, true, CheckForUpdates, CheckForUpdates);
        let root = command!(root, true, ReportProblem, ReportProblem);
        root.on_action(cx.listener(|_, _: &ShowAbout, window, cx| crate::preferences::open_about(window, cx)))
            .on_action(cx.listener(|_, _: &ShowShortcuts, window, cx| crate::preferences::open_preferences(window, cx)))
            .on_action(cx.listener(|_, _: &Minimize, window, _| window.minimize_window()))
            .on_action(cx.listener(|_, _: &Zoom, window, _| window.zoom_window()))
            .on_action(cx.listener(|_, _: &ToggleFullScreen, window, _| window.toggle_fullscreen()))
    }
}
