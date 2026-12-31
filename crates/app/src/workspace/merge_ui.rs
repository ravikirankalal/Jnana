//! Phase 15c: what a merge does to the window. The merged-away copy's
//! query, file, table and terminal tabs move to the kept
//! connection in place (order and the front tab kept); its panels, pins,
//! script folders and remembered tabs follow, a tab open on both (and not
//! used since it was restored) stays once; Undo moves them back.
//!
//! Not here: the merge itself (`jnana_connections`), records read from
//! session.txt after a merge (`restore.rs`).

use std::path::PathBuf;

use gpui_kit::{Context, Entity, Window};
use jnana_connections::{ConnStatus, ConnectionRegistry, ProfileStore};
use jnana_query::QueryTab;
use uuid::Uuid;

use super::Workspace;
use super::reopen_ui::Closed;
use super::restore_ui::{is_production, reopens_tabs};
use crate::restore::{Remembered, SavedPanels};

/// What one merge moved, kept until Undo or quit.
pub(crate) struct MovedOpen {
    kept: Uuid,
    queries: Vec<Entity<QueryTab>>,
    /// The merged-away copy's scratch tab, now "Scratch (from {name})".
    scratch: Option<Entity<QueryTab>>,
    terminals: Vec<Entity<jnana_terminal::TerminalTab>>,
    /// The merged-away copy's schema tabs.
    schemas: Vec<super::schema_ui::MovedSchema>,
    /// What happened to the two copies' Edit schema tabs.
    edits: super::edit_ui::MovedEdits,
    folders: Vec<PathBuf>,
    /// The pins that moved (Undo puts back only those).
    pins: jnana_query::pins::PinsMove,
    /// What the merged-away copy's closed tabs remembered (QA D3).
    remembered: crate::restore::RememberedMove,
    /// Whether the merged-away copy had a connection tab.
    had_tab: bool,
    /// Tabs closed as open twice, each with the connection it was on.
    duplicates: Vec<(Uuid, Entity<QueryTab>)>,
    /// The panels of the merged-away copy and of the kept one, before.
    panels: (Option<SavedPanels>, Option<SavedPanels>),
    /// The merged-away copy's closed tabs (⌘⇧T).
    closed: Vec<Closed>,
}

impl Workspace {
    /// How many query, file and table tabs connection `id` has open (the
    /// merge sheet's "2 open tabs"). An empty scratch tab doesn't count.
    pub fn conn_tab_count(&self, id: Uuid, cx: &gpui_kit::App) -> usize {
        self.conns.get(id).map_or(0, |c| c.queries.len() + c.scratch.iter().filter(|s| !s.read(cx).sql(cx).trim().is_empty()).count())
            + self.schemas_of(id).len()
            + self.edits_of(id).len()
    }

    /// No tab twice: a table or file open on both connections closes on one,
    /// where it was restored and not used since (nothing typed or run there
    /// can be lost): the one not last in front where either would do.
    fn close_open_twice(&mut self, dropped: Uuid, kept: Uuid, was_front: bool, cx: &gpui_kit::App) -> Vec<(Uuid, Entity<QueryTab>)> {
        let strip = |ws: &Self, id| ws.conns.get(id).map(|c| c.queries.clone()).unwrap_or_default();
        let same = |a: &Entity<QueryTab>, b: &Entity<QueryTab>| {
            let (a, b) = (a.read(cx), b.read(cx));
            match (a.home_target(), b.home_target()) {
                (Some(a), Some(b)) => a == b,
                (None, None) => a.file_path().is_some() && a.file_path() == b.file_path(),
                _ => false,
            }
        };
        let mut closed = Vec::new();
        for theirs in strip(self, dropped) {
            let Some(ours) = strip(self, kept).into_iter().find(|ours| same(ours, &theirs)) else { continue };
            let (theirs, ours) = ((dropped, theirs), (kept, ours));
            let order = if was_front { [ours, theirs] } else { [theirs, ours] };
            if let Some((connection, tab)) = order.into_iter().find(|(_, tab)| tab.read(cx).is_held()) {
                self.conns.remove_query(&tab);
                closed.push((connection, tab));
            }
        }
        closed
    }

