//! Agent mode in the window (phase 9, docs/PHASE9.md): the Agent page in
//! the side panel, the terminals' Agent mode switch and Step chips. It
//! draws and routes; the record is `AgentSteps`, the mode is `AgentMode`,
//! and the log's words, threads and filters are `crate::agent_log`.

use std::collections::HashSet;

use gpui_kit::AppContext as _;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, v_flex};
use gpui_kit::{
    AnyElement, App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, Window, div, prelude::FluentBuilder as _,
};
use jnana_terminal::{RunBy, TerminalTab};
use jnana_ui::{AppIcon, EmptyState, EventRow, FactList, Legend, LineDiff, LinkButton, PointerRow, RailHead, SectionHeader, Stamp, Tone, divider};
use uuid::Uuid;

use super::{SidebarView, Workspace};
use crate::agent_log::{self, Facts, Filter, Item, Kind, Line, Place, View, Who};
use crate::agent_mode::AgentMode;
use crate::agent_steps::{AgentSteps, Entry};

/// Where a waiting line's pointer leads: the terminal with the card, or
/// the file tab with the delete card.
#[derive(Clone)]
enum Pointer {
    Terminal(Entity<TerminalTab>),
    File(gpui_kit::EntityId),
}

/// The page's log state: the tab in front and the exact answers open.
#[derive(Default)]
pub(super) struct LogState {
    pub filter: Filter,
    pub answers_open: HashSet<(Uuid, usize)>,
    /// Code runs over 10 steps the user unfolded ("Show N more").
    pub runs_unfolded: HashSet<jnana_db::CodeRunId>,
    /// An entry to bring into view on the next draw (a link selected it).
    pub scroll_to: std::cell::Cell<Option<usize>>,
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

    /// A Step chip: the Agent page, with that step selected.
    pub(super) fn show_agent_step(&mut self, connection: Uuid, step: u32, window: &mut Window, cx: &mut Context<Self>) {
        let steps = AgentSteps::global(cx);
        let Some(ix) = steps.read(cx).step_entry(connection, step) else { return };
        self.show_sidebar_view(SidebarView::Agent, cx);
        self.select_agent_entry(connection, ix, window, cx);
    }

    /// A block's label in a terminal ("Claude Code · Find late refunds ·
    /// step 6", canvas agent activity, EntryPoints): the Agent page with
    /// that step selected and its exact answer open.
    pub fn show_agent_step_answer(&mut self, connection: Uuid, step: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = AgentSteps::global(cx).read(cx).step_entry(connection, step) else { return };
        self.agent_log.filter = Filter::All;
        self.agent_log.answers_open.insert((connection, ix));
        self.show_agent_step(connection, step, window, cx);
    }

    /// Whether "Show agent activity" has a page to show: the connection in
    /// front is in agent mode (the palette offers the command only then).
    pub fn agent_activity_available(&self, cx: &App) -> bool {
        self.conns.active_id().is_some_and(|c| AgentMode::is_on(c, cx))
    }

    /// Selecting an entry brings up its tab and scrolls to its block.
    fn select_agent_entry(&mut self, connection: Uuid, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let steps = AgentSteps::global(cx);
        let entry = steps.read(cx).entries(connection).get(ix).cloned();
        self.agent_rail_pick = None;
        // QA pass 2: the selected entry comes into view (a link to it did
        // nothing visible when it was off screen).
        self.agent_log.scroll_to.set(Some(ix));
        steps.update(cx, |s, cx| {
            s.selected = Some((connection, ix));
            cx.notify();
        });
        let Some(entry) = entry else { return };
        if let Some(file) = entry.file.as_ref().and_then(|f| f.upgrade()) {
            self.show_tab(file.entity_id(), window, cx);
            return;
        }
        let Some(tab) = entry.tab.and_then(|t| t.upgrade()) else { return };
        self.select_terminal(&tab, window, cx);
        if let Some(block) = entry.block {
            tab.update(cx, |t, cx| {
                let at = t.blocks().iter().position(|b| b.id == block);
                t.reveal_block(at, cx);
            });
        }
    }

