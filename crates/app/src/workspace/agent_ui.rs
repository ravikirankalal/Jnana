//! Agents in the window (phase 9, docs/PHASE9.md; the panel redrawn in
//! phase 20, docs/PHASE20.md; no agent mode since board AN): the Agent
//! panel in the side panel and the terminals' Step chips. It draws and
//! routes; the record is `AgentSteps`, and the list's words, states,
//! filters and layout are `crate::agent_log`.
//!
//! Phase 20 (canvas "Jnana phase 20: agent activity", approved): one row
//! of at most two lines per activity, never SQL; the selected row opens its
//! detail and one "Show in Terminal N". Selecting moves nothing; Show in
//! Terminal (↵, a double-click) brings the terminal forward, scrolled to the
//! block, which lights for a moment (the arrival flash).
//!
//! Boards "agent-kinds-list" and "agent-kinds-run" (approved 20 Dec 2026):
//! a row is the library's `AgentLine` (no clock, the time taken and the
//! outcome icon packed at the right edge, its word on hover; no agent mark;
//! a transaction's line through the kind column) and a code run's head ends
//! in a chevron: clicking the head, the chevron's button, or ← / → on the
//! list folds or unfolds its steps (kept per connection and run in
//! `LogState`; a run with a step waiting for the user never stays folded; its
//! strip keeps showing every step's outcome).
//!
//! Board "agent-reasons": each of the agent's rows says the reason it gave,
//! quoted (`AgentLine::reason`), or "No reason given"; a code run says its
//! own once, at its head, and a step only what differs.
//!
//! Not here: the list's words and layout (`agent_log`), the record
//! (`agent_steps`), the components (`jnana_ui::system`).

use std::collections::{HashMap, HashSet};

use gpui_kit::AnimationExt as _;
use gpui_kit::AppContext as _;
use gpui_kit::base::{Button as BaseButton, TestSupportExt as _};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Entity, EntityId, FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, rems,
};
use jnana_terminal::block::TxnSeg;
use jnana_terminal::{RunBy, TerminalTab};
use jnana_ui::{Accent, AgentLine, AppIcon, AppPrefs, EmptyState, EntryKind, LineWho, MarkKind, RailPart, RailTone, StateMark, divider};
use uuid::Uuid;

use super::{SidebarView, Workspace};
use crate::agent_log::{self, Facts, Ink, Item, Line, State, Who};
use crate::agent_steps::{AgentSteps, Entry};

/// Board AN (16 Dec): there is no agent mode. A connection has an Agent
/// page while an agent is connected to Jnana, or once one worked there
/// this run (its steps stay readable after it leaves).
pub(crate) fn agent_page_here(connection: Uuid, cx: &App) -> bool {
    // Board AG: once an agent has connected this run, on every connection.
    crate::agents::ever_connected(cx) || crate::agents::any_connected(cx) || agent_worked_here(connection, cx)
}

/// Before any agent connected: how to connect one (Preferences › Agents, off
/// until the user turns it on), and what will show here.
fn no_agent_yet(on: &str, cx: &App) -> EmptyState {
    let connect = if AppPrefs::global(cx).prefs().agents.enabled {
        "To connect one, run the command under Add to Claude Code in Preferences › Agents."
    } else {
        "To connect one, turn on Let agents connect in Preferences › Agents, then run the command under Add to Claude Code there."
    };
    EmptyState::new("agent-empty", AppIcon::Agent, "No agent has connected yet")
        .description(format!("{connect} What an agent does on {on} shows here, one line per step."))
        .action("agent-connect", "Agent preferences", |_, window, cx| crate::preferences::open_agent_preferences(window, cx))
}

/// An agent worked on `connection` this run: the Agent page is shown there
/// by default (unless the user chose another view).
pub(crate) fn agent_worked_here(connection: Uuid, cx: &App) -> bool {
    AgentSteps::try_global(cx).is_some_and(|s| s.read(cx).has(connection))
}
use crate::agents::code::RunHeadFacts;

/// Where an activity happened, or waits: a terminal (and its block), or a
/// file tab.
#[derive(Clone)]
pub(super) enum Target {
    Terminal(Entity<TerminalTab>, Option<u64>),
    File(EntityId),
}

/// The entry shown selected: the one the user picked, else by default the
/// last one with a place to go (the last statement that ran).
fn selected_entry(record: &AgentSteps, connection: Uuid) -> Option<usize> {
    record.selected.filter(|(c, _)| *c == connection).map(|(_, ix)| ix).or_else(|| {
        let entries = record.entries(connection);
        let hidden = record.hidden(connection);
        let places = |e: &Entry| e.tab.as_ref().is_some_and(|t| t.upgrade().is_some()) || e.file.as_ref().is_some_and(|f| f.upgrade().is_some());
        // The last statement that ran; failing that, the last with a place.
        entries
            .iter()
            .rposition(|e| places(e) && (e.block.is_some() || e.title.starts_with("Ran ")))
            .or_else(|| entries.iter().rposition(places))
            .filter(|ix| *ix >= hidden)
    })
}

/// The panel's list state: the long runs the user unfolded, and an entry
/// to bring into view on the next draw.
#[derive(Default)]
pub(super) struct LogState {
    /// Code runs over 10 steps the user unfolded ("Show N more").
    pub runs_unfolded: HashSet<u64>,
    /// Code runs the user collapsed to their head, per connection (the
    /// chevron, a click on the head, ←).
    pub runs_collapsed: HashSet<(Uuid, u64)>,
    /// An entry to bring into view on the next draw (it was selected).
    pub scroll_to: std::cell::Cell<Option<usize>>,
    /// The icon under the pointer, shown with its word (a commit's ✓✓, a
    /// strip icon): its key.
    pub hover: Option<String>,
    /// The icon the pointer just left: its word collapsing (120 ms).
    pub leaving: Option<String>,
    /// The row under the pointer (a statement running past 2 s offers Stop).
    pub hover_row: Option<usize>,
    /// The 100 ms tick while a statement runs, so the rows' clocks move.
    pub ticking: bool,
}

/// Past this a running row offers Stop on hover (ST22).
const STOP_AFTER: std::time::Duration = std::time::Duration::from_secs(2);
/// How often the panel's running clocks tick.
const RUN_TICK: std::time::Duration = std::time::Duration::from_millis(100);

/// How long an icon's word takes to open or close (canvas ST19).
const EXPAND: std::time::Duration = std::time::Duration::from_millis(120);
/// The kind column: the mark (1 rem) and its gap; a run head's strip and its
/// "Continues" note start this far in, under the head's title.
const WHO: f32 = 1.25;

/// The list as drawn, read once: its lines, its items, and each run's head.
struct ListView {
    lines: Vec<Line>,
    items: Vec<Item>,
    heads: HashMap<u64, RunHeadFacts>,
    /// The entries of the agent's waiting card and delete card (past the
    /// record's end).
    extra: usize,
    /// Each run step's number in its run, by its line's entry.
    run_n: HashMap<usize, u32>,
    /// Each line's code run, by its entry.
    run_of: HashMap<usize, u64>,
    /// The runs folded to their head now (the user's, less any with a step
    /// waiting for the user).
    collapsed: HashSet<u64>,
    /// Each run's statements, in order: its head's step strip.
    strips: HashMap<u64, Vec<StripStep>>,
    /// Phase 21b: the lines the text filter keeps (all of them without one).
    matched: usize,
}

/// A statement of a run, as its head's strip shows it.
/// A strip icon's accessible label: "Step 3 · Failed"; a read or BEGIN,
/// which has no state word, by its row's title ("Step 2 · Orders today").
fn strip_label(s: &StripStep) -> String {
    match &s.state {
        Some(_) => format!("Step {} · {}", s.n, agent_log::strip_word(&s.state)),
        None => format!("Step {} · {}", s.n, s.what),
    }
}

struct StripStep {
    /// Its line's entry (a click selects it).
    ix: usize,
    /// Its number in the run.
    n: u32,
    state: Option<State>,
    /// Its row's title: a read's dot is heard by it ("Step 2 · Orders
    /// today"), since it has no state word.
    what: String,
}

