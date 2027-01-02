//! Agent status and Release on the Agent page (Phase 14, canvas
//! agent-status, approved 9 Dec 2026): the status row that follows the
//! session (`crate::agent_status`), the 10-minute step rail, the hold line
//! with its Release icon button and confirmation, the strips' state chips
//! (pushed every second while they change), and Release itself.

use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div, rems,
};
use jnana_connections::ConnectionRegistry;
use jnana_ui::agent_status::{RELEASE_ICON, release_tooltip};
use gpui_kit::prelude::FluentBuilder as _;
use jnana_ui::{AgentMark, AgentTone, AllowChip, AppIcon, AppPrefs, ConfirmPopover, StatusDot, Tone};
use uuid::Uuid;

use super::{SidebarView, Workspace};
use crate::agent_status::{HoldFacts, RAIL_SLOTS, Status, hold_line, hold_sub, rail, status, write_verbs};
use crate::agent_steps::{AgentState, AgentSteps};
use crate::agents::release::{Hold, Released};
use crate::agents::wait_notify::{self, Wait, WaitKind};

/// The tag of a "{agent} connected" macOS notification (board AN4).
const CONNECTED_TAG: &str = "jnana-connected:";

/// The id of a "{agent} connected" toast, one per agent (board AN3).
struct ConnectedToast;

/// What the Agent page and the strips show for one connection, read once.
pub(super) struct AgentView {
    pub status: Status,
    pub rail: [u8; RAIL_SLOTS],
    pub hold: Option<HoldView>,
}

/// The hold line and its confirmation.
pub(super) struct HoldView {
    /// "since 16:02 · 1 terminal" (the Agent panel's hold line).
    pub sub: String,
    /// "since 16:02" alone: the hold line in a narrow panel (canvas AG).
    pub when: String,
    /// Phase 21b: "Holds a transaction open: UPDATE, 14 rows" (ochre).
    pub txn: Option<String>,
    /// The confirmation's lines: (text, strong).
    pub confirm: Vec<(String, bool)>,
}

/// What the status tick compares, to redraw only on a change.
#[derive(Default)]
pub(super) struct StatusTick(pub HashMap<Uuid, (Status, [u8; RAIL_SLOTS])>);

fn local(at: chrono::DateTime<chrono::Utc>) -> chrono::DateTime<chrono::Local> {
    at.with_timezone(&chrono::Local)
}

/// A file tab's name as the agent's lines say it: its file, else its title.
fn file_name(file: &Entity<jnana_query::QueryTab>, cx: &App) -> String {
    let tab = file.read(cx);
    tab.file_path().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| tab.title().to_string())
}

/// "2 terminals and retest.sql", "Terminal 1", "retest.sql and query.sql".
fn yours_words(terminals: &[String], files: &[String]) -> String {
    let mut parts: Vec<String> = Vec::new();
    match terminals.len() {
        0 => {}
        1 => parts.push(terminals[0].clone()),
        n => parts.push(format!("{n} terminals")),
    }
    parts.extend(files.iter().cloned());
    match parts.len() {
        0 => String::new(),
        1 => parts.remove(0),
        _ => {
            let last = parts.pop().unwrap_or_default();
            format!("{} and {last}", parts.join(", "))
        }
    }
}

/// The agent's own open transaction among the holder's tabs: where, and
/// its words ("DELETE, 3 rows"). In a terminal only one the agent began
/// (its BEGIN, or its write with its Autocommit off: `agent_own_txn`, the
/// answers' opened_by "agent"); the user's transaction in the agent's
/// terminal is the user's, not the agent's hold (Run 5 D1–D10).
fn open_txn(hold: &Hold, cx: &App) -> Option<(String, Vec<String>, Option<u64>)> {
    let registry = ConnectionRegistry::global(cx).read(cx);
    let terminals = hold
        .terminals
        .iter()
        .filter(|t| t.read(cx).agent_own_txn().is_some())
        .filter_map(|t| Some((t.read(cx).title().to_string(), t.read(cx).session_key()?)));
    // A file's by the same rule: one the user wrote or ran in, or opened,
    // is theirs, in a file the agent made too.
    let files = hold.files.iter().filter(|f| !f.read(cx).users_txn_open(cx)).filter_map(|f| Some((file_name(f, cx), f.read(cx).session_key(cx)?)));
    terminals.chain(files).find_map(|(at, key)| {
        let txn = registry.txn(key)?;
        let rows = (!txn.uncounted()).then_some(txn.rows_changed);
        Some((at, write_verbs(&txn.writes.to_vec()), rows))
    })
}

/// What of the agent's waits for the user in its terminals, as the
/// confirmation and the agent's answer name it.
fn waiting_things(hold: &Hold, cx: &App) -> Vec<String> {
    let mut out = Vec::new();
    for tab in &hold.terminals {
        let t = tab.read(cx);
        let title = t.title();
        if t.holds_write() {
            out.push(format!("its write waiting for your Commit or Roll back in {title}"));
        } else if t.awaits_approval() {
            out.push(format!("its write waiting for your OK in {title}"));
        }
        if t.ask().is_some() {
            out.push(format!("its statement in {title}'s prompt"));
        }
    }
    out
}

/// What of the agent's is running now: it isn't stopped by Release; it
/// finishes, and then the tab is the user's (its answer says released).
fn running_things(hold: &Hold, cx: &App) -> Vec<String> {
    let terminals = hold.terminals.iter().filter(|t| t.read(cx).is_running()).map(|t| format!("A statement is running in {}; it finishes, then the terminal is yours.", t.read(cx).title()));
    let files = hold.files.iter().filter(|f| f.read(cx).is_running()).map(|f| format!("{} is running; it finishes, then the file is yours.", file_name(f, cx)));
    terminals.chain(files).collect()
}

