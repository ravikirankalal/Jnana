//! Drawing the results controls: the Edit toggle, a table tab's query block
//! (the library's `QueryBar`), a query tab's pills bar over the grid, and the
//! paging line under it.
//!
//! Not here: the edit strip and band (`edit_view`), the filter popover's own
//! rows (`filter_panel`), the Views and column menus (`views_ui`,
//! `column_menu`), the agent's note (`agent`), and what the controls do when
//! clicked (the parent, `paging`).

use super::*;
use jnana_ui::system::{Edge, QueryBar, SideJumps};

impl ResultsControls {
    /// The Edit toggle among the result's commands; `None` outside table
    /// results.
    pub fn render_edit_toggle(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.check_in_front(cx);
        if self.edit_availability(cx) == EditAvailability::Hidden {
            return None;
        }
        // DS22 part 1: an icon button; unavailable, it says why.
        let button = jnana_ui::IconButton::in_bar("edit-mode", AppIcon::Write, "Edit")
            .pressed(self.editing)
            .expanded(self.editing)
            .tooltip(if self.editing { "Leave edit mode" } else { "Edit rows" })
            .shortcut(Box::new(jnana_ui::actions::ToggleEditMode), Some(QUERY_CONTEXT))
            .on_click(cx.listener(|this, _, window, cx| this.user_toggle_edit(window, cx)));
        let button = match self.edit_blocked(cx) {
            Some(why) => button.disabled_because(why),
            None => button,
        };
        Some(button.into_any_element())
    }

    /// Why Edit is off for the results shown, when it is.
    pub fn edit_blocked(&self, cx: &App) -> Option<String> {
        match self.edit_availability(cx) {
            _ if self.editing => None,
            EditAvailability::FromQuery(name) => Some(format!("These results come from your query. Run the table query to edit {name}.")),
            EditAvailability::Disabled(reason) => Some(reason.to_string()),
            _ => None,
        }
    }

    /// The edit strip with its lines and, in a query tab, the pills bar,
    /// over the grid.
    pub fn render_above(&mut self, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .flex_none()
            .w_full()
            .children(self.render_edits(cx))
            .children(self.render_bar(cx))
            .children(self.render_column_menu())
            .children(self.render_follow_menu())
            .into_any_element()
    }

    /// A table tab's query block, above its output tabs: `None` in a query
    /// tab. `load_failed`: what the query says was not loaded (Run keeps its
    /// dot); `last_run`: how the last run ended, when it did not come back
    /// whole, which the dot then says for the query it ran.
    pub fn render_query_block(&mut self, load_failed: bool, last_run: Option<&'static str>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sql = self.shown_sql(cx)?;
        let pending = load_failed || self.is_query_pending();
        let current = self.query.limit;
        let me = cx.entity().downgrade();
        let pick = me.clone();
        let mut bar = QueryBar::new("table-query-bar", sql)
            .expand(self.query_open, move |open, _, cx| {
                _ = me.update(cx, |this, cx| {
                    this.query_open = open;
                    cx.notify();
                });
            })
            .limit(
                current.map(|n| SharedString::from(limit_label(Some(n)))),
                LIMIT_CHOICES.into_iter().map(|limit| SharedString::from(limit_label(limit))).collect(),
                move |ix, window, cx| {
                    if let Some(limit) = LIMIT_CHOICES.get(ix).copied() {
                        _ = pick.update(cx, |this, cx| this.set_limit(limit, window, cx));
                    }
                },
            )
            .run(pending, cx.listener(|this, _, window, cx| this.run_table(window, cx)));
        // A changed query is "not yet run", whatever the last one came to.
        if let Some(said) = last_run.filter(|_| self.query == self.applied) {
            bar = bar.last_run(said);
        }
        // Views at the start of the controls (TT7).
        if let Some(views) = self.render_views(cx) {
            bar = bar.views(views);
        }
        for chip in self.chips(cx) {
            bar = bar.condition(chip);
        }
        bar = bar.add(self.filter_popover(cx));
        if self.query.is_refined() {
            bar = bar.on_clear(cx.listener(|this, _, window, cx| this.clear_all(window, cx)));
        }
        if let Some(statement) = self.shown.as_ref().filter(|s| !s.from_table).map(|s| s.statement) {
            let said = match statement {
                Some(n) => format!("Showing statement {}", n + 1),
                None => "Showing your results".to_string(),
            };
            bar = bar.elsewhere(said, cx.listener(|this, _, window, cx| this.run_table(window, cx)));
        }
        Some(bar.into_any_element())
    }

