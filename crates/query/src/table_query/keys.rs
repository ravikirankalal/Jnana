//! A table tab's foreign keys, brought to its grid (docs/PHASE33.md): asked
//! for once the table query's rows are in, handed to the grid as they arrive,
//! the selected cell kept for its arrow, the line under the rows, and who
//! hears a follow.
//!
//! Not here: reading and forgetting the keys (`jnana_connections::keys`), what
//! the grid offers and draws (`crate::grid`), and following itself.

use jnana_connections::{ForeignKeys, Known};

use super::*;
use crate::grid::{FollowHandler, Offer};

impl ResultsControls {
    /// Who hears a follow from this tab's grids. Without one there is no
    /// arrow and no key in the line under the rows.
    pub fn set_follow_handler(&mut self, handler: Option<FollowHandler>, cx: &mut Context<Self>) {
        self.follow = handler;
        self.apply_keys(cx);
        cx.notify();
    }

    /// The query as it stands now is where a follow lands: its first row's
    /// key cell is selected when the rows are in, and it is no recent view
    /// until its filters change. `note`: what its empty result means (a
    /// followed row that isn't there); a change to the query ends that.
    pub fn set_landing(&mut self, note: Option<EmptyNote>, cx: &mut Context<Self>) {
        self.landing = note.map(|note| (self.query.clone(), note));
        self.landed = Some(self.query.filters.clone());
        self.seen_query();
        self.arriving = true;
        cx.notify();
    }

    /// The focus of the table tab itself.
    pub(crate) fn set_tab_focus(&mut self, focus: gpui_kit::FocusHandle) {
        self.tab_focus = Some(focus);
    }

    /// This table was followed to from the one before it in the trail: the
    /// row that isn't there offers the way back.
    pub(crate) fn set_behind(&mut self) {
        self.behind = true;
    }

    /// The connection and schema of the table whose rows are on show.
    fn keyed_rows(&self, cx: &App) -> Option<(Uuid, String)> {
        let table = self.table.as_ref()?;
        let shown = self.shown.as_ref().filter(|s| s.from_table)?;
        shown.table.upgrade()?.read(cx).delegate().loaded_at()?;
        Some((self.connection?, table.target.schema.clone()))
    }

    /// The table query's rows are in: reads its schema's keys, once for every
    /// tab on it.
    pub(super) fn want_keys(&mut self, cx: &mut Context<Self>) {
        let Some((connection, schema)) = self.keyed_rows(cx) else { return };
        ForeignKeys::global(cx).update(cx, |k, cx| k.want(connection, &schema, cx));
    }

    /// Whether the keys of the table on show are being read.
    pub(super) fn keys_reading(&self, cx: &App) -> bool {
        let Some((connection, schema)) = self.keyed_rows(cx) else { return false };
        let Some(table) = self.table.as_ref() else { return false };
        matches!(ForeignKeys::global(cx).read(cx).out_of(connection, &schema, &table.target.name), Known::Reading)
    }

    /// Whether the keys of the table on show were never asked of a server:
    /// there is no connection to ask.
    pub(super) fn keys_unread(&self, cx: &App) -> bool {
        let Some((connection, schema)) = self.keyed_rows(cx) else { return false };
        let Some(table) = self.table.as_ref() else { return false };
        matches!(ForeignKeys::global(cx).read(cx).out_of(connection, &schema, &table.target.name), Known::NotAsked)
    }

    /// Why the keys of the table on show couldn't be read, if they couldn't.
    pub(super) fn keys_failed(&self, cx: &App) -> Option<SharedString> {
        let (connection, schema) = self.keyed_rows(cx)?;
        let table = self.table.as_ref()?;
        match ForeignKeys::global(cx).read(cx).out_of(connection, &schema, &table.target.name) {
            Known::Failed(why) => Some(why),
            _ => None,
        }
    }

    /// The keys held have changed. Forgotten ones are read again while rows
    /// are on show; a failed read waits for the next run.
    pub(super) fn keys_arrived(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_keys(cx);
        // A follow pressed while they were read (not one waiting for rows).
        if !self.arriving {
            self.run_asked_follow(window, cx);
        }
        let Some((connection, schema)) = self.keyed_rows(cx) else { return };
        let Some(name) = self.table.as_ref().map(|t| t.target.name.clone()) else { return };
        if ForeignKeys::global(cx).read(cx).out_of(connection, &schema, &name) == Known::NotAsked {
            self.want_keys(cx);
        }
    }

    /// Puts what is known of the table's keys on the grid of its rows.
    /// Grouped rows have nothing to follow.
    pub(super) fn apply_keys(&mut self, cx: &mut Context<Self>) {
        let (Some(table), Some(connection)) = (self.table.as_ref(), self.connection) else { return };
        let Some(grid) = self.shown.as_ref().filter(|s| s.from_table).and_then(|s| s.table.upgrade()) else { return };
        let (schema, name) = (table.target.schema.clone(), table.target.name.clone());
        let keys = ForeignKeys::global(cx);
        let held = keys.read(cx);
        let found = match (held.out_of(connection, &schema, &name), held.into_so_far(connection, &schema, &name)) {
            (Known::Known(out), Known::Known(into)) if self.applied.group.is_none() => Some((out, into)),
            _ => None,
        };
        let handler = self.follow.clone();
        let behind = self.behind;
        grid.update(cx, |t, cx| {
            let grid = t.delegate_mut();
            grid.set_follow_handler(handler);
            grid.set_way_back(behind);
            match found {
                Some((out, into)) => grid.set_foreign_keys(&schema, &out, &into),
                None => grid.clear_foreign_keys(),
            }
            cx.notify();
        });
    }

    /// Keeps the grid's selected cell, which shows its arrow.
    pub(super) fn keep_selected_way(&self, table: &Entity<TableState<ResultsGrid>>, cx: &mut Context<Self>) {
        let at = table.read(cx).selected_cell();
        table.update(cx, |t, cx| {
            if t.delegate_mut().set_selected_way(at) {
                cx.notify();
            }
        });
    }

    /// For the line under the rows: where the selected cell leads and the key
    /// that goes there, then the same for a narrow window. `None` while a
    /// cell is typed into, and where there is nothing to follow.
    pub(super) fn follow_hint(&self, cx: &App) -> Option<(String, String)> {
        let grid = self.grid()?;
        let table = grid.read(cx);
        if table.delegate().typing(cx).is_some() {
            return None;
        }
        let (row, col) = table.selected_cell()?;
        let offer = table.delegate().offer(row, col)?;
        let (follow, apart) = if cfg!(target_os = "macos") { ("⌥↵", "⌥⇧↵") } else { ("Alt+↵", "Alt+Shift+↵") };
        let (long, short) = match offer {
            // Changes not committed stay in view: the row opens elsewhere.
            Offer::Out(to, condition) if self.has_pending_changes(cx) => {
                (format!("{follow} {to} {condition}, in a new tab: this one has changes open"), format!("{follow} in a new tab"))
            }
            Offer::Out(to, condition) => (format!("{follow} {to} {condition} · {apart} in a new tab"), format!("{follow} {to}")),
            Offer::Several => (format!("{follow} where it leads"), format!("{follow} where")),
            Offer::Incoming => (format!("{follow} rows that point here"), format!("{follow} rows")),
            Offer::Null => ("NULL points to no row".to_string(), "NULL points to no row".to_string()),
        };
        Some(match self.editing {
            true => (format!("↵ edit · {long}"), format!("↵ edit · {short}")),
            false => (long, short),
        })
    }
}
