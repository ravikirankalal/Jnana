//! Agent mode in the window (phase 9, docs/PHASE9.md): the Agent page in
//! the side panel, the terminals' Agent mode switch, Step chips, and the
//! user's own runs in an agent's terminal listed in Activity. It draws and
//! routes; the record is `AgentSteps`, the mode is `AgentMode`.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, rems,
};
use jnana_connections::ConnectionRegistry;
use jnana_terminal::{RunBy, TerminalTab};
use jnana_ui::AppIcon;
use uuid::Uuid;

use super::{SidebarView, Workspace};
use crate::agent_mode::AgentMode;
use crate::agent_steps::{AgentSteps, Entry};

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
        let steps = AgentSteps::global(cx);
        steps.update(cx, |s, cx| s.end(connection, cx));
    }

    /// A run started in a terminal an agent works in: the user's own runs
    /// are listed in Activity too, unnumbered (decision 3).
    pub(super) fn note_user_run(&mut self, tab: &Entity<TerminalTab>, cx: &mut Context<Self>) {
        let t = tab.read(cx);
        if t.agent().is_none() {
            return;
        }
        let connection = t.connection();
        let Some(block) = t.blocks().last() else { return };
        let by = block.by();
        if by != RunBy::You {
            return;
        }
        let (id, title) = (block.id, block.input.clone());
        let steps = AgentSteps::global(cx);
        if steps.read(cx).has_block(connection, tab, id) {
            return;
        }
        let entry = Entry { step: None, by, title, reason: String::new(), tab: Some(tab.downgrade()), block: Some(id), file: None, outcome: None, name: None, sql: None, tag: None, queries: Vec::new() };
        steps.update(cx, |s, cx| s.push(connection, entry, cx));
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

    /// Selecting an entry brings up its tab and scrolls to its block.
    fn select_agent_entry(&mut self, connection: Uuid, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let steps = AgentSteps::global(cx);
        let entry = steps.read(cx).entries(connection).get(ix).cloned();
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

    /// The Agent page (decision 3): status with Stop, and Activity. The
    /// agent's questions are asked in its terminal.
    pub(super) fn render_agent_page(&self, connection: Uuid, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let steps = AgentSteps::global(cx);
        // What the page shows, read once: the listeners below need `cx`.
        let (agent_name, selected, entries) = {
            let record = steps.read(cx);
            (
                record.agent(connection).map(str::to_string),
                record.selected.filter(|(c, _)| *c == connection).map(|(_, ix)| ix),
                record.entries(connection).to_vec(),
            )
        };
        let name: SharedString = ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.display_name()).unwrap_or_default().into();
        let agent = agent_name.unwrap_or_else(|| "Agent".to_string());
        // Canvas agent-status: the status follows the session (Working at
        // least 1 s, Active 60 s after a step, Waiting, Idle, Left), with
        // the step rail and the hold line (Release, confirmed).
        let status_rows = self.render_agent_status(connection, cx);
        // 14k (canvas decision 5): under the status, only when there are some.
        let finished = self.finished_agent_terminals(connection, cx).len();
        let finished_row = (finished > 0).then(|| {
            let text = if finished == 1 { "1 agent terminal is finished".to_string() } else { format!("{finished} agent terminals are finished") };
            v_flex()
                .items_start()
                .gap_1p5()
                .pt_2()
                .border_t_1()
                .border_color(theme.border)
                .child(div().text_xs().text_color(theme.muted_foreground).child(text))
                .child(Button::new("agent-close-finished").outline().small().label("Close finished agent terminals").on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.close_finished_agent_terminals(connection, window, cx);
                    },
                )))
        });
        let header = v_flex()
            .flex_none()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .gap(rems(0.375))
                    .items_baseline()
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("Agent"))
                    .child(div().min_w_0().truncate().text_xs().text_color(theme.muted_foreground).child(name)),
            )
            .children(status_rows)
            .children(self.render_allow_chip(connection, &agent, cx))
            .children(finished_row);
        let empty = entries.is_empty();
        // What the list holds, to know it grew: a file run adds its
        // statements (queries) and outcome to its one entry, so counting
        // entries alone missed them with a query tab in front.
        let mut size = activity_size(&entries);
        let entries_len = entries.len();
        let mut rows: Vec<AnyElement> = entries.into_iter().enumerate().map(|(ix, e)| self.render_entry(connection, ix, &e, selected == Some(ix), &agent, cx)).collect();
        // A write waiting for the user's OK (phase 10): answered here, or,
        // when it needs the connection's name, in its terminal.
        rows.extend(self.terminals_of(connection).into_iter().find_map(|tab| {
            let summary = tab.read(cx).approval_summary()?;
            Some(self.render_waiting_write(tab, summary, cx))
        }));
        let legend = self.render_kind_legend(&agent, cx);
        // Like a log: new rows come into view while the user is at the
        // bottom (or on first showing it); scrolled up to read, their
        // place is kept.
        size += rows.len().saturating_sub(entries_len);
        let scroll = &self.agent_activity_scroll;
        let before = self.agent_activity_seen.replace(Some((connection, size)));
        if follows_new_rows(before, connection, size, scroll.offset().y, scroll.max_offset().y) {
            scroll.scroll_to_bottom();
        }
        v_flex()
            .id("agent-page")
            .test_support()
            .size_full()
            .bg(theme.sidebar)
            .text_color(theme.sidebar_foreground)
            .child(header)
            .child(
                h_flex()
                    .flex_none()
                    .h(jnana_ui::BAR_HEIGHT)
                    .px_3()
                    .gap_2()
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("Activity"))
                    .child(div().flex_1().min_w_0().truncate().text_xs().text_color(theme.muted_foreground).child("by who ran it")),
            )
            .child(
                v_flex()
                    .id("agent-activity")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .px_1()
                    .gap_px()
                    .overflow_y_scroll()
                    .track_scroll(&self.agent_activity_scroll)
                    .children(rows)
                    .when(empty, |d| {
                        d.child(div().p_3().text_sm().text_color(theme.muted_foreground).child(format!("What {agent} does on this connection shows here, step by step, with its reasons.")))
                    }),
            )
            .child(legend)
            .into_any_element()
    }

    /// Canvas agent-allow (Scene): what the agent may run without asking
    /// here, as the agent's blue chip ("Always allowed: edits, commits")
    /// with Revoke. The chip opens the same switches as the strip's,
    /// and Preferences › Agents. None when nothing is allowed (and never
    /// on Production: the stored check says no there).
    fn render_allow_chip(&self, connection: Uuid, agent: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
        let theme = cx.theme().clone();
        let profile = ConnectionRegistry::global(cx).read(cx).profile(connection).cloned()?;
        let prefs = jnana_ui::AppPrefs::global(cx).prefs().agents.clone();
        let on: Vec<jnana_db::AllowKind> = jnana_db::AllowKind::ALL.into_iter().filter(|k| prefs.allowed(agent, &profile, *k).is_some()).collect();
        if on.is_empty() {
            return None;
        }
        let words = on.iter().map(|k| k.word()).collect::<Vec<_>>().join(", ");
        let (menu_agent, back_agent) = (agent.to_string(), agent.to_string());
        let since: Vec<(jnana_db::AllowKind, Option<String>)> =
            jnana_db::AllowKind::ALL.into_iter().map(|k| (k, prefs.allowed(agent, &profile, k).map(crate::agents::tools::since_clock))).collect();
        let chip = Button::new("agent-allow-chip")
            .ghost()
            .xsmall()
            .label(format!("Always allowed: {words}"))
            .text_color(theme.primary)
            .dropdown_menu(move |mut menu, _, _| {
                for (kind, at) in since.clone() {
                    let label = match &at {
                        Some(at) => format!("{} without asking · {} · since {at}", capitalized(kind.word()), kind.verbs()),
                        None => format!("{} without asking · {} · asks each time", capitalized(kind.word()), kind.verbs()),
                    };
                    let agent = menu_agent.clone();
                    let was = at.is_some();
                    menu = menu.item(PopupMenuItem::new(label).checked(was).on_click(move |_, _, cx| {
                        crate::agents::allow::set_agent_kind(&agent, connection, kind, !was, cx);
                    }));
                }
                menu.separator().item(PopupMenuItem::new("Preferences › Agents…").on_click(|_, window, cx| crate::preferences::open_agent_preferences(window, cx)))
            });
        Some(
            h_flex()
                .gap_2()
                .px_2()
                .py_1()
                .rounded(theme.radius)
                .border_1()
                .border_color(jnana_ui::tokens::agent_line(cx))
                .bg(jnana_ui::tokens::agent_tint(cx))
                .child(chip)
                .child(div().flex_1())
                .child(Button::new("agent-allow-take-back").outline().xsmall().label("Revoke").on_click(move |_, _, cx| {
                    crate::agents::allow::take_back_agent(&back_agent, connection, cx);
                }))
                .into_any_element(),
        )
    }

    /// The waiting write's Activity line: the step, "Wants to update",
    /// the statement, its dry run, and Don't run / Run it (or Go to it,
    /// where the name must be typed in the terminal).
    fn render_waiting_write(&self, tab: Entity<TerminalTab>, w: jnana_terminal::ApprovalSummary, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let dry_ask = matches!(w.kind, jnana_terminal::ApprovalKind::DryRun);
        let verb = jnana_db::sql::first_keyword(&w.sql).to_lowercase();
        // Jnana's own question on the card (no WHERE, DROP, a commit by
        // itself): the same words here, answered with Run anyway, never
        // Always allow (board GateAsk).
        let question = w.question.clone().filter(|_| !dry_ask);
        let title = if dry_ask { format!("Asks to dry-run {verb}") } else { format!("Wants to {verb}") };
        let heading = question.as_ref().map(|q| q.title.clone());
        let sub = w.step.map_or_else(|| title.clone(), |n| format!("Step {n} · {title}"));
        let line = question.as_ref().map_or_else(|| w.line.clone(), |q| q.description.clone());
        let run_label: SharedString = match &question {
            Some(q) => q.ok.clone().into(),
            None if dry_ask => "Dry run".into(),
            None => "Allow".into(),
        };
        let asks_question = question.is_some();
        // Canvas agent-allow: the card's Always allow, here too, exactly
        // when the card offers it (`offers_always`, the card's own rule).
        let agent = tab.read(cx).agent_name().unwrap_or("The agent").to_string();
        let always_kind = w.offers_always;
        let production_note = (w.needs_name && !dry_ask).then_some("Production asks every time; no Always allow.");
        let (decline, run, go, always_tab) = (tab.clone(), tab.clone(), tab.clone(), tab);
        let buttons = h_flex()
            .gap_1p5()
            .pt_1()
            .flex_wrap()
            .child(Button::new("agent-write-decline").outline().xsmall().label("Don't run").on_click(cx.listener(move |_, _, _, cx| {
                decline.update(cx, |t, cx| t.answer_approval(false, cx));
            })))
            .children(always_kind.map(|kind| {
                let button = Button::new("agent-write-always")
                    .outline()
                    .xsmall()
                    .label(format!("Always allow {}", crate::agents::allow::owned_kind(Some(&agent), kind)));
                // Live retest 2: say where it's chosen what commits being
                // allowed means (one line of copy).
                let button = if kind == jnana_db::AllowKind::Commits {
                    button.tooltip(format!("{agent}’s writes here then commit as soon as they run; Jnana’s 5-minute automatic rollback no longer applies to them."))
                } else {
                    button
                };
                button
                    .on_click(cx.listener(move |_, _, _, cx| {
                        always_tab.update(cx, |t, cx| t.answer_always(cx));
                    }))
            }))
            .map(|d| {
                if w.needs_name && !dry_ask {
                    d.child(Button::new("agent-write-go").primary().xsmall().label("Type its name in the terminal").on_click(cx.listener(move |this, _, window, cx| {
                        this.select_terminal(&go, window, cx);
                    })))
                } else {
                    let button = Button::new("agent-write-run").xsmall().label(run_label.clone());
                    let button = if asks_question { button.warning() } else { button.primary() };
                    d.child(button.on_click(cx.listener(move |_, _, _, cx| {
                        run.update(cx, |t, cx| t.answer_approval(true, cx));
                    })))
                }
            });
        h_flex()
            .id("agent-waiting-write")
            .items_start()
            .gap_2()
            .mx_1()
            .px_2()
            .py_1p5()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.warning.opacity(0.45))
            .bg(theme.warning.opacity(0.06))
            .child(
                h_flex()
                    .flex_none()
                    .w(rems(1.75))
                    .h(rems(1.125))
                    .items_center()
                    .child(div().size(rems(0.625)).rounded_full().border_2().border_color(theme.warning)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .children(heading.map(|h| div().truncate().text_sm().font_weight(FontWeight::MEDIUM).child(h)))
                    .child(div().truncate().font_family(theme.mono_font_family.clone()).text_xs().child(w.sql.split_whitespace().collect::<Vec<_>>().join(" ")))
                    .child(div().text_xs().text_color(theme.muted_foreground).child(sub))
                    .child(div().text_xs().text_color(theme.foreground).child(line))
                    .child(buttons)
                    .children(production_note.map(|n| div().pt_1().text_xs().text_color(theme.muted_foreground).child(n))),
            )
            .child(div().flex_none().text_xs().text_color(theme.warning).child("waiting"))
            .into_any_element()
    }

    /// One Activity line (board AgentActivity): who (icons); a header —
    /// the query's name for a step that runs or hands over SQL, with a word
    /// after it (dry run, waiting, approved) and the SQL under it, or the
    /// action for a step on a file or tab, with the queries it touched by
    /// name; the outcome; and the agent's reason in italics, hidden when it
    /// says what the name says.
    fn render_entry(&self, connection: Uuid, ix: usize, e: &Entry, selected: bool, agent: &str, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let muted = theme.muted_foreground;
        let mono = theme.mono_font_family.clone();
        let block = e.tab.as_ref().and_then(|t| t.upgrade()).and_then(|t| e.block.and_then(|id| t.read(cx).blocks().iter().find(|b| b.id == id).cloned()));
        let outcome = e.outcome.clone().or_else(|| block.as_ref().map(|b| b.outcome_word())).unwrap_or_default();
        let failed = matches!(outcome.as_str(), "error" | "not sent");
        // The user's own runs (and steps from before names): the block's name.
        let name = e.name.clone().or_else(|| block.as_ref().and_then(|b| b.name().map(str::to_string)));
        let one_line = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        let reason = (!e.reason.is_empty() && !name.as_deref().is_some_and(|n| jnana_terminal::names::reason_repeats_name(n, &e.reason))).then(|| e.reason.clone());
        let _ = agent;

        let header: AnyElement = match &name {
            Some(name) => h_flex()
                .min_w_0()
                .gap_2()
                .child(div().min_w_0().truncate().text_sm().font_weight(FontWeight::MEDIUM).child(name.clone()))
                .children(e.tag.clone().map(|tag| div().flex_none().text_xs().text_color(muted).child(tag)))
                .into_any_element(),
            None => {
                let sql_like = e.block.is_some() && e.queries.is_empty();
                // SQL stays on one line (cut, as the canvas draws it); a
                // sentence such as "Claude Code is always allowed" wraps
                // (live retest 4: cut to "Claude Code is alway…").
                div()
                    .w_full()
                    .text_sm()
                    .when(sql_like, |d| d.truncate().font_family(mono.clone()).text_xs())
                    .child(one_line(&e.title))
                    .into_any_element()
            }
        };
        let sql = name.as_ref().and(e.sql.clone().or_else(|| (e.block.is_some()).then(|| e.title.clone()))).map(|sql| {
            div().truncate().font_family(mono.clone()).text_xs().text_color(muted).child(one_line(&sql))
        });
        let queries = e.queries.iter().map(|(label, sql)| {
            v_flex()
                .min_w_0()
                .pt_0p5()
                .child(
                    h_flex()
                        .min_w_0()
                        .gap_1p5()
                        .child(div().flex_none().size(rems(0.375)).rounded_full().bg(muted))
                        .child(div().min_w_0().truncate().text_xs().font_weight(FontWeight::MEDIUM).child(label.clone())),
                )
                .child(div().pl(rems(0.875)).truncate().font_family(mono.clone()).text_xs().text_color(muted).child(one_line(sql)))
        });
        // Board f4 (terminal-offline): a reconnect says how it went, why,
        // and the exact answer the agent got, at its time.
        let told = crate::agent_steps::AgentSteps::try_global(cx).and_then(|s| s.read(cx).told(connection, ix).cloned());
        if let Some(told) = told {
            // Board f4: the header row (who, what, when) across the panel,
            // the line under it, then the answer in a block the panel's
            // width, wrapping between its fields (last QA D5: it was a
            // narrow column wrapping every few characters).
            let time = told.at.format("%H:%M:%S").to_string();
            let indent = rems(2.25);
            return v_flex()
                .id(("agent-entry", ix))
                .w_full()
                .gap_1()
                .px_2()
                .py_1p5()
                .rounded(theme.radius)
                .when(selected, |d| d.bg(theme.list_active))
                .hover(|d| d.bg(theme.list_hover))
                .on_click(cx.listener(move |this, _, window, cx| this.select_agent_entry(connection, ix, window, cx)))
                .child(
                    h_flex()
                        .w_full()
                        .items_start()
                        .gap_2()
                        .child(h_flex().flex_none().w(rems(1.75)).h(rems(1.125)).items_center().gap_px().children(kind_icons(e.by, cx)))
                        .child(div().flex_1().min_w_0().text_sm().font_weight(FontWeight::MEDIUM).child(one_line(&e.title)))
                        .child(div().flex_none().text_xs().text_color(if told.failed { theme.danger } else { muted }).child(time)),
                )
                .child(div().pl(indent).text_xs().text_color(muted).child(told.sub.clone()))
                .child(
                    div()
                        .id(("agent-entry-told", ix))
                        .test_support()
                        .aria_label(SharedString::from(told.answer.clone()))
                        // QA recheck 3: the panel's full width (no indent),
                        // and a field never breaks: lines end at a comma.
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .gap_x_1()
                        .px_2()
                        .py_1p5()
                        .rounded(theme.radius)
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.background)
                        .font_family(mono.clone())
                        .text_xs()
                        .text_color(theme.foreground)
                        .children(answer_fields(&told.answer).into_iter().map(|f| div().max_w_full().child(f))),
                )
                .into_any_element();
        }
        let sub = match (e.step, reason) {
            // One line, cut at the panel's edge as the canvas draws it: the
            // reason fills what is left of the row (flex_1), so it is cut
            // there and not at a short measured width (live retest 4).
            (Some(n), Some(r)) => Some(h_flex().w_full().gap_1().min_w_0().child(div().flex_none().child(format!("Step {n} ·"))).child(div().flex_1().min_w_0().truncate().italic().child(r))),
            (Some(n), None) => Some(h_flex().child(format!("Step {n}"))),
            (None, Some(r)) => Some(h_flex().w_full().min_w_0().child(div().flex_1().min_w_0().truncate().italic().child(r))),
            (None, None) => None,
        };
        h_flex()
            .id(("agent-entry", ix))
            .items_start()
            .gap_2()
            .px_2()
            .py_1p5()
            .rounded(theme.radius)
            .when(selected, |d| d.bg(theme.list_active))
            .hover(|d| d.bg(theme.list_hover))
            .on_click(cx.listener(move |this, _, window, cx| this.select_agent_entry(connection, ix, window, cx)))
            .child(h_flex().flex_none().w(rems(1.75)).h(rems(1.125)).items_center().gap_px().children(kind_icons(e.by, cx)))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(header)
                    .children(sql)
                    .children(queries)
                    .children(sub.map(|s| s.text_xs().text_color(muted))),
            )
            .child(div().flex_none().text_xs().text_color(if failed { theme.danger } else { muted }).child(outcome))
            .into_any_element()
    }

    /// The key under Activity: the four kinds of run (decision 5).
    fn render_kind_legend(&self, agent: &str, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let item = |by: RunBy, label: String, cx: &mut Context<Self>| h_flex().gap_1().children(kind_icons(by, cx)).child(label);
        h_flex()
            .flex_none()
            .flex_wrap()
            .gap_x_3()
            .gap_y_1()
            .px_3()
            .py_2()
            .border_t_1()
            .border_color(theme.border)
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(item(RunBy::You, "You".into(), cx))
            .child(item(RunBy::Agent, agent.to_string(), cx))
            .child(item(RunBy::Assisted, format!("You, assisted by {agent}"), cx))
            .child(item(RunBy::Jnana, "Jnana".into(), cx))
            .into_any_element()
    }
}