impl Workspace {
    /// Preferences changed: every terminal's Always allow follows (chips,
    /// automatic commits). Board AN: there is no agent mode to sync.
    pub(super) fn sync_agents(&mut self, cx: &mut Context<Self>) {
        for (_, tab) in self.terminals.clone() {
            crate::agents::allow::sync_tab(&tab, cx);
        }
        cx.notify();
    }

    /// Runs `open` (an agent bringing a tab forward, or opening one) without
    /// taking the view or the keyboard from a user who is typing: the tab is
    /// there in the bar with the agent's mark, and what they type in stays in
    /// front with the keyboard.
    pub(super) fn holding_view<R>(&mut self, window: &mut Window, cx: &mut Context<Self>, open: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) -> R) -> R {
        // No panel moves for what comes forward here: the caller says
        // whether the agent works in it (`agent_works`).
        if !crate::typing::user_typing(window, cx) {
            return self.holding_panels(|this| open(this, window, cx));
        }
        let connection = self.conns.active_id();
        if let Some(connection) = connection {
            self.keep_panels(connection, cx);
        }
        let other = self.conns.front_other();
        let query = self.active_tab().cloned();
        let focused = window.focused(cx);
        // Typing on the first page: it stays.
        let page = self.start_page.clone();
        let seen = std::mem::replace(&mut self.view_held, true);
        let out = self.holding_panels(|this| open(this, window, cx));
        self.view_held = seen;
        self.start_page = page;
        if let Some(connection) = connection {
            self.conns.activate(connection);
            match (other, &query) {
                (Some(other), _) => {
                    self.conns.set_other_front(connection, other);
                }
                (None, Some(query)) => {
                    self.conns.show_query(query);
                }
                (None, None) => {}
            }
            self.point_at(connection, cx);
        }
        // Once, for the tab that stayed in front.
        self.sync_table_context(cx);
        // Set before the next frame: the field never saw itself lose it.
        if let Some(focused) = focused {
            focused.focus(window, cx);
        }
        cx.notify();
        out
    }

    /// The tab an agent acts in comes to the front, every time: an agent
    /// never works in a tab the user can't see (the user's rule). Nothing
    /// moves, and focus stays, when it is in front already, or while the
    /// user is typing elsewhere (it waits in the bar). The sidebar turns to
    /// the Agent page with it (`panels_follow.rs`).
    pub(crate) fn show_agent_file(&mut self, tab: &Entity<jnana_query::QueryTab>, window: &mut Window, cx: &mut Context<Self>) {
        if crate::typing::user_typing(window, cx) {
            if let Some(connection) = tab.read(cx).connection(cx) {
                self.keep_panels(connection, cx);
            }
            return;
        }
        self.leave_start_page(cx);
        if self.active_tab() != Some(tab) {
            self.holding_panels(|this| this.show_tab(tab.entity_id(), window, cx));
        }
        self.agent_works(tab.entity_id(), window, cx);
    }

    /// The query tab showing `path` on `connection`, opening it (in front)
    /// when none does.
    pub(crate) fn open_agent_file(&mut self, connection: Uuid, path: &std::path::Path, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<jnana_query::QueryTab>> {
        self.holding_view(window, cx, |this, window, cx| this.open_script(connection, path, window, cx));
        let tab = self.conns.get(connection).and_then(|c| c.all().find(|q| crate::scripts::tab_file(q, cx).as_deref() == Some(path)).cloned());
        if let Some(tab) = &tab {
            self.agent_works(tab.entity_id(), window, cx);
        }
        tab
    }

    /// 17l `open_file` with no path: a new untitled query tab on
    /// `connection` (as ⌘T), held by `agent`, in front.
    pub(crate) fn open_agent_untitled(&mut self, connection: Uuid, agent: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<jnana_query::QueryTab>> {
        jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(connection)?;
        let tab = self.holding_view(window, cx, |this, window, cx| {
            this.open_conn_tab(connection, window, cx);
            jnana_connections::ConnectionRegistry::global(cx).update(cx, |c, cx| c.set_active(connection, cx));
            let tab = cx.new(|cx| jnana_query::QueryTab::new_agent_untitled(connection, agent, window, cx));
            this.add_tab(connection, tab.clone(), window, cx);
            tab
        });
        self.agent_works(tab.entity_id(), window, cx);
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
        // A tab off on its trail with open changes, or a cell being typed
        // into, is left alone (an agent asks the user nothing): the table
        // gets another tab.
        let existing = self.find_table_tab(connection, &target, cx).filter(|q| {
            let q = q.read(cx);
            q.stop_at() == 0 || (q.may_leave_stop(cx) && !q.results_controls().read(cx).agent_user_typing(cx))
        });
        let (tab, opened) = self.holding_view(window, cx, |this, window, cx| {
            if let Some(tab) = existing {
                this.open_table_tab(connection, schema.to_string().into(), name.to_string().into(), window, cx);
                return (tab, false);
            }
            this.open_conn_tab(connection, window, cx);
            jnana_connections::ConnectionRegistry::global(cx).update(cx, |c, cx| c.set_active(connection, cx));
            let tab = cx.new(|cx| jnana_query::QueryTab::new_agent_table(connection, target, agent, window, cx));
            this.add_tab(connection, tab.clone(), window, cx);
            (tab, true)
        });
        self.agent_works(tab.entity_id(), window, cx);
        Some((tab, opened))
    }

    /// Query tabs an allowed agent may use: every open one (board AN: no
    /// agent mode; the user's tabs included, under the same rules).
    pub(crate) fn shared_files(&self, _cx: &gpui_kit::App) -> Vec<Entity<jnana_query::QueryTab>> {
        self.conns.tabs().iter().flat_map(|c| c.all().cloned().collect::<Vec<_>>()).collect()
    }

    pub(crate) fn show_agent_tab(&mut self, tab: &Entity<TerminalTab>, window: &mut Window, cx: &mut Context<Self>) {
        let connection = tab.read(cx).connection();
        // Typing elsewhere: it waits in the bar.
        if crate::typing::user_typing(window, cx) {
            self.keep_panels(connection, cx);
            return;
        }
        self.leave_start_page(cx);
        if self.conns.active_id() != Some(connection) || self.conns.front_other() != Some(tab.entity_id().as_u64()) {
            self.holding_panels(|this| this.select_terminal(tab, window, cx));
        }
        self.agent_works(tab.entity_id(), window, cx);
    }

    /// A Step chip, a block's label, the query tab's step chip (EP4): the
    /// Agent panel with that step selected and its detail open. Nothing
    /// else moves: the user came from where it happened.
    pub(super) fn show_agent_step(&mut self, connection: Uuid, step: u32, window: &mut Window, cx: &mut Context<Self>) {
        let steps = AgentSteps::global(cx);
        let Some(ix) = steps.read(cx).step_entry(connection, step) else { return };
        self.show_every_agent_step(window, cx);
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

    /// Whether "Show agent activity" has a page to show: always, its empty
    /// state when no agent has connected or no connection is open.
    pub fn agent_activity_available(&self, _cx: &App) -> bool {
        true
    }

    /// The Agent page with no connection open: how to connect an agent, or
    /// where its steps will show.
    pub(super) fn render_agent_page_unconnected(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (bg, fg) = (theme.sidebar, theme.sidebar_foreground);
        let empty = if crate::agents::ever_connected(cx) || crate::agents::any_connected(cx) {
            EmptyState::new("agent-empty", AppIcon::Agent, "Nothing yet").description("Open a connection to see what an agent does on it.")
        } else {
            no_agent_yet("a connection", cx)
        };
        v_flex().id("agent-page").size_full().min_w_0().bg(bg).text_color(fg).child(empty).test_support().into_any_element()
    }

    /// ⌘⇧A, the palette's Show agent activity (EP1): the panel, its list
    /// focused for ↑↓ ↵ Esc; the step waiting for the user selected when
    /// one waits.
    pub(super) fn open_agent_activity(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // AGL5: before any agent connected, and with no connection, its
        // empty state, never nothing.
        let Some(connection) = self.conns.active_id() else { return self.show_sidebar_view(SidebarView::Agent, cx) };
        self.agent_page_closed.remove(&connection);
        self.show_sidebar_view(SidebarView::Agent, cx);
        if let Some(ix) = self.agent_waiting_entry(connection, cx) {
            self.show_every_agent_step(window, cx);
            self.select_agent_entry(connection, ix, cx);
        }
        self.agent_list_focus.focus(window, cx);
        cx.notify();
    }

    /// The status bar's agent pill, the macOS notification (EP4, EP5): the
    /// panel with the step waiting for the user selected, its terminal in
    /// front and its block flashed. Without a waiting step, the panel alone.
    pub(crate) fn open_agent_waiting(&mut self, connection: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if !agent_page_here(connection, cx) {
            return;
        }
        self.agent_page_closed.remove(&connection);
        self.show_sidebar_view(SidebarView::Agent, cx);
        if let Some(ix) = self.agent_waiting_entry(connection, cx) {
            self.show_every_agent_step(window, cx);
            self.select_agent_entry(connection, ix, cx);
            self.show_agent_entry_in_place(connection, ix, window, cx);
        }
        cx.notify();
    }

    /// The status bar's agent pill (EP4): the connection whose agent waits
    /// for the user's OK or Commit, else the front connection's agent.
    pub(super) fn open_agent_from_pill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Board LN9: the same place as line 2's click: the waiting step
        // for an OK, the Commit bar's terminal for a Commit, the agent's
        // terminal for its own transaction.
        let (ok, commit) = AgentSteps::try_global(cx)
            .map(|s| {
                let s = s.read(cx);
                (s.waiting_ok().map(|(c, _, _)| c), s.waiting_commit().map(|(c, _)| c))
            })
            .unwrap_or_default();
        let Some(connection) = ok.or(commit).or_else(|| self.front_connection()) else { return };
        if self.conns.active_id() != Some(connection) && self.conns.get(connection).is_some() {
            // Phase 21 decision 20: switch the whole bar first (the
            // switcher's path), then bring the waiting step forward.
            self.switch_connection(connection, window, cx);
        }
        if ok.is_none() && commit == Some(connection) {
            self.show_commit_waiter(connection, window, cx);
        } else if ok.is_none() && commit.is_none()
            && let Some((tab, _, _)) = self.agent_own_txns(connection, cx).into_iter().next()
        {
            self.show_terminal_txn(tab, window, cx);
        } else {
            self.open_agent_waiting(connection, window, cx);
        }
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

    /// Fold a code run to its head, or unfold it (the chevron, a click on the
    /// head). Kept per connection and run; a run with a step waiting for the
    /// user is drawn open whatever this says.
    pub(super) fn toggle_agent_run(&mut self, connection: Uuid, run: u64, cx: &mut Context<Self>) {
        let collapse = !self.agent_log.runs_collapsed.contains(&(connection, run));
        self.set_agent_run_collapsed(connection, run, collapse, cx);
    }

    fn set_agent_run_collapsed(&mut self, connection: Uuid, run: u64, collapse: bool, cx: &mut Context<Self>) {
        if collapse {
            self.agent_log.runs_collapsed.insert((connection, run));
        } else {
            self.agent_log.runs_collapsed.remove(&(connection, run));
        }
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
        // The user goes there from the Agent panel: the panel stays.
        self.holding_panels(|this| this.go_to_agent_entry(connection, ix, window, cx));
        if let Some((_, id, _)) = self.front_tab(cx) {
            self.panels.settle(id);
        }
        cx.notify();
    }

    fn go_to_agent_entry(&mut self, connection: Uuid, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let statement = AgentSteps::try_global(cx).and_then(|s| s.read(cx).entries(connection).get(ix).and_then(|e| agent_log::statement_number(&e.title)));
        match self.agent_target(connection, ix, cx) {
            Some(Target::File(id)) => {
                self.show_tab(id, window, cx);
                // Its query, scrolled to, with the results stored for it
                // (nothing runs again).
                if let (Some(n), Some(file)) = (statement, self.all_query_tabs().into_iter().find(|f| f.entity_id() == id)) {
                    file.update(cx, |f, cx| {
                        f.reveal_statement(n, window, cx);
                        f.show_statement_results(n, window, cx);
                    });
                }
            }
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
    }

    /// A step brought forward from elsewhere (a strip, the pill, a
    /// notification) must show: the panel's text filter clears.
    pub(super) fn show_every_agent_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.agent_filter.update(cx, |f, cx| f.clear(window, cx));
    }

    /// Phase 21b: the Agent panel's filter words, lowercase and trimmed.
    pub(super) fn agent_filter_query(&self, cx: &App) -> String {
        self.agent_filter.read(cx).input().read(cx).value().trim().to_lowercase()
    }

    /// The list for `connection`: each entry read once into its row, the
    /// waiting card's and the delete card's rows, the layout under the
    /// filter, and the runs' heads.
    fn agent_list(&self, connection: Uuid, cx: &App) -> ListView {
        let Some(steps) = AgentSteps::try_global(cx) else { return ListView { lines: Vec::new(), items: Vec::new(), heads: HashMap::new(), extra: 0, run_n: HashMap::new(), run_of: HashMap::new(), collapsed: HashSet::new(), strips: HashMap::new(), matched: 0 } };
        let (selected, entries) = {
            let record = steps.read(cx);
            (selected_entry(record, connection), record.entries(connection).to_vec())
        };
        let agent = super::agent_status_ui::connected_agent(connection, cx).unwrap_or_else(|| "Agent".to_string());
        let mut lines = self.agent_lines(connection, &agent, &entries, cx);
        let mut extra = 0;
        let mut waiting_run = None;
        if let Some(line) = self.waiting_write_line(connection, &agent, entries.len(), &mut lines, &mut waiting_run, cx) {
            lines.push(line);
            extra += 1;
        }
        if let Some(line) = self.waiting_delete_line(connection, &agent, entries.len() + 1, cx) {
            lines.push(line);
            extra += 1;
        }
        // Each step's run and its number there, read once; the write waiting
        // on its card by the run's step that asked (QA P20-4).
        let mut heads: HashMap<u64, RunHeadFacts> = HashMap::new();
        let waiting = waiting_run.and_then(|(ix, step): (usize, jnana_terminal::CodeRunStep)| {
            let head = crate::agents::code::run_by_label(&step.run, cx)?;
            let id = head.id.0;
            heads.entry(id).or_insert(head);
            Some((ix, id, step.step))
        });
        // A line with no page step that a code run's step made (a read):
        // by that step (QA build 5: a run of only reads had no head).
        // Each run's rows, counted once; its head is looked up once.
        // Rows cleared with History head nothing.
        let hidden = steps.read(cx).hidden(connection);
        let mut rows_of_run: HashMap<&str, usize> = HashMap::new();
        for (run, _) in entries.iter().skip(hidden).filter_map(|e| e.code_step.as_ref()) {
            *rows_of_run.entry(run.as_str()).or_default() += 1;
        }
        let mut looked: HashMap<&str, Option<u64>> = HashMap::new();
        let by_code: Vec<(usize, u64, u32)> = entries
            .iter()
            .enumerate()
            .skip(hidden)
            .filter_map(|(ix, e)| {
                let (run, n) = e.code_step.as_ref()?;
                let id = (*looked.entry(run.as_str()).or_insert_with(|| {
                    // A run of an earlier start is headed from its record on file.
                    let head = crate::agents::code::run_by_label(run, cx)
                        .or_else(|| crate::agents::code::past_head(run, rows_of_run.get(run.as_str()).copied().unwrap_or(0), cx))?;
                    let id = head.id.0;
                    heads.entry(id).or_insert(head);
                    Some(id)
                }))?;
                Some((ix, id, *n))
            })
            .collect();
        let placed = agent_log::place_in_runs(
            &lines,
            |page| {
                let head = crate::agents::code::run_of_step(connection, page, cx)?;
                let n = crate::agents::code::run_step_number(connection, page, cx).unwrap_or(page);
                let id = head.id.0;
                heads.entry(id).or_insert(head);
                Some((id, n))
            },
            waiting.into_iter().chain(by_code),
        );
        // Phase 21b: the text filter (no tabs: always All).
        let query = self.agent_filter_query(cx);
        let shown: Vec<agent_log::Line> = if query.is_empty() {
            lines.clone()
        } else {
            lines.iter().filter(|l| agent_log::matches_text(l, entries.get(l.ix).and_then(|e| e.sql.as_deref()), &query)).cloned().collect()
        };
        // The runs the user collapsed, judged on every line (not only the
        // ones the filter keeps): a step waiting for the user opens its run.
        let user_collapsed: HashSet<u64> = self.agent_log.runs_collapsed.iter().filter(|(c, _)| *c == connection).map(|(_, run)| *run).collect();
        let collapsed = agent_log::effective_collapsed(&lines, |l| placed.get(&l.ix).map(|(run, _)| *run), &user_collapsed);
        let mut items = agent_log::layout_collapsed(&shown, |l| placed.get(&l.ix).map(|(run, _)| *run), &self.agent_log.runs_unfolded, selected, &collapsed);
        let restored = steps.read(cx).restored(connection);
        agent_log::mark_restart(&mut items, restored);
        // Each run's statements in order, for its head's strip (ST21).
        let mut strips: HashMap<u64, Vec<StripStep>> = HashMap::new();
        for line in lines.iter().filter(|l| l.row.statement) {
            if let Some((run, n)) = placed.get(&line.ix) {
                strips.entry(*run).or_default().push(StripStep { ix: line.ix, n: *n, state: line.row.state.clone(), what: line.row.what.clone() });
            }
        }
        for steps in strips.values_mut() {
            steps.sort_by_key(|s| (s.n, s.ix));
        }
        let run_of = placed.iter().map(|(ix, (run, _))| (*ix, *run)).collect();
        let run_n = placed.into_iter().map(|(ix, (_, n))| (ix, n)).collect();
        let matched = shown.len();
        ListView { lines, items, heads, extra, run_n, run_of, collapsed, strips, matched }
    }

    /// Each entry of the record, read once into what its row shows; the
    /// user's own runs in the agent's terminal included (QA P20-5).
    fn agent_lines(&self, connection: Uuid, agent: &str, entries: &[Entry], cx: &App) -> Vec<Line> {
        let record = AgentSteps::try_global(cx);
        let now = chrono::Local::now();
        let engine = jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.engine).unwrap_or(jnana_db::Engine::DEFAULT);
        // Each terminal's transaction line, read once (ST23).
        let mut txn_lines: HashMap<gpui_kit::EntityId, jnana_terminal::block::TxnLines> = HashMap::new();
        let hidden = record.as_ref().map_or(0, |s| s.read(cx).hidden(connection));
        entries
            .iter()
            .enumerate()
            // Cleared with History.
            .filter(|(ix, _)| *ix >= hidden)
            // A BEGIN, COMMIT or ROLLBACK of yours that joined your write's
            // block adds no row: the write's row reads that block, so its
            // state changes in place (QA P20-6). An agent's is a step: kept.
            .filter(|(_, e)| !(e.by == RunBy::You && e.block.is_some_and(|b| e.tab.as_ref().and_then(|t| t.upgrade()).is_some_and(|t| t.read(cx).block_joined(b)))))
            .map(|(ix, e)| {
                let tab = e.tab.as_ref().and_then(|t| t.upgrade());
                let block = tab
                    .as_ref()
                    .and_then(|t| {
                        let id = e.block?;
                        let mut facts = t.read(cx).block_facts(id, cx)?;
                        let lines = txn_lines.entry(t.entity_id()).or_insert_with(|| t.read(cx).txn_lines(cx));
                        facts.txn = t.read(cx).txn_seg(id, lines);
                        Some(facts)
                    })
                    // QA Run 11b D1: its terminal closed: the outcome it had.
                    .or_else(|| {
                        let id = e.tab.as_ref()?.entity_id();
                        self.agent_block_memo.get(&(id, e.block?)).cloned()
                    });
                let file = e.file.as_ref().and_then(|f| f.upgrade());
                // The record keeps the program (the key); the panel says the
                // registered name (QA).
                // Run 10: the name the row kept when it was written first,
                // so a later session of the same program never renames it.
                let actor = match (e.agent_name.as_deref(), e.actor.as_deref()) {
                    (Some(name), _) => name.to_string(),
                    (None, Some(program)) => crate::agents::shown_name(Some(connection), program, cx),
                    (None, None) => agent.to_string(),
                };
                // "Terminal 2", not "Claude Code · Terminal 2": the mark says who.
                let place = match (&file, &tab) {
                    (Some(file), _) => Some(file_label(file, cx)),
                    (None, Some(tab)) => Some(agent_log::tab_label(tab.read(cx).title().as_ref(), &actor)),
                    // From before a restart, its tab gone: its name as kept.
                    _ => e.place.as_deref().map(|p| agent_log::tab_label(p, &actor)),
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
                    statements: e.queries.iter().map(|(_, sql)| sql.clone()).collect(),
                    failed: e.failed_statements,
                    repeat: e.repeat,
                    told,
                    place,
                    clock: at.format("%H:%M:%S").to_string(),
                    block,
                    agent: actor,
                    waited: e.waited,
                    ended_by: e.ended_by.clone(),
                };
                let mut line = Line::new(ix, at, facts);
                // Another agent's refusal is not the panel's agent's, whose
                // rows carry no name: its words say whose.
                if e.title == "Was refused"
                    && let Who::Agent(who) = &line.who
                    && who != agent
                {
                    let what = if line.row.what == "A statement" { "a statement".to_string() } else { line.row.what.clone() };
                    line.row.what = format!("{who}: {what}");
                }
                line
            })
            .collect()
    }

    /// A write of the agent's waiting for the user's OK on its card: its
    /// own step's row turns into the waiting row ("Answer in Terminal 2");
    /// without a step, a row of its own (returned).
    /// `waiting_run`: its line and the code run's step that asked, if one did.
    fn waiting_write_line(&self, connection: Uuid, agent: &str, ix: usize, lines: &mut [Line], waiting_run: &mut Option<(usize, jnana_terminal::CodeRunStep)>, cx: &App) -> Option<Line> {
        let engine = jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.engine).unwrap_or(jnana_db::Engine::DEFAULT);
        self.terminals_of(connection).into_iter().find_map(|tab| {
            let place = agent_log::tab_label(tab.read(cx).title().as_ref(), agent);
            // QA P20-5: a write held on the user's open transaction (no
            // card yet) waits for the user too: its row, in its run.
            let Some(w) = tab.read(cx).approval_summary() else {
                let (sql, name, run) = tab.read(cx).held_write_summary()?;
                let what = name.unwrap_or_else(|| agent_log::kind_words(&sql, engine));
                let mut row = agent_log::waiting_row(what, None, &place, String::new(), true);
                if let Some(last) = row.detail.prose.last_mut() {
                    last.0 = format!("It waits for your Commit or Roll back in {place}.");
                }
                let at = AgentSteps::try_global(cx).and_then(|s| s.read(cx).facts(connection).waiting_since).unwrap_or_else(chrono::Local::now);
                *waiting_run = run.map(|s| (ix, s));
                return Some(Line { ix, who: Who::Agent(agent.to_string()), step: None, reason: String::new(), at, row });
            };
            let sentence = w.line.clone();
            // On Production the card waits for the connection's name typed,
            // not for Allow: the row says so (as the old page's pointer did).
            let row = |what: String, reason: String| {
                let mut row = agent_log::waiting_row(what, Some(sentence.clone()), &place, reason, true);
                if w.needs_name
                    && let Some(last) = row.detail.prose.last_mut()
                {
                    last.0 = format!("Type its name on its card in {place}.");
                }
                row
            };
            let entry = w.step.and_then(|step| AgentSteps::try_global(cx)?.read(cx).step_entry(connection, step));
            if let Some(line) = entry.and_then(|e| lines.iter_mut().find(|l| l.ix == e)) {
                // The agent's name for it as the card has it (QA P20-2), else
                // what the step's row said.
                let what = w.name.clone().unwrap_or_else(|| line.row.what.clone());
                line.row = row(what, line.reason.clone());
                *waiting_run = w.code_run.clone().map(|s| (line.ix, s));
                return None;
            }
            *waiting_run = w.code_run.clone().map(|s| (ix, s));
            let what = w.name.clone().unwrap_or_else(|| agent_log::kind_words(&w.sql, engine));
            // When it began to wait (the card came), not now (QA D6).
            let at = AgentSteps::try_global(cx).and_then(|s| s.read(cx).facts(connection).waiting_since).unwrap_or_else(chrono::Local::now);
            Some(Line { ix, who: Who::Agent(agent.to_string()), step: w.step, reason: String::new(), at, row: row(what, String::new()) })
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
    /// clear.
    fn agent_list_key(&mut self, connection: Uuid, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = e.keystroke.key.as_str();
        if e.keystroke.modifiers.modified() {
            return;
        }
        let selected = AgentSteps::try_global(cx).and_then(|s| selected_entry(s.read(cx), connection));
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
            // ← folds and → unfolds the code run of the selected step.
            "left" | "right" => {
                let Some(run) = selected.and_then(|ix| self.agent_list(connection, cx).run_of.get(&ix).copied()) else { return };
                self.set_agent_run_collapsed(connection, run, key == "left", cx);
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
        // What History kept of this connection is read the first time its
        // panel shows.
        let (terminals, files) = (self.terminals_of(connection), self.all_query_tabs());
        steps.update(cx, |s, cx| s.ensure(connection, &terminals, &files, cx));
        let (selected, size) = {
            let record = steps.read(cx);
            (selected_entry(record, connection), activity_size(record.entries(connection)))
        };
        let name = jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.display_name()).unwrap_or_default();
        let agent_name = super::agent_status_ui::connected_agent(connection, cx);
        let agent = agent_name.clone().unwrap_or_else(|| "Agent".to_string());
        let ListView { lines, items, heads, extra, run_n, run_of, collapsed, strips, matched } = self.agent_list(connection, cx);
        let query = self.agent_filter_query(cx);
        let header = div().flex_none().child(self.render_agent_header(connection, &agent, (matched, lines.len()), cx));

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

        let (mut pieces, carries) = txn_pieces(&items, &lines);
        // ST27: the selected step's transaction lights in every run.
        if let Some(key) = selected.and_then(|ix| pieces.get(&ix)).and_then(|p| p.key.clone()) {
            for p in pieces.values_mut().filter(|p| p.key.as_ref() == Some(&key)) {
                p.lit = true;
            }
        }
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut top = 0usize;
        for (at, item) in items.iter().enumerate() {
            match item {
                Item::Break(text) => rows.push(div().id(format!("agent-break-{at}")).role(gpui_kit::Role::Label).aria_label(text.clone()).test_support().px_3().py_1().child(divider(text.clone())).into_any_element()),
                Item::Head(run) => {
                    let Some(head) = heads.get(run) else { continue };
                    let strip = strips.get(run).map(Vec::as_slice).unwrap_or_default();
                    // ST26/ST29: a run that picks up or leaves a transaction
                    // another run began or ends.
                    let carry = carries.get(run).map(|c| (c, c.began_in.and_then(|r| heads.get(&r)).map(|h| h.id.to_string())));
                    rows.push(self.render_run_head(connection, head, strip, carry, selected, top > 0, collapsed.contains(run), cx));
                    top += 1;
                }
                Item::Fold { run, n } => {
                    let (run, n) = (*run, *n);
                    rows.push(
                        div()
                            // Under the steps' titles: after the padding and the kind column.
                            .pl(rems(0.75 + WHO))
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
                    // In a run: its number there (QA P20-1, P20-4).
                    let run_step = in_run.then(|| run_n.get(ix).copied().or(line.step)).flatten();
                    // Its run's reason, which the head says for all of them.
                    let run = in_run.then(|| run_of.get(ix).and_then(|r| heads.get(r)).map_or("", |h| h.reason.as_str()));
                    rows.push(self.render_row(connection, line, run, run_step, top > 0 && !in_run, selected == Some(*ix), pieces.get(ix), cx));
                    if !in_run {
                        top += 1;
                    }
                }
            }
        }
        // ST9: only presence so far, or nothing; 21b: nothing matches the
        // filter's words.
        // QA Run 12: a run head (with its "Opened Terminal 1") is no
        // "Nothing yet".
        let only_quiet = lines.iter().all(|l| l.row.quiet) && heads.is_empty();
        // With no filter, an empty list is never one that "matches nothing"
        // (after Clear history its rows are gone, not filtered).
        let empty = if query.is_empty() && (only_quiet || rows.is_empty()) {
            // Board AG: before any agent connected (AGL5); with an agent
            // connected elsewhere, where its steps are (AGL8).
            Some(match crate::agents::connected_elsewhere(connection, cx) {
                _ if !crate::agents::ever_connected(cx) && !crate::agents::any_connected(cx) => no_agent_yet(&name, cx),
                Some((agent, on)) if lines.is_empty() && !on.is_empty() => {
                    let on = super::agent_status_ui::connections_words(&on, cx).0;
                    EmptyState::new("agent-empty", AppIcon::Agent, "Nothing yet").description(format!("An agent’s steps on {name} show here. {agent}’s steps are on {on}."))
                }
                _ => EmptyState::new("agent-empty", AppIcon::Agent, "Nothing yet").description(format!("What an agent does on {name} shows here, one line per step.")),
            })
        } else if rows.is_empty() {
            let typed = self.agent_filter.read(cx).input().read(cx).value().trim().to_string();
            Some(EmptyState::new("agent-none-here", AppIcon::Agent, "Nothing matches").description(format!("No step matches “{typed}”. Esc clears the filter.")))
        } else {
            None
        };
        let me = cx.entity().downgrade();
        let filter = self.agent_filter.clone();
        // Edit › Copy (the menu bar): what the selected step did.
        let selected_title = selected.and_then(|ix| steps.read(cx).entries(connection).get(ix).map(|e| e.title.clone()));
        v_flex()
            .id("agent-page")
            .test_support()
            // Phase 21b: ⌘F in the panel opens its filter.
            .key_context(jnana_ui::actions::AGENT_PANEL_CONTEXT)
            .on_action(move |_: &jnana_ui::actions::FocusPanelFilter, window, cx| filter.update(cx, |f, cx| f.show(window, cx)))
            .size_full()
            .bg(theme.sidebar)
            .text_color(theme.sidebar_foreground)
            .child(header)
            .child(
                v_flex()
                    .id("agent-activity")
                    .test_support()
                    .track_focus(&self.agent_list_focus)
                    .when_some(selected_title, |el, title| {
                        el.on_action(move |_: &gpui_kit::component::input::Copy, _, cx| {
                            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(title.clone()))
                        })
                    })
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

    /// One activity as the library's `AgentLine` (boards "agent-kinds-list"
    /// and "agent-kinds-run"): its kind's glyph, what happened, then packed at
    /// the right edge the time taken, the user's mark (the agent is implied)
    /// and the outcome icon, whose word opens on hover and is announced. No
    /// clock; the second line only for what needs saying (the counts, the
    /// diffstat, why, Stop). A click selects it (nothing else moves); a
    /// double-click shows it in its terminal.
    #[allow(clippy::too_many_arguments)]
    fn render_row(&self, connection: Uuid, line: &Line, run: Option<&str>, run_step: Option<u32>, hairline: bool, selected: bool, txn: Option<&Piece>, cx: &mut Context<Self>) -> AnyElement {
        let ix = line.ix;
        let id = format!("agent-entry-{ix}");
        let row = &line.row;
        let who = match &line.who {
            Who::Agent(name) => LineWho::Agent(name.clone().into()),
            Who::You => LineWho::You,
            Who::Jnana => LineWho::Jnana,
        };
        let goes = !matches!(row.entry, EntryKind::Connect | EntryKind::Reconnect | EntryKind::Disconnect | EntryKind::Left | EntryKind::Access | EntryKind::Deny);
        let written = row.bar.is_some() || matches!(row.entry, EntryKind::CreateFile | EntryKind::EditFile | EntryKind::MoveFile | EntryKind::Commit);
        let mut al = AgentLine::new(id.clone(), row.entry, row.what.clone(), who, line.at.format("%H:%M:%S").to_string());
        if written {
            al = al.writes();
        }
        if row.deletes {
            al = al.deletes();
        }
        if row.quiet || row.faded {
            al = al.quiet();
        }
        if hairline {
            al = al.hairline();
        }
        if selected {
            al = al.selected();
        }
        // A step of a code run keeps the head's columns: no number, no mark.
        if run.is_some() {
            al = al.step(run_step.or(line.step).unwrap_or(ix as u32));
        }
        // Board "agent-reasons": why, in the agent's words, on its own calls.
        // A numbered step that gave none says so; a code run's step says only
        // what its head doesn't.
        if let Who::Agent(_) = &line.who {
            let given = row.detail.reason.as_deref().unwrap_or_default();
            match run {
                Some(run) => {
                    if let Some(own) = agent_log::step_reason(run, given) {
                        al = al.reason(own.to_string());
                    }
                }
                None if !given.is_empty() || line.step.is_some() => al = al.reason(given.to_string()),
                None => {}
            }
        }
        if let Some(ms) = &row.ms {
            al = al.run_time(ms.clone());
        }
        if let Some((kind, word)) = row.outcome() {
            al = al.state(kind, word);
        }
        if let Some((reads, writes, failed)) = row.counts {
            al = al.counts(reads, writes);
            if failed > 0 {
                al = al.failed(failed);
            }
        }
        if let Some((added, removed)) = row.diff {
            al = al.diff(added, removed);
        }
        if let Some(also) = &row.also {
            al = al.also(also.clone());
        }
        // ST23: the row's piece of its transaction's line runs through the
        // kind column. The list reads oldest first: the line comes from above
        // unless this row starts the span, and goes on below unless it ends.
        if let Some(p) = txn {
            let (from_above, goes_on) = (!p.seg.start, !p.seg.end);
            let part = match (from_above, goes_on) {
                (false, true) => Some(RailPart::Begin),
                (true, true) => Some(RailPart::Middle),
                (true, false) => Some(RailPart::Finish),
                (false, false) => None,
            };
            let tone = match p.seg.tone {
                jnana_terminal::block::LineTone::Open => RailTone::Open,
                jnana_terminal::block::LineTone::Saved => RailTone::Saved,
                jnana_terminal::block::LineTone::Failed => RailTone::Failed,
                jnana_terminal::block::LineTone::RolledBack => RailTone::RolledBack,
            };
            if let Some(part) = part {
                al = al.rail(part, tone);
            }
        }
        // ST22: past 2 s a hover (or the row's focus) offers Stop,
        // which cancels this statement.
        if row.running_for.is_some_and(|d| d >= STOP_AFTER) && (selected || self.agent_log.hover_row == Some(ix)) {
            al = al.trailing(Button::new(format!("{id}-stop")).ghost().xsmall().label("Stop").on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                match this.agent_target(connection, ix, cx) {
                    Some(Target::Terminal(tab, Some(block))) => tab.update(cx, |t, cx| t.cancel_block(block, cx)),
                    // A table tab's step: the same Stop as its strip's.
                    Some(Target::File(id)) => {
                        if let Some(tab) = this.all_query_tabs().into_iter().find(|t| t.entity_id() == id) {
                            crate::agents::user_stop(&tab, cx);
                        }
                    }
                    _ => {}
                }
            })));
        }
        div()
            .id(format!("{id}-hit"))
            .test_support()
            .w_full()
            .when(goes, |d| d.cursor_pointer())
            .child(al)
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                let now = if *hovered { Some(ix) } else { this.agent_log.hover_row.filter(|r| *r != ix) };
                if this.agent_log.hover_row != now {
                    this.agent_log.hover_row = now;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                // A row does not open: a click takes you to where it
                // happened (its terminal block, or its query with the
                // results already stored for it).
                let _ = e;
                this.agent_list_focus.focus(window, cx);
                // The selected row is where you already are: clicking it
                // again does nothing.
                if selected {
                    return;
                }
                // Connecting, releasing, leaving and the user's own answers
                // happened nowhere you can go: no click target.
                this.select_agent_entry(connection, ix, cx);
                if goes {
                    this.show_agent_entry_in_place(connection, ix, window, cx);
                }
            }))
            .into_any_element()
    }

}

