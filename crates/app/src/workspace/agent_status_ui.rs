//! Agent status and Release on the Agent page (Phase 14, canvas
//! agent-status, approved 9 Dec 2026): the status row that follows the
//! session (`crate::agent_status`), the 10-minute step rail, the hold line
//! with its Release icon button and confirmation, the strips' state chips
//! (pushed every second while they change), and Release itself.

use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::{AnyElement, App, Context, Entity, IntoElement, Window};
use jnana_connections::ConnectionRegistry;
use jnana_ui::agent_status::{RELEASE_ICON, release_tooltip};
use jnana_ui::{AgentTone, AllowChip, AppIcon, AppPrefs, ConfirmPopover, HoldLine, IconButton, LinkButton, StatusHeader, StepRail, Tone};
use uuid::Uuid;

use super::{SidebarView, Workspace};
use crate::agent_status::{HoldFacts, RAIL_SLOTS, Status, hold_line, hold_sub, rail, slot_of, status, write_verbs};
use crate::agent_steps::AgentSteps;
use crate::agents::release::{Hold, Released};

/// What the Agent page and the strips show for one connection, read once.
pub(super) struct AgentView {
    pub status: Status,
    pub rail: [u8; RAIL_SLOTS],
    pub hold: Option<HoldView>,
    /// 17c: the code run shown here, with its band on the rail.
    pub run: Option<(crate::agent_status::RunFacts, jnana_ui::RunBand)>,
}

