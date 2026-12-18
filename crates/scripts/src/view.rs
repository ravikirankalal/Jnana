//! The sidebar's Scripts view: the connection's folders as a tree of
//! subfolders and `.sql` files, under a header ("Scripts", the connection,
//! Add folder…, Refresh) and a filter.
//!
//! Each folder is a section: the connection's Jnana folder first, then the
//! folders the user added. Folders are read from disk in the background, only
//! when shown, and watched while shown, so the tree follows changes made
//! anywhere. Hidden entries, dependency folders and folders too large to list
//! are skipped. The filter searches every script under each folder (a bounded
//! depth), not only the open branches.
//!
//! Rows look like the Database view's: same heights, tokens and selection,
//! with a "⋯" menu on hover (also the row's context menu).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Selectable as _, Sizable as _, WindowExt as _, h_flex, v_flex,
    button::{Button, ButtonVariants as _},
    dialog::DialogFooter,
    input::{Input, InputEvent, InputState},
    list::ListItem,
    menu::{DropdownMenu as _, PopupMenu, PopupMenuItem},
    notification::Notification,
    tooltip::Tooltip,
    tree::{Tree, TreeEntry, TreeItem, TreeState},
};
use gpui_kit::{
    Anchor, AnyElement, App, AppContext as _, ClickEvent, Context, ElementId, Entity, EventEmitter, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window, actions, div,
    prelude::FluentBuilder as _, relative, rems,
};
use jnana_ui::system::{FolderPicker, FolderRow, open_folder_picker};
use jnana_ui::{AppIcon, actions::key_binding};
use uuid::Uuid;

use crate::scan::{Entry, EntryKind, Listing, QueryEntry};
use crate::watch::FolderWatcher;
use crate::{ScriptFolder, ScriptHeader, Scripts, ScriptsEvent, paths, scan};

/// Key context of the Scripts tree.
pub const SCRIPTS_TREE_CONTEXT: &str = "ScriptsTree";

actions!(
    scripts,
    [
        /// Open the selected script in a tab.
        OpenScript,
        /// Rename the selected script or folder.
        RenameScript,
        /// Move the selected script or folder to the Trash.
        TrashScript,
    ]
);

pub(crate) fn bind_keys(cx: &mut App) {
    let bindings = [
        key_binding("enter", Box::new(OpenScript), Some(SCRIPTS_TREE_CONTEXT), cx),
        // Outranks the workspace's F2 (Rename tab) while the tree has focus.
        key_binding("f2", Box::new(RenameScript), Some(SCRIPTS_TREE_CONTEXT), cx),
        key_binding("secondary-backspace", Box::new(TrashScript), Some(SCRIPTS_TREE_CONTEXT), cx),
    ];
    cx.bind_keys(bindings);
}

/// What the Scripts view asks of the workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptsViewEvent {
    /// A script or folder was renamed in the tree; tabs showing files at or
    /// under `from` should follow to `to`.
    Renamed { from: PathBuf, to: PathBuf },
    /// A script or folder went to the Trash; tabs showing files at or under
    /// it no longer have a file.
    Trashed(PathBuf),
}

/// What a row is, by node id.
#[derive(Clone, Debug)]
enum Node {
    /// A folder of the connection (a section header).
    Root { folder: ScriptFolder, meta: SharedString },
    Folder { path: PathBuf },
    Script { path: PathBuf, header: Option<ScriptHeader>, meta: SharedString },
    /// A statement of a script (Phase 12): its name, or "Query N"; the
    /// line on the right; its SQL on hover.
    Query { path: PathBuf, line: usize, sql: SharedString },
    Note { error: bool },
}

/// What a menu acts on.
#[derive(Clone, Debug)]
enum Target {
    Root { path: PathBuf, jnana: bool },
    Folder(PathBuf),
    Script { path: PathBuf, table: bool },
}

impl Target {
    fn path(&self) -> &Path {
        match self {
            Target::Root { path, .. } | Target::Folder(path) | Target::Script { path, .. } => path,
        }
    }

    /// The folder New script and New folder create in.
    fn folder(&self) -> PathBuf {
        match self {
            Target::Root { path, .. } | Target::Folder(path) => path.clone(),
            Target::Script { path, .. } => path.parent().map(Path::to_path_buf).unwrap_or_default(),
        }
    }
}

/// Per connection: which branches are open.
#[derive(Default)]
struct ConnState {
    /// Subfolders the user opened (closed by default).
    expanded: HashSet<PathBuf>,
    /// Connection folders the user closed (open by default).
    collapsed_roots: HashSet<PathBuf>,
    /// Scripts the user opened to their queries (closed by default).
    expanded_scripts: HashSet<PathBuf>,
}

/// What a name dialog creates or changes.
#[derive(Clone)]
enum NameAction {
    NewScript(PathBuf),
    NewFolder(PathBuf),
    Rename(PathBuf),
    /// New folder… in the Move to… picker: created like New folder, then
    /// listed in the picker and picked.
    NewFolderFor(PathBuf, Rc<MovePick>),
}

