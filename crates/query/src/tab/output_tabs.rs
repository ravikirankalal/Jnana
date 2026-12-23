//! Which output is in front (phase 29): Activity, one of the last run's
//! results, or the plan; and the row of tabs that says and picks it.
//!
//! Not here: what each shows (`log_ui`, `output_ui`), the run that decides
//! which comes forward ([`super::run`]).

use gpui_kit::{Context, SharedString, Window};
use jnana_ui::system::ResultTabs;

use super::{OutputBody, OutputKind, PanelSize, QueryTab, StatementOutput};

impl QueryTab {
    /// Activity is in front of the results.
    pub fn activity_front(&self) -> bool {
        self.activity_front
    }

    /// Brings Activity forward, unfolding a hidden panel; the keyboard stays.
    pub(super) fn front_activity(&mut self, cx: &mut Context<Self>) {
        if !self.activity_front || self.panel == PanelSize::Collapsed {
            self.log.switched = Some(std::time::Instant::now());
        }
        self.activity_front = true;
        self.output_kind = OutputKind::Results;
        if self.panel == PanelSize::Collapsed {
            self.panel = PanelSize::Normal;
        }
        cx.notify();
    }

    /// Activity forward, with the keyboard in it.
    pub fn show_activity(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.front_activity(cx);
        self.log.focus.focus(window, cx);
    }

    /// ⌘J: to Activity, and again back to the result.
    pub fn toggle_activity(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.activity_front || self.panel == PanelSize::Collapsed {
            self.show_activity(window, cx);
            return;
        }
        self.activity_front = false;
        self.log.find = None;
        let focus = gpui_kit::Focusable::focus_handle(&*self, cx);
        focus.focus(window, cx);
        cx.notify();
    }

    /// The outputs that have a result tab, in order, with their names: the
    /// ones with rows. After a failed run, the earlier rows the tab kept,
    /// named with their time.
    fn result_outputs(&self) -> Vec<(Option<usize>, SharedString, &StatementOutput)> {
        let name = |output: &StatementOutput, ix: usize| -> SharedString {
            if let Some(table) = &self.table {
                return table.target.name().clone();
            }
            let at = output.statement.unwrap_or(ix);
            match output.statement.and_then(|n| self.statements.get(n)).and_then(|s| s.name()) {
                Some(name) => name.to_string().into(),
                None => format!("Statement {}", at + 1).into(),
            }
        };
        if self.stale
            && let Some(kept) = &self.kept
        {
            let mut label = name(kept, 0).to_string();
            if let Some(at) = &self.rows_at {
                label = format!("{label} · from {at}");
            }
            return vec![(None, label.into(), kept)];
        }
        self.outputs.iter().enumerate().filter(|(_, o)| matches!(o.body, OutputBody::Rows(_))).map(|(ix, o)| (Some(ix), name(o, ix), o)).collect()
    }

    /// The tab in front, as `ResultTabs` numbers them (0 is Activity; past
    /// the last: none of them).
    fn selected_result_tab(&self) -> usize {
        if self.activity_front {
            return 0;
        }
        let results = self.result_outputs();
        if self.output_kind == OutputKind::Plan {
            return results.len() + 1;
        }
        results.iter().position(|(ix, ..)| ix.is_none_or(|ix| ix == self.selected_output)).map_or(usize::MAX, |at| at + 1)
    }

    /// Chooses tab `n` of the row: Activity, the `n`th result, or after them
    /// the plan.
    pub fn select_result_tab(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        if n == 0 {
            self.show_activity(window, cx);
            return;
        }
        let results = self.result_outputs();
        let count = results.len();
        let picked = results.get(n - 1).map(|(ix, ..)| *ix);
        self.activity_front = false;
        self.log.find = None;
        match picked {
            Some(ix) => {
                if let Some(ix) = ix {
                    self.select_output(ix, window, cx);
                }
                self.set_output_kind(OutputKind::Results, cx);
            }
            None if n == count + 1 && self.plan.is_some() => self.set_output_kind(OutputKind::Plan, cx),
            None => cx.notify(),
        }
    }

    /// The row of tabs, without what stands at its right end.
    pub(super) fn result_tabs(&mut self, cx: &mut Context<Self>) -> ResultTabs {
        let statements = self.log_count(cx);
        let selected = self.selected_result_tab();
        let me = cx.entity().downgrade();
        let mut tabs = ResultTabs::new("output-kind", selected, move |n, window, cx| {
            _ = me.update(cx, |this, cx| this.select_result_tab(n, window, cx));
        })
        .statements(statements);
        if self.running.is_some() {
            tabs = tabs.running();
        } else if self.outputs.iter().any(|o| matches!(o.body, OutputBody::Error)) {
            tabs = tabs.failed();
        }
        for (_, name, output) in self.result_outputs() {
            if let OutputBody::Rows(table) = &output.body {
                tabs = tabs.result(name, table.read(cx).delegate().row_count());
            }
        }
        if self.plan.is_some() {
            tabs = tabs.view("Plan");
        }
        tabs
    }
}
