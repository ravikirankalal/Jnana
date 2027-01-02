//! A block's result as the query tab's grid (phase 25, board
//! `terminal-result-grid`, `statement-unit`): the grid edge to edge across
//! the block, no inset and no surface, and under it the result's last line
//! ("Show all N rows" or "Show less" at its left, the row count and Grid |
//! Raw at its right). A new result shows as Raw, the client's printed result;
//! Grid is the app's (`grid_host`), mounted here once per block that shows it.
//! Grid | Raw belongs to each result and is saved with its block (`show_as`);
//! "Show all" is in memory only (`expanded_blocks`): a result shows its first
//! ten rows (Raw: ten lines),
//! and "Show all" opens every row in place (the grid draws at most
//! `SHOW_ALL_LIMIT` rows; past that a line says so and that a copy has every
//! row). An opened result (and a printed one opened with "Show more") folds
//! back with "Show less": on its last line, on its head (its foot may be far
//! down) and in the block's menu. Nothing scrolls up and down inside a block:
//! the grid's box starts at an estimate of its rows' height and grows by
//! whatever the grid itself says it cannot fit. A result with columns and no
//! rows has the grid's header, one row under it that says "No results found"
//! (board `terminal-zero-row`) and no count; Raw has no such row, its printed
//! result says it.
//!
//! Not here: the grid's own behaviour (`jnana-query`), the printed result's
//! surface and the other Show as forms (`view.rs`, `tab/show_as.rs`), the
//! block's head and statement, how the bar, the grid's box and the lines
//! under it are drawn and the rows rule (`jnana_ui::system`, shared with a
//! query tab's Activity).

use jnana_ui::system::{CappedLine, GridBox, NoRows, ResultBar, RowReveal, ShowAllLine, fold_in_place};

use super::*;
use crate::block::{PAGE_LINES, ShowAs};
use crate::grid_host::{MountedGrid, ResultGridFactory};

/// Rows (Raw: lines) a result shows before its "Show all" line. There is no
/// scrolling inside a block: the transcript's own is the only one.
pub(super) const RESULT_ROWS: usize = 10;
/// The most rows "Show all" draws as the grid. The kit's table draws every
/// row of a box this tall (it cannot know the transcript clips it), so a
/// larger result would cost every frame; past this the block says so
/// (`result_capped`); a copy of the result has the rest.
pub(super) const SHOW_ALL_LIMIT: usize = 500;
/// The shared rule of a result's rows, at the Terminal's ten.
const REVEAL: RowReveal = RowReveal { limit: RESULT_ROWS, cap: SHOW_ALL_LIMIT };

impl TerminalTab {
    /// How many rows a finished Grid or Raw result keeps behind its "Show
    /// all" line: `Some` for every such result of more than [`RESULT_ROWS`]
    /// rows that was not expanded. It does not depend on whether the grid is
    /// mounted (not during a run, not as a spacer, not in a tab without a
    /// grid factory): the printed lines stand in then, capped the same way,
    /// so no result of over ten rows is drawn whole without the button.
    pub(super) fn rows_hidden(&self, block: &Block) -> Option<usize> {
        let rows = block.table.as_ref()?.rows.len();
        let shows_rows = block.show_as.is_grid_or_table();
        REVEAL.hidden(rows, self.expanded_blocks.contains(&block.id)).filter(|_| shows_rows && !block.is_running())
    }

    /// How many of its printed lines a block shows: its page, ten behind
    /// "Show all", or up to where the grid stops.
    pub(in crate::tab) fn printed_limit(&self, block: &Block) -> usize {
        let most = if self.rows_hidden(block).is_some() {
            RESULT_ROWS
        } else if self.rows_cut(block).is_some() {
            SHOW_ALL_LIMIT
        } else {
            usize::MAX
        };
        block.shown.min(most)
    }

    /// The highlighted rows nothing on screen lights now, and why: the agent
    /// is told, never that the user sees what they don't.
    pub(in crate::tab) fn unlit_rows(&self, block: &Block, cx: &App) -> Option<(Vec<usize>, &'static str)> {
        let all = |why: &'static str| Some((block.highlight.clone(), why)).filter(|(rows, _)| !rows.is_empty());
        match block.show_as {
            ShowAs::Table => {}
            ShowAs::Grid if !cx.has_global::<ResultGridFactory>() => {}
            ShowAs::Grid => return all("the result shows as a grid, which draws no highlight; they light when it shows as the client's print (show_as \"table\")"),
            _ => return all("the result shows in another form, which draws no highlight; they light when it shows as the client's print (show_as \"table\")"),
        }
        let shown = block.shown_lines(self.printed_limit(block));
        let lit = Block::row_lines_in(&shown.lines).len();
        let rows: Vec<usize> = block.highlight.iter().copied().filter(|r| *r >= lit).collect();
        (!rows.is_empty()).then_some((rows, "the block shows only its first lines; these light when the user opens the rest (Show all, Show more)"))
    }

