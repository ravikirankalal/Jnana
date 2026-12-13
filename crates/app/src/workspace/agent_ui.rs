//! Agent mode in the window (phase 9, docs/PHASE9.md; the panel redrawn in
//! phase 20, docs/PHASE20.md): the Agent panel in the side panel, the
//! terminals' Agent mode switch and Step chips. It draws and routes; the
//! record is `AgentSteps`, the mode is `AgentMode`, and the list's words,
//! states, filters and layout are `crate::agent_log`.
//!
//! Phase 20 (canvas "Jnana phase 20: agent activity", approved): one row
//! of at most two lines per activity, never SQL; the selected row opens its
//! detail and one "Show in Terminal N". Selecting moves nothing; Show in
//! Terminal (↵, a double-click) brings the terminal forward, scrolled to the
//! block, which lights for a moment (the arrival flash).

use std::collections::{HashMap, HashSet};

use gpui_kit::AppContext as _;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Entity, EntityId, FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, rems,
};
use jnana_terminal::{RunBy, TerminalTab};
use jnana_ui::{Accent, AgentMark, AppIcon, EmptyState, Stamp, StatusDot, Tone, YouMark, divider};
use uuid::Uuid;

use super::{SidebarView, Workspace};
use crate::agent_log::{self, Facts, Filter, Ink, Item, Line, State, Who};
use crate::agent_mode::AgentMode;
use crate::agent_steps::{AgentSteps, Entry};
use crate::agents::code::RunHeadFacts;

/// Where an activity happened, or waits: a terminal (and its block), or a
/// file tab.
#[derive(Clone)]
pub(super) enum Target {
    Terminal(Entity<TerminalTab>, Option<u64>),
    File(EntityId),
}

/// The panel's list state: the filter in front, the long runs the user
/// unfolded, and an entry to bring into view on the next draw.
#[derive(Default)]
pub(super) struct LogState {
    pub filter: Filter,
    /// Code runs over 10 steps the user unfolded ("Show N more").
    pub runs_unfolded: HashSet<u64>,
    /// An entry to bring into view on the next draw (it was selected).
    pub scroll_to: std::cell::Cell<Option<usize>>,
}

/// The list as drawn, read once: its lines, its items, and each run's head.
struct ListView {
    lines: Vec<Line>,
    items: Vec<Item>,
    heads: HashMap<u64, RunHeadFacts>,
    /// The entries of the agent's waiting card and delete card (past the
    /// record's end).
    extra: usize,
}

impl Workspace {
    /// Agent mode, Preferences or the record changed: every terminal's
    /// switch follows, and the Agent page closes where the mode went off.
    pub(super) fn sync_agent_mode(&mut self, cx: &mut Context<Self>) {
        let available = AgentMode::available(cx);
        for (connection, tab) in self.terminals.clone() {
            let mode = available.then(|| AgentMode::is_on(connection, cx));
            tab.update(cx, |t, cx| t.set_agent_mode(mode, cx));
            // Always allow follows Preferences (chips, automatic commits).
            crate::agents::allow::sync_tab(&tab, cx);
        }
        // Agent mode went off: the page shows again by default next time.
        self.agent_page_closed.retain(|c| AgentMode::is_on(*c, cx));
        cx.notify();
    }

    /// The header switch of a terminal on `connection`.
    pub(super) fn set_agent_mode(&mut self, connection: Uuid, on: bool, cx: &mut Context<Self>) {
        if on != AgentMode::is_on(connection, cx) {
            let title = format!("You turned agent mode {}", if on { "on" } else { "off" });
            AgentSteps::global(cx).update(cx, |s, cx| s.push(connection, Entry::presence(RunBy::You, None, title, ""), cx));
        }
        if on {
            AgentMode::set(connection, true, cx);
        } else {
            // Always allow: the user's off holds until Jnana quits.
            AgentMode::turn_off_by_user(connection, cx);
        }
        if on {
            self.show_sidebar_view(SidebarView::Agent, cx);
        } else {
            self.end_agent_mode(connection, cx);
        }
    }

    /// Agent mode went off (decision 2): what the agent runs stops, its ask
    /// and question end.
    pub(super) fn end_agent_mode(&mut self, connection: Uuid, cx: &mut Context<Self>) {
        for tab in self.terminals_of(connection) {
            // Its write waiting for Run it is cancelled: it never runs.
            crate::agents::cancel_approvals(&tab, "agent mode was turned off", cx);
            tab.update(cx, |t, cx| {
                if t.agent().is_some() {
                    t.cancel(cx);
                    t.withdraw_requests(cx);
                }
            });
        }
        // "Claude Code stopped", after "You turned agent mode off".
        let steps = AgentSteps::global(cx);
        steps.update(cx, |s, cx| {
            s.stopped(connection, cx);
            s.end(connection, cx);
        });
    }

    /// The tab an agent acts in comes to the front, every time: an agent
    /// never works in a tab the user can't see (the user's rule). Nothing
    /// moves, and focus stays, when it is in front already.
    pub(crate) fn show_agent_file(&mut self, tab: &Entity<jnana_query::QueryTab>, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_tab() == Some(tab) {
            return;
        }
        self.show_tab(tab.entity_id(), window, cx);
    }