/// The hold line and its confirmation.
pub(super) struct HoldView {
    pub line: String,
    pub sub: String,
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

/// The open transaction among the holder's tabs: where, and its words
/// ("DELETE, 3 rows").
fn open_txn(hold: &Hold, cx: &App) -> Option<(String, Vec<String>, Option<u64>)> {
    let registry = ConnectionRegistry::global(cx).read(cx);
    let terminals = hold.terminals.iter().filter_map(|t| Some((t.read(cx).title().to_string(), t.read(cx).session_key()?)));
    let files = hold.files.iter().filter_map(|f| Some((file_name(f, cx), f.read(cx).session_key(cx)?)));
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
            facts.agent = connected_agent(connection, cx).unwrap_or_default();
        } else {
            // The record keeps the program (the key); the header and the
            // pill say the registered name (QA).
            facts.agent = crate::agents::shown_name(Some(connection), &facts.agent, cx);
        }
        // A write or a handed statement of the agent's waits in its terminal.
        let asks = hold.as_ref().map(|h| waiting_things(h, cx)).unwrap_or_default();
        let facts_hold = HoldFacts { held: hold.is_some(), left: hold.as_ref().and_then(|h| h.left).map(|(a, b)| (local(a), local(b))) };
        let st = status(&facts, &facts_hold, &name, now);
        // 17c: a code run on top (Running code, its waits, "You stopped …").
        let run = crate::agents::code::run_on(connection, cx);
        let st = match &run {
            Some((r, _)) => crate::agent_status::with_code_run(st, r, &facts.agent, &name, now),
            None => st,
        };
        let hold_view = hold.map(|h| {
            // "Terminal 2", not "Claude Code · Terminal 2" (QA D4).
            let terminals: Vec<String> = h.terminals.iter().map(|t| crate::agent_log::tab_label(t.read(cx).title().as_ref(), &h.agent)).collect();
            let files: Vec<String> = h.files.iter().map(|f| file_name(f, cx)).collect();
            let txn = open_txn(&h, cx);
            let sub = match &h.left {
                Some(_) => "Its terminals wait for it; release them now if you want them".to_string(),
                None => hold_sub(terminals.len(), files.len(), txn.as_ref().map(|(_, v, r)| (v.as_slice(), *r))),
            };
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
                confirm.push((format!("{} is cancelled; {} is told it didn't run.", capital(what), h.agent), true));
            }
            for running in running_things(&h, cx) {
                confirm.push((running, true));
            }
            confirm.push((format!("{} is told you released it; its next call has to ask for the connection again.", h.agent), false));
            HoldView { line: hold_line(&name, local(h.since), h.left.map(|(_, frees)| local(frees))), sub, confirm }
        });
        AgentView { status: st, rail: rail(&facts.step_times, now), hold: hold_view, run }
    }

    /// Starts the 1 s status tick: the header, chips and pill follow the
    /// session's time ("4 s ago", Working for at least 1 s, the rail).
    pub(super) fn start_agent_ticker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.agent_ticker = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this.update(cx, |this, cx| this.tick_agent_status(cx)).is_err() {
                    break;
                }
            }
        }));
    }

    /// For the headless tests: the Agent page header's status on
    /// `connection` as drawn: its title, its tone, whether its dot is a
    /// ring, and the strips' state chip.
    #[doc(hidden)]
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

    /// The Agent page's header (canvas Header, built from the design
    /// system's StatusHeader): the status, Stop while it works, the step
    /// rail, the hold line with Release and its confirmation, the Always
    /// allowed chip, and the finished terminals' line.
    pub(super) fn render_agent_header(&self, connection: Uuid, agent: &str, cx: &mut Context<Self>) -> AnyElement {
        let view = self.agent_view(connection, cx);
        let st = view.status;
        let name = ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.display_name()).unwrap_or_default();
        let (tone, ring) = status_tone(st.tone);
        let mut header = StatusHeader::new("agent-status", "Agent", name.clone()).status(tone, st.title.clone());
        if ring {
            header = header.ring();
        }
        // 17g (entry points board): the agent's mark before the title opens
        // its AgentDetails; the title already says its name.
        if st.tone.is_some() && agent != "Agent" && !agent.is_empty() {
            header = header.agent(jnana_ui::agent_details("agent-status-agent", agent, cx).trigger(jnana_ui::AgentTrigger::Mark));
        }
        // While it waits for you the header's line links to where (no action).
        let live_run = view.run.as_ref().filter(|(r, _)| r.live && r.waiting.is_none()).is_some();
        if let Some((r, band)) = &view.run {
            header = header.run(r.live).rail_run(band.clone());
        }
        if live_run {
            // 17c (decision 22): Stop code run is the header's action and
            // the strip's, nowhere else. One click, no confirmation.
            header = header.working().action(
                "agent-stop-code-run",
                "Stop code run",
                cx.listener(move |_, _, _, cx| {
                    crate::agents::code::stop_on_connection(connection, cx);
                    cx.notify();
                }),
            );
        } else if st.tone == Some(AgentTone::Working) {
            // Stop cancels the running statement in every terminal here
            // (the strip's Stop statement cancels one).
            header = header.working().action(
                "agent-stop-all",
                "Stop",
                cx.listener(move |this, _, _, cx| {
                    for tab in this.terminals_of(connection) {
                        tab.update(cx, |t, cx| t.cancel(cx));
                    }
                }),
            );
        }
        // Waiting: the line is a link doing what Show it did (the step
        // selected, its terminal forward with its prompt).
        // QA pass 2: a code run's "Code run c14: …" opens that run on the
        // page (unfolded, its newest step selected and in view).
        let run_step = view.run.as_ref().filter(|(r, _)| r.live).and_then(|_| crate::agents::code::run_page_step(connection, cx));
        let last_step = AgentSteps::try_global(cx).and_then(|s| s.read(cx).facts(connection).last_step.map(|(n, _, _)| n));
        let target = match run_step {
            Some((run, step)) => step.or(last_step).map(|s| (Some(run), s)),
            None => last_step.map(|s| (None, s)),
        };
        header = match target.filter(|_| st.show_it) {
            Some((run, step)) => header.sub_link(LinkButton::new("agent-waits-in", AppIcon::Terminal, st.detail.clone()).on_click(cx.listener(move |this, _, window, cx| {
                if let Some(run) = run {
                    this.agent_log.runs_unfolded.insert(run);
                }
                this.agent_log.filter = crate::agent_log::Filter::All;
                this.show_agent_step(connection, step, window, cx);
            }))),
            // A completed run's line with steps that didn't end done reads
            // in the warning tone, as Activity does (Phase 18 QA, bug 5).
            None if view.run.as_ref().is_some_and(|(r, _)| r.ended_warns && r.ended.as_ref().is_some_and(|(_, line)| *line == st.detail)) => header.sub_toned(st.detail.clone(), Tone::Warning),
            None => header.sub(st.detail.clone()),
        };
        // The picked slot, where its newest step is now (the rail moves).
        let now = chrono::Local::now();
        let picked = self.agent_rail_pick.as_ref().filter(|(c, _)| *c == connection).and_then(|(_, ixs)| {
            let steps = AgentSteps::try_global(cx)?;
            let newest = ixs.iter().filter_map(|ix| steps.read(cx).entry_time(connection, *ix)).max()?;
            slot_of(now, newest)
        });
        let hot = matches!(st.tone, Some(AgentTone::Working | AgentTone::Active));
        let me = cx.entity().downgrade();
        header = header.rail(StepRail::new("agent-rail", &view.rail, now).label(st.rail_label.clone()).hot(hot).picked(picked).on_pick(move |slot, _, cx| {
            _ = me.update(cx, |this, cx| this.pick_rail_slot(connection, slot, cx));
        }));
        if let Some(hold) = view.hold {
            header = header.hold(self.hold_line(connection, &name, hold, cx));
        }
        if st.tone.is_some()
            && let Some(chip) = self.allow_chip(connection, agent, cx)
        {
            header = header.allow(chip);
        }
        let finished = self.finished_agent_terminals(connection, cx).len();
        if finished > 0 {
            let text = if finished == 1 { "1 agent terminal is finished".to_string() } else { format!("{finished} agent terminals are finished") };
            header = header.finished(
                text,
                "agent-close-finished",
                "Close finished agent terminals",
                cx.listener(move |this, _, window, cx| this.close_finished_agent_terminals(connection, window, cx)),
            );
        }
        header.into_any_element()
    }

    /// A slot of the step rail picked (a click, ← →): the log selects the
    /// agent's steps in those 20 s and brings the first into view.
    pub fn pick_rail_slot(&mut self, connection: Uuid, slot: usize, cx: &mut Context<Self>) {
        let now = chrono::Local::now();
        let steps = AgentSteps::global(cx);
        let ixs: Vec<usize> = {
            let record = steps.read(cx);
            record
                .entries(connection)
                .iter()
                .enumerate()
                .filter(|(ix, e)| e.step.is_some() && record.entry_time(connection, *ix).and_then(|t| slot_of(now, t)) == Some(slot))
                .map(|(ix, _)| ix)
                .collect()
        };
        if ixs.is_empty() {
            return;
        }
        steps.update(cx, |s, cx| {
            s.selected = None;
            cx.notify();
        });
        self.agent_rail_pick = Some((connection, ixs));
        self.agent_log.filter = crate::agent_log::Filter::All;
        self.agent_scroll_to_pick.set(true);
        cx.notify();
    }

    /// The steps the rail picked on `connection`.
    pub fn rail_picked(&self, connection: Uuid) -> Vec<usize> {
        self.agent_rail_pick.as_ref().filter(|(c, _)| *c == connection).map(|(_, ixs)| ixs.clone()).unwrap_or_default()
    }

    /// "Holds Shop since 16:40", what it covers, and Release with its
    /// confirmation (Cancel keeps the focus: Return never releases).
    fn hold_line(&self, connection: Uuid, name: &str, hold: HoldView, cx: &mut Context<Self>) -> HoldLine {
        let agent = crate::agents::hold_of(connection, cx).map(|h| h.agent).unwrap_or_else(|| "the agent".into());
        let tip = release_tooltip(name, &agent);
        let me = cx.entity().downgrade();
        let (me_open, me_release) = (me.clone(), me);
        let mut confirm = ConfirmPopover::new("agent-release", format!("{tip}?"), IconButton::in_header("agent-release-button", RELEASE_ICON, tip).tone(Tone::Danger))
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
        for (text, strong) in hold.confirm {
            confirm = if strong { confirm.strong_line(text) } else { confirm.line(text) };
        }
        HoldLine::new("agent-hold", hold.line, hold.sub).release(confirm)
    }

    /// What the agent may run here without asking (canvas AllowChip): one
    /// item per kind, checked when allowed (with since when), else "asks
    /// each time"; Preferences › Agents…; Revoke takes back every Always
    /// allow of this agent here. None when nothing is allowed (never on
    /// Production: the stored check says no there).
    fn allow_chip(&self, connection: Uuid, agent: &str, cx: &mut Context<Self>) -> Option<AllowChip> {
        let profile = ConnectionRegistry::global(cx).read(cx).profile(connection).cloned()?;
        let prefs = AppPrefs::global(cx).prefs().agents.clone();
        let since: Vec<(jnana_db::AllowKind, Option<String>)> =
            jnana_db::AllowKind::ALL.into_iter().map(|k| (k, prefs.allowed(agent, &profile, k).map(crate::agents::tools::since_clock))).collect();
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
                crate::agents::allow::set_agent_kind(&who, connection, kind, !was, cx);
            });
        }
        let who = agent.to_string();
        Some(chip.on_preferences(|window, cx| crate::preferences::open_agent_preferences(window, cx)).on_revoke(move |_, _, cx| {
            crate::agents::allow::take_back_agent(&who, connection, cx);
        }))
    }
}

