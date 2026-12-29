//! The grid's column headers and their menu: a table tab's marked header
//! (sort, pin, filter, group marks and the ⌄ menu), and the column menu
//! (sort, filter, group, hide, pin, copy name) opened from a header's ⌄ or
//! a right-click.
//!
//! Not here: a query tab's plain header (`delegate::render_th`), which
//! columns show and their widths ([`super::columns`]).

use super::*;

/// The column menu opened from a header's ⌄: the data column, where ⌄ is.
pub(super) struct HeaderMenu {
    pub(super) column: usize,
    pub(super) at: gpui_kit::Bounds<Pixels>,
    pub(super) menu: Entity<PopupMenu>,
    pub(super) _subscription: Subscription,
}

/// The pin item of the column and cell menus, by the column's state.
pub(crate) fn pin_label(pinned: bool) -> &'static str {
    if pinned { "Unpin column" } else { "Pin column" }
}

impl ResultsGrid {
    /// The column menu (header ⌄ and right-click): sort, filter, hide, pin,
    /// copy name. Pin goes through [`Self::change_pins`], as the cell menu's
    /// Pin column does, so the pin is remembered for the result's shape.
    pub(super) fn column_menu(
        menu: PopupMenu,
        table: WeakEntity<TableState<Self>>,
        c: usize,
        name: String,
        hidden: usize,
        pinned: bool,
        cx: &App,
    ) -> PopupMenu {
        // The grid's keys resolve the shortcuts shown (⌘⇧P for the pin).
        let menu = match table.upgrade() {
            Some(t) => menu.action_context(t.focus_handle(cx)),
            None => menu,
        };
        let request = |request: GridRequest| {
            let table = table.clone();
            move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                let Some(table) = table.upgrade() else { return };
                let handler = table.read(cx).delegate().on_request.clone();
                match handler {
                    Some(handler) => handler(request.clone(), window, cx),
                    // No handler: sort here, and there is no filter to add.
                    None => table.update(cx, |t, cx| {
                        if let GridRequest::Sort(c, desc) = request.clone() {
                            let grid = t.delegate_mut();
                            grid.sort = desc.map(|d| (c, if d { ColumnSort::Descending } else { ColumnSort::Ascending }));
                            grid.apply_sort(c, grid.sort.map_or(ColumnSort::Default, |s| s.1));
                            grid.refresh_find();
                            cx.notify();
                        }
                    }),
                }
            }
        };
        let hide = table.clone();
        let show = table.clone();
        // A table tab groups by a column (Q22-4): the count per value.
        let group = table.upgrade().and_then(|t| t.read(cx).delegate().marks.as_ref().map(|m| m.group));
        let filters = !table.upgrade().is_some_and(|t| t.read(cx).delegate().filterless);
        let mut menu = menu
            .item(PopupMenuItem::new("Sort ascending").on_click(request(GridRequest::Sort(c, Some(false)))))
            .item(PopupMenuItem::new("Sort descending").on_click(request(GridRequest::Sort(c, Some(true)))))
            .separator();
        if filters {
            menu = menu.item(PopupMenuItem::new("Filter…").on_click(request(GridRequest::Filter(c))));
        }
        if let Some(group) = group {
            menu = match group {
                Some(g) if g == c => menu.item(PopupMenuItem::new("Stop grouping").on_click(request(GridRequest::Group(None)))),
                _ => menu.item(PopupMenuItem::new(format!("Group by {name}")).on_click(request(GridRequest::Group(Some(c))))),
            };
        }
        let mut menu = menu
            .item(PopupMenuItem::new("Hide column").on_click(move |_, _, cx| {
                _ = hide.update(cx, |t, cx| Self::relayout(t, cx, |grid| grid.hide_column(c)));
            }));
        if hidden > 0 {
            menu = menu.item(PopupMenuItem::new(format!("Show hidden columns ({hidden})")).on_click(move |_, _, cx| {
                _ = show.update(cx, |t, cx| Self::relayout(t, cx, Self::show_all_columns));
            }));
        }
        let pin = table.clone();
        // The action shows TogglePinColumn's shortcut; the click pins this
        // header's column (the action pins the selected cell's).
        menu.item(PopupMenuItem::new(pin_label(pinned)).action(Box::new(TogglePinColumn)).on_click(move |_, _, cx| {
            _ = pin.update(cx, |t, cx| Self::change_pins(t, cx, |grid| grid.toggle_pin(c)));
        }))
            .separator()
            .item(PopupMenuItem::new("Copy name").on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(name.clone()));
            }))
    }

    /// A table tab's header for data column `c` as a still grid shows it: the
    /// active marks alone, at the places of [`Self::render_marked_th`], doing
    /// nothing (the still grid takes the press).
    pub(super) fn plain_header(&self, c: usize) -> jnana_ui::ColumnHeader {
        let col = &self.columns[c];
        let marks = self.marks.as_ref();
        let sort = match self.sort_of(c) {
            None => jnana_ui::SortMark::Off,
            Some(false) => jnana_ui::SortMark::Asc,
            Some(true) => jnana_ui::SortMark::Desc,
        };
        let condition = marks.and_then(|m| m.filters.iter().find(|(f, _)| *f == c)).map(|(_, text)| SharedString::from(text.clone()));
        let header = jnana_ui::ColumnHeader::new(format!("th-{c}-{}", col.name), col.name.clone(), col.type_name.to_ascii_lowercase());
        // A key's words stay while the grid scrolls.
        let header = match self.leads(c) {
            Some((target, said)) => header.points_to(target, said),
            None => header,
        };
        header
            .pin(self.is_pinned(c), |_, _| {})
            .sort(sort, |_, _| {})
            .filter(condition, |_, _| {})
            .grouped(marks.is_some_and(|m| m.group == Some(c)))
            .plain(true)
    }

    /// A table tab's header for data column `c` (DS22 part 2): the marks in
    /// their fixed cells, shown on hover; the name and type right-aligned;
    /// ⌄ opens the column menu under it; right-click opens it where clicked.
    pub(super) fn render_marked_th(&mut self, c: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> gpui_kit::AnyElement {
        let col = &self.columns[c];
        let marks = self.marks.clone().unwrap_or_default();
        let pinned = self.is_pinned(c);
        let sort = match self.sort_of(c) {
            None => jnana_ui::SortMark::Off,
            Some(false) => jnana_ui::SortMark::Asc,
            Some(true) => jnana_ui::SortMark::Desc,
        };
        let condition = marks.filters.iter().find(|(f, _)| *f == c).map(|(_, text)| SharedString::from(text.clone()));
        let grouped = marks.group == Some(c);
        let menu_open = self.menu_column == Some(c) || self.header_menu.as_ref().is_some_and(|m| m.column == c);
        let revealed = (self.live && self.hovered_header == Some(c)) || menu_open;
        let plain = !self.live && !menu_open;
        let held = self.menu_focus.clone();
        let table = cx.entity().downgrade();
        let hidden = self.hidden.len();
        let name = col.name.clone();
        // Types always show in table tabs, whatever the preference (PHASE22 #8).
        let type_name = col.type_name.to_ascii_lowercase();
        // The pad the kit gives every cell: the header draws its own.
        let pad = self.row_size().table_cell_padding();
        let (pin_t, sort_t, filter_t, menu_t, ctx_t) = (table.clone(), table.clone(), table.clone(), table.clone(), table.clone());
        let (menu_name, ctx_name) = (name.clone(), name.clone());
        // Keyed on the column's index, not its name: a result set may
        // repeat a name (`select 1 as a, 2 as a`, or a join of two tables
        // with a column each called `id`), and two headers with one id
        // panic as a duplicate a11y node in a debug build and silently
        // mis-target clicks in a release one — the same defect QA 24 hit in
        // Activity's step rows.
        let header = jnana_ui::ColumnHeader::new(format!("th-{c}-{name}"), name.clone(), type_name)
            .pin(pinned, move |_, cx| {
                _ = pin_t.update(cx, |t, cx| Self::change_pins(t, cx, |grid| grid.toggle_pin(c)));
            })
            .sort(sort, move |window, cx| {
                _ = sort_t.update(cx, |t, cx| {
                    if !t.delegate().request(GridRequest::CycleSort(c), window, cx) {
                        t.delegate_mut().cycle_sort(c);
                    }
                    cx.notify();
                });
            })
            .filter(condition, move |window, cx| {
                _ = filter_t.update(cx, |t, cx| {
                    t.delegate().request(GridRequest::Filter(c), window, cx);
                });
            })
            .menu(move |at, window, cx| {
                let Some(t) = menu_t.upgrade() else { return };
                // A table tab's own column menu (values, stays open); the
                // popup menu only without one.
                if let Some(handler) = t.read(cx).delegate().request_handler() {
                    handler(GridRequest::OpenColumnMenu { column: c, at }, window, cx);
                    return;
                }
                let weak = menu_t.clone();
                let name = menu_name.clone();
                let menu = PopupMenu::build(window, cx, move |menu, _, cx| Self::column_menu(menu, weak.clone(), c, name.clone(), hidden, pinned, cx));
                menu.focus_handle(cx).focus(window, cx);
                t.update(cx, |t, cx| {
                    let subscription = cx.subscribe_in(&menu, window, |t, _, _: &gpui_kit::DismissEvent, _, cx| {
                        t.delegate_mut().header_menu = None;
                        cx.notify();
                    });
                    t.delegate_mut().header_menu = Some(HeaderMenu { column: c, at, menu, _subscription: subscription });
                    cx.notify();
                });
            })
            .grouped(grouped)
            .revealed(revealed)
            .menu_open(menu_open)
            .plain(plain);
        // A foreign key column says where it leads, on the type's line.
        let header = match self.leads(c) {
            Some((target, said)) => header.points_to(target, said),
            None => header,
        };
        let open_menu = self.header_menu.as_ref().filter(|m| m.column == c).map(|m| {
            gpui_kit::deferred(gpui_kit::anchored().position(m.at.bottom_left()).snap_to_window().child(m.menu.clone())).with_priority(1)
        });
        // ⇧F10 on the header (a mark of it focused) opens its menu; the
        // selected cell's column records its place for the cell's.
        let at = jnana_ui::ItemAnchor::default();
        let column = (self.key_col.clone(), self.key_cell.and_then(|(_, col)| self.data_col(col)) == Some(c));
        let title = div()
            .id(("sort-header", c))
            .test_support()
            .relative()
            .h_full()
            .flex_1()
            .min_w_0()
            .mx(-pad.left)
            .on_action({
                let at = at.clone();
                move |_: &jnana_ui::actions::OpenContextMenu, window, cx| {
                    at.open_menu(window, cx);
                }
            })
            .on_hover(cx.listener(move |t, hovered: &bool, _, cx| {
                let grid = t.delegate_mut();
                if *hovered {
                    grid.hovered_header = Some(c);
                } else if grid.hovered_header == Some(c) {
                    grid.hovered_header = None;
                }
                cx.notify();
            }));
        column.0.mark(at.mark(title, true), column.1)
            .context_menu(move |menu, _, cx| {
                *held.borrow_mut() = Some(menu.focus_handle(cx));
                Self::column_menu(menu, ctx_t.clone(), c, ctx_name.clone(), hidden, pinned, cx)
            })
            .child(header)
            .children(open_menu)
            .into_any_element()
    }
}
