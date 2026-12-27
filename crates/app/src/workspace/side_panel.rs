//! The panel at the right edge: Table details, or what the tab in front
//! brings in its place (an Edit schema tab's "What runs"), whether it is
//! open, and its head.
//!
//! Each content has its own width and open state (`jnana_ui::PaneLayout`):
//! Table details' are left alone while another content stands there. "What
//! runs" starts closed; an opening by Jnana (`EditSchemaEvent::ShowRuns`)
//! is kept for that tab until it is closed, never saved as the user's choice.
//! An Edit schema tab never has Table details.
//!
//! Not here: drawing the slot (path_bar.rs), its button (tab_chrome.rs),
//! Table details itself (`jnana_explorer::Inspector`) and how its state
//! follows each connection (panels_follow.rs), the statements and the foot
//! (`jnana_schema`).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, AnyView, App, Context, Entity, EntityId, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, Window, div,
};
use jnana_schema::EditSchemaTab;
use jnana_ui::system::Band;
use jnana_ui::{AppIcon, IconButton, PaneLayout};

use super::Workspace;

/// What a tab brings for the panel.
pub(super) struct PagePanel {
    /// The panel's name: its head's title, and the button's, the menu's and
    /// the palette's while the tab is in front.
    pub title: SharedString,
    pub view: AnyView,
    pub tab: Entity<EditSchemaTab>,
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

    pub(super) fn side_panel(&self, cx: &App) -> SidePanel {
        let Some(tab) = self.front_edit() else { return SidePanel::Details };
        let page = tab.read(cx).panel();
        SidePanel::Page(page.map(|(title, view)| PagePanel { title, view, tab }))
    }

    /// The name of the front tab's own panel, when it has one.
    pub(crate) fn page_panel_title(&self, cx: &App) -> Option<SharedString> {
        match self.side_panel(cx) {
            SidePanel::Page(page) => page.map(|page| page.title),
            SidePanel::Details => None,
        }
    }

    /// Whether there is a panel to open or close.
    pub(super) fn has_side_panel(&self, cx: &App) -> bool {
        !matches!(self.side_panel(cx), SidePanel::Page(None))
    }

    fn page_panel_shown(&self, tab: EntityId, cx: &App) -> bool {
        self.page_opened.contains(&tab) || PaneLayout::global(cx).is_page_panel_visible()
    }

    pub(super) fn side_panel_open(&self, cx: &App) -> bool {
        match self.side_panel(cx) {
            SidePanel::Details => self.show_inspector,
            SidePanel::Page(Some(page)) => self.page_panel_shown(page.tab.entity_id(), cx),
            SidePanel::Page(None) => false,
        }
    }

    /// The panel button, ⌘I and the head's Close for a tab's own content;
    /// `false` when Table details are what stands there, which the caller
    /// handles. Closing gives the keyboard back to the page.
    pub(super) fn toggle_page_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.side_panel(cx) {
            SidePanel::Details => return false,
            SidePanel::Page(Some(page)) => {
                let id = page.tab.entity_id();
                let open = !self.page_panel_shown(id, cx);
                self.page_opened.remove(&id);
                PaneLayout::update(cx, |layout| layout.set_page_panel_visible(open));
                self.sync_page_panel(cx);
                if !open {
                    self.focus_front(window, cx);
                }
                cx.notify();
            }
            SidePanel::Page(None) => {}
        }
        true
    }

    /// Jnana opens `tab`'s panel (Review SQL, ⌘↵, a run or a failure). One
    /// behind another shows it when it comes forward. The keyboard stays.
    pub(super) fn open_page_panel(&mut self, tab: EntityId, cx: &mut Context<Self>) {
        self.page_opened.insert(tab);
        self.sync_page_panel(cx);
        cx.notify();
    }

    /// Tells each page whether its statements are in sight, which is what ⌘↵
    /// goes by. A tab behind is told they are not, so that one which comes
    /// forward untold shows them before it sends anything.
    pub(super) fn sync_page_panel(&mut self, cx: &mut Context<Self>) {
        let front = self.front_edit();
        for tab in self.edit_tabs() {
            let shown = front.as_ref() == Some(&tab) && self.page_panel_shown(tab.entity_id(), cx);
            tab.update(cx, |tab, cx| tab.set_panel_shown(shown, cx));
        }
    }

    /// Keeps the share of an Edit schema tab's lower part for the next start;
    /// written only when it changed.
    pub(super) fn save_split(&self, cx: &mut Context<Self>) {
        let share = self.split_share.share();
        PaneLayout::update(cx, |layout| layout.set_draft_split(share));
    }

    /// The panel of a tab's own content: Table details' make, with the head's
    /// title, count, Copy SQL and Close over the page's view.
    pub(super) fn render_page_panel(&self, page: PagePanel, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let (statements, can_copy) = {
            let tab = page.tab.read(cx);
            (tab.statements(), tab.can_copy_sql())
        };
        let count = match statements {
            1 => "1 statement".to_string(),
            n => format!("{n} statements"),
        };
        let close = format!("Close {}", page.title);
        let copy = IconButton::new("page-panel-copy", AppIcon::Copy, "Copy SQL").on_click({
            let tab = page.tab.clone();
            move |_, _, cx| tab.update(cx, |tab, cx| tab.copy_sql(cx))
        });
        let copy = if can_copy { copy } else { copy.disabled_because("nothing to copy") };
        let head = Band::header("page-panel-header")
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .child(div().text_sm().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(page.title.clone()))
                    .child(div().text_xs().text_color(muted).child(count)),
            )
            .child(h_flex().flex_none().child(copy).child(
                IconButton::new("page-panel-close", AppIcon::Close, close)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_page_panel(window, cx);
                    })),
            ));
        v_flex()
            .id("page-panel")
            .test_support()
            .size_full()
            .child(head)
            .child(div().flex_1().min_h_0().child(page.view))
            .into_any_element()
    }
}