impl Workspace {
    /// The status, rail and hold of the agent on `connection`.
    pub(super) fn agent_view(&self, connection: Uuid, cx: &App) -> AgentView {
        let now = chrono::Local::now();
        let mut facts = AgentSteps::try_global(cx).map(|s| s.read(cx).facts(connection)).unwrap_or_default();
        let name = ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.display_name()).unwrap_or_default();
        let hold = crate::agents::hold_of(connection, cx);
        if facts.agent.is_empty() {
            // QA Run 11: an agent is named here only when it worked here or
            // holds the connection; another connection's agent never reads
            // "Active" over this one's "Nothing yet".
            facts.agent = connected_agent(connection, cx).unwrap_or_default();
        } else {
            // The record keeps the program (the key); the header and the
            // pill say the registered name (QA).
            facts.agent = crate::agents::shown_name(Some(connection), &facts.agent, cx);
        }
        // QA P20-5: a write of the agent's held on the user's open
        // transaction waits for the user whatever later calls set (an
        // async run's call returns at once; a later read set it Active).
        if !matches!(facts.state, AgentState::WaitingOk(_) | AgentState::WaitingCommit(_) | AgentState::Waiting(_))
            && let Some(held) = self.terminals_of(connection).into_iter().find(|t| t.read(cx).holds_write())
        {
            // Board LN4: it waits for a Commit, not an OK (the status bar
            // said "your OK" here).
            facts.state = AgentState::WaitingCommit(held.read(cx).title().to_string());
        }
        // A write or a handed statement of the agent's waits in its terminal.
        let asks = hold.as_ref().map(|h| waiting_things(h, cx)).unwrap_or_default();
        let facts_hold = HoldFacts { held: hold.is_some(), left: hold.as_ref().and_then(|h| h.left).map(|(a, b)| (local(a), local(b))) };
        let mut st = status(&facts, &facts_hold, &name, now);
        // QA Run 12 (defect 8): a drop (no goodbye) can resume until its
        // hold frees: said so, as the log line says it, never "Left".
        if let Some(h) = hold.as_ref().filter(|h| h.dropped)
            && let Some((_, until)) = h.left
            && st.tone == Some(AgentTone::Left)
        {
            let until = crate::agent_status::clock(local(until));
            st.title = format!("{} dropped; it can resume until {until}", h.agent);
            st.chip = Some(jnana_ui::AgentChip { tone: AgentTone::Left, text: format!("Dropped · can resume until {until}").into() });
        }
        // QA Run 11b: a clean leave with its own transaction open: why it
        // still holds the connection, in the header and the pill.
        if let Some(h) = hold.as_ref().filter(|h| h.left_txn) {
            st.title = format!("{} left a transaction open on {name}", h.agent);
            st.pill = st.title.clone();
            if let Some((_, frees)) = h.left {
                st.detail = format!("Its terminal and transaction become yours at {} unless {} resumes; Release… hands them over now", crate::agent_status::clock(local(frees)), h.agent);
            }
        }
        // 17c: a code run on top (Running code, its waits, "You stopped …").
        let run = crate::agents::code::run_on(connection, cx);
        let st = match &run {
            Some((r, _)) => crate::agent_status::with_code_run(st, r, &facts.agent, &name, now),
            None => st,
        };
        // QA Run 12 (defect 10): a connection that isn't connected (lost,
        // disconnected, failed) never reads "idle" or "active" for the
        // agent there: it says so.
        // An agent terminal there with a live session of its own is
        // connected, whatever the shared connection says.
        let terminal_live = self.terminals_of(connection).iter().any(|t| t.read(cx).agent().is_some() && t.read(cx).session().is_some() && !t.read(cx).session_lost());
        // A silent tunnel is said over that too: its terminals go through it.
        let state = self.connection_state(connection, cx);
        let silent = state == jnana_ui::status::ConnState::NotAnswering;
        let st = if terminal_live && !silent { st } else { not_connected_status(st, &facts.agent, &name, &state) };
        let hold_view = hold.map(|h| {
            // "Terminal 2", not "Claude Code · Terminal 2" (QA D4).
            let terminals: Vec<String> = h.terminals.iter().map(|t| crate::agent_log::tab_label(t.read(cx).title().as_ref(), &h.agent)).collect();
            let files: Vec<String> = h.files.iter().map(|f| file_name(f, cx)).collect();
            let txn = open_txn(&h, cx);
            // Phase 21b: the transaction on its own ochre line, under the
            // hold's ("Holds a transaction open: UPDATE, 14 rows").
            let sub = match &h.left {
                Some(_) => "Its terminals wait for it; release them now if you want them".to_string(),
                None => hold_sub(terminals.len(), files.len(), None),
            };
            let txn_line = txn.as_ref().map(|(_, verbs, rows)| {
                let mut what = verbs.clone();
                if let Some(rows) = rows {
                    what.push(if *rows == 1 { "1 row".into() } else { format!("{rows} rows") });
                }
                if what.is_empty() { "Holds a transaction open".to_string() } else { format!("Holds a transaction open: {}", what.join(", ")) }
            });
            let mut confirm = Vec::new();
            let yours = yours_words(&terminals, &files);
            if !yours.is_empty() {
                let one = terminals.len() + files.len() == 1;
                let (verb, them) = if one { ("becomes", "it") } else { ("become", "them") };
                confirm.push((format!("Its {yours} {verb} yours. Nothing in {them} is closed."), true));
            }
            if let Some((at, _, _)) = &txn {
                confirm.push((format!("The open transaction stays open, now yours: Commit or Roll back it in {at}."), true));
            }
            for what in &asks {
                confirm.push((format!("{} is cancelled; {} is told it didn’t run.", capital(what), h.agent), true));
            }
            for running in running_things(&h, cx) {
                confirm.push((running, true));
            }
            confirm.push((format!("{} is told you released it; its next call has to ask for the connection again.", h.agent), false));
            // Phase 20: "Holds postgres on localhost" over "since 18:18 · 1
            // terminal" ("until 18:40 · …" once it left).
            let full = hold_line(&name, local(h.since), h.left.map(|(_, frees)| local(frees)));
            let line = format!("Holds {name}");
            let when = full.strip_prefix(&line).map(str::trim).unwrap_or_default().to_string();
            let sub = if when.is_empty() { sub } else { format!("{when} · {sub}") };
            HoldView { sub, when, txn: txn_line, confirm }
        });
        AgentView { status: st, rail: rail(&facts.step_times, now), hold: hold_view }
    }

    /// Starts the 1 s status tick: the header, chips and pill follow the
    /// session's time ("4 s ago", Working for at least 1 s, the rail).
    pub(super) fn start_agent_ticker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Phase 20 (EP5): a click on a wait notification brings Jnana
        // forward with the step selected, its terminal shown and its block
        // flashed.
        let ws = cx.entity().downgrade();
        let handle = window.window_handle();
        cx.on_system_notification_response(move |response, cx| {
            let tag = response.tag.to_string();
            let ws = ws.clone();
            _ = handle.update(cx, move |_, window, cx| {
                cx.activate(true);
                window.activate_window();
                _ = ws.update(cx, |this, cx| this.answer_wait_notice(&tag, window, cx));
            });
        });
        self.agent_ticker = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let ticked = this.update_in(cx, |this, window, cx| {
                    let active = window.is_window_active();
                    this.tick_agent_status(cx);
                    this.tick_wait_notices(active, cx);
                    this.tick_connected_news(active, window, cx);
                });
                if ticked.is_err() {
                    break;
                }
            }
        }));
    }

    /// What agents wait on the user for now, as notifications would say
    /// it (EP5): a write to Allow or Deny, a Commit (wait_transaction or a
    /// held write), the agent-mode and allow-client dialogs.
    pub(super) fn agent_waits(&self, cx: &App) -> Vec<Wait> {
        let registry = ConnectionRegistry::global(cx).read(cx);
        let steps = AgentSteps::try_global(cx);
        let mut out = Vec::new();
        for tab in self.terminal_tabs() {
            let t = tab.read(cx);
            let connection = t.connection();
            let conn = registry.profile(connection).map(|p| p.display_name()).unwrap_or_default();
            let engine = registry.profile(connection).map(|p| p.engine).unwrap_or(jnana_db::Engine::DEFAULT);
            let program = t.agent_name().map(str::to_string).or_else(|| steps.as_ref().and_then(|s| s.read(cx).agent(connection).map(str::to_string)));
            let agent = match program {
                Some(p) => crate::agents::shown_name(Some(connection), &p, cx),
                None => connected_agent(connection, cx).unwrap_or_else(|| "An agent".to_string()),
            };
            let place = crate::agent_log::tab_label(t.title().as_ref(), &agent);
            let since = steps.as_ref().and_then(|s| s.read(cx).facts(connection).waiting_since).map(|at| at.format("%H:%M:%S").to_string()).unwrap_or_default();
            if let Some(w) = t.approval_summary() {
                let entry = w.step.and_then(|s| steps.as_ref()?.read(cx).step_entry(connection, s));
                let named = entry.and_then(|ix| steps.as_ref()?.read(cx).entries(connection).get(ix)?.name.clone());
                let what = named.unwrap_or_else(|| crate::agent_log::kind_words(&w.sql, engine));
                let (title, body) = wait_notify::ok_words(&agent, &what, w.step, &conn, &place);
                let step = w.step.map(|s| s.to_string()).unwrap_or_else(|| what.clone());
                out.push(Wait { key: format!("ok:{}:{step}@{since}", tab.entity_id()), connection, entry, title, body, kind: WaitKind::Ok, agent: Some(agent.clone()) });
            }
            if let Some(waiter) = t.commit_waiter().map(|a| a.to_string()).or_else(|| t.holds_write().then(|| agent.clone())) {
                let writes = t.session_key().and_then(|k| registry.txn(k)).filter(|x| !x.uncounted()).map(|x| x.writes.to_vec().len());
                let (title, body) = wait_notify::commit_words(&waiter, &conn, writes, &place);
                let entry = steps.as_ref().and_then(|s| {
                    let s = s.read(cx);
                    s.entries(connection).iter().rposition(|e| e.title == crate::agent_log::WAITS_FOR_COMMIT && e.outcome.is_none())
                });
                out.push(Wait { key: format!("commit:{}@{since}", tab.entity_id()), connection, entry, title, body, kind: WaitKind::Commit, agent: Some(crate::agents::shown_name(Some(connection), &waiter, cx)) });
            }
        }
        // Board AN: the first connect's question is the only dialog an agent
        // waits on (no agent mode).
        if let Some(asks) = cx.try_global::<crate::agents::asks::Asks>() {
            for key in asks.asking() {
                if let Some(rest) = key.strip_prefix("client:") {
                    let client = rest.split('\n').next().unwrap_or_default();
                    let (title, body) = wait_notify::client_words(client);
                    out.push(Wait { key: key.replace('\n', " "), connection: Uuid::nil(), entry: None, title, body, kind: WaitKind::Dialog, agent: None });
                }
            }
        }
        out
    }

    /// Posts and withdraws the wait notifications (EP5): only while Jnana
    /// is behind, and only with Preferences › Agents › "Notify me when an
    /// agent waits for me" on.
    fn tick_wait_notices(&mut self, active: bool, cx: &mut Context<Self>) {
        let enabled = AppPrefs::global(cx).prefs().agents.notify_waits;
        let waits = self.agent_waits(cx);
        let step = self.wait_notices.step(&waits, active, enabled);
        for w in step.post {
            cx.show_system_notification(gpui_kit::SystemNotification { tag: w.tag().into(), title: w.title.into(), body: w.body.into(), actions: Vec::new() });
        }
        for tag in step.withdraw {
            cx.dismiss_system_notification(&tag).detach();
        }
    }

    /// Board AN3/AN4: each connect of an allowed agent, told once: the kit
    /// toast "{agent} connected" while Jnana is in front, else the macOS
    /// notification (under Notify me when an agent waits). A click opens
    /// the Agent panel.
    pub(super) fn tick_connected_news(&mut self, active: bool, window: &mut Window, cx: &mut Context<Self>) {
        let news = cx.default_global::<crate::agents::ConnectedNews>().take();
        for agent in news {
            // Activity's "{agent} connected" comes when it arrives on a
            // connection (AgentSteps::arrive), where it works.
            let line = crate::agents::connected_line(&agent);
            if active {
                let ws = cx.entity().downgrade();
                let note = gpui_kit::component::notification::Notification::new()
                    .id1::<ConnectedToast>(gpui_kit::SharedString::from(agent.clone()))
                    .icon(Icon::new(AppIcon::Agent))
                    .title(gpui_kit::SharedString::from(line))
                    .placement(gpui_kit::Anchor::BottomRight)
                    .on_click(move |_, window, cx| {
                        _ = ws.update(cx, |this, cx| this.open_agent_activity(window, cx));
                    });
                window.push_notification(note, cx);
            } else if AppPrefs::global(cx).prefs().agents.notify_waits {
                let tag = format!("{CONNECTED_TAG}{agent}");
                let (title, body) = wait_notify::connected_words(&agent);
                cx.show_system_notification(gpui_kit::SystemNotification { tag: tag.into(), title: title.into(), body: body.into(), actions: Vec::new() });
            }
        }
    }

    /// A wait notification clicked: the Agent panel with its step
    /// selected, its terminal in front and its block flashed; a dialog's
    /// brings Jnana forward, where the dialog is.
    fn answer_wait_notice(&mut self, tag: &str, window: &mut Window, cx: &mut Context<Self>) {
        // Board AN4: "{agent} connected" brings Jnana forward at the Agent panel.
        if tag.starts_with(CONNECTED_TAG) {
            self.open_agent_activity(window, cx);
            return;
        }
        let Some(wait) = self.wait_notices.wait_of(tag).cloned() else { return };
        if wait.connection.is_nil() || self.conns.get(wait.connection).is_none() {
            return;
        }
        // Phase 21 (decision 20): its connection first, the bar swapping to
        // its tabs, then the tab comes forward.
        if self.conns.active_id() != Some(wait.connection) {
            self.switch_connection(wait.connection, window, cx);
        }
        match wait.entry {
            Some(ix) => {
                self.agent_page_closed.remove(&wait.connection);
                self.show_sidebar_view(SidebarView::Agent, cx);
                self.show_every_agent_step(window, cx);
                self.select_agent_entry(wait.connection, ix, cx);
                self.show_agent_entry_in_place(wait.connection, ix, window, cx);
            }
            None => self.open_agent_waiting(wait.connection, window, cx),
        }
    }

    /// For the headless tests and the automation driver: the Agent page
    /// header's status on `connection` as drawn: its title, its tone, whether
    /// its dot is a ring, and the strips' state chip.
    #[doc(hidden)]
    #[cfg(any(debug_assertions, feature = "test-support"))]
    pub fn agent_status_for_test(&self, connection: Uuid, cx: &App) -> (String, Option<AgentTone>, bool, Option<String>) {
        let st = self.agent_view(connection, cx).status;
        let (_, ring) = status_tone(st.tone);
        (st.title, st.tone, ring, st.chip.map(|c| c.text.to_string()))
    }

    /// Redraws only where a status changed; keeps the strips' chips on the
    /// status every tick.
    fn tick_agent_status(&mut self, cx: &mut Context<Self>) {
        let Some(steps) = AgentSteps::try_global(cx) else { return };
        // Every connection with an agent's record or an agent's terminal: a
        // terminal the agent opened mid-run kept "Running code · 2 steps"
        // after its run completed (QA, phase 18, the first MariaDB and
        // Oracle runs).
        let mut connections = steps.read(cx).connections();
        for tab in self.terminal_tabs() {
            let t = tab.read(cx);
            if t.agent().is_some() && !connections.contains(&t.connection()) {
                connections.push(t.connection());
            }
        }
        let mut changed = false;
        for connection in connections {
            let view = self.agent_view(connection, cx);
            let now = (view.status.clone(), view.rail);
            if self.agent_tick.0.get(&connection) != Some(&now) {
                self.agent_tick.0.insert(connection, now);
                changed = true;
            }
            // The chips follow the status every tick, not only when it
            // changed: a strip that missed a change (its terminal came
            // later) catches up. A chip already right is left alone.
            self.push_agent_chips(connection, &view.status, cx);
        }
        if changed {
            cx.notify();
        }
    }

    /// The state chip on the agent's terminal and file strips.
    pub(super) fn push_agent_chips(&mut self, connection: Uuid, status: &Status, cx: &mut Context<Self>) {
        let chip = status.chip.clone();
        for tab in self.terminals_of(connection) {
            let mine = tab.read(cx).agent().is_some();
            let chip = chip.clone().filter(|_| mine);
            tab.update(cx, |t, cx| t.set_agent_chip(chip, cx));
        }
        if let Some(hold) = crate::agents::hold_of(connection, cx) {
            for file in hold.files {
                file.update(cx, |f, cx| f.set_agent_chip(chip.clone(), true, cx));
            }
        }
    }

    /// The strip's ⋯ › Release connection… (terminal or query tab): the
    /// Agent page with its confirmation open. Release never happens
    /// without it.
    pub fn request_release(&mut self, connection: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if crate::agents::hold_of(connection, cx).is_none() {
            return;
        }
        self.agent_page_closed.remove(&connection);
        self.show_sidebar_view(SidebarView::Agent, cx);
        self.open_release_confirm(connection, window, cx);
    }

    /// Cancel takes the focus as it opens (ConfirmPopover): Return never
    /// releases by itself.
    fn open_release_confirm(&mut self, connection: Uuid, _: &mut Window, cx: &mut Context<Self>) {
        self.release_confirm = Some(connection);
        cx.notify();
    }

    /// The strip's ⋯ › Show on the Agent page.
    pub(super) fn show_agent_page(&mut self, connection: Uuid, cx: &mut Context<Self>) {
        self.agent_page_closed.remove(&connection);
        self.show_sidebar_view(SidebarView::Agent, cx);
    }

    /// Release connection (the confirmation's): the hold ends; the agent's
    /// terminals and files there become the user's as they are. Nothing
    /// rolls back: an open transaction stays open, now the user's. Its card
    /// or statement waiting for the user is cancelled. The agent is told
    /// (`released`), Activity says it, and the page reads "No agent holds".
    pub(crate) fn confirm_release(&mut self, connection: Uuid, cx: &mut Context<Self>) {
        self.release_confirm = None;
        let Some(hold) = crate::agents::hold_of(connection, cx) else {
            cx.notify();
            return;
        };
        let name = ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.display_name()).unwrap_or_default();
        let now = chrono::Utc::now();
        let clock = local(now).format("%H:%M").to_string();
        let terminals: Vec<String> = hold.terminals.iter().map(|t| t.read(cx).title().to_string()).collect();
        let files: Vec<String> = hold.files.iter().map(|f| file_name(f, cx)).collect();
        let txn = open_txn(&hold, cx);
        let cancelled: Vec<String> = waiting_things(&hold, cx).into_iter().map(|w| w.replacen("its ", "your ", 1)).collect();
        // Told first, so the calls waiting now answer `released` at once.
        let mut became: Vec<String> = terminals.clone();
        became.extend(files.iter().cloned());
        let txn_words = txn.as_ref().map(|(at, verbs, rows)| {
            let mut what = verbs.clone();
            if let Some(rows) = rows {
                what.push(if *rows == 1 { "1 row".into() } else { format!("{rows} rows") });
            }
            if what.is_empty() { format!("in {at}") } else { format!("{}, in {at}", what.join(", ")) }
        });
        crate::agents::release::note(
            &hold.token,
            Released {
                connection,
                name: name.clone(),
                at: now,
                became_users: became,
                transaction: txn_words,
                cancelled,
                when: std::time::Instant::now(),
            },
            cx,
        );
        // Its cards waiting for the user's OK: cancelled, never run.
        let why = format!("the user released {name} from you (Release)");
        for tab in &hold.terminals {
            crate::agents::cancel_approvals(tab, &why, cx);
        }
        // Its files: the user's, with the strip saying so.
        for file in crate::agents::release_files_of(&hold.token, connection, cx) {
            let key = file.read(cx).own_session_key(cx);
            if let Some(session) = key.and_then(|k| ConnectionRegistry::global(cx).read(cx).user_session(k)) {
                session.release_to_user();
            }
            file.update(cx, |f, cx| f.set_released(Some((hold.agent.as_str(), clock.as_str())), cx));
        }
        // Its terminals: the user's (their strips go); the hold ends.
        for tab in &hold.terminals {
            tab.update(cx, |t, cx| {
                t.set_commit_waiter(None, cx);
                t.release_agent(cx);
            });
        }
        crate::agents::release(connection, cx);
        // The page, and Activity.
        let yours = yours_words(&terminals, &files);
        let mut sub = clock.clone();
        if !yours.is_empty() {
            let verb = if terminals.len() + files.len() == 1 { "is" } else { "are" };
            sub.push_str(&format!(" · Its {yours} {verb} yours"));
        }
        if txn.is_some() {
            sub.push_str("; the transaction is still open");
        }
        let entry = crate::agent_steps::Entry {
            by: jnana_terminal::RunBy::You,
            title: format!("You released {name} from {}", hold.agent),
            reason: sub,
            outcome: Some("released".into()),
            ..Default::default()
        };
        AgentSteps::global(cx).update(cx, |s, cx| {
            s.push(connection, entry, cx);
            s.set_released(connection, &hold.agent, cx);
        });
        self.agent_tick.0.remove(&connection);
        self.persist_session(cx);
        cx.notify();
    }

    /// The Agent panel's header (canvas phase 20; phase 21b's title
    /// section, on the chrome surface): the agent's mark (its
    /// AgentDetails), its name and status, ⋯ (Release…, Close finished
    /// agent terminals); the hold's line with the list's Filter; an open
    /// transaction's ochre line; what is always allowed. `matches`: the
    /// steps the filter keeps, of all.
    pub(super) fn render_agent_header(&self, connection: Uuid, agent: &str, matches: (usize, usize), cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let view = self.agent_view(connection, cx);
        let st = view.status;
        let name = ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.display_name()).unwrap_or_default();
        let hold = crate::agents::hold_of(connection, cx);
        let frees = hold.as_ref().and_then(|h| h.left).map(|(_, frees)| crate::agent_status::clock(local(frees)));
        let released = AgentSteps::try_global(cx).and_then(|s| s.read(cx).facts(connection).released.map(|(at, _)| crate::agent_status::clock(at)));
        // Run 9: waiting, the header says what for, as the status bar does
        // ("Waiting for you to close Preferences").
        let word = match (&st.tone, &st.chip) {
            (Some(AgentTone::Waiting), Some(chip)) => chip.text.to_string(),
            // QA Run 12 (defect 8): "Dropped · can resume until 02:50".
            (Some(AgentTone::Left), Some(chip)) if hold.as_ref().is_some_and(|h| h.dropped) => chip.text.to_string(),
            // QA Run 12 (defect 10): "Not connected", never "Idle".
            (Some(AgentTone::Idle), Some(chip)) if chip.text.as_ref() == "Not connected" => chip.text.to_string(),
            _ => status_word(st.tone, frees, released),
        };
        let known = agent != "Agent" && !agent.is_empty();
        // Board AG: a connection with no agent's steps says "No agent here"
        // and who is connected where (AGL8); an agent whose session ended
        // says "{agent} left" and when (AGL3). No dot or state word for
        // either, the bot mark muted.
        // Past three connections the line counts them; the hover lists
        // them all (QA Run 12 item 5).
        let mut every_connection: Option<String> = None;
        let quiet: Option<(String, String)> = if !known {
            let (line, all) = no_agent_line(connection, cx);
            every_connection = all;
            Some(("No agent here".to_string(), line))
        } else if st.tone == Some(AgentTone::Left) && hold.is_none() {
            // This session's only: rows kept from before count for nothing.
            let steps = AgentSteps::try_global(cx)
                .map(|s| {
                    let s = s.read(cx);
                    s.entries(connection).iter().skip(s.restored(connection)).filter(|e| e.step.is_some()).count()
                })
                .unwrap_or(0);
            let n = if steps == 1 { "1 step".to_string() } else { format!("{steps} steps") };
            Some((format!("{agent} left"), format!("{} · {n}", st.detail)))
        } else {
            None
        };
        // In trouble the title is the whole sentence, in the warning tone.
        let trouble = quiet.is_none() && st.tone == Some(AgentTone::Trouble);
        let (title_text, word) = match &quiet {
            Some((title, _)) => (title.clone(), String::new()),
            None if trouble => (st.title.clone(), String::new()),
            None => (agent.to_string(), word),
        };
        let st = if quiet.is_some() { Status { tone: None, ..st } } else { st };
        let mark: AnyElement = if let Some((title, _)) = &quiet {
            AgentMark::new("agent-status-mark", title.clone()).muted().into_any_element()
        } else if known && st.tone.is_some() {
            jnana_ui::agent_details("agent-status-agent", agent, cx).trigger(jnana_ui::AgentTrigger::Mark).into_any_element()
        } else {
            AgentMark::new("agent-status-mark", agent.to_string()).into_any_element()
        };
        let indicator: Option<AnyElement> = match st.tone {
            // ST22: the one spinner (steel blue); waiting is two still bars.
            Some(AgentTone::Working) => Some(jnana_ui::StateMark::new(jnana_ui::MarkKind::Running).tight().into_any_element()),
            Some(AgentTone::Active) => Some(StatusDot::new(Tone::Success).into_any_element()),
            Some(AgentTone::Waiting) => Some(jnana_ui::StateMark::new(jnana_ui::MarkKind::Waiting).tight().into_any_element()),
            Some(AgentTone::Idle | AgentTone::Left) => Some(StatusDot::new(Tone::Muted).ring().into_any_element()),
            Some(AgentTone::Trouble) => Some(StatusDot::new(Tone::Warning).into_any_element()),
            None => None,
        };
        let word_ink = match st.tone {
            Some(AgentTone::Waiting) => theme.warning,
            Some(AgentTone::Working | AgentTone::Active) => theme.foreground,
            _ => theme.muted_foreground,
        };
        let finished = self.finished_agent_terminals(connection, cx).len();
        let me = cx.entity().downgrade();
        let held = view.hold.is_some();
        // Phase 21b: Release… is the ⋯ menu's first item (it opens the same
        // confirmation, anchored at ⋯).
        let more = Button::new("agent-more").ghost().xsmall().icon(Icon::new(AppIcon::More)).accessibility_label("More").dropdown_menu(move |menu, _, _| {
            let (me, me_release) = (me.clone(), me.clone());
            let menu = if held {
                menu.item(PopupMenuItem::new("Release…").on_click(move |_, window, cx| {
                    _ = me_release.update(cx, |this, cx| this.open_release_confirm(connection, window, cx));
                }))
            } else {
                menu
            };
            menu.item(PopupMenuItem::new("Close finished agent terminals").disabled(finished == 0).on_click(move |_, window, cx| {
                _ = me.update(cx, |this, cx| this.close_finished_agent_terminals(connection, window, cx));
            }))
        })
        .on_open_change(jnana_ui::menu_open_tracker("the agent's More menu"));
        let confirm = view.hold.as_ref().map(|hold| self.release_confirm_popover(connection, &name, hold, cx));
        let more = div().relative().flex_none().child(more).children(confirm.map(|c| div().absolute().right_0().bottom_0().child(c)));
        let title = h_flex()
            .id("agent-status")
            .test_support()
            .aria_label(if word.is_empty() { title_text.clone() } else { format!("{title_text}, {word}") })
            .w_full()
            .min_h_8()
            .pl_3()
            .pr(rems(0.375))
            .gap_2()
            .items_center()
            .child(div().flex_none().child(mark))
            .child(
                div()
                    // The sentence wraps in a narrow panel; a name never does.
                    .map(|d| if trouble { d.flex_1().min_w_0() } else { d.flex_none() })
                    .text_size(rems(14. / 15.))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(if trouble { theme.warning } else { theme.foreground })
                    .child(title_text.clone()),
            )
            .child(
                h_flex()
                    .id("agent-status-word")
                    .test_support()
                    .aria_label(word.clone())
                    .map(|d| if trouble { d.flex_none() } else { d.flex_1() })
                    .min_w_0()
                    .gap_1()
                    .items_center()
                    .text_xs()
                    .text_color(word_ink)
                    .children(indicator)
                    .child(div().truncate().child(word)),
            )
            .child(more);
        // Phase 21b (canvas AG): the hold on the next line, muted ("since
        // 16:02 · 1 terminal"), the list's Filter at its end; open, the
        // field takes the hold text's place and the end says how many
        // steps match. No Holds row, no run line, no filter tabs.
        let (matched, total) = matches;
        let filter_open = self.agent_filter.read(cx).is_open(cx);
        let typed = !self.agent_filter_query(cx).is_empty();
        let narrow = super::header_ui::narrow_panel(cx);
        // Narrow (canvas AG): "since 16:02" alone; its full line stays the
        // accessible name.
        let (hold_label, hold_text) = match &quiet {
            Some((_, line)) => (line.clone(), line.clone()),
            None => (
                view.hold.as_ref().map(|h| h.sub.clone()).unwrap_or_default(),
                view.hold.as_ref().map(|h| if narrow && !h.when.is_empty() { h.when.clone() } else { h.sub.clone() }).unwrap_or_default(),
            ),
        };
        let hold_line = h_flex()
            .w_full()
            .h(rems(20. / 15.))
            .pl(rems(34. / 15.))
            .pr(rems(0.375))
            .gap_1()
            .items_center()
            .map(|row| {
                if filter_open {
                    row.child(div().flex_1().min_w_0().child(jnana_ui::PanelFilterField::new("agent-filter-field", &self.agent_filter).xsmall()))
                        .when(typed, |row| {
                            let count = if narrow { format!("{matched}/{total}") } else { format!("{matched} of {total}") };
                            row.child(div().id("agent-filter-count").test_support().aria_label(count.clone()).flex_none().text_xs().text_color(theme.muted_foreground).child(count))
                        })
                } else {
                    row.child(
                        div()
                            .id("agent-hold")
                            .test_support()
                            .aria_label(hold_label.clone())
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .when_some(every_connection.clone(), |d, all| d.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(all.clone()).build(window, cx)))
                            .child(hold_text),
                    )
                    .child(jnana_ui::panel_filter_button("agent-filter", &self.agent_filter, "steps", gpui_kit::component::Size::XSmall))
                }
            });
        let txn_line = view.hold.as_ref().and_then(|h| h.txn.clone()).map(|txn| {
            div().id("agent-hold-txn").test_support().aria_label(txn.clone()).w_full().pl(rems(34. / 15.)).pr_3().text_xs().text_color(theme.warning).child(txn)
        });
        let allow = st.tone.is_some().then(|| self.allow_chip(connection, agent, cx)).flatten().map(|chip| div().w_full().px_3().pb_2().child(chip));
        v_flex()
            .id("agent-header")
            .test_support()
            .w_full()
            .border_b_1()
            .border_color(theme.border)
            .child(v_flex().w_full().pb_1p5().bg(theme.title_bar).child(title).child(hold_line).children(txn_line))
            .children(allow)
            .into_any_element()
    }

    /// The Release confirmation, opened from ⋯ › Release… (or a strip's
    /// Release connection…), anchored at ⋯; Cancel keeps the focus: Return
    /// never releases.
    fn release_confirm_popover(&self, connection: Uuid, name: &str, hold: &HoldView, cx: &mut Context<Self>) -> ConfirmPopover {
        let agent = crate::agents::hold_of(connection, cx).map(|h| h.agent).unwrap_or_else(|| "the agent".into());
        let tip = release_tooltip(name, &agent);
        let me = cx.entity().downgrade();
        let (me_open, me_release) = (me.clone(), me);
        let mut confirm = ConfirmPopover::anchored("agent-release", format!("{tip}?"))
            .confirm("Release connection", RELEASE_ICON)
            .open(self.release_confirm == Some(connection))
            .on_open_change(move |open, window, cx| {
                _ = me_open.update(cx, |this, cx| {
                    if open {
                        this.open_release_confirm(connection, window, cx);
                    } else {
                        this.release_confirm = None;
                        cx.notify();
                    }
                });
            })
            .on_confirm(move |_, _, cx| {
                _ = me_release.update(cx, |this, cx| this.confirm_release(connection, cx));
            });
        for (text, strong) in &hold.confirm {
            confirm = if *strong { confirm.strong_line(text.clone()) } else { confirm.line(text.clone()) };
        }
        confirm
    }

    /// What the agent may run here without asking (canvas AllowChip): one
    /// item per kind, checked when allowed (with since when), else "asks
    /// each time"; Preferences › Agents…; Revoke takes back every Always
    /// allow of this agent (Jnana-wide, board AC). None when nothing is
    /// allowed, and on a read-only connection, which refuses writes anyway.
    fn allow_chip(&self, connection: Uuid, agent: &str, cx: &mut Context<Self>) -> Option<AllowChip> {
        let profile = ConnectionRegistry::global(cx).read(cx).profile(connection).cloned()?;
        if profile.read_only {
            return None;
        }
        let prefs = AppPrefs::global(cx).prefs().agents.clone();
        let since: Vec<(jnana_db::AllowKind, Option<String>)> =
            jnana_db::AllowKind::ALL.into_iter().map(|k| (k, prefs.allowed(agent, k).map(crate::agents::tools::since_clock))).collect();
        let on: Vec<&str> = since.iter().filter(|(_, at)| at.is_some()).map(|(k, _)| k.word()).collect();
        if on.is_empty() {
            return None;
        }
        let mut chip = AllowChip::new("agent-allow", on.join(", "));
        for (kind, at) in since {
            let detail = match &at {
                Some(at) => format!("{} · since {at}", kind.verbs()),
                None => "asks each time".to_string(),
            };
            let (who, was) = (agent.to_string(), at.is_some());
            chip = chip.item(format!("{} without asking", capital(kind.word())), detail, was, move |_, cx| {
                crate::agents::allow::set_agent_kind(&who, Some(connection), kind, !was, cx);
            });
        }
        let who = agent.to_string();
        Some(chip.on_preferences(|window, cx| crate::preferences::open_agent_preferences(window, cx)).on_revoke(move |_, _, cx| {
            crate::agents::allow::take_back_agent(&who, Some(connection), cx);
        }))
    }
}

