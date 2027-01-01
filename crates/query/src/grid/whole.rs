//! The selected cell's whole value (board `whole-value`): whether the panel
//! under the rows is open and how it reads (wrapped, laid out, all of a long
//! one), what it shows of which cell, and the field that holds it for reading.
//! What is shown is taken once per cell and value: a frame copies nothing.
//!
//! Not here: drawing the panel (`crate::grid_view`), typing into a value there
//! (`editing`: the panel's field is the open cell's), the cut cell's button
//! (`delegate`).

use gpui_kit::component::input::TextareaState;

use super::*;

/// Characters of a very long value shown before "Show all", and the most
/// that opens for typing without being asked for.
pub(crate) const SHOWN_CHARS: usize = 262_144;

/// Whether a value is over [`SHOWN_CHARS`], counting no further than that.
pub(super) fn too_long(value: &str) -> bool {
    value.len() > SHOWN_CHARS && value.chars().nth(SHOWN_CHARS).is_some()
}

pub(super) struct Whole {
    open: bool,
    wrap: bool,
    laid_out: bool,
    all: bool,
    area: Entity<TextareaState>,
    shows: Option<Shows>,
    /// The cell to choose again once its row is here (a table query run
    /// again).
    want: Option<Wanted>,
}

/// A cell told apart by its row's key and its column's name.
struct Wanted {
    key: Vec<(String, Option<Box<str>>)>,
    column: String,
    /// Data rows already looked at, as they arrive.
    looked: usize,
    /// Arrows pressed while the rows loaded: rows down, columns right of
    /// that cell.
    step: (isize, isize),
}

/// What an open panel, and the cell the keyboard is on, take from the grid
/// their rows were in to the next one.
pub(crate) struct Handover {
    open: bool,
    wrap: bool,
    want: Option<Wanted>,
    /// Where a cell was last chosen ([`ResultsGrid::starting_place`]).
    last: Option<(usize, usize)>,
}

impl Handover {
    /// The arrows pressed for a run that brought no rows die with it.
    pub(crate) fn forget_arrows(&mut self) {
        if let Some(want) = self.want.as_mut() {
            want.step = (0, 0);
        }
    }

    /// The chosen cell moved by the arrows pressed since it was noted.
    pub(crate) fn moved(mut self, by: (isize, isize)) -> Self {
        if let Some(want) = self.want.as_mut() {
            want.step = (want.step.0 + by.0, want.step.1 + by.1);
        }
        self
    }
}

/// What the panel shows of the value.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum ValueShown {
    /// No cell is chosen.
    Nothing,
    /// NULL, or the "default" of a new row.
    Null(&'static str),
    Empty,
    /// A marker stands where the value should: why.
    Unshown(SharedString),
    /// The field holds it (its start, where `cut`). `long`: over
    /// [`SHOWN_CHARS`], so it opens for typing only when asked.
    Text { code: bool, json: bool, cut: bool, long: bool },
}

/// What the panel was last filled with: the cell, and the grid's revision
/// then (rows arriving, an edit or a re-read move it).
#[derive(Clone, PartialEq, Eq)]
struct Key {
    cell: Option<(usize, usize)>,
    revision: u64,
    laid_out: bool,
    all: bool,
}

#[derive(Clone)]
struct Shows {
    key: Key,
    column: SharedString,
    context: SharedString,
    shown: ValueShown,
}

/// What the panel draws, taken from the grid.
pub(crate) struct WholeView {
    /// The column's name ("Value" with no cell).
    pub column: SharedString,
    /// Type and size, beside the name.
    pub context: SharedString,
    pub shown: ValueShown,
    /// The field for reading.
    pub area: Entity<TextareaState>,
    pub wrap: bool,
    pub laid_out: bool,
    /// This value can be typed into here.
    pub editable: bool,
    /// The value typed into is no longer shown in the grid: its row is
    /// filtered out, or its column hidden.
    pub gone: bool,
}