/// The Move to… picker's state (board q23-move-to): the file, the folders
/// it can go to, and the one picked.
struct MovePick {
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
    fn relist_and_pick(&self, roots: &[PathBuf], dir: &Path) {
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
fn folder_choices(roots: &[PathBuf]) -> Vec<(PathBuf, usize)> {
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
struct DraggedScript {
    path: PathBuf,
    name: SharedString,
}

/// The ghost under the pointer while a script is dragged (as Connections').
struct DragGhost(DraggedScript);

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

const SEP: char = '\u{1f}';

/// Folders watched at most for the filter's matches.
const MAX_FILTER_WATCHED: usize = 200;

/// Characters of a folder's location shown beside its name; longer ones lose
/// their middle ("~/repos/…/reports").
const ROOT_META_CHARS: usize = 24;

/// The width of the row menus, as on the board (13.125rem = 210px at 16px).
const MENU_WIDTH: f32 = 13.125;

fn root_id(path: &Path) -> SharedString {
    format!("r{SEP}{}", path.display()).into()
}
fn folder_id(path: &Path) -> SharedString {
    format!("d{SEP}{}", path.display()).into()
}
fn script_id(path: &Path) -> SharedString {
    format!("f{SEP}{}", path.display()).into()
}
fn query_id(path: &Path, number: usize) -> SharedString {
    format!("q{SEP}{}{SEP}{number}", path.display()).into()
}
fn note_id(parent: &SharedString) -> SharedString {
    format!("n{SEP}{parent}").into()
}

/// The sidebar's Scripts view; see the module docs.
pub struct ScriptsView {
    scripts: Entity<Scripts>,
    connection: Option<Uuid>,
    filter: Entity<InputState>,
    /// Whether the filter field shows in the PanelBar (phase 21b).
    panel_filter: Entity<jnana_ui::PanelFilter>,
    query: String,
    tree: Entity<TreeState>,
    states: HashMap<Uuid, ConnState>,
    /// Folder listings read from disk, kept while a newer one is read.
    listings: HashMap<PathBuf, Listing>,
    /// Folders being read now.
    loading: HashSet<PathBuf>,
    /// Folders whose listing is out of date: read again when shown.
    stale: HashSet<PathBuf>,
    /// Every script under each connection folder, for the filter.
    searches: HashMap<PathBuf, Vec<Entry>>,
    searching: HashSet<PathBuf>,
    /// Each script's statements (Phase 12), read when it opens in the tree
    /// or the filter searches its folder.
    queries: HashMap<PathBuf, Vec<QueryEntry>>,
    reading_queries: HashSet<PathBuf>,
    /// Bumped whenever cached statements may be out of date (a save, a
    /// change on disk, Refresh): reads begun before it are dropped.
    index_gen: u64,
    nodes: HashMap<SharedString, Node>,
    /// The front tab's file (selected in the tree).
    revealed: Option<PathBuf>,
    /// A script or folder to select once its folder lists it (a rename's
    /// new name), unless the front tab's file is selected.
    select: Option<PathBuf>,
    note: Option<SharedString>,
    open_files: HashSet<PathBuf>,
    dirty_files: HashSet<PathBuf>,
    /// The row whose "⋯" menu is open, so its button stays visible.
    menu_open: Option<SharedString>,
    /// The row whose context menu was opened last: no tooltip until the
    /// pointer leaves it.
    context_menu_row: Option<SharedString>,
    /// Shown matches, for the "No scripts match" message.
    shown: usize,
    /// A refresh is reading folders.
    refreshing: bool,
    watcher: FolderWatcher,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ScriptsViewEvent> for ScriptsView {}
/// Opening a file is navigation: the shell handles it with the other intents.
impl EventEmitter<jnana_ui::intent::Intent> for ScriptsView {}

impl ScriptsView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let scripts = Scripts::global(cx);
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter files and queries"));
        let tree = cx.new(|cx| TreeState::new(cx));
        let panel_filter = cx.new(|cx| jnana_ui::PanelFilter::new(filter.clone(), window, cx));
        let tree_weak = tree.downgrade();
        panel_filter.update(cx, |f, _| f.on_fold(move |window, cx| _ = tree_weak.update(cx, |t, cx| t.focus(window, cx))));
        let subscriptions = vec![
            cx.observe(&panel_filter, |_, _, cx| cx.notify()),
            cx.subscribe(&scripts, Self::on_scripts_event),
            cx.subscribe(&tree, |this, _, event, cx| this.on_tree_event(event, cx)),
            cx.subscribe(&filter, |this, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let query = input.read(cx).value().trim().to_lowercase();
                    if query != this.query {
                        this.query = query;
                        this.rebuild(cx);
                    }
                }
            }),
        ];
        let watcher = FolderWatcher::new(cx, |this: &mut Self, changed, cx| this.on_disk_change(changed, cx));
        let connection = jnana_connections::ConnectionRegistry::global(cx).read(cx).active();
        let mut this = Self {
            scripts,
            connection,
            filter,
            panel_filter,
            query: String::new(),
            tree,
            states: HashMap::new(),
            listings: HashMap::new(),
            loading: HashSet::new(),
            stale: HashSet::new(),
            searches: HashMap::new(),
            searching: HashSet::new(),
            queries: HashMap::new(),
            reading_queries: HashSet::new(),
            index_gen: 0,
            nodes: HashMap::new(),
            revealed: None,
            select: None,
            note: None,
            open_files: HashSet::new(),
            dirty_files: HashSet::new(),
            menu_open: None,
            context_menu_row: None,
            shown: 0,
            refreshing: false,
            watcher,
            _subscriptions: subscriptions,
        };
        this.rebuild(cx);
        this
    }

    // ---------------------------------------------------------------------
    // Public API
    // ---------------------------------------------------------------------

    /// The connection whose scripts are shown.
    pub fn connection(&self) -> Option<Uuid> {
        self.connection
    }

    /// Shows the scripts of `conn` (none: "Open a connection to see its
    /// scripts"). Each connection keeps its open branches.
    pub fn set_connection(&mut self, conn: Option<Uuid>, cx: &mut Context<Self>) {
        if self.connection != conn {
            self.connection = conn;
            self.menu_open = None;
            self.rebuild(cx);
        }
    }

    /// Selects the front tab's file, opening the branches above it; `None`
    /// selects nothing.
    pub fn reveal(&mut self, path: Option<&Path>, cx: &mut Context<Self>) {
        let path = path.map(paths::normalize);
        if path.is_none() {
            // No file in front: nothing is selected, whatever was before.
            self.revealed = None;
            self.tree.update(cx, |tree, cx| tree.set_selected_index(None, cx));
            cx.notify();
            return;
        }
        if self.revealed == path {
            return;
        }
        self.revealed = path;
        if let (Some(path), Some(conn)) = (self.revealed.clone(), self.connection) {
            let folders = self.scripts.read(cx).folders(conn);
            if let Some(root) = folders.iter().find(|f| paths::is_inside(&path, f.path())) {
                let state = self.states.entry(conn).or_default();
                state.collapsed_roots.remove(root.path());
                let mut dir = path.parent();
                while let Some(d) = dir {
                    if !d.starts_with(root.path()) || d == root.path() {
                        break;
                    }
                    state.expanded.insert(d.to_path_buf());
                    dir = d.parent();
                }
            }
        }
        self.rebuild(cx);
        self.scroll_to_revealed(cx);
    }

    /// The muted line for a table tab that has no script yet ("orders has no
    /// script yet…"); `None` hides it.
    pub fn set_no_file_note(&mut self, table: Option<SharedString>, cx: &mut Context<Self>) {
        let note = table.map(|t| SharedString::from(format!("{t} has no script yet. It’s created when you edit the query.")));
        if self.note != note {
            self.note = note;
            cx.notify();
        }
    }

    /// Marks the files open in a tab (a dot) and those with an unsaved edit.
    pub fn set_open_files(
        &mut self,
        open: impl IntoIterator<Item = PathBuf>,
        dirty: impl IntoIterator<Item = PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let open: HashSet<PathBuf> = open.into_iter().map(|p| paths::normalize(&p)).collect();
        let dirty: HashSet<PathBuf> = dirty.into_iter().map(|p| paths::normalize(&p)).collect();
        if open != self.open_files || dirty != self.dirty_files {
            // A file saved (no longer unsaved) or closed may hold other
            // statements now: its query names are read again.
            let changed: HashSet<PathBuf> =
                self.dirty_files.iter().filter(|p| !dirty.contains(*p)).chain(self.open_files.iter().filter(|p| !open.contains(*p))).cloned().collect();
            self.open_files = open;
            self.dirty_files = dirty;
            if !changed.is_empty() {
                self.forget_queries(Some(&changed));
                self.rebuild(cx);
            }
            cx.notify();
        }
    }

    /// Drops the cached statements of `files` (all when `None`), so they are
    /// read again, and drops reads already under way.
    fn forget_queries(&mut self, files: Option<&HashSet<PathBuf>>) {
        self.index_gen += 1;
        match files {
            None => self.queries.clear(),
            Some(files) => self.queries.retain(|script, _| !files.contains(&paths::normalize(script))),
        }
    }

