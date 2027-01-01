//! The controls and frames around content: buttons that carry an icon or a
//! link, the bars above and below a list or results, docked panels, the
//! folder picker, a confirmation popover and text kept on demand; the
//! hairline bands inside a panel (`Band`) and the one-of-a-few choice
//! (`SegmentedChoice`), the strip that shows a scan's progress
//! (`ScanStrip`) and the pill that states a condition on a view, with its
//! close button (`Chip`), and the count of tabs out of view at a strip's end
//! (`HiddenTabsChip`) and what the strip draws while a tab is dragged
//! (`TabDropMark`); the card that says what an action will do and offers it,
//! in a popover or a dialog (`ActionCard`); the tab row of a tab's output,
//! Activity pinned before the results (`ResultStrip`); the bar of a
//! transaction that waits for Commit, with its countdown (`CommitBar`,
//! `RollbackClock`); a table tab's query, read-only, with its controls (`QueryBar`);
//! and the buttons on a scrolled grid's edges for what waits past them
//! (`EdgeJumps`, with its ticks made once in `EdgeTrack`) and, under the rows,
//! for the columns past its sides (`SideJumps`); the bar over a
//! grid being edited and the line under it
//! while its transaction is open (`EditStrip`, `OpenLine`); a dialog's
//! title and text as a screen reader reads them (`DialogWords`); how a
//! dialog's buttons take Enter and Space, and the footer of a yes-or-no
//! question (`Answers`, `Question`, `YesOrNo`); and the tables a table tab
//! went through by foreign key, each a way back (`Trail`); what an open cell
//! can be filled with, under it (`PickList`); and a draft that runs all at once:
//! the bar with the button that runs it (`ApplyBar`), what its page says of it
//! meanwhile (`DraftStatus`), and that page's two parts (`DraftSplit`) and the
//! tabs over the lower one's sheets (`SheetTabs`); the head of a panel about
//! one table, which chooses another (`ObjectHead`), and the field over a long
//! list that it opens (`FindList`); and what stands in the title bar before
//! its tabs, as wide as the left panel under it (`BarStart`); and the commands
//! in an editor's corner while the keyboard is in it (`EditorTools`).
//!
//! Not here: what a bar or panel shows (`rows/`, `agent/`), or a mark drawn
//! on a control (`marks/`).

mod action_card;
mod answers;
mod apply_bar;
mod band;
mod bar_start;
mod bottom_line;
mod chip;
mod commit_bar;
mod confirm_popover;
mod dialog_words;
mod disclosure;
mod docked_panel;
mod draft_split;
mod draft_status;
mod edge_jumps;
mod edit_strip;
mod editor_tools;
mod find_list;
mod folder_picker;
mod hidden_tabs_chip;
mod icon_button;
mod link_button;
mod object_head;
mod panel_bar;
mod pick_list;
mod query_bar;
mod result_strip;
mod room;
mod scan_strip;
mod segmented_choice;
mod sheet_tabs;
mod side_jumps;
mod tab_drop_mark;
mod trail;

pub use action_card::ActionCard;
pub use answers::{Answers, Question, YesOrNo};
pub(crate) use answers::bind_answer_keys;
pub use apply_bar::ApplyBar;
pub use band::Band;
pub(crate) use band::bar_high;
pub use bar_start::BarStart;
pub use bottom_line::{BottomLine, Paging};
pub use chip::Chip;
pub use commit_bar::{CommitBar, RollbackClock};
pub use confirm_popover::ConfirmPopover;
pub use dialog_words::DialogWords;
pub use disclosure::Disclosure;
pub use docked_panel::{DOCKED_CONTEXT, DOCKED_DEFAULT, DOCKED_MIN, DockedPanel, DockedSplit, docked_split};
pub use draft_split::{DraftShare, DraftSplit};
pub use draft_status::DraftStatus;
pub use edge_jumps::{Edge, EdgeJumps, EdgeTrack};
pub use edit_strip::{CommitGuard, EditStrip, OpenLine};
pub use editor_tools::EditorTools;
pub use find_list::FindList;
pub use folder_picker::{FolderPicker, FolderRow, open_folder_picker};
pub use hidden_tabs_chip::{HiddenTabsChip, StripSide, hidden_tabs};
pub use icon_button::{IconButton, Reach};
pub use link_button::LinkButton;
pub use object_head::ObjectHead;
pub use panel_bar::{PANEL_FILTER_CONTEXT, PanelBar, PanelFilter, PanelFilterField, panel_filter_button};
pub use pick_list::PickList;
pub use query_bar::QueryBar;
pub use result_strip::{ResultItem, ResultStrip};
pub(crate) use room::{keep_width, last_width, words_width};
pub use scan_strip::ScanStrip;
pub use segmented_choice::SegmentedChoice;
pub use sheet_tabs::{SheetTab, SheetTabs};
pub use side_jumps::SideJumps;
pub use tab_drop_mark::TabDropMark;
pub use trail::{Trail, TrailStop};