/// The status's tone in the design system's terms, and whether its dot is
/// a ring (present, not active): canvas Header.
/// The agent on `connection` by name, when one is known: the one that
/// worked there, else the one holding it, else the only agent connected to
/// Jnana (it connected and hasn't called here yet). `None`: no agent yet.
pub(super) fn connected_agent(connection: Uuid, cx: &App) -> Option<String> {
    if let Some(name) = AgentSteps::try_global(cx).and_then(|s| s.read(cx).agent(connection).map(str::to_string)) {
        return Some(crate::agents::shown_name(Some(connection), &name, cx));
    }
    if let Some(h) = crate::agents::hold_of(connection, cx) {
        return Some(crate::agents::shown_name(Some(connection), &h.agent, cx));
    }
    let names = crate::agents::Hub::try_global(cx).map(|h| h.read(cx).connected_labels()).unwrap_or_default();
    match names.as_slice() {
        [one] => Some(one.clone()),
        _ => None,
    }
}

fn status_tone(tone: Option<AgentTone>) -> (Tone, bool) {
    match tone {
        Some(AgentTone::Working) => (Tone::Agent, false),
        Some(AgentTone::Active) => (Tone::Success, false),
        Some(AgentTone::Waiting) => (Tone::Warning, false),
        Some(AgentTone::Left) => (Tone::Warning, true),
        Some(AgentTone::Idle) | None => (Tone::Muted, true),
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
    (!view.status.pill.is_empty()).then_some((view.status.pill, tone))
}

/// "Confirm commits · your commits always allowed" (the coordinator's
/// decision): in a plain terminal or query tab, when the user's own
/// commits are always allowed on this connection. Never on Production.
pub(super) fn your_commits_allowed(connection: Uuid, cx: &App) -> bool {
    let Some(profile) = ConnectionRegistry::global(cx).read(cx).profile(connection).cloned() else { return false };
    AppPrefs::global(cx).prefs().agents.you_allowed(&profile, jnana_db::YourAllow::Commits).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_becomes_yours_is_named() {
        assert_eq!(yours_words(&["Terminal 1".into(), "Terminal 2".into()], &["retest.sql".into()]), "2 terminals and retest.sql");
        assert_eq!(yours_words(&["Terminal 1".into()], &[]), "Terminal 1");
        assert_eq!(yours_words(&[], &["a.sql".into(), "b.sql".into()]), "a.sql and b.sql");
        assert_eq!(capital("its question"), "Its question");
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
