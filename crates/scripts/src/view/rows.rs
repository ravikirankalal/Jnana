//! The rows of the tree and their menus: a connection folder's header row, a
//! folder, script, query or note row (open and unsaved marks, drag source and
//! drop target, tooltips), the "⋯" button and the menu of commands that the
//! button and the context menu share.
//!
//! Not here: the view around the tree (`render`), what the commands do
//! (`commands`, `moving`), building the items (`tree`).

use super::*;

/// The width of the row menus, as on the board (13.125rem = 210px at 16px).
const MENU_WIDTH: f32 = 13.125;

fn reveal_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Reveal in Finder"
    } else if cfg!(target_os = "windows") {
        "Show in Explorer"
    } else {
        "Open containing folder"
    }
}

/// The header row of a connection folder: its name with a fold chevron and
/// where it is; on hover, Refresh folder and "⋯" take the place of the
/// location.
fn render_root(view: &WeakEntity<ScriptsView>, entry: &TreeEntry, node: &Node, selected: bool, menu_open: bool, cx: &mut App) -> ListItem {
    let item = entry.item();
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let (meta, target) = match node {
        Node::Root { folder, meta } => {
            (meta.clone(), Target::Root { path: folder.path().to_path_buf(), jnana: folder.is_jnana() })
        }
        _ => (SharedString::default(), Target::Folder(PathBuf::new())),
    };
    let jnana_root = matches!(target, Target::Root { jnana: true, .. });
    let group = SharedString::from(format!("scripts-row-{}", item.id));
    let refresh = {
        let view = view.clone();
        let path = target.path().to_path_buf();
        Button::new(ElementId::Name(format!("scripts-refresh-{}", item.id).into()))
            .ghost()
            .xsmall()
            .icon(AppIcon::Refresh)
            .tooltip("Refresh folder")
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                _ = view.update(cx, |this, cx| this.refresh_folder(&path, cx));
            })
    };
    let actions = h_flex()
        .absolute()
        .top_0()
        .bottom_0()
        .right_0()
        .gap(rems(0.125))
        .when(!menu_open, |this| this.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.)))
        .child(refresh)
        .child(more_button(view, &item.id, target.clone(), menu_open));
    ListItem::new(ElementId::Name(format!("scripts-row-{}", item.id).into()))
        .selected(selected)
        .group(group.clone())
        .map(|row| drop_target(row, view, target.path()))
        .h(rems(1.625))
        .py_0()
        .pl(rems(0.5))
        .pr(rems(0.375))
        .rounded(theme.radius)
        .text_xs()
        .font_weight(gpui_kit::FontWeight::MEDIUM)
        .text_color(muted)
        .child(
            h_flex()
                .w_full()
                .h_full()
                .min_w_0()
                .gap_1()
                // The name keeps at most two thirds of the row and truncates;
                // the chevron follows it.
                .child(
                    div()
                        .id(ElementId::Name(format!("scripts-root-name-{}", item.id).into()))
                        .flex_none()
                        .max_w(relative(0.66))
                        .truncate()
                        .when(jnana_root, |this| {
                            this.tooltip(|window, cx| Tooltip::new("Jnana’s scripts for this connection").build(window, cx))
                        })
                        .child(item.label.clone()),
                )
                .child(
                    Icon::new(if entry.is_expanded() { IconName::ChevronDown } else { IconName::ChevronRight })
                        .xsmall()
                        .text_color(muted),
                )
                // The location takes the rest (already middle-ellipsized), and
                // the two buttons sit over it on hover, so they always fit.
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w(rems(2.75))
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_end()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_weight(gpui_kit::FontWeight::NORMAL)
                                .when(menu_open, |this| this.opacity(0.))
                                .group_hover(group, |s| s.opacity(0.))
                                .child(meta),
                        )
                        .child(actions),
                ),
        )
}