    /// What the "Show all" line says (its text, then its accessible label).
    /// The grid draws at most [`SHOW_ALL_LIMIT`] rows, so a Grid result of
    /// more says exactly that and names the rows it will not draw; every
    /// other result (and Raw, which prints every line) says "all".
    pub(super) fn show_all_words(total: usize, hidden: usize, grid: bool) -> (String, String) {
        REVEAL.show_all_words(total, hidden, grid, "copy the result for all of them")
    }

    /// The last line of a limited result, on the text line and across the
    /// block: a real button; one click shows every row in place.
    pub(super) fn result_more(&self, block: &Block, hidden: usize, cx: &Context<Self>) -> AnyElement {
        let id = block.id;
        let total = block.table.as_ref().map_or(0, |t| t.rows.len());
        let tab = cx.weak_entity();
        let words = Self::show_all_words(total, hidden, block.show_as == ShowAs::Grid);
        let line = ShowAllLine::new(SharedString::from(format!("terminal-block-show-all-{id}")), words, move |_, _, cx| {
            _ = tab.update(cx, |t, cx| t.expand_result(id, cx));
        });
        let line = if self.folded == Some(id) { line.focus(&self.fold_focus) } else { line };
        line.into_any_element()
    }

    /// Whether the block's result is opened past its first rows: there is
    /// something to fold back.
    pub(super) fn rows_opened(&self, block: &Block) -> bool {
        self.expanded_blocks.contains(&block.id)
            && !block.is_running()
            && block.show_as.is_grid_or_table()
            && block.table.as_ref().is_some_and(|t| t.rows.len() > RESULT_ROWS)
    }

    /// Whether "Show more" has opened the block's printed result past its
    /// first [`PAGE_LINES`] lines.
    pub(super) fn lines_opened(&self, block: &Block) -> bool {
        block.show_as.is_grid_or_table() && block.shown > PAGE_LINES && block.drawn_len() > PAGE_LINES
    }

    /// What the block's menu offers for its result: `Some(true)` "Show
    /// less", `Some(false)` "Show all rows", `None` neither.
    pub(super) fn fold_offer(&self, block: &Block) -> Option<bool> {
        if self.rows_opened(block) || self.lines_opened(block) {
            Some(true)
        } else {
            self.rows_hidden(block).map(|_| false)
        }
    }

    /// The line under an opened result that folds it back, in the place
    /// "Show all" had.
    pub(super) fn result_less(&self, block: &Block, cx: &Context<Self>) -> AnyElement {
        let id = block.id;
        let words = if self.rows_opened(block) {
            REVEAL.show_less_words()
        } else {
            ("Show less".into(), format!("Show less: the first {PAGE_LINES} lines"))
        };
        let tab = cx.weak_entity();
        ShowAllLine::less(SharedString::from(format!("terminal-block-show-less-{id}")), words, move |_, window, cx| {
            _ = tab.update(cx, |t, cx| t.fold_result(id, true, window, cx));
        })
        .into_any_element()
    }

    /// Block `id`'s result back to its first rows (printed: lines). From its
    /// foot (or the menu) a head above the view comes to the top; from its
    /// bar nothing scrolls. The rows and lines stay, and nothing runs.
    pub(super) fn fold_result(&mut self, id: u64, from_foot: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.expanded_blocks.remove(&id);
        self.grids.remove(&id);
        if let Some(block) = self.block_by_id_mut(id) {
            block.shown = PAGE_LINES;
        }
        self.folded = Some(id);
        // This frame leaves the view where it is, at the foot too.
        self.scroll_aimed = true;
        fold_in_place(&self.scroll, &self.block_items, &id, &mut self.spacers_seen.borrow_mut(), from_foot, &self.fold_focus, window, cx);
        cx.notify();
    }

    /// How many rows block `id`'s grid draws: the first [`RESULT_ROWS`], or
    /// after "Show all" up to [`SHOW_ALL_LIMIT`].
    pub(super) fn rows_drawn(&self, id: u64) -> usize {
        REVEAL.drawn(self.expanded_blocks.contains(&id))
    }

    /// How many rows of a finished Grid result stay undrawn after "Show all":
    /// `Some` for an expanded result of more than [`SHOW_ALL_LIMIT`] rows. It
    /// depends only on the block (not on a grid being mounted), so the line
    /// that says so is drawn whenever the rows are cut, and the printed
    /// lines that stand in for an unmounted grid stop at the same row.
    pub(super) fn rows_cut(&self, block: &Block) -> Option<usize> {
        let rows = block.table.as_ref()?.rows.len();
        REVEAL.cut(rows, self.expanded_blocks.contains(&block.id)).filter(|_| !block.is_running() && block.show_as == ShowAs::Grid)
    }

    /// After "Show all" on a result of more than [`SHOW_ALL_LIMIT`] rows: the
    /// line that says the grid stops there, and where the rest is.
    pub(super) fn result_capped(&self, block: &Block) -> Option<AnyElement> {
        let cut = self.rows_cut(block)?;
        let rows = SHOW_ALL_LIMIT + cut;
        let words = format!("Showing the first {SHOW_ALL_LIMIT} of {rows} rows; the other {cut} are not shown here. Copy the result to get all of them, or run it in a query tab.");
        Some(CappedLine::new(("terminal-block-capped", block.id), words).into_any_element())
    }