/// The answer an agent got, as Activity shows it: the same JSON with a
/// space after each `,` and `:` between fields, so it wraps between them
/// (board f4). Not JSON: as it is.
#[cfg(test)]
fn readable_answer(answer: &str) -> String {
    let Ok(serde_json::Value::Object(fields)) = serde_json::from_str::<serde_json::Value>(answer) else { return answer.to_string() };
    let parts: Vec<String> = fields.iter().map(|(k, v)| format!("{}: {v}", serde_json::Value::from(k.as_str()))).collect();
    format!("{{{}}}", parts.join(", "))
}

/// [`readable_answer`] in pieces that are never broken: one per field,
/// each but the last ending with its comma, so a line ends only at a
/// comma (QA recheck 3). A field longer than the line (a long note) wraps
/// within itself.
fn answer_fields(answer: &str) -> Vec<String> {
    let Ok(serde_json::Value::Object(fields)) = serde_json::from_str::<serde_json::Value>(answer) else { return vec![answer.to_string()] };
    let n = fields.len();
    fields
        .iter()
        .enumerate()
        .map(|(i, (k, v))| {
            let open = if i == 0 { "{" } else { "" };
            let end = if i + 1 == n { "}" } else { "," };
            format!("{open}{}: {v}{end}", serde_json::Value::from(k.as_str()))
        })
        .collect()
}

