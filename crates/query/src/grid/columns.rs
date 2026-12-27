//! The grid's columns: which are shown and in what order (pinned first,
//! hidden left out, the order the user moved them to), how the pins are
//! remembered, laying the table out again after a change, and how wide each
//! column is.
//!
//! Not here: the rows and their order ([`super::rows`]), the headers and
//! their menus (`header`), the table delegate's drawing (`delegate`).

use super::*;

impl ResultsGrid {
    /// Pins the columns remembered under `key` (see [`pins::pin_key`]) and
    /// remembers later changes there. Call before the table is built.
    pub(crate) fn restore_pins(&mut self, key: String, cx: &mut App) {
        let names: Vec<&str> = self.columns.iter().map(|c| c.name.as_str()).collect();
        let pinned = pins::resolve(&pins::remembered(&key, cx), &names);
        self.set_pinned(pinned);
        self.pin_key = Some(key);
    }

    /// Phase 15g: the result's connection was merged into `to`; later pin
    /// changes are remembered under the kept connection.
    pub(crate) fn move_pin_connection(&mut self, from: uuid::Uuid, to: uuid::Uuid) {
        if let Some(key) = self.pin_key.as_deref().and_then(|k| pins::moved_key(k, from, to)) {
            self.pin_key = Some(key);
        }
    }

    pub fn is_pinned(&self, c: usize) -> bool {
        self.pinned.contains(&c)
    }

    pub fn has_pins(&self) -> bool {
        !self.pinned.is_empty()
    }

    /// Pins data column `c` after the pinned ones, or unpins it, which puts
    /// it back where the server sent it.
    pub fn toggle_pin(&mut self, c: usize) {
        if c >= self.columns.len() {
            return;
        }
        let mut pinned = self.pinned.clone();
        match pinned.iter().position(|p| *p == c) {
            Some(i) => {
                pinned.remove(i);
            }
            None => pinned.push(c),
        }
        self.set_pinned(pinned);
    }

    pub fn unpin_all(&mut self) {
        self.set_pinned(Vec::new());
    }

    /// Sets the pinned data columns (repeats and unknown columns dropped) and
    /// the display order that follows from them.
    fn set_pinned(&mut self, pinned: Vec<usize>) {
        let count = self.columns.len();
        let mut kept = Vec::with_capacity(pinned.len());
        for c in pinned {
            if c < count && !kept.contains(&c) {
                kept.push(c);
            }
        }
        self.pinned = kept;
        self.update_view();
    }

    fn update_view(&mut self) {
        let hidden = &self.hidden;
        // Pinned first (in pin order), then the rest in the order the user
        // moved them to (the server's until then).
        let mut view: Vec<usize> = self.pinned.clone();
        match &self.moved {
            Some(order) => view.extend(order.iter().copied().filter(|c| !self.pinned.contains(c))),
            None => view = pins::display_order(self.columns.len(), &self.pinned),
        }
        self.view = view.into_iter().filter(|c| !hidden.contains(c)).collect();
        self.refresh_find();
    }

    /// Hides data column `c` from the grid (copy and export keep it).
    /// The last shown column stays.
    pub fn hide_column(&mut self, c: usize) {
        if c < self.columns.len() && self.view.len() > 1 {
            self.hidden.insert(c);
            self.update_view();
        }
    }

    /// The order the user moved the columns to; `None` is the server's.
    pub fn moved_columns(&self) -> Option<&[usize]> {
        self.moved.as_deref()
    }

    /// Sets the moved order (unknown and repeated columns dropped, missing
    /// ones after); `None` goes back to the server's.
    pub fn set_moved_columns(&mut self, order: Option<Vec<usize>>) {
        self.moved = order.map(|order| {
            let n = self.columns.len();
            let mut kept: Vec<usize> = Vec::with_capacity(n);
            for c in order {
                if c < n && !kept.contains(&c) {
                    kept.push(c);
                }
            }
            let missing: Vec<usize> = (0..n).filter(|c| !kept.contains(c)).collect();
            kept.extend(missing);
            kept
        });
        if self.moved.as_ref().is_some_and(|m| m.iter().copied().eq(0..self.columns.len())) {
            self.moved = None;
        }
        self.update_view();
    }

    /// The shown column next to data column `c` on the left (`delta` -1) or
    /// right (+1), within its region (pinned or not): where Move left /
    /// right takes it. `None` at the region's edge.
    pub fn move_target(&self, c: usize, delta: isize) -> Option<usize> {
        let pos = self.view.iter().position(|x| *x == c)?;
        let to = pos.checked_add_signed(delta)?;
        let other = *self.view.get(to)?;
        (self.is_pinned(other) == self.is_pinned(c)).then_some(other)
    }

