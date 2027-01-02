//! Following a foreign key from a table tab's rows (docs/PHASE33.md): what a
//! cell or a menu line leads to, as a table and typed filters; going there on
//! the tab's trail or asking the app for a new tab; what the landing shows
//! (its note, the selected key cell, no recent view); and the cell menu's
//! items.
//!
//! - menu: "where this row leads and what points to it", and its counts
//!
//! Not here: reading the keys (`jnana_connections::keys`), the arrow and the
//! event it raises (`crate::grid`), the line under the rows (`keys`), the
//! trail itself (`crate::tab`), opening a tab (the app).

use std::rc::Rc;

use gpui_kit::component::notification::Notification;
use gpui_kit::{Pixels, Point};
use jnana_connections::ForeignKeys;
use jnana_db::ForeignKey;

use super::*;
use crate::formats::unshown;
use crate::grid::{Follow, FollowEvent, FollowKey, Offer};
use crate::tab::{QueryTabEvent, TableTarget};

mod menu;
pub(super) use menu::OpenFollowMenu;

/// Where a follow goes.
#[derive(Debug, Clone)]
struct Dest {
    target: TableTarget,
    filters: Vec<Filter>,
    /// To the row a key points to (not to the rows that point here).
    outgoing: bool,
}

/// The values on screen in `names` of data row `row`, each with its column's
/// type; `None` when one is NULL, wasn't shown, or isn't a column.
fn values(grid: &ResultsGrid, row: usize, names: &[String]) -> Option<Vec<(String, String)>> {
    names
        .iter()
        .map(|name| {
            let c = grid.column_index(name)?;
            let value = grid.on_screen(row, c)?;
            let column = grid.columns().get(c)?;
            (!unshown(column, Some(value))).then(|| (value.to_string(), column.type_name.clone()))
        })
        .collect()
}

/// `columns` each equal to its value, typed.
fn equal(columns: &[String], values: Vec<(String, String)>) -> Vec<Filter> {
    columns.iter().zip(values).map(|(column, (value, type_name))| Filter::new(column.clone(), type_name, FilterOp::Eq, value)).collect()
}

/// The row `key` leads to from the row whose key columns hold `values`.
fn out_dest(key: &ForeignKey, values: Vec<(String, String)>) -> Dest {
    Dest { target: TableTarget::new(key.to.0.clone(), key.to.1.clone()), filters: equal(&key.to_cols, values), outgoing: true }
}

/// A table's name as said beside one in `schema`.
fn label(schema: &str, table: &(String, String)) -> String {
    if table.0 == schema { table.1.clone() } else { format!("{}.{}", table.0, table.1) }
}

fn said(filters: &[Filter]) -> String {
    filters.iter().map(crate::tab::condition).collect::<Vec<_>>().join(" and ")
}

/// Whether `error` says a table or a column of the query isn't there.
fn names_something_missing(engine: Engine, error: &str) -> bool {
    let code = jnana_db::error::DbError::parse(engine, error).code;
    matches!(code.as_deref(), Some("42P01" | "42703" | "1146" | "1054" | "ORA-00942" | "ORA-00904"))
}

impl ResultsControls {
    /// Hears the follows of this table's grids.
    pub(super) fn hear_follows(&mut self, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        self.follow = Some(Rc::new(move |event, window, cx| {
            _ = me.update(cx, |this, cx| this.on_follow(event, window, cx));
        }));
    }

