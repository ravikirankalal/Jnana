//! The filter popover of a table query bar: "Where All of / Any of these
//! conditions", one row per condition (typed column, operators by type,
//! value), "+ Add condition" and Apply.
//!
//! Not here: the bar's pills and the "+ Filter" button that open it (`render`),
//! or what applying does to the query (`ResultsControls::query_changed`).

use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterPanelEvent {
    Apply { filters: Vec<Filter>, any: bool },
}

struct Condition {
    id: usize,
    /// Data column in `columns`.
    column: usize,
    op: FilterOp,
    value: Entity<InputState>,
    value2: Entity<InputState>,
    _subscriptions: [Subscription; 2],
}

/// "Where All of / Any of these conditions": one row per condition (typed
/// column, operators by type, value), "+ Add condition" and Apply.
#[derive(Default)]
pub struct FilterPanel {
    pub(super) columns: Vec<Column>,
    conditions: Vec<Condition>,
    any: bool,
    next_id: usize,
    problem: Option<SharedString>,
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
            let column = self.columns.iter().position(|c| c.name == f.column).unwrap_or(0);
            self.push(column, f.op, &f.value, &f.value2, window, cx);
        }
        let add = add.and_then(|name| self.columns.iter().position(|c| c.name == name));
        if add.is_some() || self.conditions.is_empty() {
            self.add_condition(add.unwrap_or(0), window, cx);
        }
        cx.notify();
    }

    fn add_condition(&mut self, column: usize, window: &mut Window, cx: &mut Context<Self>) {
        let op = self.columns.get(column).map(|c| FilterKind::of(&c.type_name).default_op()).unwrap_or(FilterOp::Eq);
        self.push(column, op, "", "", window, cx);
        if let Some(c) = self.conditions.last() {
            c.value.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    fn push(&mut self, column: usize, op: FilterOp, value: &str, value2: &str, window: &mut Window, cx: &mut Context<Self>) {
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
        self.conditions.push(Condition { id: self.next_id, column, op, value, value2, _subscriptions: subscriptions });
    }

    fn kind(&self, column: usize) -> FilterKind {
        self.columns.get(column).map(|c| FilterKind::of(&c.type_name)).unwrap_or(FilterKind::Text)
    }

    /// The conditions as filters; the first problem stops Apply.
    fn collect(&self, cx: &App) -> Result<Vec<Filter>, String> {
        let mut out = Vec::with_capacity(self.conditions.len());
        for c in &self.conditions {
            let Some(col) = self.columns.get(c.column) else { continue };
            let f = Filter {
                column: col.name.clone(),
                type_name: col.type_name.clone(),
                op: c.op,
                value: c.value.read(cx).value().to_string(),
                value2: c.value2.read(cx).value().to_string(),
            };
            if let Some(problem) = f.problem() {
                return Err(problem);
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
        let segment = |id: &'static str, label: &'static str, on: bool| {
            Button::new(id)
                .ghost()
                .xsmall()
                .label(label)
                .selected(on)
                .when(on, |b| b.bg(theme.background).text_color(theme.foreground).font_weight(FontWeight::MEDIUM))
                .when(!on, |b| b.text_color(theme.muted_foreground))
        };
        let mut rows = v_flex().gap_2();
        for (ix, cond) in self.conditions.iter().enumerate() {
            let kind = self.kind(cond.column);
            let col_name = self.columns.get(cond.column).map(|c| c.name.clone()).unwrap_or_default();
            let me = cx.entity().downgrade();
            let columns: Vec<(String, &'static str)> =
                self.columns.iter().map(|c| (c.name.clone(), FilterKind::of(&c.type_name).glyph())).collect();
            let selected_col = cond.column;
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
                    for (c, (name, glyph)) in columns.iter().enumerate() {
                        let me = me.clone();
                        menu = menu.item(
                            PopupMenuItem::new(format!("{glyph}  {name}")).checked(c == selected_col).on_click(move |_, _, cx| {
                                _ = me.update(cx, |this, cx| {
                                    let kind = this.kind(c);
                                    if let Some(cond) = this.conditions.get_mut(ix) {
                                        cond.column = c;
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
                    for op in kind.operators() {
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
                    .child(op_picker)
                    .when(cond.op.takes_value(), |this| this.child(value_input(&cond.value, "filter-value")))
                    .when(cond.op == FilterOp::Between, |this| {
                        this.child(div().text_xs().text_color(theme.muted_foreground).child("and"))
                            .child(value_input(&cond.value2, "filter-value-2"))
                    })
                    .when(!cond.op.takes_value(), |this| this.child(div().flex_1()))
                    .child(
                        Button::new(("remove-condition", cond.id))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Close)
                            .accessibility_label("Remove condition")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if ix < this.conditions.len() {
                                    this.conditions.remove(ix);
                                }
                                cx.notify();
                            })),
                    ),
            );
        }
        v_flex()
            .id("filter-rows")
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
                    .child(
                        h_flex()
                            .id("filter-match")
                            .gap(px(2.))
                            .p(px(2.))
                            .rounded(theme.radius)
                            .bg(theme.muted)
                            .child(segment("filter-all", "All of", !any).on_click(cx.listener(|this, _, _, cx| {
                                this.any = false;
                                cx.notify();
                            })))
                            .child(segment("filter-any", "Any of", any).on_click(cx.listener(|this, _, _, cx| {
                                this.any = true;
                                cx.notify();
                            }))),
                    )
                    .child("these conditions"),
            )
            .child(rows)
            .when_some(self.problem.clone(), |this, problem| {
                this.child(div().id("filter-problem").text_xs().text_color(theme.danger).child(problem))
            })
            .child(
                h_flex()
                    .pt_1()
                    .justify_between()
                    .items_center()
                    .child(
                        Button::new("add-condition")
                            .ghost()
                            .xsmall()
                            .icon(AppIcon::Add)
                            .label("Add condition")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add_condition(0, window, cx);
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
