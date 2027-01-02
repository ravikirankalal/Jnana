//! Where the cursor and the scroll stood in each tab Jnana brings back, by the
//! file or draft that keeps its text (`places.txt` beside the session).
//!
//! Not here: which tabs come back (`restore.rs`), when they are kept and put
//! back (`workspace/restore_ui.rs`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui_kit::{App, Entity, point, px};
use jnana_query::QueryTab;
use jnana_ui::AppPrefs;

const FILE: &str = "places.txt";

/// One tab's place: the cursor's byte offset and the editor's scroll.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    cursor: usize,
    scroll: (f32, f32),
}

impl Place {
    /// Where `tab` stands; `before` gives the scroll of a tab not drawn since
    /// it was put back.
    pub fn of(tab: &Entity<QueryTab>, before: Option<&Place>, cx: &App) -> Self {
        let editor = tab.read(cx).editor().read(cx);
        let offset = editor.scroll_offset();
        let scroll = match before {
            Some(before) if editor.visible_row_range().is_none() => before.scroll,
            _ => (f32::from(offset.x), f32::from(offset.y)),
        };
        Self { cursor: editor.cursor(), scroll }
    }

    /// Puts `tab`'s cursor and scroll back, as far as its text goes.
    pub fn put_back(&self, tab: &Entity<QueryTab>, cx: &mut App) {
        let editor = tab.read(cx).editor().clone();
        editor.update(cx, |editor, cx| {
            let text = editor.value();
            let mut cursor = self.cursor.min(text.len());
            while !text.is_char_boundary(cursor) {
                cursor -= 1;
            }
            editor.set_selected_range(cursor..cursor, cx);
            editor.set_scroll_offset(point(px(self.scroll.0), px(self.scroll.1)), cx);
        });
    }
}

/// A folder for the places other than the settings folder.
#[cfg(any(test, feature = "test-support"))]
struct Folder(PathBuf);

#[cfg(any(test, feature = "test-support"))]
impl gpui_kit::Global for Folder {}

/// Tests of one binary share the settings folder, and every window writes the
/// places of its own tabs alone: a test that reads its places back keeps them
/// in a folder of its own.
#[cfg(any(test, feature = "test-support"))]
pub fn keep_in_for_test(dir: PathBuf, cx: &mut App) {
    cx.set_global(Folder(dir));
}

fn file(cx: &App) -> Option<PathBuf> {
    #[cfg(any(test, feature = "test-support"))]
    let dir = cx.try_global::<Folder>().map(|f| f.0.clone());
    #[cfg(not(any(test, feature = "test-support")))]
    let dir: Option<PathBuf> = None;
    dir.or_else(|| AppPrefs::global(cx).store().map(|s| s.dir().to_path_buf())).map(|dir| dir.join(FILE))
}

/// The places kept; empty where none were.
pub fn load(cx: &App) -> HashMap<PathBuf, Place> {
    let text = file(cx).and_then(|path| std::fs::read_to_string(path).ok()).unwrap_or_default();
    text.lines()
        .filter_map(|line| {
            let mut fields = line.splitn(4, '\t');
            let cursor = fields.next()?.parse().ok()?;
            let number = |field: &str| field.parse::<f32>().ok().filter(|n| n.is_finite());
            let scroll = (number(fields.next()?)?, number(fields.next()?)?);
            Some((PathBuf::from(fields.next()?), Place { cursor, scroll }))
        })
        .collect()
}

/// Keeps `places`, writing only what changed. A path with a line break isn't
/// kept.
pub fn save(places: &HashMap<PathBuf, Place>, cx: &App) {
    let Some(path) = file(cx) else { return };
    let mut lines: Vec<String> = places
        .iter()
        .filter(|(kept, _)| !kept.to_string_lossy().contains(['\n', '\r']))
        .map(|(kept, place)| format!("{}\t{}\t{}\t{}", place.cursor, place.scroll.0, place.scroll.1, Path::new(kept).display()))
        .collect();
    lines.sort();
    let text = lines.join("\n");
    if std::fs::read_to_string(&path).is_ok_and(|kept| kept == text) {
        return;
    }
    if let Err(e) = jnana_db::files::replace(&path, text.as_bytes()) {
        log::warn!("couldn't keep the cursors' places: {e}");
    }
}
