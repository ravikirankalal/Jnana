//! The small marks that carry a meaning on their own: a statement's state,
//! a status dot, a count on a control's corner.
//!
//! Not here: marks that say who or what an agent is (`agent/`: `AgentMark`,
//! `KindMark`, `RunMark`), or the one list of meanings a mark may be
//! coloured by (`tone.rs`).

mod count_badge;
mod state_mark;
mod status_dot;

pub use count_badge::CountBadge;
pub use state_mark::{MarkKind, MarkShape, StateMark, tabular_figures};
pub use status_dot::StatusDot;
