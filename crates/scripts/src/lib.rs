//! Scripts: per-connection folders of `.sql` files (see docs/PHASE2.md).
//!
//! - [`Scripts`] is the app-wide model: each connection's folders (its Jnana
//!   folder, `<root>/<connection name>`, then the folders the user added), the
//!   save-new mode and the Jnana folder root, persisted in `scripts.json` in
//!   Jnana's settings directory.
//! - [`parse_header`] / [`write_header`] read and write the first line that
//!   ties a table tab's script to its table.
//! - [`Autosaver`] writes a tab's file as the user types; [`watch`] reports
//!   changes made to it elsewhere.
//! - [`ScriptsView`] is the sidebar's Scripts view.

mod autosave;
mod fsio;
mod header;
pub mod import;
pub mod paths;
mod scan;
mod settings;
mod view;
mod watch;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, Global, Subscription};
use jnana_connections::{ProfileEvent, ProfileStore};
use uuid::Uuid;

pub use autosave::{AutosaveEvent, Autosaver, BOM, NOT_UTF8, SaveState, has_bom, not_utf8, read_script, removing, without_bom, write_script};
pub use fsio::canonical;
pub use header::{ScriptHeader, parse_header, write_header};
pub use settings::SaveNewMode;
pub use view::{SCRIPTS_TREE_CONTEXT, ScriptsView, ScriptsViewEvent};
pub use watch::{DiskChange, FileWatch, forget_contents, move_contents, note_contents, watch};

struct GlobalScripts(Entity<Scripts>);
impl Global for GlobalScripts {}

/// Creates the [`Scripts`] global and binds the Scripts view's keys. Call
/// once at startup, after `jnana_connections::init`.
pub fn init(cx: &mut App) {
    if cx.has_global::<GlobalScripts>() {
        return;
    }
    let dir = jnana_db::Store::default_dir().ok();
    let scripts = cx.new(|cx| Scripts::new(dir, cx));
    cx.set_global(GlobalScripts(scripts));
    view::bind_keys(cx);
}

/// What a version of Jnana leaves in its settings folder once it has run.
const EARLIER_USE: [&str; 12] = [
    settings::SETTINGS_FILE,
    "connections.json",
    "session.txt",
    "history.db",
    "history.jsonl",
    "preferences.json",
    "recent-hosts.json",
    "favorites.json",
    "column-pins.json",
    "hint-uses.json",
    "connection-links.json",
    "scratch",
];

/// Call before anything of this run is written in the settings folder `dir`.
/// A first start (nothing of Jnana's there) is remembered in `scripts.json`,
/// so the default Jnana folder, in the person's Documents, is left alone
/// until it is used. Anyone who used Jnana before, and any doubt, reads it as
/// ever.
pub fn mark_first_start(dir: &Path) {
    if EARLIER_USE.iter().any(|sign| !matches!(dir.join(sign).try_exists(), Ok(false))) {
        return;
    }
    let first = settings::Settings { default_root_used: Some(false), ..Default::default() };
    if let Err(e) = std::fs::create_dir_all(dir).map_err(anyhow::Error::from).and_then(|()| first.save(dir)) {
        // Unmarked: read as ever.
        log::warn!("scripts: couldn’t mark the first start: {e:#}");
    }
}

/// What changed in [`Scripts`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptsEvent {
    /// The connection's folder list changed: a folder was added or removed,
    /// or its Jnana folder moved (new root, renamed connection). `None`:
    /// every connection's.
    FoldersChanged(Option<Uuid>),
    /// Read the connection's folders from disk again.
    Refresh(Uuid),
    /// Jnana wrote this file (autosave, a first save or Save as).
    FileWritten(PathBuf),
    /// Jnana renamed this script or folder (the Scripts view, or a script
    /// tab's Rename or first save).
    Renamed { from: PathBuf, to: PathBuf },
    /// The save-new mode changed.
    SaveNewModeChanged,
}

/// One folder in a connection's Scripts view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptFolder {
    path: PathBuf,
    jnana: bool,
}

impl ScriptFolder {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether this is the connection's Jnana folder (always listed first,
    /// never removed).
    pub fn is_jnana(&self) -> bool {
        self.jnana
    }
}