    /// Reads the connection's folders from disk again (the header's Refresh,
    /// ⌘R, F5).
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.stale.extend(self.listings.keys().cloned());
        self.searches.clear();
        self.forget_queries(None);
        self.refreshing = true;
        self.rebuild(cx);
        if self.loading.is_empty() && self.searching.is_empty() {
            self.refreshing = false;
        }
        cx.notify();
    }

    /// The selected row's script or folder, if one is selected.
    pub fn selected_path(&self, cx: &App) -> Option<PathBuf> {
        self.selected_node(cx).as_ref().and_then(Self::target_of).map(|t| t.path().to_path_buf())
    }

    /// Whether a refresh is still reading folders (the header's button spins).
    pub fn is_refreshing(&self) -> bool {
        self.refreshing
    }

    /// Asks for folders to add to the connection (the header's "+").
    pub fn add_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(conn) = self.connection else { return };
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("Add folder".into()),
        });
        let scripts = self.scripts.clone();
        cx.spawn_in(window, async move |_, cx| {
            match prompt.await {
                Ok(Ok(Some(dirs))) => {
                    _ = scripts.update(cx, |scripts, cx| {
                        for dir in dirs {
                            scripts.add_folder(conn, dir, cx);
                        }
                    });
                }
                Ok(Err(e)) => {
                    _ = cx.update(|window, cx| {
                        window.push_notification(Notification::error(format!("Couldn’t open the folder picker: {e:#}")), cx)
                    });
                }
                _ => {}
            }
        })
        .detach();
    }

    /// Shows the filter field and focuses it (Filter, ⌘F).
    pub fn focus_filter(&self, window: &mut Window, cx: &mut App) {
        self.panel_filter.update(cx, |f, cx| f.show(window, cx));
    }

    // ---------------------------------------------------------------------
    // Events
    // ---------------------------------------------------------------------

    fn on_scripts_event(&mut self, _: Entity<Scripts>, event: &ScriptsEvent, cx: &mut Context<Self>) {
        match event {
            ScriptsEvent::FoldersChanged(conn) => {
                if conn.is_none() || *conn == self.connection {
                    self.rebuild(cx);
                }
            }
            ScriptsEvent::Refresh(conn) => {
                if Some(*conn) == self.connection {
                    self.refresh(cx);
                }
            }
            ScriptsEvent::FileWritten(path) => {
                // A new file (and maybe its folders) appears at once.
                let mut dir = path.parent();
                while let Some(d) = dir {
                    if self.listings.contains_key(d) {
                        self.stale.insert(d.to_path_buf());
                    }
                    dir = d.parent();
                }
                self.searches.clear();
                self.rebuild(cx);
            }
            ScriptsEvent::Renamed { from, to } => self.on_renamed(from, to, cx),
            ScriptsEvent::SaveNewModeChanged => {}
        }
    }

    /// Jnana renamed `from` to `to` (here or from a tab): open branches,
    /// the front tab's file and the selection follow the new name, and both
    /// folders are read again so no stale row stays.
    fn on_renamed(&mut self, from: &Path, to: &Path, cx: &mut Context<Self>) {
        let moved = |path: &Path| -> Option<PathBuf> {
            let rest = path.strip_prefix(from).ok()?;
            Some(if rest.as_os_str().is_empty() { to.to_path_buf() } else { to.join(rest) })
        };
        for state in self.states.values_mut() {
            let expanded: HashSet<PathBuf> = state.expanded.iter().map(|p| moved(p).unwrap_or_else(|| p.clone())).collect();
            state.expanded = expanded;
        }
        if let Some(revealed) = self.revealed.as_deref().and_then(moved) {
            self.revealed = Some(revealed);
        }
        if let Some(selected) = self.selected_path(cx).as_deref().and_then(moved) {
            self.select = Some(selected);
        }
        let dirs: Vec<PathBuf> = [from.parent(), to.parent()].into_iter().flatten().map(Path::to_path_buf).collect();
        for dir in dirs {
            // Its new parent opens to show it, as a new script's does.
            if let Some(conn) = self.connection
                && dir_is_subfolder(&dir, &self.scripts, conn, cx)
                && to.starts_with(&dir)
            {
                self.states.entry(conn).or_default().expanded.insert(dir.clone());
            }
            self.refresh_folder(&dir, cx);
        }
    }

    fn on_disk_change(&mut self, changed: HashSet<PathBuf>, cx: &mut Context<Self>) {
        let mut any = false;
        // A changed script, or any script in a changed folder: its query
        // names are read again (an edit elsewhere, a rename on run, a save).
        let touched: HashSet<PathBuf> = changed.iter().map(|p| paths::normalize(p)).collect();
        let stale_scripts: HashSet<PathBuf> = self
            .queries
            .keys()
            .map(|s| paths::normalize(s))
            .filter(|s| touched.contains(s) || s.parent().is_some_and(|d| touched.contains(d)))
            .collect();
        if !stale_scripts.is_empty() || !self.reading_queries.is_empty() || !self.searching.is_empty() {
            self.forget_queries(Some(&stale_scripts));
            any = true;
        }
        if !self.query.is_empty() {
            // The filter's file list may have changed too.
            any = true;
        }
        for path in changed {
            if self.listings.contains_key(&path) {
                self.stale.insert(path);
                any = true;
            }
        }
        if any {
            self.searches.clear();
            self.rebuild(cx);
        }
    }

    fn on_tree_event(&mut self, event: &gpui_kit::component::tree::TreeEvent, cx: &mut Context<Self>) {
        use gpui_kit::component::tree::TreeEvent;
        let Some(conn) = self.connection else { return };
        let (id, expanded) = match event {
            TreeEvent::Expanded(id) => (id, true),
            TreeEvent::Collapsed(id) => (id, false),
        };
        let state = self.states.entry(conn).or_default();
        match self.nodes.get(id) {
            Some(Node::Root { folder, .. }) => {
                if expanded {
                    state.collapsed_roots.remove(folder.path());
                } else {
                    state.collapsed_roots.insert(folder.path().to_path_buf());
                }
            }
            Some(Node::Folder { path }) => {
                if expanded {
                    state.expanded.insert(path.clone());
                } else {
                    state.expanded.remove(path);
                }
            }
            Some(Node::Script { path, .. }) => {
                if expanded {
                    state.expanded_scripts.insert(path.clone());
                } else {
                    state.expanded_scripts.remove(path);
                }
            }
            _ => return,
        }
        if expanded {
            self.rebuild(cx);
        }
    }

    // ---------------------------------------------------------------------
    // Model → tree
    // ---------------------------------------------------------------------

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let selected = self.tree.read(cx).selected_item().map(|i| i.id.clone());
        let mut nodes = HashMap::new();
        let mut items = Vec::new();
        let mut needed = Vec::new();
        let mut needed_queries = Vec::new();
        let mut search = Vec::new();
        let mut watched = HashSet::new();
        let mut shown = 0;
        if let Some(conn) = self.connection {
            let scripts = self.scripts.read(cx);
            let folders = scripts.folders(conn);
            let state = self.states.entry(conn).or_default();
            let filtering = !self.query.is_empty();
            for folder in folders {
                let path = folder.path().to_path_buf();
                let rid = root_id(&path);
                // Phase 21b: every folder group, Jnana's own included, by its
                // folder name, its parent path as meta (the connection header
                // names the connection).
                let (label, meta): (SharedString, SharedString) = {
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
                    let parent = path.parent().map(paths::display_path).unwrap_or_default();
                    (name.into(), paths::middle_ellipsis(&parent, ROOT_META_CHARS).into())
                };
                watched.insert(path.clone());
                let expanded = filtering || !state.collapsed_roots.contains(&path);
                let children = if !expanded {
                    vec![placeholder(&rid)]
                } else if filtering {
                    match self.searches.get(&path) {
                        Some(found) => {
                            // A script matches by its file name or by the
                            // names of its queries (Phase 12); matching
                            // queries show under it, open.
                            let query = self.query.as_str();
                            let queries = &self.queries;
                            let hits: Vec<(&Entry, Vec<&QueryEntry>)> = found
                                .iter()
                                .filter_map(|e| {
                                    if e.kind == EntryKind::Script && !queries.contains_key(&e.path) {
                                        needed_queries.push(e.path.clone());
                                    }
                                    let named: Vec<&QueryEntry> = queries.get(&e.path).map(|q| q.iter().filter(|q| q.matches(query)).collect()).unwrap_or_default();
                                    (e.name.to_lowercase().contains(query) || !named.is_empty()).then_some((e, named))
                                })
                                .collect();
                            // Watch the folders the matches come from, so an
                            // edit there re-reads their names.
                            watched.extend(found.iter().filter_map(|e| e.path.parent().map(Path::to_path_buf)).take(MAX_FILTER_WATCHED));
                            if hits.is_empty() {
                                // Folders without a match drop out while filtering.
                                continue;
                            }
                            shown += hits.len();
                            hits.into_iter()
                                .map(|(e, named)| {
                                    let rel = e
                                        .path
                                        .parent()
                                        .and_then(|p| p.strip_prefix(&path).ok())
                                        .map(|p| p.display().to_string())
                                        .unwrap_or_default();
                                    let item = script_item(e, rel.into(), &mut nodes);
                                    if named.is_empty() {
                                        item
                                    } else {
                                        let children = named.into_iter().map(|q| query_item(&e.path, q, &mut nodes)).collect::<Vec<_>>();
                                        item.expanded(true).children(children)
                                    }
                                })
                                .collect()
                        }
                        None => {
                            search.push(path.clone());
                            shown += 1;
                            vec![note_item(&rid, "Searching…", false, &mut nodes)]
                        }
                    }
                } else {
                    shown += 1;
                    let mut ctx = Build {
                        listings: &self.listings,
                        stale: &self.stale,
                        expanded: &state.expanded,
                        expanded_scripts: &state.expanded_scripts,
                        queries: &self.queries,
                        needed_queries: &mut needed_queries,
                        needed: &mut needed,
                        watched: &mut watched,
                        nodes: &mut nodes,
                    };
                    ctx.children(&path, &rid, Some(folder.is_jnana()))
                };
                nodes.insert(rid.clone(), Node::Root { folder, meta });
                items.push(TreeItem::new(rid, label).expanded(expanded).children(children));
            }
        }
        self.nodes = nodes;
        self.shown = shown;
        self.watcher.set_folders(&watched);
        let revealed = self.revealed.as_ref().map(|p| script_id(p));
        let pending = self.select.as_ref().map(|p| [script_id(p), folder_id(p)]);
        let listed = self.tree.update(cx, |tree, cx| {
            tree.set_items(items, cx);
            let pending = pending.and_then(|ids| ids.into_iter().find(|id| tree.index_of(id).is_some()));
            let listed = pending.is_some();
            // The front tab's file wins; then a renamed row once its folder
            // lists it; else keep the user's selection.
            let id = revealed.filter(|id| tree.index_of(id).is_some()).or(pending).or(selected);
            let ix = id.and_then(|id| tree.index_of(&id));
            tree.set_selected_index(ix, cx);
            listed
        });
        if listed {
            self.select = None;
        }
        self.load(needed, cx);
        self.search(search, cx);
        self.read_queries(needed_queries, cx);
        cx.notify();
    }

    /// The engine of the connection shown, for splitting scripts into
    /// statements.
    fn engine(&self, cx: &App) -> Option<jnana_db::Engine> {
        let conn = self.connection?;
        jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(conn).map(|p| p.engine)
    }

    /// Reads the statements of `scripts` in the background, then shows them.
    fn read_queries(&mut self, scripts: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(engine) = self.engine(cx) else { return };
        let scripts: Vec<PathBuf> = scripts.into_iter().filter(|s| self.reading_queries.insert(s.clone())).collect();
        if scripts.is_empty() {
            return;
        }
        let generation = self.index_gen;
        let read = cx.background_spawn(async move { scripts.into_iter().map(|s| { let q = scan::read_queries(&s, engine); (s, q) }).collect::<Vec<_>>() });
        cx.spawn(async move |this, cx| {
            let results = read.await;
            _ = this.update(cx, |this, cx| {
                // Read before a change: dropped, and read again by the rebuild.
                let current = generation == this.index_gen;
                for (script, queries) in results {
                    this.reading_queries.remove(&script);
                    if current {
                        this.queries.insert(script, queries);
                    }
                }
                this.rebuild(cx);
            });
        })
        .detach();
    }

    /// Opens or closes a script's queries in the tree (its caret).
    fn toggle_script(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(conn) = self.connection else { return };
        let state = self.states.entry(conn).or_default();
        if !state.expanded_scripts.remove(path) {
            state.expanded_scripts.insert(path.to_path_buf());
        }
        self.rebuild(cx);
    }

    /// Opens the script at a query's line.
    fn open_at(&mut self, path: &Path, line: usize, cx: &mut Context<Self>) {
        cx.emit(jnana_ui::intent::Intent::OpenFileAt { path: path.to_path_buf(), connection: None, line });
    }

    fn scroll_to_revealed(&mut self, cx: &mut Context<Self>) {
        let Some(path) = &self.revealed else { return };
        let id = script_id(path);
        self.tree.update(cx, |tree, cx| {
            if let Some(ix) = tree.index_of(&id) {
                tree.scroll_to_item(ix, gpui_kit::ScrollStrategy::Center);
                cx.notify();
            }
        });
    }

    /// Reads `dirs` in the background, then shows them.
    fn load(&mut self, dirs: Vec<PathBuf>, cx: &mut Context<Self>) {
        let dirs: Vec<PathBuf> = dirs.into_iter().filter(|d| self.loading.insert(d.clone())).collect();
        if dirs.is_empty() {
            return;
        }
        for d in &dirs {
            self.stale.remove(d);
        }
        let read = cx.background_spawn(async move {
            dirs.into_iter().map(|d| {
                let listing = scan::list_folder(&d);
                (d, listing)
            }).collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let results = read.await;
            _ = this.update(cx, |this, cx| {
                let reveal = this.revealed.as_ref().is_some_and(|p| results.iter().any(|(d, _)| p.parent() == Some(d.as_path())));
                for (dir, listing) in results {
                    this.loading.remove(&dir);
                    this.listings.insert(dir, listing);
                }
                this.settle_refresh();
                this.rebuild(cx);
                if reveal {
                    this.scroll_to_revealed(cx);
                }
            });
        })
        .detach();
    }

    /// Collects every script under `roots` in the background, for the filter.
    fn search(&mut self, roots: Vec<PathBuf>, cx: &mut Context<Self>) {
        let roots: Vec<PathBuf> = roots.into_iter().filter(|r| self.searching.insert(r.clone())).collect();
        if roots.is_empty() {
            return;
        }
        let engine = self.engine(cx);
        let generation = self.index_gen;
        let found = cx.background_spawn(async move {
            roots.into_iter().map(|r| {
                let found = scan::search_scripts(&r);
                // The filter matches query names inside the files too.
                let queries: Vec<(PathBuf, Vec<QueryEntry>)> = match engine {
                    Some(engine) => found.iter().filter(|e| e.kind == EntryKind::Script).map(|e| (e.path.clone(), scan::read_queries(&e.path, engine))).collect(),
                    None => Vec::new(),
                };
                (r, found, queries)
            }).collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let results = found.await;
            _ = this.update(cx, |this, cx| {
                let current = generation == this.index_gen;
                for (root, found, queries) in results {
                    this.searching.remove(&root);
                    // Searched before a change: searched again by the rebuild.
                    if current {
                        this.searches.insert(root, found);
                        this.queries.extend(queries);
                    }
                }
                this.settle_refresh();
                this.rebuild(cx);
            });
        })
        .detach();
    }

    fn settle_refresh(&mut self) {
        if self.loading.is_empty() && self.searching.is_empty() {
            self.refreshing = false;
        }
    }

    /// Marks `dir` and every listed folder under it as out of date.
    fn refresh_folder(&mut self, dir: &Path, cx: &mut Context<Self>) {
        let under: Vec<PathBuf> = self.listings.keys().filter(|d| d.starts_with(dir)).cloned().collect();
        self.stale.extend(under);
        self.stale.insert(dir.to_path_buf());
        self.searches.clear();
        self.rebuild(cx);
    }

    // ---------------------------------------------------------------------
    // Commands
    // ---------------------------------------------------------------------

    fn selected_node(&self, cx: &App) -> Option<Node> {
        let id = self.tree.read(cx).selected_item()?.id.clone();
        self.nodes.get(&id).cloned()
    }

    fn target_of(node: &Node) -> Option<Target> {
        match node {
            Node::Root { folder, .. } => Some(Target::Root { path: folder.path().to_path_buf(), jnana: folder.is_jnana() }),
            Node::Folder { path } => Some(Target::Folder(path.clone())),
            Node::Script { path, header, .. } => Some(Target::Script { path: path.clone(), table: header.is_some() }),
            Node::Query { .. } | Node::Note { .. } => None,
        }
    }

    fn open(&mut self, path: &Path, cx: &mut Context<Self>) {
        cx.emit(jnana_ui::intent::Intent::OpenFile { path: path.to_path_buf(), connection: None });
    }

    fn on_open_script(&mut self, _: &OpenScript, _: &mut Window, cx: &mut Context<Self>) {
        match self.selected_node(cx) {
            Some(Node::Script { path, .. }) => self.open(&path, cx),
            Some(Node::Query { path, line, .. }) => self.open_at(&path, line, cx),
            Some(Node::Root { folder, .. }) => self.toggle(&root_id(folder.path()), cx),
            Some(Node::Folder { path }) => self.toggle(&folder_id(&path), cx),
            _ => {}
        }
    }

    fn on_rename(&mut self, _: &RenameScript, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(target) = self.selected_node(cx).as_ref().and_then(Self::target_of)
            && can_rename(&target)
        {
            self.ask_name(NameAction::Rename(target.path().to_path_buf()), window, cx);
        }
    }

    fn on_trash(&mut self, _: &TrashScript, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(target @ (Target::Folder(_) | Target::Script { .. })) = self.selected_node(cx).as_ref().and_then(Self::target_of) {
            self.trash(target.path(), window, cx);
        }
    }

    fn toggle(&mut self, id: &SharedString, cx: &mut Context<Self>) {
        let Some(conn) = self.connection else { return };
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

    fn duplicate(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let copy = paths::duplicate_path(path, |p| p.exists());
        match std::fs::copy(path, &copy) {
            Ok(_) => {
                if let Some(dir) = copy.parent() {
                    self.refresh_folder(dir, cx);
                }
            }
            Err(e) => fail(window, cx, format!("Couldn’t duplicate {}: {e}", file_name(path))),
        }
    }

    fn trash(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let target = path.to_path_buf();
        let job = cx.background_spawn({
            let target = target.clone();
            async move { trash::delete(&target) }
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

    fn remove_root(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(conn) = self.connection else { return };
        let path = path.to_path_buf();
        self.scripts.update(cx, |scripts, cx| scripts.remove_folder(conn, &path, cx));
    }

    /// The connection's folders, in the tree's order.
    fn roots(&self, cx: &App) -> Vec<PathBuf> {
        let Some(conn) = self.connection else { return Vec::new() };
        self.scripts.read(cx).folders(conn).iter().map(|f| f.path().to_path_buf()).collect()
    }

    /// Move to… (board q23-move-to): the kit's dialog with the folder
    /// picker; the file's own folder shows as current; Move stays off until
    /// a folder is picked; New folder… makes one and picks it.
    fn ask_move(&mut self, from: &Path, window: &mut Window, cx: &mut Context<Self>) {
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
    fn drop_into(&mut self, from: &Path, dir: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if from.parent().is_some_and(|p| paths::same_path(p, dir)) {
            return;
        }
        if let Err(message) = self.move_into(from, dir, cx) {
            fail(window, cx, message);
        }
    }

    /// The dialog that names a new script or folder, or renames one.
    fn ask_name(&mut self, action: NameAction, window: &mut Window, cx: &mut Context<Self>) {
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
                .footer(
                    DialogFooter::new()
                        .child(Button::new("scripts-name-cancel").label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                        .child(Button::new("scripts-name-ok").primary().label(ok).on_click(move |_, window, cx| {
                            if apply(window, cx) {
                                window.close_dialog(cx);
                            }
                        })),
                )
        });
    }

    /// Creates or renames per `action`; `Err` is the message for the dialog.
    fn apply_name(&mut self, action: &NameAction, typed: &str, cx: &mut Context<Self>) -> Result<(), SharedString> {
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
            return Err(format!("Couldn’t create it: {e}").into());
        }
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

    // ---------------------------------------------------------------------
    // Rendering
    // ---------------------------------------------------------------------

    /// Phase 21b: the PanelBar row: "Scripts", then Filter, Add folder…,
    /// Refresh. The connection header above names the connection.
    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let has_conn = self.connection.is_some();
        let mut bar = jnana_ui::PanelBar::new("scripts", "Scripts", &self.panel_filter).filter_disabled(!has_conn);
        if has_conn {
            bar = bar
                .action(
                    jnana_ui::bar_icon_button("scripts-add-folder", AppIcon::Add)
                        .accessibility_label("Add folder…")
                        .tooltip("Add folder…")
                        .on_click(cx.listener(|this, _, window, cx| this.add_folder(window, cx))),
                )
                .action(
                    jnana_ui::bar_icon_button("scripts-refresh", AppIcon::Refresh)
                        .loading(self.refreshing)
                        .accessibility_label("Refresh")
                        .tooltip_with_action("Refresh", &jnana_ui::actions::RefreshSidebar, None)
                        .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                );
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
                    .flex_1()
                    .min_h_0()
                    .on_action(cx.listener(Self::on_open_script))
                    .on_action(cx.listener(Self::on_rename))
                    .on_action(cx.listener(Self::on_trash))
                    .child(
                        Tree::new(&self.tree, move |ix, entry, selected, _, cx| render_row(&weak, &tree, ix, entry, selected, cx))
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
                                    Some(target) => target_menu(&menu_weak, target, menu, window),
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
            .child(div().flex_1().min_h_0().pt(rems(0.375)).px(rems(0.375)).child(body))
    }
}

// -------------------------------------------------------------------------
// Tree items
// -------------------------------------------------------------------------

/// Builds the children of shown folders, noting folders to read.
struct Build<'a> {
    listings: &'a HashMap<PathBuf, Listing>,
    stale: &'a HashSet<PathBuf>,
    expanded: &'a HashSet<PathBuf>,
    expanded_scripts: &'a HashSet<PathBuf>,
    queries: &'a HashMap<PathBuf, Vec<QueryEntry>>,
    needed_queries: &'a mut Vec<PathBuf>,
    needed: &'a mut Vec<PathBuf>,
    watched: &'a mut HashSet<PathBuf>,
    nodes: &'a mut HashMap<SharedString, Node>,
}

impl Build<'_> {
    /// `jnana`: `Some` for a connection folder (whether it is the Jnana
    /// folder), `None` for a subfolder.
    fn children(&mut self, dir: &Path, parent: &SharedString, jnana: Option<bool>) -> Vec<TreeItem> {
        if self.stale.contains(dir) || !self.listings.contains_key(dir) {
            self.needed.push(dir.to_path_buf());
        }
        self.watched.insert(dir.to_path_buf());
        let listings: &HashMap<PathBuf, Listing> = self.listings;
        let Some(listing) = listings.get(dir) else {
            return vec![note_item(parent, "Loading…", false, self.nodes)];
        };
        match listing {
            Listing::TooLarge => vec![note_item(parent, "Too many files to list", false, self.nodes)],
            Listing::Failed(_) => vec![note_item(parent, "Couldn’t read this folder", true, self.nodes)],
            Listing::Entries(entries) if !entries.is_empty() => entries
                .iter()
                .map(|e| {
                    if e.is_folder() {
                        let id = folder_id(&e.path);
                        let expanded = self.expanded.contains(&e.path);
                        let children = if expanded { self.children(&e.path, &id, None) } else { vec![placeholder(&id)] };
                        self.nodes.insert(id.clone(), Node::Folder { path: e.path.clone() });
                        TreeItem::new(id, e.name.clone()).expanded(expanded).children(children)
                    } else {
                        self.script(e)
                    }
                })
                .collect(),
            Listing::Missing | Listing::Entries(_) => {
                let missing = *listing == Listing::Missing;
                let text = match jnana {
                    Some(true) => "Scripts you save appear here",
                    Some(false) if missing => "Folder not found",
                    Some(false) => "No .sql files",
                    None => "No scripts",
                };
                vec![note_item(parent, text, jnana == Some(false) && missing, self.nodes)]
            }
        }
    }
}

impl Build<'_> {
    /// A script, open to its queries when the user opened it (Phase 12):
    /// each by name, or "Query N" by its place, with its line. A table
    /// tab's script has none.
    fn script(&mut self, e: &Entry) -> TreeItem {
        let item = script_item(e, SharedString::default(), self.nodes);
        if e.kind != EntryKind::Script {
            return item;
        }
        let id = script_id(&e.path);
        if !self.expanded_scripts.contains(&e.path) {
            return item.children(vec![placeholder(&id)]);
        }
        let children = match self.queries.get(&e.path) {
            Some(queries) if queries.is_empty() => vec![note_item(&id, "No queries", false, self.nodes)],
            Some(queries) => queries.iter().map(|q| query_item(&e.path, q, self.nodes)).collect(),
            None => {
                self.needed_queries.push(e.path.clone());
                vec![note_item(&id, "Loading…", false, self.nodes)]
            }
        };
        item.expanded(true).children(children)
    }
}

/// A query row under its script.
fn query_item(path: &Path, q: &QueryEntry, nodes: &mut HashMap<SharedString, Node>) -> TreeItem {
    let id = query_id(path, q.number);
    nodes.insert(id.clone(), Node::Query { path: path.to_path_buf(), line: q.line, sql: q.sql.clone().into() });
    TreeItem::new(id, q.label())
}

fn script_item(e: &Entry, meta: SharedString, nodes: &mut HashMap<SharedString, Node>) -> TreeItem {
    let id = script_id(&e.path);
    let header = match &e.kind {
        EntryKind::TableScript(h) => Some(h.clone()),
        _ => None,
    };
    nodes.insert(id.clone(), Node::Script { path: e.path.clone(), header, meta });
    TreeItem::new(id, e.name.clone())
}

fn note_item(parent: &SharedString, text: &'static str, error: bool, nodes: &mut HashMap<SharedString, Node>) -> TreeItem {
    let id = note_id(parent);
    nodes.insert(id.clone(), Node::Note { error });
    TreeItem::new(id, text).disabled(true)
}

/// A closed branch needs one child to be expandable; its real children are
/// read when it opens.
fn placeholder(parent: &SharedString) -> TreeItem {
    TreeItem::new(note_id(parent), "").disabled(true)
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn can_rename(target: &Target) -> bool {
    // A table tab's script is named after its table.
    matches!(target, Target::Folder(_) | Target::Script { table: false, .. })
}

fn dir_is_subfolder(dir: &Path, scripts: &Entity<Scripts>, conn: Uuid, cx: &App) -> bool {
    !scripts.read(cx).folders(conn).iter().any(|f| f.path() == dir)
}

fn fail(window: &mut Window, cx: &mut App, message: String) {
    window.push_notification(Notification::error(message), cx);
}

fn reveal_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Reveal in Finder"
    } else if cfg!(target_os = "windows") {
        "Show in Explorer"
    } else {
        "Open containing folder"
    }
}

