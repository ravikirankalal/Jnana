//! The filter popover of a table query bar: "Where All of / Any of these
//! conditions", one row per condition (typed column, operators by type,
//! value), "+ Add condition" and Apply.
//!
//! Not here: the button that opens it, what stands over it in a table tab and
//! a query tab's pills (`render`), or what applying does to the query
//! (`ResultsControls::query_changed`).

use super::*;
use jnana_ui::system::SegmentedChoice;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterPanelEvent {
    Apply { filters: Vec<Filter>, any: bool },
    /// The row of a condition the query already had was removed: a table tab
    /// takes it out of its query at once.
    Removed(Filter),
}

struct Condition {
    id: usize,
    /// The column by name: `columns` are the last result's, and change (a
    /// grouping stopped), so a position would name another column.
    column: String,
    op: FilterOp,
    value: Entity<InputState>,
    value2: Entity<InputState>,
    /// The filter of the query the row was loaded from, if it was.
    applied: Option<Filter>,
    _subscriptions: [Subscription; 2],
}

/// "Where All of / Any of these conditions": one row per condition (typed
/// column, operators by type, value), "+ Add condition" and Apply.
#[derive(Default)]
pub struct FilterPanel {
    pub(super) columns: Vec<Column>,
    /// The table's engine, for what "contains" can search there.
    pub(super) engine: Option<jnana_db::Engine>,
    conditions: Vec<Condition>,
    any: bool,
    next_id: usize,
    problem: Option<SharedString>,
    focus: Option<gpui_kit::FocusHandle>,
    /// Why there are no columns, when the table's load failed.
    failed: Option<SharedString>,
}

impl EventEmitter<FilterPanelEvent> for FilterPanel {}

impl FilterPanel {
    /// Fills the panel from `filters`, adding a new condition on `add` (a
    /// column name) or, with no conditions at all, on the first column.
    pub fn load(&mut self, filters: &[Filter], any: bool, add: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        self.conditions.clear();
        self.any = any;
        self.problem = None;
        for f in filters {
            self.push(f.column.clone(), f.op, &f.value, &f.value2, window, cx);
            if let Some(row) = self.conditions.last_mut() {
                row.applied = Some(f.clone());
            }
        }
        let add = add.and_then(|name| self.column(name)).map(|c| c.name.clone());
        // With no columns known yet there is nothing to make a condition on:
        // one comes with them ([`Self::arrive`]).
        if !self.columns.is_empty() && (add.is_some() || self.conditions.is_empty()) {
            self.add_condition(add, window, cx);
        }
        cx.notify();
    }

    /// The columns of the rows that came. An `open` panel that had none to
    /// offer starts its first condition; the rows there already keep what was
    /// typed in them.
    pub(super) fn arrive(&mut self, columns: Vec<Column>, engine: Option<jnana_db::Engine>, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let waited = self.columns.is_empty() && !columns.is_empty();
        self.columns = columns;
        self.engine = engine;
        self.failed = None;
        if open && waited && self.conditions.is_empty() {
            self.add_condition(None, window, cx);
        }
        // An open popover looks its conditions' columns up again.
        cx.notify();
    }

    /// The table's load failed with `why` (`None`: it didn't).
    pub(super) fn set_failed(&mut self, why: Option<SharedString>, cx: &mut Context<Self>) {
        if self.failed != why {
            self.failed = why;
            cx.notify();
        }
    }

    fn column(&self, name: &str) -> Option<&Column> {
        self.columns.iter().find(|c| c.name == name)
    }