    /// The query tab showing `path` on `connection`, opening it (in front)
    /// when none does.
    pub(crate) fn open_agent_file(&mut self, connection: Uuid, path: &std::path::Path, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<jnana_query::QueryTab>> {
        self.open_script(connection, path, window, cx);
        self.conns.get(connection).and_then(|c| c.all().find(|q| crate::scripts::tab_file(q, cx).as_deref() == Some(path)).cloned())
    }

    /// 17l `open_file` with no path: a new untitled query tab on
    /// `connection` (as ⌘T), held by `agent`, in front.
    pub(crate) fn open_agent_untitled(&mut self, connection: Uuid, agent: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<jnana_query::QueryTab>> {
        jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(connection)?;
        self.open_conn_tab(connection, window, cx);
        jnana_connections::ConnectionRegistry::global(cx).update(cx, |c, cx| c.set_active(connection, cx));
        let tab = cx.new(|cx| jnana_query::QueryTab::new_agent_untitled(connection, agent, window, cx));
        self.add_tab(connection, tab.clone(), window, cx);
        Some(tab)
    }

    /// 17l `open_table`: the table's tab on `connection` (one per table and
    /// connection: an open one is brought forward and reused), held by
    /// `agent`. Whether it was opened now.
    pub(crate) fn open_agent_table(
        &mut self,
        connection: Uuid,
        schema: &str,
        name: &str,
        agent: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(Entity<jnana_query::QueryTab>, bool)> {
        jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(connection)?;
        let target = jnana_query::TableTarget::new(schema.to_string(), name.to_string());
        let existing = self.conns.get(connection).and_then(|c| c.all().find(|q| q.read(cx).table_target() == Some(&target)).cloned());
        if let Some(tab) = existing {
            self.open_table_tab(connection, schema.to_string().into(), name.to_string().into(), window, cx);
            return Some((tab, false));
        }
        self.open_conn_tab(connection, window, cx);
        jnana_connections::ConnectionRegistry::global(cx).update(cx, |c, cx| c.set_active(connection, cx));
        let tab = cx.new(|cx| jnana_query::QueryTab::new_agent_table(connection, target, agent, window, cx));
        self.add_tab(connection, tab.clone(), window, cx);
        Some((tab, true))
    }

    /// Query tabs the agent may read: those on connections in agent mode.
    pub(crate) fn shared_files(&self, cx: &gpui_kit::App) -> Vec<Entity<jnana_query::QueryTab>> {
        self.conns
            .tabs()
            .iter()
            .filter(|c| AgentMode::is_on(c.id, cx))
            .flat_map(|c| c.all().cloned().collect::<Vec<_>>())
            .collect()
    }

    pub(crate) fn show_agent_tab(&mut self, tab: &Entity<TerminalTab>, window: &mut Window, cx: &mut Context<Self>) {
        let connection = tab.read(cx).connection();
        if self.conns.active_id() == Some(connection) && self.conns.front_other() == Some(tab.entity_id().as_u64()) {
            return;
        }
        self.select_terminal(tab, window, cx);
    }

    /// A Step chip, a block's label, the query tab's step chip (EP4): the
    /// Agent panel with that step selected and its detail open. Nothing
    /// else moves: the user came from where it happened.
    pub(super) fn show_agent_step(&mut self, connection: Uuid, step: u32, window: &mut Window, cx: &mut Context<Self>) {
        let steps = AgentSteps::global(cx);
        let Some(ix) = steps.read(cx).step_entry(connection, step) else { return };
        self.agent_log.filter = Filter::All;
        self.agent_page_closed.remove(&connection);
        self.show_sidebar_view(SidebarView::Agent, cx);
        self.select_agent_entry(connection, ix, cx);
        self.agent_list_focus.focus(window, cx);
    }

    /// The same as [`Self::show_agent_step`] (phase 20: the detail always
    /// says what the agent was told; there is no exact answer to open).
    pub fn show_agent_step_answer(&mut self, connection: Uuid, step: u32, window: &mut Window, cx: &mut Context<Self>) {
        self.show_agent_step(connection, step, window, cx);
    }

    /// Whether "Show agent activity" has a page to show: the connection in
    /// front is in agent mode (the palette offers the command only then).
    pub fn agent_activity_available(&self, cx: &App) -> bool {
        self.conns.active_id().is_some_and(|c| AgentMode::is_on(c, cx))
    }

    /// ⌘⇧A, the palette's Show agent activity (EP1): the panel, its list
    /// focused for ↑↓ ↵ Esc; the step waiting for the user selected when
    /// one waits.
    pub(super) fn open_agent_activity(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.conns.active_id().filter(|c| AgentMode::is_on(*c, cx)) else { return };
        self.agent_page_closed.remove(&connection);
        self.show_sidebar_view(SidebarView::Agent, cx);
        if let Some(ix) = self.agent_waiting_entry(connection, cx) {
            self.agent_log.filter = Filter::All;
            self.select_agent_entry(connection, ix, cx);
        }
        self.agent_list_focus.focus(window, cx);
        cx.notify();
    }

    /// The status bar's agent pill, the macOS notification (EP4, EP5): the
    /// panel with the step waiting for the user selected, its terminal in
    /// front and its block flashed. Without a waiting step, the panel alone.
    pub(crate) fn open_agent_waiting(&mut self, connection: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if !AgentMode::is_on(connection, cx) {
            return;
        }
        self.agent_page_closed.remove(&connection);
        self.show_sidebar_view(SidebarView::Agent, cx);
        if let Some(ix) = self.agent_waiting_entry(connection, cx) {
            self.agent_log.filter = Filter::All;
            self.select_agent_entry(connection, ix, cx);
            self.show_agent_entry_in_place(connection, ix, window, cx);
        }
        cx.notify();
    }

    /// The status bar's agent pill (EP4): the connection whose agent waits
    /// for the user's OK or Commit, else the front connection's agent.
    pub(super) fn open_agent_from_pill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let waiting = AgentSteps::try_global(cx).and_then(|s| {
            let s = s.read(cx);
            s.waiting_ok().map(|(c, _, _)| c).or_else(|| s.waiting_commit().map(|(c, _)| c))
        });
        let Some(connection) = waiting.or_else(|| self.front_connection()) else { return };
        if self.conns.active_id() != Some(connection) && self.conns.get(connection).is_some() {
            jnana_connections::ConnectionRegistry::global(cx).update(cx, |c, cx| c.set_active(connection, cx));
        }
        self.open_agent_waiting(connection, window, cx);
    }

    /// The step waiting for the user on `connection`, else none.
    pub(super) fn agent_waiting_entry(&self, connection: Uuid, cx: &App) -> Option<usize> {
        let view = self.agent_list(connection, cx);
        view.lines.iter().rev().find(|l| l.row.state == Some(State::Waiting)).map(|l| l.ix)
    }

    /// Selecting an entry selects it, and nothing else moves (phase 20:
    /// it used to bring its terminal forward).
    pub(super) fn select_agent_entry(&mut self, connection: Uuid, ix: usize, cx: &mut Context<Self>) {
        self.agent_log.scroll_to.set(Some(ix));
        AgentSteps::global(cx).update(cx, |s, cx| {
            s.selected = Some((connection, ix));
            cx.notify();
        });
        cx.notify();
    }

    /// Esc on the list: no row selected.
    fn clear_agent_selection(&mut self, cx: &mut Context<Self>) {
        AgentSteps::global(cx).update(cx, |s, cx| {
            s.selected = None;
            cx.notify();
        });
        cx.notify();
    }

    /// Where entry `ix` happened, or waits: its terminal and block, or its
    /// file; past the record, the waiting card's terminal or the delete
    /// card's file.
    pub(super) fn agent_target(&self, connection: Uuid, ix: usize, cx: &App) -> Option<Target> {
        let steps = AgentSteps::try_global(cx)?;
        let record = steps.read(cx);
        let entries = record.entries(connection);
        if let Some(e) = entries.get(ix) {
            if let Some(file) = e.file.as_ref().and_then(|f| f.upgrade()) {
                return Some(Target::File(file.entity_id()));
            }
            // A waiting write's entry: its card is in its terminal.
            return e.tab.as_ref().and_then(|t| t.upgrade()).map(|t| Target::Terminal(t, e.block));
        }
        if ix == entries.len() {
            return self.terminals_of(connection).into_iter().find(|t| t.read(cx).approval_summary().is_some()).map(|t| Target::Terminal(t, None));
        }
        self.all_query_tabs().into_iter().find(|f| f.read(cx).connection(cx) == Some(connection) && f.read(cx).delete_asking().is_some()).map(|f| Target::File(f.entity_id()))
    }

    /// Show in Terminal N (its button, ↵, a double-click; EP6–EP8): the
    /// terminal comes forward scrolled to the block, which flashes; a file
    /// step's file tab comes forward.
    pub(super) fn show_agent_entry_in_place(&mut self, connection: Uuid, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        match self.agent_target(connection, ix, cx) {
            Some(Target::File(id)) => self.show_tab(id, window, cx),
            Some(Target::Terminal(tab, block)) => {
                self.select_terminal(&tab, window, cx);
                if let Some(block) = block {
                    tab.update(cx, |t, cx| {
                        t.arrive_at_block(block, cx);
                    });
                }
            }
            None => {}
        }
        cx.notify();
    }

    /// The list's filter in front ("All", "Needs you", "Changes", "Problems").
    pub fn agent_log_tab(&self) -> &'static str {
        self.agent_log.filter.label()
    }

    /// The list for `connection`: each entry read once into its row, the
    /// waiting card's and the delete card's rows, the layout under the
    /// filter, and the runs' heads.
    fn agent_list(&self, connection: Uuid, cx: &App) -> ListView {
        let Some(steps) = AgentSteps::try_global(cx) else { return ListView { lines: Vec::new(), items: Vec::new(), heads: HashMap::new(), extra: 0 } };
        let (selected, entries) = {
            let record = steps.read(cx);
            (record.selected.filter(|(c, _)| *c == connection).map(|(_, ix)| ix), record.entries(connection).to_vec())
        };
        let agent = super::agent_status_ui::connected_agent(connection, cx).unwrap_or_else(|| "Agent".to_string());
        let mut lines = self.agent_lines(connection, &agent, &entries, cx);
        let mut extra = 0;
        if let Some(line) = self.waiting_write_line(connection, &agent, entries.len(), &mut lines, cx) {
            lines.push(line);
            extra += 1;
        }
        if let Some(line) = self.waiting_delete_line(connection, &agent, entries.len() + 1, cx) {
            lines.push(line);
            extra += 1;
        }
        // Each step's run, read once.
        let mut heads: HashMap<u64, RunHeadFacts> = HashMap::new();
        let mut run_of: HashMap<usize, u64> = HashMap::new();
        for l in &lines {
            if let Some(head) = l.step.and_then(|s| crate::agents::code::run_of_step(connection, s, cx)) {
                run_of.insert(l.ix, head.id.0);
                heads.entry(head.id.0).or_insert(head);
            }
        }
        let items = agent_log::layout(&lines, self.agent_log.filter, |l| run_of.get(&l.ix).copied(), &self.agent_log.runs_unfolded, selected);
        ListView { lines, items, heads, extra }
    }

    /// Each entry of the record, read once into what its row shows. The
    /// user's own runs are left out: they are in the results' Activity and
    /// the terminal itself.
    fn agent_lines(&self, connection: Uuid, agent: &str, entries: &[Entry], cx: &App) -> Vec<Line> {
        let record = AgentSteps::try_global(cx);
        let now = chrono::Local::now();
        let engine = jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.engine).unwrap_or(jnana_db::Engine::DEFAULT);
        entries
            .iter()
            .enumerate()
            .filter(|(_, e)| !(e.by == RunBy::You && e.block.is_some()))
            .map(|(ix, e)| {
                let tab = e.tab.as_ref().and_then(|t| t.upgrade());
                let block = tab.as_ref().and_then(|t| e.block.and_then(|id| t.read(cx).block_facts(id, cx)));
                let file = e.file.as_ref().and_then(|f| f.upgrade());
                // The record keeps the program (the key); the panel says the
                // registered name (QA).
                let actor = match e.actor.as_deref() {
                    Some(program) => crate::agents::shown_name(Some(connection), program, cx),
                    None => agent.to_string(),
                };
                // "Terminal 2", not "Claude Code · Terminal 2": the mark says who.
                let place = match (&file, &tab) {
                    (Some(file), _) => Some(file_label(file, cx)),
                    (None, Some(tab)) => Some(agent_log::tab_label(tab.read(cx).title().as_ref(), &actor)),
                    _ => None,
                };
                let who = match e.by {
                    RunBy::Agent | RunBy::Assisted => Who::Agent(actor.clone()),
                    RunBy::You => Who::You,
                    RunBy::Jnana => Who::Jnana,
                };
                let told = record.as_ref().and_then(|s| s.read(cx).told(connection, ix).map(|t| (t.sub.clone(), t.answer.clone(), t.failed)));
                let at = record.as_ref().and_then(|s| s.read(cx).entry_time(connection, ix)).unwrap_or(now);
                let facts = Facts {
                    who,
                    step: e.step,
                    reason: e.reason.clone(),
                    // "Claude Code connected" was recorded by program; the
                    // line leads with the name.
                    title: match e.actor.as_deref().and_then(|p| e.title.strip_prefix(&format!("{p} "))) {
                        Some(rest) => format!("{actor} {rest}"),
                        None => e.title.clone(),
                    },
                    name: e.name.clone(),
                    tag: e.tag.clone(),
                    outcome: e.outcome.clone().unwrap_or_default(),
                    sql: e.sql.clone().unwrap_or_default(),
                    engine,
                    queries: e.queries.iter().map(|(n, _)| n.clone()).collect(),
                    repeat: e.repeat,
                    told,
                    place,
                    clock: at.format("%H:%M:%S").to_string(),
                    block,
                    agent: actor,
                };
                Line::new(ix, at, facts)
            })
            .collect()
    }

