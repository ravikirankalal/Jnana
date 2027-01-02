//! A table tab's column menu, opened from a header's ⌄ (phase 22, Q22-4 and
//! Q22-6, DS22 part 6): sort, filter, group, hide, pin and copy the name,
//! then the column's Count, Sum and Average over every row the filters
//! keep. It is a list the keyboard walks (↑ ↓, Enter, Esc) and stays open
//! while a value computes, so a value can be watched, cancelled or
//! refreshed in place.
//!
//! Each value is one query (`SELECT SUM(qty) FROM … WHERE …`) on the tab's
//! query connection, logged as the user's in Activity (this tab's too). The
//! values are kept per connection, table and the rows a view shows (its
//! filters; sort, pins and hidden columns share them), with when they were
//! computed; the menu says over what and as of when.
//!
//! Not here: what sort, filter and group do to the query (`query_bar`), the
//! header that opens the menu (`crate::grid`).

use std::collections::HashMap;

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Bounds, ClipboardItem, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, Global, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Pixels, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    Task, WeakEntity, Window, div, prelude::FluentBuilder as _, rems,
};
use jnana_db::sql::Aggregate;
use jnana_db::{Gated, Outcome, RunHandle, RunRequest, ValueKind};
use jnana_ui::{ValueFooter, ValueRow, ValueState};

use super::ResultsControls;
use crate::grid::{GridRequest, ResultsGrid};
use crate::views::TableView;

const AGGREGATES: [Aggregate; 3] = [Aggregate::Count, Aggregate::Sum, Aggregate::Average];

fn label(agg: Aggregate) -> &'static str {
    match agg {
        Aggregate::Count => "Count",
        Aggregate::Sum => "Sum",
        Aggregate::Average => "Average",
    }
}

/// A computed value, or what stopped it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Computed {
    Value { value: String, at: String },
    Failed { full: String },
}

/// Every table's computed values in the app, by [`value_key`].
#[derive(Default)]
struct Values(HashMap<String, Computed>);

impl Global for Values {}

fn value_key(views_key: &str, rows: &TableView, column: &str, agg: Aggregate) -> String {
    format!("{views_key}\u{1f}{}\u{1f}{column}\u{1f}{agg:?}", rows.values_key())
}

/// Two words at most, in the value's place; the whole error is in the
/// tooltip and in Activity.
fn short_error(full: &str) -> String {
    let lower = full.to_ascii_lowercase();
    if lower.contains("timeout") || lower.contains("timed out") {
        "Timed out".into()
    } else if lower.contains("cancel") {
        "Cancelled".into()
    } else if lower.contains("permission") || lower.contains("denied") || lower.contains("privilege") {
        "Not allowed".into()
    } else if lower.contains("overflow") || lower.contains("out of range") {
        "Overflow".into()
    } else {
        "Failed".into()
    }
}

/// What the menu offers, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Item {
    SortAsc,
    SortDesc,
    Filter,
    Group,
    MoveLeft,
    MoveRight,
    Hide,
    ShowHidden,
    Pin,
    CopyName,
    Value(Aggregate),
}

impl ResultsControls {
    /// Where values of `column` for the rows on show are kept.
    fn aggregate_key(&self, column: &str, agg: Aggregate) -> Option<String> {
        let views_key = self.views_key()?;
        let rows = TableView::new(&self.applied, self.applied.group.clone(), Vec::new(), Vec::new(), Vec::new());
        Some(value_key(&views_key, &rows, column, agg))
    }