    /// A new condition on `column`, or on the first one.
    fn add_condition(&mut self, column: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let column = column.or_else(|| self.columns.first().map(|c| c.name.clone())).unwrap_or_default();
        let op = self.column(&column).map(|c| FilterKind::of(&c.type_name).default_op()).unwrap_or(FilterOp::Eq);
        self.push(column, op, "", "", window, cx);
        if let Some(c) = self.conditions.last() {
            c.value.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    fn push(&mut self, column: String, op: FilterOp, value: &str, value2: &str, window: &mut Window, cx: &mut Context<Self>) {
        let input = |v: &str, window: &mut Window, cx: &mut Context<Self>| {
            let v = v.to_string();
            cx.new(|cx| InputState::new(window, cx).placeholder("Value").default_value(v))
        };
        let value = input(value, window, cx);
        let value2 = input(value2, window, cx);
        let on_enter = |this: &mut Self, _: &Entity<InputState>, e: &InputEvent, _: &mut Window, cx: &mut Context<Self>| {
            if matches!(e, InputEvent::PressEnter { .. }) {
                this.apply(cx);
            }
        };
        let subscriptions = [cx.subscribe_in(&value, window, on_enter), cx.subscribe_in(&value2, window, on_enter)];
        self.next_id += 1;
        self.conditions.push(Condition { id: self.next_id, column, op, value, value2, applied: None, _subscriptions: subscriptions });
    }

    /// Keeps the keyboard in the panel when what held it has gone (a removed
    /// row, a removed chip over it), so Esc still closes the popover.
    pub(super) fn hold_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.get_or_insert_with(|| cx.focus_handle()).focus(window, cx);
    }

    fn kind(&self, column: &str) -> FilterKind {
        self.column(column).map(|c| FilterKind::of(&c.type_name)).unwrap_or(FilterKind::Text)
    }

    /// The type of `row`'s column: the result's, else, for the query's own
    /// condition still on its column, the one it was applied with. `None`:
    /// the column is not there to filter on.
    fn type_of<'a>(&'a self, row: &'a Condition) -> Option<&'a str> {
        let applied = row.applied.as_ref().filter(|f| f.column == row.column);
        self.column(&row.column).map(|c| c.type_name.as_str()).or_else(|| applied.map(|f| f.type_name.as_str()))
    }

    /// The conditions as filters; the first problem stops Apply.
    fn collect(&self, cx: &App) -> Result<Vec<Filter>, String> {
        let mut out = Vec::with_capacity(self.conditions.len());
        for c in &self.conditions {
            let Some(type_name) = self.type_of(c) else {
                return Err(format!("{} is not a column of these results", c.column));
            };
            let f = Filter {
                column: c.column.clone(),
                type_name: type_name.to_string(),
                op: c.op,
                value: c.value.read(cx).value().to_string(),
                value2: c.value2.read(cx).value().to_string(),
            };
            if let Some(problem) = f.problem() {
                return Err(problem);
            }
            if matches!(f.op, FilterOp::Contains | FilterOp::NotContains)
                && self.engine.is_some_and(|e| !jnana_db::sql::can_search(e, &f.type_name))
            {
                return Err(format!("“Contains” can’t search a {} column", f.type_name));
            }
            out.push(f);
        }
        Ok(out)
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        match self.collect(cx) {
            Ok(filters) => {
                self.problem = None;
                cx.emit(FilterPanelEvent::Apply { filters, any: self.any });
            }
            Err(problem) => self.problem = Some(problem.into()),
        }
        cx.notify();
    }
}

impl Render for FilterPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let any = self.any;
        let mut rows = v_flex().gap_2();
        for (ix, cond) in self.conditions.iter().enumerate() {
            let type_name = self.type_of(cond);
            let kind = type_name.map(FilterKind::of).unwrap_or(FilterKind::Text);
            let searchable = type_name.is_none_or(|t| self.engine.is_none_or(|e| jnana_db::sql::can_search(e, t)));
            // Where Apply would refuse it: an applied condition still works
            // while its column isn't among these results (a grouping).
            let gone = type_name.is_none();
            let col_name = cond.column.clone();
            let me = cx.entity().downgrade();
            let columns: Vec<(String, &'static str)> =
                self.columns.iter().map(|c| (c.name.clone(), FilterKind::of(&c.type_name).glyph())).collect();
            let selected_col = cond.column.clone();
            // 28 px controls, as the board's popover.
            let column_picker = Button::new(("filter-column", cond.id))
                .outline()
                .small()
                .h(rems(1.8667))
                .w(rems(12.))
                .accessibility_label("Column")
                .child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .w(rems(1.0667))
                                .flex_none()
                                .font_family(theme.mono_font_family.clone())
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(kind.glyph()),
                        )
                        .child(div().flex_1().min_w_0().truncate().child(SharedString::from(col_name)))
                        .child(Icon::new(IconName::ChevronDown).xsmall()),
                )
                .dropdown_menu(move |mut menu: PopupMenu, _, _| {
                    for (name, glyph) in columns.iter() {
                        let me = me.clone();
                        let picked = name.clone();
                        menu = menu.item(
                            PopupMenuItem::new(format!("{glyph}  {name}")).checked(*name == selected_col).on_click(move |_, _, cx| {
                                _ = me.update(cx, |this, cx| {
                                    let kind = this.kind(&picked);
                                    if let Some(cond) = this.conditions.get_mut(ix) {
                                        cond.column = picked.clone();
                                        if !kind.operators().contains(&Some(cond.op)) {
                                            cond.op = kind.default_op();
                                        }
                                    }
                                    cx.notify();
                                });
                            }),
                        );
                    }
                    menu.scrollable(true)
                });
            let me = cx.entity().downgrade();
            let current_op = cond.op;
            let op_picker = Button::new(("filter-op", cond.id))
                .outline()
                .small()
                .h(rems(1.8667))
                .w(rems(8.6667))
                .accessibility_label("Operator")
                .child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .when(!current_op.is_word(kind), |d| d.font_family(theme.mono_font_family.clone()))
                                .child(current_op.label(kind)),
                        )
                        .child(Icon::new(IconName::ChevronDown).xsmall()),
                )
                .dropdown_menu(move |menu: PopupMenu, window, _| {
                    // 160 px, the check after the label, as the board's menu.
                    let mut menu =
                        menu.check_side(gpui_kit::component::Side::Right).min_w(rems(10.6667).to_pixels(window.rem_size()));
                    let offered = kind.operators().iter().filter(|op| searchable || !matches!(op, Some(FilterOp::Contains | FilterOp::NotContains)));
                    for op in offered {
                        match op {
                            None => menu = menu.separator(),
                            Some(op) => {
                                let op = *op;
                                let me = me.clone();
                                menu = menu.item(PopupMenuItem::new(op.label(kind)).checked(op == current_op).on_click(
                                    move |_, _, cx| {
                                        _ = me.update(cx, |this, cx| {
                                            if let Some(cond) = this.conditions.get_mut(ix) {
                                                cond.op = op;
                                            }
                                            cx.notify();
                                        });
                                    },
                                ));
                            }
                        }
                    }
                    menu
                });
            let value_input = |input: &Entity<InputState>, id: &'static str| {
                div().flex_1().min_w_0().child(
                    Input::new(input)
                        .id((id, cond.id))
                        .small()
                        .h(rems(1.8667))
                        .aria_label("Value")
                        .font_family(theme.mono_font_family.clone()),
                )
            };
            rows = rows.child(
                h_flex()
                    .id(("filter-condition", cond.id))
                    .gap_2()
                    .items_center()
                    .child(column_picker)
                    .when(gone, |this| {
                        let said = "Not in these results";
                        this.child(div().id(("filter-gone", cond.id)).test_support().aria_label(said).flex_none().text_xs().text_color(theme.warning).child(said))
                    })
                    .child(op_picker)
                    .when(cond.op.takes_value(), |this| this.child(value_input(&cond.value, "filter-value")))
                    .when(cond.op == FilterOp::Between, |this| {
                        this.child(div().text_xs().text_color(theme.muted_foreground).child("and"))
                            .child(value_input(&cond.value2, "filter-value-2"))
                    })
                    .when(!cond.op.takes_value(), |this| this.child(div().flex_1()))
                    .child(
                        jnana_ui::IconButton::new(format!("remove-condition-{}", cond.id), AppIcon::Close, "Remove condition")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if ix < this.conditions.len() {
                                    let row = this.conditions.remove(ix);
                                    this.hold_keyboard(window, cx);
                                    if let Some(filter) = row.applied {
                                        cx.emit(FilterPanelEvent::Removed(filter));
                                    }
                                }
                                cx.notify();
                            })),
                    ),
            );
        }
        let focus = self.focus.get_or_insert_with(|| cx.focus_handle()).clone();
        v_flex()
            .id("filter-rows")
            .track_focus(&focus)
            // 560 px less the popover's padding, as the board's popover.
            .w(rems(35.7333))
            .gap_2()
            .child(
                h_flex()
                    .h(rems(1.8667))
                    .gap_2()
                    .items_center()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("Where")
                    .child({
                        let entity = cx.entity().downgrade();
                        SegmentedChoice::new("filter-match", usize::from(any), move |ix, _, cx| {
                            _ = entity.update(cx, |this, cx| {
                                this.any = ix == 1;
                                cx.notify();
                            });
                        })
                        .option("All of")
                        .option("Any of")
                    })
                    .child("these conditions"),
            )
            .child(rows)
            // No columns to offer: why, in place of a condition on nothing.
            .when(self.columns.is_empty(), |this| {
                let said = self.failed.clone().unwrap_or_else(|| "The columns aren’t known yet.".into());
                this.child(div().id("filter-no-columns").test_support().aria_label(said.clone()).max_w(rems(24.)).text_xs().text_color(theme.muted_foreground).child(said))
            })
            .when_some(self.problem.clone(), |this, problem| {
                this.child(div().id("filter-problem").text_xs().text_color(theme.danger).child(problem))
            })
            .child(
                h_flex()
                    .pt_1()
                    .justify_between()
                    .items_center()
                    .child(
                        jnana_ui::IconButton::labelled("add-condition", AppIcon::Add, "Add condition")
                            .when(self.columns.is_empty(), |b| b.disabled_because("no columns to filter yet"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add_condition(None, window, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("apply-filters")
                            .primary()
                            .xsmall()
                            .label("Apply")
                            .disabled(self.columns.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| this.apply(cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
    use gpui_kit::{AppContext as _, TestAppContext, VisualTestContext};

    use super::*;

    /// Opened before any rows: it says the columns aren't known, marks nothing
    /// as missing, and takes them when they come, keeping what was typed.
    #[gpui_kit::test]
    fn the_columns_are_taken_when_they_come(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (handle, panel) = cx.update(|cx| gpui_kit::open_window(Default::default(), cx, |_, cx| cx.new(|_| FilterPanel::default()))).expect("open the test window");
        let mut vcx = VisualTestContext::from_window(handle, cx);
        let columns = || vec![Column::new("id", "int4"), Column::new("email", "text")];
        let found = |vcx: &mut VisualTestContext| {
            vcx.run_until_parked();
            vcx.update(|window, cx| {
                window.render_frame(cx);
                (window.try_find("filter-no-columns").is_some(), window.try_find(("filter-value", 1usize)).is_some(), window.try_find(("filter-gone", 1usize)).is_some())
            })
        };
        panel.update_in(&mut vcx, |panel, window, cx| panel.load(&[], false, None, window, cx));
        assert_eq!(found(&mut vcx), (true, false, false), "no condition on nothing");
        panel.update_in(&mut vcx, |panel, window, cx| panel.arrive(columns(), None, true, window, cx));
        assert_eq!(found(&mut vcx), (false, true, false), "the first condition, on the first column");
        vcx.update(|window, cx| {
            window.render_frame(cx);
            window.input("7", cx);
        });
        vcx.run_until_parked();
        // The rows come again: what was typed stays.
        panel.update_in(&mut vcx, |panel, window, cx| panel.arrive(columns(), None, true, window, cx));
        let typed = panel.read_with(&vcx, |panel, cx| panel.collect(cx).expect("a condition").pop().map(|f| (f.column, f.value)));
        assert_eq!(typed, Some(("id".to_string(), "7".to_string())));
    }

    /// A grouped table's results hold the grouped column and the count only:
    /// a condition already applied still works and says nothing; one not yet
    /// applied, on a column that isn't there, is marked, as Apply refuses it.
    #[gpui_kit::test]
    fn only_a_condition_apply_would_refuse_says_it_is_not_in_the_results(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (handle, panel) = cx.update(|cx| gpui_kit::open_window(Default::default(), cx, |_, cx| cx.new(|_| FilterPanel::default()))).expect("open the test window");
        let mut vcx = VisualTestContext::from_window(handle, cx);
        panel.update_in(&mut vcx, |panel, window, cx| {
            panel.columns = vec![Column::new("id", "int4"), Column::new("email", "text")];
            panel.load(&[Filter::new("id", "int4", FilterOp::Eq, "1")], false, Some("email"), window, cx);
            // Grouped by another column.
            panel.columns = vec![Column::new("name", "text"), Column::new("count", "int8")];
            cx.notify();
        });
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.render_frame(cx);
            assert!(window.try_find(("filter-gone", 1usize)).is_none(), "applied: it works");
            assert!(window.try_find(("filter-gone", 2usize)).is_some(), "not applied: Apply refuses it");
        });
        let refused = panel.read_with(&vcx, |panel, cx| panel.collect(cx).err());
        assert_eq!(refused.as_deref(), Some("email is not a column of these results"));
    }
}