/// `json` with only whitespace added or removed outside its strings: laid out
/// to be read, the value unchanged.
fn lay_out(json: &str) -> String {
    fn line(out: &mut String, depth: usize) {
        out.push('\n');
        out.extend(std::iter::repeat_n("  ", depth));
    }
    let mut out = String::with_capacity(json.len() + json.len() / 4);
    let (mut depth, mut string, mut escaped) = (0usize, false, false);
    let mut chars = json.chars().peekable();
    while let Some(ch) = chars.next() {
        if string {
            out.push(ch);
            match ch {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => string = false,
                _ => {}
            }
            continue;
        }
        match ch {
            '"' => {
                string = true;
                out.push(ch);
            }
            '{' | '[' => {
                out.push(ch);
                while chars.next_if(|c| c.is_whitespace()).is_some() {}
                match chars.next_if(|c| matches!(c, '}' | ']')) {
                    Some(close) => out.push(close),
                    None => {
                        depth += 1;
                        line(&mut out, depth);
                    }
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                line(&mut out, depth);
                out.push(ch);
            }
            ',' => {
                out.push(ch);
                line(&mut out, depth);
            }
            ':' => out.push_str(": "),
            ch if ch.is_whitespace() => {}
            ch => out.push(ch),
        }
    }
    out
}

/// Asked only of values not over [`SHOWN_CHARS`]: parsing reads it all.
fn is_json(type_name: &str, value: &str) -> bool {
    let braced = value.trim_start().starts_with(['{', '[']);
    (braced || type_name.to_ascii_lowercase().contains("json")) && serde_json::from_str::<serde_json::Value>(value).is_ok()
}

fn counted(n: usize, what: &str) -> String {
    format!("{} {what}{}", jnana_db::fmt::count(n as u64), if n == 1 { "" } else { "s" })
}

impl ResultsGrid {
    /// A grid with no panel under it (a Terminal block's, Activity's): it
    /// offers none.
    pub(crate) fn without_panel(&mut self) {
        self.paneled = false;
    }

    pub(crate) fn is_paneled(&self) -> bool {
        self.paneled
    }

    /// Why this grid's rows can't be edited, said under a value read here.
    pub(crate) fn set_value_note(&mut self, note: Option<SharedString>) {
        self.value_note = note;
    }

    pub(crate) fn value_note(&self) -> Option<SharedString> {
        self.value_note.clone()
    }

    /// Whether the panel is open: asked for, or a value is typed into there.
    pub(crate) fn whole_open(&self) -> bool {
        self.whole.as_ref().is_some_and(|w| w.open)
    }

    fn whole_mut(&mut self, window: &mut Window, cx: &mut Context<TableState<Self>>) -> &mut Whole {
        self.whole.get_or_insert_with(|| {
            let area = cx.new(|cx| TextareaState::new(window, cx).soft_wrap(true));
            Box::new(Whole { open: false, wrap: true, laid_out: false, all: false, area, shows: None, want: None })
        })
    }

    pub(super) fn keep_whole_open(&mut self, window: &mut Window, cx: &mut Context<TableState<Self>>) {
        self.whole_mut(window, cx).open = true;
    }

    /// Opens the panel on the chosen cell.
    pub(crate) fn open_whole(table: &mut TableState<Self>, window: &mut Window, cx: &mut Context<TableState<Self>>) {
        if !table.delegate().paneled {
            return;
        }
        table.delegate_mut().keep_whole_open(window, cx);
        // The grid gets shorter: the cell stays in sight.
        if let Some((row, _)) = table.selected_cell() {
            table.scroll_to_row(row, cx);
        }
        cx.notify();
    }

    /// Closes the panel, what was typed there kept; the keyboard goes back to
    /// the rows.
    pub(crate) fn close_whole(table: &mut TableState<Self>, window: &mut Window, cx: &mut Context<TableState<Self>>) {
        if table.delegate().typing_in_panel() {
            table.delegate_mut().commit_edit(cx);
        }
        if let Some(whole) = table.delegate_mut().whole.as_mut() {
            whole.open = false;
        }
        table.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    pub(crate) fn toggle_whole(table: &mut TableState<Self>, window: &mut Window, cx: &mut Context<TableState<Self>>) {
        if table.delegate().whole_open() {
            Self::close_whole(table, window, cx);
        } else {
            Self::open_whole(table, window, cx);
        }
    }

    /// Puts the keyboard into the value read in the panel; false where there
    /// is none to read.
    pub(crate) fn focus_whole(table: &mut TableState<Self>, window: &mut Window, cx: &mut Context<TableState<Self>>) -> bool {
        let Some(whole) = table.delegate().whole.as_ref().filter(|w| w.open) else { return false };
        if !matches!(whole.shows.as_ref().map(|s| &s.shown), Some(ValueShown::Text { .. })) {
            return false;
        }
        let area = whole.area.clone();
        area.update(cx, |area, cx| area.focus(window, cx));
        true
    }

    pub(crate) fn set_whole_wrap(table: &mut TableState<Self>, window: &mut Window, cx: &mut Context<TableState<Self>>) {
        let typed = table.delegate().panel_area();
        let grid = table.delegate_mut();
        let Some(whole) = grid.whole.as_mut() else { return };
        whole.wrap = !whole.wrap;
        let (wrap, area) = (whole.wrap, whole.area.clone());
        for area in [Some(area), typed].into_iter().flatten() {
            area.update(cx, |area, cx| area.set_soft_wrap(wrap, window, cx));
        }
        cx.notify();
    }

    pub(crate) fn toggle_laid_out(table: &mut TableState<Self>, cx: &mut Context<TableState<Self>>) {
        if let Some(whole) = table.delegate_mut().whole.as_mut() {
            whole.laid_out = !whole.laid_out;
        }
        cx.notify();
    }

    pub(crate) fn show_all_of_value(table: &mut TableState<Self>, cx: &mut Context<TableState<Self>>) {
        if let Some(whole) = table.delegate_mut().whole.as_mut() {
            whole.all = true;
        }
        cx.notify();
    }

    /// A field typed into in the panel wraps as the value read there did.
    pub(super) fn wrap_as_read(&self, area: &Entity<TextareaState>, window: &mut Window, cx: &mut Context<TableState<Self>>) {
        if self.whole.as_ref().is_some_and(|w| !w.wrap) {
            area.update(cx, |area, cx| area.set_soft_wrap(false, window, cx));
        }
    }

    /// Opens a value too long to open by itself for typing ("Edit all of it").
    pub(crate) fn edit_all(table: &mut TableState<Self>, window: &mut Window, cx: &mut Context<TableState<Self>>) {
        let grid = table.delegate();
        let Some((row, col)) = grid.whole_cell(table) else { return };
        let (Some(row), Some(col)) = (grid.view_row(row), grid.table_col(col)) else { return };
        table.delegate_mut().begin_edit_with(row, col, true, window, cx);
        table.set_selected_cell(row, col, cx);
        cx.notify();
    }

    /// What goes on to the grid that replaces this one (a table query run
    /// again): how an open panel reads, and the chosen cell told by its row's
    /// key (`keys`: the key columns' names) and column. `None` while the
    /// panel is closed and the keyboard isn't in the rows (`keys_here`).
    pub(crate) fn whole_handover(table: &TableState<Self>, keys: &[String], keys_here: bool) -> Option<Handover> {
        let grid = table.delegate();
        let whole = grid.whole.as_ref();
        let open = whole.is_some_and(|w| w.open);
        if !open && !keys_here {
            return None;
        }
        let want = grid.whole_cell(table).and_then(|(row, col)| {
            let key = keys
                .iter()
                // The key as it is changed now: two rows may have swapped.
                .map(|name| Some((name.clone(), grid.current_ref(row, grid.column_index(name)?).map(Into::into))))
                .collect::<Option<Vec<_>>>()
                .filter(|key| !key.is_empty())?;
            Some(Wanted { key, column: grid.columns.get(col)?.name.clone(), looked: 0, step: (0, 0) })
        });
        // One not yet found goes on to the next grid.
        let want =
            want.or_else(|| whole.and_then(|w| w.want.as_ref()).map(|w| Wanted { key: w.key.clone(), column: w.column.clone(), looked: 0, step: w.step }));
        Some(Handover { open, wrap: whole.is_none_or(|w| w.wrap), want, last: grid.last_place })
    }

    pub(crate) fn take_over(table: &mut TableState<Self>, from: Handover, window: &mut Window, cx: &mut Context<TableState<Self>>) {
        if !table.delegate().paneled {
            return;
        }
        table.delegate_mut().last_place = from.last;
        let whole = table.delegate_mut().whole_mut(window, cx);
        (whole.open, whole.wrap, whole.want) = (from.open, from.wrap, from.want);
        cx.notify();
    }

    /// Whether no cell is chosen yet because the one asked for across a
    /// re-run hasn't come.
    pub(crate) fn seeks_cell(table: &TableState<Self>) -> bool {
        table.selected_cell().is_none() && table.delegate().whole.as_ref().is_some_and(|w| w.want.is_some())
    }

    /// Chooses the cell asked for across a re-run once its row is here; one
    /// the person has chosen since stands instead.
    fn find_wanted(table: &mut TableState<Self>, cx: &mut Context<TableState<Self>>) {
        let grid = table.delegate();
        let Some(want) = grid.whole.as_ref().and_then(|w| w.want.as_ref()) else { return };
        let chosen = table.selected_cell().is_some();
        // Only the rows that came since the last look.
        let rows = grid.cells.len() / grid.columns.len().max(1);
        let mut looked = want.looked.min(rows);
        let found = (!chosen).then(|| {
            let col = grid.table_col(grid.column_index(&want.column)?)?;
            let keys = want.key.iter().map(|(name, value)| Some((grid.column_index(name)?, value.as_deref()))).collect::<Option<Vec<_>>>()?;
            while looked < rows {
                let row = looked;
                looked += 1;
                if keys.iter().all(|&(c, value)| grid.current_ref(row, c) == value)
                    && let Some(shown) = grid.view_row(row)
                {
                    return Some((shown, col));
                }
            }
            None
        });
        // Where the arrows pressed meanwhile lead from it.
        let (down, right) = want.step;
        let (lead, last_row, last_col) = (grid.lead(), grid.row_count().saturating_sub(1), grid.lead() + grid.view.len().saturating_sub(1));
        let found = found.flatten().map(|(row, col)| {
            (row.saturating_add_signed(down).min(last_row), col.saturating_add_signed(right).clamp(lead, last_col.max(lead)))
        });
        // With every row here and none of them it, there is nothing to wait for.
        let over = chosen || found.is_some() || (grid.fetch != Fetch::Arriving && grid.row_count() > 0);
        if let Some(whole) = table.delegate_mut().whole.as_mut() {
            if over {
                whole.want = None;
            } else if let Some(want) = whole.want.as_mut() {
                want.looked = looked;
            }
        }
        if let Some((row, col)) = found {
            table.set_selected_cell(row, col, cx);
            table.scroll_to_row(row, cx);
            Self::show_column(table, col, cx);
        }
    }

    /// The value to copy: as the server sent it (or as changed here), never
    /// laid out; while it is typed into, what its field holds. `None` where
    /// there is none to copy.
    pub(crate) fn whole_copy(table: &TableState<Self>, cx: &App) -> Option<String> {
        let grid = table.delegate();
        if let Some(area) = grid.panel_area() {
            return Some(area.read(cx).value().to_string());
        }
        let (row, col) = grid.whole_cell(table)?;
        let view_row = grid.view_row(row)?;
        if grid.unshown_in(view_row, Some(col)) > 0 {
            return None;
        }
        grid.current_value(row, col)
    }

    /// The data cell the panel is about: the one typed into there, else the
    /// selected one.
    fn whole_cell(&self, table: &TableState<Self>) -> Option<(usize, usize)> {
        if self.typing_in_panel() {
            return self.typing_cell();
        }
        let (row, col) = table.selected_cell()?;
        Some((self.data_row(row)?, self.data_col(col)?))
    }

    /// Brings what the panel shows up to the chosen cell and its value, and
    /// says what to draw. `None` while it is closed.
    pub(crate) fn whole_view(table: &mut TableState<Self>, window: &mut Window, cx: &mut Context<TableState<Self>>) -> Option<WholeView> {
        // The cell asked for across a re-run, panel open or not.
        Self::find_wanted(table, cx);
        if !table.delegate().whole_open() {
            return None;
        }
        let grid = table.delegate();
        let cell = grid.whole_cell(table);
        let whole = grid.whole.as_ref()?;
        // Another cell is read from its start again, not laid out.
        let same = whole.shows.as_ref().is_some_and(|s| s.key.cell == cell);
        let (laid_out, all) = (same && whole.laid_out, same && whole.all);
        let key = Key { cell, revision: grid.revision, laid_out, all };
        if whole.shows.as_ref().map(|s| &s.key) != Some(&key) {
            let (shows, text) = grid.read_value(key);
            let grid = table.delegate_mut();
            let whole = grid.whole.as_mut()?;
            (whole.laid_out, whole.all, whole.shows) = (laid_out, all, Some(shows));
            let area = whole.area.clone();
            // The same text keeps the place read to.
            if *area.read(cx).text() != *text.as_str() {
                area.update(cx, |area, cx| area.set_value(text, window, cx));
            }
        }
        let grid = table.delegate();
        let gone = grid.typing_in_panel() && grid.editor_position().is_none();
        let editable = cell.is_some_and(|(row, col)| grid.is_editing() && !grid.is_locked(row) && !grid.rule(col).generated);
        let whole = grid.whole.as_ref()?;
        let shows = whole.shows.as_ref()?;
        Some(WholeView {
            column: shows.column.clone(),
            context: shows.context.clone(),
            shown: shows.shown.clone(),
            area: whole.area.clone(),
            wrap: whole.wrap,
            laid_out: whole.laid_out,
            editable,
            gone,
        })
    }

    /// What the panel says of a cell's value, and the text its field holds.
    fn read_value(&self, key: Key) -> (Shows, String) {
        let Some((row, col)) = key.cell else {
            let shows = Shows { key, column: "Value".into(), context: SharedString::default(), shown: ValueShown::Nothing };
            return (shows, String::new());
        };
        let column = &self.columns[col];
        let name = SharedString::from(column.name.clone());
        let type_name = column.type_name.to_ascii_lowercase();
        let value = match self.mark(row, col).and_then(|m| m.typed.as_ref()) {
            Some(typed) => typed.as_deref(),
            None => self.cell(row, col),
        };
        let say = |size: &str| SharedString::from(format!("{type_name} · {size}"));
        let (context, shown, text) = match value {
            None => {
                let words = self.no_value(row, col);
                (say(words), ValueShown::Null(words), String::new())
            }
            Some("") => (say("empty"), ValueShown::Empty, String::new()),
            Some(v) if crate::formats::unshown(column, Some(v)) => {
                let marker = jnana_db::stand_in_words(v);
                let why = if marker.contains("not shown") {
                    "It is more than a cell holds, so it can’t be read, copied or edited here. Exporting the query writes it whole; change it with SQL.".to_string()
                } else {
                    "It couldn’t be shown, so it can’t be copied or edited here. Change it with SQL.".to_string()
                };
                (say(marker), ValueShown::Unshown(why.into()), String::new())
            }
            Some(v) => {
                let long = too_long(v);
                let binary = column.kind == ValueKind::Binary;
                // Bytes are told as bytes, two hex digits each (with or
                // without a prefix: each engine writes its own). A long text
                // is told by its bytes too: nothing reads it all.
                let size = match binary {
                    true => counted(v.strip_prefix("\\x").or_else(|| v.strip_prefix("0x")).unwrap_or(v).len() / 2, "byte"),
                    false if long => counted(v.len(), "byte"),
                    false => {
                        let chars = counted(v.chars().count(), "character");
                        match v.contains('\n') {
                            true => format!("{}, {chars}", counted(v.split('\n').count(), "line")),
                            false => chars,
                        }
                    }
                };
                let json = !binary && !long && is_json(&type_name, v);
                let laid = (key.laid_out && json).then(|| lay_out(v));
                let text = laid.as_deref().unwrap_or(v);
                let end = (!key.all).then(|| text.char_indices().nth(SHOWN_CHARS).map(|(at, _)| at)).flatten();
                let shown = ValueShown::Text { code: json || binary || self.mono(column.kind), json, cut: end.is_some(), long };
                let context = say(&size);
                (context, shown, text[..end.unwrap_or(text.len())].to_string())
            }
        };
        (Shows { key, column: name, context, shown }, text)
    }

    /// Whether a cell's text doesn't fit its column, as far as can be told
    /// without laying it out.
    pub(super) fn is_cut(&self, col: usize, value: &str) -> bool {
        let Some(width) = self.widths.get(col) else { return false };
        // The cell's padding, and about seven pixels a character.
        let fits = ((f32::from(*width) - 16.) / 7.).max(1.) as usize;
        value.chars().take(fits + 1).any(|c| c == '\n') || value.chars().nth(fits).is_some()
    }
}