    /// A value row's state: off for what it can't compute, running, the
    /// value, the failure, or not computed yet.
    fn aggregate_state(&self, column: &str, kind: ValueKind, agg: Aggregate, cx: &App) -> ValueState {
        if agg != Aggregate::Count && kind != ValueKind::Number {
            return ValueState::Off("Only for numbers".into());
        }
        let Some(key) = self.aggregate_key(column, agg) else { return ValueState::Off("No table".into()) };
        if self.aggregates.contains_key(&key) {
            return ValueState::Running;
        }
        match cx.try_global::<Values>().and_then(|v| v.0.get(&key)) {
            Some(Computed::Value { value, at }) => ValueState::Value { value: value.clone().into(), at: at.clone().into() },
            Some(Computed::Failed { full }) => ValueState::Failed { short: short_error(full).into(), full: full.clone().into() },
            None => ValueState::Idle,
        }
    }

    /// When the newest of `column`'s values was computed.
    fn aggregates_at(&self, column: &str, cx: &App) -> Option<String> {
        let values = cx.try_global::<Values>()?;
        AGGREGATES
            .iter()
            .filter_map(|agg| match values.0.get(&self.aggregate_key(column, *agg)?) {
                Some(Computed::Value { at, .. }) => Some(at.clone()),
                _ => None,
            })
            .max()
    }

