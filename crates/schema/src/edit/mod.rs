//! The Edit schema tab (docs/PHASE35.md): one table's definition, or a new
//! table's, edited on a page of its own and applied at once.
//!
//! - tab: [`EditSchemaTab`], what the window holds and hears from
//! - server: what the page asks of the server, and the live answer
//! - read: reading the table, and putting the draft on what was read
//! - change: each change of the draft, undo, redo, and the plan that follows
//! - checks: the reads that tell what a change would run into
//! - apply: running the plan and what is left afterwards
//! - grid: the three sheets as lines and cells, and what each cell holds
//! - commit: what was typed in a cell, put into the draft
//! - offers: what is offered under an open cell
//! - typing: the open cell
//! - keys: the keys on the cells, and going from one to another
//! - words: every sentence the page says about the draft
//! - sheets: the left side, drawn
//! - runs: the right side, drawn
//! - panel: the right side as a view of its own, and where it stands
//! - view: the page around both
//!
//! Not here: the schema tab (the crate's `tab`), the tab in the window
//! (`jnana`), the draft, its statements and running them
//! (`jnana_db::alter`), the page's parts (`jnana_ui::system`).

mod apply;
mod change;
mod checks;
mod commit;
mod grid;
mod keys;
mod offers;
mod panel;
mod read;
mod runs;
mod server;
mod sheets;
mod tab;
#[cfg(test)]
mod tests;
mod typing;
mod view;
mod words;

pub use tab::{EditSchemaEvent, EditSchemaTab};
