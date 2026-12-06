//! An agent's write waiting for the user's OK (issue #85, canvas "Its write
//! waits for your OK, with a dry run"): on a connection where agents ask
//! before writes, the agent's input shows on its line with a card under it:
//! the dry run's outcome, Don't run (Esc) and Run it. On Production, Run it
//! asks for the connection's name. The agent's `run` tool waits for the
//! answer; this keeps the request and draws the card.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, MouseButton, IntoElement as _, ParentElement as _, Pixels, Styled as _,
    Window, div, rems,
};
use jnana_db::console::{FileOp, Step};
use jnana_db::{Engine, StatementClass};

use super::TerminalTab;
use super::collab::AgentLine;

/// What an input would do, for the approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteCheck {
    /// It writes: data, schema, or a script file Jnana can't see into.
    pub writes: bool,
    /// Why it can't be dry-run, when it can't.
    pub no_dry_run: Option<String>,
}

/// How the dry run went, for the card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DryRun {
    /// It ran and was rolled back: what the client printed for the write.
    RolledBack(Vec<String>),
    Failed(String),
    /// Not possible: why.
    NotPossible(String),
}

/// The user's answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalAnswer {
    Run,
    /// Run it, and from now on let the agent write on this connection
    /// (off Production only).
    RunAlways,
    DontRun,
}

/// Which run a card asks about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalKind {
    /// Production, step 1: may Jnana dry-run it? A click is enough.
    DryRun,
    /// The real run; `commits`: it runs and commits in one step.
    Real { commits: bool },
}

/// One answer, kept as a line in the transcript.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnswerLine {
    pub text: String,
    pub declined: bool,
}

/// A write waiting for the user's OK.
pub(crate) struct Approval {
    pub reason: String,
    pub sql: String,
    pub step: Option<u32>,
    pub kind: ApprovalKind,
    /// Production: Run it waits for this name to be typed.
    pub confirm_name: Option<String>,
    pub typed: Option<Entity<InputState>>,
}

fn engine_name(engine: Engine) -> &'static str {
    match engine {
        Engine::Postgres => "PostgreSQL",
        Engine::MySql => "MySQL",
        Engine::Oracle => "Oracle",
    }
}

impl TerminalTab {
    /// Whether `text` writes, and whether a dry run can show what it would
    /// change (a transaction around it, rolled back).
    pub fn check_writes(&self, text: &str, cx: &App) -> WriteCheck {
        let engine = self.engine();
        let steps = self.console.clone().parse(text);
        let mut writes = false;
        let mut why: Option<String> = None;
        for step in &steps {
            match step {
                Step::Sql { text, .. } | Step::Watch { text, .. } => match jnana_db::safety::classify(text, engine) {
                    StatementClass::Write => writes = true,
                    StatementClass::Ddl => {
                        writes = true;
                        if engine != Engine::Postgres {
                            why.get_or_insert(format!(
                                "{} commits as it runs on {}",
                                jnana_db::gate::implicit_commit_verb(text),
                                engine_name(engine)
                            ));
                        }
                    }
                    StatementClass::Transaction => {
                        why.get_or_insert("it starts or ends a transaction itself".into());
                    }
                    StatementClass::Read | StatementClass::Session => {}
                },
                Step::File(FileOp::Execute { .. } | FileOp::ReadData { .. }) => {
                    writes = true;
                    why.get_or_insert("it runs a file, which Jnana can't look into".into());
                }
                _ => {}
            }
        }
        if writes && self.txn(cx).is_some() {
            why.get_or_insert("a transaction is open here, and a dry run would end it".into());
        }
        WriteCheck { writes, no_dry_run: why }
    }

