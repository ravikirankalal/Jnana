//! Phase 15c: what a merge does to the window. The merged-away copy's
//! query, file, table, terminal and history tabs move to the kept
//! connection in place (order and the front tab kept); its pins, script
//! folders and remembered tabs follow; Undo moves them back.

use std::path::PathBuf;

use gpui_kit::{Context, Entity, Window};
use jnana_connections::{ConnStatus, ConnectionRegistry, ProfileStore};
use jnana_query::QueryTab;
use uuid::Uuid;

use super::Workspace;

/// What one merge moved, kept until Undo or quit.
pub(crate) struct MovedOpen {
    kept: Uuid,
    queries: Vec<Entity<QueryTab>>,
    /// The merged-away copy's scratch tab, now "Scratch (from {name})".
    scratch: Option<Entity<QueryTab>>,
    terminals: Vec<Entity<jnana_terminal::TerminalTab>>,
    histories: Vec<Entity<jnana_history::HistoryTab>>,
    folders: Vec<PathBuf>,
    /// The pins that moved (Undo puts back only those).
    pins: jnana_query::pins::PinsMove,
    /// What the merged-away copy's closed tabs remembered (QA D3).
    remembered: crate::restore::RememberedMove,
    /// Whether the merged-away copy had a connection tab.
    had_tab: bool,
}

impl Workspace {
    /// How many query, file and table tabs connection `id` has open (the
    /// merge sheet's "2 open tabs"). An empty scratch tab doesn't count.
    pub fn conn_tab_count(&self, id: Uuid, cx: &gpui_kit::App) -> usize {
        self.conns.get(id).map_or(0, |c| c.queries.len() + c.scratch.iter().filter(|s| !s.read(cx).sql(cx).trim().is_empty()).count())
    }

    /// `dropped` was merged into `kept`: its tabs join `kept`'s.
    pub(super) fn on_merged(&mut self, kept: Uuid, dropped: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let store = ProfileStore::global(cx);
        let dropped_name = store.read(cx).undo_for(kept).map(|u| u.dropped.display_name()).unwrap_or_default();
        // The merged-away copy's tabs land on a read-only connection they
        // weren't on: each says so once.
        let turns_read_only = store.read(cx).profile(kept).is_some_and(|p| p.read_only) && store.read(cx).undo_for(kept).is_some_and(|u| !u.dropped.read_only);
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
        // Terminals and history tabs: the same entities, under the kept id.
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
        let mut histories = Vec::new();
        for (connection, tab) in self.histories.iter_mut() {
            if *connection == dropped {
                *connection = kept;
                tab.update(cx, |t, cx| t.move_connection(dropped, kept, cx));
                histories.push(tab.clone());
            }
        }
        // In the kept bar: its scratch (now a tab) first, then the rest in
        // their own order.
        for id in scratch.iter().map(|s| s.entity_id()).chain(dropped_order) {
            self.place_in_bar(kept, id);
        }
        // Pins, script folders, and what a closed tab remembered.
        let pins = jnana_query::pins::move_connection(dropped, kept, cx);
        let folders = jnana_scripts::Scripts::try_global(cx)
            .map(|s| s.update(cx, |s, cx| s.merge_folders(dropped, kept, cx)))
            .unwrap_or_default();
        let remembered = crate::restore::merge_remembered(&mut self.remembered, dropped, kept);
        // The tabs keep working: when the merged-away copy was open, the
        // kept one opens in its place.
        let registry = ConnectionRegistry::global(cx);
        let was_open = matches!(registry.read(cx).status(dropped), ConnStatus::Connected | ConnStatus::Connecting);
        if had_tab && was_open && !matches!(registry.read(cx).status(kept), ConnStatus::Connected | ConnStatus::Connecting) {
            registry.update(cx, |r, cx| r.connect(kept, cx));
        }
        self.merged_open.insert(dropped, MovedOpen { kept, queries, scratch, terminals, histories, folders, pins, remembered, had_tab });
        self.sync_scratch_titles(cx);
        self.sync_open_tables(cx);
        self.persist_session(cx);
        self.focus_front(window, cx);
        cx.notify();
    }

    /// Undo: what moved goes back to `dropped`, in its own connection tab.
    pub(super) fn on_merge_undone(&mut self, kept: Uuid, dropped: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        // QA D-B: the "Merged…" toast goes with its merge (deferred: its own
        // Undo may be what is running now).
        window.defer(cx, |window, cx| crate::merge::dismiss_toast(window, cx));
        let Some(moved) = self.merged_open.remove(&dropped) else {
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
        for (connection, tab) in self.histories.iter_mut() {
            if moved.histories.contains(tab) {
                *connection = dropped;
                tab.update(cx, |t, cx| t.move_connection(kept, dropped, cx));
            }
        }
        // Back in its own bar, in the order they had.
        let gone: Vec<gpui_kit::EntityId> = moved
            .queries
            .iter()
            .filter(|q| moved.scratch.as_ref() != Some(*q))
            .map(|q| q.entity_id())
            .chain(moved.terminals.iter().map(|t| t.entity_id()))
            .chain(moved.histories.iter().map(|h| h.entity_id()))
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
        self.sync_scratch_titles(cx);
        self.sync_open_tables(cx);
        self.persist_session(cx);
        self.focus_front(window, cx);
        cx.notify();
    }
}