    /// Opens what was remembered of `id` in its open connection tab, leaving
    /// what is in front where it is.
    fn restore_beside(&mut self, id: Uuid, entry: &Remembered, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.conns.active_id();
        let query = self.conns.get(id).and_then(|c| c.front_query().cloned());
        let other = self.conns.get(id).and_then(|c| c.other_front);
        self.restore_connection(&entry.saved, None, entry.ended, window, cx);
        if let Some(other) = other {
            self.conns.set_other_front(id, other);
        } else if let Some(query) = query {
            self.conns.show_query(&query);
        }
        if let Some(active) = active {
            self.conns.activate(active);
        }
    }

    /// `dropped` was merged into `kept`: its tabs join `kept`'s.
    pub(super) fn on_merged(&mut self, kept: Uuid, dropped: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let store = ProfileStore::global(cx);
        // This pair's own record: three copies make two merges before
        // either is heard of.
        let dropped_name = store.read(cx).undo_of_pair(kept, dropped).map(|u| u.dropped.display_name()).unwrap_or_default();
        // The merged-away copy's tabs land on a read-only connection they
        // weren't on: each says so once.
        let turns_read_only = store.read(cx).profile(kept).is_some_and(|p| p.read_only) && store.read(cx).undo_of_pair(kept, dropped).is_some_and(|u| !u.dropped.read_only);
        // A scan moving an entry it added into another tells it as a merge,
        // with no record: that entry was never opened and has no scripts.
        let scanned = store.read(cx).undo_of_pair(kept, dropped).is_none();
        // As things stood, before anything moves.
        let was_front = self.conns.active_id() == Some(dropped);
        let had_kept = self.conns.position(kept).is_some();
        let kept_was_held = self.held.contains(&kept);
        let dropped_held = self.held.remove(&dropped);
        let panels = (self.panels_to_keep(dropped, cx), self.panels_to_keep(kept, cx));
        let duplicates = self.close_open_twice(dropped, kept, was_front, cx);
        // Its bar's order, kept after the kept connection's own tabs.
        let dropped_order: Vec<gpui_kit::EntityId> = self.bar_tabs(dropped).iter().map(|t| t.entity_id()).collect();
        // Query, file and table tabs, in place.
        let merged = self.conns.merge_into(dropped, kept);
        let had_tab = merged.is_some();
        let (queries, scratch) = merged.map(|m| (m.moved, m.scratch)).unwrap_or_default();
        for tab in &queries {
            tab.update(cx, |t, cx| t.move_connection(dropped, kept, cx));
        }
        // An empty scratch of the merged-away copy isn't worth a tab; one
        // with text stays, as a draft named after it.
        let scratch = match scratch {
            Some(tab) if tab.read(cx).sql(cx).trim().is_empty() => {
                self.conns.remove_query(&tab);
                self.drop_queries(std::slice::from_ref(&tab), cx);
                None
            }
            Some(tab) => {
                tab.update(cx, |t, cx| t.keep_as_merged_scratch(&dropped_name, cx));
                Some(tab)
            }
            None => None,
        };
        if turns_read_only {
            for tab in queries.iter().chain(scratch.iter()) {
                tab.update(cx, |t, cx| t.note_read_only_after_merge(cx));
            }
        }
        // Terminals: the same entities, under the kept id.
        let mut terminals = Vec::new();
        for (connection, tab) in self.terminals.iter_mut() {
            if *connection == dropped {
                *connection = kept;
                tab.update(cx, |t, cx| t.move_connection(dropped, kept, cx));
                terminals.push(tab.clone());
            }
        }
        // Always allow is per connection: the kept one's now apply.
        for tab in &terminals {
            crate::agents::allow::sync_tab(tab, cx);
        }
        // Two "Terminal"s never stand side by side: a clash gets a new number.
        self.renumber_clashes(kept, cx);
        // Schema tabs, one for each table still.
        let (schemas, schema_ids) = self.merge_schemas(dropped, kept, window, cx);
        let (edits, edit_ids) = self.merge_edits(dropped, kept, window, cx);
        let dropped_order: Vec<gpui_kit::EntityId> =
            dropped_order.iter().map(|id| *schema_ids.get(id).or_else(|| edit_ids.get(id)).unwrap_or(id)).collect();
        // In the kept bar: its scratch (now a tab) first, then the rest in
        // their own order.
        for id in scratch.iter().map(|s| s.entity_id()).chain(dropped_order) {
            self.place_in_bar(kept, id);
        }
        // Pins, script folders, and what a closed tab remembered.
        let pins = jnana_query::pins::move_connection(dropped, kept, cx);
        // Folders go by name: of an entry with no scripts, another's would be
        // listed.
        let folders = jnana_scripts::Scripts::try_global(cx)
            .filter(|_| !scanned)
            .map(|s| s.update(cx, |s, cx| s.merge_folders(dropped, kept, cx)))
            .unwrap_or_default();
        // What the kept one had closed opens now that the merge opened it.
        let own = (had_tab && !had_kept && reopens_tabs(cx))
            .then(|| self.remembered.iter().position(|r| r.saved.id == kept))
            .flatten()
            .map(|ix| self.remembered.remove(ix));
        let remembered = crate::restore::merge_remembered(&mut self.remembered, dropped, kept);
        if let Some(entry) = own {
            self.restore_beside(kept, &entry, window, cx);
        }
        // Panels, what is waiting to connect, and ⌘⇧T follow.
        let (theirs, ours) = panels;
        self.panel_states.remove(&dropped);
        if let Some(theirs) = theirs
            && (was_front || ours.is_none())
        {
            self.panel_states.insert(kept, theirs);
        }
        if self.panels_of == Some(dropped) {
            self.panels_of = Some(kept);
        }
        if self.fresh_panels.remove(&dropped) && was_front {
            self.fresh_panels.insert(kept);
        }
        if self.restored.contains(&dropped) {
            self.restored.retain(|r| *r != dropped && *r != kept);
            self.restored.push(kept);
        }
        if let Some(table) = self.last_table_tab.remove(&dropped)
            && (was_front || !self.last_table_tab.contains_key(&kept))
        {
            self.last_table_tab.insert(kept, table);
        }
        let mut closed = Vec::new();
        for (connection, tab) in self.closed_tabs.iter_mut() {
            if *connection == dropped {
                *connection = kept;
                closed.push(tab.clone());
            }
        }
        let waits = is_production(kept, cx) || jnana_connections::password_prompt::needs_password(kept, cx);
        if had_tab && ((was_front && !waits) || (had_kept && !kept_was_held)) {
            self.release_held(kept, cx);
        } else if dropped_held {
            self.held.insert(kept);
        }
        // The tabs keep working: when the merged-away copy was open, or was
        // in front and meant to connect, the kept one opens in its place.
        let registry = ConnectionRegistry::global(cx);
        let was_open = matches!(registry.read(cx).status(dropped), ConnStatus::Connected | ConnStatus::Connecting);
        let wanted = was_open || (was_front && !dropped_held && !waits && matches!(registry.read(cx).status(kept), ConnStatus::Idle));
        if had_tab && wanted && !matches!(registry.read(cx).status(kept), ConnStatus::Connected | ConnStatus::Connecting) {
            registry.update(cx, |r, cx| r.connect(kept, jnana_connections::Asked::ByItself, cx));
        }
        // Nothing of a scan's entry was on screen: the person goes on typing
        // where they are.
        let moved = !scanned || had_tab || was_front || !terminals.is_empty();
        self.merged_open.insert(dropped, MovedOpen { kept, queries, scratch, terminals, schemas, edits, folders, pins, remembered, had_tab, duplicates, panels: (theirs, ours), closed });
        self.sync_scratch_titles(cx);
        self.sync_open_tables(cx);
        self.persist_session(cx);
        if moved {
            self.focus_front(window, cx);
        }
        cx.notify();
    }

