//! What a tab does with the result it shows: choosing which output is shown
//! (and wiring its grid), the receipts the automation driver reads, the
//! cell's right-click menu, Copy (rows, a column, a cell), the Raw text view
//! and Export.
//!
//! Not here: how any of it is drawn (output bar, receipt, Copy and Export
//! buttons, the Raw view's chrome: [`super::output_ui`]), the run that
//! produced the output ([`super::run`]).

use std::collections::BTreeSet;

use super::*;
use crate::export::{began, ended, part_of, write_whole};

const COPY_STOPPED: &str = "Copy stopped: something else was copied";

/// Which rows a copy takes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CopyScope {
    /// The Copy menu's choice: the selected rows when there are any, unless
    /// "All fetched rows" was picked.
    Remembered,
    Selected,
}

/// What the Raw view last showed, to know when to make its text again.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct RawKey {
    table: gpui_kit::EntityId,
    revision: u64,
    rows: usize,
    format: TextFormat,
    options: FormatOptions,
}

impl QueryTab {
    pub(super) fn select_output(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.select_result(ix, 0, window, cx);
    }

    /// Shows result `set` (0: the first) of output `ix`.
    pub(super) fn select_result(&mut self, ix: usize, set: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_output = ix;
        self.selected_set = set;
        self.context_menu = None;
        self.table_subscription = self.selected_table().map(|table| {
            cx.subscribe_in(&table, window, |this, table, event: &TableEvent, window, cx| match event {
                TableEvent::RightClickedCell(_, _) => this.open_cell_menu(table.clone(), window, cx),
                // Edit mode: a double click types into the cell.
                TableEvent::DoubleClickedCell(row, col) => {
                    let (row, col) = (*row, *col);
                    this.results_ui.update(cx, |c, cx| c.on_double_click(row, col, window, cx));
                }
                // Another cell or row chosen: an open cell left behind is
                // settled, its field's own leaving or not.
                TableEvent::SelectCell(..) | TableEvent::SelectRow(..) => {
                    let row = matches!(event, TableEvent::SelectRow(..));
                    table.update(cx, |t, cx| {
                        let cell = t.selected_cell();
                        t.delegate_mut().selection_moved(cell.filter(|_| !row));
                        t.delegate_mut().keyboard_on(cell);
                        cx.notify();
                    });
                    if ResultsGrid::left_open_cell(table.read(cx)) {
                        this.results_ui.update(cx, |c, cx| c.close_cell(cx));
                    }
                    cx.notify();
                }
                // Esc in the grid clears the picked rows with the selection.
                // It reaches the grid only when the open cell's field doesn't
                // have the keyboard: that cell is settled too.
                TableEvent::ClearSelection => {
                    if table.read(cx).delegate().is_typing() {
                        this.results_ui.update(cx, |c, cx| c.close_cell(cx));
                    }
                    table.update(cx, |t, cx| {
                        t.delegate_mut().selection_moved(None);
                        t.delegate_mut().clear_picked();
                        cx.notify();
                    });
                    cx.notify();
                }
                _ => cx.notify(),
            })
        });
        // The controls around the grid follow the result shown (the kept
        // rows of an earlier run, while this one failed without any).
        if let Some(table) = self.selected_table()
            && let Some(output) = self.shown_output()
        {
            let from_table = self.results_from_table_query();
            let (statement, sql, engine) = (output.statement, output.sql.clone(), output.engine);
            let connection = self.connection(cx);
            self.results_ui.update(cx, |c, cx| c.attach(&table, from_table, statement, sql, engine, connection, window, cx));
        }
        cx.notify();
    }

    /// The result the grid area shows: this run's selected output, or the
    /// rows kept from an earlier run while the last run failed without any
    /// of its own (phase 23).
    pub(super) fn shown_output(&self) -> Option<&StatementOutput> {
        if self.stale { self.kept.as_ref() } else { self.outputs.get(self.selected_output) }
    }

    pub(super) fn selected_table(&self) -> Option<Entity<TableState<ResultsGrid>>> {
        self.shown_output()?.table(self.selected_set).cloned()
    }

