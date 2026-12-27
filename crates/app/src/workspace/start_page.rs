//! The first page over open tabs: "New connection…" picked in the palette
//! shows the start view in the documents' place, the Connections panel beside
//! it. A state of the window, never a tab and nothing saved: tabs, panels and
//! the panels' remembered views are left as they are, so Esc finds them as
//! before.
//!
//! It goes on Esc, on ⌘W, when a tab or connection is chosen or opened, and
//! when an agent's step brings its tab forward.
//!
//! Commands that act on the tab in front do nothing while the page covers it,
//! and say so: nothing runs, saves or changes in a tab the user can't see.
//!
//! Not here: the page itself (`jnana_connections::StartView`, which also shows
//! with no connection open).

use gpui_kit::{App, Context, FocusHandle, Focusable as _, Window};

use super::{ShellCommand, SidebarView, Workspace};

/// The page shown over open tabs.
#[derive(Clone)]
pub(super) struct StartPage {
    /// What had the keyboard before.
    focus: Option<FocusHandle>,
}

/// What the page says when a tab's command is asked for.
pub(super) const COVERED: &str = "The tab is behind the first page: press Esc to go back to it.";

/// Whether `command` acts on the tab (or connection) in front.
fn acts_on_the_tab(command: ShellCommand) -> bool {
    use ShellCommand as C;
    matches!(
        command,
        C::RunStatement
            | C::RunScript
            | C::FormatSql
            | C::ToggleWordWrap
            | C::Find
            | C::RenameTab
            | C::DuplicateTab
            | C::OpenAsQuery
            | C::ShowSchema
            | C::EditSchema
            | C::NewTable
            | C::CopySql
            | C::CloseOtherTabs
            | C::CloseConnection
            | C::MoveTabLeft
            | C::MoveTabRight
            | C::ToggleDetails
            | C::ChooseDetailsTable
            | C::ToggleOutput
            | C::MaximizeOutput
            | C::DockOutput
            | C::ToggleActivity
            | C::SaveScript
            | C::SaveScriptAs
            | C::SaveAll
            | C::RefreshSidebar
    )
}

impl Workspace {
    /// Whether the page covers open tabs.
    pub fn start_page_open(&self) -> bool {
        self.start_page.is_some() && self.conns.active_id().is_some()
    }

    /// Whether the start view is in sight at all.
    pub(super) fn start_view_showing(&self) -> bool {
        self.start_page.is_some() || self.conns.active_id().is_none()
    }

    /// "New connection…" from the palette.
    pub(super) fn show_start_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.start_page.is_none() {
            self.start_page = Some(StartPage { focus: window.focused(cx) });
        }
        self.connections_page.update(cx, |page, cx| page.refresh(cx));
        self.sync_start_view(window, cx);
        self.start_view.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// Something was chosen or came forward: the page goes.
    pub(super) fn leave_start_page(&mut self, cx: &mut Context<Self>) {
        if self.start_page.take().is_some() {
            cx.notify();
        }
    }

    /// Esc or ⌘W: back to the tab, the keyboard where it was.
    pub(crate) fn return_from_start_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.start_page.take() else { return };
        match page.focus {
            Some(focus) => focus.focus(window, cx),
            None => self.focus_front(window, cx),
        }
        cx.notify();
    }

    /// Whether `command` is answered by the page instead: said here.
    pub(super) fn covered(&mut self, command: ShellCommand, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.start_page_open() {
            return false;
        }
        match command {
            // Closes the page, never the tab behind it.
            ShellCommand::CloseTab | ShellCommand::ToggleSidebar => self.return_from_start_page(window, cx),
            c if acts_on_the_tab(c) => self.show_note(COVERED, window, cx),
            _ => return false,
        }
        true
    }

    /// The panel the window draws: Connections beside the page, whatever the
    /// tab behind has.
    pub(super) fn drawn_sidebar_view(&self, cx: &App) -> SidebarView {
        if self.start_page.is_some() { SidebarView::Connections } else { self.shown_sidebar_view(cx) }
    }

    pub(super) fn sidebar_drawn(&self) -> bool {
        self.show_sidebar || self.start_page.is_some()
    }

    /// Tells the start view and the Connections panel what they need each
    /// frame; the page takes its order afresh when it comes into sight.
    pub(super) fn sync_start_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let showing = self.start_view_showing();
        let open = self.open_connections();
        let appears = showing && !self.start_view_shown;
        self.start_view_shown = showing;
        self.start_view.update(cx, |view, cx| {
            view.set_open(open, cx);
            if appears {
                view.show(window, cx);
            }
        });
        self.connections_page.update(cx, |page, cx| page.beside_start_page(showing, cx));
    }
}
