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
    DontRun,
}

/// A write waiting for the user's OK.
pub(crate) struct Approval {
    pub reason: String,
    pub step: Option<u32>,
    pub dry: DryRun,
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

    /// Shows the agent's `text` on its line with the approval card under it.
    /// `confirm_name`: Production, where Run it needs the name typed.
    #[allow(clippy::too_many_arguments)]
    pub fn ask_approval(
        &mut self,
        text: &str,
        reason: &str,
        step: Option<u32>,
        dry: DryRun,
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
        self.collab.approval = Some(Approval { reason: reason.trim().to_string(), step, dry, confirm_name, typed });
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

    /// Run it, or Don't run (Esc). Run it on Production needs the name.
    pub fn answer_approval(&mut self, run: bool, cx: &mut Context<Self>) {
        if self.collab.approval.is_none() || (run && !self.can_run_approved(cx)) {
            return;
        }
        self.collab.approval = None;
        self.collab.approval_answer = Some(if run { ApprovalAnswer::Run } else { ApprovalAnswer::DontRun });
        if !run {
            self.collab.line = None;
        }
        cx.notify();
    }

    /// The card under the agent's line.
    pub(super) fn render_approval(&self, line_h: Pixels, cx: &Context<Self>) -> Option<AnyElement> {
        let a = self.collab.approval.as_ref()?;
        let name = self.agent_name()?.to_string();
        let theme = cx.theme();
        let production = a.confirm_name.is_some();
        let tone = if production { theme.danger } else { theme.warning };
        let connection = a.confirm_name.clone().unwrap_or_else(|| self.connection_name(cx));
        let mono = theme.mono_font_family.clone();
        let label = |text: &'static str| div().w(rems(6.)).flex_none().text_color(theme.muted_foreground).child(text);
        let dry = match &a.dry {
            DryRun::RolledBack(lines) => h_flex()
                .gap_2()
                .items_start()
                .child(label("Dry run"))
                .child(
                    v_flex()
                        .min_w_0()
                        .child(
                            h_flex()
                                .gap_1()
                                .child(div().text_color(theme.success).child("✓"))
                                .child(if lines.is_empty() { "It ran and was rolled back.".to_string() } else { "It ran:".into() }),
                        )
                        .children(lines.iter().take(4).map(|l| div().font_family(mono.clone()).child(l.clone())))
                        .child(div().text_color(theme.muted_foreground).child("Rolled back; nothing changed. The dry run is the block above.")),
                ),
            DryRun::Failed(message) => h_flex()
                .gap_2()
                .items_start()
                .child(label("Dry run"))
                .child(v_flex().min_w_0().child(div().text_color(theme.danger).child(message.clone())).child(
                    div().text_color(theme.muted_foreground).child("It failed and was rolled back; running it would likely fail too."),
                )),
            DryRun::NotPossible(why) => h_flex()
                .gap_2()
                .items_start()
                .child(label("Dry run"))
                .child(div().min_w_0().child(format!("No dry run: {why}. Read it before you run it."))),
        };
        let typed = a.typed.clone().map(|typed| {
            h_flex().gap_2().items_center().child(label("Production")).child(div().w(rems(16.)).child(Input::new(&typed).small()))
        });
        let ok = self.can_run_approved(cx);
        let header = h_flex()
            .gap_2()
            .items_baseline()
            .px(rems(0.875))
            .pt(rems(0.625))
            .pb(rems(0.5))
            .child(div().text_size(theme.font_size * 1.08).font_weight(FontWeight::SEMIBOLD).child("Run this write?"))
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .text_size(theme.font_size * 0.92)
                    .child(format!("{name} asks before it writes on {connection}")),
            );
        let body = v_flex()
            .gap(rems(0.375))
            .px(rems(0.875))
            .pb(rems(0.625))
            .child(h_flex().gap_2().items_start().child(label("Why")).child(div().min_w_0().child(a.reason.clone())))
            .child(dry)
            .children(typed);
        let footer = h_flex()
            .gap_2()
            .items_center()
            .px(rems(0.875))
            .py(rems(0.5))
            .border_t_1()
            .border_color(tone.opacity(0.3))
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
            .child({
                let b = Button::new("approval-run").small().label("Run it").disabled(!ok);
                let b = if production { b.danger() } else { b.primary() };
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
                        .border_color(tone.opacity(0.45))
                        .bg(tone.opacity(0.06))
                        .overflow_hidden()
                        .child(header)
                        .child(body)
                        .child(footer),
                )
                .into_any_element(),
        )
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