    /// A query tab's pills bar, only while it sorts or filters, or while
    /// "Filter…" opens its popover. A table tab has its query block instead.
    fn render_bar(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.table.is_some() || (!self.query.is_refined() && !self.filters_open) {
            return None;
        }
        let theme = cx.theme().clone();
        let main = self.render_pills(cx);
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
                .child(h_flex().flex_1().min_w_0().gap_1p5().items_center().child(main))
                .into_any_element(),
        )
    }

    /// The filters, sort, grouping and (in a table tab) hidden columns, as
    /// pills.
    fn chips(&mut self, cx: &mut Context<Self>) -> Vec<Chip> {
        // Pills an agent set (17l) carry its tint while the bar still shows
        // its query; the user's own change makes them plain again.
        let pill_tone = if self.agent_pills() { Tone::Agent } else { Tone::Muted };
        let mut chips = Vec::new();
        for (ix, f) in self.query.filters.iter().enumerate() {
            let kind = f.kind();
            let op = f.op.label(kind);
            let column = f.column.clone();
            let chip = Chip::new(format!("filter-chip-{ix}"), column.clone())
                .detail(op)
                .tone(pill_tone)
                .tooltip("Edit filter")
                .on_click(cx.listener(|this, _, window, cx| this.open_filters(None, window, cx)))
                .removable(cx.listener(move |this, _, window, cx| this.remove_filter(ix, window, cx)))
                .remove_label(format!("Remove filter on {column}"));
            chips.push(if f.op.takes_value() { chip.value(f.value_label()) } else { chip });
        }
        if let Some((column, desc)) = self.query.sorts.first().cloned() {
            let sort_column = column.clone();
            chips.push(
                Chip::new("sort-chip", column.clone())
                    .icon(if desc { AppIcon::SortDown } else { AppIcon::SortUp })
                    .tone(pill_tone)
                    .tooltip(if desc { "Sorted descending" } else { "Sorted ascending" })
                    // Clicking the chip turns the direction around.
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.query.set_sort(&sort_column, Some(!desc));
                        this.query_changed(window, cx);
                    }))
                    .removable(cx.listener(move |this, _, window, cx| {
                        this.query.set_sort(&column, None);
                        this.query_changed(window, cx);
                    }))
                    .remove_label("Remove sort"),
            );
        }
        // Grouped (Q22-4): the count per value of one column.
        if let Some(group) = self.query.group.clone() {
            chips.push(
                Chip::new("group-chip", group)
                    .lead("Grouped by")
                    .tone(pill_tone)
                    .removable(cx.listener(|this, _, window, cx| {
                        this.query.group = None;
                        this.query_changed(window, cx);
                    }))
                    .remove_label("Stop grouping"),
            );
        }
        // Hidden columns (Q22-4): how many, and × shows them all again.
        let hidden = self.grid().map(|g| g.read(cx).delegate().hidden_count()).unwrap_or(0);
        if self.table.is_some() && hidden > 0 {
            chips.push(
                Chip::new("hidden-chip", format!("{hidden} hidden"))
                    .tone(pill_tone)
                    .removable(cx.listener(|this, _, _, cx| {
                        if let Some(grid) = this.grid() {
                            grid.update(cx, |t, cx| ResultsGrid::relayout(t, cx, ResultsGrid::show_all_columns));
                        }
                    }))
                    .remove_label("Show hidden columns"),
            );
        }
        chips
    }

    /// "+ Filter" and its popover.
    fn filter_popover(&self, cx: &mut Context<Self>) -> AnyElement {
        let me = cx.entity().downgrade();
        let panel = self.filters.clone();
        let open = self.filters_open;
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
            .trigger(jnana_ui::IconButton::labelled("add-filter", AppIcon::Add, "Filter").pressed(open))
            .content(move |_, _, _| panel.clone())
            .into_any_element()
    }

    /// A query tab's pills: what sorts and filters the fetched rows.
    fn render_pills(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let refined = self.query.is_refined();
        let mut row = h_flex()
            .flex_1()
            .min_w_0()
            .gap_1p5()
            .items_center()
            .overflow_hidden()
            .children(self.chips(cx))
            .child(self.filter_popover(cx))
            .child(div().flex_1());
        if refined {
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

    /// The line under the results, which is there whenever a grid is, or the
    /// tab has something for it: `took` (how long the run took) and `end`
    /// (its commands).
    pub fn render_below(&mut self, took: Option<SharedString>, end: Option<AnyElement>, cx: &mut Context<Self>) -> AnyElement {
        // No grid (a load that failed, was refused or waits): no count and
        // nothing to load more of; the line keeps only its end (QA 7).
        let has_grid = self.grid().is_some();
        let grouped = has_grid && self.applied.group.is_some() && self.shown.as_ref().is_some_and(|s| s.from_table);
        let more = has_grid && self.shows_paging();
        let fetch = self.grid().map(|g| g.read(cx).delegate().fetch()).unwrap_or_default();
        // The result's own fetch, or a page of it, is still arriving.
        let loading = fetch == Fetch::Arriving || (more && self.paging.is_some());
        // A table tab with more on the server holds only the first rows.
        let first = more && !loading && !grouped && self.stale.is_none() && self.table.is_some() && self.shown.as_ref().is_some_and(|s| s.from_table);
        let paging = (has_grid || took.is_some() || end.is_some()).then(|| {
            let rows = self.grid().map(|g| g.read(cx).delegate().listed_rows()).unwrap_or(0);
            // Fewer on screen than were fetched: a local filter hides some.
            let shown = self.grid().and_then(|g| {
                let grid = g.read(cx).delegate();
                (grid.is_filtered() && grid.row_count() < rows).then(|| grid.row_count())
            });
            let uncompared = self.grid().map_or(0, |g| g.read(cx).delegate().uncompared());
            // "4 groups · double-click one to see its rows" (Q22-4).
            let count = has_grid.then(|| {
                let count = match (grouped, rows) {
                    (true, 1) => "1 group".to_string(),
                    (true, n) => format!("{} groups", jnana_db::fmt::count(n as u64)),
                    (false, 1) => "1 row".to_string(),
                    (false, n) => format!("{} rows", jnana_db::fmt::count(n as u64)),
                };
                let count = match shown {
                    Some(shown) => format!("{} of {count}, filtered", jnana_db::fmt::count(shown as u64)),
                    None => count,
                };
                let count = match uncompared {
                    0 => count,
                    n => format!("{count} · {n} not compared (value not shown)"),
                };
                let count = if first { format!("First {count}") } else { count };
                // Rows that are not to be read as current say so here
                // (phase 23): keeping them on screen is only safe while
                // nothing lets them pass for fresh ones.
                match &self.stale {
                    Some(why) => why.count(&count),
                    None => SharedString::from(count),
                }
            });
            let hint = match (grouped, &self.stale) {
                _ if fetch == Fetch::Stopped => {
                    let ended = if self.own_cancel { "cancelled before the end" } else { "stopped before the end" };
                    Some(match &self.page_stopped {
                        Some(who) => SharedString::from(format!("{ended} · {who}")),
                        None => SharedString::from(ended),
                    })
                }
                // A statement's page: its rows are whole, only no more came.
                _ if self.page_stopped.is_some() => self.page_stopped.clone().map(SharedString::from),
                (true, _) => Some(SharedString::from("double-click one to see its rows")),
                (false, Some(why)) => Some(why.hint()),
                (false, None) => None,
            };
            // What the Commit wrote, then what the changes left that the
            // query would not show this way.
            let join = |a: Option<SharedString>, b: Option<SharedString>| match (a, b) {
                (Some(a), Some(b)) => Some(SharedString::from(format!("{a} · {b}"))),
                (a, b) => a.or(b),
            };
            let hint = join(hint, self.committed_words().map(SharedString::from));
            let hint = join(hint, self.saved_words(cx).map(SharedString::from));
            let hint = join(hint, took);
            // Edit mode's words come first: they are about the keys in hand.
            // Where the selected cell leads says them with its own.
            let in_hand = self.follow_hint(cx).or_else(|| self.edit_hint(cx));
            let (edit, edit_short) = in_hand.map(|(long, short)| (SharedString::from(long), SharedString::from(short))).unzip();
            let short_hint = edit_short.and_then(|short| join(Some(short), hint.clone()));
            let hint = join(edit, hint);
            let paging = match (loading, more) {
                (true, _) => Paging::Loading,
                (false, false) => Paging::None,
                (false, true) => {
                    let (on_more, on_all) = (cx.entity().downgrade(), cx.entity().downgrade());
                    Paging::more(
                        format!("Load {} more", jnana_db::fmt::count(DEFAULT_TABLE_LIMIT as u64)),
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
            BottomLine::new().count(count).hint(hint).short_hint(short_hint).paging(paging).end(end)
        });
        let note = self.render_note(cx);
        // Edit mode's line under the rows: "Add row", and at its end the
        // changed columns out of view to the sides.
        let add = self.grid().filter(|_| self.editing && !self.shows_diff()).map(|grid| {
            let sides = grid.read(cx).delegate().sides();
            let jumps = SideJumps::new("edit-sides").left(sides.left).right(sides.right).narrow(sides.narrow).on_go(move |edge, window, cx| {
                grid.update(cx, |t, cx| {
                    // Where the grid's last frame put them.
                    let sides = t.delegate().sides();
                    let target = if edge == Edge::Left { sides.to_left } else { sides.to_right };
                    if let Some((row, col)) = target {
                        ResultsGrid::jump_to(t, row, col, window, cx);
                    }
                });
            });
            h_flex()
                .w_full()
                .px_1()
                .py_0p5()
                .gap_2()
                .items_center()
                .child(
                    jnana_ui::IconButton::labelled("edit-add-row", AppIcon::Add, "Add row")
                        .on_click(cx.listener(|this, _, window, cx| this.add_row_and_type(window, cx))),
                )
                .child(div().flex_1())
                .child(jumps)
        });
        v_flex().flex_none().w_full().children(add).children(note).children(paging).into_any_element()
    }
}
