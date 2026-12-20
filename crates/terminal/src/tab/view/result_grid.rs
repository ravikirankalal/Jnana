//! A block's result as the query tab's grid (phase 25, board
//! `terminal-result-grid`): the thin result bar under the statement (the row
//! count at the left, Grid | Raw at the right) and the grid edge to edge
//! across the block, no inset and no surface. Raw is the printed result as
//! before. The grid is the app's (`grid_host`), mounted here once per block.
//! Grid | Raw and "Show all" belong to each result, in memory only
//! (`raw_blocks`, `expanded_blocks`): a result shows its first ten rows
//! (Raw: ten lines), then a "Show all N rows" button line that opens every
//! row in place. Nothing scrolls up and down inside a block.
//!
//! Not here: the grid's own behaviour (`jnana-query`), the printed result's
//! surface and the other Show as forms (`view.rs`, `tab/show_as.rs`), the
//! block's head and statement.

use gpui_kit::Role;
use jnana_ui::system::SegmentedChoice;

use super::*;
use crate::block::ShowAs;
use crate::grid_host::{MountedGrid, ResultGridFactory};

/// Rows (Raw: lines) a result shows before its "Show all" line. There is no
/// scrolling inside a block: the transcript's own is the only one.
pub(super) const RESULT_ROWS: usize = 10;
/// The grid's header and one row, in rems (the kit's small table), and a
/// sliver of slack so the grid never has a few pixels to scroll (its wheel
/// must pass to the transcript).
const GRID_HEADER_REMS: f32 = 2.75;
const GRID_ROW_REMS: f32 = 1.75;
const GRID_SLACK_REMS: f32 = 0.2;

impl TerminalTab {
    /// How the block's result shows now: a block left on the default Grid
    /// shows as Raw when its own switch was turned to Raw (this block only).
    pub(super) fn result_view(&self, block: &Block) -> ShowAs {
        if block.show_as == ShowAs::Grid && self.raw_blocks.contains(&block.id) { ShowAs::Table } else { block.show_as }
    }

    /// How many rows the result bar's block keeps behind its "Show all"
    /// line: `Some` only for a result that shows under the bar, has more
    /// than [`RESULT_ROWS`] rows and was not expanded.
    pub(super) fn rows_hidden(&self, block: &Block, cx: &App) -> Option<usize> {
        let rows = block.table.as_ref()?.rows.len();
        (rows > RESULT_ROWS && !self.expanded_blocks.contains(&block.id) && self.result_bar_shown(block, cx)).then(|| rows - RESULT_ROWS)
    }

    /// The last line of a limited result, on the text line and across the
    /// block: a real button; one click shows every row in place.
    pub(super) fn result_more(&self, block: &Block, hidden: usize, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let id = block.id;
        let total = block.table.as_ref().map_or(0, |t| t.rows.len());
        let tab = cx.weak_entity();
        h_flex()
            .id(SharedString::from(format!("terminal-block-show-all-{id}")))
            .test_support()
            .role(Role::Button)
            .aria_label(format!("Show all {total} rows ({hidden} more)"))
            .ml(rems(-1.))
            .mr(rems(-1.))
            .px_4()
            .py(rems(0.3))
            .items_center()
            .gap_1p5()
            .cursor_pointer()
            .text_xs()
            .text_color(theme.muted_foreground)
            .hover(|s| s.text_color(theme.foreground))
            .child(Icon::new(AppIcon::Expanded).small())
            .child(format!("Show all {total} rows"))
            .on_click(move |_, _, cx| {
                _ = tab.update(cx, |t, cx| t.expand_result(id, cx));
            })
            .into_any_element()
    }

    /// Shows every row of block `id` in place (its grid is built again with
    /// them all); the line is gone and nothing folds them back.
    fn expand_result(&mut self, id: u64, cx: &mut Context<Self>) {
        self.expanded_blocks.insert(id);
        self.grids.remove(&id);
        cx.notify();
    }

    /// Whether the block draws its result bar: it returned rows, it has
    /// ended, it shows as the grid or the printed table, and the app gave
    /// the tab a grid (without one the printed table stands alone).
    pub(super) fn result_bar_shown(&self, block: &Block, cx: &App) -> bool {
        cx.has_global::<ResultGridFactory>()
            && !block.is_running()
            && block.table.as_ref().is_some_and(|t| !t.is_empty())
            && match self.result_view(block) {
                ShowAs::Grid => self.grids.contains_key(&block.id),
                ShowAs::Table => true,
                _ => false,
            }
    }