    /// A write of the agent's waiting for the user's OK on its card: its
    /// own step's row turns into the waiting row ("Answer in Terminal 2");
    /// without a step, a row of its own (returned).
    fn waiting_write_line(&self, connection: Uuid, agent: &str, ix: usize, lines: &mut [Line], cx: &App) -> Option<Line> {
        let engine = jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.engine).unwrap_or(jnana_db::Engine::DEFAULT);
        self.terminals_of(connection).into_iter().find_map(|tab| {
            let w = tab.read(cx).approval_summary()?;
            let place = agent_log::tab_label(tab.read(cx).title().as_ref(), agent);
            let dry = matches!(w.kind, jnana_terminal::ApprovalKind::DryRun);
            let sentence = w.question.as_ref().filter(|_| !dry).map_or_else(|| w.line.clone(), |q| format!("{} {}", q.title, q.description));
            let entry = w.step.and_then(|step| AgentSteps::try_global(cx)?.read(cx).step_entry(connection, step));
            if let Some(line) = entry.and_then(|e| lines.iter_mut().find(|l| l.ix == e)) {
                line.row = agent_log::waiting_row(line.row.what.clone(), Some(sentence), &place, line.reason.clone(), !dry);
                return None;
            }
            let what = agent_log::kind_words(&w.sql, engine);
            // When it began to wait (the card came), not now (QA D6).
            let at = AgentSteps::try_global(cx).and_then(|s| s.read(cx).facts(connection).waiting_since).unwrap_or_else(chrono::Local::now);
            Some(Line { ix, who: Who::Agent(agent.to_string()), step: w.step, reason: String::new(), at, row: agent_log::waiting_row(what, Some(sentence), &place, String::new(), !dry) })
        })
    }

    /// A file of `connection` whose delete card (an agent's `delete_file`)
    /// waits for the user: one Needs you row, answered in its tab.
    fn waiting_delete_line(&self, connection: Uuid, agent: &str, ix: usize, cx: &App) -> Option<Line> {
        self.all_query_tabs().into_iter().find_map(|file| {
            let f = file.read(cx);
            if f.connection(cx) != Some(connection) {
                return None;
            }
            let by = f.delete_asking()?.to_string();
            let label = file_label(&file, cx);
            let mut row = agent_log::waiting_row(
                format!("Delete {label}"),
                Some("It moves to the Trash if you choose Delete; you can put it back from there.".to_string()),
                &label,
                String::new(),
                false,
            );
            if let Some(last) = row.detail.prose.last_mut() {
                last.0 = format!("Delete or Don’t delete on its card in {label}.");
            }
            // The agent by its name now (QA pass 2); the card's name only
            // when no agent is known here.
            let who = if !agent.is_empty() && agent != "Agent" { agent.to_string() } else if by.is_empty() { "Agent".to_string() } else { crate::agents::shown_name(Some(connection), &by, cx) };
            Some(Line { ix, who: Who::Agent(who), step: None, reason: String::new(), at: chrono::Local::now(), row })
        })
    }

    /// A key on the focused list: ↑↓ select, ↵ show in terminal, Esc
    /// clear, ←/→ the filter before or after.
    fn agent_list_key(&mut self, connection: Uuid, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = e.keystroke.key.as_str();
        if e.keystroke.modifiers.modified() {
            return;
        }
        let selected = AgentSteps::try_global(cx).and_then(|s| s.read(cx).selected.filter(|(c, _)| *c == connection).map(|(_, ix)| ix));
        match key {
            "up" | "down" => {
                let order = agent_log::entries(&self.agent_list(connection, cx).items);
                if let Some(ix) = agent_log::step_selection(&order, selected, key == "down") {
                    self.select_agent_entry(connection, ix, cx);
                }
            }
            "enter" => {
                if let Some(ix) = selected {
                    self.show_agent_entry_in_place(connection, ix, window, cx);
                }
            }
            "escape" => self.clear_agent_selection(cx),
            "left" | "right" => {
                self.agent_log.filter = self.agent_log.filter.step(key == "right");
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    /// The Agent panel (canvas phase 20): the header, the filters, the
    /// list, flat.
    pub(super) fn render_agent_page(&self, connection: Uuid, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let steps = AgentSteps::global(cx);
        let (selected, size) = {
            let record = steps.read(cx);
            (record.selected.filter(|(c, _)| *c == connection).map(|(_, ix)| ix), activity_size(record.entries(connection)))
        };
        let name = jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.display_name()).unwrap_or_default();
        let agent_name = super::agent_status_ui::connected_agent(connection, cx);
        let agent = agent_name.clone().unwrap_or_else(|| "Agent".to_string());
        let header = div().flex_none().child(self.render_agent_header(connection, &agent, cx));
        let ListView { lines, items, heads, extra } = self.agent_list(connection, cx);
        let filter = self.agent_log.filter;
        let counts = agent_log::counts(&lines);

        // Like a log: new rows come into view while the user is at the
        // bottom (or on first showing it); scrolled up to read, their
        // place is kept.
        let size = size + extra;
        let scroll = &self.agent_activity_scroll;
        let before = self.agent_activity_seen.replace(Some((connection, size)));
        if follows_new_rows(before, connection, size, scroll.offset().y, scroll.max_offset().y) {
            scroll.scroll_to_bottom();
        }
        if let Some(row) = self.agent_log.scroll_to.take().and_then(|want| items.iter().position(|i| matches!(i, Item::Entry { ix, .. } if *ix == want))) {
            scroll.scroll_to_item(row);
        }

        let filters = self.render_agent_filters(filter, counts, cx);
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut top = 0usize;
        for (at, item) in items.iter().enumerate() {
            match item {
                Item::Break(text) => rows.push(div().id(format!("agent-break-{at}")).aria_label(text.clone()).test_support().px_3().py_1().child(divider(text.clone())).into_any_element()),
                Item::Head(run) => {
                    let Some(head) = heads.get(run) else { continue };
                    rows.push(render_run_head(head, top > 0, cx));
                    top += 1;
                }
                Item::Fold { run, n } => {
                    let (run, n) = (*run, *n);
                    rows.push(
                        div()
                            .pl(rems(2.0))
                            .py_0p5()
                            .child(
                                Button::new(format!("agent-run-more-{run}"))
                                    .ghost()
                                    .xsmall()
                                    .label(format!("Steps 1 to {n} · Show {n} more"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.agent_log.runs_unfolded.insert(run);
                                        cx.notify();
                                    })),
                            )
                            .into_any_element(),
                    );
                }
                Item::Entry { ix, in_run } => {
                    let Some(line) = lines.iter().find(|l| l.ix == *ix) else { continue };
                    rows.push(self.render_row(connection, line, *in_run, top > 0 && !in_run, selected == Some(*ix), cx));
                    if !in_run {
                        top += 1;
                    }
                }
            }
        }
        // ST9: only presence so far, or nothing; ST14: an empty filter.
        let only_quiet = lines.iter().all(|l| l.row.quiet);
        let empty = if filter == Filter::All && only_quiet {
            Some(EmptyState::new("agent-empty", AppIcon::Agent, "Nothing yet").description(format!("What an agent does on {name} shows here, one line per step.")))
        } else if rows.is_empty() {
            let (title, text) = filter.empty_words();
            Some(EmptyState::new("agent-none-here", AppIcon::Agent, title).description(text))
        } else {
            None
        };
        let me = cx.entity().downgrade();
        v_flex()
            .id("agent-page")
            .test_support()
            .size_full()
            .bg(theme.sidebar)
            .text_color(theme.sidebar_foreground)
            .child(header)
            .child(filters)
            .child(
                v_flex()
                    .id("agent-activity")
                    .test_support()
                    .track_focus(&self.agent_list_focus)
                    .on_key_down(move |e: &KeyDownEvent, window, cx| {
                        _ = me.update(cx, |this, cx| this.agent_list_key(connection, e, window, cx));
                    })
                    .flex_1()
                    .min_h_0()
                    .pb_3()
                    .overflow_y_scroll()
                    .track_scroll(&self.agent_activity_scroll)
                    .children(rows)
                    // Right under the presence lines, not centred in the
                    // panel's height.
                    .children(empty.map(|e| div().flex_none().w_full().pt_4().child(e))),
            )
            .into_any_element()
    }

    /// All · Needs you · Changes · Problems as segmented words (canvas): the
    /// front one on the selection fill, no blue; a count only above 0 (All
    /// always), Needs you's in ochre.
    fn render_agent_filters(&self, filter: Filter, counts: [usize; 4], cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        h_flex()
            .id("agent-filter")
            .test_support()
            .flex_none()
            .w_full()
            .px_3()
            .py_1p5()
            .gap_1()
            .border_b_1()
            .border_color(theme.border)
            .children(Filter::ALL.iter().zip(counts).map(|(f, n)| {
                let f = *f;
                let front = f == filter;
                let count = (n > 0 || f == Filter::All).then(|| {
                    let ink = if f == Filter::NeedsYou && n > 0 { theme.warning } else { theme.muted_foreground };
                    div().text_color(ink).child(n.to_string())
                });
                h_flex()
                    .id(format!("agent-filter-{}", f.label().to_lowercase().replace(' ', "-")))
                    .test_support()
                    .aria_label(f.label())
                    .aria_selected(front)
                    .gap_1()
                    .px_2()
                    .py_0p5()
                    .rounded(theme.radius)
                    .text_xs()
                    .cursor_pointer()
                    .text_color(if front { theme.foreground } else { theme.muted_foreground })
                    .when(front, |d| d.bg(theme.muted).font_weight(FontWeight::MEDIUM))
                    .hover(|s| s.text_color(theme.foreground))
                    .child(f.label())
                    .children(count)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.agent_log.filter = f;
                        cx.notify();
                    }))
            }))
            .into_any_element()
    }

    /// One activity: at most two lines (who, what, the clock; ◷ run time
    /// and the state word), the write's bar, and when selected its detail.
    /// A click selects it (nothing else moves); a double-click shows it in
    /// its terminal.
    fn render_row(&self, connection: Uuid, line: &Line, in_run: bool, hairline: bool, selected: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let ix = line.ix;
        let id = format!("agent-entry-{ix}");
        let row = &line.row;
        let who: AnyElement = match (&line.who, in_run) {
            (_, true) => div().text_xs().text_color(theme.muted_foreground).child(line.step.map(|s| s.to_string()).unwrap_or_default()).into_any_element(),
            (Who::Agent(name), false) => AgentMark::new(format!("{id}-mark"), name.clone()).into_any_element(),
            (Who::You, false) => YouMark::new(format!("{id}-mark")).into_any_element(),
            (Who::Jnana, false) => Icon::new(AppIcon::Agent).xsmall().text_color(theme.muted_foreground).into_any_element(),
        };
        let what_ink = if row.quiet || row.faded { theme.muted_foreground } else { theme.foreground };
        let line1 = h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap_1p5()
            .child(div().flex_none().w(rems(1.25)).flex().justify_center().child(who))
            .child(
                div()
                    .id(format!("{id}-what"))
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .text_color(what_ink)
                    .when(!row.quiet, |d| d.font_weight(FontWeight::MEDIUM))
                    .child(row.what.clone()),
            )
            .child(div().flex_none().text_xs().text_color(theme.muted_foreground).child(line.at.format("%H:%M:%S").to_string()));
        let line2 = (row.ms.is_some() || row.state.is_some()).then(|| {
            let mut l = h_flex().id(format!("{id}-state")).test_support().pl(rems(1.625)).items_center().gap_1().text_xs();
            if let Some(ms) = &row.ms {
                l = l.child(div().text_color(Accent::RunTime.color(cx)).child(format!("◷ {ms}")));
            }
            if let Some(state) = &row.state {
                if row.ms.is_some() {
                    l = l.child(div().w_1());
                }
                l = l.child(state_icon(state, cx)).child(div().text_color(ink(state.inks().1, cx)).font_weight(FontWeight::MEDIUM).child(state.word()));
            }
            if let Some(also) = &row.also {
                l = l.child(div().text_color(theme.muted_foreground).child(format!("· {also}")));
            }
            l
        });
        let detail = selected.then(|| self.render_detail(connection, line, cx));
        let bar = row.bar.map(|b| {
            let color = match b {
                agent_log::Bar::Write => theme.warning,
                agent_log::Bar::Back => Accent::RolledBack.color(cx),
                agent_log::Bar::Fail => theme.danger,
            };
            div().absolute().left_0().top_0().bottom_0().w(rems(0.2)).bg(color)
        });
        div()
            .id(id.clone())
            .test_support()
            .aria_label(row.what.clone())
            .aria_selected(selected)
            .relative()
            .w_full()
            .px_3()
            .when(in_run, |d| d.py_1())
            .when(!in_run, |d| d.py_2())
            .when(hairline, |d| d.border_t_1().border_color(theme.border))
            .when(selected, |d| d.bg(theme.muted))
            .when(!selected, |d| d.hover(|s| s.bg(theme.muted.opacity(0.5))))
            .cursor_pointer()
            .child(v_flex().w_full().min_w_0().gap_0p5().child(line1).children(line2).children(detail))
            .children(bar)
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                this.agent_list_focus.focus(window, cx);
                if e.click_count() >= 2 {
                    this.show_agent_entry_in_place(connection, ix, window, cx);
                } else {
                    this.select_agent_entry(connection, ix, cx);
                }
            }))
            .into_any_element()
    }

    /// The selected row's detail: its reason, the outcome in words, the
    /// user's part, what the agent was told, and the one button.
    fn render_detail(&self, connection: Uuid, line: &Line, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let ix = line.ix;
        let id = format!("agent-entry-{ix}");
        let d = &line.row.detail;
        let agent = match &line.who {
            Who::Agent(name) => name.clone(),
            _ => "The agent".to_string(),
        };
        let go = d.go.clone().map(|go| {
            let icon = if go.label().ends_with(".sql") { AppIcon::Query } else { AppIcon::Terminal };
            h_flex()
                .pt_1()
                .gap_2()
                .items_center()
                .child(
                    Button::new(format!("{id}-go"))
                        .outline()
                        .xsmall()
                        .icon(Icon::new(icon))
                        .label(go.label())
                        .on_click(cx.listener(move |this, _, window, cx| this.show_agent_entry_in_place(connection, ix, window, cx))),
                )
                .child(div().text_xs().text_color(theme.muted_foreground).child("↵"))
        });
        v_flex()
            .id(format!("{id}-detail"))
            .test_support()
            .pl(rems(1.625))
            .pt_1()
            .gap_1()
            .text_xs()
            .children(d.reason.clone().map(|r| div().id(format!("{id}-reason")).test_support().text_color(theme.muted_foreground).child(r)))
            .children(d.prose.iter().enumerate().map(|(n, (text, i))| div().id(format!("{id}-prose-{n}")).test_support().text_color(ink(*i, cx)).child(text.clone())))
            .children(d.stamp.clone().map(|s| Stamp::new(format!("{id}-stamp"), s)))
            .children(d.told.clone().map(|t| {
                h_flex()
                    .id(format!("{id}-told"))
                    .test_support()
                    .gap_1()
                    .text_color(theme.muted_foreground)
                    .child(div().font_weight(FontWeight::MEDIUM).child(format!("{agent} was told:")))
                    .child(div().text_color(theme.foreground).child(t))
            }))
            .children(go)
            .into_any_element()
    }
}

