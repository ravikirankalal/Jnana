//! Moving a script to another folder: the Move to… picker (its state and the
//! folders it lists), dragging a script onto a folder row, and the move
//! itself, which works as Rename does across folders.
//!
//! Not here: the name dialog the picker's New folder… opens (`commands`),
//! drawing the drop target on a row (`rows`).

use super::*;

/// The Move to… picker's state (board q23-move-to): the file, the folders
/// it can go to, and the one picked.
pub(super) struct MovePick {
    from: PathBuf,
    /// The connection's folders, each followed by its subfolders, with
    /// their depth (0: a connection folder).
    folders: RefCell<Vec<(PathBuf, usize)>>,
    picked: std::cell::Cell<Option<usize>>,
}

/// Folders listed in the picker at most (a huge folder tree still opens).
const MAX_PICKER_FOLDERS: usize = 500;

impl MovePick {
    fn new(from: &Path, roots: &[PathBuf]) -> Self {
        Self { from: from.to_path_buf(), folders: RefCell::new(folder_choices(roots)), picked: std::cell::Cell::new(None) }
    }

    /// Lists the folders again and picks `dir` (a folder just made).
    pub(super) fn relist_and_pick(&self, roots: &[PathBuf], dir: &Path) {
        let folders = folder_choices(roots);
        self.picked.set(folders.iter().position(|(p, _)| p == dir));
        *self.folders.borrow_mut() = folders;
    }

    /// The file's own folder: shown as current, never picked.
    fn is_current(&self, dir: &Path) -> bool {
        self.from.parent().is_some_and(|p| paths::same_path(p, dir))
    }

    fn rows(&self) -> Vec<FolderRow> {
        self.folders
            .borrow()
            .iter()
            .map(|(path, depth)| FolderRow { name: file_name(path).into(), depth: *depth, current: self.is_current(path) })
            .collect()
    }

    fn picked_dir(&self) -> Option<PathBuf> {
        let ix = self.picked.get()?;
        self.folders.borrow().get(ix).map(|(p, _)| p.clone())
    }

    /// Where New folder… makes the folder: in the picked one, else in the
    /// file's connection folder.
    fn new_folder_parent(&self, roots: &[PathBuf]) -> PathBuf {
        self.picked_dir()
            .or_else(|| roots.iter().find(|r| self.from.starts_with(r)).cloned())
            .or_else(|| roots.first().cloned())
            .unwrap_or_else(|| self.from.parent().map(Path::to_path_buf).unwrap_or_default())
    }
}

/// Each of `roots`, then its subfolders depth first by name (hidden ones
/// left out), with their depth; at most [`MAX_PICKER_FOLDERS`].
pub(super) fn folder_choices(roots: &[PathBuf]) -> Vec<(PathBuf, usize)> {
    fn walk(dir: &Path, depth: usize, out: &mut Vec<(PathBuf, usize)>) {
        if out.len() >= MAX_PICKER_FOLDERS {
            return;
        }
        out.push((dir.to_path_buf(), depth));
        let Ok(read) = std::fs::read_dir(dir) else { return };
        let mut subs: Vec<PathBuf> = read
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
            .map(|e| e.path())
            .collect();
        subs.sort_by_key(|p| file_name(p).to_lowercase());
        for sub in subs {
            walk(&sub, depth + 1, out);
        }
    }
    let mut out = Vec::new();
    for root in roots {
        walk(root, 0, &mut out);
    }
    out
}

/// A script dragged in the tree, onto a folder to move it there (phase 23).
#[derive(Clone)]
pub(super) struct DraggedScript {
    pub(super) path: PathBuf,
    pub(super) name: SharedString,
}

/// The ghost under the pointer while a script is dragged (as Connections').
pub(super) struct DragGhost(pub(super) DraggedScript);

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        h_flex()
            .gap_1p5()
            .px_2()
            .py_1()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .shadow_md()
            .text_sm()
            .text_color(theme.popover_foreground)
            .child(Icon::new(AppIcon::Scripts).small().text_color(theme.muted_foreground))
            .child(self.0.name.clone())
    }
}

impl ScriptsView {
    /// Move to… (board q23-move-to): the kit's dialog with the folder
    /// picker; the file's own folder shows as current; Move stays off until
    /// a folder is picked; New folder… makes one and picks it.
    pub(super) fn ask_move(&mut self, from: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let roots = self.roots(cx);
        if roots.is_empty() {
            return;
        }
        let pick = Rc::new(MovePick::new(from, &roots));
        let view = cx.entity().downgrade();
        let body = {
            let (pick, view) = (pick.clone(), view.clone());
            move |_: &mut Window, _: &mut App| {
                let on_pick = {
                    let pick = pick.clone();
                    move |ix: usize, window: &mut Window, _: &mut App| {
                        pick.picked.set(Some(ix));
                        window.refresh();
                    }
                };
                let on_new_folder = {
                    let (pick, view) = (pick.clone(), view.clone());
                    move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                        let pick = pick.clone();
                        _ = view.update(cx, |this, cx| {
                            let parent = pick.new_folder_parent(&this.roots(cx));
                            this.ask_name(NameAction::NewFolderFor(parent, pick), window, cx);
                        });
                    }
                };
                let picker = FolderPicker::new(pick.rows()).picked(pick.picked.get()).on_pick(on_pick).on_new_folder(on_new_folder);
                (picker, pick.picked_dir().is_some())
            }
        };
        let on_ok = move |window: &mut Window, cx: &mut App| -> bool {
            let Some(dir) = pick.picked_dir() else { return false };
            let from = pick.from.clone();
            match view.update(cx, |this, cx| this.move_into(&from, &dir, cx)) {
                Ok(Ok(_)) => true,
                Ok(Err(message)) => {
                    fail(window, cx, message);
                    false
                }
                Err(_) => true,
            }
        };
        open_folder_picker(format!("Move “{}” to…", file_name(from)), "Move", window, cx, body, on_ok);
    }

    /// Moves the script at `from` into `dir`, as Rename does across
    /// folders: open tabs follow (the workspace), every Scripts view shows
    /// it in its new folder, selected. `Err` is the message the user reads.
    fn move_into(&mut self, from: &Path, dir: &Path, cx: &mut Context<Self>) -> Result<PathBuf, String> {
        let to = crate::move_script(from, dir)?;
        if let Some(conn) = self.connection
            && dir_is_subfolder(dir, &self.scripts, conn, cx)
        {
            self.states.entry(conn).or_default().expanded.insert(dir.to_path_buf());
        }
        self.select = Some(to.clone());
        cx.emit(ScriptsViewEvent::Renamed { from: from.to_path_buf(), to: to.clone() });
        crate::note_renamed(from, &to, cx);
        Ok(to)
    }

    /// A script dropped on a folder row: moved there, without the picker.
    /// Its own folder is no move.
    pub(super) fn drop_into(&mut self, from: &Path, dir: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if from.parent().is_some_and(|p| paths::same_path(p, dir)) {
            return;
        }
        if let Err(message) = self.move_into(from, dir, cx) {
            fail(window, cx, message);
        }
    }
}