    /// Shows the agent's `text` on its line with a card under it: the ask
    /// to dry-run it (Production, step 1), or to run it for real.
    /// `confirm_name`: Production, where the real run needs the name typed.
    #[allow(clippy::too_many_arguments)]
    pub fn ask_approval(
        &mut self,
        text: &str,
        reason: &str,
        step: Option<u32>,
        kind: ApprovalKind,
        confirm_name: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.agent.is_none() {
            return Err("not an agent's terminal".into());
        }
        if self.collab.approval.is_some() {
            return Err("the user hasn't answered your last write yet".into());
        }
        // Only the real run asks for the name.
        let confirm_name = confirm_name.filter(|_| matches!(kind, ApprovalKind::Real { .. }));
        let typed = confirm_name.as_ref().map(|name| {
            let placeholder = format!("Type {name} to run it");
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        });
        if let Some(typed) = &typed {
            cx.observe(typed, |_, _, cx| cx.notify()).detach();
            // The name goes here, not into the prompt.
            typed.update(cx, |s, cx| s.focus(window, cx));
        }
        self.collab.line = Some(AgentLine { text: text.trim_end().to_string(), from_history: None });
        self.collab.approval = Some(Approval { reason: reason.trim().to_string(), sql: text.trim_end().to_string(), step, kind, confirm_name, typed });
        self.collab.approval_answer = None;
        self.scroll.scroll_to_bottom();
        cx.notify();
        Ok(())
    }

    /// The answer to the last approval, once given.
    pub fn approval_answer(&self) -> Option<ApprovalAnswer> {
        self.collab.approval_answer
    }

    /// Whether an approval waits.
    pub fn awaits_approval(&self) -> bool {
        self.collab.approval.is_some()
    }

    /// The agent stopped waiting (no answer in time): the card goes, and
    /// nothing runs.
    pub fn withdraw_approval(&mut self, cx: &mut Context<Self>) {
        if self.collab.approval.take().is_some() {
            self.collab.line = None;
            self.add_answer(AnswerLine { text: "Not run. No answer in 10 minutes.".into(), declined: true });
            cx.notify();
        }
    }

    fn can_run_approved(&self, cx: &App) -> bool {
        match self.collab.approval.as_ref() {
            Some(a) => match (&a.confirm_name, &a.typed) {
                (Some(name), Some(typed)) => typed.read(cx).value().trim() == name.as_str(),
                _ => true,
            },
            None => false,
        }
    }

    fn add_answer(&mut self, line: AnswerLine) {
        let after = self.blocks.last().map(|b| b.id);
        self.collab.answers.push((after, line));
    }

    /// Dry run / Run it / Run and commit, or Don't run (Esc). The real run
    /// on Production needs the name. The answer stays as one line.
    pub fn answer_approval(&mut self, run: bool, cx: &mut Context<Self>) {
        self.answer_approval_as(run, false, cx);
    }

    /// Always allow: run it, and the agent writes here without asking from
    /// now on (the app changes the connection's access).
    pub fn answer_always(&mut self, cx: &mut Context<Self>) {
        self.answer_approval_as(true, true, cx);
    }

    fn answer_approval_as(&mut self, run: bool, always: bool, cx: &mut Context<Self>) {
        if self.collab.approval.is_none() || (run && !self.can_run_approved(cx)) {
            return;
        }
        let Some(a) = self.collab.approval.take() else { return };
        let always = always && a.confirm_name.is_none() && matches!(a.kind, ApprovalKind::Real { .. });
        self.collab.approval_answer = Some(match (run, always) {
            (false, _) => ApprovalAnswer::DontRun,
            (true, true) => ApprovalAnswer::RunAlways,
            (true, false) => ApprovalAnswer::Run,
        });
        if always {
            let name = self.connection_name(cx);
            let agent = self.agent_name().unwrap_or("The agent").to_string();
            self.add_answer(AnswerLine { text: format!("Always allow · from now on {agent} writes on {name} without asking, after a dry run"), declined: false });
            self.collab.line = None;
            cx.notify();
            return;
        }
        let line = match (run, &a.kind, &a.confirm_name) {
            (false, _, _) => AnswerLine { text: "Not run. You chose Don't run.".into(), declined: true },
            (true, ApprovalKind::DryRun, _) => AnswerLine { text: "Dry run · you clicked Dry run".into(), declined: false },
            (true, ApprovalKind::Real { commits: true }, Some(name)) => AnswerLine { text: format!("Run and commit · you typed {name}"), declined: false },
            (true, ApprovalKind::Real { .. }, Some(name)) => AnswerLine { text: format!("Run it · you typed {name}"), declined: false },
            (true, ApprovalKind::Real { .. }, None) => AnswerLine { text: "Run it · you chose Run it".into(), declined: false },
        };
        self.add_answer(line);
        // The agent's line goes; its run (dry or real) draws the block.
        self.collab.line = None;
        cx.notify();
    }