/// A code run's quiet head (canvas): its reason and when it began; then
/// "Run c85 · 2 steps" and its state.
fn render_run_head(head: &RunHeadFacts, hairline: bool, cx: &App) -> AnyElement {
    let theme = cx.theme().clone();
    let id = format!("agent-run-{}", head.id);
    let reason = if head.reason.trim().is_empty() { "Code run".to_string() } else { head.reason.trim().to_string() };
    v_flex()
        .id(id.clone())
        .test_support()
        .aria_label(reason.clone())
        .w_full()
        .px_3()
        .pt_2()
        .pb_0p5()
        .gap_0p5()
        .when(hairline, |d| d.border_t_1().border_color(theme.border))
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .gap_1p5()
                .child(div().flex_none().w(rems(1.25)).flex().justify_center().child(AgentMark::new(format!("{id}-mark"), head.agent.clone())))
                .child(div().flex_1().min_w_0().truncate().text_sm().font_weight(FontWeight::SEMIBOLD).child(reason))
                .child(div().flex_none().text_xs().text_color(theme.muted_foreground).child(head.started.format("%H:%M:%S").to_string())),
        )
        .child(
            h_flex()
                .id(format!("{id}-state"))
                .test_support()
                .pl(rems(1.625))
                .items_center()
                .gap_1()
                .text_xs()
                .child(div().text_color(theme.muted_foreground).child(format!("Run {} · {} ·", head.id, head.steps)))
                .child(state_icon(&head.state, cx))
                .child(div().font_weight(FontWeight::MEDIUM).text_color(ink(head.state.inks().1, cx)).child(head.state.word()))
                .children(head.also.clone().map(|a| div().text_color(theme.muted_foreground).child(format!("· {a}")))),
        )
        .into_any_element()
}

