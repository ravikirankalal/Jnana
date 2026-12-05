//! Agent mode in the window (phase 9, docs/PHASE9.md): the Agent page in
//! the side panel, the terminals' Agent mode switch, Step chips, and the
//! user's own runs in an agent's terminal listed in Activity. It draws and
//! routes; the record is `AgentSteps`, the mode is `AgentMode`.

use gpui_kit::component::button::Button;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::assets::IconName;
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
use crate::agent_steps::{AgentState, AgentSteps, Entry};

impl Workspace {
    /// Agent mode, Preferences or the record changed: every terminal's
    /// switch follows, and the Agent page closes where the mode went off.
    pub(super) fn sync_agent_mode(&mut self, cx: &mut Context<Self>) {
        let available = AgentMode::available(cx);
        for (connection, tab) in self.terminals.clone() {
            let mode = available.then(|| AgentMode::is_on(connection, cx));
            tab.update(cx, |t, cx| t.set_agent_mode(mode, cx));
        }
        if self.sidebar_view == SidebarView::Agent && !self.conns.active_id().is_some_and(|c| AgentMode::is_on(c, cx)) {
            self.sidebar_view = SidebarView::Database;
        }
        cx.notify();
    }

    /// The header switch of a terminal on `connection`.
    pub(super) fn set_agent_mode(&mut self, connection: Uuid, on: bool, cx: &mut Context<Self>) {
        AgentMode::set(connection, on, cx);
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
            tab.update(cx, |t, cx| {
                if t.agent().is_some() {
                    t.cancel(cx);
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
        let entry = Entry { step: None, by, title, reason: String::new(), tab: Some(tab.downgrade()), block: Some(id), outcome: None };
        steps.update(cx, |s, cx| s.push(connection, entry, cx));
    }

    /// The Agent page in front (an agent asked a question).
    pub(crate) fn show_agent_page(&mut self, cx: &mut Context<Self>) {
        self.show_sidebar_view(SidebarView::Agent, cx);
    }

    /// The tab an agent acts in comes to the front, every time: an agent
    /// never works in a tab the user can't see (the user's rule). Nothing
    /// moves, and focus stays, when it is in front already.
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
        let Some(tab) = entry.tab.and_then(|t| t.upgrade()) else { return };
        self.select_terminal(&tab, window, cx);
        if let Some(block) = entry.block {
            tab.update(cx, |t, cx| {
                let at = t.blocks().iter().position(|b| b.id == block);
                t.reveal_block(at, cx);
            });
        }
    }

    /// The Agent page (decision 3): status with Stop, the open question,
    /// and Activity.
    pub(super) fn render_agent_page(&self, connection: Uuid, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let steps = AgentSteps::global(cx);
        // What the page shows, read once: the listeners below need `cx`.
        let (agent_name, state, open_question, selected, entries) = {
            let record = steps.read(cx);
            (
                record.agent(connection).map(str::to_string),
                record.state(connection),
                record.question(connection).filter(|q| q.answer.is_none()).cloned(),
                record.selected.filter(|(c, _)| *c == connection).map(|(_, ix)| ix),
                record.entries(connection).to_vec(),
            )
        };
        let name: SharedString = ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.display_name()).unwrap_or_default().into();
        let agent = agent_name.unwrap_or_else(|| "Agent".to_string());
        let (status, detail, busy) = match &state {
            AgentState::JustConnected => (format!("{agent} just connected"), "It hasn't done anything yet".to_string(), false),
            AgentState::Working(what) => (format!("{agent} is working"), what.clone(), true),
            AgentState::Waiting(what) => (format!("{agent} is waiting for you"), what.clone(), false),
            AgentState::Idle => (format!("{agent} is idle"), "Waiting for its next step".to_string(), false),
        };
        let mark: AnyElement = match state {
            AgentState::Working(_) => Spinner::new().xsmall().color(theme.primary).into_any_element(),
            AgentState::Waiting(_) => div().size(rems(0.5)).rounded_full().bg(theme.warning).into_any_element(),
            _ => div().size(rems(0.5)).rounded_full().border_1().border_color(theme.muted_foreground).into_any_element(),
        };
        let stop = busy.then(|| {
            Button::new("agent-stop-all").outline().small().label("Stop").on_click(cx.listener(move |this, _, _, cx| {
                for tab in this.terminals_of(connection) {
                    tab.update(cx, |t, cx| t.cancel(cx));
                }
            }))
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
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_none().w(rems(0.75)).flex().justify_center().child(mark))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(status))
                            .child(div().text_xs().text_color(theme.muted_foreground).truncate().child(detail)),
                    )
                    .children(stop),
            );
        let question = open_question.map(|q| self.render_question(connection, q, cx));
        let empty = entries.is_empty();
        let rows: Vec<AnyElement> = entries.into_iter().enumerate().map(|(ix, e)| self.render_entry(connection, ix, &e, selected == Some(ix), &agent, cx)).collect();
        let legend = self.render_kind_legend(&agent, cx);
        v_flex()
            .id("agent-page")
            .size_full()
            .bg(theme.sidebar)
            .text_color(theme.sidebar_foreground)
            .child(header)
            .children(question)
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
                    .flex_1()
                    .min_h_0()
                    .px_1()
                    .gap_px()
                    .overflow_y_scroll()
                    .children(rows)
                    .when(empty, |d| {
                        d.child(div().p_3().text_sm().text_color(theme.muted_foreground).child(format!("What {agent} does on this connection shows here, step by step, with its reasons.")))
                    }),
            )
            .child(legend)
            .into_any_element()
    }

    /// One Activity line: who (icons), the step number, what, the outcome,
    /// and the reason under it.
    fn render_entry(&self, connection: Uuid, ix: usize, e: &Entry, selected: bool, agent: &str, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let block = e.tab.as_ref().and_then(|t| t.upgrade()).and_then(|t| e.block.and_then(|id| t.read(cx).blocks().iter().find(|b| b.id == id).cloned()));
        let outcome = e.outcome.clone().or_else(|| block.as_ref().map(|b| b.outcome_word())).unwrap_or_default();
        let failed = matches!(outcome.as_str(), "error" | "not sent");
        let sql_like = e.block.is_some();
        let sub = match (e.step, e.reason.is_empty()) {
            (Some(n), false) => Some(format!("Step {n} · {}", e.reason)),
            (Some(n), true) => Some(format!("Step {n}")),
            (None, _) => None,
        };
        let _ = agent;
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
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .when(sql_like, |d| d.font_family(theme.mono_font_family.clone()).text_xs())
                            .child(e.title.split_whitespace().collect::<Vec<_>>().join(" ")),
                    )
                    .children(sub.map(|s| div().text_xs().text_color(theme.muted_foreground).child(s))),
            )
            .child(div().flex_none().text_xs().text_color(if failed { theme.danger } else { theme.muted_foreground }).child(outcome))
            .into_any_element()
    }

    /// The agent's question in the Agent page (decision 9).
    fn render_question(&self, connection: Uuid, q: crate::agent_steps::Question, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let agent = AgentSteps::global(cx).read(cx).agent(connection).unwrap_or("Agent").to_string();
        let options = q.options.iter().enumerate().map(|(i, (label, detail))| {
            let answer = label.clone();
            v_flex()
                .id(("agent-question-option", i))
                .px_2()
                .py_1()
                .rounded(theme.radius)
                .border_1()
                .border_color(theme.border)
                .hover(|d| d.bg(theme.list_hover))
                .cursor_pointer()
                .on_click(cx.listener(move |_, _, _, cx| {
                    let answer = answer.clone();
                    AgentSteps::global(cx).update(cx, |s, cx| s.answer(connection, answer, cx));
                }))
                .child(div().text_xs().font_family(theme.mono_font_family.clone()).child(label.clone()))
                .children(detail.clone().map(|d| div().text_xs().text_color(theme.muted_foreground).child(d)))
        });
        v_flex()
            .flex_none()
            .m_2()
            .p_3()
            .gap_2()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(theme.warning)
            .bg(theme.background)
            .child(
                h_flex()
                    .gap_2()
                    .child(div().px_1().rounded(theme.radius).bg(theme.warning.opacity(0.16)).text_color(theme.warning).text_xs().child(format!("Step {}", q.step)))
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(format!("{agent} asks"))),
            )
            .child(div().text_sm().child(q.text.clone()))
            .children(options)
            .child(
                h_flex().gap_2().justify_end().child(Button::new("agent-question-skip").outline().small().label("Skip").on_click(cx.listener(
                    move |_, _, _, cx| {
                        AgentSteps::global(cx).update(cx, |s, cx| s.answer(connection, String::new(), cx));
                    },
                ))),
            )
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