    /// A value row activated: compute it, cancel it while it runs, or
    /// compute it again.
    fn activate_aggregate(&mut self, column: String, agg: Aggregate, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.aggregate_key(&column, agg) else { return };
        // Cancel: dropping the run's handle and its wait stops it.
        if self.aggregates.remove(&key).is_some() {
            cx.notify();
            return;
        }
        if self.held(cx).is_some() {
            return;
        }
        let Some(table) = self.table.as_ref() else { return };
        let sql = jnana_db::sql::aggregate_query(table.engine, &table.target, &self.written(&self.applied, cx), agg, &column);
        let Some(Ok(acquire)) = self.acquire(cx) else {
            cx.default_global::<Values>().0.insert(key, Computed::Failed { full: "The connection is closed. Reconnect, then try again.".into() });
            cx.notify();
            return;
        };
        self.ran_on_server(cx);
        // The user's run, in this tab's Activity; Jnana's own SQL.
        let request = RunRequest { tab: Some(self.tab.entity_id().as_u64()), ..RunRequest::of(jnana_db::Who::Jnana(None)) };
        let task_key = key.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            let result = match acquire.await {
                Ok(lease) => {
                    let connection: std::sync::Arc<jnana_db::UserSession> = (*lease).clone();
                    let (handle, done) = connection.start_script_unrecorded(&sql, 1, request);
                    _ = this.update(cx, |this, _| {
                        if let Some(running) = this.aggregates.get_mut(&task_key) {
                            running.0 = Some(handle);
                        }
                    });
                    let gated = done.await;
                    drop(lease);
                    match gated {
                        Ok(Gated::Ran(results)) => match results.into_iter().next().map(|r| r.outcome) {
                            Some(Outcome::Rows(rs)) => Ok(rs.cell(0, 0).map_or("NULL", jnana_db::stand_in_words).to_string()),
                            Some(Outcome::Error(e) | Outcome::Unknown(e)) => Err(e),
                            _ => Err("The server returned no value.".to_string()),
                        },
                        Ok(Gated::Refused(refusal)) => Err(refusal.message),
                        Ok(Gated::NeedsConfirmation(_)) => Err("The value needs a confirmation it can’t ask for.".to_string()),
                        Err(e) => Err(e.to_string()),
                    }
                }
                Err(e) => Err(e.to_string()),
            };
            _ = this.update(cx, |this, cx| {
                // Cancelled meanwhile: nothing is kept.
                if this.aggregates.remove(&task_key).is_none() {
                    return;
                }
                let at = chrono::Local::now().format("%H:%M").to_string();
                let computed = match result {
                    Ok(value) => Computed::Value { value, at },
                    Err(full) => Computed::Failed { full: jnana_db::error::without_position(&full).into_owned() },
                };
                cx.default_global::<Values>().0.insert(task_key, computed);
                cx.notify();
            });
        });
        self.aggregates.insert(key, (None, task));
        cx.notify();
    }

    /// Opens the column menu for data column `c` under its ⌄ at `at`.
    pub(super) fn open_column_menu(&mut self, c: usize, at: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(grid) = self.grid() else { return };
        let Some(col) = grid.read(cx).delegate().columns().get(c).cloned() else { return };
        let me = cx.entity().downgrade();
        let menu = cx.new(|cx| ColumnMenu::new(me, c, col.name.clone(), col.kind, cx));
        menu.focus_handle(cx).focus(window, cx);
        let subscription = cx.subscribe_in(&menu, window, |this, _, _: &DismissEvent, window, cx| {
            this.column_menu = None;
            // Focus goes back to the grid; its ⌄ tooltip may show again.
            if let Some(grid) = this.grid() {
                grid.update(cx, |t, cx| {
                    t.delegate_mut().set_menu_column(None);
                    cx.notify();
                });
                grid.focus_handle(cx).focus(window, cx);
            }
            cx.notify();
        });
        self.column_menu = Some((menu, at, subscription));
        // The open column's header keeps its marks and drops the ⌄ tooltip.
        grid.update(cx, |t, cx| {
            t.delegate_mut().set_menu_column(Some(c));
            cx.notify();
        });
        cx.notify();
    }

    /// The open column menu, drawn over everything under its ⌄.
    pub(super) fn render_column_menu(&self) -> Option<gpui_kit::AnyElement> {
        let (menu, at, _) = self.column_menu.as_ref()?;
        Some(
            gpui_kit::deferred(gpui_kit::anchored().position(at.bottom_left()).snap_to_window().child(menu.clone()))
                .with_priority(1)
                .into_any_element(),
        )
    }

    /// What the menu's items do; each but a value closes the menu.
    fn column_item(&mut self, c: usize, item: Item, window: &mut Window, cx: &mut Context<Self>) {
        let Some(grid) = self.grid() else { return };
        match item {
            Item::SortAsc => self.on_grid_request(GridRequest::Sort(c, Some(false)), window, cx),
            Item::SortDesc => self.on_grid_request(GridRequest::Sort(c, Some(true)), window, cx),
            Item::Filter => self.on_grid_request(GridRequest::Filter(c), window, cx),
            Item::Group => {
                let grouped = grid.read(cx).delegate().header_marks().and_then(|m| m.group) == Some(c);
                self.on_grid_request(GridRequest::Group(if grouped { None } else { Some(c) }), window, cx);
            }
            Item::MoveLeft => grid.update(cx, |t, cx| ResultsGrid::relayout(t, cx, |g| g.move_by(c, -1))),
            Item::MoveRight => grid.update(cx, |t, cx| ResultsGrid::relayout(t, cx, |g| g.move_by(c, 1))),
            Item::Hide => grid.update(cx, |t, cx| ResultsGrid::relayout(t, cx, |g| g.hide_column(c))),
            Item::ShowHidden => grid.update(cx, |t, cx| ResultsGrid::relayout(t, cx, ResultsGrid::show_all_columns)),
            Item::Pin => grid.update(cx, |t, cx| ResultsGrid::change_pins(t, cx, |g| g.toggle_pin(c))),
            Item::CopyName => {
                if let Some(col) = grid.read(cx).delegate().columns().get(c) {
                    cx.write_to_clipboard(ClipboardItem::new_string(col.name.clone()));
                }
            }
            Item::Value(_) => {}
        }
    }
}

/// The menu itself: its items, the keyboard's row, its focus.
pub struct ColumnMenu {
    controls: WeakEntity<ResultsControls>,
    column: usize,
    name: String,
    kind: ValueKind,
    selected: usize,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<DismissEvent> for ColumnMenu {}

impl Focusable for ColumnMenu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ColumnMenu {
    fn new(controls: WeakEntity<ResultsControls>, column: usize, name: String, kind: ValueKind, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = Vec::new();
        // A value arriving or a run starting redraws the menu.
        if let Some(entity) = controls.upgrade() {
            subscriptions.push(cx.observe(&entity, |_, _, cx| cx.notify()));
        }
        Self { controls, column, name, kind, selected: 0, focus: cx.focus_handle(), _subscriptions: subscriptions }
    }

