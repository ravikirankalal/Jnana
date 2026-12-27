//! Where the shell places the query connection pool (phase 5a;
//! [`jnana_connections::pool_ui`] draws it): the status bar's Connections
//! segment and its popover, the pin on a query tab, and what their links do.

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::{
    Anchor, AnyElement, App, Context, ElementId, WeakEntity, EntityId, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, anchored, deferred, div, rems,
};
use jnana_connections::pool_ui::{self, PopoverActions, TabInfo};
use uuid::Uuid;

use super::Workspace;

impl Workspace {
    /// Opens or closes the Connections popover of connection `id`.
    pub(super) fn toggle_pool_popover(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.pool_popover = if self.pool_popover == Some(id) { None } else { Some(id) };
        cx.notify();
    }

    /// Opens the Connections popover of connection `id` (the waiting
    /// panel's Show connections).
    pub(super) fn show_pool_popover(&mut self, id: Uuid, _window: &mut Window, cx: &mut Context<Self>) {
        self.pool_popover = Some(id);
        cx.notify();
    }

    /// Closes the Connections popover; whether one was open.
    pub(super) fn dismiss_pool_popover(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.pool_popover.take().is_some();
        if open {
            cx.notify();
        }
        open
    }

    /// The query tabs of connection `id`, in strip order, as the popover
    /// names them.
    fn pool_tab_infos(&self, id: Uuid, cx: &App) -> Vec<TabInfo> {
        let Some(conn) = self.conns.get(id) else { return Vec::new() };
        let mut tabs: Vec<TabInfo> = conn.all().map(|q| TabInfo { id: q.entity_id(), title: q.read(cx).title() }).collect();
        // Terminal tabs, for the popover's Terminals rows.
        tabs.extend(self.terminals_of(id).iter().map(|t| TabInfo { id: t.entity_id(), title: self.terminal_title_of(t, cx) }));
        tabs
    }

    /// The status bar's Connections segment of `id`, with its popover above
    /// it while open.
    pub(super) fn render_pool_segment(&self, id: Uuid, me: WeakEntity<Self>, cx: &App) -> Option<AnyElement> {
        let open = self.pool_popover == Some(id);
        let (showing, editing, dismissing) = (me.clone(), me.clone(), me.clone());
        // Open, the popover takes the keyboard from the tab (Esc closes it);
        // closed, the tab in front gets it back.
        let toggle = Rc::new(move |window: &mut Window, cx: &mut App| {
            _ = me.update(cx, |this, cx| {
                this.toggle_pool_popover(id, cx);
                if this.pool_popover.is_some() {
                    this.focus_handle.focus(window, cx);
                } else {
                    this.focus_front(window, cx);
                }
            });
        });
        let segment = pool_ui::segment(id, open, toggle, cx)?;
        let popover = open.then(|| {
            let actions = PopoverActions {
                show_tab: Rc::new(move |tab, window, cx| {
                    _ = showing.update(cx, |this, cx| {
                        this.pool_popover = None;
                        this.show_tab(tab, window, cx);
                    });
                }),
                edit_limit: Rc::new(move |window, cx| {
                    _ = editing.update(cx, |this, cx| {
                        this.pool_popover = None;
                        cx.notify();
                    });
                    crate::dialogs::edit_connection(id, crate::dialogs::EditSection::Connections, window, cx);
                }),
                dismiss: Rc::new(move |_, cx| {
                    _ = dismissing.update(cx, |this, cx| {
                        this.dismiss_pool_popover(cx);
                    });
                }),
            };
            pool_ui::popover(id, &self.pool_tab_infos(id, cx), actions, cx)
        });
        Some(
            div()
                .relative()
                .child(segment)
                .children(popover.map(|popover| {
                    // Opens upward from the segment's top-left corner, over
                    // the window.
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .child(deferred(anchored().anchor(Anchor::BottomLeft).child(div().pb_1().child(popover))).with_priority(1))
                }))
                .into_any_element(),
        )
    }

    /// The pin on query tab `tab` of connection `id`: ochre for a
    /// transaction, muted for session state; its tooltip says what pins it
    /// and what releases it.
    pub(super) fn render_tab_pin(&self, tab: EntityId, id: Uuid, cx: &App) -> Option<AnyElement> {
        let (pin, title, body) = pool_ui::tab_pin(tab, id, cx)?;
        let theme = cx.theme().clone();
        let label: SharedString = title.clone().into();
        let (title, body): (SharedString, SharedString) = (title.into(), body.into());
        Some(
            pool_ui::pin_glyph(&pin, &theme)
                .id(ElementId::Name(format!("tab-pin-{}", tab.as_u64()).into()))
                .test_support()
                .ml_1()
                .role(gpui_kit::Role::Image)
                .aria_label(label)
                .tooltip(move |window, cx| {
                    let (title, body) = (title.clone(), body.clone());
                    Tooltip::element(move |_, cx| {
                        v_flex()
                            .gap(rems(0.1333))
                            .child(div().font_weight(FontWeight::MEDIUM).child(title.clone()))
                            .child(div().text_xs().text_color(cx.theme().muted_foreground).child(body.clone()))
                    })
                    .build(window, cx)
                })
                .into_any_element(),
        )
    }
}
