//! Rows and lists that hold content: facts, section headings, the settings
//! row system, a form's labelled field, menu rows that compute a value, the
//! Views menu's parts, a result grid's column header, dividers, the empty
//! state, the loading row, a muted note (`Caption`), the selectable list row
//! (`ListRow`), a group's or folder's line (`GroupRow`), the muted " · " line of facts (`MetaLine`) and the menu item
//! the kit's popup cannot draw (`MenuRow`: danger, a hint, a note) and a
//! command to run elsewhere with its copy button (`CopyLine`) and a text
//! shown as it is in the code face (`ExactText`), and one statement of a log
//! of a tab's Activity (`LogBlock`) with the parts it shares with the
//! Terminal tab's blocks (`log_parts`), and how a long log of them is drawn
//! and followed (`long_log`), and the diff table of a commit's changed rows
//! (`DiffTable`), and a grid cell while it is typed into (`OpenCell`), a
//! cell's value in full, read or typed into (`WholeValue`), and a
//! connection string spelled out with its copy button (`AddressLine`), and work
//! of several steps, step by step: a connect, a scan (`StepLog`).
//! `SchemaMap` (an experiment, phase 34) draws one table's columns and its
//! related tables on an isometric grid. `DraftSheet` is a definition edited
//! like a grid or, on a page of its own, like a table, `DraftTitle` the name
//! over it, and `ChangePlan` the statements such a draft runs as. `ColumnRow`
//! is a column in Table details' list, `ColumnsHeading` the line over a group.
//! `ServerAsk` is what a server asks while signing in, in its own words.
//! `SetLine` is what else shapes a table's rows, in its filter popover.
//! `StatementFold` is when a long statement folds in a block, and to what;
//! `LinesInSight` is which of a very long one's lines a frame builds.
//!
//! Not here: anything that is about an agent (`agent/`), commands and bars
//! (`chrome/`), or a small mark (`marks/`).

mod address_line;
mod caption;
mod change_plan;
mod column_row;
mod copy_line;
mod diff_table;
mod divider;
mod draft_sheet;
mod draft_title;
mod empty_state;
mod error_note;
mod exact_text;
mod fact_list;
mod form_field;
mod group_row;
mod header_marks;
mod list_row;
mod loading_row;
mod log_block;
mod log_parts;
mod lines_in_sight;
mod long_log;
mod menu_row;
mod meta_line;
mod number_setting;
mod open_cell;
mod schema_map;
mod statement_fold;
mod section_header;
mod server_ask;
mod set_line;
mod setting_row;
mod step_log;
mod value_row;
mod view_row;
mod whole_value;

pub use address_line::AddressLine;
pub use caption::Caption;
pub use change_plan::{ChangePlan, PlanStep};
pub use column_row::{ColumnKey, ColumnRow, ColumnsHeading, LeadsTo};
pub use copy_line::CopyLine;
pub use diff_table::{DiffCell, DiffKind, DiffRow, DiffTable};
pub use divider::divider;
pub use draft_sheet::{DraftCell, DraftRow, DraftSheet, DraftWidth, DraftWidths};
pub use draft_title::DraftTitle;
pub use empty_state::EmptyState;
pub use error_note::ErrorNote;
pub use exact_text::ExactText;
pub use fact_list::FactList;
pub use form_field::FormField;
pub use group_row::GroupRow;
pub use header_marks::{ColumnHeader, MarkWords, SortMark, mark_words};
pub use list_row::ListRow;
pub use loading_row::LoadingRow;
pub use log_block::{BlockCommandMenu, BlockOpen, LogActor, LogBlock};
pub use log_parts::{
    UNIT_EDGE, UNIT_ROW, BlockFrame, BlockHead,BlockLine, BlockOutcome, BlockTime, CappedLine, GridBox, META_LEADING, META_SIZE, MONO_FACE, NO_RESULTS, NoRows,
    OutputSurface, PROSE_LEADING, PROSE_SIZE, RESULT_SCALE, ResultBar, RowReveal, ShowAllLine, StatementLines, StatementRow, StatusWord, UI_FACE, WhoMark, meta_type, prose_type,
    result_type, rule_color, sql_type,
};
pub use lines_in_sight::{LinesInSight, Sight};
pub use statement_fold::StatementFold;
pub use long_log::{WhenSeen, fold_in_place, follows, offscreen_spacers, spacer};
pub use menu_row::{MenuRow, named_in_menu};
pub use meta_line::MetaLine;
pub use number_setting::NumberSetting;
pub use open_cell::OpenCell;
pub use schema_map::{MapColumn, MapPlace, MapRead, MapRelation, MapTable, SchemaMap, Side as MapSide};
pub use section_header::SectionHeader;
pub use server_ask::ServerAsk;
pub use set_line::SetLine;
pub use setting_row::{InfoMark, SettingGroup, SettingRow};
pub use step_log::{LogStep, StepLog};
pub use value_row::{ValueFooter, ValueRow, ValueState};
pub use view_row::{NO_OTHER_VIEWS, ViewRow, ViewsFooter, ViewsHeading};
pub use whole_value::WholeValue;