/// The app-wide scripts model; see the crate docs.
pub struct Scripts {
    settings: settings::Settings,
    /// Where `scripts.json` lives; `None` keeps settings in memory only.
    dir: Option<PathBuf>,
    /// Connection names, for the Jnana folders.
    names: HashMap<Uuid, String>,
    save_error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ScriptsEvent> for Scripts {}

impl Scripts {
    /// The model with its settings in `dir` (`None`: in memory only).
    pub fn new(dir: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        let (settings, save_error) = match dir.as_deref().map(settings::Settings::load) {
            Some(Ok(s)) => (s, None),
            Some(Err(e)) => {
                log::warn!("scripts: {e:#}");
                (settings::Settings::default(), Some(format!("{e:#}")))
            }
            None => (settings::Settings::default(), None),
        };
        let profiles = ProfileStore::global(cx);
        let subscriptions = vec![cx.subscribe(&profiles, |this, profiles, event, cx| {
            if matches!(event, ProfileEvent::Changed) {
                let names = Self::read_names(&profiles, cx);
                let changed: Vec<Uuid> = names
                    .iter()
                    .filter(|(id, name)| this.names.get(*id) != Some(*name))
                    .map(|(id, _)| *id)
                    .collect();
                this.names = names;
                for id in changed {
                    cx.emit(ScriptsEvent::FoldersChanged(Some(id)));
                }
            }
        })];
        let names = Self::read_names(&profiles, cx);
        Self { settings, dir, names, save_error, _subscriptions: subscriptions }
    }

    fn read_names(profiles: &Entity<ProfileStore>, cx: &App) -> HashMap<Uuid, String> {
        profiles.read(cx).profiles().iter().map(|p| (p.id, p.display_name())).collect()
    }

    pub fn global(cx: &App) -> Entity<Scripts> {
        cx.global::<GlobalScripts>().0.clone()
    }

    pub fn try_global(cx: &App) -> Option<Entity<Scripts>> {
        cx.try_global::<GlobalScripts>().map(|g| g.0.clone())
    }

    fn save(&mut self) {
        let Some(dir) = &self.dir else { return };
        self.save_error = self.settings.save(dir).err().map(|e| {
            log::warn!("scripts: {e:#}");
            format!("Couldn’t save script settings: {e:#}")
        });
    }

    // ---------------------------------------------------------------------
    // Folders
    // ---------------------------------------------------------------------

    /// Whether `folder` may be read unasked. The default Jnana folder is in
    /// the person's Documents, which macOS asks about: it is left alone
    /// until Jnana has written there or the person opened it.
    pub fn may_read(&self, folder: &Path) -> bool {
        self.settings.default_root_used != Some(false) || !paths::is_inside(folder, &paths::default_root())
    }

    /// `path` was written or opened: when it is in the default Jnana folder,
    /// that folder is in use from now on.
    pub fn use_folder(&mut self, path: &Path, cx: &mut Context<Self>) {
        if !self.may_read(path) {
            self.settings.default_root_used = Some(true);
            self.save();
            cx.emit(ScriptsEvent::FoldersChanged(None));
            cx.notify();
        }
    }

    /// The connection's folders: its Jnana folder first, then the folders the
    /// user added, in the order added.
    pub fn folders(&self, conn: Uuid) -> Vec<ScriptFolder> {
        let mut out = vec![ScriptFolder { path: self.jnana_folder_of(conn), jnana: true }];
        out.extend(self.settings.folders(conn).iter().map(|p| ScriptFolder { path: p.clone(), jnana: false }));
        out
    }

    /// Lists `path` for this connection only. Listing it twice, or listing
    /// the Jnana folder, does nothing.
    pub fn add_folder(&mut self, conn: Uuid, path: PathBuf, cx: &mut Context<Self>) {
        let jnana = self.jnana_folder_of(conn);
        // The person picked it.
        self.use_folder(&path, cx);
        if self.settings.add_folder(conn, path, &jnana) {
            self.save();
            cx.emit(ScriptsEvent::FoldersChanged(Some(conn)));
        }
    }

    /// Unlists `path` for this connection. Nothing on disk is touched.
    pub fn remove_folder(&mut self, conn: Uuid, path: &Path, cx: &mut Context<Self>) {
        if self.settings.remove_folder(conn, path) {
            self.save();
            cx.emit(ScriptsEvent::FoldersChanged(Some(conn)));
        }
    }

