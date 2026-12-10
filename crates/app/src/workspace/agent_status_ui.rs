//! Agent status and Release on the Agent page (Phase 14, canvas
//! agent-status, approved 9 Dec 2026): the status row that follows the
//! session (`crate::agent_status`), the 5-minute step rail, the hold line
//! with its Release icon button and confirmation, the strips' state chips
//! (pushed every second while they change), and Release itself.

use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, Context, Entity, FontWeight, IntoElement, ParentElement as _, SharedString, Styled as _, Window, div, rems};
use jnana_connections::ConnectionRegistry;
use jnana_ui::agent_status::{RELEASE_ICON, agent_dot, release_tooltip};
use jnana_ui::{AgentTone, AppPrefs};
use uuid::Uuid;

use super::{SidebarView, Workspace};
use crate::agent_status::{HoldFacts, RAIL_SLOTS, Status, hold_line, hold_sub, rail, status, write_verbs};
use crate::agent_steps::AgentSteps;
use crate::agents::release::{Hold, Released};

/// What the Agent page and the strips show for one connection, read once.
pub(super) struct AgentView {
    pub status: Status,
    pub rail: [u8; RAIL_SLOTS],
    pub hold: Option<HoldView>,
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
        if t.awaits_approval() {
            out.push(format!("its write waiting for your OK in {title}"));
        }
        if t.ask().is_some() {
            out.push(format!("its statement in {title}'s prompt"));
        }
        // A question shown above the prompt, waited on or not: release
        // clears it, so it is named (never cleared silently).
        if let Some(q) = t.open_question() {
            out.push(format!("its question in {title}: “{q}”"));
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
        if facts.agent.is_empty()
            && let Some(h) = &hold
        {
            facts.agent = h.agent.clone();
        }
        // A question of the agent's is open in its terminal: waiting.
        let asks = hold.as_ref().map(|h| waiting_things(h, cx)).unwrap_or_default();
        let facts_hold = HoldFacts { held: hold.is_some(), left: hold.as_ref().and_then(|h| h.left).map(|(a, b)| (local(a), local(b))) };
        let st = status(&facts, &facts_hold, &name, now);
        let hold_view = hold.map(|h| {
            let terminals: Vec<String> = h.terminals.iter().map(|t| t.read(cx).title().to_string()).collect();
            let files: Vec<String> = h.files.iter().map(|f| file_name(f, cx)).collect();
            let txn = open_txn(&h, cx);
            let sub = match &h.left {
                Some(_) => "Its terminals wait for it; release them now if you want them".to_string(),
                None => hold_sub(terminals.len(), files.len(), txn.as_ref().map(|(_, v, r)| (v.as_slice(), *r))),
            };
            let mut confirm = Vec::new();
            let yours = yours_words(&terminals, &files);
            if !yours.is_empty() {
                confirm.push((format!("Its {yours} become yours. Nothing in them is closed."), true));
            }
            if let Some((at, _, _)) = &txn {
                confirm.push((format!("The open transaction stays open, now yours: Commit or Roll back it in {at}."), true));
            }
            for what in &asks {
                let line = match what.strip_prefix("its question ") {
                    Some(rest) => format!("Cancels {}’s question {rest}; it is told no answer will come.", h.agent),
                    None => format!("{} is cancelled; {} is told it didn't run.", capital(what), h.agent),
                };
                confirm.push((line, true));
            }
            for running in running_things(&h, cx) {
                confirm.push((running, true));
            }
            confirm.push((format!("{} is told you released it; its next call has to ask for the connection again.", h.agent), false));
            HoldView { line: hold_line(&name, local(h.since), h.left.map(|(_, frees)| local(frees))), sub, confirm }
        });
        AgentView { status: st, rail: rail(&facts.step_times, now), hold: hold_view }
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

    /// Redraws, and pushes the strips' chips, only where a status changed.
    fn tick_agent_status(&mut self, cx: &mut Context<Self>) {
        let Some(steps) = AgentSteps::try_global(cx) else { return };
        let connections = steps.read(cx).connections();
        let mut changed = false;
        for connection in connections {
            let view = self.agent_view(connection, cx);
            let now = (view.status.clone(), view.rail);
            if self.agent_tick.0.get(&connection) != Some(&now) {
                self.agent_tick.0.insert(connection, now);
                self.push_agent_chips(connection, &view.status, cx);
                changed = true;
            }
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
    pub(super) fn request_release(&mut self, connection: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if crate::agents::hold_of(connection, cx).is_none() {
            return;
        }
        self.agent_page_closed.remove(&connection);
        self.show_sidebar_view(SidebarView::Agent, cx);
        self.open_release_confirm(connection, window, cx);
    }

    fn open_release_confirm(&mut self, connection: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        self.release_confirm = Some(connection);
        // Cancel keeps the focus (canvas): Return never releases by itself.
        self.release_cancel_focus.focus(window, cx);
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
            step: None,
            by: jnana_terminal::RunBy::You,
            title: format!("You released {name} from {}", hold.agent),
            reason: sub,
            tab: None,
            block: None,
            file: None,
            outcome: Some("released".into()),
            name: None,
            sql: None,
            tag: None,
            queries: Vec::new(),
        };
        AgentSteps::global(cx).update(cx, |s, cx| {
            s.push(connection, entry, cx);
            s.set_released(connection, &hold.agent, cx);
        });
        self.agent_tick.0.remove(&connection);
        self.persist_session(cx);
        cx.notify();
    }

    /// The header's status row, step rail and hold line (canvas Page).
    pub(super) fn render_agent_status(&self, connection: Uuid, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        let view = self.agent_view(connection, cx);
        let st = &view.status;
        let mark: AnyElement = match st.tone {
            Some(AgentTone::Working) => Spinner::new().xsmall().color(theme.primary).into_any_element(),
            Some(tone) => agent_dot(tone, 0.5, cx),
            None => agent_dot(AgentTone::Idle, 0.5, cx),
        };
        let busy = st.tone == Some(AgentTone::Working);
        let stop = busy.then(|| {
            Button::new("agent-stop-all").outline().small().label("Stop").on_click(cx.listener(move |this, _, _, cx| {
                for tab in this.terminals_of(connection) {
                    tab.update(cx, |t, cx| t.cancel(cx));
                }
            }))
        });
        let last_step = AgentSteps::try_global(cx).and_then(|s| s.read(cx).facts(connection).last_step.map(|(n, _, _)| n));
        let show_it = (st.show_it && last_step.is_some()).then(|| {
            Button::new("agent-show-it").primary().small().label("Show it").on_click(cx.listener(move |this, _, window, cx| {
                if let Some(step) = last_step {
                    this.show_agent_step(connection, step, window, cx);
                }
            }))
        });
        let row = h_flex()
            .gap_2()
            .items_start()
            .child(div().flex_none().w(rems(0.75)).pt(rems(0.3125)).flex().justify_center().child(mark))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    // Both wrap in their column at any panel width (live
                    // retest 4: the detail was cut at ~400 px).
                    .child(div().w_full().text_sm().font_weight(FontWeight::MEDIUM).child(st.title.clone()))
                    .child(div().w_full().text_xs().text_color(theme.muted_foreground).child(st.detail.clone())),
            )
            .children(show_it)
            .children(stop)
            .into_any_element();
        let mut out = vec![row];
        // The step rail: a tick per 10 s slot, height = steps, newest right.
        let hot = matches!(st.tone, Some(AgentTone::Working | AgentTone::Active));
        let ticks = view.rail.iter().enumerate().map(|(i, n)| {
            let n = (*n).min(3);
            let color = if n == 0 {
                theme.border
            } else if hot && i >= RAIL_SLOTS - 2 {
                theme.primary
            } else {
                theme.muted_foreground.opacity(0.7)
            };
            div().flex_none().w(rems(0.25)).h(if n == 0 { rems(0.125) } else { rems(0.25 * (1.0 + n as f32)) }).rounded_sm().bg(color)
        });
        out.push(
            h_flex()
                .gap_2()
                .items_end()
                .child(h_flex().flex_none().h(rems(1.0)).items_end().gap(rems(0.125)).children(ticks))
                // Its own column, wrapping when the panel is narrow (never cut).
                .child(div().flex_1().min_w_0().text_xs().text_color(theme.muted_foreground).child(st.rail_label.clone()))
                .into_any_element(),
        );
        if let Some(hold) = view.hold {
            out.push(self.render_hold_line(connection, hold, cx));
        }
        out
    }

    /// "Holds Local Postgres since 14:31 · …" with the Release icon button
    /// in a fixed column at its right, and its confirmation.
    fn render_hold_line(&self, connection: Uuid, hold: HoldView, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let name = ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.display_name()).unwrap_or_default();
        let agent = crate::agents::hold_of(connection, cx).map(|h| h.agent).unwrap_or_else(|| "the agent".into());
        let tip: SharedString = release_tooltip(&name, &agent).into();
        let open = self.release_confirm == Some(connection);
        let me = cx.entity().downgrade();
        let (me_open, me_cancel, me_release) = (me.clone(), me.clone(), me);
        let title: SharedString = format!("{}?", release_tooltip(&name, &agent)).into();
        let lines = hold.confirm.clone();
        let cancel_focus = self.release_cancel_focus.clone();
        let button = Button::new("agent-release").icon(Icon::new(RELEASE_ICON)).danger().outline().small().tooltip(tip);
        let popover = Popover::new("agent-release-confirm")
            .anchor(gpui_kit::Anchor::TopRight)
            .open(open)
            .on_open_change(move |open, window, cx| {
                let open = *open;
                _ = me_open.update(cx, |this, cx| {
                    if open {
                        this.open_release_confirm(connection, window, cx);
                    } else {
                        this.release_confirm = None;
                        cx.notify();
                    }
                });
            })
            .trigger(button)
            .content(move |_, _, cx| {
                let theme = cx.theme().clone();
                let (cancel, release) = (me_cancel.clone(), me_release.clone());
                v_flex()
                    .w(rems(18.))
                    .gap_2()
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title.clone()))
                    .child(v_flex().gap_1().children(lines.iter().map(|(text, strong)| {
                        h_flex()
                            .items_start()
                            .gap_2()
                            .child(div().flex_none().mt(rems(0.4375)).size(rems(0.25)).rounded_full().bg(theme.muted_foreground))
                            .child(div().flex_1().min_w_0().text_xs().text_color(if *strong { theme.foreground } else { theme.muted_foreground }).child(text.clone()))
                    })))
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .child(Button::new("agent-release-cancel").outline().small().label("Cancel").track_focus(&cancel_focus).on_click(move |_, _, cx| {
                                _ = cancel.update(cx, |this, cx| {
                                    this.release_confirm = None;
                                    cx.notify();
                                });
                            }))
                            .child(Button::new("agent-release-confirm").danger().small().icon(Icon::new(RELEASE_ICON)).label("Release connection").on_click(move |_, _, cx| {
                                _ = release.update(cx, |this, cx| this.confirm_release(connection, cx));
                            })),
                    )
            });
        // Canvas ReleaseButton: three columns (link glyph, the description
        // wrapping in its own column, a fixed 26 px button column). The line
        // is the status row's size (13 px), the sub 12 px, each filling the
        // column so they break at its edge, not at an odd content width.
        h_flex()
            .w_full()
            .items_center()
            .gap_2()
            .pt_2()
            .border_t_1()
            .border_color(theme.border)
            .child(div().flex_none().w(rems(0.75)).flex().justify_center().child(Icon::new(IconName::Link).xsmall().text_color(theme.muted_foreground)))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().w_full().text_sm().child(hold.line))
                    .child(div().w_full().text_xs().text_color(theme.muted_foreground).child(hold.sub)),
            )
            .child(div().flex_none().w(rems(1.625)).flex().justify_center().child(popover))
            .into_any_element()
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
}