/// One row: a connection folder, a subfolder, a script, or a note.
pub(super) fn render_row(
    view: &WeakEntity<ScriptsView>,
    tree: &Entity<TreeState>,
    ix: usize,
    entry: &TreeEntry,
    selected: bool,
    cx: &mut App,
) -> ListItem {
    let item = entry.item();
    let (node, open, dirty, menu_open, quiet) = view
        .upgrade()
        .map(|v| {
            let v = v.read(cx);
            let node = v.nodes.get(&item.id).cloned();
            let path = match &node {
                Some(Node::Script { path, .. }) => Some(paths::normalize(path)),
                _ => None,
            };
            let open = path.as_ref().is_some_and(|p| v.open_files.contains(p));
            let dirty = path.as_ref().is_some_and(|p| v.dirty_files.contains(p));
            let quiet = v.menu_open.as_ref() == Some(&item.id) || v.context_menu_row.as_ref() == Some(&item.id);
            (node, open, dirty, v.menu_open.as_ref() == Some(&item.id), quiet)
        })
        .unwrap_or_default();
    if let Some(root @ Node::Root { .. }) = &node {
        return render_root(view, entry, root, selected, menu_open, cx);
    }
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let depth = entry.depth().saturating_sub(1) as f32;
    let (icon, error, target): (Option<AppIcon>, bool, Option<Target>) = match &node {
        Some(Node::Folder { path }) => (Some(AppIcon::Schema), false, Some(Target::Folder(path.clone()))),
        Some(Node::Script { path, header, .. }) => (
            Some(if header.is_some() { AppIcon::Table } else { AppIcon::Scripts }),
            false,
            Some(Target::Script { path: path.clone(), table: header.is_some() }),
        ),
        Some(Node::Note { error }) => (error.then_some(AppIcon::Error), *error, None),
        _ => (None, false, None),
    };
    let is_note = matches!(node, Some(Node::Note { .. }) | None);
    let script_path = match &node {
        Some(Node::Script { path, .. }) => Some(path.clone()),
        _ => None,
    };
    // A query under its script (Phase 12): opens the file at its line.
    let query_at = match &node {
        Some(Node::Query { path, line, .. }) => Some((path.clone(), *line)),
        _ => None,
    };
    let caret = div()
        .id(ElementId::Name(format!("scripts-caret-{}", item.id).into()))
        .flex_none()
        .w(rems(0.75))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .when(entry.is_folder(), |this| {
            this.child(
                Icon::new(if entry.is_expanded() { IconName::ChevronDown } else { IconName::ChevronRight })
                    .xsmall()
                    .text_color(muted),
            )
        })
        // A script's caret opens it to its queries; the row itself opens the file.
        .when_some(script_path.clone().filter(|_| entry.is_folder()), |this, path| {
            let view = view.clone();
            this.on_click(move |_: &ClickEvent, _, cx| {
                cx.stop_propagation();
                _ = view.update(cx, |this, cx| this.toggle_script(&path, cx));
            })
        });
    let kind_slot = div().flex_none().w(rems(0.875)).flex().items_center().justify_center().when_some(icon, |this, icon| {
        this.child(Icon::new(icon).small().text_color(if error { theme.danger } else { muted }))
    });
    // A table tab's script names its table and shows the header; any other
    // script, where it is.
    let tip: Option<(SharedString, Option<SharedString>)> = match &node {
        Some(Node::Script { header: Some(header), .. }) => {
            Some((format!("Table tab for {}", header.table).into(), Some(header.line().into())))
        }
        Some(Node::Script { path, .. }) => Some((paths::display_path(path).into(), None)),
        Some(Node::Query { sql, .. }) => Some((sql.clone(), None)),
        _ => None,
    };
    let meta = match &node {
        Some(Node::Script { meta, .. }) if !meta.is_empty() => Some(meta.clone()),
        Some(Node::Query { line, .. }) => Some(SharedString::from(line.to_string())),
        _ => None,
    };
    let group = SharedString::from(format!("scripts-row-{}", item.id));
    let more = target.map(|t| more_button(view, &item.id, t, menu_open));
    let query_line = meta.clone().filter(|_| query_at.is_some()).map(|line| div().flex_none().text_xs().text_color(muted).child(line));
    let trailing = more.map(|more| {
        div()
            .flex_none()
            .relative()
            .min_w(rems(1.25))
            .h_full()
            .flex()
            .items_center()
            .justify_end()
            .when_some(meta, |this, meta| {
                this.child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(muted)
                        .when(menu_open, |this| this.opacity(0.))
                        .group_hover(group.clone(), |s| s.opacity(0.))
                        .child(meta),
                )
            })
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .flex()
                    .items_center()
                    .when(!menu_open, |this| this.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.)))
                    .child(more),
            )
    });
    // Phase 23: a script (not a table tab's) drags onto a folder row to move
    // there; a folder row takes it.
    let dragged = match &node {
        Some(Node::Script { path, header: None, .. }) => Some(DraggedScript { path: path.clone(), name: item.label.clone() }),
        _ => None,
    };
    let folder_path = match &node {
        Some(Node::Folder { path }) => Some(path.clone()),
        _ => None,
    };
    let tree = tree.clone();
    let open_view = view.clone();
    ListItem::new(ElementId::Name(format!("scripts-row-{}", item.id).into()))
        .selected(selected)
        .group(group)
        .when_some(dragged, |row, dragged| row.on_drag(dragged, |d, _, _, cx| cx.new(|_| DragGhost(d.clone()))))
        .when_some(folder_path, |row, path| drop_target(row, view, &path))
        .h(rems(1.75))
        .py_0()
        .pl(rems(0.5 + depth * 0.875))
        .pr(rems(0.375))
        .rounded(theme.radius)
        .text_sm()
        .child(
            h_flex()
                .gap(rems(0.375))
                .w_full()
                .h_full()
                .min_w_0()
                .child(caret)
                .child(kind_slot)
                .child(
                    div()
                        .id(ElementId::Name(format!("scripts-label-{}", item.id).into()))
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .when(is_note, |this| this.text_xs().text_color(muted))
                        .when(error, |this| this.text_color(theme.danger))
                        .when_some(tip.filter(|_| !quiet), |this, (text, line)| {
                            this.tooltip(move |window, cx| script_tooltip(text.clone(), line.clone()).build(window, cx))
                        })
                        .when(quiet, |this| {
                            let view = view.clone();
                            let id = item.id.clone();
                            this.on_hover(move |hovered, _, cx| {
                                if !*hovered {
                                    _ = view.update(cx, |this, cx| {
                                        if this.context_menu_row.as_ref() == Some(&id) {
                                            this.context_menu_row = None;
                                            cx.notify();
                                        }
                                    });
                                }
                            })
                        })
                        .child(item.label.clone()),
                )
                // Unsaved, then open in a tab, as on the canvas.
                .when(dirty, |this| {
                    this.child(
                        div()
                            .id(ElementId::Name(format!("scripts-dirty-{}", item.id).into()))
                            .flex_none()
                            .size(rems(0.4375))
                            .rounded_full()
                            .bg(theme.foreground)
                            .tooltip(|window, cx| Tooltip::new("Unsaved changes").build(window, cx)),
                    )
                })
                .when(open, |this| {
                    this.child(
                        div()
                            .id(ElementId::Name(format!("scripts-open-{}", item.id).into()))
                            .flex_none()
                            .size_1p5()
                            .rounded_full()
                            .bg(theme.primary)
                            .tooltip(|window, cx| Tooltip::new("Open in a tab").build(window, cx)),
                    )
                })
                .children(trailing)
                .children(query_line),
        )
        .when_some(query_at, |this, (path, line)| {
            let tree = tree.clone();
            let open_view = open_view.clone();
            this.on_click(move |_: &ClickEvent, window, cx| {
                cx.stop_propagation();
                tree.update(cx, |tree, cx| {
                    tree.set_selected_index(Some(ix), cx);
                    tree.focus(window, cx);
                });
                _ = open_view.update(cx, |this, cx| this.open_at(&path, line, cx));
            })
        })
        .when_some(script_path, |this, path| {
            this.on_click(move |_: &ClickEvent, window, cx| {
                // A script opens on a click; the tree would only select it.
                cx.stop_propagation();
                tree.update(cx, |tree, cx| {
                    tree.set_selected_index(Some(ix), cx);
                    tree.focus(window, cx);
                });
                _ = open_view.update(cx, |this, cx| this.open(&path, cx));
            })
        })
}

