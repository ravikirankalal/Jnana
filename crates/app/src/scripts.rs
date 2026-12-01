//! The shell's side of scripts: everything the workspace needs from
//! `jnana-scripts` (the Scripts global, its sidebar view, the save mode) and
//! from file-backed query tabs (open, the tab's file, save, save as), in one
//! place, so the workspace never reaches into either directly.
//!
//! The query tab's file API (`QueryTab::open_file`, its file, `save_now`) is
//! not in yet (docs/PHASE2.md, "Query tab"): until it is, the tab functions
//! below are small placeholders with its shape (the file read and written
//! whole, the tab's file kept here). Each then becomes a call into the tab;
//! callers do not change.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui_kit::{App, AppContext as _, Entity, EntityId, Global, SharedString, Window};
use jnana_query::QueryTab;
use jnana_scripts::Scripts;
use uuid::Uuid;

pub use jnana_scripts::{SaveNewMode, ScriptsView, ScriptsViewEvent};

/// Which tab shows which file (placeholder for the tab's own `file`).
#[derive(Default)]
struct TabFiles(HashMap<EntityId, PathBuf>);

impl Global for TabFiles {}

fn tab_files(cx: &mut App) -> &mut HashMap<EntityId, PathBuf> {
    &mut cx.default_global::<TabFiles>().0
}

/// Sets up scripts. Call once at startup, after `jnana_connections::init`.
pub fn init(cx: &mut App) {
    jnana_scripts::init(cx);
    tab_files(cx);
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

/// Every `.sql` file of the connection's folders, for the palette; hidden
/// folders are skipped and the walk stops after a few thousand files.
pub fn script_files(connection: Uuid, cx: &App) -> Vec<PathBuf> {
    const CAP: usize = 5_000;
    let mut out = Vec::new();
    for folder in folders(connection, cx) {
        let mut stack = vec![folder];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            for entry in entries.flatten() {
                let path = entry.path();
                let hidden = path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with('.'));
                if hidden {
                    continue;
                }
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("sql")) {
                    out.push(path);
                }
                if out.len() >= CAP {
                    out.sort();
                    return out;
                }
            }
        }
    }
    out.sort();
    out
}

// ---------------------------------------------------------------------------
// File-backed query tabs
// ---------------------------------------------------------------------------

/// Opens `path` in a new query tab on `connection` (the editor's
/// `QueryTab::open_file`): a table tab when its header names a table of this
/// connection, else a regular tab titled with the file name.
pub fn open_file_tab(
    path: &Path,
    connection: Uuid,
    window: &mut Window,
    cx: &mut App,
) -> anyhow::Result<Entity<QueryTab>> {
    let text = std::fs::read_to_string(path)?;
    let title: SharedString = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default().into();
    let tab = cx.new(|cx| {
        let mut tab = QueryTab::new(Some(connection), text, false, window, cx);
        tab.set_custom_title(Some(title), cx);
        tab
    });
    tab_files(cx).insert(tab.entity_id(), path.to_path_buf());
    Ok(tab)
}

/// The file the tab shows, if it has one.
pub fn tab_file(tab: &Entity<QueryTab>, cx: &App) -> Option<PathBuf> {
    cx.try_global::<TabFiles>()?.0.get(&tab.entity_id()).cloned()
}

/// Whether closing the tab should ask first: Ask mode, a regular tab never
/// saved, with something in it.
pub fn needs_close_prompt(tab: &Entity<QueryTab>, cx: &App) -> bool {
    save_new_mode(cx) == SaveNewMode::Ask
        && tab_file(tab, cx).is_none()
        && !tab.read(cx).is_table_tab()
        && !tab.read(cx).sql(cx).trim().is_empty()
}

/// ⌘S on a tab with a file: writes any pending edit now.
pub fn save_tab(tab: &Entity<QueryTab>, cx: &mut App) -> anyhow::Result<()> {
    let Some(path) = tab_file(tab, cx) else { return Ok(()) };
    write_atomically(&path, &tab.read(cx).sql(cx))
}

/// Writes the tab's pending autosave now (the editor's `QueryTab::save_now`):
/// `Ok(true)` when something was written, `Ok(false)` when there was nothing
/// to write (no file yet, or already saved).
pub fn save_now(tab: &Entity<QueryTab>, cx: &mut App) -> anyhow::Result<bool> {
    if tab_file(tab, cx).is_none() {
        return Ok(false);
    }
    save_tab(tab, cx).map(|_| true)
}

/// Saves the tab to `path` and makes it the tab's file from now on.
pub fn save_tab_as(tab: &Entity<QueryTab>, path: &Path, cx: &mut App) -> anyhow::Result<()> {
    write_atomically(path, &tab.read(cx).sql(cx))?;
    tab_files(cx).insert(tab.entity_id(), path.to_path_buf());
    let title: SharedString = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default().into();
    tab.update(cx, |tab, cx| tab.set_custom_title(Some(title), cx));
    Ok(())
}

/// Forgets a closed tab.
pub fn forget_tab(tab: EntityId, cx: &mut App) {
    tab_files(cx).remove(&tab);
}

/// The name a never-saved tab's save dialog suggests: its title, `.sql`.
pub fn suggested_name(tab: &Entity<QueryTab>, cx: &App) -> String {
    let title = tab.read(cx).title();
    let stem = sanitize(title.trim_end_matches(".sql"));
    format!("{stem}.sql")
}

fn write_atomically(path: &Path, text: &str) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("sql.jnana-tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Tabs showing files at or under `from` follow a rename to `to`.
pub fn follow_rename(from: &Path, to: &Path, cx: &mut App) {
    for path in tab_files(cx).values_mut() {
        if let Ok(rest) = path.strip_prefix(from) {
            *path = if rest.as_os_str().is_empty() { to.to_path_buf() } else { to.join(rest) };
        }
    }
}

/// Tabs showing files at or under `path` (sent to the Trash) no longer have one.
pub fn forget_trashed(path: &Path, cx: &mut App) {
    tab_files(cx).retain(|_, p| !p.starts_with(path));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_become_file_names() {
        assert_eq!(sanitize("Query 3"), "Query 3");
        assert_eq!(sanitize("a/b:c"), "a_b_c");
        assert_eq!(sanitize("  "), "Untitled");
        assert_eq!(sanitize(".hidden"), "hidden");
    }
}
