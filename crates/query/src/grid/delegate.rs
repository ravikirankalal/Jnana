//! The grid as the table's delegate: its column list, the empty state, the
//! header of a query tab, every cell (values, NULL, edits, find hits, the
//! cell being typed into) and every row (stripes, picked, deleted, marked,
//! grouped).
//!
//! Not here: a table tab's marked header and the column menu (`header`), the
//! rows and columns the delegate reads ([`super::rows`], [`super::columns`]),
//! the edit state its cells show (`editing`).

use super::*;
use gpui_kit::component::Disableable as _;
use gpui_kit::component::input::{IndentInline, OutdentInline};

#[cfg(test)]
thread_local! {
    static PARTS: std::cell::Cell<[usize; 3]> = const { std::cell::Cell::new([0; 3]) };
}

/// Rows, cells and column headers built by grids on this test's thread, the
/// table's own extra builds of a row to measure it included.
#[cfg(test)]
pub(crate) fn drawn_parts() -> [usize; 3] {
    PARTS.with(std::cell::Cell::get)
}

#[cfg(test)]
fn count(part: usize) {
    PARTS.with(|p| {
        let mut parts = p.get();
        parts[part] += 1;
        p.set(parts);
    });
}

impl TableDelegate for ResultsGrid {
    fn columns_count(&self, _: &App) -> usize {
        self.view.len() + self.lead()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.table_rows()
    }

    /// No rows: what happened, in a title and one line (canvas "Empty
    /// results say what happened"); filters offer Clear filters.
    fn render_empty(&mut self, _: &mut Window, _cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        // A host that says it itself and mounts the grid for its header
        // alone ([`ResultsGrid::set_empty_state`]): the body is one header
        // tall there, so an icon and a title laid out in it land inside the
        // header band, which is where the user found the table icon (phase
        // 24). `empty_text` still answers; only the drawing stops.
        if !self.empty_state_shown() {
            return div().into_any_element();
        }
        let text = self.empty_text();
        let icon = if text.clear_filters { AppIcon::Filter } else { AppIcon::Table };
        let handler = self.on_request.clone();
        let state = EmptyState::new("grid-empty", icon, text.title).description(text.line);
        let state = match handler {
            Some(handler) if text.clear_filters => state.action("empty-clear-filters", "Clear filters", move |_, window, cx| handler(GridRequest::ClearFilters, window, cx)),
            _ => state,
        };
        v_flex().size_full().items_center().justify_center().child(state).into_any_element()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        if col_ix == 0 {
            return Column::new(ROW_NUMBER_KEY, "#")
                .width(self.row_number_width)
                .text_right()
                .fixed_left()
                .resizable(false)
                .movable(false)
                .selectable(false);
        }
        let Some(c) = self.data_col(col_ix) else {
            // Edit mode's checkboxes: 32 px, as the board's column.
            return Column::new(CHECK_KEY, "")
                .width(self.check_width)
                .fixed_left()
                .resizable(false)
                .movable(false)
                .selectable(false);
        };
        let col = &self.columns[c];
        // No `.sort(..)`: the table would draw its sort control on every
        // column. The header draws its own (see `render_th`), shown on the
        // sorted column and on hover.
        Column::new(SharedString::from(format!("c{c}")), SharedString::from(col.name.clone()))
            .width(self.widths[c])
            // A table tab's headers drag to move (Q22-4).
            .movable(self.marks.is_some())
            // Pinned columns follow the leading columns, so they are the
            // leading fixed columns the table needs; it draws the edge after them.
            .when(self.is_pinned(c), |c| c.fixed_left())
            .when(self.right_aligned(col.kind), |c| c.text_right())
    }

    /// A header dragged in a table tab (the table moves its own column
    /// layout, widths included; within the pinned or unpinned columns
    /// only): the view and the moved order follow.
    fn move_column(&mut self, col_ix: usize, to_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) {
        let lead = self.lead();
        let (Some(from), Some(to)) = (col_ix.checked_sub(lead), to_ix.checked_sub(lead)) else { return };
        if from >= self.view.len() || to >= self.view.len() {
            return;
        }
        let c = self.view[from];
        let mut view = self.view.clone();
        view.remove(from);
        view.insert(to, c);
        if self.is_pinned(c) {
            self.pinned = view.iter().copied().filter(|x| self.pinned.contains(x)).collect();
            self.remember_pins(cx);
        } else {
            // In the full order, right after the shown column now before it.
            let mut order = self.moved.clone().unwrap_or_else(|| (0..self.columns.len()).collect());
            order.retain(|x| *x != c);
            let at = match to.checked_sub(1).map(|p| view[p]).filter(|p| !self.is_pinned(*p)) {
                Some(before) => order.iter().position(|x| *x == before).map_or(0, |i| i + 1),
                None => order.iter().position(|x| view[to..].contains(x)).unwrap_or(0),
            };
            order.insert(at, c);
            self.moved = Some(order);
            if self.moved.as_ref().is_some_and(|m| m.iter().copied().eq(0..self.columns.len())) {
                self.moved = None;
            }
        }
        self.view = view;
        self.refresh_find();
    }

