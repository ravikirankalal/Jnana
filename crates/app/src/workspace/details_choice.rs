//! Which table Table details is about: what it follows, and the table the
//! user chose, which stays while tabs change (phase 38, board
//! `table-details`). The choice is per connection and ends with Follow tabs,
//! with the front tab's own table chosen, or with the panel closed.
//!
//! Not here: what the panel draws (`jnana_explorer::Inspector`), whether it
//! stands at all (side_panel.rs), and which table is followed
//! (`sync_table_context`).

use jnana_explorer::{DetailsContext, TableName};

use super::*;

fn named(target: &TableTarget) -> TableName {
    TableName { schema: target.schema().clone(), name: target.name().clone() }
}

impl Workspace {
    /// The table of the tab in front; none with a terminal there.
    fn front_table_name(&self, cx: &App) -> Option<TableName> {
        if self.front_terminal().is_some() {
            return None;
        }
        self.front_table(cx).map(|(_, target)| named(&target))
    }

    /// Tells the panel where things stand: the connection in front, what is
    /// followed (`from_tab` names the table tab it comes from when that tab
    /// is not the one in front) and what was chosen.
    pub(super) fn sync_details(&mut self, followed: Option<TableName>, from_tab: Option<SharedString>, cx: &mut Context<Self>) {
        let context = self.conns.active_id().map(|connection| {
            let mut open: Vec<TableName> = self
                .conns
                .get(connection)
                .into_iter()
                .flat_map(|c| c.all())
                .filter_map(|tab| tab.read(cx).table_target().map(named))
                .collect();
            open.extend(self.schemas.iter().filter(|(c, _)| *c == connection).map(|(_, tab)| {
                let tab = tab.read(cx);
                TableName { schema: tab.schema().clone(), name: tab.name().clone() }
            }));
            DetailsContext {
                connection,
                chosen: self.chosen_details.get(&connection).cloned(),
                followed,
                from_tab,
                front_table: self.front_table_name(cx),
                open,
            }
        });
        self.inspector.update(cx, |inspector, cx| inspector.sync(context, cx));
    }

    /// The user's choice of a table: from the panel's list, along a foreign
    /// key, or "Table details" in a table's menu. Choosing the front tab's
    /// own table is following it.
    pub(super) fn choose_details(&mut self, connection: Uuid, schema: SharedString, name: SharedString, cx: &mut Context<Self>) {
        let table = TableName { schema, name };
        if self.conns.active_id() == Some(connection) && self.front_table_name(cx).as_ref() == Some(&table) {
            self.chosen_details.remove(&connection);
        } else {
            self.chosen_details.insert(connection, table);
        }
    }

    /// Ends `connection`'s choice: Follow tabs.
    pub(super) fn follow_tabs(&mut self, connection: Uuid, cx: &mut Context<Self>) {
        self.chosen_details.remove(&connection);
        self.sync_table_context(cx);
    }

    /// ⌘⇧I and the palette's "Choose a table for the details": the panel
    /// with its list of tables open. Nothing on a tab without Table details.
    pub(super) fn choose_details_table(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.details_unavailable() || self.conns.active_id().is_none() {
            return;
        }
        if !self.show_inspector {
            self.set_inspector_visible(true, cx);
        }
        self.inspector.update(cx, |inspector, cx| inspector.open_chooser(window, cx));
    }

    /// Whether the panel stays on a chosen table (the driver's read).
    pub fn details_kept(&self) -> bool {
        self.conns.active_id().is_some_and(|id| self.chosen_details.contains_key(&id))
    }
}
