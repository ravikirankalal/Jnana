//! Query tabs: the SQL editor, running and cancelling statements, the results
//! grid and the Messages list. The Activity output is [`jnana_activity`].

mod complete;
mod export;
mod formats;
mod grid;
mod logic;
mod messages;
mod pins;
mod plan;
mod tab;

pub use export::ExportFormat;
pub use formats::{FormatOptions, ResultRows, TextFormat};
pub use grid::ResultsGrid;
pub use plan::{PlanGrid, PlanNode};
pub use tab::{OutputKind, QueryTab, QueryTabEvent, TableTarget};
/// Fixtures for headless UI tests: a run without a database. See
/// [`QueryTab::replay_run`].
#[cfg(any(test, feature = "test-support"))]
pub use tab::test_support;
