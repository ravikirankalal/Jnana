//! A block's result as the query tab's grid (phase 25, board
//! `terminal-result-grid`): the thin result bar under the statement (the row
//! count at the left, Grid | Raw at the right) and the grid edge to edge
//! across the block, no inset and no surface. Raw is the printed result as
//! before. The grid is the app's (`grid_host`), mounted here once per block.
//! Grid | Raw and "Show all" belong to each result, in memory only
//! (`raw_blocks`, `expanded_blocks`): a result shows its first ten rows
//! (Raw: ten lines), then a "Show all N rows" button line that opens every
//! row in place (the grid draws at most `SHOW_ALL_LIMIT` rows; past that a
//! line says so and points to Open in grid). Nothing scrolls up and down
//! inside a block: the grid's box starts at an estimate of its rows' height
//! and grows by whatever the grid itself says it cannot fit. A result with
//! columns and no rows is the same bar and grid header, and one row under
//! them that says "No results found" (board `terminal-zero-row`); Raw has no
//! such row, its printed result says it.
//!
//! Not here: the grid's own behaviour (`jnana-query`), the printed result's
//! surface and the other Show as forms (`view.rs`, `tab/show_as.rs`), the
//! block's head and statement, the words of the no-rows line
//! (`tab/words.rs`).

use gpui_kit::Role;
use jnana_ui::system::{Caption, SegmentedChoice};

use super::*;
use crate::block::ShowAs;
use crate::grid_host::{MountedGrid, ResultGridFactory};
use crate::tab::words::NO_RESULTS;

/// Rows (Raw: lines) a result shows before its "Show all" line. There is no
/// scrolling inside a block: the transcript's own is the only one.
pub(super) const RESULT_ROWS: usize = 10;
/// The most rows "Show all" draws as the grid. The kit's table draws every
/// row of a box this tall (it cannot know the transcript clips it), so a
/// larger result would cost every frame; past this the block says so
/// (`result_capped`) and Open in grid has the rest.
pub(super) const SHOW_ALL_LIMIT: usize = 500;
/// The space above the no-rows line: what the block leaves under it, so the
/// line is in the middle between the grid's header and the next block.
const EMPTY_ABOVE: f32 = BLOCK_BOTTOM;

impl TerminalTab {
    /// How the block's result shows now: a block left on the default Grid
    /// shows as Raw when its own switch was turned to Raw (this block only).
    pub(super) fn result_view(&self, block: &Block) -> ShowAs {
        if block.show_as == ShowAs::Grid && self.raw_blocks.contains(&block.id) { ShowAs::Table } else { block.show_as }
    }

    /// How many rows a finished Grid or Raw result keeps behind its "Show
    /// all" line: `Some` for every such result of more than [`RESULT_ROWS`]
    /// rows that was not expanded. It does not depend on whether the grid is
    /// mounted (not during a run, not as a spacer, not in a tab without a
    /// grid factory): the printed lines stand in then, capped the same way,
    /// so no result of over ten rows is drawn whole without the button.
    pub(super) fn rows_hidden(&self, block: &Block) -> Option<usize> {
        let rows = block.table.as_ref()?.rows.len();
        let shows_rows = matches!(self.result_view(block), ShowAs::Grid | ShowAs::Table);
        (rows > RESULT_ROWS && shows_rows && !block.is_running() && !self.expanded_blocks.contains(&block.id)).then(|| rows - RESULT_ROWS)
    }

    /// What the "Show all" line says (its text, then its accessible label).
    /// The grid draws at most [`SHOW_ALL_LIMIT`] rows, so a Grid result of
    /// more says exactly that and names the rows it will not draw; every
    /// other result (and Raw, which prints every line) says "all".
    pub(super) fn show_all_words(total: usize, hidden: usize, grid: bool) -> (String, String) {
        if grid && total > SHOW_ALL_LIMIT {
            let more = SHOW_ALL_LIMIT - RESULT_ROWS;
            let left = total - SHOW_ALL_LIMIT;
            (
                format!("Show {SHOW_ALL_LIMIT} of {total} rows"),
                format!("Show {SHOW_ALL_LIMIT} of {total} rows ({more} more); the other {left} are not shown here, Open in grid has all of them"),
            )
        } else {
            (format!("Show all {total} rows"), format!("Show all {total} rows ({hidden} more)"))
        }
    }

