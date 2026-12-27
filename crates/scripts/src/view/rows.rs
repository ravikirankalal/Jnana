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

/// What a folder row is called to a screen reader: "Folder exports, 3 items,
/// folded" (the count once its listing has been read).
fn folder_spoken(name: &str, count: Option<usize>, expanded: bool) -> SharedString {
    let state = if expanded { "open" } else { "folded" };
    match count {
        Some(1) => format!("Folder {name}, 1 item, {state}"),
        Some(n) => format!("Folder {name}, {n} items, {state}"),
        // A folder is listed when it is first opened: before that its items
        // are not known, and the row says so.
        None if expanded => format!("Folder {name}, {state}, items not read yet"),
        None => format!("Folder {name}, {state}, not opened yet"),
    }
    .into()
}

/// A row's line on a wrapper that names it for a screen reader and takes no
/// click (the shell keeps them).
fn spoken_line(id: &SharedString, spoken: SharedString, line: impl IntoElement) -> impl IntoElement {
    div().id(ElementId::Name(format!("scripts-row-label-{id}").into())).test_support().role(gpui_kit::Role::Label).aria_label(spoken).w_full().child(line)
}

/// The header row of a connection folder: its name with a fold chevron and
/// where it is; on hover, Refresh folder and "⋯" take the place of the
/// location.
fn render_root(view: &WeakEntity<ScriptsView>, entry: &TreeEntry, node: &Node, selected: bool, menu_open: bool, cx: &mut App) -> ListItem {
    let item = entry.item();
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
        IconButton::new(format!("scripts-refresh-{}", item.id), AppIcon::Refresh, "Refresh folder")
            .reveal_on_hover(group.clone())
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                _ = view.update(cx, |this, cx| this.refresh_folder(&path, cx));
            })
    };
    // The two buttons appear on hover (or, the ⋯, while its menu is open) in
    // a slot of their own at the row's end.
    let actions = h_flex().gap(rems(0.125)).child(refresh).child(more_button(view, &item.id, target.clone(), menu_open, group.clone()));
    // A group's line (board "connections-rows"): the folder at the left, the
    // location (already middle-ellipsized) after the name, the fold chevron
    // at the right edge.
    let line = GroupRow::new(format!("scripts-line-{}", item.id), item.label.clone()).selected(selected).folded(!entry.is_expanded()).meta([meta]).trailing(actions);
    let line = if jnana_root {
        line.tooltip(|window, cx| Tooltip::new("Jnana’s scripts for this connection").build(window, cx))
    } else {
        line
    };
    let count = view.upgrade().and_then(|v| match v.read(cx).listings.get(target.path()) {
        Some(Listing::Entries(entries)) => Some(entries.len()),
        _ => None,
    });
    let spoken = folder_spoken(&item.label, count, entry.is_expanded());
    ListRow::shell(ElementId::Name(format!("scripts-row-{}", item.id).into()), cx)
        .group(group)
        .map(|row| drop_target(row, view, target.path()))
        .child(spoken_line(&item.id, spoken, line))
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
    let (node, open, dirty, menu_open, quiet, count) = view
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
            // What a folder holds, once its listing has been read.
            let count = match &node {
                Some(Node::Folder { path }) => match v.listings.get(path) {
                    Some(Listing::Entries(entries)) => Some(entries.len()),
                    _ => None,
                },
                _ => None,
            };
            (node, open, dirty, v.menu_open.as_ref() == Some(&item.id), quiet, count)
        })
        .unwrap_or_default();
    if let Some(root @ Node::Root { .. }) = &node {
        return render_root(view, entry, root, selected, menu_open, cx);
    }
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    // One level is a mark column and its gap (board "connections-rows"): a
    // folder's items and sub-folders stand one level in from the folder.
    let depth = entry.depth() as u8;
    // A coloured mark opens as a tab with the same mark (board "panel-marks").
    // A table tab's header doesn't say when its table is a view.
    let (mark, error, target): (Option<ObjectMark>, bool, Option<Target>) = match &node {
        Some(Node::Folder { path }) => (None, false, Some(Target::Folder(path.clone()))),
        Some(Node::Script { path, header, .. }) => (
            Some(if header.is_some() { ObjectMark::table(ObjectKind::Table) } else { ObjectMark::file() }.front(selected)),
            false,
            Some(Target::Script { path: path.clone(), table: header.is_some() }),
        ),
        Some(Node::Note { error }) => (error.then(ObjectMark::failed), *error, None),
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
    // The fold chevron of a folder, or of a script that opens to its queries,
    // stands in the right-edge column (board "connections-rows"). A script's
    // chevron opens it to its queries; the row itself opens the file.
    let chevron = entry.is_folder().then(|| {
        div()
            .id(ElementId::Name(format!("scripts-caret-{}", item.id).into()))
            .flex_none()
            .w(rems(1.))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                Icon::new(if entry.is_expanded() { IconName::ChevronDown } else { IconName::ChevronRight })
                    .xsmall()
                    .text_color(muted),
            )
            .when_some(script_path.clone(), |this, path| {
                let view = view.clone();
                this.on_click(move |_: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    _ = view.update(cx, |this, cx| this.toggle_script(&path, cx));
                })
            })
    });
    // The mark in the 1 rem column at the left, whatever the row is.
    let kind_slot = match mark {
        Some(mark) => mark.into_any_element(),
        None => MarkColumn::new(div()).into_any_element(),
    };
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
    let more = target.map(|t| more_button(view, &item.id, t, menu_open, group.clone()));
    // A query's line number sits at its row's end; a script's location
    // follows its name as meta words.
    let query_line = meta.clone().filter(|_| query_at.is_some()).map(|line| div().flex_none().text_xs().text_color(muted).child(line));
    let location: Vec<SharedString> = meta.filter(|_| query_at.is_none()).into_iter().collect();
    // The "⋯" button has a slot of its own (it shows on hover, or while its
    // menu is open).
    let trailing = more.map(|more| div().flex_none().min_w(rems(1.25)).flex().items_center().justify_end().child(more));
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
    let tone = if error {
        Tone::Danger
    } else if is_note {
        Tone::Muted
    } else {
        Tone::Normal
    };
    // Unsaved, then open in a tab, as on the canvas.
    let dirty_dot = dirty.then(|| {
        jnana_ui::system::StatusDot::new(Tone::Normal).id(ElementId::Name(format!("scripts-dirty-{}", item.id).into())).label("Unsaved changes")
    });
    let open_dot = open.then(|| jnana_ui::system::StatusDot::accent().id(ElementId::Name(format!("scripts-open-{}", item.id).into())).label("Open in a tab"));
    // The right-edge column holds the row's fold chevron when it has one,
    // else its state dot (unsaved before open); a chevron leaves the dots
    // just before it.
    let (dots, edge): (Vec<AnyElement>, AnyElement) = match chevron {
        Some(chevron) => (dirty_dot.into_iter().chain(open_dot).map(|d| d.into_any_element()).collect(), chevron.into_any_element()),
        None => (Vec::new(), dirty_dot.or(open_dot).map(|d| d.into_any_element()).unwrap_or_else(|| div().into_any_element())),
    };
    let line: AnyElement = if folder_path.is_some() {
        // A folder or sub-folder: a group's line, with its count once the
        // folder has been read.
        let mut group_line = GroupRow::new(format!("scripts-line-{}", item.id), item.label.clone()).selected(selected).depth(depth).folded(!entry.is_expanded());
        if let Some(count) = count {
            group_line = group_line.count(count);
        }
        for dot in dots {
            group_line = group_line.trailing(dot);
        }
        if let Some(trailing) = trailing {
            group_line = group_line.trailing(trailing);
        }
        group_line.into_any_element()
    } else {
        let mut row_line = ListRow::new(format!("scripts-line-{}", item.id), item.label.clone()).selected(selected).depth(depth).leading(kind_slot).tone(tone).meta(location);
        if let Some((text, tip_line)) = tip.filter(|_| !quiet) {
            row_line = row_line.tooltip(move |window, cx| script_tooltip(text.clone(), tip_line.clone()).build(window, cx));
        }
        for dot in dots {
            row_line = row_line.trailing(dot);
        }
        if let Some(trailing) = trailing {
            row_line = row_line.trailing(trailing);
        }
        if let Some(query_line) = query_line {
            row_line = row_line.trailing(query_line);
        }
        row_line.trailing(MarkColumn::new(edge)).into_any_element()
    };
    // Folders say what they hold and whether they are open; a script says
    // its file name and the state its dots show.
    let spoken: SharedString = if folder_path.is_some() {
        folder_spoken(&item.label, count, entry.is_expanded())
    } else if script_path.is_some() {
        let state = [dirty.then_some("unsaved"), open.then_some("open in a tab")].into_iter().flatten().collect::<Vec<_>>().join(", ");
        if state.is_empty() { item.label.clone() } else { format!("{}, {state}", item.label).into() }
    } else {
        item.label.clone()
    };
    let line = spoken_line(&item.id, spoken, line);
    ListRow::shell(ElementId::Name(format!("scripts-row-{}", item.id).into()), cx)
        .group(group)
        .when_some(dragged, |row, dragged| row.on_drag(dragged, |d, _, _, cx| cx.new(|_| DragGhost(d.clone()))))
        .when_some(folder_path, |row, path| drop_target(row, view, &path))
        // A row whose menu is open lets go of it once the pointer leaves.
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
        .child(line)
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
                    .child(ObjectMark::table(ObjectKind::Table))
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
/// It shows while the row (`group`) is hovered, or while its menu is open.
fn more_button(view: &WeakEntity<ScriptsView>, id: &SharedString, target: Target, open: bool, group: SharedString) -> AnyElement {
    let menu_view = view.clone();
    let open_view = view.clone();
    let open_id = id.clone();
    IconButton::new(format!("scripts-more-{id}"), AppIcon::More, "More actions")
        .pressed(open)
        .reveal_on_hover(group)
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, window, cx| {
            target_menu(&menu_view, target.clone(), menu, window, cx)
        })
        .on_menu_open_change(move |open, window, cx| {
            jnana_ui::menu_open_tracker("the Scripts menu")(&open, window, cx);
            let id = open_id.clone();
            _ = open_view.update(cx, |this, cx| {
                this.menu_open = open.then_some(id);
                cx.notify();
            });
        })
        .into_any_element()
}

/// The commands for a connection folder, a subfolder or a script.
pub(super) fn target_menu(view: &WeakEntity<ScriptsView>, target: Target, menu: PopupMenu, window: &Window, cx: &App) -> PopupMenu {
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
        MenuRow::new("scripts-menu-trash", "Move to Trash")
            .danger()
            .on_click(move |_, window, cx| {
                _ = view.update(cx, |this, cx| this.trash(&path, window, cx));
            })
            .into_item(cx)
    };
    // F2 works while the tree has focus; the menu shows it as on the board.
    let rename = {
        let view = view.clone();
        let path = target.path().to_path_buf();
        MenuRow::new("scripts-menu-rename", "Rename")
            .keys("f2")
            .on_click(move |_, window, cx| {
                let path = path.clone();
                _ = view.update(cx, |this, cx| this.ask_name(NameAction::Rename(path), window, cx));
            })
            .into_item(cx)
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