/// The hold line of a connection with no agent's steps (board AG, AGL8):
/// who is connected, on which connection; else that none is; else that none
/// has connected yet (AGL5).
pub(super) fn no_agent_line(connection: Uuid, cx: &App) -> (String, Option<String>) {
    match crate::agents::connected_elsewhere(connection, cx) {
        Some((agent, on)) if !on.is_empty() => {
            let (on, all) = connections_words(&on, cx);
            (format!("{agent} is connected, on {on}"), all)
        }
        Some((agent, _)) => (format!("{agent} is connected"), None),
        None if crate::agents::ever_connected(cx) => ("No agent is connected".to_string(), None),
        None => ("No agent has connected yet".to_string(), None),
    }
}

/// QA Run 12 item 5: the connections an agent is on, by name: "Shop",
/// "Shop and Maria", "Shop, Maria and Orcl"; past three "4 connections",
/// with the whole list (for the hover) as the second.
pub(super) fn connections_words(on: &[Uuid], cx: &App) -> (String, Option<String>) {
    let registry = ConnectionRegistry::global(cx).read(cx);
    let names: Vec<String> = on.iter().map(|c| registry.profile(*c).map(|p| p.display_name()).unwrap_or_else(|| "another connection".into())).collect();
    names_words(&names)
}