    /// Shows every row of block `id` in place (its grid is built again with
    /// them all); "Show less" ([`Self::fold_result`]) folds them back.
    pub(super) fn expand_result(&mut self, id: u64, cx: &mut Context<Self>) {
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
            && match block.show_as {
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
            .filter(|b| b.show_as == ShowAs::Grid && !b.is_running() && b.table.as_ref().is_some_and(|t| !t.is_empty()))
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

    /// The bar's choice: Grid or Raw, for this one result; no other changes.
    fn choose_result_view(&mut self, block: u64, grid: bool, cx: &mut Context<Self>) {
        if let Some(b) = self.block_by_id_mut(block) {
            b.show_as = if grid { ShowAs::Grid } else { ShowAs::Table };
        }
        self.save(cx);
        cx.notify();
    }

    /// The result's last line: `open` ("Show all" or "Show less") at its
    /// left, the row count and Grid | Raw at its right.
    pub(super) fn result_bar(&self, block: &Block, open: Option<AnyElement>, cx: &Context<Self>) -> AnyElement {
        let id = block.id;
        let grid = block.show_as == ShowAs::Grid;
        let rows = block.table.as_ref().map_or(0, |t| t.rows.len());
        let mut count = format!("{rows} row{}", if rows == 1 { "" } else { "s" });
        if let Some(cut) = self.rows_cut(block) {
            count = format!("{rows} rows · first {SHOW_ALL_LIMIT} shown, {cut} not");
        }
        let tab = cx.weak_entity();
        let mut bar = ResultBar::new(("terminal-block-result-bar", id), format!("terminal-block-result-view-{id}"), count, !grid, move |ix, _, cx| {
            _ = tab.update(cx, |t, cx| t.choose_result_view(id, ix == 0, cx));
        })
        .count_id(("terminal-block-result-count", id));
        // No rows is said once: under the grid's header, or by Raw's "(0 rows)".
        if rows == 0 {
            bar = bar.quiet();
        }
        if let Some(open) = open {
            bar = bar.left(open);
        }
        bar.into_any_element()
    }

    /// "Show less" on the head of a block with something opened, whose foot
    /// may be far down: it folds the result, the query, or both.
    pub(super) fn head_fold(&self, block: &Block, cx: &Context<Self>) -> Option<Button> {
        let id = block.id;
        let rows = self.rows_opened(block) && self.result_bar_shown(block, cx);
        let query = self.statement_offer(block) == Some(true);
        (rows || query).then(|| {
            Button::new(SharedString::from(format!("terminal-block-result-view-{id}-less")))
                .ghost()
                .xsmall()
                .label("Show less")
                .tooltip(match (rows, query) {
                    (true, true) => "Show less: the first rows and the query's first lines".to_string(),
                    (true, false) => REVEAL.show_less_words().1,
                    _ => "Show less: the query's first lines".to_string(),
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    if rows {
                        this.fold_result(id, false, window, cx);
                    }
                    if query {
                        this.fold_statement(id, false, window, cx);
                    }
                }))
        })
    }

    /// The grid across the block's full width, as tall as the rows it shows
    /// (the first [`RESULT_ROWS`] until "Show all", then every row): it
    /// never scrolls up and down, the transcript does.
    pub(super) fn result_grid(&self, block: &Block, grid: &MountedGrid, cx: &App) -> AnyElement {
        let id = block.id;
        let table = block.table.as_ref();
        let rows = table.map_or(0, |t| t.rows.len());
        let names = table.map(|t| t.columns.join(", ")).unwrap_or_default();
        let shown = rows.min(self.rows_drawn(id));
        // The grid's own pixel sizes (its header, which follows the column
        // types preference, and its compact rows) are only the start:
        // whatever it says it cannot fit is added, so the box always holds
        // every drawn row.
        let (height, grew) = grid.height(shown, cx);
        if grew {
            self.refit.set(true);
        }
        let what = if shown < rows { format!("first {shown} of {rows} rows") } else { format!("{rows} row{}", if rows == 1 { "" } else { "s" }) };
        GridBox::new(("terminal-block-grid", id), format!("Result grid, {what}, columns {names}"), height, grid.element()).into_any_element()
    }

    /// The row under the grid's header when the result has no rows. It is a
    /// sibling of the grid's box, not inside it, so it is centred on the
    /// block and stays there while a wide header scrolls sideways. It has
    /// no space of its own below: the block's bottom padding is that (a note
    /// or a commit bar that follows brings its own top margin). Drawn only with a mounted grid: Raw, and the printed lines that stand in
    /// for a grid, already say it in the client's words (psql: "(0 rows)").
    pub(super) fn result_empty(&self, block: &Block) -> Option<AnyElement> {
        let no_rows = block.table.as_ref().is_some_and(|t| !t.is_empty() && t.rows.is_empty());
        no_rows.then(|| NoRows::new(format!("terminal-block-empty-{}", block.id)).into_any_element())
    }
}
