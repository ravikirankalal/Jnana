//! Query tabs: the SQL editor, running and cancelling statements, and the
//! results grid, beside each tab's Activity (phase 29): what its runs sent,
//! their results, and the rows for what never reached a server.

mod agent_cut;
mod allow;
mod complete;
pub mod default_schema;
mod esc_stops;
pub mod naming;
mod export;
mod file;
mod find;
mod formats;
mod grid;
mod grid_view;
mod logic;
mod messages;
pub use messages::cancel_unavailable_copy;
mod mounted;
pub use mounted::mounted_grid;
/// Remembered column pins; the app calls [`pins::move_connection`] when it
/// merges duplicate connections (phase 15g).
pub mod pins;
mod plan;
mod statements;
pub mod spot;
mod sql_layout;
pub mod suggest;
#[cfg(test)]
mod suggest_eval;
mod tab;
mod table_load;
mod table_query;
mod table_state;
pub mod txn;
pub mod views;

pub use agent_cut::cut_for_agent;
#[cfg(feature = "test-support")]
pub use export::begin_export_for_test;
pub use export::{ExportFormat, abandon_exports, running_exports};
pub use formats::{FormatOptions, ResultRows, TextFormat, not_shown_note};
pub use grid::{EmptyNote, EmptyText, Follow, FollowEvent, FollowHandler, FollowKey, GridRequest, RequestHandler, ResultsGrid};
pub use plan::{PlanGrid, PlanNode};
pub use file::{NotWritten, SaveOutcome, UNREADABLE_STATEMENT};
pub use jnana_scripts::SaveState;
pub use statements::StatementKind;
pub use messages::{Detail, Message, Problem, Tone};
pub use table_load::{LoadProblem, LoadProblemKind};
pub use table_query::{AfterSave, AgentAdded, AgentCard, AgentCell, AgentEdit, AgentEditRefusal, AgentFilter, AgentHeld, AgentOutcome, AgentRan, AgentRunRefused, AgentTicket, CardRow, EditAvailability, EndedBy, LastEnd, PendingChange, PendingState, PlannedCell, PlannedDelete, PlannedEdit, PlannedRow, RefusedChange, StaleRows, TableRows, filter_op, not_null_error};
#[cfg(any(test, feature = "test-support"))]
pub use table_query::StandInEdits;
pub use table_state::TableState;
pub use tab::{AgentTableOpened, CodeRunStep, DeleteAnswer, DeleteRefusal, TABLE_TAB_HAS_NO_EDITOR};
/// Why a file's statements were never sent ([`QueryTab::list_unsent`]), and
/// the tab's own panel rows as the agent is told them
/// ([`QueryTab::not_sent_notes`]).
pub use tab::not_sent::{NotSentNote, Unsent};
pub use tab::{confirmation_buttons, confirmation_question, CONFIRM_CANCEL, AgentNameOutcome, CardSql, ConfirmAnswer,ConfirmInfo, GutterBadge, HeldCommit, Left, LineEdit, LostStrip, NotRestored, OutputKind, OutputReceipt, QueryTab, QueryTabEvent, Replay, SqlPlusStop, TableStop, TableTarget};
/// Fixtures for headless UI tests: a run without a database. See
/// [`QueryTab::replay_run`].
#[cfg(any(test, feature = "test-support"))]
pub use tab::test_support;