/// The icons of a kind of run: person, bot, both, or the app's mark.
fn kind_icons(by: RunBy, cx: &Context<Workspace>) -> Vec<AnyElement> {
    let theme = cx.theme();
    let person = || Icon::new(IconName::User).xsmall().text_color(theme.muted_foreground).into_any_element();
    let bot = || Icon::new(AppIcon::Agent).xsmall().text_color(theme.primary).into_any_element();
    match by {
        RunBy::You => vec![person()],
        RunBy::Agent => vec![bot()],
        RunBy::Assisted => vec![person(), bot()],
        RunBy::Jnana => vec![Icon::new(AppIcon::Brand).xsmall().text_color(theme.muted_foreground).into_any_element()],
    }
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
/// "edits" → "Edits".
fn capitalized(word: &str) -> String {
    let mut c = word.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

fn activity_size(entries: &[Entry]) -> usize {
    entries.iter().map(|e| 1 + e.queries.len() + usize::from(e.outcome.is_some()) + usize::from(e.sql.is_some())).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::px;

    /// Last QA D5: the answer wraps between its fields, unchanged otherwise.
    #[test]
    fn an_answer_reads_with_spaces_between_its_fields() {
        let sent = r#"{"attempts":2,"by":"agent","connection":"Shop Bad","pid":41822,"status":"connected"}"#;
        assert_eq!(readable_answer(sent), r#"{"attempts": 2, "by": "agent", "connection": "Shop Bad", "pid": 41822, "status": "connected"}"#);
        assert_eq!(readable_answer("not json"), "not json");
        // QA recheck 3: shown as unbreakable fields, each line ending at a
        // comma; together they read as the line above.
        let fields = answer_fields(sent);
        assert_eq!(fields.first().map(String::as_str), Some(r#"{"attempts": 2,"#));
        assert_eq!(fields.last().map(String::as_str), Some(r#""status": "connected"}"#));
        assert_eq!(fields.join(" "), readable_answer(sent));
        assert_eq!(answer_fields("not json"), ["not json"]);
    }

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
