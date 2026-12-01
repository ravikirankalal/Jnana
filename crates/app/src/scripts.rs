//! The shell's side of scripts: everything the workspace needs from
//! `jnana-scripts` (the Scripts global, its sidebar view, the save mode) and
//! from file-backed query tabs (open, the tab's file, save, save as), in one
//! place, so the workspace never reaches into either directly.
//!
//! Until `jnana-scripts` and the query tab's file API land (docs/PHASE2.md,
//! contracts "jnana-scripts" and "Query tab"), these are small placeholders
//! with the contract's shapes: a flat list of the connection's `.sql` files,
//! files read and written whole. Each function then becomes a call into the
//! real API; callers do not change.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex,
    input::{Input, InputEvent, InputState},
    list::ListItem,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EntityId, EventEmitter, Global, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, rems,
};
use jnana_connections::Connections;
use jnana_query::QueryTab;
use jnana_ui::AppIcon;
use uuid::Uuid;

/// Where a new, never-saved script goes on its first save (Preferences ›
/// Scripts). Table tabs always save in the Jnana folder.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SaveNewMode {
    /// `<Jnana folder>/<connection>/Query N.sql`, named after the tab.
    #[default]
    JnanaFolder,
    /// Nothing is written until the first ⌘S, which asks where.
    Ask,
}

/// Placeholder state of the Scripts global: the save mode, the Jnana folder
/// root, the folders added per connection, and which tab shows which file.
#[derive(Default)]
struct ScriptsState {
    mode: SaveNewMode,
    root: Option<PathBuf>,
    folders: HashMap<Uuid, Vec<PathBuf>>,
    tab_files: HashMap<EntityId, PathBuf>,
}

impl Global for ScriptsState {}

fn state(cx: &mut App) -> &mut ScriptsState {
    cx.default_global::<ScriptsState>()
}

/// Sets up scripts. Call once at startup.
pub fn init(cx: &mut App) {
    state(cx);
}

pub fn save_new_mode(cx: &App) -> SaveNewMode {
    cx.try_global::<ScriptsState>().map(|s| s.mode).unwrap_or_default()
}

pub fn set_save_new_mode(mode: SaveNewMode, cx: &mut App) {
    state(cx).mode = mode;
    cx.refresh_windows();
}

/// The root of every connection's Jnana folder: `~/Documents/Jnana` unless
/// Preferences › Scripts chose another.
pub fn jnana_root(cx: &App) -> PathBuf {
    cx.try_global::<ScriptsState>()
        .and_then(|s| s.root.clone())
        .unwrap_or_else(|| dirs::document_dir().or_else(dirs::home_dir).unwrap_or_default().join("Jnana"))
}

pub fn set_jnana_root(root: PathBuf, cx: &mut App) {
    state(cx).root = Some(root);
    cx.refresh_windows();
}

/// The connection's own Jnana folder: `<root>/<connection name>/`.
pub fn jnana_folder(connection: Uuid, cx: &App) -> PathBuf {
    let name = Connections::global(cx).read(cx).profile(connection).map(|p| p.display_name()).unwrap_or_default();
    jnana_root(cx).join(sanitize(&name))
}

/// A file name for `title`: path separators and other characters a file
/// system refuses become `_`.
pub fn sanitize(title: &str) -> String {
    let name: String =
        title.chars().map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c }).collect();
    let name = name.trim().trim_start_matches('.').to_string();
    if name.is_empty() { "Untitled".into() } else { name }
}

/// Adds a folder to the connection's Scripts view (per connection, never shared).
pub fn add_folder(connection: Uuid, path: PathBuf, cx: &mut App) {
    let folders = state(cx).folders.entry(connection).or_default();
    if !folders.contains(&path) {
        folders.push(path);
    }
}

/// The connection's folders: its Jnana folder first, then the ones added.
pub fn folders(connection: Uuid, cx: &App) -> Vec<PathBuf> {
    let mut all = vec![jnana_folder(connection, cx)];
    if let Some(added) = cx.try_global::<ScriptsState>().and_then(|s| s.folders.get(&connection)) {
        all.extend(added.iter().cloned());
    }
    all
}

/// Reads the connection's folders again from disk.
pub fn refresh(_connection: Uuid, _cx: &mut App) {}

/// Every `.sql` file of the connection's folders, by name, for the palette
/// and the placeholder view; hidden folders are skipped and a folder stops
/// after a few thousand files.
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
                    return out;
                }
            }
        }
    }
    out.sort();
    out
}

/// A free name for a new script: "Query 3.sql", or "Query 3 (2).sql" if taken.
pub fn new_script_path(connection: Uuid, title: &str, cx: &App) -> PathBuf {
    let dir = jnana_folder(connection, cx);
    free_path(&dir, &sanitize(title))
}

fn free_path(dir: &Path, stem: &str) -> PathBuf {
    let first = dir.join(format!("{stem}.sql"));
    if !first.exists() {
        return first;
    }
    (2..).map(|n| dir.join(format!("{stem} ({n}).sql"))).find(|p| !p.exists()).unwrap_or(first)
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
    state(cx).tab_files.insert(tab.entity_id(), path.to_path_buf());
    Ok(tab)
}

