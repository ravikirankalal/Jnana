//! Which columns of a table tab's table get used, told to History by name
//! (docs/PHASE38.md): the columns of a filter or sort as it is applied, and of
//! the cells a commit wrote.
//!
//! Not here: keeping and ranking them (`jnana_db::History`), showing them
//! (`jnana_explorer`).

use gpui_kit::App;

use super::ResultsControls;

impl ResultsControls {
    /// The bar changed: the columns of each filter or sort that is new against
    /// the last one seen. A removal, a grouping or a limit is no use of one.
    pub(super) fn count_query_use(&mut self, cx: &App) {
        let seen = &self.last_counted;
        let filtered = self.query.filters.iter().filter(|filter| !seen.filters.contains(filter)).map(|filter| filter.column.clone());
        let sorted = self.query.sorts.iter().filter(|sort| !seen.sorts.contains(sort)).map(|(column, _)| column.clone());
        let columns: Vec<String> = filtered.chain(sorted).collect();
        self.use_columns(&columns, cx);
        self.seen_query();
    }

    /// The bar stands as it was put back (a restored tab, a stop of the trail,
    /// a landing): nobody applied it now.
    pub(super) fn seen_query(&mut self) {
        self.last_counted = self.query.clone();
    }

    /// Tells History, which writes in the background and only logs a failure.
    pub(super) fn use_columns(&self, columns: &[String], cx: &App) {
        let (Some(connection), Some(table), false) = (self.connection, &self.table, columns.is_empty()) else { return };
        if let Some(history) = jnana_connections::StatementLog::try_global(cx).and_then(|log| log.read(cx).history()) {
            history.record_column_use(connection, &table.target.schema, &table.target.name, columns);
        }
    }
}
