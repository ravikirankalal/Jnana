//! Drawing the results controls: the Edit toggle, the edit strip, the table
//! query bar (pills or SQL, Run, the Pills / SQL switch) over the grid, and
//! the "+ Add row" and paging line under it.
//!
//! Not here: the filter popover's own rows (`filter_panel`), the Views and
//! column menus (`views_ui`, `column_menu`), the agent's note (`agent`), and
//! what the controls do when clicked (the parent, `edit`, `paging`).

use super::*;

impl ResultsControls {
    /// The Edit toggle in the output bar, with its separator when `divider`
    /// (query tabs); `None` outside table results.
    pub fn render_edit_toggle(&mut self, divider: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.check_in_front(cx);
        let availability = self.edit_availability(cx);
        if availability == EditAvailability::Hidden {
            return None;
        }
        let theme = cx.theme();
        // Words of the tooltip, and the table query's key among them.
        let (enabled, before, after): (bool, String, Option<String>) = match &availability {
            _ if self.editing => (true, "Leave edit mode".into(), None),
            EditAvailability::FromQuery(name) => (
                false,
                "These results come from your query. Run the table query".into(),
                Some(format!("to edit {name}.")),
            ),
            EditAvailability::Disabled(reason) => (false, reason.to_string(), None),
            _ => (true, "Edit rows".into(), None),
        };
        // DS22 part 1: an icon button at rest; unavailable, it says why.
        let button = jnana_ui::IconButton::in_bar("edit-mode", AppIcon::Write, "Edit")
            .pressed(self.editing)
            .expanded(self.editing)
            .tooltip(if self.editing { "Leave edit mode" } else { "Edit rows" })
            .shortcut(Box::new(jnana_ui::actions::ToggleEditMode), Some(QUERY_CONTEXT))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_edit(window, cx)));
        let button = if enabled {
            button
        } else {
            let why = match after {
                Some(after) => format!("{before} {after}"),
                None => before,
            };
            button.disabled_because(why)
        };
        Some(
            h_flex()
                .items_center()
                .child(button)
                // A hairline between Edit and the result's commands (1 px by
                // design); a table tab's path row has its own divider.
                .when(divider, |row| row.child(div().mx_1().w(px(1.)).h(rems(1.0667)).bg(theme.border)))
                .into_any_element(),
        )
    }

    /// The edit strip and the table query bar, over the grid.
    pub fn render_above(&mut self, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .flex_none()
            .w_full()
            .children(self.render_strip(cx))
            .children(self.render_bar(cx))
            .children(self.render_column_menu())
            .into_any_element()
    }

    fn render_strip(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.editing {
            return None;
        }
        let target = self.table.as_ref()?.target.clone();
        let changes = self.pending_changes(cx);
        let me = cx.entity().downgrade();
        let (discard, review, done) = (me.clone(), me.clone(), me);
        Some(
            edit::render_strip(
                &target,
                changes,
                move |_, cx| {
                    _ = discard.update(cx, |this, cx| this.discard(cx));
                },
                move |window, cx| {
                    _ = review.update(cx, |this, cx| this.review(window, cx));
                },
                move |window, cx| {
                    _ = done.update(cx, |this, cx| this.done(window, cx));
                },
                cx,
            )
            .into_any_element(),
        )
    }

    /// The table query bar; in a regular tab only while it sorts or filters.
    fn render_bar(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let is_table = self.table.is_some();
        // A regular tab shows it once it sorts or filters, or while "Filter…"
        // opens its popover.
        if !is_table && !self.query.is_refined() && !self.filters_open {
            return None;
        }
        let theme = cx.theme().clone();
        let user_statement = self.shown.as_ref().filter(|s| is_table && !s.from_table).map(|s| s.statement);
        let main = if self.sql_mode && is_table { self.render_sql(cx) } else { self.render_pills(cx) };
        Some(
            h_flex()
                .id("table-query-bar")
                .test_support()
                .flex_none()
                .w_full()
                .h(jnana_ui::BAR_HEIGHT)
                .gap_1p5()
                .pl_2()
                .pr(rems(0.4))
                .items_center()
                .border_b_1()
                .border_color(theme.border)
                .when_some(user_statement, |this, statement| {
                    this.child(
                        h_flex()
                            .id("showing-statement")
                            .flex_none()
                            .gap_1p5()
                            .pr_1p5()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(match statement {
                                Some(n) => format!("Showing statement {}", n + 1),
                                None => "Showing your results".to_string(),
                            })
                            .child("·")
                            .child(
                                Button::new("show-table")
                                    .ghost()
                                    .compact()
                                    .text_color(theme.primary)
                                    .xsmall()
                                    .label("Show table")
                                    .on_click(cx.listener(|this, _, window, cx| this.run_table(window, cx))),
                            )
                            .child(jnana_ui::Shortcut::new(Box::new(RunTableQuery), Some(QUERY_CONTEXT))),
                    )
                })
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1p5()
                        .items_center()
                        .when(user_statement.is_some(), |this| this.opacity(0.5))
                        .child(main),
                )
                .when(is_table, |this| this.child(self.render_bar_end(cx)))
                .into_any_element(),
        )
    }

    fn render_pills(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let is_table = self.table.is_some();
        let refined = self.query.is_refined();
        // Pills an agent set (17l) carry its tint while the bar still shows
        // its query; the user's own change makes them plain again.
        let pill_bg = if self.agent_pills() { jnana_ui::Tone::Agent.tint(cx) } else { theme.muted };
        let chip = |id: SharedString| {
            h_flex()
                .id(id)
                .test_support()
                .flex_none()
                .items_center()
                .h(rems(1.4667))
                .rounded(theme.radius)
                .bg(pill_bg)
                .text_xs()
        };
        let remove = |id: SharedString, label: SharedString| {
            Button::new(id).ghost().xsmall().icon(IconName::Close).accessibility_label(label).mr(rems(0.1333))
        };
        let mut row = h_flex().flex_1().min_w_0().gap_1p5().items_center().overflow_hidden();
        // Views at the bar's start (TT7).
        if is_table {
            row = row.children(self.render_views(cx));
        }
        if is_table && !refined {
            let name = self.table.as_ref().map(|t| t.target.display()).unwrap_or_default();
            let name = SharedString::from(name);
            row = row.child(
                div()
                    .id("table-name")
                    .test_support()
                    .aria_label(name.clone())
                    .px_1()
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(name),
            );
        }
        for (ix, f) in self.query.filters.iter().enumerate() {
            let kind = f.kind();
            let op = f.op.label(kind);
            let column = f.column.clone();
            row = row.child(
                chip(format!("filter-chip-{ix}").into())
                    .child(
                        h_flex()
                            .id(("filter-chip-body", ix))
                            .gap_1()
                            .pl_2()
                            .pr(rems(0.1333))
                            .h_full()
                            .items_center()
                            .text_color(theme.foreground)
                            .tooltip(|window, cx| Tooltip::new("Edit filter").build(window, cx))
                            .on_click(cx.listener(|this, _, window, cx| this.open_filters(None, window, cx)))
                            .child(SharedString::from(f.column.clone()))
                            .child(div().text_color(theme.muted_foreground).child(op))
                            .when(f.op.takes_value(), |this| {
                                this.child(
                                    div()
                                        .font_family(theme.mono_font_family.clone())
                                        .text_color(theme.foreground)
                                        .child(SharedString::from(f.value_label())),
                                )
                            }),
                    )
                    .child(
                        remove(format!("remove-filter-{ix}").into(), format!("Remove filter on {column}").into())
                            .on_click(cx.listener(move |this, _, window, cx| this.remove_filter(ix, window, cx))),
                    ),
            );
        }
        if let Some((column, desc)) = self.query.sorts.first().cloned() {
            let sort_column = column.clone();
            row = row.child(
                chip("sort-chip".into())
                    .child(
                        h_flex()
                            .id("sort-chip-body")
                            .gap_1()
                            .pl_2()
                            .pr(rems(0.1333))
                            .h_full()
                            .items_center()
                            .text_color(theme.foreground)
                            .tooltip(move |window, cx| {
                                Tooltip::new(if desc { "Sorted descending" } else { "Sorted ascending" }).build(window, cx)
                            })
                            // Clicking the chip turns the direction around.
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.query.set_sort(&sort_column, Some(!desc));
                                this.query_changed(window, cx);
                            }))
                            .child(SharedString::from(column.clone()))
                            .child(
                                div()
                                    .text_color(theme.muted_foreground)
                                    .child(Icon::new(if desc { IconName::ArrowDown } else { IconName::ArrowUp }).xsmall()),
                            ),
                    )
                    .child(remove("remove-sort".into(), "Remove sort".into()).on_click(cx.listener(move |this, _, window, cx| {
                        this.query.set_sort(&column, None);
                        this.query_changed(window, cx);
                    }))),
            );
        }
        // Grouped (Q22-4): the count per value of one column.
        if let Some(group) = self.query.group.clone() {
            row = row.child(
                chip("group-chip".into())
                    .child(
                        h_flex()
                            .gap_1()
                            .pl_2()
                            .pr(rems(0.1333))
                            .h_full()
                            .items_center()
                            .text_color(theme.foreground)
                            .child(div().text_color(theme.muted_foreground).child("Grouped by"))
                            .child(SharedString::from(group.clone())),
                    )
                    .child(remove("remove-group".into(), "Stop grouping".into()).on_click(cx.listener(|this, _, window, cx| {
                        this.query.group = None;
                        this.query_changed(window, cx);
                    }))),
            );
        }
        // Hidden columns (Q22-4): how many, and × shows them all again.
        let hidden = self.grid().map(|g| g.read(cx).delegate().hidden_count()).unwrap_or(0);
        if is_table && hidden > 0 {
            row = row.child(
                chip("hidden-chip".into())
                    .child(
                        h_flex()
                            .pl_2()
                            .pr(rems(0.1333))
                            .h_full()
                            .items_center()
                            .text_color(theme.muted_foreground)
                            .child(SharedString::from(format!("{hidden} hidden"))),
                    )
                    .child(remove("show-hidden".into(), "Show hidden columns".into()).on_click(cx.listener(|this, _, _, cx| {
                        if let Some(grid) = this.grid() {
                            grid.update(cx, |t, cx| ResultsGrid::relayout(t, cx, ResultsGrid::show_all_columns));
                        }
                    }))),
            );
        }
        let me = cx.entity().downgrade();
        let panel = self.filters.clone();
        let open = self.filters_open;
        row = row.child(
            Popover::new("add-filter-popover")
                .anchor(Anchor::TopLeft)
                .open(open)
                .on_open_change(move |open, window, cx| {
                    _ = me.update(cx, |this, cx| {
                        if *open {
                            this.open_filters(None, window, cx);
                        } else {
                            this.close_filters(cx);
                        }
                    });
                })
                .trigger(
                    Button::new("add-filter")
                        .ghost()
                        .xsmall()
                        .icon(AppIcon::Add)
                        .label("Filter")
                        .text_color(theme.muted_foreground)
                        .selected(open),
                )
                .content(move |_, _, _| panel.clone()),
        );
        if is_table {
            let me = cx.entity().downgrade();
            let current = self.query.limit;
            row = row.child(
                Button::new("table-limit")
                    .ghost()
                    .xsmall()
                    .bg(theme.muted)
                    .text_color(theme.muted_foreground)
                    .tooltip("Row limit")
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(if current.is_some() { "Limit" } else { "" })
                            .child(
                                div()
                                    .font_family(theme.mono_font_family.clone())
                                    .text_color(theme.foreground)
                                    .child(limit_label(current)),
                            )
                            .child(Icon::new(IconName::ChevronDown).xsmall()),
                    )
                    .dropdown_menu(move |mut menu: PopupMenu, _, _| {
                        for limit in LIMIT_CHOICES {
                            let me = me.clone();
                            menu = menu.item(PopupMenuItem::new(limit_label(limit)).checked(limit == current).on_click(
                                move |_, window, cx| {
                                    _ = me.update(cx, |this, cx| this.set_limit(limit, window, cx));
                                },
                            ));
                        }
                        menu
                    }),
            );
        }
        row = row.child(div().flex_1());
        if !is_table && refined {
            let fetched = self.grid().map(|g| g.read(cx).delegate().fetched_rows()).unwrap_or(0);
            let note = SharedString::from(format!(
                "on {} fetched {}",
                jnana_db::fmt::count(fetched as u64),
                if fetched == 1 { "row" } else { "rows" }
            ));
            row = row.child(
                div()
                    .id("fetched-note")
                    .test_support()
                    .aria_label(note.clone())
                    .flex_none()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(note),
            );
        }
        if refined {
            row = row.child(
                Button::new("clear-table-query")
                    .ghost()
                    .xsmall()
                    .label("Clear all")
                    .tooltip("Clear filters and sort")
                    .on_click(cx.listener(|this, _, window, cx| this.clear_all(window, cx))),
            );
        }
        row.into_any_element()
    }

    fn render_sql(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(table) = &self.table else { return div().into_any_element() };
        let sql = self.table_sql().unwrap_or_default();
        let highlights = crate::edit::sql_highlights(&sql, table.engine, cx);
        let copy = sql.clone();
        let tip = SharedString::from(sql.clone());
        h_flex()
            .flex_1()
            .min_w_0()
            .gap_1()
            .items_center()
            .child(
                div()
                    .id("table-query-sql")
                    .flex_1()
                    .min_w_0()
                    .pl_1()
                    .truncate()
                    .font_family(theme.mono_font_family.clone())
                    // 12.5 px, as the board's bar.
                    .text_size(rems(0.8333))
                    .text_color(theme.foreground)
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .child(gpui_kit::StyledText::new(SharedString::from(sql)).with_highlights(highlights)),
            )
            .child(
                jnana_ui::IconButton::in_bar("copy-table-query", AppIcon::Copy, "Copy query").on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))),
            )
            .into_any_element()
    }

    /// Run, and the Pills / SQL switch.
    fn render_bar_end(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let sql_mode = self.sql_mode;
        let segment = |id: &'static str, label: &'static str, icon: gpui_kit::assets::IconName, on: bool| {
            Button::new(id)
                .ghost()
                .xsmall()
                .icon(icon)
                .accessibility_label(label)
                .tooltip(label)
                .selected(on)
                .when(on, |b| b.bg(theme.background).text_color(theme.foreground))
                .when(!on, |b| b.text_color(theme.muted_foreground))
        };
        h_flex()
            .flex_none()
            .gap_1()
            .items_center()
            .child(
                // The dot: what the bar says isn't what the grid shows (TT7).
                jnana_ui::IconButton::in_bar("run-table-query", AppIcon::Run, "Run")
                    .primary()
                    .dot(self.run_pending)
                    .tooltip(if self.run_pending { "Run, not yet run" } else { "Run" })
                    // ⌘↵ lives in the table tab's context (⌘0 in a query tab's).
                    .shortcut(Box::new(RunTableQuery), Some(jnana_ui::actions::TABLE_CONTEXT))
                    .on_click(cx.listener(|this, _, window, cx| this.run_table(window, cx))),
            )
            .child(
                h_flex()
                    .id("table-query-view")
                    .gap(px(2.))
                    .p(px(2.))
                    .rounded(theme.radius)
                    .bg(theme.muted)
                    .child(
                        segment("table-query-pills", "Pills", gpui_kit::assets::IconName::Pill, !sql_mode)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sql_mode = false;
                                cx.notify();
                            })),
                    )
                    .child(segment("table-query-as-sql", "SQL", gpui_kit::assets::IconName::Code, sql_mode).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.sql_mode = true;
                            cx.notify();
                        }),
                    )),
            )
            .into_any_element()
    }

    /// "+ Add row" under the rows in edit mode, then the paging line. A
    /// table tab gives the line's `end` (its Activity toggle, Q22-7) and
    /// always has the line.
    pub fn render_below(&mut self, end: Option<AnyElement>, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let add_row = self.editing.then(|| {
            h_flex()
                .flex_none()
                .h(rems(2.1333))
                // Lines up with the first data column, past the row numbers and checkboxes.
                .pl(rems(4.6667))
                .items_center()
                .child(
                    Button::new("add-row")
                        .ghost()
                        .xsmall()
                        .icon(AppIcon::Add)
                        .label("Add row")
                        .text_color(theme.muted_foreground)
                        .on_click(cx.listener(|this, _, window, cx| this.add_row(window, cx))),
                )
        });
        // No grid (a load that failed, was refused or waits): no count and
        // nothing to load more of; the line keeps only its end (QA 7).
        let has_grid = self.grid().is_some();
        let grouped = has_grid && self.applied.group.is_some() && self.shown.as_ref().is_some_and(|s| s.from_table);
        let more = has_grid && self.shows_paging();
        let always = end.is_some();
        let paging = (more || grouped || always).then(|| {
            let rows = self.grid().map(|g| g.read(cx).delegate().fetched_rows()).unwrap_or(0);
            // "4 groups · double-click one to see its rows" (Q22-4).
            let count = has_grid.then(|| {
                let count = match (grouped, rows) {
                    (true, 1) => "1 group".to_string(),
                    (true, n) => format!("{} groups", jnana_db::fmt::count(n as u64)),
                    (false, 1) => "1 row".to_string(),
                    (false, n) => format!("{} rows", jnana_db::fmt::count(n as u64)),
                };
                // Rows that are not to be read as current say so here
                // (phase 23): keeping them on screen is only safe while
                // nothing lets them pass for fresh ones.
                match &self.stale {
                    Some(why) => why.count(&count),
                    None => SharedString::from(count),
                }
            });
            let hint = match (grouped, &self.stale) {
                (true, _) => Some(SharedString::from("double-click one to see its rows")),
                (false, Some(why)) => Some(why.hint()),
                (false, None) => None,
            };
            let paging = match (more, self.paging.is_some()) {
                (false, _) => Paging::None,
                (true, true) => Paging::Loading,
                (true, false) => {
                    let (on_more, on_all) = (cx.entity().downgrade(), cx.entity().downgrade());
                    Paging::more(
                        format!("Load {PAGE_ROWS} more"),
                        move |_, window, cx| {
                            _ = on_more.update(cx, |this, cx| this.load_more(false, None, window, cx));
                        },
                        Some("Asks first above 100,000 rows".into()),
                        move |_, window, cx| {
                            _ = on_all.update(cx, |this, cx| this.load_more(true, None, window, cx));
                        },
                    )
                }
            };
            BottomLine::new().count(count).hint(hint).paging(paging).end(end)
        });
        let note = self.render_agent_note(cx);
        v_flex().flex_none().w_full().children(note).children(add_row).children(paging).into_any_element()
    }
}
