//! Which table Table details is about: the table of the tab in front, or the
//! one the user chose (phase 38, board `table-details`), shown while that tab
//! stays in front. A choice ends when another tab comes to the front, when a
//! key is followed in the tab, with the front tab's own table chosen, or with
//! the panel closed.
//!
//! Not here: what the panel draws (`jnana_explorer::Inspector`), whether it
//! stands at all (side_panel.rs), and which table is followed
//! (`sync_table_context`).

use jnana_explorer::{DetailsContext, TableName};

use super::panels_follow::Kind;
use super::*;

/// A table the user chose, and the tab that was in front when they did.
pub(super) struct Chosen {
    pub(super) connection: Uuid,
    table: TableName,
    tab: Option<(Kind, EntityId, Uuid)>,
}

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

    /// A choice lasts while its tab is in front: with another there, the
    /// panel is about that tab's table again.
    pub(super) fn end_choice_on_another_tab(&mut self, cx: &App) {
        let front = self.front_tab(cx);
        if self.chosen_details.as_ref().is_some_and(|c| c.tab != front) {
            self.chosen_details = None;
        }
    }

    /// Tells the panel where things stand: the connection in front, what is
    /// followed and what was chosen.
    pub(super) fn sync_details(&mut self, followed: Option<TableName>, cx: &mut Context<Self>) {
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
                chosen: self.chosen_details.as_ref().filter(|c| c.connection == connection).map(|c| c.table.clone()),
                followed,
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
        let own = self.conns.active_id() == Some(connection) && self.front_table_name(cx).as_ref() == Some(&table);
        let tab = self.front_tab(cx);
        self.chosen_details = (!own).then_some(Chosen { connection, table, tab });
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

    /// Whether the panel is on a chosen table (the driver's read).
    pub fn details_kept(&self) -> bool {
        let active = self.conns.active_id();
        self.chosen_details.as_ref().is_some_and(|c| Some(c.connection) == active)
    }
}