fn names_words(names: &[String]) -> (String, Option<String>) {
    let list = |names: &[String]| match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    };
    if names.len() > 3 { (format!("{} connections", names.len()), Some(list(names))) } else { (list(names), None) }
}

/// The agent on `connection` by name, when one is known: the one that
/// worked there, else the one holding it. `None`: no agent here yet (QA
/// Run 11: an agent working on another connection is never named on this
/// one, where it did nothing).
pub(super) fn connected_agent(connection: Uuid, cx: &App) -> Option<String> {
    if let Some(name) = AgentSteps::try_global(cx).and_then(|s| s.read(cx).agent(connection).map(str::to_string)) {
        return Some(crate::agents::shown_name(Some(connection), &name, cx));
    }
    crate::agents::hold_of(connection, cx).map(|h| crate::agents::shown_name(Some(connection), &h.agent, cx))
}

#[cfg(any(test, debug_assertions, feature = "test-support"))]
fn status_tone(tone: Option<AgentTone>) -> (Tone, bool) {
    match tone {
        Some(AgentTone::Working) => (Tone::Agent, false),
        Some(AgentTone::Active) => (Tone::Success, false),
        Some(AgentTone::Waiting) => (Tone::Warning, false),
        Some(AgentTone::Left) => (Tone::Warning, true),
        Some(AgentTone::Trouble) => (Tone::Warning, false),
        Some(AgentTone::Idle) | None => (Tone::Muted, true),
    }
}