    /// The log's tab in front ("All", "Needs you", "Changes", "Problems").
    pub fn agent_log_tab(&self) -> &'static str {
        self.agent_log.filter.label()
    }

    /// The log's lines for `connection`: each entry read once into what it
    /// shows (`agent_log::view`). The user's own runs are left out: they
    /// are in the results' Activity and the terminal itself (canvas move).
    fn agent_lines(&self, connection: Uuid, agent: &str, entries: &[Entry], cx: &App) -> Vec<Line> {
        let record = AgentSteps::try_global(cx);
        let now = chrono::Local::now();
        entries
            .iter()
            .enumerate()
            .filter(|(_, e)| !(e.by == RunBy::You && e.block.is_some()))
            .map(|(ix, e)| {
                let tab = e.tab.as_ref().and_then(|t| t.upgrade());
                let block = tab.as_ref().and_then(|t| e.block.and_then(|id| t.read(cx).blocks().iter().position(|b| b.id == id).map(|at| (at, t.read(cx).blocks()[at].clone()))));
                let outcome = e.outcome.clone().or_else(|| block.as_ref().map(|(_, b)| b.outcome_word())).unwrap_or_default();
                let sql = e.sql.clone().or_else(|| block.as_ref().map(|(_, b)| b.input.clone())).unwrap_or_default();
                let writes = matches!(
                    jnana_db::sql::first_keyword(&sql).to_uppercase().as_str(),
                    "INSERT" | "UPDATE" | "DELETE" | "MERGE" | "CREATE" | "ALTER" | "DROP" | "TRUNCATE" | "COMMIT"
                );
                let file = e.file.as_ref().and_then(|f| f.upgrade());
                // "Terminal 2", not "Claude Code · Terminal 2": the agent
                // leads the line already.
                // The record keeps the program (the key); the page says the
                // registered name (QA).
                let actor = match e.actor.as_deref() {
                    Some(program) => crate::agents::shown_name(Some(connection), program, cx),
                    None => agent.to_string(),
                };
                let actor = actor.as_str();
                let tab_title = tab.as_ref().map(|t| agent_log::tab_label(t.read(cx).title().as_ref(), actor));
                let place = match (&file, &tab_title) {
                    (Some(file), _) => Some(Place { icon: AppIcon::Query, label: file_label(file, cx), detail: None }),
                    (None, Some(title)) => Some(Place { icon: AppIcon::Terminal, label: title.clone(), detail: block.as_ref().map(|(at, _)| format!("· block {}", at + 1)) }),
                    _ => None,
                };
                let who = match e.by {
                    RunBy::Agent | RunBy::Assisted => Who::Agent(actor.to_string()),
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
                    // line leads with the name (QA pass 2: "RaviBot claude
                    // Code connected").
                    title: match e.actor.as_deref().and_then(|p| e.title.strip_prefix(&format!("{p} "))) {
                        Some(rest) => format!("{actor} {rest}"),
                        None => e.title.clone(),
                    },
                    name: e.name.clone(),
                    tag: e.tag.clone(),
                    outcome,
                    writes,
                    place,
                    queries: e.queries.clone(),
                    repeat: e.repeat,
                    told,
                    waiting_in: tab_title.or_else(|| file.as_ref().map(|f| file_label(f, cx))),
                    clock: at.format("%H:%M:%S").to_string(),
                };
                Line::new(ix, at, facts)
            })
            .collect()
    }

    /// A write of the agent's waiting for the user's OK: one line pointing
    /// to its terminal's approval card, where it is answered (canvas move:
    /// the card and its buttons stay there).
    fn waiting_write_line(&self, connection: Uuid, agent: &str, ix: usize, cx: &App) -> Option<(Line, Entity<TerminalTab>)> {
        self.terminals_of(connection).into_iter().find_map(|tab| {
            let w = tab.read(cx).approval_summary()?;
            let title = agent_log::tab_label(tab.read(cx).title().as_ref(), agent);
            let dry = matches!(w.kind, jnana_terminal::ApprovalKind::DryRun);
            // What it wants to run, by name (its step's), else its first
            // words: never a bare verb ("wants to do", QA pass 2, 63).
            let named = w.step.and_then(|step| {
                let steps = AgentSteps::try_global(cx)?;
                let s = steps.read(cx);
                let ix = s.step_entry(connection, step)?;
                s.entries(connection).get(ix)?.name.clone()
            });
            let subject = named.unwrap_or_else(|| first_words(&w.sql));
            let text = if dry { format!("asks to dry-run “{subject}”") } else { format!("wants to run “{subject}”") };
            let sentence = w.question.as_ref().filter(|_| !dry).map_or_else(|| w.line.clone(), |q| format!("{} {}", q.title, q.description));
            let pointer = if w.needs_name && !dry { format!("Type its name in {title}") } else { format!("Allow or Don’t allow in {title}") };
            let view = View {
                icon: AppIcon::Lasts,
                tone: Tone::Warning,
                text,
                place: None,
                sentence: Some(sentence).filter(|s| !s.trim().is_empty()),
                quote: None,
                stamp: None,
                facts: Vec::new(),
                pointer: Some(pointer),
                answer: Vec::new(),
                told: None,
                diff: None,
                compact: false,
                kind: Kind::Waiting,
            };
            // When it began to wait (the card came), not now (QA D6).
            let at = AgentSteps::try_global(cx).and_then(|s| s.read(cx).facts(connection).waiting_since).unwrap_or_else(chrono::Local::now);
            Some((Line { ix, who: Who::Agent(agent.to_string()), step: w.step, reason: String::new(), at, presence: false, view }, tab))
        })
    }

    /// A file of `connection` whose delete card (an agent's `delete_file`)
    /// waits for the user: one Needs you line pointing to its tab.
    fn waiting_delete_line(&self, connection: Uuid, agent: &str, ix: usize, cx: &App) -> Option<(Line, Entity<jnana_query::QueryTab>)> {
        self.all_query_tabs().into_iter().find_map(|file| {
            let f = file.read(cx);
            if f.connection(cx) != Some(connection) {
                return None;
            }
            let by = f.delete_asking()?.to_string();
            let label = file_label(&file, cx);
            let view = View {
                icon: AppIcon::Lasts,
                tone: Tone::Warning,
                text: format!("asks to delete {label}"),
                place: None,
                sentence: Some("It moves to the Trash if you choose Delete; you can put it back from there.".to_string()),
                quote: None,
                stamp: None,
                facts: Vec::new(),
                pointer: Some(format!("Delete or Don’t delete in {label}")),
                answer: Vec::new(),
                told: None,
                diff: None,
                compact: false,
                kind: Kind::Waiting,
            };
            // The agent by its name now (QA pass 2: after a rename to OpsBot
            // the card's own "RaviBot" stayed); the card's name only when no
            // agent is known here.
            let who = if !agent.is_empty() && agent != "Agent" { agent.to_string() } else if by.is_empty() { "Agent".to_string() } else { crate::agents::shown_name(Some(connection), &by, cx) };
            Some((Line { ix, who: Who::Agent(who), step: None, reason: String::new(), at: chrono::Local::now(), presence: false, view }, file.clone()))
        })
    }

    /// The Agent page (canvas Session): the header, "Agent activity" with
    /// its tabs, the log in threads, and the legend.
    pub(super) fn render_agent_page(&self, connection: Uuid, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let steps = AgentSteps::global(cx);
        // What the page shows, read once: the listeners below need `cx`.
        let (selected, entries) = {
            let record = steps.read(cx);
            (record.selected.filter(|(c, _)| *c == connection).map(|(_, ix)| ix), record.entries(connection).to_vec())
        };
        let name = jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.display_name()).unwrap_or_default();
        // The agent by its name once one is known (QA D3: "What Agent
        // does…" before and after Claude Code connected).
        let agent_name = super::agent_status_ui::connected_agent(connection, cx);
        let agent = agent_name.clone().unwrap_or_else(|| "Agent".to_string());
        // Canvas Header: the status follows the session (Working at least
        // 1 s, Active 60 s after a step, Waiting, Idle, Left), with the step
        // rail, the hold line (Release, confirmed), the Always allowed chip
        // and the finished terminals.
        let header = div().flex_none().child(self.render_agent_header(connection, &agent, cx));
        let mut lines = self.agent_lines(connection, &agent, &entries, cx);
        let waiting = self.waiting_write_line(connection, &agent, entries.len(), cx);
        let waiting_tab = waiting.as_ref().map(|(_, tab)| tab.clone());
        lines.extend(waiting.map(|(line, _)| line));
        // A delete card of the agent's open in a file tab waits for the
        // user too (Needs you).
        let deleting = self.waiting_delete_line(connection, &agent, entries.len() + 1, cx);
        let deleting_file = deleting.as_ref().map(|(_, f)| f.entity_id());
        lines.extend(deleting.map(|(line, _)| line));
        let filter = self.agent_log.filter;
        let counts = agent_log::counts(&lines);
        let items = agent_log::layout(&lines, filter);

        // Like a log: new rows come into view while the user is at the
        // bottom (or on first showing it); scrolled up to read, their
        // place is kept.
        let size = activity_size(&entries) + usize::from(waiting_tab.is_some()) + usize::from(deleting_file.is_some());
        let scroll = &self.agent_activity_scroll;
        let before = self.agent_activity_seen.replace(Some((connection, size)));
        if follows_new_rows(before, connection, size, scroll.offset().y, scroll.max_offset().y) {
            scroll.scroll_to_bottom();
        }

        let tabs = TabBar::new("agent-filter")
            .underline()
            .small()
            .w_full()
            .flex_none()
            .selected_index(Filter::ALL.iter().position(|f| *f == filter).unwrap_or(0))
            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                this.agent_log.filter = Filter::ALL.get(*ix).copied().unwrap_or_default();
                cx.notify();
            }))
            .children(Filter::ALL.iter().zip(counts).map(|(f, n)| {
                let tone = if *f == Filter::NeedsYou && n > 0 { Tone::Warning.fg(cx) } else { theme.muted_foreground };
                // A count only above 0; All always says how many. Too narrow
                // for all four, the kit's tab bar scrolls: no label is cut.
                Tab::new().label(f.label()).when(n > 0 || *f == Filter::All, |t| t.suffix(Label::new(n.to_string()).text_xs().text_color(tone)))
            }));

        // A rail pick: its steps are selected, the first brought into view.
        let picked = self.rail_picked(connection);
        if self.agent_scroll_to_pick.take()
            && let Some(row) = items.iter().position(|i| matches!(i, Item::Entry { ix, .. } if picked.contains(ix)))
        {
            scroll.scroll_to_item(row);
        }
        let scroll_to = self.agent_log.scroll_to.take();
        if let Some(row) = scroll_to.and_then(|want| items.iter().position(|i| matches!(i, Item::Entry { ix, .. } if *ix == want))) {
            scroll.scroll_to_item(row);
        }
        // 17c: a code run's steps are grouped under its head (its reason,
        // state and what the agent was told); the head only selects.
        let mut headed: std::collections::HashSet<jnana_db::CodeRunId> = std::collections::HashSet::new();
        let mut run_heads: std::collections::HashMap<usize, AnyElement> = std::collections::HashMap::new();
        // Each step's run (and whether it lives), and each run's last step
        // shown: its line ends there once the run ended.
        let mut run_of: std::collections::HashMap<usize, (jnana_db::CodeRunId, bool)> = std::collections::HashMap::new();
        let mut last_of: std::collections::HashMap<jnana_db::CodeRunId, usize> = std::collections::HashMap::new();
        let mut steps_of: std::collections::HashMap<jnana_db::CodeRunId, Vec<usize>> = std::collections::HashMap::new();
        for item in &items {
            let Item::Entry { ix, .. } = item else { continue };
            let Some(step) = lines.iter().find(|l| l.ix == *ix).and_then(|l| l.step) else { continue };
            let Some(head) = crate::agents::code::run_of_step(connection, step, cx) else { continue };
            run_of.insert(*ix, (head.id, !head.ended));
            last_of.insert(head.id, *ix);
            steps_of.entry(head.id).or_default().push(*ix);
            if headed.insert(head.id) {
                let mut h = jnana_ui::RunHead::new(format!("agent-run-{}", head.id), head.reason.clone(), head.tone).ended(head.ended).meta(head.meta.clone());
                if let Some(o) = &head.outcome {
                    h = h.outcome(o.clone());
                }
                if let Some(told) = &head.told {
                    h = h.told(&head.agent, told);
                }
                run_heads.insert(*ix, div().mt_1().child(h).into_any_element());
            }
        }
        // 17c (decision 24, as the results' Activity): a run of more than 10
        // steps shows its last 5 after "Steps 1 to N · Show N more", unless
        // the user unfolded it or a step in the fold is selected.
        let mut folded: std::collections::HashMap<usize, (jnana_db::CodeRunId, usize)> = std::collections::HashMap::new();
        let mut hidden: HashSet<usize> = HashSet::new();
        for (id, ixs) in &steps_of {
            if ixs.len() <= jnana_activity::runs::MAX_STEPS || self.agent_log.runs_unfolded.contains(id) {
                continue;
            }
            let n = ixs.len() - jnana_activity::runs::FOLDED_TAIL;
            if ixs[..n].iter().any(|ix| selected == Some(*ix) || picked.contains(ix)) {
                continue;
            }
            folded.insert(ixs[0], (*id, n));
            hidden.extend(ixs[..n].iter().copied());
        }
        let mut rows: Vec<AnyElement> = Vec::new();
        for (at, item) in items.into_iter().enumerate() {
            match item {
                // Its place in the log keeps it apart from the agent's other
                // heads (QA: two heads of one agent shared an id).
                Item::Head { actor, meta, why } => rows.push(div().mt_1().child(RailHead::new(format!("agent-head-{at}"), actor).meta(meta).why(why)).into_any_element()),
                // Named for a screen reader ("12 min later"), as it reads.
                Item::Break(text) => rows.push(div().id(format!("agent-break-{at}")).aria_label(text.clone()).test_support().mx_1p5().mt_1().mb_2p5().child(divider(text)).into_any_element()),
                Item::Entry { ix, rail, end, why } => {
                    let Some(line) = lines.iter().find(|l| l.ix == ix) else { continue };
                    if let Some(head) = run_heads.remove(&ix) {
                        rows.push(head);
                    }
                    if let Some((id, n)) = folded.get(&ix).copied() {
                        rows.push(
                            div()
                                .pl(gpui_kit::rems(2.4))
                                .py_0p5()
                                .child(
                                    Button::new(format!("agent-run-more-{id}"))
                                        .link()
                                        .xsmall()
                                        .label(format!("Steps 1 to {n} · Show {n} more"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.agent_log.runs_unfolded.insert(id);
                                            cx.notify();
                                        })),
                                )
                                .into_any_element(),
                        );
                    }
                    if hidden.contains(&ix) {
                        continue;
                    }
                    let on_pointer = if ix == entries.len() {
                        waiting_tab.clone().map(Pointer::Terminal)
                    } else if ix == entries.len() + 1 {
                        deleting_file.map(Pointer::File)
                    } else {
                        None
                    };
                    let run = run_of.get(&ix).map(|(id, live)| {
                        let part = if !live && last_of.get(id) == Some(&ix) { jnana_ui::RunPart::Last } else { jnana_ui::RunPart::Step };
                        (part, *live)
                    });
                    rows.push(self.render_line(connection, line, (rail, end, why), run, selected == Some(ix) || picked.contains(&ix), on_pointer, cx));
                }
            }
        }
        // Only presence so far (mode on, it connected): those lines, then
        // what will show here.
        let empty = (lines.iter().all(|l| l.presence) && filter == Filter::All).then(|| {
            let who = agent_name.clone().unwrap_or_else(|| "an agent".to_string());
            EmptyState::new("agent-empty", AppIcon::Agent, "Nothing yet").description(format!("What {who} does on {name} shows here, step by step, with its reasons and where it happened."))
        });
        let none_here = (empty.is_none() && rows.is_empty()).then(|| {
            let what = match filter {
                Filter::NeedsYou => "Nothing waits for you.",
                Filter::Changes => "No changes yet.",
                Filter::Problems => "No problems.",
                Filter::All => "Nothing yet.",
            };
            EmptyState::new("agent-none-here", AppIcon::Agent, what).inline()
        });
        let mut agents: Vec<String> = Vec::new();
        for l in &lines {
            if let Who::Agent(n) = &l.who
                && !agents.contains(n)
            {
                agents.push(n.clone());
            }
        }
        if agents.is_empty()
            && let Some(a) = &agent_name
        {
            agents.push(a.clone());
        }

        v_flex()
            .id("agent-page")
            .test_support()
            .size_full()
            .bg(theme.sidebar)
            .text_color(theme.sidebar_foreground)
            .child(header)
            .child(div().flex_none().child(SectionHeader::new("agent-activity-section", "Agent activity")))
            // The section's 14 px inset, as its header has (QA D2).
            .child(div().flex_none().w_full().min_w_0().px(gpui_kit::rems(0.875)).child(tabs))
            .child(
                v_flex()
                    .id("agent-activity")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .px_1p5()
                    .pt_2()
                    .pb_3()
                    .gap_px()
                    .overflow_y_scroll()
                    .track_scroll(&self.agent_activity_scroll)
                    .children(rows)
                    // Right under the presence lines, as the canvas's Empty
                    // board has it, not centred in the panel's height.
                    .children(empty.map(|e| div().flex_none().w_full().pt_4().child(e)))
                    .children(none_here),
            )
            .child(div().flex_none().child(Legend::new("agent-legend", agents)))
            .into_any_element()
    }

    /// One entry (EventRow): in its thread or on its own, its place, what
    /// happened, the user's part, the facts, where it waits, and its exact
    /// answer behind `{ }`. A click selects it (its tab forward, its block
    /// shown); the place does the same; a pointer brings up where it waits.
    /// `(rail, end, why)`: on its thread's line, the last of it, its own
    /// reason when not the thread's.
    fn render_line(
        &self,
        connection: Uuid,
        line: &Line,
        (rail, end, why): (bool, bool, Option<String>),
        run: Option<(jnana_ui::RunPart, bool)>,
        selected: bool,
        waiting_tab: Option<Pointer>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ix = line.ix;
        let id = format!("agent-entry-{ix}");
        let v = &line.view;
        let (actor, actor_tone, mark) = match (&line.who, rail) {
            (Who::Jnana, _) => ("Jnana".to_string(), Tone::Muted, None),
            (_, true) => (String::new(), Tone::Agent, None),
            (Who::Agent(name), false) => (name.clone(), Tone::Agent, Some(name.clone())),
            (Who::You, false) => ("You".to_string(), Tone::Normal, None),
        };
        let mut row = EventRow::new(id.clone(), v.icon, v.tone, actor, v.text.clone()).actor_tone(actor_tone).time(line.at.format("%H:%M:%S").to_string());
        if let Some(step) = line.step {
            row = row.step(step);
        }
        if let Some(agent) = mark {
            row = row.mark(agent);
        }
        if let Some(p) = &v.place {
            row = row.place(LinkButton::new(format!("{id}-where"), p.icon, p.label.clone()).detail(p.detail.clone().unwrap_or_default()).on_click(cx.listener(
                move |this, _, window, cx| this.select_agent_entry(connection, ix, window, cx),
            )));
        }
        if let Some(s) = &v.sentence {
            row = row.sentence(s.clone());
        }
        if let Some(why) = why {
            row = row.why(why);
        }
        if let Some(q) = &v.quote {
            row = row.quote(q.clone());
        }
        if let Some(s) = &v.stamp {
            row = row.stamp(Stamp::new(format!("{id}-stamp"), s.clone()));
        }
        let mut facts = FactList::new(format!("{id}-facts"));
        for f in &v.facts {
            facts = if f.mono {
                facts.fact_mono(f.label.clone(), f.value.clone())
            } else if f.tone == Tone::Normal {
                facts.fact(f.label.clone(), f.value.clone())
            } else {
                facts.fact_tone(f.label.clone(), f.value.clone(), f.tone)
            };
        }
        row = row.facts(facts);
        // 17l: an edit's lines; a click goes to the file, where ⌘Z undoes it.
        if let Some((lines, more)) = &v.diff {
            row = row.diff(
                LineDiff::new(format!("{id}-diff"), lines.clone())
                    .more(Some(*more))
                    .on_open(cx.listener(move |this, _, window, cx| this.select_agent_entry(connection, ix, window, cx))),
            );
        }
        if let Some(p) = &v.pointer {
            let pointer = PointerRow::new(format!("{id}-wait"), p.clone());
            row = row.pointer(match waiting_tab {
                Some(Pointer::Terminal(tab)) => pointer.on_click(cx.listener(move |this, _, window, cx| this.select_terminal(&tab, window, cx))),
                Some(Pointer::File(file)) => pointer.on_click(cx.listener(move |this, _, window, cx| this.show_tab(file, window, cx))),
                None => pointer.on_click(cx.listener(move |this, _, window, cx| this.select_agent_entry(connection, ix, window, cx))),
            });
        }
        if !v.answer.is_empty() {
            let open = self.agent_log.answers_open.contains(&(connection, ix));
            // 17k: what the agent was told, as plain facts (no JSON lines).
            row = match &v.told {
                Some(told) => {
                    let agent = match &line.who {
                        Who::Agent(name) => name.clone(),
                        _ => "The agent".to_string(),
                    };
                    row.told(&agent, told)
                }
                None => row.answer(v.answer.clone()),
            };
            row = row.answer_open(open).on_answer({
                let me = cx.entity().downgrade();
                move |to, _, cx| {
                    _ = me.update(cx, |this, cx| {
                        if to {
                            this.agent_log.answers_open.insert((connection, ix));
                        } else {
                            this.agent_log.answers_open.remove(&(connection, ix));
                        }
                        cx.notify();
                    });
                }
            });
        }
        if v.compact {
            row = row.compact().quiet();
        }
        // 17c: a code run's step sits on the run's own line.
        if let Some((part, live)) = run {
            row = row.in_run(part, live);
        } else if end {
            row = row.rail_end();
        } else if rail {
            row = row.rail();
        }
        row.selected(selected).on_click(cx.listener(move |this, _, window, cx| this.select_agent_entry(connection, ix, window, cx))).into_any_element()
    }
}

/// A file tab as the log names it: its file, else its title.
/// A statement's first words on one line, cut at 40 characters with "…"
/// (a waiting write with no name: "wants to run “do $$ begin update…”").
fn first_words(sql: &str) -> String {
    let line = sql.split_whitespace().collect::<Vec<_>>().join(" ");
    let line = line.trim_end_matches(';');
    match line.char_indices().nth(40) {
        Some((cut, _)) => format!("{}…", line[..cut].trim_end()),
        None => line.to_string(),
    }
}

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

    #[test]
    fn a_waiting_write_names_its_first_words() {
        assert_eq!(first_words("delete from orders\n  where id = 4;"), "delete from orders where id = 4");
        assert_eq!(first_words("do $$ begin update orders set status='paid' where id=3; end $$;"), "do $$ begin update orders set status='pa…");
    }
}
