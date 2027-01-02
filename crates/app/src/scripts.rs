//! The shell's side of scripts: everything the workspace needs from
//! `jnana-scripts` (the Scripts global, its sidebar view, the save mode) and
//! from file-backed query tabs (open, the tab's file, save, save as), in one
//! place, so the workspace never reaches into either directly.
//!

use std::path::{Path, PathBuf};

use gpui_kit::{App, AppContext as _, Entity, Window};
use jnana_query::{QueryTab, SaveOutcome};
use jnana_scripts::Scripts;
use uuid::Uuid;

pub use jnana_scripts::{SaveNewMode, ScriptsView, ScriptsViewEvent};

/// Notes a first start, before this run writes anything in the settings
/// folder (see [`jnana_scripts::mark_first_start`]).
pub fn mark_first_start() {
    if let Ok(dir) = jnana_db::Store::default_dir() {
        jnana_scripts::mark_first_start(&dir);
    }
}

/// Sets up scripts. Call once at startup, after `jnana_connections::init`.
pub fn init(cx: &mut App) {
    jnana_scripts::init(cx);
}

pub fn save_new_mode(cx: &App) -> SaveNewMode {
    Scripts::try_global(cx).map(|s| s.read(cx).save_new_mode()).unwrap_or_default()
}

pub fn set_save_new_mode(mode: SaveNewMode, cx: &mut App) {
    Scripts::global(cx).update(cx, |s, cx| s.set_save_new_mode(mode, cx));
    cx.refresh_windows();
}

/// The root of every connection's Jnana folder (`~/Documents/Jnana` unless
/// Preferences › Scripts chose another).
pub fn jnana_root(cx: &App) -> PathBuf {
    Scripts::try_global(cx).map(|s| s.read(cx).root()).unwrap_or_else(Scripts::default_root)
}

pub fn set_jnana_root(root: PathBuf, cx: &mut App) {
    Scripts::global(cx).update(cx, |s, cx| s.set_root(Some(root), cx));
    cx.refresh_windows();
}

/// The connection's own Jnana folder: `<root>/<connection name>/`.
pub fn jnana_folder(connection: Uuid, cx: &App) -> PathBuf {
    Scripts::global(cx).read(cx).jnana_folder(connection, cx)
}

/// Lists a folder in the connection's Scripts view (per connection).
pub fn add_folder(connection: Uuid, path: PathBuf, cx: &mut App) {
    Scripts::global(cx).update(cx, |s, cx| s.add_folder(connection, path, cx));
}

/// The connection's folders: its Jnana folder first, then the ones added.
pub fn folders(connection: Uuid, cx: &App) -> Vec<PathBuf> {
    Scripts::global(cx).read(cx).folders(connection).iter().map(|f| f.path().to_path_buf()).collect()
}

/// [`folders`] without any that must not be read unasked
/// ([`Scripts::may_read`]): what ⌘K walks.
pub fn readable_folders(connection: Uuid, cx: &App) -> Vec<PathBuf> {
    let scripts = Scripts::global(cx).read(cx);
    scripts.folders(connection).iter().map(|f| f.path().to_path_buf()).filter(|p| scripts.may_read(p)).collect()
}

/// Reads the connection's folders again from disk.
pub fn refresh(connection: Uuid, cx: &mut App) {
    Scripts::global(cx).update(cx, |s, cx| s.refresh(connection, cx));
}

/// A file name for `title`: path separators and other characters a file
/// system refuses become `_`.
pub fn sanitize(title: &str) -> String {
    let name: String =
        title.chars().map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c }).collect();
    let name = name.trim().trim_start_matches('.').to_string();
    if name.is_empty() { "Untitled".into() } else { name }
}

/// A script's file name as the name dialog shows it: `.sql` dropped.
pub fn name_without_extension(name: &str) -> String {
    jnana_scripts::paths::strip_sql_extension(name).to_string()
}

/// `path` for display, with the home folder written as `~`.
pub fn display_path(path: &Path) -> String {
    jnana_scripts::display_path(path)
}

// ---------------------------------------------------------------------------
// File-backed query tabs (the editor's QueryTab file API)
// ---------------------------------------------------------------------------

/// Opens `path` in a new query tab on `connection`: a table tab when its
/// header names a table of this connection, else a regular tab titled with
/// the file name. A file that cannot be read opens a tab that says why.
pub fn open_file_tab(path: &Path, connection: Uuid, window: &mut Window, cx: &mut App) -> Entity<QueryTab> {
    let path = path.to_path_buf();
    // Reading it asks for its folder where the system asks: no reason to
    // leave the rest of that folder unread after.
    if let Some(scripts) = Scripts::try_global(cx) {
        scripts.update(cx, |s, cx| s.use_folder(&path, cx));
    }
    cx.new(|cx| QueryTab::open_file(path, connection, window, cx))
}

