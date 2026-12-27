//! The small marks that carry a meaning on their own: a statement's state,
//! a status dot, a count on a control's corner, a bar for work under way, a
//! tag that names a kind, a keycap that shows a key. Each child owns:
//! - `change_counts`: a grid's waiting changes, counted by kind;
//! - `count_badge`: a count on a control's corner;
//! - `edit_look`: how a grid cell or row under an open edit looks;
//! - `icon_tiles`: a few things by a large glyph and a word each;
//! - `keycap`: one key or chord as a keycap;
//! - `mark_column`: the 1 rem column a mark stands in, at a line's left or right edge;
//! - `mark_construction`: the Jnana mark large under its construction lines;
//! - `object_mark`: what a left panel's line stands for, as its tab shows it;
//! - `progress_bar`: work under way;
//! - `saved_mark`: a grid row committed in the open edit session;
//! - `spinner`: a turning glyph for work under way, at a capped frame rate;
//! - `state_mark`: a statement's or transaction's state glyph;
//! - `status_dot`: the one small round dot (tone, accent or environment);
//! - `tag`: a small label naming a kind, a mode or an engine;
//! - `type_family`: what a column holds, by a glyph and an ink.
//!
//! Not here: marks that say who or what an agent is (`agent/`: `AgentMark`,
//! `KindMark`, `RunMark`), or the one list of meanings a mark may be
//! coloured by (`tone.rs`).

mod change_counts;
mod count_badge;
mod edit_look;
mod icon_tiles;
mod keycap;
mod mark_column;
mod mark_construction;
mod object_mark;
mod progress_bar;
mod saved_mark;
mod spinner;
mod state_mark;
mod status_dot;
mod tag;
mod type_family;

pub use change_counts::ChangeCounts;
pub use count_badge::CountBadge;
pub use edit_look::EditLook;
pub use icon_tiles::IconTiles;
pub use keycap::Keycap;
pub use mark_column::MarkColumn;
pub use mark_construction::MarkConstruction;
pub use object_mark::ObjectMark;
pub use progress_bar::ProgressBar;
pub use saved_mark::SavedMark;
pub use spinner::{ANIMATION_FPS, Spinner, busy};
pub use state_mark::{MarkKind, MarkShape, StateMark, tabular_figures};
pub use status_dot::StatusDot;
pub use tag::Tag;
pub use type_family::{TypeFamily, TypeMark};