    /// The keyboard into the grid edit mode is on, when that grid is in sight.
    pub(crate) fn focus_edit_grid(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.opened_front().is_none()
            && !self.activity_front
            && !self.raw
            && !self.is_output_hidden()
            && let Some(table) = self.selected_table()
        {
            gpui_kit::Focusable::focus_handle(table.read(cx), cx).focus(window, cx);
        }
    }

    /// The grid of the result shown, if it has rows (read by the automation
    /// driver).
    pub fn shown_results(&self) -> Option<Entity<TableState<ResultsGrid>>> {
        self.selected_table()
    }

    /// Whether the last statement of the last run ended by a cancel someone
    /// asked for, rather than failing: what a file run's `not_run` says of
    /// the statements after it.
    pub fn run_was_stopped(&self) -> bool {
        self.outputs.last().is_some_and(|o| o.stopped)
    }

    /// Each statement's output of the last run, as its receipt tells it, and
    /// which one is shown (read by the automation driver).
    pub fn output_receipts(&self, cx: &App) -> (Vec<OutputReceipt>, usize) {
        let receipts = self
            .outputs
            .iter()
            .map(|o| {
                let (body, rows, affected) = match &o.body {
                    // Rows kept from a stopped read don't make it a success.
                    _ if o.error.is_some() => ("error", None, None),
                    OutputBody::Pending => ("pending", None, None),
                    OutputBody::Rows(t) => ("rows", Some(t.read(cx).delegate().row_count()), None),
                    OutputBody::Affected(n) => ("affected", None, Some(*n)),
                    OutputBody::Error => ("error", None, None),
                };
                let error = o.error.as_deref().map(|e| jnana_db::error::DbError::parse(o.engine, e));
                let error_text = o.error.as_deref().map(|e| jnana_db::error::without_position(e).into_owned());
                // A statement that failed after its first result still
                // returned what came before.
                let grid = match &o.body {
                    OutputBody::Rows(t) if o.error.is_none() || !o.more.is_empty() => Some(t.clone()),
                    _ => None,
                };
                let output = o.notices.iter().filter(|n| n.severity == messages::OUTPUT_SEVERITY).map(|n| n.message.clone()).collect();
                OutputReceipt { sql: o.sql.clone(), statement: o.statement, elapsed: o.elapsed, body, rows, affected, error, error_text, cancelled_here: o.cancelled_here, grid, more: o.more.clone(), notices: o.notices.clone(), output }
            })
            .collect();
        (receipts, self.selected_output)
    }