    /// Phase 15c: the folders listed for a merged-away connection `from` are
    /// added to `to`'s (those it doesn't list already). `from` keeps its
    /// list so an Undo finds it; returns the folders added to `to`, for
    /// [`Self::unmerge_folders`].
    ///
    /// `from`'s own Jnana folder (`<root>/<its name>/`) is listed too when it
    /// exists and the merged name leads elsewhere, so its scripts stay in
    /// reach whichever name the merge kept. Called on `Merged`, before the
    /// store's `Changed` drops `from`'s name from the cache.
    pub fn merge_folders(&mut self, from: Uuid, to: Uuid, cx: &mut Context<Self>) -> Vec<PathBuf> {
        // The merged profile's name is live in the store already.
        let jnana = self.jnana_folder(to, cx);
        let mut from_folders = Vec::new();
        if let Some(name) = self.names.get(&from) {
            let own = paths::jnana_folder_in(&self.settings.root(), name);
            if self.may_read(&own) && own.is_dir() {
                from_folders.push(own);
            }
        }
        from_folders.extend(self.settings.folders(from).iter().cloned());
        let added: Vec<PathBuf> = from_folders.into_iter().filter(|p| self.settings.add_folder(to, p.clone(), &jnana)).collect();
        if !added.is_empty() {
            self.save();
            cx.emit(ScriptsEvent::FoldersChanged(Some(to)));
        }
        added
    }

    /// Undo of [`Self::merge_folders`]: `added` is unlisted for `to` again.
    pub fn unmerge_folders(&mut self, to: Uuid, added: &[PathBuf], cx: &mut Context<Self>) {
        let mut changed = false;
        for p in added {
            changed |= self.settings.remove_folder(to, p);
        }
        if changed {
            self.save();
            cx.emit(ScriptsEvent::FoldersChanged(Some(to)));
        }
    }

    /// Asks every Scripts view showing the connection to read its folders
    /// from disk again.
    pub fn refresh(&mut self, conn: Uuid, cx: &mut Context<Self>) {
        cx.emit(ScriptsEvent::Refresh(conn));
    }

    /// The connection's name, as its Jnana folder is named.
    pub fn connection_name(&self, conn: Uuid) -> String {
        self.names.get(&conn).cloned().unwrap_or_else(|| conn.to_string())
    }

    fn jnana_folder_of(&self, conn: Uuid) -> PathBuf {
        paths::jnana_folder_in(&self.settings.root(), &self.connection_name(conn))
    }

    /// `<root>/<connection name>/`.
    pub fn jnana_folder(&self, conn: Uuid, cx: &App) -> PathBuf {
        // The live name, in case the rename has not reached us yet.
        let name = ProfileStore::global(cx)
            .read(cx)
            .profile(conn)
            .map(|p| p.display_name())
            .unwrap_or_else(|| self.connection_name(conn));
        paths::jnana_folder_in(&self.settings.root(), &name)
    }

    /// A new script in the connection's Jnana folder named after the tab:
    /// `Query 3.sql`, or `Query 3 (2).sql` when that name is taken.
    pub fn new_script_path(&self, conn: Uuid, title: &str, cx: &App) -> PathBuf {
        paths::unique_script_path(&self.jnana_folder(conn, cx), title, |p| p.exists())
    }

    /// A new tab's script when Jnana names it (`Query N`): `Query N.sql`,
    /// or, when taken (a file from an earlier session), the next number
    /// free in the folder, so names never double up as `Query 2 (2).sql`.
    pub fn new_auto_script_path(&self, conn: Uuid, number: usize, cx: &App) -> PathBuf {
        paths::next_query_path(&self.jnana_folder(conn, cx), number, |p| p.exists())
    }

    // ---------------------------------------------------------------------
    // Settings
    // ---------------------------------------------------------------------

    pub fn save_new_mode(&self) -> SaveNewMode {
        self.settings.save_new
    }

    pub fn set_save_new_mode(&mut self, mode: SaveNewMode, cx: &mut Context<Self>) {
        if self.settings.save_new != mode {
            self.settings.save_new = mode;
            self.save();
            cx.emit(ScriptsEvent::SaveNewModeChanged);
            cx.notify();
        }
    }

    /// The Jnana folder root (`~/Documents/Jnana` unless the user chose one).
    pub fn root(&self) -> PathBuf {
        self.settings.root()
    }

    /// The root when the user has not chosen one.
    pub fn default_root() -> PathBuf {
        paths::default_root()
    }