/// [`open_file_tab`] with the file already read.
pub(crate) fn open_read_tab(path: &Path, read: std::io::Result<String>, connection: Uuid, window: &mut Window, cx: &mut App) -> Entity<QueryTab> {
    let path = path.to_path_buf();
    if let Some(scripts) = Scripts::try_global(cx) {
        scripts.update(cx, |s, cx| s.use_folder(&path, cx));
    }
    cx.new(|cx| QueryTab::open_read(path, read, connection, window, cx))
}

/// The file the tab shows, if it has one.
pub fn tab_file(tab: &Entity<QueryTab>, cx: &App) -> Option<PathBuf> {
    tab.read(cx).file_path().map(Path::to_path_buf)
}

/// Whether the tab carries the unsaved dot (a save pending or failed).
pub fn is_unsaved(tab: &Entity<QueryTab>, cx: &App) -> bool {
    tab.read(cx).is_unsaved(cx)
}

/// Whether closing the tab should ask first: Ask mode, a regular tab never
/// saved, with something in it.
pub fn needs_close_prompt(tab: &Entity<QueryTab>, cx: &App) -> bool {
    let t = tab.read(cx);
    t.needs_location(cx) || t.gone_with_text(cx)
}

/// Writes the tab's pending edit now (⌘S, Save all, quitting): `Ok(true)`
/// when something was written, `Ok(false)` when there was nothing to write
/// or the tab still needs a location (Ask mode).
pub fn save_now(tab: &Entity<QueryTab>, cx: &mut App) -> anyhow::Result<bool> {
    match tab.update(cx, |tab, cx| tab.save_now(cx)) {
        SaveOutcome::Saved => Ok(true),
        SaveOutcome::NothingToSave | SaveOutcome::NeedsLocation => Ok(false),
        SaveOutcome::Failed(reason) => Err(anyhow::anyhow!(reason)),
    }
}

/// Saves the tab to `path` and makes it the tab's file from now on.
pub fn save_tab_as(tab: &Entity<QueryTab>, path: &Path, cx: &mut App) -> anyhow::Result<()> {
    let path = path.to_path_buf();
    match tab.update(cx, |tab, cx| tab.save_as(path, cx)) {
        SaveOutcome::Failed(reason) => Err(anyhow::anyhow!(reason)),
        _ => Ok(()),
    }
}

/// A rename in the Scripts view: tabs showing `from`, or a file under it
/// when a folder was renamed, follow to the new path.
pub fn follow_rename(tabs: &[Entity<QueryTab>], from: &Path, to: &Path, cx: &mut App) {
    for tab in tabs {
        let Some(path) = tab_file(tab, cx) else { continue };
        let Some(moved) = moved_path(&path, from, to) else { continue };
        tab.update(cx, |tab, cx| tab.set_file_path(moved, cx));
    }
}

/// Moved to the Trash in the Scripts view: tabs showing `path` (or a file
/// under it) keep their text, unsaved, without a file.
pub fn detach_trashed(tabs: &[Entity<QueryTab>], path: &Path, cx: &mut App) {
    for tab in tabs {
        if tab_file(tab, cx).is_some_and(|p| p.starts_with(path)) {
            tab.update(cx, |tab, cx| tab.detach_file(cx));
        }
    }
}

/// Where `path` is after `from` was renamed to `to`; `None` when it is not
/// `from` or under it.
fn moved_path(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(from).ok()?;
    Some(if rest.as_os_str().is_empty() { to.to_path_buf() } else { to.join(rest) })
}

/// The name a never-saved tab's save dialog suggests: its title, `.sql`.
pub fn suggested_name(tab: &Entity<QueryTab>, cx: &App) -> String {
    let title = tab.read(cx).title();
    let stem = sanitize(title.trim_end_matches(".sql"));
    format!("{stem}.sql")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renames_carry_files_under_a_folder() {
        let (from, to) = (Path::new("/s/recon"), Path::new("/s/reconcile"));
        assert_eq!(moved_path(Path::new("/s/recon"), from, to), Some(to.to_path_buf()));
        assert_eq!(moved_path(Path::new("/s/recon/a.sql"), from, to), Some(PathBuf::from("/s/reconcile/a.sql")));
        assert_eq!(moved_path(Path::new("/s/reconx.sql"), from, to), None, "a sibling with the same prefix stays");
    }

    #[test]
    fn names_become_file_names() {
        assert_eq!(sanitize("Query 3"), "Query 3");
        assert_eq!(sanitize("a/b:c"), "a_b_c");
        assert_eq!(sanitize("  "), "Untitled");
        assert_eq!(sanitize(".hidden"), "hidden");
    }
}
