//! Explain and the Plan output: asking the server for a plan through the
//! session's gate, holding the last plan, and its receipt line (planning and
//! execution time, the Tree / Raw switch).
//!
//! Not here: running statements ([`super::run`]), drawing the plan's tree
//! (`crate::plan`), the output bar around the receipt ([`super::output_ui`]).

use super::*;

impl QueryTab {
    /// Shows an execution plan in the Plan output (Explain / Explain analyze
    /// call this once `Connection::explain` lands).
    pub fn show_plan(&mut self, plan: Plan, window: &mut Window, cx: &mut Context<Self>) {
        let grid = PlanGrid::new(&plan.root);
        let table = cx.new(|cx| TableState::new(grid, window, cx).row_selectable(true).col_movable(false).sortable(false));
        self.plan = Some(PlanView {
            table,
            raw: plan.raw.into(),
            analyzed: plan.analyzed,
            planning_ms: plan.planning_ms,
            execution_ms: plan.execution_ms,
            show_raw: false,
        });
        self.output_kind = OutputKind::Plan;
        self.activity_front = false;
        cx.notify();
    }

    /// Explains the selection, else the statement at the cursor. With
    /// `analyze` the server runs it; a statement that may write asks first
    /// (the server also refuses writes outside a transaction).
    pub fn explain(&mut self, analyze: bool, window: &mut Window, cx: &mut Context<Self>) {
        // Not in a table tab: Open as query, then Explain (phase 22).
        if self.is_table_tab() {
            return;
        }
        // Nor does its wait stand under the last run's agent (one of the
        // agent's going or waiting keeps its name).
        if !self.is_running() && !self.is_waiting_for_connection() && self.confirming.is_none() {
            self.run_by = None;
            self.run_by_you = true;
        }
        // Explain is yours alone: never tagged with an agent's step here.
        let req = RunRequest { who: jnana_db::Who::You, ..self.run_request(cx) };
        self.explain_with(analyze, req, window, cx);
    }

