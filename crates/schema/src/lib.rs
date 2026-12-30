//! A table's schema tab (docs/PHASE34.md): one table's columns and the tables
//! its foreign keys tie it to, as the isometric map or as a list.
//!
//! - tab: [`SchemaTab`], what the window holds and hears from
//! - read: what is read of the table, its keys and its neighbours, and again
//!   when they may have changed
//! - arrange: the related tables, their keys and their places
//! - view: the path row, what is said, and the map
//! - list: the same relations as rows
//! - edit: the Edit schema tab (docs/PHASE35.md), [`EditSchemaTab`]
//!
//! Not here: the tab in the window (`jnana`), how the map is drawn
//! (`jnana_ui::system::SchemaMap`), reading and keeping keys
//! (`jnana_connections::keys`).

mod arrange;
mod edit;
mod list;
mod read;
mod tab;
#[cfg(test)]
mod tests;
mod view;

#[cfg(debug_assertions)]
pub use edit::{DriverEdit, DriverState};
pub use edit::{EditSchemaEvent, EditSchemaTab};
pub use tab::{SchemaTab, SchemaTabEvent};