/// The state's icon in the margin's icon column: the spinner, the ochre
/// ring, or its glyph in its ink.
fn state_icon(state: &State, cx: &App) -> AnyElement {
    let cell = div().flex_none().w(rems(1.0)).flex().justify_center().items_center();
    match state {
        State::Running(_) => cell.child(Spinner::new().xsmall()).into_any_element(),
        State::Waiting | State::Uncommitted | State::InTransaction => cell.child(StatusDot::new(Tone::Warning).ring()).into_any_element(),
        s => cell.text_color(ink(s.inks().0, cx)).child(s.glyph().unwrap_or_default()).into_any_element(),
    }
}

/// An ink as a theme colour (the terminal margin's).
fn ink(i: Ink, cx: &App) -> Hsla {
    let theme = cx.theme();
    match i {
        Ink::Fg => theme.foreground,
        Ink::Muted => theme.muted_foreground,
        Ink::Warning => theme.warning,
        Ink::Danger => theme.danger,
        Ink::Success => theme.success,
        Ink::Rose => Accent::RolledBack.color(cx),
        Ink::Time => Accent::RunTime.color(cx),
    }
}

/// A file tab as the list names it: its file, else its title.
fn file_label(file: &Entity<jnana_query::QueryTab>, cx: &App) -> String {
    let tab = file.read(cx);
    tab.file_path().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| tab.title().to_string())
}