/// The file the tab shows, if it has one.
pub fn tab_file(tab: &Entity<QueryTab>, cx: &App) -> Option<PathBuf> {
    cx.try_global::<ScriptsState>()?.tab_files.get(&tab.entity_id()).cloned()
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
    state(cx).tab_files.insert(tab.entity_id(), path.to_path_buf());
    let title: SharedString = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default().into();
    tab.update(cx, |tab, cx| tab.set_custom_title(Some(title), cx));
    Ok(())
}

/// Forgets a closed tab.
pub fn forget_tab(tab: EntityId, cx: &mut App) {
    state(cx).tab_files.remove(&tab);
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

// ---------------------------------------------------------------------------
// The Scripts sidebar view
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScriptsViewEvent {
    /// Open the file in a tab, or bring forward the tab showing it.
    OpenFile(PathBuf),
}

/// The Scripts view of the sidebar: the front connection's script folders.
pub struct ScriptsView {
    connection: Option<Uuid>,
    filter: Entity<InputState>,
    files: Vec<PathBuf>,
    selected: Option<PathBuf>,
    note: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ScriptsViewEvent> for ScriptsView {}

impl ScriptsView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter scripts"));
        let subscriptions = vec![cx.subscribe(&filter, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })];
        Self { connection: None, filter, files: Vec::new(), selected: None, note: None, _subscriptions: subscriptions }
    }

    /// Selects the file of the tab in front (none: nothing selected).
    pub fn reveal(&mut self, path: Option<&Path>, cx: &mut Context<Self>) {
        self.selected = path.map(Path::to_path_buf);
        cx.notify();
    }

    /// Shows the scripts of `connection` (none: "Open a connection…").
    pub fn set_connection(&mut self, connection: Option<Uuid>, cx: &mut Context<Self>) {
        if self.connection != connection {
            self.connection = connection;
            self.reload(cx);
        }
    }

    /// The muted line for a table tab without a script ("orders has no
    /// script yet…"); `None` hides it.
    pub fn set_no_file_note(&mut self, table: Option<SharedString>, cx: &mut Context<Self>) {
        self.note = table.map(|t| format!("{t} has no script yet. It’s created when you edit the query.").into());
        cx.notify();
    }

    /// Reads the connection's folders again.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.files = self.connection.map(|c| script_files(c, cx)).unwrap_or_default();
        cx.notify();
    }
}

impl Render for ScriptsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let Some(_) = self.connection else {
            return v_flex()
                .id("scripts-no-connection")
                .test_support()
                .aria_label("Open a connection to see its scripts")
                .size_full()
                .px_3()
                .py_2()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("Open a connection to see its scripts")
                .into_any_element();
        };
        let query = self.filter.read(cx).value().trim().to_lowercase();
        let rows: Vec<_> = self
            .files
            .iter()
            .filter(|p| query.is_empty() || p.to_string_lossy().to_lowercase().contains(&query))
            .map(|path| {
                let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let selected = self.selected.as_ref() == Some(path);
                let open = path.clone();
                ListItem::new(SharedString::from(format!("script-{}", path.display())))
                    .selected(selected)
                    .h(rems(1.625))
                    .py_0()
                    .px_1()
                    .rounded(theme.radius)
                    .text_sm()
                    .child(
                        h_flex()
                            .gap(rems(0.375))
                            .min_w_0()
                            .child(Icon::new(AppIcon::Scripts).xsmall().text_color(theme.muted_foreground))
                            .child(div().min_w_0().truncate().child(name)),
                    )
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(ScriptsViewEvent::OpenFile(open.clone()))))
            })
            .collect();
        v_flex()
            .size_full()
            .min_h_0()
            .child(
                h_flex()
                    .flex_none()
                    .h(jnana_ui::BAR_HEIGHT)
                    .px_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.filter)
                                .id("scripts-filter")
                                .small()
                                .cleanable(true)
                                .prefix(Icon::new(AppIcon::Filter).small().text_color(theme.muted_foreground)),
                        ),
                    ),
            )
            .child(
                div()
                    .id("scripts-tree")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(rems(0.375))
                    .when_some(self.note.clone(), |this, note| {
                        this.child(
                            div()
                                .id("scripts-no-file-note")
                                .test_support()
                                .aria_label(note.clone())
                                .px_2()
                                .pt_1()
                                .pb_2()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(note),
                        )
                    })
                    .children(rows),
            )
            .into_any_element()
    }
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

    #[test]
    fn a_taken_name_gets_a_number() {
        let dir = std::env::temp_dir().join(format!("jnana-free-path-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(free_path(&dir, "Query 3"), dir.join("Query 3.sql"));
        std::fs::write(dir.join("Query 3.sql"), "").unwrap();
        assert_eq!(free_path(&dir, "Query 3"), dir.join("Query 3 (2).sql"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