/// QA Run 12 (defect 10): the agent on a connection that isn't connected
/// (its session lost, disconnected, failed) is "not connected" there, never
/// idle or active: "Qa32Bot · not connected on Maria". Other states (it
/// works, waits, left) keep their own words.
fn not_connected_status(mut st: Status, agent: &str, connection: &str, state: &jnana_ui::status::ConnState) -> Status {
    use jnana_ui::status::ConnState;
    let down = !matches!(state, ConnState::Connected | ConnState::Connecting | ConnState::Reconnecting);
    if !down || !matches!(st.tone, Some(AgentTone::Idle | AgentTone::Active)) || agent.is_empty() {
        return st;
    }
    let word = state.word().label().to_string();
    // A silent tunnel: the agent is connected, and the server isn't answering.
    if *state == ConnState::NotAnswering {
        st.tone = Some(AgentTone::Trouble);
        st.title = format!("{agent}: {connection} isn’t answering");
        st.detail = format!("{connection}: {word}");
        st.chip = Some(jnana_ui::AgentChip { tone: AgentTone::Trouble, text: "Not answering".into() });
        st.pill = st.title.clone();
        return st;
    }
    st.tone = Some(AgentTone::Idle);
    st.title = format!("{agent} · not connected");
    st.detail = format!("{connection}: {word}");
    st.chip = Some(jnana_ui::AgentChip { tone: AgentTone::Idle, text: "Not connected".into() });
    st.pill = format!("{agent} · not connected on {connection}");
    st
}