// -------------------------------------------------------------------------
// Rows
// -------------------------------------------------------------------------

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
fn render_row(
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
fn target_menu(view: &WeakEntity<ScriptsView>, target: Target, menu: PopupMenu, window: &Window) -> PopupMenu {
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

#[cfg(test)]
mod tests {
    //! Headless UI tests: the real view in a test window over a temporary
    //! Jnana folder. No database.

    use std::sync::OnceLock;

    use gpui_kit::{TestAppContext, WindowOptions};

    use super::*;

    struct Fixture {
        conn: Uuid,
        root: PathBuf,
    }

    const CONN_NAME: &str = "shop (test)";

    fn fixture() -> &'static Fixture {
        static FIXTURE: OnceLock<Fixture> = OnceLock::new();
        FIXTURE.get_or_init(|| {
            let dir = std::env::temp_dir().join(format!("jnana-scripts-view-{}", Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            // SAFETY: set once, before any App of this process reads them.
            unsafe {
                std::env::set_var("JNANA_CONFIG_DIR", &dir);
                std::env::set_var("JNANA_NO_KEYCHAIN", "1");
            }
            let mut profile = jnana_db::ConnectionProfile::new(jnana_db::Engine::Postgres);
            profile.name = CONN_NAME.into();
            profile.host = "127.0.0.1".into();
            profile.port = 1;
            jnana_db::Store::at(&dir).with_password_storage(jnana_db::store::PasswordStorage::File).save_profiles(std::slice::from_ref(&profile)).unwrap();
            Fixture { conn: profile.id, root: dir.join("root") }
        })
    }

    /// A Scripts view on a fresh Jnana folder holding `a.sql` and
    /// `shop/public/orders.sql` (a table tab's script).
    fn boot(cx: &mut TestAppContext) -> (gpui_kit::AnyWindowHandle, Entity<ScriptsView>, PathBuf) {
        let f = fixture();
        cx.executor().allow_parking();
        let root = f.root.join(Uuid::new_v4().to_string());
        cx.update(|cx| {
            gpui_kit::init(cx);
            jnana_ui::init(cx);
            jnana_connections::init(cx);
            crate::init(cx);
            Scripts::global(cx).update(cx, |s, cx| s.set_root(Some(root.clone()), cx));
        });
        let jnana = root.join(CONN_NAME);
        std::fs::create_dir_all(jnana.join("shop/public")).unwrap();
        std::fs::write(jnana.join("a.sql"), "SELECT 1;").unwrap();
        std::fs::write(
            jnana.join("shop/public/orders.sql"),
            "-- jnana: table-tab connection=\"shop (test)\" database=shop table=public.orders\nSELECT 1;",
        )
        .unwrap();
        let (window, view) = cx.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| cx.new(|cx| ScriptsView::new(window, cx)))
                .unwrap()
        });
        view.update(cx, |v, cx| v.set_connection(Some(f.conn), cx));
        cx.run_until_parked();
        (window, view, jnana)
    }

    fn has(view: &Entity<ScriptsView>, cx: &mut TestAppContext, id: SharedString) -> bool {
        view.read_with(cx, |v, _| v.nodes.contains_key(&id))
    }

    #[gpui_kit::test]
    fn lists_the_jnana_folder_and_opens_branches_to_reveal(cx: &mut TestAppContext) {
        let (_, view, jnana) = boot(cx);
        let orders = jnana.join("shop/public/orders.sql");
        assert!(has(&view, cx, root_id(&jnana)));
        assert!(has(&view, cx, script_id(&jnana.join("a.sql"))));
        assert!(has(&view, cx, folder_id(&jnana.join("shop"))));
        assert!(!has(&view, cx, script_id(&orders)), "subfolders start closed");

        view.update(cx, |v, cx| v.reveal(Some(&orders), cx));
        cx.run_until_parked();
        let selected = view.read_with(cx, |v, cx| v.tree.read(cx).selected_item().map(|i| i.id.clone()));
        assert_eq!(selected, Some(script_id(&orders)));
        let header = view.read_with(cx, |v, _| match v.nodes.get(&script_id(&orders)) {
            Some(Node::Script { header, .. }) => header.clone(),
            _ => None,
        });
        assert_eq!(header.map(|h| h.table), Some("public.orders".to_string()));
    }

    #[gpui_kit::test]
    fn the_filter_finds_scripts_in_closed_folders(cx: &mut TestAppContext) {
        let (_, view, jnana) = boot(cx);
        view.update(cx, |v, cx| {
            v.query = "ord".into();
            v.rebuild(cx);
        });
        cx.run_until_parked();
        assert!(has(&view, cx, script_id(&jnana.join("shop/public/orders.sql"))));
        assert!(!has(&view, cx, script_id(&jnana.join("a.sql"))));
        view.update(cx, |v, cx| {
            v.query = "nothing-like-this".into();
            v.rebuild(cx);
        });
        assert_eq!(view.read_with(cx, |v, _| v.shown), 0);
    }

    #[gpui_kit::test]
    fn the_filter_finds_query_names_and_opens_at_the_statement(cx: &mut TestAppContext) {
        let (_, view, jnana) = boot(cx);
        let month_end = jnana.join("month_end.sql");
        std::fs::write(&month_end, "-- jnana: Revenue by country this month\nselect 1;\n\nselect 2;\n-- jnana: Orders still open\nselect 3;\n").unwrap();
        let opened = Rc::new(RefCell::new(Vec::new()));
        let sink = opened.clone();
        cx.update(|cx| {
            cx.subscribe(&view, move |_, event: &jnana_ui::intent::Intent, _| sink.borrow_mut().push(event.clone())).detach();
        });
        view.update(cx, |v, cx| {
            v.searches.clear();
            v.query = "still open".into();
            v.rebuild(cx);
        });
        cx.run_until_parked();
        assert!(has(&view, cx, script_id(&month_end)), "the file shows for a query's name");
        assert!(has(&view, cx, query_id(&month_end, 3)), "with the matching query under it");
        assert!(!has(&view, cx, query_id(&month_end, 1)), "only the matches");
        view.update(cx, |v, cx| {
            let Some(Node::Query { path, line, .. }) = v.nodes.get(&query_id(&month_end, 3)).cloned() else { panic!("a query row") };
            assert_eq!(line, 6, "the statement's own line, 1-based");
            v.open_at(&path, line, cx);
        });
        cx.run_until_parked();
        assert_eq!(opened.borrow().as_slice(), [jnana_ui::intent::Intent::OpenFileAt { path: month_end.clone(), connection: None, line: 6 }]);
    }

    #[gpui_kit::test]
    fn a_script_opens_to_its_queries_with_query_n_labels(cx: &mut TestAppContext) {
        let (_, view, jnana) = boot(cx);
        let refunds = jnana.join("refund_audit.sql");
        std::fs::write(&refunds, "select 1;\n-- jnana: Refunds without a matching payment\nselect 2;\n").unwrap();
        view.update(cx, |v, cx| v.refresh_folder(&jnana, cx));
        cx.run_until_parked();
        view.update(cx, |v, cx| v.toggle_script(&refunds, cx));
        cx.run_until_parked();
        let labels = view.read_with(cx, |v, cx| {
            let tree = v.tree.read(cx);
            [query_id(&refunds, 1), query_id(&refunds, 2)].map(|id| tree.index_of(&id).and_then(|ix| tree.entry(ix)).map(|e| e.item().label.to_string()))
        });
        assert_eq!(labels, [Some("Query 1".to_string()), Some("Refunds without a matching payment".to_string())]);
        // Query N is a label only: the file is unchanged.
        assert_eq!(std::fs::read_to_string(&refunds).unwrap(), "select 1;\n-- jnana: Refunds without a matching payment\nselect 2;\n");
    }

    #[gpui_kit::test]
    fn new_script_creates_opens_and_rejects_a_taken_name(cx: &mut TestAppContext) {
        let (_, view, jnana) = boot(cx);
        let opened = Rc::new(RefCell::new(Vec::new()));
        let sink = opened.clone();
        cx.update(|cx| {
            cx.subscribe(&view, move |_, event: &jnana_ui::intent::Intent, _| sink.borrow_mut().push(event.clone())).detach();
        });
        let result = view.update(cx, |v, cx| v.apply_name(&NameAction::NewScript(jnana.clone()), "daily", cx));
        assert!(result.is_ok());
        assert!(jnana.join("daily.sql").is_file());
        let taken = view.update(cx, |v, cx| v.apply_name(&NameAction::NewScript(jnana.clone()), "a", cx));
        assert!(taken.is_err(), "a.sql exists");
        cx.run_until_parked();
        assert_eq!(
            opened.borrow().as_slice(),
            [jnana_ui::intent::Intent::OpenFile { path: jnana.join("daily.sql"), connection: None }]
        );
        assert!(has(&view, cx, script_id(&jnana.join("daily.sql"))));

        let renamed = view.update(cx, |v, cx| v.apply_name(&NameAction::Rename(jnana.join("daily.sql")), "weekly", cx));
        assert!(renamed.is_ok());
        assert!(jnana.join("weekly.sql").is_file() && !jnana.join("daily.sql").exists());
    }

    #[gpui_kit::test]
    fn enter_in_the_rename_dialog_renames(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt as _;
        let (window, view, jnana) = boot(cx);
        let from = jnana.join("a.sql");
        let renamed = Rc::new(RefCell::new(Vec::new()));
        let sink = renamed.clone();
        cx.update(|cx| {
            cx.subscribe(&view, move |_, event: &ScriptsViewEvent, _| sink.borrow_mut().push(event.clone())).detach();
        });
        let v = view.clone();
        let ask = from.clone();
        cx.update_window(window, move |_, window, cx| v.update(cx, |v, cx| v.ask_name(NameAction::Rename(ask), window, cx)))
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.input("b", cx);
            window.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let to = jnana.join("b.sql");
        assert!(to.is_file() && !from.exists(), "Enter renames the script");
        assert!(has(&view, cx, script_id(&to)), "the tree lists the new name");
        assert!(!has(&view, cx, script_id(&from)), "and not the old one");
        assert_eq!(view.read_with(cx, |v, cx| v.selected_path(cx)), Some(to.clone()), "the renamed row is selected");
        assert_eq!(renamed.borrow().as_slice(), [ScriptsViewEvent::Renamed { from, to }]);
    }

    #[gpui_kit::test]
    fn enter_with_a_taken_name_keeps_the_dialog_open_and_says_why(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt as _;
        let (window, view, jnana) = boot(cx);
        let from = jnana.join("a.sql");
        std::fs::write(jnana.join("taken.sql"), "").unwrap();
        let v = view.clone();
        let ask = from.clone();
        cx.update_window(window, move |_, window, cx| v.update(cx, |v, cx| v.ask_name(NameAction::Rename(ask), window, cx)))
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.input("taken", cx)).unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.press("enter", cx)).unwrap();
        cx.run_until_parked();
        assert!(from.is_file(), "nothing is renamed");
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("scripts-name-ok").is_some(), "the dialog stays open");
            assert_eq!(window.find("scripts-name-error").label(), Some("“taken.sql” already exists in this folder."));
        })
        .unwrap();
    }

    /// Phase 23 (board q23-move-to): Move to… lists the connection's folder
    /// and its subfolders, the file's own as current; Move is off until a
    /// folder is picked; Move puts the file there, as a rename across
    /// folders (tabs follow, the tree shows it, selected).
    #[gpui_kit::test]
    fn move_to_moves_the_script_into_the_picked_folder(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt as _;
        let (window, view, jnana) = boot(cx);
        let from = jnana.join("a.sql");
        let moved = Rc::new(RefCell::new(Vec::new()));
        let sink = moved.clone();
        cx.update(|cx| {
            cx.subscribe(&view, move |_, event: &ScriptsViewEvent, _| sink.borrow_mut().push(event.clone())).detach();
        });
        let v = view.clone();
        let ask = from.clone();
        cx.update_window(window, move |_, window, cx| v.update(cx, |v, cx| v.ask_move(&ask, window, cx))).unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find(("folder-picker-row", 2usize)).is_some() && window.try_find(("folder-picker-row", 3usize)).is_none(), "the folder, shop and shop/public");
            assert!(window.try_find("folder-picker-current-0").is_some(), "the file's own folder says current");
            assert!(window.try_find("folder-picker-current-1").is_none());
            assert_eq!(window.find("folder-picker-ok").disabled(), Some(true), "Move is off until a folder is picked");
            window.click(("folder-picker-row", 0usize), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("folder-picker-ok").disabled(), Some(true), "its own folder can't be picked");
            window.click(("folder-picker-row", 1usize), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("folder-picker-ok", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let to = jnana.join("shop/a.sql");
        assert!(to.is_file() && !from.exists(), "Move moved the file");
        assert_eq!(moved.borrow().as_slice(), [ScriptsViewEvent::Renamed { from, to: to.clone() }], "open tabs follow");
        assert!(has(&view, cx, script_id(&to)), "the tree shows it in its new folder");
        assert_eq!(view.read_with(cx, |v, cx| v.selected_path(cx)), Some(to));
    }

    /// A file of that name in the folder already: nothing moves, and the
    /// message says why.
    #[test]
    fn a_move_onto_a_taken_name_is_refused() {
        let dir = std::env::temp_dir().join(format!("jnana-move-{}", Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a.sql"), "SELECT 1;").unwrap();
        std::fs::write(dir.join("sub/a.sql"), "SELECT 2;").unwrap();
        assert_eq!(crate::move_script(&dir.join("a.sql"), &dir.join("sub")), Err("“a.sql” already exists in that folder.".to_string()));
        assert_eq!(crate::move_script(&dir.join("a.sql"), &dir), Err("“a.sql” is already in that folder.".to_string()));
        assert!(dir.join("a.sql").is_file());
        std::fs::remove_file(dir.join("sub/a.sql")).unwrap();
        assert_eq!(crate::move_script(&dir.join("a.sql"), &dir.join("sub")), Ok(dir.join("sub/a.sql")));
        let folders: Vec<usize> = folder_choices(std::slice::from_ref(&dir)).into_iter().map(|(_, d)| d).collect();
        assert_eq!(folders, [0, 1], "the folder, then its subfolder");
    }

    #[gpui_kit::test]
    fn a_folder_renamed_elsewhere_keeps_its_branches_open(cx: &mut TestAppContext) {
        let (_, view, jnana) = boot(cx);
        let (from, to) = (jnana.join("shop"), jnana.join("store"));
        let orders = from.join("public/orders.sql");
        view.update(cx, |v, cx| v.reveal(Some(&orders), cx));
        cx.run_until_parked();
        // A tab's Rename (or any other part of Jnana) renames on disk and says so.
        crate::rename_entry(&from, "store").unwrap();
        cx.update(|cx| crate::note_renamed(&from, &to, cx));
        cx.run_until_parked();
        let moved = to.join("public/orders.sql");
        assert!(has(&view, cx, script_id(&moved)), "the branch stays open under its new name");
        assert!(!has(&view, cx, folder_id(&from)));
        assert_eq!(view.read_with(cx, |v, cx| v.selected_path(cx)), Some(moved));
    }

    #[gpui_kit::test]
    fn added_folders_are_per_connection_and_removed_without_touching_disk(cx: &mut TestAppContext) {
        let (_, view, jnana) = boot(cx);
        let conn = fixture().conn;
        let repo = jnana.parent().unwrap().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(repo.join("r.sql"), "").unwrap();
        cx.update(|cx| Scripts::global(cx).update(cx, |s, cx| s.add_folder(conn, repo.clone(), cx)));
        cx.run_until_parked();
        assert!(has(&view, cx, script_id(&repo.join("r.sql"))));
        view.update(cx, |v, cx| v.remove_root(&repo, cx));
        cx.run_until_parked();
        assert!(!has(&view, cx, root_id(&repo)));
        assert!(repo.join("r.sql").is_file());
        let other = cx.update(|cx| Scripts::global(cx).read(cx).folders(Uuid::new_v4()));
        assert_eq!(other.len(), 1, "another connection lists only its Jnana folder");
    }
}