/// A folder row (a connection folder or a subfolder) that takes a dragged
/// script: tinted while one is over it, and the script moves there on drop.
fn drop_target(row: ListItem, view: &WeakEntity<ScriptsView>, dir: &Path) -> ListItem {
    let (view, dir) = (view.clone(), dir.to_path_buf());
    row.drag_over::<DraggedScript>(|style, _, _, cx| style.bg(cx.theme().drop_target)).on_drop(move |d: &DraggedScript, window, cx| {
        let from = d.path.clone();
        _ = view.update(cx, |this, cx| this.drop_into(&from, &dir, window, cx));
    })
}

/// A script's tooltip: where it is; for a table tab's script, its table and
/// the header line that ties it to the table.
fn script_tooltip(text: SharedString, line: Option<SharedString>) -> Tooltip {
    let Some(line) = line else { return Tooltip::new(text) };
    Tooltip::element(move |_, cx| {
        let theme = cx.theme();
        v_flex()
            .gap_1()
            .text_xs()
            .child(
                h_flex()
                    .gap(rems(0.375))
                    .child(Icon::new(AppIcon::Table).xsmall().text_color(theme.muted_foreground))
                    .child(text.clone()),
            )
            .child(
                div()
                    .font_family(theme.mono_font_family.clone())
                    .text_color(theme.muted_foreground)
                    .whitespace_nowrap()
                    .child(line.clone()),
            )
    })
}

