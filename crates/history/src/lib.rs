//! The history tab (phase 7, step 4): one query's past runs on a
//! connection, read-only.
//!
//! - The query text, then the timeline: runs newest first, filtered by
//!   Source, Time and Outcome; runs that kept the same result fold into
//!   "Same result as N runs, from – to"; a change line where it changed.
//! - The selected run's result in a read-only grid, or what the run kept
//!   instead (an error, a write's record, too large, results off).
//! - Compare by result shape ([`compare`]): cell, row, table or message.
//!   A is always the older run; Esc closes it.
//!
//! Reads go through `jnana_db::history` only, off the UI thread.

pub mod compare;
mod diff_grid;
pub mod filter;
mod render;
mod tab;
pub mod text;
pub mod timeline;

#[cfg(test)]
mod fixtures;
#[cfg(test)]
mod ui_tests;

use gpui_kit::App;
use jnana_ui::actions::CopyResults;

pub use tab::{HistoryTab, HistoryTabEvent};

/// Key context of the history tab.
pub const HISTORY_CONTEXT: &str = "HistoryTab";

gpui_kit::actions!(
    jnana_history,
    [
        /// Esc: cancels picking a run, else closes the compare.
        Dismiss,
        /// ↑: the run above.
        SelectPrevRun,
        /// ↓: the run below.
        SelectNextRun,
    ]
);

/// Binds the history tab's keys.
pub fn init(cx: &mut App) {
    use jnana_ui::actions::key_binding;
    let bindings = vec![
        key_binding("escape", Box::new(Dismiss), Some(HISTORY_CONTEXT), cx),
        key_binding("up", Box::new(SelectPrevRun), Some(HISTORY_CONTEXT), cx),
        key_binding("down", Box::new(SelectNextRun), Some(HISTORY_CONTEXT), cx),
        key_binding("secondary-shift-c", Box::new(CopyResults), Some(HISTORY_CONTEXT), cx),
    ];
    cx.bind_keys(bindings);
}