    /// The items as they stand (group or stop grouping, unpin or pin, how
    /// many are hidden).
    fn items(&self, cx: &App) -> Vec<(Item, String)> {
        let Some(controls) = self.controls.upgrade() else { return Vec::new() };
        let Some(grid) = controls.read(cx).grid() else { return Vec::new() };
        let grid = grid.read(cx).delegate();
        let grouped = grid.header_marks().and_then(|m| m.group) == Some(self.column);
        let hidden = grid.hidden_count();
        let mut items = vec![
            (Item::SortAsc, "Sort ascending".to_string()),
            (Item::SortDesc, "Sort descending".to_string()),
            (Item::Filter, "Filter…".to_string()),
            (Item::Group, if grouped { "Stop grouping".to_string() } else { format!("Group by {}", self.name) }),
        ];
        // Within its region (pinned or not); left out at its edge.
        if grid.move_target(self.column, -1).is_some() {
            items.push((Item::MoveLeft, "Move left".to_string()));
        }
        if grid.move_target(self.column, 1).is_some() {
            items.push((Item::MoveRight, "Move right".to_string()));
        }
        items.push((Item::Hide, "Hide column".to_string()));
        if hidden > 0 {
            items.push((Item::ShowHidden, format!("Show hidden columns ({hidden})")));
        }
        items.push((Item::Pin, crate::grid::pin_label(grid.is_pinned(self.column)).to_string()));
        items.push((Item::CopyName, "Copy name".to_string()));
        items.extend(AGGREGATES.iter().map(|agg| (Item::Value(*agg), label(*agg).to_string())));
        items
    }