    pub(super) fn open_cell_menu(&mut self, table: Entity<TableState<ResultsGrid>>, window: &mut Window, cx: &mut Context<Self>) {
        let focus = table.focus_handle(cx);
        // An opened tab's rows are read only: no filter to run again.
        let opened = self.opened_front().is_some();
        // The column right-clicked, unless it is the row-number column.
        let column = {
            let state = table.read(cx);
            let grid = state.delegate();
            state
                .right_clicked_cell()
                .and_then(|(_, col)| grid.data_col(col))
                .map(|c| (c, grid.is_pinned(c), grid.column_name(c).unwrap_or_default().to_string()))
        };
        // Filter by / Exclude the right-clicked value (a fetched cell only),
        // read before the selection moves (that clears the right-click),
        // and in edit mode Set to NULL.
        let (filter_column, filter_value, null_cell) = {
            let state = table.read(cx);
            let grid = state.delegate();
            match state.right_clicked_cell().and_then(|(row, col)| Some((row, col, grid.data_col(col)?))) {
                Some((row, col, c)) => (
                    // A marker is no value to filter by or to exclude.
                    grid.data_row(row).filter(|_| !opened && grid.unshown_in(row, Some(c)) == 0).and_then(|_| grid.columns().get(c).cloned()),
                    grid.value(row, c).map(str::to_string),
                    grid.is_editing().then_some((row, col, grid.data_row(row).is_some() && grid.columns().get(c).is_some_and(|column| self.results_ui.read(cx).is_not_null(&column.name)))),
                ),
                None => (None, None, None),
            }
        };
        // The grid selects what was right-clicked, so the copy actions act on
        // it; a click inside the picked rows keeps them for "Copy N rows".
        if let Some((row, col)) = table.read(cx).right_clicked_cell() {
            table.update(cx, |t, cx| {
                if !t.delegate().is_picked(row) {
                    t.delegate_mut().clear_picked();
                }
                t.set_selected_cell(row, col, cx);
            });
        }
        // Where the cell's row leads (a table tab's own rows).
        let follow_at = (!opened).then(|| table.read(cx).selected_cell()).flatten();
        let rows = selected_rows(table.read(cx), true).len().max(1);
        let rows_label = if rows == 1 { "row".to_string() } else { format!("{} rows", fmt::count(rows as u64)) };
        let remembered = self.copy_format;
        let this = cx.entity().downgrade();
        let controls = self.results_ui.downgrade();
        let menu = PopupMenu::build(window, cx, move |menu, window, cx| {
            let copy_rows = this.clone();
            let menu = match follow_at {
                Some(at) => crate::table_query::ResultsControls::follow_cell_menu(controls.clone(), menu, at, cx),
                None => menu,
            };
            let mut menu = crate::table_query::ResultsControls::cell_menu(
                controls.clone(),
                menu.action_context(focus.clone()),
                filter_column.clone(),
                filter_value.clone(),
            );
            if let Some((row, col, not_null)) = null_cell {
                let delete = controls.clone();
                if controls.upgrade().is_some_and(|c| c.read(cx).can_undo_at(row, col, cx)) {
                    let undo = controls.clone();
                    menu = menu.item(PopupMenuItem::new("Undo change").on_click(move |_, _, cx| {
                        _ = undo.update(cx, |c, cx| c.undo_at(row, col, cx));
                    }));
                }
                let controls = controls.clone();
                // A NOT NULL column of a fetched row: offered, but off (the
                // server would refuse it).
                menu = menu
                    .item(PopupMenuItem::new("Set to NULL").disabled(not_null).on_click(move |_, _, cx| {
                        _ = controls.update(cx, |c, cx| c.set_null(row, col, cx));
                    }))
                    // The row right-clicked, or the ticked rows it is among.
                    .item(PopupMenuItem::new(if rows == 1 { "Delete row".to_string() } else { format!("Delete {rows_label}") }).on_click(move |_, _, cx| {
                        _ = delete.update(cx, |c, cx| c.delete_selected(cx));
                    }))
                    .separator();
            }
            let whole = table.clone();
            let mut menu = menu
                .item(PopupMenuItem::new("Show whole value").action(Box::new(ShowWholeValue)).on_click(move |_, window, cx| {
                    whole.update(cx, |t, cx| ResultsGrid::open_whole(t, window, cx));
                }))
                .menu("Copy value", Box::new(CopyCell))
                .item(
                    PopupMenuItem::new(format!("Copy {rows_label}")).action(Box::new(CopyResults)).on_click(move |_, window, cx| {
                        _ = copy_rows.update(cx, |this, cx| this.copy_results(None, CopyScope::Selected, window, cx));
                    }),
                );
            if let Some((c, _, name)) = &column {
                let this = this.clone();
                let c = *c;
                menu = menu.item(PopupMenuItem::new(format!("Copy column \u{201c}{name}\u{201d}")).on_click(move |_, _, cx| {
                    _ = this.update(cx, |this, cx| this.copy_column(c, cx));
                }));
            }
            let formats = this.clone();
            menu = menu.submenu(format!("Copy {rows_label} as"), window, cx, move |mut menu, _, _| {
                for format in TextFormat::COPY_ORDER {
                    let this = formats.clone();
                    let item = PopupMenuItem::new(format.label())
                        .when(format == remembered, |item| item.action(Box::new(CopyResults)))
                        .on_click(move |_, window, cx| {
                            _ = this.update(cx, |this, cx| this.copy_results(Some(format), CopyScope::Selected, window, cx));
                        });
                    menu = menu.item(item);
                }
                menu
            });
            menu = menu.separator();
            if let Some((_, pinned, _)) = &column {
                menu = menu.menu(crate::grid::pin_label(*pinned), Box::new(TogglePinColumn));
            }
            menu.menu("Show raw results", Box::new(ToggleRawResults))
        });
        // Esc gives the keyboard back to what had it (the grid).
        let before = window.focused(cx);
        menu.focus_handle(cx).focus(window, cx);
        let subscription = cx.subscribe_in(&menu, window, move |this, menu, _: &DismissEvent, window, cx| {
            this.context_menu = None;
            if let Some(before) = before.as_ref().filter(|_| menu.focus_handle(cx).contains_focused(window, cx)) {
                before.focus(window, cx);
            }
            cx.notify();
        });
        self.context_menu = Some(OpenMenu { menu, position: self.right_click_at.get(), _subscription: subscription });
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // Copy and the Raw view
    // -----------------------------------------------------------------------

    fn copy_options(&self) -> FormatOptions {
        FormatOptions { header: self.copy_header, null_as_empty: self.copy_null_as_empty, ..FormatOptions::default() }
    }

    /// The rows on screen (with their source table for INSERTs), the
    /// selected view rows, and the struck rows, which are left out.
    fn shown_rows(&self, with_cell: bool, cx: &App) -> Option<(ResultRows, Vec<usize>, BTreeSet<usize>)> {
        let (table, sql, engine) = self.front_source()?;
        let state = table.read(cx);
        let rows = state.delegate().export_rows().with_source(export_table_name(&sql, engine), engine).written_in(self.literal_style(cx));
        Some((rows, selected_rows(state, with_cell), state.delegate().struck_rows()))
    }

    /// Copies the shown result as `format` (else the format last chosen,
    /// which `format` then becomes) and says so on the Copy button.
    pub(super) fn copy_results(&mut self, format: Option<TextFormat>, scope: CopyScope, window: &mut Window, cx: &mut Context<Self>) {
        let _ = window;
        if let Some(format) = format {
            self.copy_format = format;
        }
        let format = self.copy_format;
        let Some((rows, selected, struck)) = self.shown_rows(scope == CopyScope::Selected, cx) else { return };
        let use_selected = match scope {
            CopyScope::Selected => true,
            CopyScope::Remembered => self.copy_selected && !selected.is_empty(),
        };
        let rows = if use_selected {
            if selected.is_empty() {
                return;
            }
            rows.only(&selected)
        } else {
            rows
        };
        let rows = rows.without(&struck);
        self.put_on_clipboard(rows, format, cx);
    }

    /// Something newer is being copied in this tab: a large copy still being
    /// written is given up, and says so.
    pub(super) fn drop_large_copy(&mut self, cx: &mut Context<Self>) {
        if self.copy_work.take().is_some() {
            self.say_copied(COPY_STOPPED.into(), cx);
        }
    }

    /// Writes `rows` to the clipboard and says so; a large set is written out
    /// off the window's thread, and only while the clipboard still holds what
    /// it did, so it never lands on a later copy.
    fn put_on_clipboard(&mut self, rows: ResultRows, format: TextFormat, cx: &mut Context<Self>) {
        let options = self.copy_options();
        let count = rows.len();
        let write = move || {
            let text = rows.render(format, &options);
            (text, Self::words_of_copy(&rows, format))
        };
        self.drop_large_copy(cx);
        let put = |this: &mut Self, (text, words): (String, String), cx: &mut Context<Self>| {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            this.say_copied(words, cx);
        };
        if count <= BACKGROUND_ROWS {
            return put(self, write(), cx);
        }
        // Stands until the text is written.
        self.copied = Some((format!("Copying {} rows…", fmt::count(count as u64)).into(), Task::ready(())));
        cx.notify();
        let held = cx.read_from_clipboard();
        self.copy_work = Some(cx.spawn(async move |this, cx| {
            let written = cx.background_executor().spawn(async move { write() }).await;
            _ = this.update(cx, |this, cx| {
                this.copy_work = None;
                // Another application may have copied meanwhile.
                if cx.read_from_clipboard() == held {
                    put(this, written, cx);
                } else {
                    this.say_copied(COPY_STOPPED.into(), cx);
                }
            });
        }));
    }

    fn words_of_copy(rows: &ResultRows, format: TextFormat) -> String {
        let count = rows.written(format);
        let told = rows.not_shown(format).map(|told| format!(" · {told}")).unwrap_or_default();
        format!(
            "Copied {} row{} as {}{told}",
            fmt::count(count as u64),
            if count == 1 { "" } else { "s" },
            format.short_label()
        )
    }

    /// The Copy button says `label` for a while.
    fn say_copied(&mut self, label: String, cx: &mut Context<Self>) {
        let reset = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            _ = this.update(cx, |this, cx| {
                this.copied = None;
                cx.notify();
            });
        });
        self.copied = Some((label.into(), reset));
        cx.notify();
    }

    /// One column's values in the order shown, one per line.
    fn copy_column(&mut self, c: usize, cx: &mut Context<Self>) {
        let Some(table) = self.front_table() else { return };
        let grid = table.read(cx).delegate();
        let (text, unshown) = (grid.column_text(c), grid.column_unshown(c));
        self.drop_large_copy(cx);
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.say_unshown_copied(unshown, cx);
    }

    /// A cell's or a column's copy says so only when it holds markers.
    fn say_unshown_copied(&mut self, unshown: usize, cx: &mut Context<Self>) {
        if unshown > 0 {
            self.say_copied(format!("Copied · {unshown} value{} not shown", if unshown == 1 { "" } else { "s" }), cx);
        }
    }

    pub(super) fn on_copy_results(&mut self, _: &CopyResults, window: &mut Window, cx: &mut Context<Self>) {
        if self.front_table().is_none() {
            cx.propagate();
            return;
        }
        self.copy_results(None, CopyScope::Remembered, window, cx);
    }

    pub fn is_raw(&self) -> bool {
        self.raw
    }

    /// Shows the selected result as text (in the format last chosen for this
    /// tab), or the grid again.
    pub fn toggle_raw(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.raw = !self.raw;
        if self.raw {
            self.activity_front = false;
            self.output_kind = OutputKind::Results;
            if self.panel == PanelSize::Collapsed {
                self.panel = PanelSize::Normal;
            }
            if self.raw_editor.is_none() {
                let wrap = self.raw_wrap;
                self.raw_editor = Some(cx.new(|cx| {
                    let mut editor = EditorState::new(window, cx).line_number(false).soft_wrap(wrap).folding(false);
                    editor.set_scroll_beyond_last_line(None, window, cx);
                    editor
                }));
            }
        }
        self.context_menu = None;
        cx.notify();
    }

    pub(super) fn set_raw_format(&mut self, format: TextFormat, cx: &mut Context<Self>) {
        self.raw_format = format;
        cx.notify();
    }

    pub(super) fn toggle_raw_wrap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.raw_wrap = !self.raw_wrap;
        let wrap = self.raw_wrap;
        if let Some(editor) = &self.raw_editor {
            editor.update(cx, |editor, cx| editor.set_soft_wrap(wrap, window, cx));
        }
        cx.notify();
    }

    /// Makes the Raw view's text again when the result, its order, the format
    /// or the copy options changed since it was last made.
    pub(super) fn sync_raw(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(editor), Some(table)) = (self.raw_editor.clone(), self.front_table()) else { return };
        let grid = table.read(cx).delegate();
        let key = RawKey {
            table: table.entity_id(),
            revision: grid.revision(),
            rows: grid.row_count(),
            format: self.raw_format,
            options: self.copy_options(),
        };
        if self.raw_key.as_ref() == Some(&key) {
            return;
        }
        // Rows still arriving: what is shown stays until the fetch ends.
        let shows_it = self.raw_key.as_ref().is_some_and(|k| k.table == key.table);
        if grid.fetch() == Fetch::Arriving && shows_it {
            return;
        }
        let large = grid.row_count() > BACKGROUND_ROWS;
        let Some((rows, _, struck)) = self.shown_rows(false, cx) else { return };
        let (format, options) = (key.format, key.options.clone());
        let write = move || rows.without(&struck).render(format, &options);
        self.raw_key = Some(key);
        self.raw_work = None;
        if !large {
            let text = write();
            self.raw_bytes = text.len();
            editor.update(cx, |editor, cx| editor.set_value(text, window, cx));
            return;
        }
        if !shows_it {
            // Never another result's text while this one is written.
            self.raw_bytes = 0;
            editor.update(cx, |editor, cx| editor.set_value("", window, cx));
        }
        self.raw_work = Some(cx.spawn_in(window, async move |this, cx| {
            let text = cx.background_executor().spawn(async move { write() }).await;
            _ = this.update_in(cx, |this, window, cx| {
                this.raw_bytes = text.len();
                editor.update(cx, |editor, cx| editor.set_value(text, window, cx));
                cx.notify();
            });
        }));
    }

    /// Copy all in the Raw view: the text shown.
    pub(super) fn copy_raw(&mut self, cx: &mut Context<Self>) {
        let Some((rows, _, struck)) = self.shown_rows(false, cx) else { return };
        let rows = rows.without(&struck);
        self.put_on_clipboard(rows, self.raw_format, cx);
    }

    /// Asks where to save, then formats and writes the shown result off the
    /// UI thread. The rows are shared with the grid, not copied.
    pub fn export(&mut self, format: ExportFormat, window: &mut Window, cx: &mut Context<Self>) {
        let Some((table, sql, engine)) = self.front_source() else { return };
        if self.exporting {
            return;
        }
        let grid = table.read(cx).delegate();
        let style = self.literal_style(cx);
        let rows = grid.export_rows().without(&grid.struck_rows()).with_source(export_table_name(&sql, engine), engine).written_in(style);
        // The file holds what is shown, so it says what isn't in the table yet.
        let uncommitted = match grid.uncommitted_rows() {
            0 => String::new(),
            1 => ", 1 with changes not committed".to_string(),
            n => format!(", {} with changes not committed", fmt::count(n as u64)),
        };
        let directory = std::env::var_os("HOME").map(PathBuf::from).or_else(|| std::env::current_dir().ok()).unwrap_or_default();
        let name = format!("{}.{}", file_stem(&self.title), format.extension());
        let path = cx.prompt_for_new_path(&directory, Some(&name));
        self.exporting = true;
        let count = rows.written(format.text_format());
        let told = rows.not_shown(format.text_format()).map(|told| format!("; {told}")).unwrap_or_default();
        let rows_words = format!("{} row{}", fmt::count(count as u64), if count == 1 { "" } else { "s" });
        // The tab may be closed before this ends: the window says how it went.
        cx.spawn_in(window, async move |this, cx| {
            let chosen = match path.await {
                Ok(Ok(Some(path))) => Some(path),
                // No save dialog on this system (e.g. Linux without a desktop
                // portal): save next to the user's other downloads instead.
                Ok(Err(_)) => Some(cx.background_spawn(async move { fallback_export_path(&directory, &name) }).await),
                _ => None, // cancelled
            };
            if let Some(chosen) = chosen {
                let (path, temp) = cx.background_spawn(async move { part_of(&chosen) }).await;
                let file = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let what = format!("Exporting {rows_words} to {file}");
                if cx.update(|_, cx| began(temp.clone(), what, cx)).is_ok() {
                    let (to, part) = (path.clone(), temp.clone());
                    let written = cx.background_spawn(async move { write_whole(&to, &part, format.render(&rows).as_bytes()) }).await;
                    let (failed, said) = match written {
                        Ok(()) => (false, format!("Exported {rows_words} to {}{uncommitted}{told}", path.display())),
                        Err(e) => (true, format!("Couldn’t export {rows_words} to {}: {e}", path.display())),
                    };
                    _ = cx.update(|window, cx| {
                        ended(&temp, &said, cx);
                        let note = if failed { Notification::error(said) } else { Notification::success(said) };
                        window.push_notification(note, cx);
                    });
                }
            }
            _ = this.update(cx, |this, cx| {
                this.exporting = false;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// ⇧F10 in a grid: the selected cell's right-click menu, at the cell.
    pub(super) fn cell_menu_key(&mut self, _: &jnana_ui::actions::OpenContextMenu, window: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.front_table() else { return cx.propagate() };
        if table.read(cx).selected_cell().is_none() {
            return cx.propagate();
        }
        let (row, column) = table.read(cx).delegate().cell_anchors();
        row.open_menu_across(&column, window, cx);
    }

    pub(super) fn copy_cell(&mut self, _: &CopyCell, _: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.front_table() else { return };
        let state = table.read(cx);
        let grid = state.delegate();
        let (text, unshown) = match state.selected_cell() {
            Some((row, col)) => match grid.data_col(col) {
                Some(c) => (grid.shown_value(row, c).unwrap_or_default(), grid.unshown_in(row, Some(c))),
                None => (grid.row_tsv(row), grid.unshown_in(row, None)),
            },
            None => match state.selected_row() {
                Some(row) => (grid.row_tsv(row), grid.unshown_in(row, None)),
                None => return,
            },
        };
        // One cell that only stands in for its value: nothing to copy.
        if unshown > 0 && state.selected_cell().is_some_and(|(_, col)| grid.data_col(col).is_some()) {
            self.say_copied("Nothing copied: this value isn’t shown in full".into(), cx);
            return;
        }
        self.drop_large_copy(cx);
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.say_unshown_copied(unshown, cx);
    }

    /// ⇧⌘C in the grid (bound to Copy row there, as in Activity): copies like
    /// Copy results.
    pub(super) fn copy_row(&mut self, _: &CopyRow, window: &mut Window, cx: &mut Context<Self>) {
        self.copy_results(None, CopyScope::Remembered, window, cx);
    }

    /// Pins the selected cell's column, or unpins it.
    pub(super) fn toggle_pin_column(&mut self, _: &TogglePinColumn, _: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.front_table() else { return };
        table.update(cx, |state, cx| {
            let Some(c) = state.selected_cell().and_then(|(_, col)| state.delegate().data_col(col)) else { return };
            ResultsGrid::change_pins(state, cx, |grid| grid.toggle_pin(c));
        });
    }
}

/// The selected view rows, in the order shown: the rows picked with Shift or
/// Ctrl/⌘ clicks, else the table's selected row. A single selected cell is
/// not a row selection unless `with_cell` (the cell menu's "Copy row").
pub(super) fn selected_rows(state: &TableState<ResultsGrid>, with_cell: bool) -> Vec<usize> {
    let picked = state.delegate().picked_rows();
    if !picked.is_empty() {
        return picked;
    }
    let cell_row = with_cell.then(|| state.selected_cell().map(|(row, _)| row)).flatten();
    state.selected_row().or(cell_row).into_iter().collect()
}

/// Where an export goes when no save dialog can be shown: `Downloads` in the
/// home folder when it exists, else the home folder, never over a file.
fn fallback_export_path(home: &std::path::Path, name: &str) -> PathBuf {
    let downloads = home.join("Downloads");
    let dir = if downloads.is_dir() { downloads } else { home.to_path_buf() };
    let path = dir.join(name);
    if !path.exists() {
        return path;
    }
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    (2..)
        .map(|n| dir.join(if ext.is_empty() { format!("{stem} ({n})") } else { format!("{stem} ({n}).{ext}") }))
        .find(|p| !p.exists())
        .unwrap_or(path)
}

/// A file name from a tab title: characters file systems reject become "-".
pub(super) fn file_stem(title: &str) -> String {
    let stem: String = title
        .chars()
        .map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '-' } else { c })
        .collect();
    let stem = stem.trim().trim_matches('.').to_string();
    if stem.is_empty() { "results".into() } else { stem }
}
