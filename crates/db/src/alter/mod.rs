//! Changing a table's definition (docs/PHASE35.md): read it, draft changes,
//! turn them into the exact statements, and apply them.
//!
//! - `table`: the table as it is on the server ([`TableSchema`]).
//! - `draft`: the table as it is wanted ([`Draft`]), its edits, what becomes
//!   of it on a newly read table, and its saved form.
//! - `offer`: what each engine has, so a choice is shown or not ([`Offer`]).
//! - `plan`: the ordered statements ([`AlterPlan`]) with what each changes,
//!   costs and loses.
//! - `diff`: what differs between draft and table, what stops a plan, and new
//!   keys' names; each engine writes its statements from it
//!   (`engine/<name>/alter.rs`).
//! - `check`: the reads that tell beforehand what would be refused or broken
//!   ([`DraftCheck`]).
//! - `convert`: the changes of type a server can't make as the column stands.
//! - `fit`: how each type of the list would suit a column ([`TypeFit`]).
//! - `read`: the connection's metadata reads for all of the above.
//! - `apply`: running a plan on a session of its own ([`ApplyReport`]).
//!
//! Not here: the page (`crates/schema`), the tab (`crates/app`), grid edits of
//! rows (`sql::EditPlan`), the inspector's details (`inspect`).

mod apply;
mod check;
pub(crate) mod convert;
pub(crate) mod diff;
mod draft;
mod fit;
mod offer;
mod plan;
mod read;
mod table;

pub use apply::{ApplyEvent, ApplyOutcome, ApplyReport, NotStarted, StepState};
pub use check::{CHECK_LIMIT, CheckAnswer, CheckWhat, DraftCheck};
pub use draft::{
    ColumnDefault, ColumnLine, Conflict, ConflictWhy, DRAFT_VERSION, Draft, DraftKey, DraftKeyColumn, DraftLine, KeyLine,
    LineId, LineState, NewKey, RebaseNote, Rebased,
};
pub use fit::{FitContext, Risk, TypeFit, Unfit};
pub use offer::{Offer, TypeChoice};
pub use plan::{AlterPlan, AlterStep, Change, Effect, KeyRole, Problem, ProblemWhat};
pub use read::KeyTarget;
pub use table::{
    Dependent, DependentKind, ForeignRef, Identity, KeyColumn, KeyKind, Limits, Locked, OnDelete, Rights, SchemaColumn, SchemaKey,
    TableSchema,
};
