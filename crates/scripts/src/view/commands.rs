//! What a script, folder or row does when it is used: Open, Rename and
//! Move to Trash (keys and menus), opening or closing a branch, Duplicate,
//! Remove from Jnana, and the name dialog that creates or renames.
//!
//! Not here: moving a script to another folder (`moving`), the menus and rows
//! that call these (`rows`), drawing the dialog's fields (the kit).

use super::*;

impl ScriptsView {
    pub(super) fn selected_node(&self, cx: &App) -> Option<Node> {
        let id = self.tree.read(cx).selected_item()?.id.clone();
        self.nodes.get(&id).cloned()
    }

    pub(super) fn target_of(node: &Node) -> Option<Target> {
        match node {
            Node::Root { folder, .. } => Some(Target::Root { path: folder.path().to_path_buf(), jnana: folder.is_jnana() }),
            Node::Folder { path } => Some(Target::Folder(path.clone())),
            Node::Script { path, header, .. } => Some(Target::Script { path: path.clone(), table: header.is_some() }),
            Node::Query { .. } | Node::Note { .. } => None,
        }
    }

    pub(super) fn open(&mut self, path: &Path, cx: &mut Context<Self>) {
        cx.emit(jnana_ui::intent::Intent::OpenFile { path: path.to_path_buf(), connection: None });
    }

    /// Opens the script at a query's line.
    pub(super) fn open_at(&mut self, path: &Path, line: usize, cx: &mut Context<Self>) {
        cx.emit(jnana_ui::intent::Intent::OpenFileAt { path: path.to_path_buf(), connection: None, line });
    }

    pub(super) fn on_open_script(&mut self, _: &OpenScript, _: &mut Window, cx: &mut Context<Self>) {
        match self.selected_node(cx) {
            Some(Node::Script { path, .. }) => self.open(&path, cx),
            Some(Node::Query { path, line, .. }) => self.open_at(&path, line, cx),
            Some(Node::Root { folder, .. }) => self.toggle(&root_id(folder.path()), cx),
            Some(Node::Folder { path }) => self.toggle(&folder_id(&path), cx),
            _ => {}
        }
    }

    pub(super) fn on_rename(&mut self, _: &RenameScript, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(target) = self.selected_node(cx).as_ref().and_then(Self::target_of)
            && can_rename(&target)
        {
            self.ask_name(NameAction::Rename(target.path().to_path_buf()), window, cx);
        }
    }

    pub(super) fn on_trash(&mut self, _: &TrashScript, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(target @ (Target::Folder(_) | Target::Script { .. })) = self.selected_node(cx).as_ref().and_then(Self::target_of) {
            self.trash(target.path(), window, cx);
        }
    }

    fn toggle(&mut self, id: &SharedString, cx: &mut Context<Self>) {
        let Some(conn) = self.connection else { return };
        // A folder never read shows closed: toggling it opens and reads it.
        if let Some(Node::Root { folder, .. }) = self.nodes.get(id)
            && !self.scripts.read(cx).may_read(folder.path())
        {
            let path = folder.path().to_path_buf();
            self.states.entry(conn).or_default().collapsed_roots.remove(&path);
            self.scripts.update(cx, |s, cx| s.use_folder(&path, cx));
            self.rebuild(cx);
            return;
        }
        let state = self.states.entry(conn).or_default();
        match self.nodes.get(id) {
            Some(Node::Root { folder, .. }) => {
                let p = folder.path().to_path_buf();
                if !state.collapsed_roots.remove(&p) {
                    state.collapsed_roots.insert(p);
                }
            }
            Some(Node::Folder { path }) => {
                if !state.expanded.remove(path) {
                    state.expanded.insert(path.clone());
                }
            }
            _ => return,
        }
        self.rebuild(cx);
    }

    /// Opens or closes a script's queries in the tree (its caret).
    pub(super) fn toggle_script(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(conn) = self.connection else { return };
        let state = self.states.entry(conn).or_default();
        if !state.expanded_scripts.remove(path) {
            state.expanded_scripts.insert(path.to_path_buf());
        }
        self.rebuild(cx);
    }