/// The "⋯" button of a row and its menu (the same as the context menu).
fn more_button(view: &WeakEntity<ScriptsView>, id: &SharedString, target: Target, open: bool) -> AnyElement {
    let menu_view = view.clone();
    let open_view = view.clone();
    let open_id = id.clone();
    Button::new(ElementId::Name(format!("scripts-more-{id}").into()))
        .ghost()
        .xsmall()
        .icon(AppIcon::More)
        .tooltip("More actions")
        .selected(open)
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, window, _| {
            target_menu(&menu_view, target.clone(), menu, window)
        })
        .on_open_change(move |open, window, cx| {
            jnana_ui::menu_open_tracker("the Scripts menu")(open, window, cx);
            let id = open_id.clone();
            let open = *open;
            _ = open_view.update(cx, |this, cx| {
                this.menu_open = open.then_some(id);
                cx.notify();
            });
        })
        .into_any_element()
}

/// The commands for a connection folder, a subfolder or a script.
pub(super) fn target_menu(view: &WeakEntity<ScriptsView>, target: Target, menu: PopupMenu, window: &Window) -> PopupMenu {
    let menu = menu.min_w(rems(MENU_WIDTH).to_pixels(window.rem_size())).max_w(rems(MENU_WIDTH).to_pixels(window.rem_size()));
    let item = |label: &'static str, f: fn(&mut ScriptsView, &Target, &mut Window, &mut Context<ScriptsView>)| {
        let view = view.clone();
        let target = target.clone();
        PopupMenuItem::new(label).on_click(move |_, window, cx| {
            _ = view.update(cx, |this, cx| f(this, &target, window, cx));
        })
    };
    let new_script = item("New script", |this, t, window, cx| this.ask_name(NameAction::NewScript(t.folder()), window, cx));
    let new_folder = item("New folder", |this, t, window, cx| this.ask_name(NameAction::NewFolder(t.folder()), window, cx));
    let reveal = {
        let path = target.path().to_path_buf();
        PopupMenuItem::new(reveal_label()).on_click(move |_, _, cx| cx.reveal_path(&path))
    };
    let trash = {
        let view = view.clone();
        let path = target.path().to_path_buf();
        PopupMenuItem::element(|_, cx| div().text_color(cx.theme().danger).child("Move to Trash"))
            .on_click(move |_, window, cx| {
                _ = view.update(cx, |this, cx| this.trash(&path, window, cx));
            })
    };
    // F2 works while the tree has focus; the menu shows it as on the board.
    let rename = {
        let view = view.clone();
        let path = target.path().to_path_buf();
        PopupMenuItem::element(|_, cx| {
            h_flex()
                .id("scripts-menu-rename")
                .test_support()
                .aria_label("Rename")
                .w_full()
                .justify_between()
                .gap_4()
                .child("Rename")
                .child(div().text_xs().text_color(cx.theme().muted_foreground).child("F2"))
        })
        .on_click(move |_, window, cx| {
            let path = path.clone();
            _ = view.update(cx, |this, cx| this.ask_name(NameAction::Rename(path), window, cx));
        })
    };
    match &target {
        Target::Root { jnana, .. } => {
            let menu = menu
                .item(new_script)
                .item(new_folder)
                .item(item("Refresh folder", |this, t, _, cx| this.refresh_folder(t.path(), cx)))
                .item(reveal);
            if *jnana {
                menu
            } else {
                // Unlists the folder; its files stay on disk.
                menu.separator()
                    .item(item("Remove from Jnana", |this, t, _, cx| this.remove_root(t.path(), cx)))
            }
        }
        Target::Folder(_) => menu
            .item(new_script)
            .item(new_folder)
            .item(item("Refresh folder", |this, t, _, cx| this.refresh_folder(t.path(), cx)))
            .separator()
            .item(rename)
            .item(reveal)
            .separator()
            .item(trash),
        Target::Script { table, .. } => menu
            .item(new_script)
            .item(new_folder)
            .separator()
            .when(!table, |menu| menu.item(rename))
            // Phase 23 (board q23-move-to): after Rename, no shortcut. A
            // table tab's script stays where its table's tab finds it.
            .when(!table, |menu| menu.item(item("Move to…", |this, t, window, cx| this.ask_move(t.path(), window, cx))))
            .item(item("Duplicate", |this, t, window, cx| this.duplicate(t.path(), window, cx)))
            .item(reveal)
            .separator()
            .item(trash),
    }
}
