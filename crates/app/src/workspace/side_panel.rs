//! The panel at the right edge: Table details, or what the tab in front
//! brings in its place, and whether it is open.
//!
//! Each content has its own width and open state (`jnana_ui::PaneLayout`):
//! Table details' are left alone while another content stands there. A tab's
//! own content starts closed. An Edit schema tab never has Table details, and
//! brings nothing yet.
//!
//! Not here: drawing the slot (path_bar.rs), its button (tab_chrome.rs),
//! Table details itself (`jnana_explorer::Inspector`) and how its state
//! follows each connection (panels_follow.rs).

use gpui_kit::{AnyView, App, Context, SharedString};
use jnana_ui::PaneLayout;

use super::Workspace;

/// What a tab brings for the panel.
#[allow(dead_code, reason = "no page offers one yet")]
pub(super) struct PagePanel {
    /// The panel button's name while the tab is in front.
    pub title: SharedString,
    pub view: AnyView,
}

/// What stands at the right edge for the tab in front.
pub(super) enum SidePanel {
    Details,
    /// The tab's own content in place of Table details; `None` while it has
    /// none: nothing stands there.
    Page(Option<PagePanel>),
}

impl Workspace {
    /// Whether the tab in front has no Table details. Nothing that asks for
    /// them does anything then, and nothing is kept for the next tab.
    pub(crate) fn details_unavailable(&self) -> bool {
        self.front_edit().is_some()
    }

    pub(super) fn side_panel(&self, _cx: &App) -> SidePanel {
        if self.details_unavailable() {
            // An Edit schema tab's "What runs" goes here.
            SidePanel::Page(None)
        } else {
            SidePanel::Details
        }
    }

    /// Whether there is a panel to open or close.
    pub(super) fn has_side_panel(&self, cx: &App) -> bool {
        !matches!(self.side_panel(cx), SidePanel::Page(None))
    }

    pub(super) fn side_panel_open(&self, cx: &App) -> bool {
        match self.side_panel(cx) {
            SidePanel::Details => self.show_inspector,
            SidePanel::Page(Some(_)) => PaneLayout::global(cx).is_page_panel_visible(),
            SidePanel::Page(None) => false,
        }
    }

    /// The panel button and ⌘I for a tab's own content; `false` when Table
    /// details are what stands there, which the caller handles.
    pub(super) fn toggle_page_panel(&mut self, cx: &mut Context<Self>) -> bool {
        match self.side_panel(cx) {
            SidePanel::Details => return false,
            SidePanel::Page(Some(_)) => {
                let open = !self.side_panel_open(cx);
                PaneLayout::update(cx, |layout| layout.set_page_panel_visible(open));
                cx.notify();
            }
            SidePanel::Page(None) => {}
        }
        true
    }
}