    /// Move left / right: data column `c` swaps places with its shown
    /// neighbour (pinned columns change their pin order).
    pub fn move_by(&mut self, c: usize, delta: isize) {
        let Some(other) = self.move_target(c, delta) else { return };
        if self.is_pinned(c) {
            let (a, b) = (self.pinned.iter().position(|x| *x == c), self.pinned.iter().position(|x| *x == other));
            if let (Some(a), Some(b)) = (a, b) {
                self.pinned.swap(a, b);
            }
            self.update_view();
            return;
        }
        let mut order = self.moved.clone().unwrap_or_else(|| (0..self.columns.len()).collect());
        let (a, b) = (order.iter().position(|x| *x == c), order.iter().position(|x| *x == other));
        if let (Some(a), Some(b)) = (a, b) {
            order.swap(a, b);
        }
        self.set_moved_columns(Some(order));
    }

    pub fn show_all_columns(&mut self) {
        self.hidden.clear();
        self.update_view();
    }

    /// Shows the hidden columns `keep_hidden` says no to.
    pub(crate) fn show_columns(&mut self, keep_hidden: impl Fn(usize) -> bool) {
        self.hidden.retain(|&c| keep_hidden(c));
        self.update_view();
    }

    pub fn hidden_count(&self) -> usize {
        self.hidden.len()
    }

    /// Applies `edit` to the columns of the grid in `table` (pins, hidden
    /// columns, edit mode), then lays the columns out again, keeping the
    /// widths the user dragged and the selected cell on its column.
    pub fn relayout(table: &mut TableState<Self>, cx: &mut Context<TableState<Self>>, edit: impl FnOnce(&mut Self)) {
        // Widths the user dragged live only in the table until it is refreshed.
        let grid = table.delegate();
        let lead = grid.lead();
        let widths: Vec<(usize, Pixels)> = (lead..lead + grid.view.len())
            .filter_map(|ix| Some((grid.data_col(ix)?, table.col_width(ix)?)))
            .collect();
        let selected = table.selected_cell().and_then(|(row, col)| Some((row, grid.data_col(col)?)));
        let grid = table.delegate_mut();
        // Edit mode widens the row numbers (a change's clock beside them).
        let before = (grid.pinned.clone(), grid.view.clone(), grid.is_editing());
        edit(grid);
        if (grid.pinned.clone(), grid.view.clone(), grid.is_editing()) == before {
            cx.notify();
            return;
        }
        for (c, width) in widths {
            // Any width but the one given is the user's.
            if (width - grid.widths[c]).abs() > px(0.5) {
                grid.temporal.by_user.insert(c);
            }
            grid.widths[c] = width;
        }
        if grid.pinned != before.0 {
            grid.remember_pins(cx);
        }
        table.refresh(cx);
        if let Some((row, c)) = selected
            // Rows leave the view when edit mode ends.
            && row < table.delegate().row_count()
            && let Some(col) = table.delegate().table_col(c)
        {
            table.set_selected_cell(row, col, cx);
        }
        cx.notify();
    }

    /// [`Self::relayout`] for a change of pins.
    pub fn change_pins(table: &mut TableState<Self>, cx: &mut Context<TableState<Self>>, edit: impl FnOnce(&mut Self)) {
        Self::relayout(table, cx, edit)
    }

    pub(super) fn remember_pins(&self, cx: &mut App) {
        let Some(key) = &self.pin_key else { return };
        let names: Vec<&str> = self.column_names().collect();
        let pinned = self.pinned.iter().map(|c| self.columns[*c].name.clone()).collect();
        pins::remember(key, &names, pinned, cx);
    }

    /// Fits each column to its header and a sample of rows, within limits, and
    /// the row-number column to the largest row number.
    pub(super) fn size_columns(&mut self, window: &mut Window, cx: &App) {
        let metrics = Metrics::new(window, cx);
        let rows = self.row_count().min(WIDTH_SAMPLE_ROWS);
        self.widths = (0..self.columns.len())
            .map(|c| {
                let name = header_name_width(&self.columns[c].name, window, cx);
                let content = self.content_width(c, rows, WIDTH_MAX_CHARS, name, &metrics);
                // A column of numbers is only as wide as they need.
                let numbers = self.marks.is_none() && self.columns[c].kind.right_aligned();
                whole_pixels((content + metrics.padding).max(if numbers { metrics.number_min_width } else { metrics.min_width }), window)
            })
            .collect();
        // Temporal columns: every value whole, however far down it is.
        let rem = window.rem_size();
        self.temporal.size = Some(temporal::TemporalSize {
            char_width: metrics.mono,
            padding: metrics.padding,
            tick: rems(1.2).to_pixels(rem),
            way: rems(0.9).to_pixels(rem),
            scale: window.scale_factor(),
        });
        for c in 0..self.columns.len() {
            if let Some(width) = self.temporal_width(c) {
                self.widths[c] = self.widths[c].max(width);
            }
        }
        let digits = self.row_count().max(1).to_string().len().max(2);
        self.row_number_width = whole_pixels(metrics.mono * digits as f32 + metrics.padding, window);
        // Room for a change's clock beside the number.
        self.clock_width = whole_pixels(rems(1.0667).to_pixels(window.rem_size()), window);
        self.check_width = whole_pixels(rems(2.4).to_pixels(window.rem_size()), window);
    }