    fn perform_sort(&mut self, col_ix: usize, sort: ColumnSort, _: &mut Window, _: &mut Context<TableState<Self>>) {
        let Some(c) = self.data_col(col_ix) else { return };
        self.sort = (sort != ColumnSort::Default).then_some((c, sort));
        self.apply_sort(c, sort);
        self.refresh_find();
    }

    fn fit_column(&mut self, col_ix: usize, window: &mut Window, cx: &mut Context<TableState<Self>>) -> Option<Pixels> {
        let c = self.data_col(col_ix)?;
        let metrics = Metrics::new(window, cx);
        let rows = self.row_count().min(FIT_MAX_ROWS);
        let name = header_name_width(&self.columns[c].name, window, cx);
        Some(whole_pixels(self.content_width(c, rows, DISPLAY_CHARS, name, &metrics), window))
    }

    fn render_th(&mut self, col_ix: usize, window: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        #[cfg(test)]
        count(2);
        if self.marks.is_some()
            && let Some(c) = self.data_col(col_ix)
        {
            return self.render_marked_th(c, window, cx);
        }
        let theme = cx.theme();
        if col_ix == 0 {
            return div()
                .w_full()
                .text_right()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("#")
                .into_any_element();
        }
        let Some(c) = self.data_col(col_ix) else {
            let all = self.all_deleted();
            return h_flex()
                .w_full()
                .h_full()
                .items_center()
                .justify_center()
                .child(
                    Checkbox::new("delete-all-rows")
                        .accessibility_label("Mark all rows for deletion")
                        .checked(all)
                        .on_click(cx.listener(move |table, checked: &bool, _, cx| {
                            table.delegate_mut().set_all_deleted(*checked);
                            cx.notify();
                        })),
                )
                .into_any_element();
        };
        let col = &self.columns[c];
        let sorted = self.sort_of(c);
        let pinned = self.is_pinned(c);
        let group = SharedString::from(format!("th-{c}"));
        let mut label = match sorted {
            Some(false) => format!("{}, sorted ascending", col.name),
            Some(true) => format!("{}, sorted descending", col.name),
            None => format!("Sort by {}", col.name),
        };
        if pinned {
            label.push_str(", pinned");
        }
        let type_name = SharedString::from(col.type_name.to_ascii_lowercase());
        let show_types = jnana_ui::AppPrefs::global(cx).is_show_column_types();
        // The type is always in the accessible name; on screen only when the
        // preference asks for it, else in the header's tooltip.
        label.push_str(&format!(", {type_name}"));
        let type_tip = type_name.clone();
        // The sorted column's name and its one arrow take the accent, as on
        // the board; other columns show nothing until the ⌄ on hover.
        let sort_icon = sorted.map(|desc| {
            div()
                .flex_none()
                .text_color(theme.primary)
                .child(Icon::new(if desc { IconName::ArrowDown } else { IconName::ArrowUp }).xsmall())
        });
        // Shown on a pinned column only: click to unpin (Pin column is in the
        // column and cell menus).
        let pin_tip = "Unpin column";
        let live = self.live;
        let pin_button = pinned.then(|| {
            let mark = div().flex_none().text_color(theme.muted_foreground).child(Icon::new(AppIcon::Pin).xsmall());
            if !live {
                return mark.into_any_element();
            }
            mark.id(("pin-column", c))
                .role(gpui_kit::Role::Button)
                .aria_label(SharedString::from(format!("{pin_tip} {}", col.name)))
                .hover(|s| s.text_color(theme.foreground))
                .tooltip(move |window, cx| Tooltip::new(pin_tip).build(window, cx))
                .on_click(cx.listener(move |table, _, _, cx| {
                    cx.stop_propagation();
                    Self::change_pins(table, cx, |grid| grid.toggle_pin(c));
                }))
                .into_any_element()
        });
        let table = cx.entity().downgrade();
        let hidden = self.hidden.len();
        let name_text = col.name.clone();
        // The ⌄ menu: shown over the end of the name's row while the header
        // is hovered, so it takes no room of the column's.
        let (head, hovered) = (theme.table_head, group.clone());
        // It reaches into the cell's pad, so the middle of the narrowest
        // header still sorts.
        let pad = self.row_size().table_cell_padding();
        let menu_button = self.live.then(|| {
            let menu_table = table.clone();
            let menu_name = name_text.clone();
            let held = self.menu_focus.clone();
            div()
                .absolute()
                .top_0()
                .right(-pad.right)
                .group_hover(hovered, move |this| this.bg(head))
                // The header sorts on click; the menu button must not.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    jnana_ui::IconButton::new(format!("column-menu-{c}"), AppIcon::Expanded, format!("Column menu for {}", col.name))
                        .reveal_on_hover(group.clone())
                        .dropdown_menu(move |menu, _, cx| {
                            *held.borrow_mut() = Some(menu.focus_handle(cx));
                            Self::column_menu(menu, menu_table.clone(), c, menu_name.clone(), hidden, pinned, cx)
                        }),
                )
        });
        let held = self.menu_focus.clone();
        let words = div()
            .id(("column-name", c))
            .test_support()
            .min_w_0()
            .text_size(rems(COMPACT_TEXT))
            .font_weight(FontWeight::SEMIBOLD)
            .when(sorted.is_some(), |this| this.text_color(theme.primary))
            .truncate()
            .child(SharedString::from(col.name.clone()));
        // The sort and pin marks sit on the name's inner side, so a
        // right-aligned name stays on its values' right edge.
        let name = h_flex().gap_1().min_w_0().flex_1().map(|this| match col.kind.right_aligned() {
            true => this.justify_end().children(sort_icon).children(pin_button).child(words),
            false => this.child(words).children(sort_icon).children(pin_button),
        });
        v_flex()
            .id(("sort-header", c))
            .test_support()
            .group(group)
            .role(gpui_kit::Role::Button)
            .aria_label(label)
            .w_full()
            .min_w_0()
            .when(col.kind.right_aligned(), |this| this.items_end())
            .on_click(cx.listener(move |table, _, window, cx| {
                let handled = table.delegate().request(GridRequest::CycleSort(c), window, cx);
                if !handled {
                    table.delegate_mut().cycle_sort(c);
                }
                cx.notify();
            }))
            .when(live && !show_types, |this| this.tooltip(move |window, cx| Tooltip::new(type_tip.clone()).build(window, cx)))
            // Kept while plain too: a right-click must open it the first time.
            .context_menu(move |menu, _, cx| {
                *held.borrow_mut() = Some(menu.focus_handle(cx));
                Self::column_menu(menu, table.clone(), c, name_text.clone(), hidden, pinned, cx)
            })
            .child(h_flex().relative().w_full().min_w_0().child(name).children(menu_button))
            .map(|this| {
                if show_types {
                    this.child(
                        div()
                            .id(("column-type", c))
                            .test_support()
                            .text_xs()
                            .font_family(theme.mono_font_family.clone())
                            .text_color(theme.muted_foreground)
                            .truncate()
                            .child(type_name),
                    )
                } else {
                    this
                }
            })
            .into_any_element()
    }

    fn render_td(&mut self, row_ix: usize, col_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        #[cfg(test)]
        count(1);
        // Only what a cell is drawn with: the theme itself is many KB, and
        // this runs for every cell.
        let (mono, face, muted, success, primary, warning) = {
            let theme = cx.theme();
            (theme.mono_font_family.clone(), theme.font_family.clone(), theme.muted_foreground, theme.success, theme.primary, theme.warning)
        };
        let data_row = self.order.get(row_ix).copied();
        let new_ix = row_ix.checked_sub(self.order.len());
        // The cell's own padding, for layers that fill the whole cell.
        let pad = self.row_size().table_cell_padding();
        if col_ix == 0 {
            return h_flex()
                .w_full()
                .h_full()
                .items_center()
                .justify_end()
                .text_xs()
                .font_family(mono.clone())
                .map(|this| match data_row {
                    Some(_) => this.text_color(muted).child(SharedString::from((row_ix + 1).to_string())),
                    None => this.text_color(success).child("+"),
                })
                .into_any_element();
        }
        let Some(c) = self.data_col(col_ix) else {
            // Edit mode's checkbox: marks a fetched row for deletion.
            let Some(r) = data_row else { return div().into_any_element() };
            let deleted = self.edit.as_ref().is_some_and(|s| s.is_deleted(r));
            return h_flex()
                .w_full()
                .h_full()
                .items_center()
                .justify_center()
                .child(
                    Checkbox::new(("delete-row", r))
                        .accessibility_label(SharedString::from(format!("Mark row {} for deletion", row_ix + 1)))
                        .checked(deleted)
                        .disabled(self.is_locked(r))
                        .on_click(cx.listener(move |table, checked: &bool, _, cx| {
                            if let Some(session) = table.delegate_mut().edit.as_mut() {
                                session.set_deleted(r, *checked);
                            }
                            // Ticked or cleared here, the mark is the user's.
                            table.delegate_mut().agent.deletes.remove(&r);
                            table.delegate_mut().revision += 1;
                            cx.notify();
                        })),
                )
                .into_any_element();
        };
        let kind = self.columns[c].kind;
        let session = self.edit.as_ref();
        let deleted = data_row.is_some_and(|r| session.is_some_and(|s| s.is_deleted(r)));
        // The cell being typed into.
        if let Some(editor) = &self.editor {
            let here = match editor.cell {
                EditCell::Fetched(r, ec) => Some(r) == data_row && ec == c,
                EditCell::New(ix, ec) => Some(ix) == new_ix && ec == c,
            };
            if here {
                let input = editor.input.clone();
                // A 24 px field with a 1 px accent border over the whole cell;
                // Esc is caught before the field so it never keeps the text.
                return h_flex()
                    .absolute()
                    .inset_0()
                    .items_center()
                    .px(rems(0.1333))
                    // Tab and Shift-Tab are the grid's while a cell is typed
                    // into: ahead of the field and of Root's focus moves.
                    .capture_action(cx.listener(|table, _: &IndentInline, window, cx| {
                        cx.stop_propagation();
                        Self::tab_from_cell(table, false, window, cx);
                    }))
                    .capture_action(cx.listener(|table, _: &OutdentInline, window, cx| {
                        cx.stop_propagation();
                        Self::tab_from_cell(table, true, window, cx);
                    }))
                    .capture_key_down(cx.listener(|table, e: &KeyDownEvent, window, cx| {
                        if e.keystroke.key == "escape" {
                            cx.stop_propagation();
                            table.delegate_mut().cancel_edit();
                            table.focus_handle(cx).focus(window, cx);
                            cx.notify();
                        }
                    }))
                    .child(
                        Input::new(&input)
                            .xsmall()
                            .w_full()
                            // Inside a compact row, under its hairline.
                            .h(rems(if self.row_size() == COMPACT_ROW { 4. / 3. } else { 1.6 }))
                            .border_color(primary)
                            .aria_label(SharedString::from(format!("Edit {}", self.columns[c].name)))
                            .when(self.right_aligned(kind), |i| i.text_right())
                            .font_family(mono.clone()),
                    )
                    .into_any_element();
            }
        }
        // What the cell shows: an edit, the fetched value, or a new row's default.
        enum Shown<'a> {
            Value(Option<&'a str>),
            Default,
        }
        let mut edited = false;
        let shown = match (data_row, new_ix) {
            (Some(r), _) => match session.and_then(|s| s.edited(r, c)) {
                Some(v) => {
                    edited = true;
                    Shown::Value(v.as_deref())
                }
                None => Shown::Value(self.cell(r, c)),
            },
            (None, Some(ix)) => match session.and_then(|s| s.new_value(ix, c)) {
                Some(v) => Shown::Value(v.as_deref()),
                None => Shown::Default,
            },
            (None, None) => Shown::Value(None),
        };
        let find = self.find.as_ref();
        let hit = data_row.is_some_and(|r| find.is_some_and(|f| f.is_hit(r, c)));
        let current = hit && data_row.is_some_and(|r| find.and_then(|f| f.current()) == Some((r, c)));
        // Edits and find matches tint the whole cell: the content then fills
        // the cell (over its padding) instead of sitting inside it.
        // An agent's pending value (17l): the agent's tint and its 2 px bar,
        // on a row it added or marked for deletion too.
        let by_agent = match (data_row, new_ix) {
            (Some(r), _) => (edited && self.cell_owner(r, c).is_some()) || (deleted && self.delete_owner(r).is_some()),
            (None, Some(ix)) => session.and_then(|s| s.new_id(ix)).is_some_and(|id| self.new_owner(id, Some(c)).is_some()),
            (None, None) => false,
        };
        let tint = if hit {
            Some(warning.opacity(if current { 0.5 } else { 0.24 }))
        } else if by_agent {
            Some(Tone::Agent.tint(cx))
        } else if edited {
            Some(warning.opacity(0.16))
        } else {
            None
        };
        let agent_bar = by_agent.then(|| agent_bar(cx));
        let cell = h_flex()
            .min_w_0()
            .overflow_hidden()
            .items_center()
            .map(|this| match tint {
                Some(tint) => this.absolute().inset_0().pl(pad.left).pr(pad.right).bg(tint),
                None => this.w_full().h_full(),
            })
            .children(agent_bar)
            .when(self.right_aligned(kind), |this| this.justify_end())
            .when(self.mono(kind), |this| this.font_family(mono.clone()).text_size(rems(COMPACT_TEXT)))
            .when(deleted, |this| this.line_through().text_color(muted));
        match shown {
            Shown::Default => cell
                .italic()
                .font_family(face)
                .text_color(muted)
                .child("default")
                .into_any_element(),
            Shown::Value(None) => cell
                .italic()
                .text_color(muted)
                .child("NULL")
                .into_any_element(),
            Shown::Value(Some(v)) => {
                let text: SharedString = match display_text(v, DISPLAY_CHARS) {
                    Some(short) => short.into(),
                    None => SharedString::from(v.to_string()),
                };
                cell.child(div().truncate().child(text)).into_any_element()
            }
        }
    }

    /// Picked rows take the selection tint, deleted and new rows in edit
    /// mode theirs; a left click reports its modifiers to the grid's own
    /// multi-row selection before the table handles it (in the capture
    /// phase, so no cell can stop it).
    fn render_tr(&mut self, row_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> Stateful<Div> {
        #[cfg(test)]
        count(0);
        let theme = cx.theme();
        let picked = self.is_picked(row_ix);
        let data_row = self.order.get(row_ix).copied();
        let tint = match (data_row, &self.edit) {
            (Some(r), Some(s)) if s.is_deleted(r) => Some(theme.danger.opacity(0.13)),
            (None, Some(_)) => Some(theme.success.opacity(0.13)),
            _ if picked => Some(theme.table_active),
            (Some(r), _) if self.marked.contains(&r) => Some(Tone::Agent.tint(cx)),
            // The table's own stripes would also fill the space under the
            // last row; the grid stripes its rows here instead.
            _ if row_ix % 2 == 1 => Some(theme.table_even),
            _ => None,
        };
        // A row the agent marked keeps its 2 px Agent bar (who marked it),
        // also while picked.
        let marked = data_row.is_some_and(|r| self.marked.contains(&r));
        let bar = marked.then(|| agent_bar(cx));
        // A grouped view: double-clicking a group shows its rows (Q22-4).
        let group = self.marks.as_ref().and_then(|m| m.group).zip(data_row);
        let compact = self.row_size() == COMPACT_ROW;
        div()
            .id(("row", row_ix))
            // The kit's custom size sets no text size of its own.
            .when(compact, |this| this.text_xs())
            .when_some(group, |this, (c, r)| {
                this.on_click(cx.listener(move |table, e: &gpui_kit::ClickEvent, window, cx| {
                    if e.click_count() != 2 {
                        return;
                    }
                    let value = table.delegate().cell(r, c).map(str::to_string);
                    table.delegate().request(GridRequest::OpenGroup { column: c, value }, window, cx);
                }))
            })
            // A layer under the cells, not the row's background: the table
            // paints its stripe over a row background after this returns.
            .when_some(tint, |this, tint| this.relative().child(div().absolute().inset_0().bg(tint)))
            .when_some(bar, |this, bar| this.relative().child(bar))
            .capture_any_mouse_down(cx.listener(move |table, e: &MouseDownEvent, _, cx| {
                if e.button != MouseButton::Left || row_ix >= table.delegate().row_count() {
                    return;
                }
                let toggle = e.modifiers.secondary(cx);
                table.delegate_mut().click_row(row_ix, e.modifiers.shift, toggle);
                cx.notify();
            }))
    }

    fn cell_label(&self, row_ix: usize, col_ix: usize, _: &App) -> Option<SharedString> {
        if col_ix == 0 {
            return Some(if row_ix < self.order.len() { format!("Row {}", row_ix + 1) } else { "New row".into() }.into());
        }
        match self.data_col(col_ix) {
            None => None,
            Some(c) => Some(match self.value(row_ix, c) {
                None => "NULL".into(),
                Some("") => "Empty".into(),
                Some(v) => display_text(v, DISPLAY_CHARS).unwrap_or_else(|| v.to_string()).into(),
            }),
        }
    }

    fn cell_text(&self, row_ix: usize, col_ix: usize, _: &App) -> String {
        self.data_col(col_ix)
            .and_then(|c| self.value(row_ix, c))
            .unwrap_or_default()
            .to_string()
    }

    fn visible_rows_changed(&mut self, _: Range<usize>, _: &mut Window, _: &mut Context<TableState<Self>>) {}
}