    pub(super) fn duplicate(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let copy = paths::duplicate_path(path, |p| p.exists());
        match std::fs::copy(path, &copy) {
            Ok(_) => {
                if let Some(dir) = copy.parent() {
                    self.refresh_folder(dir, cx);
                }
            }
            Err(e) => fail(window, cx, format!("Couldn’t duplicate {}: {}", file_name(path), jnana_ui::io_words(&e))),
        }
    }

    pub(super) fn trash(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let target = path.to_path_buf();
        let job = cx.background_spawn({
            let target = target.clone();
            // Between writes, so that one under way can't bring it back.
            async move { crate::autosave::removing(&target, || trash::delete(&target)) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            _ = this.update_in(cx, |this, window, cx| match result {
                Ok(()) => {
                    cx.emit(ScriptsViewEvent::Trashed(target.clone()));
                    if let Some(dir) = target.parent() {
                        this.refresh_folder(dir, cx);
                    }
                }
                Err(e) => fail(window, cx, format!("Couldn’t move {} to the Trash: {e}", file_name(&target))),
            });
        })
        .detach();
    }

    pub(super) fn remove_root(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(conn) = self.connection else { return };
        let path = path.to_path_buf();
        self.scripts.update(cx, |scripts, cx| scripts.remove_folder(conn, &path, cx));
    }

    /// The connection's folders, in the tree's order.
    pub(super) fn roots(&self, cx: &App) -> Vec<PathBuf> {
        let Some(conn) = self.connection else { return Vec::new() };
        self.scripts.read(cx).folders(conn).iter().map(|f| f.path().to_path_buf()).collect()
    }

    /// The dialog that names a new script or folder, or renames one.
    pub(super) fn ask_name(&mut self, action: NameAction, window: &mut Window, cx: &mut Context<Self>) {
        let (title, initial, ok): (SharedString, String, &'static str) = match &action {
            NameAction::NewScript(dir) => (
                "New script".into(),
                file_name(&paths::unique_script_path(dir, "Untitled", |p| p.exists())),
                "Create",
            ),
            NameAction::NewFolder(dir) | NameAction::NewFolderFor(dir, _) => {
                ("New folder".into(), file_name(&paths::new_folder_path(dir, |p| p.exists())), "Create")
            }
            NameAction::Rename(path) => (format!("Rename “{}”", file_name(path)).into(), file_name(path), "Rename"),
        };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(initial));
        input.update(cx, |input, cx| input.select_all(window, cx));
        let error: Rc<RefCell<Option<SharedString>>> = Rc::default();
        // Applies the typed name; `true` when done (the dialog closes), else
        // the dialog stays open with the reason. The button and Enter (the
        // dialog's Confirm, which the single-line input passes on) both come
        // here, never from inside an update of this view.
        let apply = {
            let this = cx.entity().downgrade();
            let input = input.clone();
            let error = error.clone();
            let action = action.clone();
            Rc::new(move |window: &mut Window, cx: &mut App| -> bool {
                let typed = input.read(cx).value().to_string();
                let result = this.update(cx, |this, cx| this.apply_name(&action, &typed, cx)).unwrap_or(Ok(()));
                match result {
                    Ok(()) => true,
                    Err(message) => {
                        *error.borrow_mut() = Some(message);
                        window.refresh();
                        false
                    }
                }
            })
        };
        let clear = error.clone();
        // A new name clears the last error.
        let subscription = cx.subscribe_in(&input, window, move |_, _, event: &InputEvent, window, _| {
            if matches!(event, InputEvent::Change) && clear.borrow_mut().take().is_some() {
                window.refresh();
            }
        });
        let first = std::cell::Cell::new(true);
        let width = rems(25.).to_pixels(window.rem_size());
        let subscription = Rc::new(subscription);
        window.open_dialog(cx, move |dialog, window, cx| {
            // The subscription lives as long as the dialog.
            let _keep = subscription.clone();
            if first.replace(false) {
                input.read(cx).focus_handle(cx).focus(window, cx);
            }
            let (apply, on_ok) = (apply.clone(), apply.clone());
            let message = error.borrow().clone();
            dialog
                .w(width)
                .title(title.clone())
                .on_ok(move |_, window, cx| on_ok(window, cx))
                .child(
                    v_flex()
                        .gap_2()
                        .child(Input::new(&input))
                        .when_some(message, |this, message| {
                            this.child(
                                div()
                                    .id("scripts-name-error")
                                    .test_support()
                                    .aria_label(message.clone())
                                    .text_xs()
                                    .text_color(cx.theme().danger)
                                    .child(message),
                            )
                        }),
                )
                .footer(jnana_ui::system::Answers::new(
                    DialogFooter::new()
                        .child(Button::new("scripts-name-cancel").label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                        .child(Button::new("scripts-name-ok").primary().label(ok).on_click(move |_, window, cx| {
                            if apply(window, cx) {
                                window.close_dialog(cx);
                            }
                        })),
                ))
        });
    }

    /// Creates or renames per `action`; `Err` is the message for the dialog.
    pub(super) fn apply_name(&mut self, action: &NameAction, typed: &str, cx: &mut Context<Self>) -> Result<(), SharedString> {
        let script = match action {
            NameAction::NewScript(_) => true,
            NameAction::Rename(path) => path.is_file(),
            NameAction::NewFolder(_) | NameAction::NewFolderFor(..) => false,
        };
        let name = if script { paths::script_file_name(typed) } else { paths::plain_name(typed) }
            .ok_or_else(|| SharedString::from("Enter a name without slashes."))?;
        let dir = match action {
            NameAction::NewScript(dir) | NameAction::NewFolder(dir) | NameAction::NewFolderFor(dir, _) => dir.clone(),
            NameAction::Rename(from) => {
                let to = crate::rename_entry(from, &name).map_err(SharedString::from)?;
                if to != *from {
                    // The renamed row stays selected; open tabs follow (the
                    // workspace), and every Scripts view shows the new name
                    // (`on_renamed`).
                    self.select = Some(to.clone());
                    cx.emit(ScriptsViewEvent::Renamed { from: from.clone(), to: to.clone() });
                    crate::note_renamed(from, &to, cx);
                }
                return Ok(());
            }
        };
        let to = dir.join(&name);
        if to.exists() {
            return Err(format!("“{name}” already exists in this folder.").into());
        }
        let result = match action {
            NameAction::NewFolder(_) | NameAction::NewFolderFor(..) => std::fs::create_dir_all(&to),
            _ => std::fs::create_dir_all(&dir)
                .and_then(|_| std::fs::OpenOptions::new().write(true).create_new(true).open(&to).map(|_| ())),
        };
        if let Err(e) = result {
            return Err(format!("Couldn’t create it: {}", jnana_ui::io_words(&e)).into());
        }
        self.scripts.update(cx, |s, cx| s.use_folder(&to, cx));
        if let Some(conn) = self.connection {
            let state = self.states.entry(conn).or_default();
            state.collapsed_roots.remove(&dir);
            if dir_is_subfolder(&dir, &self.scripts, conn, cx) {
                state.expanded.insert(dir.clone());
            }
        }
        match action {
            NameAction::NewScript(_) => {
                crate::watch::note_contents(&to, b"");
                cx.emit(jnana_ui::intent::Intent::OpenFile { path: to.clone(), connection: None });
            }
            NameAction::NewFolder(_) => {
                if let Some(conn) = self.connection {
                    self.states.entry(conn).or_default().expanded.insert(to.clone());
                }
            }
            // The picker lists it, picked: Move then puts the file there.
            NameAction::NewFolderFor(_, pick) => {
                pick.relist_and_pick(&self.roots(cx), &to);
            }
            // Done above.
            NameAction::Rename(_) => {}
        }
        self.refresh_folder(&dir, cx);
        Ok(())
    }
}