    /// The last line of a limited result, on the text line and across the
    /// block: a real button; one click shows every row in place.
    pub(super) fn result_more(&self, block: &Block, hidden: usize, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let id = block.id;
        let total = block.table.as_ref().map_or(0, |t| t.rows.len());
        let tab = cx.weak_entity();
        let (text, aria) = Self::show_all_words(total, hidden, self.result_view(block) == ShowAs::Grid);
        h_flex()
            .id(SharedString::from(format!("terminal-block-show-all-{id}")))
            .test_support()
            .role(Role::Button)
            .aria_label(aria)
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
            .child(text)
            .on_click(move |_, _, cx| {
                _ = tab.update(cx, |t, cx| t.expand_result(id, cx));
            })
            .into_any_element()
    }

    /// How many rows block `id`'s grid draws: the first [`RESULT_ROWS`], or
    /// after "Show all" up to [`SHOW_ALL_LIMIT`].
    pub(super) fn rows_drawn(&self, id: u64) -> usize {
        if self.expanded_blocks.contains(&id) { SHOW_ALL_LIMIT } else { RESULT_ROWS }
    }

    /// How many rows of a finished Grid result stay undrawn after "Show all":
    /// `Some` for an expanded result of more than [`SHOW_ALL_LIMIT`] rows. It
    /// depends only on the block (not on a grid being mounted), so the line
    /// that says so is drawn whenever the rows are cut, and the printed
    /// lines that stand in for an unmounted grid stop at the same row.
    pub(super) fn rows_cut(&self, block: &Block) -> Option<usize> {
        let rows = block.table.as_ref()?.rows.len();
        (rows > SHOW_ALL_LIMIT && self.expanded_blocks.contains(&block.id) && !block.is_running() && self.result_view(block) == ShowAs::Grid)
            .then(|| rows - SHOW_ALL_LIMIT)
    }

    /// After "Show all" on a result of more than [`SHOW_ALL_LIMIT`] rows: the
    /// line that says the grid stops there, and where the rest is.
    pub(super) fn result_capped(&self, block: &Block, cx: &Context<Self>) -> Option<AnyElement> {
        let cut = self.rows_cut(block)?;
        let rows = SHOW_ALL_LIMIT + cut;
        let theme = cx.theme();
        let words = format!("Showing the first {SHOW_ALL_LIMIT} of {rows} rows; the other {cut} are not shown here. Select the block and choose Open in grid for all of them.");
        Some(
            h_flex()
                .id(("terminal-block-capped", block.id))
                .test_support()
                .role(Role::Label)
                .aria_label(words.clone())
                .ml(rems(-1.))
                .mr(rems(-1.))
                .px_4()
                .py(rems(0.3))
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(words)
                .into_any_element(),
        )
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
            .filter_map(|b| b.table.as_ref().map(|t| (b.id, t.first_rows_result_set(self.rows_drawn(b.id)))))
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
        let mut count = format!("{rows} row{}", if rows == 1 { "" } else { "s" });
        if let Some(cut) = self.rows_cut(block) {
            count = format!("{rows} rows · first {SHOW_ALL_LIMIT} shown, {cut} not");
        }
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
        let shown = rows.min(self.rows_drawn(id));
        // The grid's own pixel sizes (header and 30 px rows, the kit's
        // small table) are only the start: whatever its scroller says it
        // cannot fit is added, so the box always holds every drawn row.
        let (height, grew) = grid.height(shown);
        if grew {
            self.refit.set(true);
        }
        let what = if shown < rows { format!("first {shown} of {rows} rows") } else { format!("{rows} row{}", if rows == 1 { "" } else { "s" }) };
        div()
            .id(("terminal-block-grid", id))
            .test_support()
            .role(Role::Label)
            .aria_label(format!("Result grid, {what}, columns {names}"))
            .relative()
            .ml(rems(-1.))
            .mr(rems(-1.))
            .h(height)
            .overflow_hidden()
            .child(grid.element())
            .into_any_element()
    }

    /// The row under the grid's header when the result has no rows. It is a
    /// sibling of the grid's box, not inside it, so it is centred on the
    /// block and stays there while a wide header scrolls sideways. It has
    /// no space of its own below: the block's bottom padding is that (a note
    /// or a commit bar that follows brings its own top margin). Drawn only with a mounted grid: Raw, and the printed lines that stand in
    /// for a grid, already say it in the client's words (psql: "(0 rows)").
    pub(super) fn result_empty(&self, block: &Block) -> Option<AnyElement> {
        let no_rows = block.table.as_ref().is_some_and(|t| !t.is_empty() && t.rows.is_empty());
        no_rows.then(|| {
            h_flex()
                .ml(rems(-1.))
                .mr(rems(-1.))
                .pt(rems(EMPTY_ABOVE))
                .justify_center()
                .child(Caption::new(format!("terminal-block-empty-{}", block.id), NO_RESULTS))
                .into_any_element()
        })
    }
}
