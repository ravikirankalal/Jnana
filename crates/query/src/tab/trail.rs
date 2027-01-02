//! A table tab's stops (docs/PHASE33.md): the tables it went through by
//! foreign key, each with its query, outputs and [`ResultsControls`], swapped
//! together with the tab's own fields; going to one, adding one, and the trail
//! line over the query.
//!
//! The rules that keep a swap safe: a stop with open changes, an agent's card
//! or a statement of an edit in flight is not left before that is settled, so
//! the other stops hold nothing but what was read; and a run's events go to
//! the stop it was started on ([`QueryTab::in_stop`]), never to the one on
//! show.
//!
//! Not here: how the line looks (`jnana_ui::system::Trail`), following a key
//! (`crate::table_query`), stepping from the keyboard (the app's).

use gpui_kit::AnyElement;
use jnana_db::sql::{Filter, FilterKind, FilterOp};
use jnana_ui::system::{Trail, TrailStop};

use super::*;
use crate::table_query::{Leaving, ResultsControls};
use crate::table_state::TableState as BarState;

/// The most stops a trail keeps; the start is always among them.
const KEPT_STOPS: usize = 20;

/// One table on the way.
pub struct TableStop {
    /// Kept while the stop is, whatever is dropped around it.
    id: u64,
    target: TableTarget,
    /// What following asked for, in words, and the filters it said.
    said: Option<(SharedString, Vec<Filter>)>,
    /// What it holds while another is on show.
    parked: Option<Box<Parts>>,
}

impl TableStop {
    pub fn target(&self) -> &TableTarget {
        &self.target
    }
}

/// A table tab's stops and which is on show; empty in a query tab.
#[derive(Default)]
pub(super) struct TableTrail {
    stops: Vec<TableStop>,
    at: usize,
    last_id: u64,
}

impl TableTrail {
    pub(super) fn start(target: TableTarget) -> Self {
        Self { stops: vec![TableStop { id: 1, target, said: None, parked: None }], at: 0, last_id: 1 }
    }
}

/// The tab's fields that belong to the table on show.
struct Parts {
    table: Option<TableTab>,
    results_ui: Entity<ResultsControls>,
    controls_sub: Option<Subscription>,
    outputs: Vec<StatementOutput>,
    selected_output: usize,
    selected_set: usize,
    kept: Option<StatementOutput>,
    rows_at: Option<SharedString>,
    stale: bool,
    rows_rolled_back: bool,
    rows_commit_unknown: bool,
    messages: Vec<Message>,
    run_kind: Option<RunKind>,
    run_base: Option<usize>,
    table_subscription: Option<Subscription>,
    run_when_shown: bool,
}

/// A condition as the trail says it: `id = 118`, `status = 'held'`.
pub(crate) fn condition(filter: &Filter) -> String {
    let kind = filter.kind();
    let op = match filter.op {
        FilterOp::Eq => "=",
        FilterOp::Ne => "≠",
        op => op.label(kind),
    };
    let column = &filter.column;
    if !filter.op.takes_value() {
        return format!("{column} {op}");
    }
    match (filter.op, kind) {
        (FilterOp::Between, _) | (_, FilterKind::Number | FilterKind::Bool) => format!("{column} {op} {}", filter.value_label()),
        _ => format!("{column} {op} '{}'", filter.value),
    }
}

impl QueryTab {
    /// The table the tab is: where its trail started. The title begins with
    /// it, and it is what restore, reopen and "one tab per table" go by.
    /// `None` for a regular query tab.
    pub fn home_target(&self) -> Option<&TableTarget> {
        self.trail.stops.first().map(|s| &s.target)
    }

    /// The trail's tables, the start first; empty in a query tab.
    pub fn stops(&self) -> &[TableStop] {
        &self.trail.stops
    }

    /// Which of [`Self::stops`] is on show.
    pub fn stop_at(&self) -> usize {
        self.trail.at
    }

    /// Names the stop on show for as long as the trail keeps it (0 in a
    /// query tab): what an agent saw is compared by it.
    pub fn stop_id(&self) -> u64 {
        self.trail.stops.get(self.trail.at).map_or(0, |s| s.id)
    }

    /// Whether the stop on show can be left with nothing to ask or answer.
    pub fn may_leave_stop(&self, cx: &App) -> bool {
        let controls = self.results_ui.read(cx);
        !controls.has_pending_changes(cx)
            && !controls.is_sending_edits()
            && !controls.agent_asking()
            && self.confirming.is_none()
            && self.delete_ask.is_none()
    }

    /// The title a table tab derives: "orders", or "orders › customers"
    /// while a followed table is on show.
    pub(super) fn trail_title(&self) -> Option<SharedString> {
        let home = self.home_target()?;
        match self.table_target().filter(|_| self.trail.at > 0) {
            Some(here) => Some(format!("{} › {}", home.name(), here.name()).into()),
            None => Some(home.name().clone()),
        }
    }

