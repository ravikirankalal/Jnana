//! Query tabs: the SQL editor, running and cancelling statements, the results
//! grid and the Messages list. The Activity output is [`jnana_activity`].

mod grid;
mod logic;
mod messages;
mod tab;

pub use grid::ResultsGrid;
pub use tab::{OutputKind, QueryTab, QueryTabEvent};
