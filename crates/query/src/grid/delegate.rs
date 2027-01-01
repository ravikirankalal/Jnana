//! The grid as the table's delegate: its column list, the empty state, the
//! header of a query tab, every cell (values, NULL, open and committed
//! changes, find hits, the cell being typed into) and every row (stripes,
//! picked, marked, grouped).
//!
//! Not here: a table tab's marked header and the column menu (`header`), the
//! rows and columns the delegate reads ([`super::rows`], [`super::columns`]),
//! the edit state its cells show (`edits`).

use super::*;
use gpui_kit::component::checkbox::Checkbox;
use jnana_ui::system::{AgentMark, EditLook, IconButton, MarkKind, SavedMark, StateMark};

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
        // A followed row that isn't there: the way back.
        let state = match (&self.empty_note, self.way_back()) {
            (Some(EmptyNote::NoRow { back, .. }), Some(follow)) => {
                state.action("empty-back", format!("Back to {back}"), move |_, window, cx| follow(FollowEvent::Back, window, cx))
            }
            _ => state,
        };
        v_flex().size_full().items_center().justify_center().child(state).into_any_element()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        if col_ix == 0 {
            let width = if self.is_editing() { self.row_number_width + self.clock_width } else { self.row_number_width };
            return Column::new(ROW_NUMBER_KEY, "#")
                .width(width)
                .text_right()
                .fixed_left()
                .resizable(false)
                .movable(false)
                .selectable(false);
        }
        if col_ix == 1 && self.is_editing() {
            return Column::new(PICK_KEY, "").width(self.check_width).fixed_left().resizable(false).movable(false).selectable(false);
        }
        let Some(c) = self.data_col(col_ix) else { return Column::new("", "") };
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

    fn perform_sort(&mut self, col_ix: usize, sort: ColumnSort, _: &mut Window, cx: &mut Context<TableState<Self>>) {
        let Some(c) = self.data_col(col_ix) else { return };
        self.choose_sort(c, sort, cx);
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
        if col_ix == 1 && self.is_editing() {
            return div()
                .id("pick-all")
                .test_support()
                .w_full()
                .flex()
                .justify_center()
                .child(Checkbox::new("pick-all-box").checked(self.all_ticked()).accessibility_label("Select all shown rows").on_click(cx.listener(
                    |table, on: &bool, _, cx| {
                        table.delegate_mut().tick_all(*on);
                        cx.notify();
                    },
                )))
                .into_any_element();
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
        let Some(c) = self.data_col(col_ix) else { return div().into_any_element() };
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
                .text_color(theme.link)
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
        // ⇧F10 on the header (a mark of it focused) opens its menu; the
        // selected cell's column records its place for the cell's.
        let at = jnana_ui::ItemAnchor::default();
        let column = (self.key_col.clone(), self.key_cell.and_then(|(_, col)| self.data_col(col)) == Some(c));
        let words = div()
            .id(("column-name", c))
            .test_support()
            .min_w_0()
            .text_size(rems(COMPACT_TEXT))
            .font_weight(FontWeight::SEMIBOLD)
            .when(sorted.is_some(), |this| this.text_color(theme.link))
            .truncate()
            .child(SharedString::from(col.name.clone()));
        // The sort and pin marks sit on the name's inner side, so a
        // right-aligned name stays on its values' right edge.
        let name = h_flex().gap_1().min_w_0().flex_1().map(|this| match col.kind.right_aligned() {
            true => this.justify_end().children(sort_icon).children(pin_button).child(words),
            false => this.child(words).children(sort_icon).children(pin_button),
        });
        let title = v_flex()
            .id(("sort-header", c))
            .test_support()
            .group(group)
            .role(gpui_kit::Role::Button)
            .aria_label(label)
            .w_full()
            .min_w_0()
            .when(col.kind.right_aligned(), |this| this.items_end())
            .on_action({
                let at = at.clone();
                move |_: &jnana_ui::actions::OpenContextMenu, window, cx| {
                    at.open_menu(window, cx);
                }
            })
            .on_click(cx.listener(move |table, _, window, cx| {
                let handled = table.delegate().request(GridRequest::CycleSort(c), window, cx);
                if !handled {
                    table.delegate_mut().cycle_sort_in(c, cx);
                }
                cx.notify();
            }))
            .when(live && !show_types, |this| this.tooltip(move |window, cx| Tooltip::new(type_tip.clone()).build(window, cx)))
            ;
        column.0.mark(at.mark(title, true), column.1)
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

    fn render_td(&mut self, row_ix: usize, col_ix: usize, window: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        #[cfg(test)]
        count(1);
        // Only what a cell is drawn with: the theme itself is many KB, and
        // this runs for every cell.
        let (mono, muted, warning, danger, success) = {
            let theme = cx.theme();
            (theme.mono_font_family.clone(), theme.muted_foreground, theme.warning, theme.danger, theme.success)
        };
        let data_row = self.order.get(row_ix).copied();
        // The cell's own padding, for layers that fill the whole cell.
        let pad = self.row_size().table_cell_padding();
        let row_mark = data_row.and_then(|r| self.row_mark(r));
        if col_ix == 0 {
            // A still clock while a change of the row is on its way.
            let on_its_way = data_row.is_some_and(|r| self.row_marks(r).any(|m| m.look == EditLook::OnItsWay))
                || row_mark.is_some_and(|m| m.delete == Some(RowState::OnItsWay) || m.insert == Some(RowState::OnItsWay));
            let shown = row_ix + 1;
            let number = match data_row {
                Some(r) if self.is_gone(r) => SavedMark::deleted(SharedString::from(format!("saved-number-{r}")), shown).into_any_element(),
                // To be deleted: a red minus in the number's place.
                Some(_) if row_mark.is_some_and(|m| m.delete.is_some()) => div().text_color(danger).child("\u{2212}").into_any_element(),
                Some(r) if self.is_new(r) => {
                    let ran = row_mark.is_some_and(|m| m.insert == Some(RowState::Ran));
                    div().text_color(if ran { success } else { muted }).child("+").into_any_element()
                }
                Some(r) if self.is_editing() && self.is_added(r) => SavedMark::added(SharedString::from(format!("saved-number-{r}")), shown).into_any_element(),
                _ => SharedString::from(shown.to_string()).into_any_element(),
            };
            // Who changed it, when an agent did (the clock takes its place
            // while the change is on its way: there is room for one).
            let agent = data_row.filter(|_| !on_its_way).and_then(|r| Some((r, self.agent_of(r)?.clone())));
            return h_flex()
                .w_full()
                .h_full()
                .items_center()
                .justify_end()
                .gap_1()
                .text_xs()
                .font_family(mono.clone())
                .text_color(muted)
                .when(on_its_way, |this| this.child(StateMark::new(MarkKind::Filler).tight()))
                .children(agent.map(|(r, name)| AgentMark::new(SharedString::from(format!("agent-row-{r}")), name).xsmall()))
                .child(number)
                .into_any_element();
        }
        if col_ix == 1 && self.is_editing() {
            // A struck row's Undo stands where its checkbox was.
            if let (Some(r), Some(mark)) = (data_row, row_mark)
                && mark.delete.is_some()
                && !self.is_gone(r)
            {
                let label = match mark.delete_with {
                    0 => format!("Undo delete of row {}", row_ix + 1),
                    n => format!("Undo delete of row {} and {} more", row_ix + 1, jnana_db::fmt::count(n as u64)),
                };
                return div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(IconButton::new(SharedString::from(format!("undo-row-{r}")), AppIcon::Reset, label).on_click(cx.listener(move |table, _: &gpui_kit::ClickEvent, window, cx| {
                        table.delegate().request(GridRequest::UndoDelete { row: r }, window, cx);
                    })))
                    .into_any_element();
            }
            let Some(r) = data_row.filter(|r| self.can_tick(*r)) else { return div().into_any_element() };
            let picked = self.picked.contains(&r);
            return div()
                .id(SharedString::from(format!("pick-row-{r}")))
                .test_support()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Checkbox::new(("pick-box", r))
                        .checked(picked)
                        .accessibility_label(SharedString::from(format!("Select row {}", row_ix + 1)))
                        .on_click(cx.listener(move |table, _: &bool, window, cx| {
                            // Shift and Ctrl/⌘ clicks were the row's already.
                            let modifiers = window.modifiers();
                            if !modifiers.shift && !modifiers.secondary(cx) {
                                table.delegate_mut().toggle_tick(r);
                            }
                            cx.notify();
                        })),
                )
                .into_any_element();
        }
        let (Some(c), Some(r)) = (self.data_col(col_ix), data_row) else { return div().into_any_element() };
        let kind = self.columns[c].kind;
        // The cell being typed into (one typed into in the panel stays as it
        // is here).
        if self.editor.as_ref().is_some_and(|e| e.cell == (r, c) && !e.panel) {
            return self.render_open_cell(c, window, cx);
        }
        // The pointed and the selected cell alone may have a foreign key's
        // arrow; for every other cell this is one comparison. What fills the
        // cell then starts after it.
        let way = self.way_at(row_ix, col_ix);
        let left = if way.is_some() { rems(1.6).to_pixels(window.rem_size()) } else { pad.left };
        // What the cell shows: a typed value over the row's.
        let mark = self.mark(r, c);
        let value = match mark.and_then(|m| m.typed.as_ref()) {
            Some(typed) => typed.as_deref(),
            None => self.cell(r, c),
        };
        let text: Option<SharedString> = value.map(|v| match display_text(v, DISPLAY_CHARS) {
            Some(short) => short.into(),
            None => SharedString::from(v.to_string()),
        });
        let struck = self.is_gone(r) || row_mark.is_some_and(|m| m.delete.is_some());
        let new_look = row_mark.and_then(|m| m.insert).filter(|_| self.is_given(r, c)).and_then(|state| match state {
            RowState::Ran => None,
            RowState::OnItsWay => Some(EditLook::OnItsWay),
            RowState::NotRun | RowState::Unknown => Some(EditLook::NotRun),
            RowState::Refused => Some(EditLook::Refused),
        });
        // A new row's value its column can't take, before anything is sent.
        let unfit = self.is_new(r)
            && row_mark.is_none_or(|m| matches!(m.insert, None | Some(RowState::NotRun | RowState::Unknown)))
            && self.is_given(r, c)
            && self.misfit(c, self.cell(r, c)).is_some();
        // A deleted row's values are struck, whatever was open over them.
        let look = match (struck, unfit) {
            (true, _) => Some(EditLook::DeleteKept),
            (false, true) => Some(EditLook::Refused),
            (false, false) => mark.map(|m| m.look).or(new_look),
        };
        let find = self.find.as_ref();
        let hit = find.is_some_and(|f| f.is_hit(r, c));
        let current = hit && find.and_then(|f| f.current()) == Some((r, c));
        // A committed change: its tick beside the value.
        if look.is_none() && !hit && self.is_committed(r, c) {
            let value = match text {
                Some(text) => div().child(text),
                None => div().italic().text_color(muted).child("NULL"),
            };
            let tick = SavedMark::cell(SharedString::from(format!("saved-cell-{r}-{c}")), value);
            let tick = if self.right_aligned(kind) { tick.numeric() } else { tick };
            // A value an agent committed keeps its bar (board `saved-rows`).
            let by_agent = self.agent_of_cell(r, c).is_some().then(|| agent_bar(cx));
            let cell = div()
                .absolute()
                .inset_0()
                .when(self.mono(kind), |this| this.font_family(mono.clone()).text_size(rems(COMPACT_TEXT)))
                .child(tick)
                .children(by_agent)
                .into_any_element();
            return match way {
                Some(way) => self.render_way(cell, row_ix, col_ix, way, cx),
                None => cell,
            };
        }
        // Changes and find matches fill the whole cell: the content then lies
        // over its padding instead of sitting inside it.
        let tint = hit.then(|| warning.opacity(if current { 0.5 } else { 0.24 }));
        let cell = h_flex()
            .min_w_0()
            .overflow_hidden()
            .items_center()
            .map(|this| match tint.is_some() || look.is_some() {
                true => this.absolute().inset_0().pl(left).pr(pad.right),
                false => this.w_full().h_full(),
            })
            .when_some(tint, |this, tint| this.bg(tint))
            .children(look.and_then(|l| l.wash(cx)))
            .when(self.right_aligned(kind), |this| this.justify_end())
            .when(self.mono(kind), |this| this.font_family(mono.clone()).text_size(rems(COMPACT_TEXT)))
            .when_some(look.and_then(|l| l.ink(cx)), |this, ink| this.text_color(ink))
            .when(look.is_some_and(EditLook::struck), |this| this.line_through());
        // A cut cell offers the rest: a button at its end, and in a grid not
        // being edited a double click (a grouped row opens its rows).
        let cut = self.paneled && look.is_none() && value.is_some_and(|v| self.is_cut(c, v));
        let cell = match text {
            None => cell.italic().text_color(muted).child(self.no_value(r, c)).into_any_element(),
            Some(text) if !cut => cell.child(div().truncate().child(text)).into_any_element(),
            Some(text) => {
                let group = SharedString::from(format!("cut-{r}-{c}"));
                // Out of the Tab order: a screenful of cut cells would hold
                // Tab in the grid (⇧↵ is the keyboard's way).
                let shown = IconButton::new(SharedString::from(format!("whole-{r}-{c}")), AppIcon::Maximize, "Show whole value").keep_focus_in_place();
                let shown = if self.key_cell == Some((row_ix, col_ix)) { shown } else { shown.reveal_on_hover(group.clone()) };
                let opens = !self.is_editing() && self.marks.as_ref().is_none_or(|m| m.group.is_none());
                cell.group(group)
                    .when(opens, |this| {
                        this.on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|table, e: &MouseDownEvent, window, cx| {
                                if e.click_count == 2 {
                                    Self::open_whole(table, window, cx);
                                }
                            }),
                        )
                    })
                    .child(div().flex_1().min_w_0().truncate().child(text))
                    .child(shown.on_click(cx.listener(move |table, _: &gpui_kit::ClickEvent, window, cx| {
                        cx.stop_propagation();
                        table.set_selected_cell(row_ix, col_ix, cx);
                        Self::open_whole(table, window, cx);
                    })))
                    .into_any_element()
            }
        };
        match way {
            Some(way) => self.render_way(cell, row_ix, col_ix, way, cx),
            None => cell,
        }
    }

    /// Picked rows take the selection tint; a row with a refused or a
    /// committed change has a 2 px bar at its left edge. A left click reports
    /// its modifiers to the grid's own multi-row selection before the table
    /// handles it (in the capture phase, so no cell can stop it).
    fn render_tr(&mut self, row_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> Stateful<Div> {
        #[cfg(test)]
        count(0);
        let theme = cx.theme();
        let picked = self.is_picked(row_ix);
        let data_row = self.order.get(row_ix).copied();
        let tint = match data_row {
            _ if picked => Some(theme.table_active),
            Some(r) if self.marked.contains(&r) => Some(Tone::Agent.tint(cx)),
            // The table's own stripes would also fill the space under the
            // last row; the grid stripes its rows here instead.
            _ if row_ix % 2 == 1 => Some(theme.table_even),
            _ => None,
        };
        // A row the agent marked keeps its 2 px Agent bar (who marked it),
        // also while picked.
        let marked = data_row.is_some_and(|r| self.marked.contains(&r));
        let row_mark = data_row.and_then(|r| self.row_mark(r));
        let refused = data_row.is_some_and(|r| self.row_marks(r).any(|m| m.look == EditLook::Refused))
            || row_mark.is_some_and(|m| m.delete == Some(RowState::Refused) || m.insert == Some(RowState::Refused));
        // The row carries a delete's or an insert's tint; its cells don't.
        let wash = row_mark.and_then(|m| match (m.delete, m.insert) {
            (Some(RowState::Ran), _) => EditLook::Deleted.wash(cx),
            (None, Some(RowState::Ran)) => EditLook::Inserted.wash(cx),
            _ => None,
        });
        let committed = data_row.filter(|r| self.has_committed(*r));
        let bar = if refused {
            Some(div().absolute().left_0().top_0().bottom_0().w(px(2.)).bg(theme.danger).into_any_element())
        } else if let Some(r) = committed {
            Some(SavedMark::bar(SharedString::from(format!("saved-bar-{r}"))).into_any_element())
        } else {
            marked.then(|| agent_bar(cx).into_any_element())
        };
        // A grouped view: double-clicking a group shows its rows (Q22-4).
        let group = self.marks.as_ref().and_then(|m| m.group).zip(data_row);
        let compact = self.row_size() == COMPACT_ROW;
        // The selected cell's row records its place, for its menu.
        let (anchor, current) = (self.key_row.clone(), self.key_cell.is_some_and(|(row, _)| row == row_ix));
        let line = div()
            .id(("row", row_ix))
            // The kit's custom size sets no text size of its own.
            .when(compact, |this| this.text_xs())
            .when_some(group, |this, (c, r)| {
                this.on_click(cx.listener(move |table, e: &gpui_kit::ClickEvent, window, cx| {
                    if e.click_count() != 2 {
                        return;
                    }
                    let value = table.delegate().cell(r, c).map(str::to_string);
                    // A marker is no value to filter the group's rows by.
                    if crate::formats::unshown(&table.delegate().columns[c], value.as_deref()) {
                        return;
                    }
                    table.delegate().request(GridRequest::OpenGroup { column: c, value }, window, cx);
                }))
            })
            // A layer under the cells, not the row's background: the table
            // paints its stripe over a row background after this returns.
            .when_some(tint, |this, tint| this.relative().child(div().absolute().inset_0().bg(tint)))
            .when_some(wash, |this, wash| this.relative().child(wash))
            .when_some(bar, |this, bar| this.relative().child(bar))
            .capture_any_mouse_down(cx.listener(move |table, e: &MouseDownEvent, _, cx| {
                if e.button != MouseButton::Left || row_ix >= table.delegate().row_count() {
                    return;
                }
                let toggle = e.modifiers.secondary(cx);
                table.delegate_mut().click_row(row_ix, e.modifiers.shift, toggle);
                cx.notify();
            }));
        anchor.mark(line, current)
    }

    fn cell_label(&self, row_ix: usize, col_ix: usize, _: &App) -> Option<SharedString> {
        if col_ix == 0 {
            let number = format!("Row {}", row_ix + 1);
            let said = self.data_row(row_ix).and_then(|r| match self.row_mark(r).unwrap_or_default() {
                _ if self.is_gone(r) => Some("deleted"),
                RowMark { delete: Some(RowState::Ran), .. } => Some("deleted, not committed"),
                RowMark { delete: Some(RowState::OnItsWay), .. } => Some("delete on its way"),
                RowMark { delete: Some(RowState::NotRun | RowState::Refused), .. } => Some("delete not run"),
                RowMark { delete: Some(RowState::Unknown), .. } => Some("delete may or may not have committed"),
                RowMark { insert: Some(RowState::Unknown), .. } => Some("new, may or may not have committed"),
                RowMark { insert: Some(RowState::Ran), .. } => Some("new, not committed"),
                _ if self.is_new(r) => Some("new, not run"),
                _ => None,
            });
            let number = match said {
                Some(said) => format!("{number}, {said}"),
                None => number,
            };
            return Some(match self.data_row(row_ix).and_then(|r| self.agent_of(r)) {
                Some(agent) => format!("{number}, by {agent}").into(),
                None => number.into(),
            });
        }
        if col_ix == 1 && self.is_editing() {
            let struck = self.data_row(row_ix).is_some_and(|r| !self.is_gone(r) && self.row_mark(r).is_some_and(|m| m.delete.is_some()));
            return Some(if struck { "Undo delete".into() } else { "Select".into() });
        }
        match self.data_col(col_ix) {
            None => None,
            Some(c) => {
                let value = self.shown_value(row_ix, c);
                let words: SharedString = match value.as_deref() {
                    None => self.data_row(row_ix).map_or("NULL", |r| self.no_value(r, c)).into(),
                    Some("") => "Empty".into(),
                    Some(v) => display_text(v, DISPLAY_CHARS).unwrap_or_else(|| v.to_string()).into(),
                };
                let state = self.data_row(row_ix).and_then(|r| match self.mark(r, c) {
                    Some(mark) => Some(match mark.look {
                        EditLook::OnItsWay => "on its way",
                        EditLook::NotRun if mark.unknown => "may or may not have committed",
                        EditLook::NotRun => "not run",
                        // A value the column can't take was never sent.
                        EditLook::Refused if mark.typed.as_ref().is_some_and(|v| self.misfit(c, v.as_deref()).is_some()) => "can’t be sent",
                        EditLook::Refused => "refused",
                        _ => "not committed",
                    }),
                    None => self.is_committed(r, c).then_some("committed"),
                });
                Some(match state {
                    Some(state) => format!("{words}, {state}").into(),
                    None => words,
                })
            }
        }
    }

    fn cell_text(&self, row_ix: usize, col_ix: usize, _: &App) -> String {
        self.data_col(col_ix).and_then(|c| self.shown_value(row_ix, c)).map(|v| jnana_db::stand_in_words(&v).to_string()).unwrap_or_default()
    }

    fn visible_rows_changed(&mut self, range: Range<usize>, _: &mut Window, _: &mut Context<TableState<Self>>) {
        // A row scrolled out of sight has no place to open a menu at.
        if self.key_cell.is_some_and(|(row, _)| !range.contains(&row)) {
            self.key_row.clear();
        }
    }

    fn visible_columns_changed(&mut self, range: Range<usize>, _: &mut Window, _: &mut Context<TableState<Self>>) {
        if self.key_cell.is_some_and(|(_, col)| !range.contains(&col)) {
            self.key_col.clear();
        }
    }
}