    /// Sets the Jnana folder root; `None` goes back to the default. Existing
    /// files stay where they are.
    pub fn set_root(&mut self, root: Option<PathBuf>, cx: &mut Context<Self>) {
        let root = root.map(|r| paths::normalize(&r)).filter(|r| *r != paths::default_root());
        if self.settings.root != root {
            self.settings.root = root;
            self.save();
            cx.emit(ScriptsEvent::FoldersChanged(None));
            cx.notify();
        }
    }
}

/// Tells the Scripts views that Jnana wrote `path`, so a new file shows up
/// in its folder at once.
pub fn note_written(path: &Path, cx: &mut App) {
    if let Some(scripts) = Scripts::try_global(cx) {
        let path = path.to_path_buf();
        scripts.update(cx, |s, cx| {
            s.use_folder(&path, cx);
            cx.emit(ScriptsEvent::FileWritten(path));
        });
    }
}

/// Tells the Scripts views that Jnana renamed `from` to `to`, so the tree
/// shows the new name at once and keeps it open and selected.
pub fn note_renamed(from: &Path, to: &Path, cx: &mut App) {
    if let Some(scripts) = Scripts::try_global(cx) {
        let (from, to) = (from.to_path_buf(), to.to_path_buf());
        scripts.update(cx, |_, cx| cx.emit(ScriptsEvent::Renamed { from, to }));
    }
}

/// Renames the script at `from` to the name the user typed (`.sql` added
/// when it has no extension), in the same folder, and returns its new path
/// (`from` itself when the name did not change). `Err` is the message for
/// the name dialog: an empty or path-like name, a name already taken, or the
/// file system's refusal. A change of case alone is allowed.
pub fn rename_script(from: &Path, typed: &str) -> Result<PathBuf, String> {
    let name = paths::script_file_name(typed).ok_or_else(|| "Enter a name without slashes.".to_string())?;
    rename_entry(from, &name)
}

/// Renames the file or folder at `from` to `name` in the same folder; see
/// [`rename_script`].
pub(crate) fn rename_entry(from: &Path, name: &str) -> Result<PathBuf, String> {
    let to = from.parent().map(Path::to_path_buf).unwrap_or_default().join(name);
    if to == from {
        return Ok(to);
    }
    // A rename that only changes case is allowed on case-insensitive disks.
    let case_only = from.to_string_lossy().to_lowercase() == to.to_string_lossy().to_lowercase();
    if to.exists() && !case_only {
        return Err(format!("“{name}” already exists in this folder."));
    }
    std::fs::rename(from, &to).map_err(|e| format!("Couldn’t rename: {}", jnana_ui::io_words(&e)))?;
    // What Jnana knew of the file is now true of its new path.
    move_contents(from, &to);
    Ok(to)
}

/// Moves the script at `from` into the folder `to_dir`, keeping its name
/// (phase 23: Move to…, a drag onto a folder, and the agent's
/// `move_file`), and returns its new path. `Err` is the message the user
/// or the agent reads: the folder it is already in, a name already taken
/// there, a folder that isn't one, or the file system's refusal.
pub fn move_script(from: &Path, to_dir: &Path) -> Result<PathBuf, String> {
    let name = from.file_name().ok_or_else(|| "That isn’t a file.".to_string())?;
    let shown = name.to_string_lossy().into_owned();
    if from.parent().is_some_and(|p| paths::same_path(p, to_dir)) {
        return Err(format!("“{shown}” is already in that folder."));
    }
    if !to_dir.is_dir() {
        return Err(format!("{} isn’t a folder.", paths::display_path(to_dir)));
    }
    let to = to_dir.join(name);
    if to.exists() {
        return Err(format!("“{shown}” already exists in that folder."));
    }
    std::fs::rename(from, &to).map_err(|e| format!("Couldn’t move it: {}", jnana_ui::io_words(&e)))?;
    // What Jnana knew of the file is now true of its new path.
    move_contents(from, &to);
    Ok(to)
}

/// Whether the script at `path` is a table tab's script, and for which table
/// (reads its first line).
pub fn read_table_header(path: &Path) -> Option<ScriptHeader> {
    match scan::script_kind(path) {
        scan::EntryKind::TableScript(header) => Some(header),
        _ => None,
    }
}

/// `path` for display, with the home folder written as `~`.
pub fn display_path(path: &Path) -> String {
    paths::display_path(path)
}
