//! Phase 21 shortcuts (docs/PHASE21.md): ⌘⇧T reopens the tab closed last
//! on the current connection, and ⌃⌘1–9 switch to connection N.
//!
//! Reopen is for this session only and covers query and schema tabs: a file
//! tab reopens its file, an untitled tab its text, a table tab its table, a
//! schema tab its table's schema. A
//! closed terminal's blocks are forgotten when it closes, so it isn't
//! offered: a new empty terminal would not be the tab that was closed.

use std::path::PathBuf;

use gpui_kit::{AppContext as _, Context, Entity, Window};
use jnana_query::QueryTab;
use uuid::Uuid;

use super::Workspace;
use crate::places::Place;
use crate::scripts;

/// The most closed tabs kept per window.
const KEPT: usize = 20;

/// A closed query tab, enough to open it again.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Closed {
    /// A file tab, and the name its tab had.
    File { path: PathBuf, title: String },
    /// A file tab closed with text its file never got: the save failed, or
    /// the file had changed on disk.
    Unsaved { path: PathBuf, title: String, text: String, changed_on_disk: bool },
    /// An untitled tab's text, the name the user gave it and the number it
    /// had ("Query 6").
    Text { text: String, name: Option<String>, number: Option<usize> },
    Table { schema: String, name: String },
    Schema { schema: String, name: String },
    /// An Edit schema tab; a draft discarded with it stays discarded.
    EditSchema { schema: String, name: String },
}

impl Closed {
    /// How the tab list names it: the name its file tab had, the table, or
    /// the untitled text's first line.
    pub(crate) fn title(&self) -> String {
        match self {
            Closed::File { title, .. } | Closed::Unsaved { title, .. } => title.clone(),
            Closed::Table { name, .. } => name.clone(),
            Closed::Schema { name, .. } => format!("{name}, schema"),
            Closed::EditSchema { name, .. } => format!("{name}, edit schema"),
            Closed::Text { name: Some(name), .. } => name.clone(),
            Closed::Text { text, .. } => {
                let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default();
                let short: String = line.chars().take(40).collect();
                if short.len() < line.len() { format!("{short}…") } else { short }
            }
        }
    }
}

impl Workspace {
    /// Notes `tab` as closed, before it goes.
    pub(super) fn note_closed(&mut self, tab: &Entity<QueryTab>, cx: &mut Context<Self>) {
        let t = tab.read(cx);
        let Some(connection) = t.connection(cx) else { return };
        // A table tab comes back on its home table, whatever its trail showed.
        let closed = if let Some(target) = t.home_target() {
            Closed::Table { schema: target.schema().to_string(), name: target.name().to_string() }
        } else if let Some(path) = t.file_path() {
            let (path, title) = (path.to_path_buf(), t.title().to_string());
            match t.unwritten_text(cx) {
                Some(text) => Closed::Unsaved { path, title, text, changed_on_disk: t.changed_on_disk() },
                None => Closed::File { path, title },
            }
        } else {
            let text = t.sql(cx);
            if text.trim().is_empty() {
                return;
            }
            Closed::Text { text, name: t.custom_title().map(|n| n.to_string()), number: Some(t.number()) }
        };
        let place = (!matches!(closed, Closed::Table { .. })).then(|| Place::of(tab, None, cx));
        self.push_closed(connection, tab.entity_id(), closed);
        if let Some(kept) = self.closed_at.last_mut() {
            kept.1 = place;
        }
    }

    /// Notes schema tab `tab` as closed, before it goes.
    pub(super) fn note_closed_schema(&mut self, tab: &Entity<jnana_schema::SchemaTab>, cx: &mut Context<Self>) {
        let t = tab.read(cx);
        let closed = Closed::Schema { schema: t.schema().to_string(), name: t.name().to_string() };
        self.push_closed(t.connection(), tab.entity_id(), closed);
    }

    /// Notes an Edit schema tab as closed. A table never created has nothing
    /// to come back to.
    pub(super) fn note_closed_edit(&mut self, tab: &Entity<jnana_schema::EditSchemaTab>, cx: &mut Context<Self>) {
        let t = tab.read(cx);
        if t.is_new_table() {
            return;
        }
        let closed = Closed::EditSchema { schema: t.schema().to_string(), name: t.name().to_string() };
        self.push_closed(t.connection(), tab.entity_id(), closed);
    }

    fn push_closed(&mut self, connection: Uuid, id: gpui_kit::EntityId, closed: Closed) {
        let at = self.bar_tabs(connection).iter().position(|t| t.entity_id() == id).unwrap_or(usize::MAX);
        self.closed_tabs.push((connection, closed));
        self.closed_at.push((at, None));
        if self.closed_tabs.len() > KEPT {
            self.closed_tabs.remove(0);
            self.closed_at.remove(0);
        }
    }

