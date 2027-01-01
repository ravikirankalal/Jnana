//! The Scripts view's own screen: the PanelBar header, the empty and
//! no-match messages, and the tree with its key context, actions and context
//! menu.
//!
//! Not here: the rows and their menus (`rows`), the tree's items (`tree`), what
//! the commands do (`commands`).

use super::rows::{render_row, target_menu};
use super::*;

impl ScriptsView {
    // ---------------------------------------------------------------------
    // Rendering
    // ---------------------------------------------------------------------

    /// Phase 21b: the PanelBar row: "Scripts", then Filter, Add folder…,
    /// Refresh. The connection header above names the connection.
    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let has_conn = self.connection.is_some();
        let mut bar = jnana_ui::PanelBar::new("scripts", "Scripts", &self.panel_filter).filters("scripts").filter_disabled(!has_conn);
        if has_conn {
            bar = bar
                .action(
                    jnana_ui::bar_icon_button("scripts-add-folder", AppIcon::Add)
                        .accessibility_label("Add folder…")
                        .tooltip("Add folder…")
                        .on_click(cx.listener(|this, _, window, cx| this.add_folder(window, cx))),
                )
                // While it reads, the library's button: a spinner in the
                // same square, taking no press.
                .action(if self.refreshing {
                    IconButton::in_bar("scripts-refresh", AppIcon::Refresh, "Refresh").loading(true).into_any_element()
                } else {
                    jnana_ui::bar_icon_button("scripts-refresh", AppIcon::Refresh)
                        .accessibility_label("Refresh")
                        .tooltip_with_action("Refresh", &jnana_ui::actions::RefreshSidebar, None)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.use_shown_folders(cx);
                            this.refresh(cx);
                        }))
                        .into_any_element()
                });
        }
        bar
    }

    fn render_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let message = |text: SharedString| div().px_2().py_2().text_sm().text_color(muted).child(text);
        if self.connection.is_none() {
            let text = "Open a connection to see its scripts";
            return message(text.into())
                .id("scripts-no-connection")
                .test_support()
                .aria_label(text)
                .into_any_element();
        }
        if !self.query.is_empty() && self.shown == 0 {
            let typed = self.filter.read(cx).value().trim().to_string();
            return message(format!("No scripts match “{typed}”").into()).into_any_element();
        }
        let weak = cx.weak_entity();
        let menu_weak = weak.clone();
        let tree = self.tree.clone();
        // Edit › Copy (the menu bar): the selected script's or folder's name.
        let selected_name = self
            .selected_path(cx)
            .and_then(|path| path.file_name().map(|name| name.to_string_lossy().into_owned()));
        v_flex()
            .size_full()
            .when_some(self.note.clone(), |this, note| {
                // The front table tab has no script yet.
                this.child(
                    div()
                        .id("scripts-no-file-note")
                        .test_support()
                        .aria_label(note.clone())
                        .flex_none()
                        .px_2()
                        .pt_1()
                        .pb_2()
                        .text_xs()
                        .text_color(muted)
                        .child(note),
                )
            })
            .child(
                div()
                    .key_context(SCRIPTS_TREE_CONTEXT)
                    .when_some(selected_name, |el, name| {
                        el.on_action(move |_: &gpui_kit::component::input::Copy, _, cx| {
                            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(name.clone()))
                        })
                    })
                    .flex_1()
                    .min_h_0()
                    .on_action(cx.listener(Self::on_open_script))
                    .on_action(cx.listener(Self::on_rename))
                    .on_action(cx.listener(Self::on_trash))
                    // ⇧F10: the selected row's menu.
                    .on_action({
                        let anchor = self.menu_anchor.clone();
                        move |_: &jnana_ui::actions::OpenContextMenu, window, cx| {
                            anchor.open_menu(window, cx);
                        }
                    })
                    .child(
                        Tree::new(&self.tree, {
                            let anchor = self.menu_anchor.clone();
                            move |ix, entry, selected, _, cx| anchor.mark(render_row(&weak, &tree, ix, entry, selected, cx), selected)
                        })
                            .context_menu(move |_, entry, menu, window, cx| {
                                let Some(view) = menu_weak.upgrade() else { return menu };
                                let id = entry.item().id.clone();
                                let node = view.read(cx).nodes.get(&id).cloned();
                                // The row's tooltip gives way to its menu.
                                view.update(cx, |this, cx| {
                                    this.context_menu_row = Some(id);
                                    cx.notify();
                                });
                                match node.as_ref().and_then(ScriptsView::target_of) {
                                    Some(target) => target_menu(&menu_weak, target, menu, window, cx),
                                    None => menu,
                                }
                            })
                            .size_full(),
                    ),
            )
            .into_any_element()
    }
}

impl Render for ScriptsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let header = self.render_header(cx).into_any_element();
        // The selected row records its place again, if it is drawn.
        self.menu_anchor.clear();
        let body = self.render_body(cx);
        let theme = cx.theme();
        v_flex()
            .size_full()
            .min_h_0()
            .bg(theme.sidebar)
            .text_color(theme.sidebar_foreground)
            // ⌘F in the tree (ScriptsTree) opens the filter.
            .on_action(cx.listener(|this, _: &jnana_ui::actions::FocusPanelFilter, window, cx| {
                if this.connection.is_some() {
                    this.focus_filter(window, cx);
                }
            }))
            .child(header)
            // 0.5 + a row's 0.5 inset: the marks' column starts 1 rem in.
            .child(div().flex_1().min_h_0().pt(rems(0.375)).px(rems(0.5)).child(body))
    }
}