    /// The width the header and the first `rows` values of data column `c` need,
    /// counting at most `max_chars` characters per value; `name` is the
    /// header name's drawn width.
    pub(super) fn content_width(&self, c: usize, rows: usize, max_chars: usize, name: Pixels, m: &Metrics) -> Pixels {
        let col = &self.columns[c];
        let char_w = if self.mono(col.kind) { m.mono } else { m.sans };
        // A table tab's header: the marks' 2 × 2 block left of the words,
        // the type always shown.
        if self.marks.is_some() {
            let widest = (0..rows)
                .map(|r| match self.value(r, c) {
                    None => 4,
                    Some(v) => v.lines().next().unwrap_or("").chars().count().min(max_chars),
                })
                .max()
                .unwrap_or(0);
            let widest = widest.max(self.temporal_longest(c));
            let block = m.header_icons;
            let type_width = m.mono * col.type_name.chars().count() as f32;
            return (char_w * widest as f32).max(name.max(type_width) + block);
        }
        let widest = (0..rows)
            .map(|r| match self.value(r, c) {
                None => 4, // NULL
                Some(v) => v.lines().next().unwrap_or("").chars().count().min(max_chars),
            })
            .max()
            .unwrap_or(0);
        let widest = widest.max(self.temporal_longest(c));
        // Header: the name with room for the sort mark, over the type in mono.
        // The ⌄ lies over it on hover.
        let type_width = if m.show_types { m.mono * col.type_name.chars().count() as f32 } else { Pixels::ZERO };
        let header = (name + m.mark).max(type_width);
        (char_w * widest as f32).max(header)
    }
}

/// The width of a header name as `render_th` draws it (semibold, 12 px).
pub(super) fn header_name_width(name: &str, window: &Window, cx: &App) -> Pixels {
    let mut header_font = font(cx.theme().font_family.clone());
    header_font.weight = FontWeight::SEMIBOLD;
    let run = TextRun { len: name.len(), font: header_font, ..Default::default() };
    window.text_system().layout_line(name, rems(COMPACT_TEXT).to_pixels(window.rem_size()), &[run], None).width
}

/// `width`, up to the screen's next whole pixel. The kit's table rounds each
/// header's width but adds the cells' up unrounded: a width with a fraction
/// puts headers, cells and the still picture apart, more with every column.
pub(super) fn whole_pixels(width: Pixels, window: &Window) -> Pixels {
    let scale = window.scale_factor();
    px((f32::from(width) * scale).ceil() / scale)
}

/// Text measurements for sizing columns, from the theme's fonts.
pub(super) struct Metrics {
    mono: Pixels,
    sans: Pixels,
    padding: Pixels,
    min_width: Pixels,
    number_min_width: Pixels,
    /// A table tab's marks block beside its words.
    header_icons: Pixels,
    /// One sort or pin mark beside a header name, with its gap.
    mark: Pixels,
    /// Whether headers show the type name under the column name.
    show_types: bool,
}

impl Metrics {
    pub(super) fn new(window: &mut Window, cx: &App) -> Self {
        let rem = window.rem_size();
        // Text cells use the small text size (0.875rem), monospace ones 12 px.
        let size = rems(0.875).to_pixels(rem);
        let mono_size = rems(COMPACT_TEXT).to_pixels(rem);
        let ts = window.text_system();
        let width_of = |family: SharedString, size: Pixels, fallback: f32| {
            let id = ts.resolve_font(&font(family));
            ts.ch_width(id, size).unwrap_or(size * fallback)
        };
        let mono = width_of(cx.theme().mono_font_family.clone(), mono_size, 0.6);
        // Average proportional glyph is narrower than "0"; ch is a safe upper bound.
        let sans = width_of(cx.theme().font_family.clone(), size, 0.55) * 0.92;
        Self {
            show_types: jnana_ui::AppPrefs::global(cx).is_show_column_types(),
            mono,
            sans,
            padding: rems(1.25).to_pixels(rem),
            min_width: rems(4.).to_pixels(rem),
            number_min_width: rems(3.).to_pixels(rem),
            header_icons: rems(3.25).to_pixels(rem),
            mark: rems(1.).to_pixels(rem),
        }
    }
}