    /// The home table's query bar, for the session to keep.
    pub(super) fn home_table_state(&self, cx: &App) -> Option<BarState> {
        self.table.as_ref()?;
        self.controls_of(0)?.read(cx).table_state()
    }

    fn controls_of(&self, ix: usize) -> Option<&Entity<ResultsControls>> {
        let stop = self.trail.stops.get(ix)?;
        match &stop.parked {
            Some(parts) => Some(&parts.results_ui),
            None => (ix == self.trail.at).then_some(&self.results_ui),
        }
    }

    /// Goes to `target`, filtered by `filters`, as a stop after the one on
    /// show; those after it are dropped. `said` is how the trail names its
    /// rows. Open changes are asked about first.
    pub fn follow_to(&mut self, target: TableTarget, filters: Vec<Filter>, said: impl Into<SharedString>, window: &mut Window, cx: &mut Context<Self>) {
        if self.table.is_none() {
            return;
        }
        let said = said.into();
        let focus = self.focus_handle.contains_focused(window, cx);
        // Written down once it happens, after any question about open changes.
        let followed = move |tab: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            jnana_connections::acts::by_user(cx.entity_id(), jnana_connections::acts::Did::Followed, cx);
            tab.push_stop(target, filters, said, focus, window, cx)
        };
        self.leave_stop(followed, window, cx);
    }

    /// Shows stop `ix` as it was left; nothing runs. Open changes on the one
    /// on show are asked about first.
    pub fn go_to_stop(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.trail.stops.get(ix).map(|s| s.id).filter(|_| ix != self.trail.at) else { return };
        let focus = self.focus_handle.contains_focused(window, cx);
        let moved = move |tab: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            jnana_connections::acts::by_user(cx.entity_id(), jnana_connections::acts::Did::Stepped, cx);
            tab.show_stop(id, focus, window, cx)
        };
        self.leave_stop(moved, window, cx);
    }

    /// The table before the one on show. False at the start, where the key
    /// means the previous tab.
    pub fn step_back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(ix) = self.trail.at.checked_sub(1) else { return false };
        self.go_to_stop(ix, window, cx);
        true
    }

    /// The table after the one on show. False at the end.
    pub fn step_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let ix = self.trail.at + 1;
        if ix >= self.trail.stops.len() {
            return false;
        }
        self.go_to_stop(ix, window, cx);
        true
    }

    fn leave_stop<F>(&mut self, then: F, window: &mut Window, cx: &mut Context<Self>)
    where
        F: FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    {
        // The card is about these rows: it is answered where it can be read.
        if self.results_ui.read(cx).agent_asking() {
            window.push_notification(Notification::info("Answer the agent’s card first: it is about these rows."), cx);
            return;
        }
        if self.confirming.is_some() || self.delete_ask.is_some() {
            return;
        }
        self.results_ui.update(cx, |c, cx| c.close_cell(cx));
        if self.results_ui.read(cx).has_pending_changes(cx) {
            let tab = cx.entity().downgrade();
            self.results_ui.update(cx, |c, cx| {
                c.confirm_leave(
                    Leaving::Table,
                    move |_, window, cx| window.defer(cx, move |window, cx| _ = tab.update(cx, |tab, cx| tab.leave_stop(then, window, cx))),
                    window,
                    cx,
                )
            });
            return;
        }
        if self.results_ui.read(cx).is_sending_edits() {
            window.push_notification(Notification::info("A statement of yours is still running here. Try again when it ends."), cx);
            return;
        }
        then(self, window, cx);
    }

    /// What can't wait on a table that is leaving the screen ends or is
    /// handed back.
    fn put_away(&mut self, cx: &mut Context<Self>) {
        self.context_menu = None;
        // A read not yet sent goes when its table is next shown.
        let waited = self.waiting.is_some() || self.pending.is_some();
        // The keyboard goes with the table gone to, not back into this one.
        self.results_ui.update(cx, |c, _| c.drop_held_rows());
        self.end_wait(cx);
        self.pending = None;
        if waited && self.outputs.is_empty() {
            self.run_when_shown = true;
        }
        if let Some(wait) = self.awaiting_reconnect.as_mut() {
            wait.run_again = false;
        }
        self.agent_table_run = None;
        // A page on its way could not be seen or stopped from another table.
        if let Some(said) = self.results_ui.update(cx, |c, cx| c.put_away(cx)) {
            self.messages.push(Message::new(Tone::Info, said, None));
        }
    }

    fn swap_parts(&mut self, parts: &mut Parts) {
        use std::mem::swap;
        swap(&mut self.table, &mut parts.table);
        swap(&mut self.results_ui, &mut parts.results_ui);
        swap(&mut self.controls_sub, &mut parts.controls_sub);
        swap(&mut self.outputs, &mut parts.outputs);
        swap(&mut self.selected_output, &mut parts.selected_output);
        swap(&mut self.selected_set, &mut parts.selected_set);
        swap(&mut self.kept, &mut parts.kept);
        swap(&mut self.rows_at, &mut parts.rows_at);
        swap(&mut self.stale, &mut parts.stale);
        swap(&mut self.rows_rolled_back, &mut parts.rows_rolled_back);
        swap(&mut self.rows_commit_unknown, &mut parts.rows_commit_unknown);
        swap(&mut self.messages, &mut parts.messages);
        swap(&mut self.run_kind, &mut parts.run_kind);
        swap(&mut self.run_base, &mut parts.run_base);
        swap(&mut self.table_subscription, &mut parts.table_subscription);
        swap(&mut self.run_when_shown, &mut parts.run_when_shown);
    }

    /// Puts stop `ix` on the tab's fields and the one there away.
    fn switch_to(&mut self, ix: usize) {
        let Some(mut parts) = self.trail.stops.get_mut(ix).and_then(|s| s.parked.take()) else { return };
        self.swap_parts(&mut parts);
        self.trail.stops[self.trail.at].parked = Some(parts);
        self.trail.at = ix;
    }

    /// Runs `f` with the tab's fields being stop `id`'s: what arrives for a
    /// stop that isn't on show lands there. A stop the trail dropped takes
    /// nothing.
    pub(super) fn in_stop(&mut self, id: u64, cx: &mut Context<Self>, f: impl FnOnce(&mut Self, &mut Context<Self>)) {
        if id == self.stop_id() {
            f(self, cx);
            return;
        }
        let Some(ix) = self.trail.stops.iter().position(|s| s.id == id) else { return };
        let Some(mut parts) = self.trail.stops[ix].parked.take() else { return };
        self.swap_parts(&mut parts);
        f(self, cx);
        self.swap_parts(&mut parts);
        self.trail.stops[ix].parked = Some(parts);
    }

    /// Whether the run going is of the table on show.
    pub(super) fn running_here(&self) -> bool {
        self.running.as_ref().is_some_and(|r| r.stop == self.stop_id())
    }

    /// Ends the table read going, at once: its stop keeps the rows that came
    /// and says they are not all.
    pub(super) fn drop_table_run(&mut self, by: CancelledBy, cx: &mut Context<Self>) {
        let Some(mut run) = self.running.take() else { return };
        let own = by == CancelledBy::User && self.run_by.is_none();
        let word = if own { "Cancelled" } else { "Stopped" };
        if let Some(handle) = run.handle.take() {
            // The drop cancels; Activity names who asked.
            handle.closed_by(by);
        }
        let stop = run.stop;
        drop(run);
        self.in_stop(stop, cx, |this, cx| {
            for output in &mut this.outputs {
                match &output.body {
                    OutputBody::Rows(table) if table.read(cx).delegate().fetched_rows() > 0 => {
                        table.update(cx, |t, cx| {
                            ResultsGrid::end_fetch(t, Fetch::Stopped, cx);
                            cx.notify();
                        });
                    }
                    _ => output.body = OutputBody::Error,
                }
                output.error = Some(format!("{word} before the end."));
            }
            this.messages.push(Message::new(Tone::Info, word, None).with_problem(messages::Problem::CancelRequested));
            this.results_ui.update(cx, |c, cx| {
                c.own_cancel = own;
                c.table_run_failed(cx);
                c.read_done(cx);
                // Kept arrows die with their run.
                c.drop_held_rows();
            });
        });
        cx.emit(QueryTabEvent::RunningChanged);
        cx.notify();
    }

    fn show_stop(&mut self, id: u64, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.trail.stops.iter().position(|s| s.id == id).filter(|&ix| ix != self.trail.at) else { return };
        // A table that shows no rows has no grid for the keyboard to have
        // been in: it goes back into the one gone to.
        let in_grid = self.grid_has_focus(window, cx) || self.selected_table().is_none();
        self.put_away(cx);
        self.switch_to(ix);
        self.came_back = true;
        self.arrived(focus, in_grid, window, cx);
    }

    fn push_stop(&mut self, target: TableTarget, filters: Vec<Filter>, said: SharedString, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.connection(cx) else { return };
        let in_grid = self.grid_has_focus(window, cx);
        // Its read takes the connection from one still going.
        self.drop_table_run(CancelledBy::User, cx);
        self.put_away(cx);
        // A reconnect under way loads the table now on show.
        if let Some(wait) = self.awaiting_reconnect.as_mut() {
            wait.run_again = true;
        }
        // The tables ahead were another way; they hold only what was read.
        self.trail.stops.truncate(self.trail.at + 1);

        let engine = ConnectionRegistry::global(cx).read(cx).profile(connection).map_or(Engine::DEFAULT, |p| p.engine);
        let tab = cx.weak_entity();
        let results_ui = cx.new(|cx| ResultsControls::new(tab, Some(connection), window, cx));
        let controls_sub = cx.observe(&results_ui, |_, _, cx| cx.notify());
        let bar = BarState { filters: filters.clone(), ..BarState::default() };
        let sql = results_ui.update(cx, |c, cx| {
            c.set_table(engine, target.schema(), target.name(), cx);
            c.set_behind();
            c.set_tab_focus(self.focus_handle.clone());
            c.apply_table_state(&bar, cx)
        });
        let Some(sql) = sql else { return };
        let parts = Parts {
            table: Some(TableTab { target: target.clone(), sql: sql.into() }),
            results_ui,
            controls_sub: Some(controls_sub),
            outputs: Vec::new(),
            selected_output: 0,
            selected_set: 0,
            kept: None,
            rows_at: None,
            stale: false,
            rows_rolled_back: false,
            rows_commit_unknown: false,
            messages: Vec::new(),
            run_kind: None,
            run_base: None,
            table_subscription: None,
            run_when_shown: false,
        };
        self.trail.last_id += 1;
        let id = self.trail.last_id;
        self.trail.stops.push(TableStop { id, target, said: Some((said, filters)), parked: Some(Box::new(parts)) });
        self.switch_to(self.trail.stops.len() - 1);
        if self.trail.stops.len() > KEPT_STOPS {
            // The start stays: the oldest after it goes.
            self.trail.stops.remove(1);
            self.trail.at -= 1;
        }
        self.came_back = false;
        // You followed the key: this load is yours.
        self.table_run_yours = true;
        self.queue_table_run(window, cx);
        self.arrived(focus, in_grid, window, cx);
    }

    fn grid_has_focus(&self, window: &Window, cx: &App) -> bool {
        // Or is on its way there, the grid not drawn yet.
        self.selected_table().is_some_and(|t| t.read(cx).focus_handle(cx).is_focused(window) || t.read(cx).delegate().awaits_keys())
    }

    /// Another table is on show: the tab's name, the app and the keyboard
    /// follow it.
    fn arrived(&mut self, focus: bool, in_grid: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.activity_front = false;
        self.opened.leave();
        self.update_title(cx);
        cx.emit(QueryTabEvent::StopChanged);
        cx.notify();
        if focus {
            // The tab has the keyboard until the grid gone to is drawn.
            let tab_focus = self.focus_handle.clone();
            tab_focus.focus(window, cx);
            if let Some(table) = self.selected_table().filter(|_| in_grid) {
                table.update(cx, |t, cx| {
                    t.delegate_mut().take_keys_when_drawn(tab_focus);
                    cx.notify();
                });
            }
        }
    }

    /// The tab moved to another connection: the stops not on show forget
    /// their rows, which were the old one's, and load again when shown.
    pub(super) fn forget_other_stops(&mut self) {
        for parts in self.trail.stops.iter_mut().filter_map(|s| s.parked.as_mut()) {
            parts.outputs.clear();
            parts.kept = None;
            parts.messages.clear();
            parts.selected_output = 0;
            parts.selected_set = 0;
            parts.rows_at = None;
            parts.stale = false;
            parts.run_kind = None;
            parts.table_subscription = None;
            parts.run_when_shown = true;
        }
    }

    /// The trail over the query, once a key has been followed.
    pub(super) fn render_trail(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.trail.stops.len() < 2 {
            return None;
        }
        let tab = cx.entity().downgrade();
        let mut trail = Trail::new("table-trail", self.trail.at, move |ix, window, cx| {
            _ = tab.update(cx, |tab, cx| tab.go_to_stop(ix, window, cx));
        });
        let home = self.home_target()?.schema();
        for (ix, stop) in self.trail.stops.iter().enumerate() {
            // Another schema than the start's is named.
            let name = match stop.target.schema() {
                schema if schema == home => stop.target.name().clone(),
                schema => format!("{schema}.{}", stop.target.name()).into(),
            };
            let filters = &self.controls_of(ix)?.read(cx).query().filters;
            let rows = match (&stop.said, filters.as_slice()) {
                (Some((said, then)), now) if then.as_slice() == now => Some(said.clone()),
                (_, []) => None,
                (_, [one]) => Some(condition(one).into()),
                (_, many) => Some(format!("{} filters", many.len()).into()),
            };
            let said = TrailStop::new(name);
            trail = trail.stop(match rows {
                Some(rows) => said.rows(rows),
                None => said,
            });
        }
        Some(trail.into_any_element())
    }
}