/// Whether the Activity list scrolls to its end on this render: on first
/// showing a connection's list, and when rows were added while the user
/// was at the bottom (`offset_y`, `max_y`: the scroll before the new
/// rows; the offset is negative going down). Scrolled up to read, the
/// place is kept.
fn follows_new_rows(before: Option<(Uuid, usize)>, connection: Uuid, rows: usize, offset_y: gpui_kit::Pixels, max_y: gpui_kit::Pixels) -> bool {
    match before {
        Some((c, seen)) if c == connection => rows > seen && -offset_y >= max_y - gpui_kit::px(AT_BOTTOM_SLACK),
        _ => true,
    }
}

/// How near the end still counts as at the bottom: within about a row.
const AT_BOTTOM_SLACK: f32 = 48.;

/// How much the Activity list holds: an entry, and each line it grows by
/// in place (a file run's statements, its outcome, its SQL).
fn activity_size(entries: &[Entry]) -> usize {
    entries.iter().map(|e| 1 + e.queries.len() + usize::from(e.outcome.is_some()) + usize::from(e.sql.is_some()) + usize::from(e.tag.is_some())).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::px;

    #[test]
    fn new_activity_follows_only_from_the_bottom() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        assert!(follows_new_rows(None, a, 3, px(0.), px(0.)), "first shown: to the end");
        assert!(follows_new_rows(Some((b, 9)), a, 3, px(0.), px(0.)), "another connection's list: to the end");
        assert!(follows_new_rows(Some((a, 3)), a, 4, px(-200.), px(200.)), "at the bottom: follows");
        assert!(follows_new_rows(Some((a, 3)), a, 4, px(-195.), px(200.)), "within the slack: follows");
        assert!(follows_new_rows(Some((a, 3)), a, 4, px(0.), px(0.)), "nothing to scroll yet: follows");
        assert!(!follows_new_rows(Some((a, 3)), a, 4, px(-40.), px(200.)), "scrolled up: the place is kept");
        assert!(!follows_new_rows(Some((a, 4)), a, 4, px(-200.), px(200.)), "no new rows: nothing moves");
    }
}