    /// Undo: what moved goes back to `dropped`, in its own connection tab.
    pub(super) fn on_merge_undone(&mut self, kept: Uuid, dropped: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        // QA D-B: the "Merged…" toast goes with its merge (deferred: its own
        // Undo may be what is running now).
        window.defer(cx, |window, cx| crate::merge::dismiss_toast(window, cx));
        let Some(mut moved) = self.merged_open.remove(&dropped) else {
            cx.notify();
            return;
        };
        debug_assert_eq!(moved.kept, kept);
        if moved.had_tab {
            self.conns.open(dropped);
        }
        for tab in &moved.queries {
            if moved.scratch.as_ref() == Some(tab) {
                continue;
            }
            tab.update(cx, |t, cx| t.move_connection(kept, dropped, cx));
            self.conns.move_query(tab, dropped);
        }
        // The scratch tab comes back from its file, which the merge never
        // touched: the draft tab that stood for it closes.
        if let Some(tab) = &moved.scratch {
            self.conns.remove_query(tab);
            self.drop_queries(std::slice::from_ref(tab), cx);
            if moved.had_tab {
                self.ensure_scratch_tab(dropped, false, window, cx);
            }
        }
        for (connection, tab) in self.terminals.iter_mut() {
            if moved.terminals.contains(tab) {
                *connection = dropped;
                tab.update(cx, |t, cx| t.move_connection(kept, dropped, cx));
            }
        }
        for tab in &moved.terminals {
            crate::agents::allow::sync_tab(tab, cx);
        }
        self.renumber_clashes(dropped, cx);
        let schemas = self.unmerge_schemas(&moved.schemas, kept, dropped, window, cx);
        let edits = self.unmerge_edits(&moved.edits, kept, dropped, window, cx);
        // Back in its own bar, in the order they had.
        let gone: Vec<gpui_kit::EntityId> = moved
            .queries
            .iter()
            .filter(|q| moved.scratch.as_ref() != Some(*q))
            .map(|q| q.entity_id())
            .chain(moved.terminals.iter().map(|t| t.entity_id()))
            .chain(schemas)
            .chain(edits)
            .collect();
        let back: Vec<gpui_kit::EntityId> = self.bar_order.get(&kept).map(|o| o.iter().copied().filter(|id| gone.contains(id)).collect()).unwrap_or_default();
        for id in back {
            self.place_in_bar(dropped, id);
        }
        if let Some(scripts) = jnana_scripts::Scripts::try_global(cx) {
            scripts.update(cx, |s, cx| s.unmerge_folders(kept, &moved.folders, cx));
        }
        jnana_query::pins::undo_move(&moved.pins, cx);
        crate::restore::unmerge_remembered(&mut self.remembered, &moved.remembered, kept);
        for (connection, tab) in &moved.duplicates {
            if self.conns.add_query(*connection, tab.clone()) {
                self.place_in_bar(*connection, tab.entity_id());
            }
        }
        if let Some(theirs) = moved.panels.0 {
            self.panel_states.insert(dropped, theirs);
        }
        if let Some(ours) = moved.panels.1 {
            self.panel_states.insert(kept, ours);
        }
        for (connection, tab) in self.closed_tabs.iter_mut() {
            if *connection == kept
                && let Some(ix) = moved.closed.iter().position(|c| c == tab)
            {
                moved.closed.remove(ix);
                *connection = dropped;
            }
        }
        self.sync_scratch_titles(cx);
        self.sync_open_tables(cx);
        self.persist_session(cx);
        self.focus_front(window, cx);
        cx.notify();
    }
}