    /// The user's answers after block `id` (`None`: before the first).
    pub(super) fn render_answers(&self, after: Option<u64>, line_h: Pixels, cx: &Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme();
        self.collab
            .answers
            .iter()
            .filter(|(a, _)| *a == after)
            .map(|(_, l)| {
                h_flex()
                    .gap_2()
                    .px_4()
                    .py_1()
                    .child(super::view::gutter_cell(line_h))
                    .child(
                        h_flex()
                            .gap_2()
                            .px(rems(0.625))
                            .py(rems(0.25))
                            .rounded(theme.radius)
                            .border_1()
                            .border_color(theme.border)
                            .font_family(theme.font_family.clone())
                            .text_size(theme.font_size * 0.92)
                            .text_color(theme.muted_foreground)
                            .child(div().text_color(if l.declined { theme.muted_foreground } else { theme.success }).child(if l.declined { "⊘" } else { "✓" }))
                            .child(div().text_color(theme.foreground).when(l.declined, |d| d.line_through()).child(l.text.clone())),
                    )
                    .into_any_element()
            })
            .collect()
    }

    /// The card under the agent's line.
    pub(super) fn render_approval(&self, line_h: Pixels, cx: &Context<Self>) -> Option<AnyElement> {
        let a = self.collab.approval.as_ref()?;
        let name = self.agent_name()?.to_string();
        let theme = cx.theme();
        let connection = a.confirm_name.clone().unwrap_or_else(|| self.connection_name(cx));
        let mono = theme.mono_font_family.clone();
        let label = |text: &'static str| div().w(rems(6.)).flex_none().text_color(theme.muted_foreground).child(text);
        let row = |l: &'static str, v: AnyElement| h_flex().gap_2().items_start().child(label(l)).child(div().min_w_0().child(v)).into_any_element();
        let production = a.confirm_name.is_some();
        let dry_ask = matches!(a.kind, ApprovalKind::DryRun);
        // Grey and dashed: a dry run. Red (Production) or amber, solid:
        // the real run.
        let tone = if dry_ask { theme.muted_foreground } else if production { theme.danger } else { theme.warning };
        let tag = |text: &'static str| {
            let t = div().flex_none().px(rems(0.4375)).rounded(theme.radius).text_size(theme.font_size * 0.85).font_weight(FontWeight::SEMIBOLD).child(text);
            if dry_ask {
                t.border_1().border_dashed().border_color(theme.muted_foreground).text_color(theme.muted_foreground)
            } else {
                t.bg(tone).text_color(theme.background)
            }
        };
        let (title, button) = match (&a.kind, production) {
            (ApprovalKind::DryRun, _) => ("Try it first?".to_string(), "Dry run"),
            (ApprovalKind::Real { commits: true }, true) => ("Run it for real on Production?".to_string(), "Run and commit"),
            (ApprovalKind::Real { .. }, true) => ("Run it for real on Production?".to_string(), "Run it"),
            (ApprovalKind::Real { .. }, false) => ("Run this write for real?".to_string(), "Run it"),
        };
        let header = h_flex()
            .gap_2()
            .items_center()
            .px(rems(0.875))
            .pt(rems(0.625))
            .pb(rems(0.5))
            .child(tag(if dry_ask { "Dry run" } else { "Real run" }))
            .child(div().text_size(theme.font_size * 1.08).font_weight(FontWeight::SEMIBOLD).child(title))
            .child(div().text_color(theme.muted_foreground).text_size(theme.font_size * 0.92).child(format!("{name} asks before it writes on {connection}")));
        let mut rows: Vec<AnyElement> = vec![row("Why", div().child(a.reason.clone()).into_any_element())];
        rows.push(row("Statement", div().font_family(mono.clone()).text_color(theme.foreground).child(a.sql.clone()).into_any_element()));
        match &a.kind {
            ApprovalKind::DryRun => rows.push(
                div()
                    .text_color(theme.muted_foreground)
                    .child(format!("Jnana runs it inside a transaction and rolls it back. Nothing changes in {connection}."))
                    .into_any_element(),
            ),
            ApprovalKind::Real { commits } => {
                if let Some(dry) = self.collab.last_dry.as_ref() {
                    let v = match dry {
                        DryRun::RolledBack(lines) => {
                            let said = if lines.is_empty() { "It ran".to_string() } else { lines.iter().take(2).cloned().collect::<Vec<_>>().join(" · ") };
                            format!("{said} · rolled back, nothing changed")
                        }
                        DryRun::Failed(m) => format!("It failed: {m}. Running it would likely fail too."),
                        DryRun::NotPossible(why) => format!("None: {why}. Read it before you run it."),
                    };
                    let failed = matches!(dry, DryRun::Failed(_));
                    rows.push(row("Dry run", div().when(failed, |d| d.text_color(theme.danger)).child(v).into_any_element()));
                }
                if *commits && production {
                    rows.push(row("Commits", div().text_color(theme.foreground).child("Yes: it runs and commits in one step. No Commit bar after.").into_any_element()));
                }
            }
        }
        if let Some(typed) = a.typed.clone() {
            rows.push(row("Type", div().w(rems(16.)).child(Input::new(&typed).small()).into_any_element()));
        }
        let body = v_flex().gap(rems(0.375)).px(rems(0.875)).pb(rems(0.625)).children(rows);
        let ok = self.can_run_approved(cx);
        let footer = h_flex()
            .gap_2()
            .items_center()
            .px(rems(0.875))
            .py(rems(0.5))
            .border_t_1()
            .border_color(tone.opacity(0.3))
            .when(dry_ask, |d| d.border_dashed())
            .text_size(theme.font_size * 0.92)
            .text_color(theme.muted_foreground)
            .child(div().flex_1().min_w_0().child(format!("{name} waits for your answer. Esc is Don't run.")))
            .when_some(a.step, |d, step| {
                d.child(
                    Button::new("approval-step")
                        .outline()
                        .small()
                        .label(format!("Step {step}"))
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(crate::TerminalEvent::ShowStep(step)))),
                )
            })
            .child(Button::new("approval-decline").outline().small().label("Don't run").on_click(cx.listener(|this, _, _, cx| this.answer_approval(false, cx))))
            // Off Production: Always allow changes this connection's access.
            .when(!production && !dry_ask, |d| {
                d.child(
                    Button::new("approval-always")
                        .outline()
                        .small()
                        .label("Always allow")
                        .tooltip(format!("Run it, and let {name} write on {connection} from now on (each write still dry-runs first). Change it in Preferences › Agents."))
                        .on_click(cx.listener(|this, _, _, cx| this.answer_always(cx))),
                )
            })
            .child({
                let b = Button::new("approval-run").small().label(button).disabled(!ok);
                let b = if production && !dry_ask { b.danger() } else { b.primary() };
                b.on_click(cx.listener(|this, _, _, cx| this.answer_approval(true, cx)))
            });
        Some(
            h_flex()
                .id("terminal-approval")
                // A click in the card stays in it (the transcript's click
                // focuses the prompt).
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .items_start()
                .gap_2()
                .px_4()
                .pt_1()
                .child(super::view::gutter_cell(line_h))
                .child(
                    v_flex()
                        .max_w(rems(48.))
                        .flex_1()
                        .min_w_0()
                        .font_family(theme.font_family.clone())
                        .text_size(theme.font_size)
                        .rounded(theme.radius_lg)
                        .border_1()
                        .border_color(tone.opacity(0.55))
                        .when(dry_ask, |d| d.border_dashed())
                        .bg(tone.opacity(0.06))
                        .overflow_hidden()
                        .child(header)
                        .child(body)
                        .child(footer),
                )
                .into_any_element(),
        )
    }

    /// The dry run's outcome, for the real run's card.
    pub fn set_last_dry_run(&mut self, dry: Option<DryRun>) {
        self.collab.last_dry = dry;
    }
}

#[cfg(test)]
mod tests {
    use super::engine_name;
    use jnana_db::Engine;

    #[test]
    fn engine_names() {
        assert_eq!(engine_name(Engine::MySql), "MySQL");
    }
}