/// The header's status word (canvas phase 20, as the terminal strip says
/// it): Working, Active, Waiting for you, Idle, "Left · frees at 18:40",
/// "Released at 18:42".
fn status_word(tone: Option<AgentTone>, frees: Option<String>, released: Option<String>) -> String {
    match tone {
        Some(AgentTone::Working) => "Working".into(),
        Some(AgentTone::Active) => "Active".into(),
        Some(AgentTone::Waiting) => "Waiting for you".into(),
        Some(AgentTone::Idle) => "Idle".into(),
        Some(AgentTone::Trouble) => "Needs a look".into(),
        Some(AgentTone::Left) => match frees {
            Some(at) => format!("Left · frees at {at}"),
            None => "Left".into(),
        },
        None => match released {
            Some(at) => format!("Released at {at}"),
            None => "No agent".into(),
        },
    }
}

/// "its write …" → "Its write …".
fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// The status bar pill's words for the agent in front (canvas States):
/// the front connection's agent, else any connection an agent holds.
pub(super) fn pill_words(ws: &Workspace, cx: &App) -> Option<(String, AgentTone)> {
    let front = ws.front_connection();
    let connections = AgentSteps::try_global(cx).map(|s| s.read(cx).connections()).unwrap_or_default();
    let pick = front.filter(|c| connections.contains(c)).or_else(|| connections.iter().copied().find(|c| crate::agents::hold_of(*c, cx).is_some()))?;
    let view = ws.agent_view(pick, cx);
    let tone = view.status.tone?;
    // ST22: while one of its statements runs, "RaviBot · running 3.2 s".
    if tone == AgentTone::Working
        && let Some(elapsed) = ws.terminal_tabs().iter().filter(|t| t.read(cx).connection() == pick && t.read(cx).agent().is_some()).find_map(|t| t.read(cx).running_elapsed())
    {
        let agent = connected_agent(pick, cx).unwrap_or_else(|| "Agent".to_string());
        return Some((format!("{agent} · {}", jnana_terminal::prompt::running(elapsed)), tone));
    }
    (!view.status.pill.is_empty()).then_some((view.status.pill, tone))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// QA Run 12 item 5: every connection the agent is on, by name; past
    /// three, the count, with the whole list for the hover.
    #[test]
    fn the_agent_is_on_every_connection_it_works_on() {
        let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(names_words(&names(&["Maria"])), ("Maria".into(), None));
        assert_eq!(names_words(&names(&["Shop", "Maria"])), ("Shop and Maria".into(), None));
        assert_eq!(names_words(&names(&["Shop", "Maria", "Orcl"])), ("Shop, Maria and Orcl".into(), None));
        assert_eq!(names_words(&names(&["Shop", "Maria", "Orcl", "Dead"])), ("4 connections".into(), Some("Shop, Maria, Orcl and Dead".into())));
    }

    /// QA Run 12 (defect 10): on a connection that was lost or
    /// disconnected the agent is "not connected", never "idle".
    #[test]
    fn a_lost_connection_is_not_idle() {
        use jnana_ui::status::ConnState;
        let idle = Status { tone: Some(AgentTone::Idle), title: "Qa32Bot is idle".into(), detail: String::new(), chip: None, pill: "Qa32Bot · idle on Maria".into(), show_it: false, rail_label: String::new(), rail_aria: String::new() };
        let s = not_connected_status(idle.clone(), "Qa32Bot", "Maria", &ConnState::Idle);
        assert_eq!((s.pill.as_str(), s.chip.as_ref().map(|c| c.text.as_ref())), ("Qa32Bot · not connected on Maria", Some("Not connected")));
        assert_eq!(not_connected_status(idle.clone(), "Qa32Bot", "Maria", &ConnState::Lost).pill, "Qa32Bot · not connected on Maria");
        assert_eq!(not_connected_status(idle.clone(), "Qa32Bot", "Maria", &ConnState::Connected).pill, "Qa32Bot · idle on Maria", "connected: idle stays");
        let working = Status { tone: Some(AgentTone::Working), ..idle };
        assert_eq!(not_connected_status(working, "Qa32Bot", "Maria", &ConnState::Lost).tone, Some(AgentTone::Working), "its own words while it works");
    }

    /// QA Run 11: Qa30Bot works on Shop; Maria, where it did nothing, names
    /// no agent (its panel shows only the empty state).
    #[gpui_kit::test]
    fn an_agent_is_named_only_where_it_worked(cx: &mut gpui_kit::TestAppContext) {
        let (shop, maria) = (Uuid::new_v4(), Uuid::new_v4());
        let steps = cx.update(AgentSteps::global);
        steps.update(cx, |s, cx| s.set_agent(shop, "Qa30Bot", cx));
        cx.update(|cx| {
            assert_eq!(connected_agent(shop, cx).as_deref(), Some("Qa30Bot"));
            assert_eq!(connected_agent(maria, cx), None, "never named where it did nothing");
        });
    }

    #[test]
    fn what_becomes_yours_is_named() {
        assert_eq!(yours_words(&["Terminal 1".into(), "Terminal 2".into()], &["retest.sql".into()]), "2 terminals and retest.sql");
        assert_eq!(yours_words(&["Terminal 1".into()], &[]), "Terminal 1");
        assert_eq!(yours_words(&[], &["a.sql".into(), "b.sql".into()]), "a.sql and b.sql");
        assert_eq!(capital("its question"), "Its question");
    }

    #[test]
    fn the_header_says_the_strips_status_words() {
        assert_eq!(status_word(Some(AgentTone::Working), None, None), "Working");
        assert_eq!(status_word(Some(AgentTone::Active), None, None), "Active");
        assert_eq!(status_word(Some(AgentTone::Waiting), None, None), "Waiting for you");
        assert_eq!(status_word(Some(AgentTone::Idle), None, None), "Idle");
        assert_eq!(status_word(Some(AgentTone::Left), Some("18:40".into()), None), "Left · frees at 18:40");
        assert_eq!(status_word(None, None, Some("18:42".into())), "Released at 18:42");
    }

    #[test]
    fn each_status_has_the_canvas_tone_and_dot() {
        assert_eq!(status_tone(Some(AgentTone::Working)), (Tone::Agent, false));
        assert_eq!(status_tone(Some(AgentTone::Active)), (Tone::Success, false));
        assert_eq!(status_tone(Some(AgentTone::Waiting)), (Tone::Warning, false));
        assert_eq!(status_tone(Some(AgentTone::Idle)), (Tone::Muted, true));
        assert_eq!(status_tone(Some(AgentTone::Left)), (Tone::Warning, true));
        assert_eq!(status_tone(None), (Tone::Muted, true), "released");
    }
}
