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
//!
//! This file owns the view's state and public API: the `ScriptsView` struct,
//! what a row and a menu target are, the node ids and the small shared
//! helpers. Its parts live in the children:
//! - `sync`: folder listings, the filter's search and statements read from
//!   disk, and the events that keep them current.
//! - `tree`: builds the tree items from those listings.
//! - `commands`: what the rows and menus do (open, rename, trash, duplicate,
//!   add and remove folders, ask for a name).
//! - `moving`: Move to…, its picker and dragging a script onto a folder.
//! - `render`: the header, the messages and the tree with its menus.
//! - `rows`: each row and the "⋯" and context menu.
//!
//! Not here: reading folders (the crate's `scan`), watching them (`watch`),
//! the file operations themselves (the crate root).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, WindowExt as _, h_flex, v_flex,
    button::{Button, ButtonVariants as _},
    dialog::DialogFooter,
    input::{Input, InputEvent, InputState},
    list::ListItem,
    menu::{PopupMenu, PopupMenuItem},
    notification::Notification,
    tooltip::Tooltip,
    tree::{Tree, TreeEntry, TreeItem, TreeState},
};
use gpui_kit::{
    Anchor, AnyElement, App, AppContext as _, ClickEvent, Context, ElementId, Entity, EventEmitter, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window, actions, div,
    prelude::FluentBuilder as _, rems,
};
use jnana_db::ObjectKind;
use jnana_ui::system::{FolderPicker, FolderRow, GroupRow, IconButton, ListRow, MarkColumn, MenuRow, ObjectMark, Tone, open_folder_picker};
use jnana_ui::{AppIcon, actions::key_binding};
use uuid::Uuid;

use crate::scan::{Entry, EntryKind, Listing, QueryEntry};
use crate::watch::FolderWatcher;
use crate::{ScriptFolder, ScriptHeader, Scripts, ScriptsEvent, paths, scan};

mod commands;
mod moving;
mod render;
mod rows;
mod sync;
mod tree;

use moving::{DragGhost, DraggedScript, MovePick};
#[cfg(test)]
use moving::folder_choices;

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

const SEP: char = '\u{1f}';

/// Folders watched at most for the filter's matches.
const MAX_FILTER_WATCHED: usize = 200;

/// Characters of a folder's location shown beside its name; longer ones lose
/// their middle ("~/repos/…/reports").
const ROOT_META_CHARS: usize = 24;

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
    /// Where the selected row is, for ⇧F10.
    menu_anchor: jnana_ui::ItemAnchor,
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
                        // Looking for a script is asking to read them.
                        if !this.query.is_empty() {
                            this.use_shown_folders(cx);
                        }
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
            menu_anchor: Default::default(),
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

    /// The person asked for the connection's folders: they may be read.
    fn use_shown_folders(&mut self, cx: &mut Context<Self>) {
        let Some(conn) = self.connection else { return };
        self.scripts.update(cx, |s, cx| {
            for folder in s.folders(conn) {
                s.use_folder(folder.path(), cx);
            }
        });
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

    /// A settings folder of its own, holding `files`, as a start finds it.
    fn settings_with(files: &[(&str, &str)]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("jnana-first-start-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, text) in files {
            std::fs::write(dir.join(name), text).unwrap();
        }
        crate::mark_first_start(&dir);
        dir
    }

    // Paths only below: nothing in the person's Documents is touched.

    #[gpui_kit::test]
    fn a_first_start_leaves_the_default_folder_alone_until_it_is_used(cx: &mut TestAppContext) {
        boot(cx);
        let folder = Scripts::default_root().join("shop");
        let elsewhere = std::env::temp_dir().join("scripts");
        let dir = settings_with(&[]);
        // The second start of the same new person: still not used.
        std::fs::write(dir.join("session.txt"), "").unwrap();
        crate::mark_first_start(&dir);
        cx.update(|cx| {
            let scripts = cx.new(|cx| Scripts::new(Some(dir.clone()), cx));
            assert!(!scripts.read(cx).may_read(&folder));
            assert!(scripts.read(cx).may_read(&elsewhere), "a folder the person chose");
            scripts.update(cx, |s, cx| s.use_folder(&folder.join("Query 1.sql"), cx));
            assert!(scripts.read(cx).may_read(&folder));
            let again = cx.new(|cx| Scripts::new(Some(dir.clone()), cx));
            assert!(again.read(cx).may_read(&folder), "remembered");
        });
    }

    #[gpui_kit::test]
    fn after_an_update_the_default_folder_is_read_as_before(cx: &mut TestAppContext) {
        boot(cx);
        let folder = Scripts::default_root().join("shop");
        for left in [
            ("session.txt", ""),
            ("connections.json", "[]"),
            ("history.db", ""),
            ("scripts.json", r#"{"save_new":"ask"}"#),
            // Unreadable: in doubt, read.
            ("scripts.json", "not json"),
        ] {
            let dir = settings_with(&[left]);
            cx.update(|cx| {
                let scripts = cx.new(|cx| Scripts::new(Some(dir), cx));
                assert!(scripts.read(cx).may_read(&folder), "{left:?}");
            });
        }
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
    fn rows_name_themselves_for_assistive_technology(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt as _;
        let (window, _view, jnana) = boot(cx);
        let (root, shop, script) = (root_id(&jnana), folder_id(&jnana.join("shop")), script_id(&jnana.join("a.sql")));
        cx.update_window(window, move |_, window, cx| {
            window.render_frame(cx);
            let label = |id: &SharedString| window.find(format!("scripts-row-label-{id}")).label().map(str::to_string);
            let root_label = label(&root).unwrap_or_default();
            assert!(root_label.starts_with("Folder ") && root_label.contains(" items, open"), "the connection folder reads as an open group with its count: {root_label}");
            let shop_label = label(&shop).unwrap_or_default();
            assert_eq!(shop_label, "Folder shop, folded, not opened yet", "a closed folder says it was not read");
            assert_eq!(label(&script).as_deref(), Some("a.sql"), "a script reads as its file name");
        })
        .unwrap();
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