    /// ⌘⇧T: the tab closed last on the current connection opens again, in
    /// front. Nothing closed there: a note says so.
    pub(super) fn reopen_closed_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.conns.active_id() else { return };
        let Some(ix) = self.closed_tabs.iter().rposition(|(c, _)| *c == connection) else {
            self.show_note("No closed tab to reopen on this connection.", window, cx);
            return;
        };
        self.reopen_closed_at(ix, window, cx);
    }

    /// The tabs closed on `connection`, last closed first, with their
    /// places in `closed_tabs` (the tab list's Recently closed).
    pub(super) fn closed_on(&self, connection: Uuid) -> Vec<(usize, Closed)> {
        self.closed_tabs.iter().enumerate().rev().filter(|(_, (c, _))| *c == connection).map(|(ix, (_, closed))| (ix, closed.clone())).collect()
    }

    /// Reopens the closed tab `entry` names (the latest closed with that
    /// connection and content), in front; nothing when it was reopened
    /// already.
    pub(super) fn reopen_closed(&mut self, entry: &(Uuid, Closed), window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.closed_tabs.iter().rposition(|e| e == entry) {
            self.reopen_closed_at(ix, window, cx);
        }
    }

    /// Reopens the closed tab at `ix` of `closed_tabs`, in front, in its
    /// old place in the bar (board TB), not at its end.
    pub(super) fn reopen_closed_at(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.closed_tabs.len() {
            return;
        }
        let (connection, closed) = self.closed_tabs.remove(ix);
        let (at, place) = if ix < self.closed_at.len() { self.closed_at.remove(ix) } else { (usize::MAX, None) };
        let before: Vec<gpui_kit::EntityId> = self.bar_tabs(connection).iter().map(|t| t.entity_id()).collect();
        self.reopen_now(connection, closed, window, cx);
        // The tab it opened (a table already open is only brought forward).
        let new: Vec<gpui_kit::EntityId> = self.bar_tabs(connection).iter().map(|t| t.entity_id()).filter(|id| !before.contains(id)).collect();
        if let [id] = new.as_slice() {
            // Its cursor and scroll where they stood.
            if let Some(place) = place
                && let Some(tab) = self.all_query_tabs().into_iter().find(|q| q.entity_id() == *id)
            {
                place.put_back(&tab, cx);
            }
            self.place_in_bar_at(connection, *id, at);
            cx.notify();
        }
    }

    fn reopen_now(&mut self, connection: Uuid, closed: Closed, window: &mut Window, cx: &mut Context<Self>) {
        match closed {
            Closed::Table { schema, name } => self.open_table(connection, schema.into(), name.into(), window, cx),
            Closed::Schema { schema, name } => self.open_schema_tab(connection, schema.into(), name.into(), window, cx),
            Closed::EditSchema { schema, name } => self.open_edit_schema(connection, schema.into(), name.into(), None, window, cx),
            Closed::File { path, .. } if path.is_file() => {
                let tab = scripts::open_file_tab(&path, connection, window, cx);
                self.add_tab(connection, tab, window, cx);
            }
            Closed::File { path, .. } => {
                self.show_note(&format!("{} is no longer there.", path.display()), window, cx);
            }
            Closed::Unsaved { path, text, changed_on_disk, .. } if path.is_file() => {
                let tab = scripts::open_file_tab(&path, connection, window, cx);
                self.add_tab(connection, tab.clone(), window, cx);
                tab.update(cx, |tab, cx| tab.restore_unwritten(text, changed_on_disk, window, cx));
            }
            // The file itself is gone or unreadable: the text still comes
            // back, in an untitled tab.
            Closed::Unsaved { text, .. } => self.reopen_text(connection, text, None, None, window, cx),
            Closed::Text { text, name, number } => self.reopen_text(connection, text, name, number, window, cx),
        }
    }

    fn reopen_text(&mut self, connection: Uuid, text: String, name: Option<String>, number: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let tab = cx.new(|cx| QueryTab::new(Some(connection), text, false, window, cx));
        if let Some(number) = number {
            self.give_number_back(&tab, number, cx);
        }
        if let Some(name) = name {
            tab.update(cx, |tab, cx| tab.set_custom_title(Some(name.into()), cx));
        }
        self.add_tab(connection, tab, window, cx);
    }

    /// ⌃⌘N: connection `n` (1-based) in the switcher's order; nothing when
    /// there are fewer.
    pub(super) fn switch_to_connection_n(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = n.checked_sub(1).and_then(|ix| self.conns.tabs().get(ix)).map(|t| t.id) else { return };
        if self.conns.active_id() != Some(id) {
            self.switch_connection(id, window, cx);
        } else {
            // Chosen again: the first page over it goes.
            self.return_from_start_page(window, cx);
        }
    }

    /// The connections the switcher numbers, for its ⌃⌘N hints.
    pub(super) fn connection_number(&self, id: Uuid) -> Option<usize> {
        self.conns.tabs().iter().position(|t| t.id == id).map(|ix| ix + 1).filter(|n| *n <= 9)
    }
}