    fn activate(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((item, _)) = self.items(cx).get(ix).cloned() else { return };
        let (c, name) = (self.column, self.name.clone());
        let kind = self.kind;
        match item {
            Item::Value(agg) => {
                // Off rows do nothing; the menu stays open.
                let off = self
                    .controls
                    .upgrade()
                    .is_some_and(|ctl| matches!(ctl.read(cx).aggregate_state(&name, kind, agg, cx), ValueState::Off(_)));
                if !off {
                    _ = self.controls.update(cx, |this, cx| this.activate_aggregate(name, agg, window, cx));
                }
            }
            item => {
                cx.emit(DismissEvent);
                let controls = self.controls.clone();
                window.defer(cx, move |window, cx| {
                    _ = controls.update(cx, |this, cx| this.column_item(c, item, window, cx));
                });
            }
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.items(cx).len();
        match event.keystroke.key.as_str() {
            "up" => self.selected = self.selected.checked_sub(1).unwrap_or(count.saturating_sub(1)),
            "down" => self.selected = if self.selected + 1 >= count { 0 } else { self.selected + 1 },
            "enter" | "space" => self.activate(self.selected, window, cx),
            "escape" => cx.emit(DismissEvent),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for ColumnMenu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let items = self.items(cx);
        let controls = self.controls.upgrade();
        let filtered = controls.as_ref().is_some_and(|c| !c.read(cx).applied.filters.is_empty());
        let at = controls.as_ref().and_then(|c| c.read(cx).aggregates_at(&self.name, cx));
        let mut rows: Vec<gpui_kit::AnyElement> = Vec::new();
        for (ix, (item, text)) in items.into_iter().enumerate() {
            let selected = ix == self.selected;
            match item {
                Item::Value(agg) => {
                    let state = controls.as_ref().map_or(ValueState::Idle, |c| c.read(cx).aggregate_state(&self.name, self.kind, agg, cx));
                    if agg == Aggregate::Count {
                        rows.push(div().my_1().h(gpui_kit::px(1.)).bg(theme.border).into_any_element());
                    }
                    let me = cx.entity().downgrade();
                    rows.push(
                        ValueRow::new(format!("value-{agg:?}"), text, self.name.clone())
                            .state(state)
                            .selected(selected)
                            .on_activate(move |window, cx| {
                                _ = me.update(cx, |this, cx| {
                                    this.selected = ix;
                                    this.activate(ix, window, cx);
                                });
                            })
                            .into_any_element(),
                    );
                }
                _ => {
                    if item == Item::Hide || item == Item::CopyName {
                        rows.push(div().my_1().h(gpui_kit::px(1.)).bg(theme.border).into_any_element());
                    }
                    rows.push(
                        h_flex()
                            .id(SharedString::from(format!("column-item-{ix}")))
                            // 28 px, as tall as a ValueRow (Jnana's rem is 15 px).
                            .h(rems(28. / 15.))
                            .px_2()
                            .mx_1()
                            .rounded(theme.radius)
                            .items_center()
                            .text_sm()
                            .text_color(theme.popover_foreground)
                            .when(selected, |d| d.bg(theme.accent))
                            .hover(|s| s.bg(theme.accent))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.selected = ix;
                                this.activate(ix, window, cx);
                            }))
                            .child(SharedString::from(text))
                            .into_any_element(),
                    );
                }
            }
        }
        let mut footer = ValueFooter::new(filtered);
        if let Some(at) = at {
            footer = footer.at(at);
        }
        v_flex()
            .id("column-menu")
            .key_context("ColumnMenu")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            // Esc closes the menu, never cancels the tab's run behind it.
            .on_action(cx.listener(|_, _: &jnana_ui::actions::CancelRun, _, cx| cx.emit(DismissEvent)))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            .w(rems(16.))
            .py_1()
            .bg(theme.popover)
            .border_1()
            .border_color(theme.border)
            .rounded(theme.radius)
            .shadow_md()
            .children(rows)
            .child(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_says_two_words_at_most() {
        assert_eq!(short_error("ERROR: canceling statement due to statement timeout"), "Timed out");
        assert_eq!(short_error("ERROR: permission denied for table orders"), "Not allowed");
        assert_eq!(short_error("ERROR: numeric field overflow"), "Overflow");
        assert_eq!(short_error("ERROR: syntax error at or near"), "Failed");
        for s in ["Timed out", "Not allowed", "Overflow", "Failed", "Cancelled"] {
            assert!(s.split_whitespace().count() <= 2);
        }
    }

    /// Values are kept per table and the rows a view shows: a sort or a
    /// pin shares them, a filter doesn't.
    #[test]
    fn values_are_kept_by_the_rows_they_count() {
        let q = jnana_db::sql::TableQuery::default();
        let rows = TableView::new(&q, None, Vec::new(), Vec::new(), Vec::new());
        let mut pinned = rows.clone();
        pinned.pinned = vec!["id".into()];
        assert_eq!(value_key("t", &rows, "qty", Aggregate::Sum), value_key("t", &pinned, "qty", Aggregate::Sum));
        let mut filtered = rows.clone();
        filtered.filters = vec![jnana_db::sql::Filter::new("qty", "int4", jnana_db::sql::FilterOp::Ge, "2")];
        assert_ne!(value_key("t", &rows, "qty", Aggregate::Sum), value_key("t", &filtered, "qty", Aggregate::Sum));
        assert_ne!(value_key("t", &rows, "qty", Aggregate::Sum), value_key("t", &rows, "qty", Aggregate::Count));
    }
}

/// A value run in flight: its handle once started (dropping it cancels),
/// and the task waiting for it.
pub(super) type RunningAggregate = (Option<RunHandle>, Task<()>);

/// The open menu, where its ⌄ is, and its dismissal.
pub(super) type OpenColumnMenu = (Entity<ColumnMenu>, Bounds<Pixels>, Subscription);