    /// Explains through the session's gate: EXPLAIN ANALYZE of a statement
    /// that may write asks first (yes explains again with the token), and
    /// is refused where it can't be undone.
    fn explain_with(&mut self, analyze: bool, req: RunRequest, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_completions(cx);
        if self.running.is_some() || self.explaining.is_some() || self.is_paging(cx) {
            return;
        }
        if self.refuses_runs(cx).is_some() {
            self.say_not_run(cx);
            return;
        }
        let Some(id) = self.connection(cx) else {
            self.show_problem("Choose a connection first", Some("Pick one in the sidebar, or add one with “New connection…”.".into()), cx);
            return;
        };
        let connections = ConnectionRegistry::global(cx);
        if connections.read(cx).connection(id).is_none() {
            self.show_problem("Not connected", Some("Connect, then explain again.".into()), cx);
            if !matches!(connections.read(cx).status(id), ConnStatus::Connecting) {
                connections.update(cx, |c, cx| c.connect(id, jnana_connections::Asked::ByItself, cx));
            }
            return;
        }
        // A token belongs to a session: one asked before waiting for a
        // connection is not sent; after the wait, the expectations are those
        // of the connection the tab got.
        let statement = self.cursor_statement;
        let Some(lease) = self.lease_or_wait(id, statement, window, cx, move |this, window, cx| {
            let req = RunRequest { token: None, who: jnana_db::Who::You, ..this.run_request(cx) };
            this.explain_with(analyze, req, window, cx)
        }) else {
            return;
        };
        let connection: Arc<UserSession> = (*lease).clone();
        self.last_session = Some(SessionKey::new(id, connection.id));
        let (stmt, range) = {
            let editor = self.editor.read(cx);
            let text = editor.value().to_string();
            let selection = editor.selected_range();
            let range = if selection.is_empty() {
                jnana_db::sql::statement_at(&text, editor.cursor(), connection.engine())
            } else {
                Some(selection)
            };
            let Some(range) = range else { return };
            (text[range.clone()].trim().to_string(), Some(range))
        };
        if stmt.is_empty() {
            return;
        }
        if self.unreadable(&stmt) {
            self.messages = vec![Message::new(Tone::Error, "Not sent", Some(crate::UNREADABLE_STATEMENT.into()))];
            self.push_not_sent(super::not_sent::jnana_problem("Not sent", Some(crate::UNREADABLE_STATEMENT)), cx);
            cx.notify();
            return;
        }
        match range {
            Some(range) => {
                let color = cx.theme().primary.opacity(0.1);
                self.ran_range.set(vec![RangeDecoration::new(range).with_style(RangeDecorationStyle::Fill).with_color(color)], cx);
            }
            None => self.ran_range.clear(cx),
        }
        let sql = stmt.clone();
        let (expect_epoch, expect_txn) = (req.expect_epoch, req.expect_txn);
        let (handle, work) = connection.start_explain(&sql, analyze, req);
        self.explain_run = Some(handle);
        self.explaining = Some(cx.spawn_in(window, async move |this, cx| {
            let result = work.await.unwrap_or_else(|e| Err(anyhow::anyhow!(e)));
            _ = this.update_in(cx, |this, window, cx| {
                this.explaining = None;
                this.explain_run = None;
                match result {
                    Ok(Gated::Ran(plan)) => this.show_plan(plan, window, cx),
                    Ok(Gated::Refused(refusal)) => {
                        this.messages.clear();
                        this.show_refusal(&refusal, cx);
                        // Reconnect only: the tab's last run is not this Explain.
                        if let Some(m) = this.messages.last_mut() {
                            m.offers_run_again = false;
                        }
                    }
                    Ok(Gated::NeedsConfirmation(confirmation)) => {
                        let tab = cx.entity().downgrade();
                        this.ask_confirmation(confirmation, window, cx, |_, _| {}, move |token, window, cx| {
                            _ = tab.update(cx, |tab, cx| {
                                let req = RunRequest { token: Some(token), expect_epoch, expect_txn, who: jnana_db::Who::You, ..tab.source_request() };
                                tab.explain_with(analyze, req, window, cx);
                            });
                        });
                    }
                    Err(e) => {
                        let what = if analyze { "Explain analyze failed" } else { "Explain failed" };
                        this.show_driver_problem(what, jnana_db::Speaker::Driver, format!("{e:#}"), None, cx);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn on_explain(&mut self, _: &ExplainStatement, window: &mut Window, cx: &mut Context<Self>) {
        self.connect_pressed(cx);
        self.explain(false, window, cx);
    }

    pub(super) fn on_explain_analyze(&mut self, _: &ExplainAnalyze, window: &mut Window, cx: &mut Context<Self>) {
        self.connect_pressed(cx);
        self.explain(true, window, cx);
    }

    /// The person pressed Explain: a connection not opened yet connects as
    /// theirs.
    fn connect_pressed(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.connection(cx) {
            ConnectionRegistry::global(cx).update(cx, |c, cx| c.connect_pressed(id, cx));
        }
    }

    fn toggle_raw_plan(&mut self, cx: &mut Context<Self>) {
        if let Some(plan) = self.plan.as_mut() {
            plan.show_raw = !plan.show_raw;
            cx.notify();
        }
    }

    /// "Planning 0.12 ms | Execution 3.40 ms" and the Tree/Raw switch.
    pub(super) fn render_plan_receipt(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let plan = self.plan.as_ref()?;
        let theme = cx.theme().clone();
        let figure = |label: &'static str, ms: f64| {
            let (value, unit) = split_duration(&fmt::duration(Duration::from_secs_f64(ms.max(0.0) / 1000.0)));
            h_flex()
                .gap_1()
                .child(label)
                .child(div().font_family(theme.mono_font_family.clone()).text_color(theme.foreground).child(value))
                .child(unit)
        };
        let divider = || div().w(px(1.)).h(rems(0.875)).bg(theme.border);
        let mut row = h_flex().gap_3().text_xs().text_color(theme.muted_foreground);
        let mut first = true;
        for (label, ms) in [("Planning", plan.planning_ms), ("Execution", plan.execution_ms)] {
            if let Some(ms) = ms {
                if !first {
                    row = row.child(divider());
                }
                row = row.child(figure(label, ms));
                first = false;
            }
        }
        if !plan.analyzed {
            if !first {
                row = row.child(divider());
            }
            row = row.child("Estimated, not run");
        }
        Some(
            row.child(
                Button::new("plan-raw")
                    .small()
                    .outline()
                    .label(if plan.show_raw { "Tree" } else { "Raw" })
                    .tooltip(if plan.show_raw { "Show the plan as a tree" } else { "Show the plan as the server returned it" })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_raw_plan(cx))),
            ),
        )
    }
}
