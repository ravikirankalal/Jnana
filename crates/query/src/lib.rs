//! Query tabs: the SQL editor, running and cancelling statements, and the
//! results grid with its Activity docked under it (phase 23) — the pane the
//! shell registers (`jnana_ui::panes`), scoped to the tab, plus the tab's
//! own rows for what never reached a server.

mod allow;
mod complete;
pub mod default_schema;
pub mod naming;
mod edit;
mod export;
mod file;
mod find;
mod formats;
mod grid;
mod logic;
mod messages;
pub use messages::cancel_unavailable_copy;
/// Remembered column pins; the app calls [`pins::move_connection`] when it
/// merges duplicate connections (phase 15g).
pub mod pins;
mod plan;
mod statements;
pub mod spot;
pub mod suggest;
#[cfg(test)]
mod suggest_eval;
mod tab;
mod table_load;
mod table_query;
mod table_state;
pub mod txn;
pub mod views;

pub use export::ExportFormat;
pub use formats::{FormatOptions, ResultRows, TextFormat};
pub use grid::{EmptyNote, EmptyText, GridRequest, RequestHandler, ResultsGrid};
pub use plan::{PlanGrid, PlanNode};
pub use file::SaveOutcome;
pub use jnana_scripts::SaveState;
pub use statements::StatementKind;
pub use messages::{Detail, Message, Problem, Tone};
pub use table_load::{LoadProblem, LoadProblemKind};
pub use edit::{EditSession, ReviewEvent, ReviewOutcome, ReviewPanel, ReviewResult, ReviewView};
pub use table_query::{AgentFilter, EditAvailability, PendingChange, PendingKind, StaleRows, TableRows, filter_op, not_null_error};
pub use table_state::TableState;
pub use tab::{AgentTableOpened, CodeRunStep, DeleteAnswer, DeleteRefusal, TABLE_TAB_HAS_NO_EDITOR};
/// Why a file's statements were never sent ([`QueryTab::list_unsent`]), and
/// the tab's own panel rows as the agent is told them
/// ([`QueryTab::not_sent_notes`]).
pub use tab::not_sent::{NotSentNote, Unsent};
pub use tab::{confirmation_buttons, confirmation_question, CONFIRM_CANCEL, AgentNameOutcome, ConfirmAnswer, ConfirmInfo, GutterBadge, HeldCommit, LineEdit, LostStrip, NotRestored, OutputKind, OutputReceipt, QueryTab, QueryTabEvent, Replay, ShowStatementHistory, TableTarget};
/// Fixtures for headless UI tests: a run without a database. See
/// [`QueryTab::replay_run`].
#[cfg(any(test, feature = "test-support"))]
pub use tab::test_support;
