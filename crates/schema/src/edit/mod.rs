//! The Edit schema tab (docs/PHASE35.md): one table's definition, or a new
//! table's, edited on a page of its own and applied at once.
//!
//! - tab: [`EditSchemaTab`], what the window holds and hears from
//!
//! Not here: the schema tab (the crate's `tab`), the tab in the window
//! (`jnana`), the draft, its statements and running them
//! (`jnana_db::alter`), the page's parts (`jnana_ui::system`).

mod tab;

pub use tab::{EditSchemaEvent, EditSchemaTab};