    fn on_follow(&mut self, event: FollowEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            FollowEvent::Cell(follow) => {
                let at = window.mouse_position();
                self.follow_cell(follow, at, window, cx);
            }
            FollowEvent::Back => {
                let tab = self.tab.clone();
                window.defer(cx, move |window, cx| {
                    _ = tab.update(cx, |tab, cx| tab.step_back(window, cx));
                });
            }
        }
    }

    /// ⌥↵, ⌥⇧↵, the palette and the View menu: follows the selected cell,
    /// or opens the menu at it. Where there is nothing to follow it says so.
    /// False while the open cell's field has the keyboard: the keys are its.
    pub(crate) fn follow_selected(&mut self, new_tab: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.follow_press(new_tab, false, window, cx)
    }

    /// [`Self::follow_selected`]. `kept`: the press was kept and is done now;
    /// it never reads keys whose read failed (or it would wait, fail and start
    /// over without end), it says why. A new press reads them once more.
    fn follow_press(&mut self, new_tab: bool, kept: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(grid) = self.grid().filter(|g| g.read(cx).delegate().is_typing()) {
            if grid.read(cx).delegate().field_focused(window, cx) {
                return false;
            }
            // A cell left open without the keyboard is settled first.
            self.close_cell(cx);
        }
        // Pressed while a followed table's rows, or the table's keys, are on
        // their way: the press is kept and done when they are in.
        if !(kept && self.keys_failed(cx).is_some()) {
            self.want_keys(cx);
        }
        if (self.arriving && !self.load_failed) || self.keys_reading(cx) {
            self.follow_asked = Some(new_tab);
            return true;
        }
        let own = self.table.is_some() && self.applied.group.is_none() && self.shown.as_ref().is_some_and(|s| s.from_table);
        // The keys couldn't be read, or there was no connection to read them
        // from: the menu at the cell says why.
        let unread = own && self.keys_unread(cx);
        let why = self.keys_failed(cx).or_else(|| unread.then(|| "Not connected: the keys weren’t read.".into()));
        if own && let Some(why) = why {
            let cell = self.grid().and_then(|grid| {
                let table = grid.read(cx);
                let (row, col) = table.selected_cell()?;
                let at = crate::grid::cell_corner(table, row, col, cx);
                Some((table.delegate().data_row(row)?, at))
            });
            match cell {
                Some((row, at)) => {
                    let at = at.unwrap_or_else(|| window.mouse_position());
                    self.show_follow_menu(row, new_tab, at, window, cx);
                }
                None => {
                    let words = if unread { why } else { format!("Couldn’t read the keys: {why}").into() };
                    window.push_notification(Notification::warning(words), cx);
                }
            }
            return true;
        }
        let found = match self.grid().filter(|_| own) {
            None => Err("Nothing to follow here."),
            Some(grid) => {
                let table = grid.read(cx);
                let delegate = table.delegate();
                match table.selected_cell() {
                    None => Err("Select a cell to follow its key."),
                    Some((row, col)) if matches!(delegate.offer(row, col), Some(Offer::Null)) => Err("NULL points to no row."),
                    Some((row, col)) => delegate
                        .follow_from(row, col, new_tab)
                        .map(|follow| (follow, crate::grid::cell_corner(table, row, col, cx)))
                        .ok_or("Nothing to follow from this cell."),
                }
            }
        };
        match found {
            Ok((follow, at)) => {
                let at = at.unwrap_or_else(|| window.mouse_position());
                self.follow_cell(follow, at, window, cx);
            }
            Err(why) => window.push_notification(Notification::info(why), cx),
        }
        true
    }

    /// Does the follow that was pressed before it could be done, once it can.
    pub(super) fn run_asked_follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(new_tab) = self.follow_asked else { return };
        if self.keys_reading(cx) {
            return;
        }
        self.follow_asked = None;
        let me = cx.entity().downgrade();
        // Once the grid has what this update is putting on it.
        window.defer(cx, move |window, cx| _ = me.update(cx, |this, cx| this.follow_press(new_tab, true, window, cx)));
    }

    /// One key follows; several, or a cell with none, open the menu at `at`.
    fn follow_cell(&mut self, follow: Follow, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        match follow.out.as_slice() {
            [one] => self.follow_key(one, follow.row, follow.new_tab, window, cx),
            _ => self.open_follow_menu(follow.row, follow.new_tab, at, window, cx),
        }
    }

    fn follow_key(&mut self, key: &FollowKey, row: usize, new_tab: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(grid) = self.grid() else { return };
        // The values the grid raised, with their columns' types.
        let Some(values) = values(grid.read(cx).delegate(), row, &key.key.from_cols) else { return };
        self.go(out_dest(&key.key, values), new_tab, window, cx);
    }

    /// Goes to `to`: the next stop of this tab's trail, or a new tab when
    /// asked for one, or when changes here are open (they stay in view).
    fn go(&mut self, to: Dest, new_tab: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.table.as_ref() else { return };
        let (schema, back) = (table.target.schema.clone(), table.target.name.clone());
        // What is still being typed counts as a change.
        self.close_cell(cx);
        let changes = !self.edits.journal.is_empty();
        let said = said(&to.filters);
        let note = to.outgoing.then(|| EmptyNote::NoRow {
            table: label(&schema, &(to.target.schema().to_string(), to.target.name().to_string())),
            condition: said.clone(),
            back,
            uncommitted: changes,
        });
        if changes {
            window.push_notification(Notification::info("Opened in a new tab: this one has changes open."), cx);
        }
        let tab = self.tab.clone();
        let Dest { target, filters, .. } = to;
        // Deferred: the tab may be updating these controls now.
        window.defer(cx, move |window, cx| {
            _ = tab.update(cx, |tab, cx| {
                // Following reads a table: not while Reconnect is awaited,
                // in this tab or in one opened from it.
                if tab.waits_for_users_reconnect(cx) {
                    tab.hold_send(cx);
                    return;
                }
                if new_tab || changes {
                    cx.emit(QueryTabEvent::OpenFollowed { target, filters, said: said.into(), note });
                    return;
                }
                let from = tab.results_controls().entity_id();
                jnana_connections::acts::by_user(cx.entity_id(), jnana_connections::acts::Did::Followed, cx);
                tab.follow_to(target, filters, said, window, cx);
                let landed = tab.results_controls().clone();
                if landed.entity_id() != from {
                    landed.update(cx, |c, cx| c.set_landing(note, cx));
                }
            });
        });
    }

    /// The rows of the table query are in: after a follow, the first row's
    /// key cell is selected, so the next follow starts there.
    pub(super) fn land(&mut self, table: &Entity<TableState<ResultsGrid>>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.arriving || table.read(cx).delegate().loaded_at().is_none() {
            return;
        }
        self.arriving = false;
        let Some(column) = self.applied.filters.first().map(|f| f.column.clone()) else { return };
        table.update(cx, |t, cx| {
            let grid = t.delegate();
            let Some(c) = grid.column_index(&column) else { return };
            let col = (0..grid.lead() + grid.columns().len()).find(|&col| grid.data_col(col) == Some(c));
            if let Some(col) = col.filter(|_| grid.row_count() > 0) {
                t.set_selected_cell(0, col, cx);
            }
        });
        // The keyboard goes on into the grid only from the tab itself, never
        // from where the user took it meanwhile.
        if let Some(from) = self.tab_focus.clone().filter(|f| f.is_focused(window)) {
            table.update(cx, |t, cx| {
                t.delegate_mut().take_keys_when_drawn(from);
                cx.notify();
            });
        }
        self.run_asked_follow(window, cx);
    }

    /// A followed table's load failed: a table or column that isn't there
    /// means the keys held are out of date.
    pub(crate) fn follow_failed(&mut self, engine: Engine, error: &str, cx: &mut Context<Self>) {
        let followed = self.landed.is_some();
        if let Some(connection) = self.connection.filter(|_| followed && names_something_missing(engine, error)) {
            ForeignKeys::global(cx).update(cx, |k, cx| k.forget(connection, cx));
        }
    }

    /// The cell menu's "Go to …", "Go to it in a new tab" and "Rows that
    /// point here…" for the cell at (view row, table column).
    pub(crate) fn follow_cell_menu(controls: WeakEntity<Self>, mut menu: PopupMenu, at: (usize, usize), cx: &App) -> PopupMenu {
        let Some(entity) = controls.upgrade() else { return menu };
        let this = entity.read(cx);
        let (Some(table), Some(grid)) = (this.table.as_ref(), this.grid()) else { return menu };
        let state = grid.read(cx);
        let delegate = state.delegate();
        let ready = delegate.follows_cells() && this.shown.as_ref().is_some_and(|s| s.from_table);
        let Some(follow) = delegate.follow_from(at.0, at.1, false).filter(|_| ready) else { return menu };
        if follow.out.is_empty() && !follow.incoming {
            return menu;
        }
        let one = follow.out.len() == 1;
        for key in &follow.out {
            let Some(values) = values(delegate, follow.row, &key.key.from_cols) else { continue };
            let dest = out_dest(&key.key, values);
            let words = format!("Go to {} {}", label(&table.target.schema, &key.key.to), said(&dest.filters));
            let item = |words: String, new_tab: bool| {
                let (controls, dest) = (controls.clone(), dest.clone());
                PopupMenuItem::new(words).on_click(move |_, window, cx| {
                    _ = controls.update(cx, |this, cx| this.go(dest.clone(), new_tab, window, cx));
                })
            };
            menu = menu.item(item(words, false));
            if one {
                menu = menu.item(item("Go to it in a new tab".to_string(), true));
            }
        }
        if follow.incoming {
            let (controls, row) = (controls.clone(), follow.row);
            menu = menu.item(PopupMenuItem::new("Rows that point here…").on_click(move |_, window, cx| {
                let at = window.mouse_position();
                _ = controls.update(cx, |this, cx| this.open_follow_menu(row, false, at, window, cx));
            }));
        }
        menu.separator()
    }
}