    /// Mounts a grid for every block that shows as one and has none yet, and
    /// drops the ones no block wants. Blocks drawn as spacers wait.
    pub(super) fn mount_grids(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(factory) = cx.try_global::<ResultGridFactory>().cloned() else { return };
        // Building a grid and drawing it first takes the UI thread for a
        // while (about 200 ms measured, 20 Dec). While a statement runs, its
        // answer waits for the UI thread, so that time would read as the
        // server's ("N ms fetching"). So no grid is mounted during a run;
        // the block shows its printed result until the terminal is idle.
        if self.running.is_some() {
            return;
        }
        let spacers = self.offscreen_spacers();
        let wanted: Vec<u64> = self
            .blocks
            .iter()
            .filter(|b| self.result_view(b) == ShowAs::Grid && !b.is_running() && b.table.as_ref().is_some_and(|t| !t.is_empty()))
            .map(|b| b.id)
            .collect();
        self.grids.retain(|id, _| wanted.contains(id));
        let missing: Vec<(u64, jnana_db::ResultSet)> = self
            .blocks
            .iter()
            .filter(|b| wanted.contains(&b.id) && !self.grids.contains_key(&b.id) && !spacers.contains_key(&b.id))
            .filter_map(|b| b.table.as_ref().map(|t| (b.id, t.first_rows_result_set(if self.expanded_blocks.contains(&b.id) { usize::MAX } else { RESULT_ROWS }))))
            .collect();
        for (id, rows) in missing {
            let grid = factory.mount(rows, window, cx);
            self.grids.insert(id, grid);
        }
    }

    /// The bar's choice: Grid or Raw, for this one result (a block that was
    /// set to the printed table by name moves with it); no other changes.
    fn choose_result_view(&mut self, block: u64, grid: bool, cx: &mut Context<Self>) {
        if grid {
            self.raw_blocks.remove(&block);
        } else {
            self.raw_blocks.insert(block);
        }
        if let Some(b) = self.block_by_id_mut(block)
            && grid
            && b.show_as == ShowAs::Table
        {
            b.show_as = ShowAs::Grid;
        }
        self.save(cx);
        cx.notify();
    }

    /// The thin bar under the statement, across the block: the row count and
    /// Grid | Raw.
    pub(super) fn result_bar(&self, block: &Block, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let id = block.id;
        let grid = self.result_view(block) == ShowAs::Grid;
        let rows = block.table.as_ref().map_or(0, |t| t.rows.len());
        let count = format!("{rows} row{}", if rows == 1 { "" } else { "s" });
        let tab = cx.weak_entity();
        h_flex()
            .id(("terminal-block-result-bar", id))
            .test_support()
            .role(Role::Label)
            .aria_label(format!("Result bar: {count}, shown as {}", if grid { "Grid" } else { "Raw" }))
            .ml(rems(-1.))
            .mr(rems(-1.))
            .mt(rems(0.4))
            .px_4()
            .py_1()
            .items_center()
            .justify_between()
            .child(
                div()
                    .id(("terminal-block-result-count", id))
                    .test_support()
                    .role(Role::Label)
                    .aria_label(count.clone())
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(count),
            )
            .child(SegmentedChoice::new(SharedString::from(format!("terminal-block-result-view-{id}")), if grid { 0 } else { 1 }, move |ix, _, cx| {
                _ = tab.update(cx, |t, cx| t.choose_result_view(id, ix == 0, cx));
            }).option("Grid").option("Raw"))
            .into_any_element()
    }

    /// The grid across the block's full width, as tall as the rows it shows
    /// (the first [`RESULT_ROWS`] until "Show all", then every row): it
    /// never scrolls up and down, the transcript does.
    pub(super) fn result_grid(&self, block: &Block, grid: &MountedGrid) -> AnyElement {
        let id = block.id;
        let table = block.table.as_ref();
        let rows = table.map_or(0, |t| t.rows.len());
        let names = table.map(|t| t.columns.join(", ")).unwrap_or_default();
        let shown = if self.expanded_blocks.contains(&id) { rows } else { rows.min(RESULT_ROWS) };
        let height = GRID_HEADER_REMS + GRID_ROW_REMS * shown as f32 + GRID_SLACK_REMS;
        let what = if shown < rows { format!("first {shown} of {rows} rows") } else { format!("{rows} row{}", if rows == 1 { "" } else { "s" }) };
        div()
            .id(("terminal-block-grid", id))
            .test_support()
            .role(Role::Label)
            .aria_label(format!("Result grid, {what}, columns {names}"))
            .relative()
            .ml(rems(-1.))
            .mr(rems(-1.))
            .h(rems(height))
            .overflow_hidden()
            .child(grid.element())
            .into_any_element()
    }
}