impl Workspace {
    /// A code run's quiet head (canvas ST21): its reason and when it began;
    /// then "Run c85" and its step strip, one icon per statement in order
    /// (the rows' own), and a muted word when it ended early.
    fn render_run_head(&self, connection: Uuid, head: &RunHeadFacts, strip: &[StripStep], carry: Option<(&RunCarry, Option<String>)>, selected: Option<usize>, hairline: bool, collapsed: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let id = format!("agent-run-{}", head.id);
        let run = head.id.0;
        let steps_n = strip.len();
        let noun = if steps_n == 1 { "step" } else { "steps" };
        // ST26/ST29: the transaction goes on across runs. Stubs of its
        // line around the head's icons, and under a head that picks one
        // up, "Continues the transaction Run c143 began" (a click selects
        // where it began).
        let stub_in = carry.as_ref().filter(|(c, _)| c.carry_in).map(|(c, _)| jnana_terminal::txn_line::stub(format!("{id}-carry-in"), c.tone_in, false, "Picks up a transaction from an earlier run".into(), cx));
        let stub_out = carry.as_ref().filter(|(c, _)| c.carry_out).map(|(c, _)| jnana_terminal::txn_line::stub(format!("{id}-carry-out"), c.tone_out, true, "Leaves its transaction to a later run".into(), cx));
        let note = carry.filter(|(c, _)| c.carry_in).map(|(c, began)| {
            let words = match began {
                Some(run) => format!("Continues the transaction Run {run} began"),
                None => "Continues a transaction begun earlier".to_string(),
            };
            let to = c.began_ix;
            div()
                .id(format!("{id}-continues"))
                .test_support()
                .aria_label(words.clone())
                .pl(rems(WHO))
                .text_xs()
                .text_color(theme.muted_foreground)
                .when_some(to, |d, ix| {
                    d.cursor_pointer().hover(|s| s.text_color(theme.foreground)).on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.select_agent_entry(connection, ix, cx)
                    }))
                })
                .child(words)
        });
        let reason = if head.reason.trim().is_empty() { "Code run".to_string() } else { head.reason.trim().to_string() };
        let states: Vec<Option<State>> = strip.iter().map(|s| s.state.clone()).collect();
        let (from, more) = agent_log::strip(&states);
        let end = agent_log::run_end_words(&head.state, head.also.as_deref(), &head.agent);
        let icons: Vec<AnyElement> = strip[from..]
            .iter()
            .map(|s| {
                let key = format!("{id}-step-{}", s.n);
                // A read or BEGIN (no state): its dot, no word to open.
                let word = if s.state.is_some() { agent_log::strip_word(&s.state) } else { String::new() };
                let glyph = s.state.as_ref().map_or(MarkKind::Ran, State::icon);
                let label = strip_label(s);
                let ix = s.ix;
                // A click selects the step's row (a selected step keeps a
                // long run's fold open).
                self.expanding_icon(key, glyph, word, label, selected == Some(ix), Some(Box::new(move |this: &mut Workspace, cx: &mut Context<Workspace>| this.select_agent_entry(connection, ix, cx))), cx)
            })
            .collect();
        let said: Vec<String> = std::iter::once(format!("Run {}", head.id))
            .chain(more.map(|(n, _)| format!("{n} earlier steps")))
            .chain(strip[from..].iter().map(strip_label))
            .chain(end.clone())
            .collect();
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
            // The whole head folds and unfolds the run: a click anywhere on
            // it (the strip's icons and the note stop their own).
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.agent_list_focus.focus(window, cx);
                this.toggle_agent_run(connection, run, cx);
            }))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap_1()
                    // ST24 (the user, 14 Dec): the code-mode section mark,
                    // the bare braces-and-play glyph in code cyan, where the
                    // agent mark was. Not an actor: every actor row keeps
                    // its agent or You mark.
                    .child(
                        div()
                            .id(format!("{id}-code-mark"))
                            .role(gpui_kit::Role::Image)
                            .test_support()
                            .aria_label("Code run")
                            .flex_none()
                            .w(rems(1.0))
                            .flex()
                            .justify_center()
                            .child(Icon::new(AppIcon::CodeRun).size(rems(0.875)).text_color(Accent::CodeBlock.color(cx))),
                    )
                    // Said once here for the run's steps, as `AgentRun`
                    // says it: whole on hover, and its absence named.
                    .child({
                        let given = head.reason.trim().to_string();
                        let line = div().id(format!("{id}-reason")).test_support().role(gpui_kit::Role::Label).flex_1().min_w_0().truncate().text_xs();
                        if given.is_empty() {
                            line.aria_label("No reason given").text_color(theme.muted_foreground).child("No reason given")
                        } else {
                            line.aria_label(format!("Reason: {given}")).font_weight(FontWeight::SEMIBOLD).child(given.clone()).tooltip(move |window, cx| {
                                let whole = given.clone();
                                gpui_kit::component::tooltip::Tooltip::element(move |_, _| div().max_w(rems(20.)).child(whole.clone())).build(window, cx)
                            })
                        }
                    })
                    .child(div().flex_none().text_xs().text_color(theme.muted_foreground).child(head.started.format("%H:%M:%S").to_string()))
                    // The chevron ends the head, in the right-edge icon
                    // column: down while the steps show, right when folded.
                    // A real button (focus, Enter/Space); its click stops
                    // here so the head's own click does not toggle twice.
                    // A run with no steps has nothing to fold: no button, an
                    // empty slot keeps the time where it stands.
                    .children((steps_n > 0).then(|| {
                        BaseButton::new(format!("{id}-toggle"))
                            .accessibility_label(if collapsed { format!("Expand {steps_n} {noun}") } else { format!("Collapse {steps_n} {noun}") })
                            .flex_none()
                            .w(rems(0.875))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                this.agent_list_focus.focus(window, cx);
                                this.toggle_agent_run(connection, run, cx);
                            }))
                            .child(Icon::new(if collapsed { AppIcon::Collapsed } else { AppIcon::Expanded }).size(rems(0.875)).text_color(theme.muted_foreground))
                    }))
                    .children((steps_n == 0).then(|| div().flex_none().w(rems(0.875)))),
            )
            .child(
                h_flex()
                    .id(format!("{id}-state"))
                    .test_support()
                    // A role, or its words are in no accessibility tree.
                    .role(gpui_kit::Role::Label)
                    .aria_label(said.join(" · "))
                    .pl(rems(WHO))
                    .min_w_0()
                    .overflow_hidden()
                    .items_center()
                    .gap_0p5()
                    .text_xs()
                    .child(div().flex_none().mr_2().text_color(theme.muted_foreground).child(format!("Run {}", head.id)))
                    .children(more.map(|(n, i)| {
                        div()
                            .id(format!("{id}-more"))
                            .test_support()
                            .aria_label(format!("{n} earlier steps"))
                            .flex_none()
                            .mr_1()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(ink(i, cx))
                            .child(format!("+{n}"))
                    }))
                    .children(stub_in)
                    .children(icons)
                    .children(stub_out)
                    .children(end.map(|e| div().id(format!("{id}-end")).test_support().aria_label(e.clone()).flex_none().ml_2().text_color(theme.muted_foreground).child(e))),
            )
            .children(note)
            .into_any_element()
    }

    /// An icon that opens its word in place on hover, or while `open` (its
    /// row has the focus): the word in muted ink on the selection fill, in
    /// the line's free space, never over the time. 120 ms ease each way;
    /// at once under Reduce motion. No tooltip. `label`: what assistive
    /// tech hears, always in full. `click`: what a click does (a strip
    /// icon selects its step).
    #[allow(clippy::too_many_arguments, clippy::type_complexity)]
    fn expanding_icon(
        &self,
        key: String,
        glyph: MarkKind,
        word: String,
        label: String,
        open: bool,
        click: Option<Box<dyn Fn(&mut Workspace, &mut Context<Workspace>)>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let hovered = self.agent_log.hover.as_deref() == Some(key.as_str());
        // A mark with no word (a read's dot) never opens: "Ran" said
        // nothing (QA, build 5).
        let open = (open || hovered) && !word.is_empty();
        let leaving = !open && !word.is_empty() && self.agent_log.leaving.as_deref() == Some(key.as_str());
        let still = cx.reduce_motion();
        let shown = open || leaving;
        let word_el = shown.then(|| {
            let w = div()
                .id(format!("{key}-word"))
                .test_support()
                .aria_label(word.clone())
                .flex_none()
                .overflow_hidden()
                .whitespace_nowrap()
                .pl_0p5()
                .pr_1p5()
                .text_color(theme.muted_foreground)
                .font_weight(FontWeight::MEDIUM)
                .child(word.clone());
            if still {
                w.into_any_element()
            } else {
                let grow = !leaving;
                w.with_animation(gpui_kit::ElementId::Name(format!("{key}-{}", if grow { "open" } else { "close" }).into()), gpui_kit::Animation::new(EXPAND).with_easing(gpui_kit::ease_in_out), move |el, t| {
                    let t = if grow { t } else { 1.0 - t };
                    el.max_w(rems(8.0 * t)).opacity(t)
                })
                .into_any_element()
            }
        });
        let hover_key = key.clone();
        h_flex()
            .id(key.clone())
            .test_support()
            .aria_label(label)
            .flex_none()
            .items_center()
            .rounded(theme.radius)
            .when(shown, |d| d.bg(theme.muted))
            .child(glyph_icon(glyph, true))
            .children(word_el)
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| this.hover_icon(hover_key.clone(), *hovered, cx)))
            .when_some(click, |d, click| {
                d.cursor_pointer().on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.agent_list_focus.focus(window, cx);
                    click(this, cx);
                }))
            })
            .into_any_element()
    }

    /// A statement started in a terminal: the panel's running clocks (and
    /// the pill's) tick while any statement runs, then stop: every 100 ms in
    /// a statement's first second, once a second after.
    pub(super) fn ensure_agent_run_tick(&mut self, cx: &mut Context<Self>) {
        if self.agent_log.ticking {
            return;
        }
        self.agent_log.ticking = true;
        cx.spawn(async move |this, cx| {
            let mut wait = RUN_TICK;
            loop {
                cx.background_executor().timer(wait).await;
                let next = this
                    .update(cx, |this, cx| {
                        let youngest = this.terminal_tabs().iter().filter_map(|t| t.read(cx).run_age()).min();
                        cx.notify();
                        if youngest.is_none() {
                            this.agent_log.ticking = false;
                        }
                        youngest.map(|age| if age < std::time::Duration::from_secs(1) { RUN_TICK } else { std::time::Duration::from_secs(1) })
                    })
                    .ok()
                    .flatten();
                match next {
                    Some(next) => wait = next,
                    None => break,
                }
            }
        })
        .detach();
    }

    /// The pointer entered or left icon `key`: its word opens, or closes
    /// over 120 ms (at once under Reduce motion).
    fn hover_icon(&mut self, key: String, on: bool, cx: &mut Context<Self>) {
        if on {
            self.agent_log.hover = Some(key);
            self.agent_log.leaving = None;
        } else if self.agent_log.hover.as_deref() == Some(key.as_str()) {
            self.agent_log.hover = None;
            if !cx.reduce_motion() {
                self.agent_log.leaving = Some(key.clone());
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(EXPAND).await;
                    _ = this.update(cx, |this, cx| {
                        if this.agent_log.leaving.as_deref() == Some(key.as_str()) {
                            this.agent_log.leaving = None;
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
        }
        cx.notify();
    }
}

/// A state's mark, from the one shared map (`StateMark`); `tight` in the
/// run head's strip, else in the icon column.
/// Each listed row's piece of its transaction's line (ST23): rows of one
/// transaction (same terminal, same span) next to each other in one lane
/// share one line, a row between them without a block of its own carrying
/// it on, thin; a write with no transaction is dot, short line, dot. A
/// row waiting for the user has only its two bars.
/// A row's piece of its transaction's line, and whether that line goes on
/// in another code run (ST26): it thins in from an earlier run, or out to
/// a later one.
pub(crate) struct Piece {
    pub seg: TxnSeg,
    pub carry_in: bool,
    pub carry_out: bool,
    /// Its transaction (terminal, span); none for a write that is its own.
    pub key: Option<(String, usize)>,
    /// A step of its transaction is selected (ST27): every part, in every
    /// run, in the full colour.
    pub lit: bool,
}

/// A code run whose transaction began in an earlier run, or goes on in a
/// later one (ST26, ST29): the run that began it, and the head's stubs.
pub(crate) struct RunCarry {
    pub began_in: Option<u64>,
    /// The row where the transaction began (its BEGIN, or first write):
    /// the note's click selects it.
    pub began_ix: Option<usize>,
    /// The tone of the transaction it picks up, and of the one it leaves
    /// to a later run: two different ones when it ends one and begins
    /// another (each stub keeps its own).
    pub tone_in: jnana_terminal::block::LineTone,
    pub tone_out: jnana_terminal::block::LineTone,
    pub carry_in: bool,
    pub carry_out: bool,
}

fn txn_pieces(items: &[Item], lines: &[Line]) -> (HashMap<usize, Piece>, HashMap<u64, RunCarry>) {
    use jnana_terminal::block::LineTone;
    let mut out = HashMap::new();
    let mut runs: HashMap<u64, RunCarry> = HashMap::new();
    // Runs of entries with nothing between them, in one lane; each lane
    // knows its code run, if it is one.
    let mut lane: Vec<(usize, &Line)> = Vec::new();
    let mut lanes: Vec<(Option<u64>, Vec<(usize, &Line)>)> = Vec::new();
    let mut lane_in_run = None;
    let mut run_now: Option<u64> = None;
    for item in items {
        match item {
            Item::Entry { ix, in_run } => {
                let Some(line) = lines.iter().find(|l| l.ix == *ix) else { continue };
                if lane_in_run.is_some_and(|r| r != *in_run) {
                    lanes.push((run_now.filter(|_| lane_in_run == Some(true)), std::mem::take(&mut lane)));
                }
                lane_in_run = Some(*in_run);
                lane.push((*ix, line));
            }
            Item::Head(run) => {
                lanes.push((run_now.filter(|_| lane_in_run == Some(true)), std::mem::take(&mut lane)));
                lane_in_run = None;
                run_now = Some(*run);
            }
            // A fold sits inside its run: the line runs through it (ST29).
            Item::Fold { .. } => {}
            Item::Break(_) => {
                lanes.push((run_now.filter(|_| lane_in_run == Some(true)), std::mem::take(&mut lane)));
                lane_in_run = None;
                run_now = None;
            }
        }
    }
    lanes.push((run_now.filter(|_| lane_in_run == Some(true)), lane));
    let key = |l: &Line| l.row.txn.as_ref().map(|(place, s)| (place.clone(), s.span));
    // Each span's first and last lane, top to bottom.
    let mut first_lane: HashMap<(String, usize), usize> = HashMap::new();
    let mut last_lane: HashMap<(String, usize), usize> = HashMap::new();
    for (n, (_, lane)) in lanes.iter().enumerate() {
        for (_, l) in lane {
            if let Some(k) = key(l) {
                first_lane.entry(k.clone()).or_insert(n);
                last_lane.insert(k, n);
            }
        }
    }
    for (n, (run, lane)) in lanes.iter().enumerate() {
        for (k, (ix, line)) in lane.iter().enumerate() {
            if let Some((_, s)) = &line.row.txn {
                // Rows of one span share one line: a start dot (or ring)
                // only on its first row in its first lane, an end dot only
                // on its last row in its last lane. Steps that joined one
                // block (BEGIN, the write and ROLLBACK folded together) all
                // read that block's whole span, so each drew its own
                // dot-line-dot (QA c143). Where the span goes on in another
                // code run, the line thins in or out there (ST26, Option
                // 2). Only a step that wrote itself is thick.
                let k_now = key(line).expect("a row with a piece has a key");
                let earlier = lane[..k].iter().any(|(_, l)| key(l).as_ref() == Some(&k_now));
                let later = lane[k + 1..].iter().any(|(_, l)| key(l).as_ref() == Some(&k_now));
                let (first, last) = (first_lane[&k_now], last_lane[&k_now]);
                let mut seg = s.clone();
                seg.start &= !earlier && n == first;
                seg.end &= !later && n == last;
                seg.write &= line.row.bar.is_some();
                let carry_in = !earlier && n > first;
                let carry_out = !later && n < last;
                if let Some(run) = run {
                    let began_in = lanes[first].0.filter(|_| n > first);
                    // Where it began among all its rows, folded ones too
                    // (selecting a folded origin unfolds it); else the
                    // first shown in its first lane.
                    let began_ix = lines
                        .iter()
                        .filter(|l| key(l).as_ref() == Some(&k_now))
                        .map(|l| l.ix)
                        .min()
                        .or_else(|| lanes[first].1.iter().find(|(_, l)| key(l).as_ref() == Some(&k_now)).map(|(i, _)| *i));
                    let c = runs
                        .entry(*run)
                        .or_insert(RunCarry { began_in: None, began_ix: None, tone_in: s.tone, tone_out: s.tone, carry_in: false, carry_out: false });
                    c.carry_in |= carry_in;
                    c.carry_out |= carry_out;
                    if carry_in {
                        c.began_in = began_in.or(c.began_in);
                        c.began_ix = began_ix.or(c.began_ix);
                        c.tone_in = s.tone;
                    }
                    if carry_out {
                        c.tone_out = s.tone;
                    }
                }
                out.insert(*ix, Piece { seg, carry_in, carry_out, key: Some(k_now), lit: false });
                continue;
            }
            if line.row.state == Some(State::Waiting) {
                continue;
            }
            // Between two rows of one transaction: the line runs on, thin.
            let before = lane[..k].iter().rev().find_map(|(_, l)| key(l).map(|key| (key, l)));
            let after = lane[k + 1..].iter().find_map(|(_, l)| key(l));
            if let (Some((kb, l)), Some(ka)) = (before, after)
                && kb == ka
                && let Some((_, s)) = &l.row.txn
            {
                let label = s.txn.map(|n| format!("In transaction {n}")).unwrap_or_default();
                out.insert(*ix, Piece { seg: TxnSeg { write: false, failed: false, start: false, end: false, label, ..s.clone() }, carry_in: false, carry_out: false, key: Some(kb), lit: false });
                continue;
            }
            // A write with no block's piece: its own transaction.
            if let Some(bar) = line.row.bar {
                let (tone, label) = match bar {
                    agent_log::Bar::Write => (LineTone::Saved, "Write, autocommitted"),
                    agent_log::Bar::Back => (LineTone::RolledBack, "Write, rolled back"),
                    agent_log::Bar::Fail => (LineTone::Failed, "Write, failed"),
                };
                out.insert(*ix, Piece { seg: TxnSeg { tone, write: true, failed: false, start: true, end: true, open: false, txn: None, span: usize::MAX, label: label.into() }, carry_in: false, carry_out: false, key: None, lit: false });
            }
        }
    }
    // Board "agent-kinds": a transaction's line joins several entries. One
    // statement on its own (an autocommitted write, a transaction of one row)
    // has no line; a span that goes on in another run keeps its pieces.
    let mut rows_of: HashMap<(String, usize), usize> = HashMap::new();
    for p in out.values() {
        if let Some(k) = &p.key {
            *rows_of.entry(k.clone()).or_default() += 1;
        }
    }
    out.retain(|_, p| p.carry_in || p.carry_out || p.key.as_ref().is_some_and(|k| rows_of.get(k).copied().unwrap_or(0) > 1));
    (out, runs)
}

fn glyph_icon(kind: MarkKind, tight: bool) -> AnyElement {
    if tight { StateMark::new(kind).tight().into_any_element() } else { StateMark::new(kind).into_any_element() }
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
