//! The components that tell what an agent did and is doing: the Agent
//! panel's list, an agent's log thread, a code run, the strip above an
//! editor, what an agent may do and what it was told.
//!
//! Not here: marks that mean a state, not an agent (`marks/`), generic list
//! rows and settings (`rows/`), bars, buttons and popovers (`chrome/`).
//! Every item is re-exported through `crate::system`; call sites never name
//! this module.

mod activity_run_row;
mod agent_details;
mod agent_line;
mod agent_mark;
mod agent_run;
mod agent_strip;
mod allow_chip;
mod answer_facts;
mod event_row;
mod hold_line;
mod kind_mark;
mod legend;
mod line_diff;
mod pointer_row;
mod rail_head;
mod run_head;
mod run_mark;
mod stamp;
mod status_header;
mod step_rail;
mod txn_parts;
mod write_card;

pub use activity_run_row::{ActivityRunRow, NOT_RUN, NOT_SENT, NoteTone, SERVER_FOLDED, TxnEnding};
pub use agent_details::{AgentDetails, AgentTrigger, NAME_RULE};
pub use agent_line::{AgentLine, LineWho, RailPart, RailTone};
pub use agent_mark::{AgentMark, YouMark};
pub use agent_run::AgentRun;
pub use agent_strip::{AgentStrip, released_text};
pub use allow_chip::AllowChip;
pub use answer_facts::{AnswerFacts, AnswerText, Fact, FactLook};
pub use event_row::{EventRow, RunPart};
pub use hold_line::HoldLine;
pub use kind_mark::{EntryKind, KindFamily, KindLegend, KindMark};
pub use legend::Legend;
pub use line_diff::{DiffLine, DiffSign, LineDiff};
pub use pointer_row::PointerRow;
pub use rail_head::RailHead;
pub use run_head::RunHead;
pub use run_mark::RunMark;
pub use stamp::Stamp;
pub use status_header::StatusHeader;
pub use step_rail::{RAIL_SLOTS, RunBand, SLOT_SECS, StepRail};
pub use txn_parts::{TxnChange, TxnParts};
pub use write_card::{WriteAnswer, WriteCard};
