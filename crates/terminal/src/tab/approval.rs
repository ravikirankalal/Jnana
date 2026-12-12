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
    /// It ran and was rolled back: what it would change.
    RolledBack(crate::WriteReport),
    Failed(String),
    /// Not possible: why.
    NotPossible(String),
}

/// The user's answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalAnswer {
    Run,
    /// Run it, and from now on let the agent run this kind (its edits,
    /// deletes or schema changes) on this connection without asking (off
    /// Production only; the app stores it).
    RunAlways(jnana_db::AllowKind),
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

impl DryRun {
    /// "after a dry run that changed 3 rows", for the answer line.
    fn after(&self) -> Option<String> {
        match self {
            DryRun::RolledBack(r) => r.rows.map(|n| format!("after a dry run that changed {}", crate::write_report::rows_word(n))),
            DryRun::Failed(_) => Some("after a dry run that failed".into()),
            DryRun::NotPossible(_) => Some("with no dry run".into()),
        }
    }
}

/// A waiting write, for the Agent page (phase 10): its step, the
/// statement, which run it asks about, whether Run it needs the name typed
/// (then it is answered in the terminal), and what its dry run showed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalSummary {
    pub step: Option<u32>,
    pub sql: String,
    pub kind: ApprovalKind,
    pub needs_name: bool,
    /// "Dry run: would update 3 rows. Waits for your OK."
    pub line: String,
    /// The gate's own question, when the card shows it (then the card's
    /// run button answers it too).
    pub question: Option<ApprovalQuestion>,
    /// The kind the card's Always allow offers (enabled), `None` when it
    /// offers none (on Production it shows disabled: `needs_name`).
    pub offers_always: Option<jnana_db::AllowKind>,
}

/// The gate's question for a write (e.g. a DELETE with no WHERE), shown on
/// the real-run card: `title` replaces the card's title, `description`
/// shows as a row, `ok` labels the run button ("Run anyway").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalQuestion {
    pub title: String,
    pub description: String,
    pub ok: String,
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
    pub question: Option<ApprovalQuestion>,
    /// The connection is Production (known when the card was asked).
    pub production: bool,
    /// The code-run step that asked (17d): the run's end closes the card.
    pub code_run: Option<crate::block::CodeRunStep>,
}

/// The card's title and run button: the gate's question and its OK label
/// when one is shown on a real-run card, else the card's own.
fn title_and_button(kind: ApprovalKind, production: bool, question: Option<&ApprovalQuestion>) -> (String, String) {
    match (kind, production, question) {
        (ApprovalKind::DryRun, _, _) => ("Try it first?".into(), "Dry run".into()),
        (ApprovalKind::Real { .. }, _, Some(q)) => (q.title.clone(), q.ok.clone()),
        (ApprovalKind::Real { commits: true }, true, None) => ("Run it for real on Production?".into(), "Run and commit".into()),
        (ApprovalKind::Real { .. }, true, None) => ("Run it for real on Production?".into(), "Run it".into()),
        // Off Production, the agent's card says Allow (canvas v11).
        (ApprovalKind::Real { .. }, false, None) => ("Run this write for real?".into(), "Allow".into()),
    }
}

/// The answer line's first part for a run (`run`) or Don't run.
fn answer_text(run: bool, kind: ApprovalKind, confirm_name: Option<&str>, question: Option<&ApprovalQuestion>) -> String {
    let (_, button) = title_and_button(kind, confirm_name.is_some(), question);
    match (run, kind, confirm_name) {
        (false, _, _) => "Not run. You chose Don't run".to_string(),
        (true, ApprovalKind::DryRun, _) => "Dry run · you clicked Dry run".to_string(),
        (true, ApprovalKind::Real { .. }, Some(name)) => format!("{button} · you typed {name}"),
        (true, ApprovalKind::Real { .. }, None) => format!("You chose {button}"),
    }
}

/// "17:21", for answer lines.
pub(super) fn now() -> String {
    chrono::Local::now().format("%H:%M").to_string()
}

/// A failed block's message for the agent: the database's own error line
/// ("ORA-03405: …"), not SQL*Plus's "ERROR at line 1:" header, the echoed
/// statement or its `*` marker. Among `lines` (the block's error lines),
/// the first with an error code (`ORA-`, `PLS-`, `SP2-`, …), else the first
/// that isn't a header, a marker or blank.
pub(crate) fn failure_line<'a>(lines: impl Iterator<Item = &'a str>) -> Option<String> {
    fn header(t: &str) -> bool {
        t.strip_prefix("ERROR at line ").and_then(|r| r.strip_suffix(':')).is_some_and(|n| n.trim().chars().all(|c| c.is_ascii_digit()))
    }
    fn coded(t: &str) -> bool {
        let Some((code, _)) = t.split_once(':') else { return false };
        let Some((prefix, digits)) = code.split_once('-') else { return false };
        (2..=4).contains(&prefix.len()) && prefix.chars().all(|c| c.is_ascii_uppercase()) && !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
    }
    let kept: Vec<&str> = lines.map(str::trim).filter(|t| !t.is_empty() && !header(t) && !t.chars().all(|c| c == '*' || c.is_whitespace())).collect();
    kept.iter().find(|t| coded(t)).or(kept.first()).map(|t| t.to_string())
}

/// The answer line of an approval withdrawn because `why`, at `time`.
fn cancelled_line(why: &str, time: &str) -> String {
    let why = why.trim().trim_end_matches('.');
    format!("Not run. Cancelled: {why} · {time}")
}

/// What [`TerminalTab::dry_run_outcome`] says of a dry run still running
/// when the agent's wait ended.
pub const DRY_RUN_RUNNING: &str = "The dry run is still running, so nothing was run for real yet; wait for it, or stop it.";

/// The statements `sql` has on `engine`; a last statement without its
/// terminator counts (the caller passes the agent's SQL with its final `;`
/// trimmed). A PL/SQL block ends at its `/`.
pub(crate) fn statement_count(sql: &str, engine: Engine) -> usize {
    let mut console = jnana_db::console::Console::new(engine);
    // SQL*Plus keeps an unterminated last statement in its buffer, even in
    // a script: a `/` line runs it (a SQL statement or a PL/SQL block).
    let ended = if engine == Engine::Oracle && console.completeness(sql) == jnana_db::console::Completeness::NeedMore {
        format!("{sql}\n/")
    } else {
        sql.to_string()
    };
    console.parse_script(&ended).iter().filter(|s| matches!(s, Step::Sql { .. })).count()
}

/// Why dry-run block `b` of the agent's `sql` proves nothing, when it ran
/// fewer of the agent's statements than `sql` has (the lines Jnana added
/// don't count), or `sql` has none.
pub(crate) fn dry_run_short(sql: &str, engine: Engine, b: &crate::Block) -> Option<String> {
    let norm = |s: &str| s.trim().trim_end_matches(';').trim().to_ascii_lowercase();
    let added: Vec<String> = b.agent.as_ref().map(|a| a.added.iter().map(|s| norm(s)).collect()).unwrap_or_default();
    let ran = b.statements.iter().filter(|s| !added.contains(&norm(s))).count();
    let expected = statement_count(sql, engine);
    if expected == 0 {
        Some("The dry run found no complete statement to run, so it shows nothing.".into())
    } else if ran < expected {
        Some(format!(
            "The dry run ran {ran} of the {expected} statement{} in the input, so it shows nothing; check how the input ends (a PL/SQL block ends with a line holding only /).",
            if expected == 1 { "" } else { "s" }
        ))
    } else {
        None
    }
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
    pub fn check_writes(&self, text: &str, _cx: &App) -> WriteCheck {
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
        // Inside an open transaction the dry run is wrapped in a savepoint
        // (14e), so an open transaction is no reason to skip it.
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
        // Shown whole: the card asks about it now.
        self.collab.line = Some(AgentLine::new(text.trim_end().to_string(), None));
        self.collab.approval = Some(Approval { reason: reason.trim().to_string(), sql: text.trim_end().to_string(), step, kind, confirm_name, typed, question: None, production: self.is_production(cx), code_run: self.collab.code_run.clone() });
        self.collab.approval_answer = None;
        self.follow(cx);
        cx.notify();
        Ok(())
    }

    /// Shows the gate's own question on the waiting real-run card (call it
    /// right after `ask_approval`): its title, its description as a row,
    /// and its OK label on the run button, so the card's run answers it.
    /// Refused when no card waits, or on the dry-run question (the gate
    /// asks about the real run).
    pub fn set_approval_question(&mut self, question: ApprovalQuestion, cx: &mut Context<Self>) -> Result<(), String> {
        let Some(a) = self.collab.approval.as_mut() else { return Err("no write waits for the user's OK".into()) };
        if matches!(a.kind, ApprovalKind::DryRun) {
            return Err("the dry-run card doesn't take the gate's question; ask it on the real run".into());
        }
        a.question = Some(question);
        cx.notify();
        Ok(())
    }

    /// Whether block `id` (a dry run) still runs: the agent's wait ended
    /// first, so the answer is `running` (with stop), not a failure.
    pub fn dry_run_running(&self, id: u64) -> bool {
        self.blocks.iter().any(|b| b.id == id && b.mark == crate::Mark::Running)
    }

    /// How the dry run in block `id` of the agent's `sql` went.
    pub fn dry_run_outcome(&self, id: u64, sql: &str) -> DryRun {
        let Some(b) = self.blocks.iter().find(|b| b.id == id) else { return DryRun::Failed("The dry run didn't finish.".into()) };
        match b.mark {
            // A dry run that ran fewer of the agent's statements than its
            // input has (a PL/SQL block cut off by a wrong terminator ran
            // nothing) showed nothing: never an OK for the real run.
            crate::Mark::Ok if let Some(why) = dry_run_short(sql, self.engine(), b) => DryRun::Failed(why),
            crate::Mark::Ok => DryRun::RolledBack(crate::WriteReport::of_block(b, sql, self.engine())),
            // The wait ended first: the dry run goes on (never an OK, and
            // not "It failed."). The caller answers it as running.
            crate::Mark::Running => DryRun::Failed(DRY_RUN_RUNNING.into()),
            _ => DryRun::Failed(
                failure_line(b.lines.iter().filter(|l| matches!(l.kind, crate::LineKind::Error | crate::LineKind::Refused)).map(|l| l.text.as_str()))
                    .unwrap_or_else(|| "It failed.".into()),
            ),
        }
    }

    /// The answer to the last approval, once given.
    pub fn approval_answer(&self) -> Option<ApprovalAnswer> {
        self.collab.approval_answer
    }

    /// The waiting write, for the Agent page.
    pub fn approval_summary(&self) -> Option<ApprovalSummary> {
        let a = self.collab.approval.as_ref()?;
        let line = match (&a.kind, self.collab.last_dry.as_ref()) {
            (ApprovalKind::DryRun, _) => "Runs in a transaction, then rolls back.".to_string(),
            (_, Some(DryRun::RolledBack(r))) => match r.rows {
                Some(n) => format!("Dry run: {}. Waits for your OK.", crate::write_report::rows_word(n)),
                None => "Dry run done. Waits for your OK.".to_string(),
            },
            (_, Some(DryRun::Failed(_))) => "Its dry run failed. Waits for your answer.".to_string(),
            _ => "No dry run. Waits for your OK.".to_string(),
        };
        Some(ApprovalSummary { step: a.step, sql: a.sql.clone(), kind: a.kind, needs_name: a.confirm_name.is_some(), line, question: a.question.clone(), offers_always: match self.always_offer_for(a) {
            super::allow::AlwaysOffer::Offer(kind) => Some(kind),
            _ => None,
        } })
    }

    /// Whether an approval waits.
    pub fn awaits_approval(&self) -> bool {
        self.collab.approval.is_some()
    }

    /// The agent stopped waiting (no answer in time): the card goes, and
    /// nothing runs.
    pub fn withdraw_approval(&mut self, cx: &mut Context<Self>) {
        self.withdraw_with(format!("Not run. No answer in 10 minutes · {}", now()), cx);
    }

    /// The approval is withdrawn for another reason than the wait (the
    /// agent cancelled it, its session ended): "Not run. Cancelled: {why} ·
    /// 17:21" in the terminal.
    pub fn withdraw_approval_because(&mut self, why: &str, cx: &mut Context<Self>) {
        self.withdraw_with(cancelled_line(why, &now()), cx);
    }

    fn withdraw_with(&mut self, text: String, cx: &mut Context<Self>) {
        if self.collab.approval.take().is_some() {
            self.collab.line = None;
            self.add_answer(AnswerLine { text, declined: true });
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

    pub(super) fn add_answer(&mut self, line: AnswerLine) {
        // An earlier answer whose run never came stays where it was given.
        let after = self.blocks.last().map(|b| b.id);
        if let Some(waiting) = self.collab.pending_answer.take() {
            self.collab.answers.push((after, waiting));
        }
        self.collab.answers.push((after, line));
    }

    /// An answer that lets the agent's statement run (QA pass 2): drawn
    /// under the block it answers, once that block exists
    /// ([`Self::place_pending_answer`]).
    fn add_answer_for_run(&mut self, line: AnswerLine) {
        if let Some(waiting) = self.collab.pending_answer.take() {
            let after = self.blocks.last().map(|b| b.id);
            self.collab.answers.push((after, waiting));
        }
        self.collab.pending_answer = Some(line);
    }

    /// The agent's block `id` starts: the answer that let it run goes
    /// under it.
    pub(super) fn place_pending_answer(&mut self, id: u64) {
        if let Some(line) = self.collab.pending_answer.take() {
            self.collab.answers.push((Some(id), line));
        }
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
        let always = match self.collab.approval.as_ref().map(|a| self.always_offer_for(a)) {
            Some(super::allow::AlwaysOffer::Offer(kind)) if always => Some(kind),
            _ => None,
        };
        let Some(a) = self.collab.approval.take() else { return };
        self.collab.approved_code_run = a.code_run.clone().filter(|_| run).map(|r| (a.step, r));
        self.collab.approval_answer = Some(match (run, always) {
            (false, _) => ApprovalAnswer::DontRun,
            (true, Some(kind)) => ApprovalAnswer::RunAlways(kind),
            (true, None) => ApprovalAnswer::Run,
        });
        if let Some(kind) = always {
            let name = self.connection_name(cx);
            let agent = self.agent_name().unwrap_or("The agent").to_string();
            self.add_answer_for_run(AnswerLine { text: format!("{} · {}", super::allow::always_answer(&agent, kind, &name), now()), declined: false });
            self.collab.line = None;
            cx.notify();
            return;
        }
        let after = self.collab.last_dry.as_ref().and_then(DryRun::after).filter(|_| matches!(a.kind, ApprovalKind::Real { .. }));
        let text = answer_text(run, a.kind, a.confirm_name.as_deref(), a.question.as_ref());
        let text = [Some(text), after.filter(|_| run), Some(now())].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        if run {
            self.add_answer_for_run(AnswerLine { text, declined: false });
        } else {
            self.add_answer(AnswerLine { text, declined: true });
        }
        // The agent's line goes; its run (dry or real) draws the block.
        self.collab.line = None;
        cx.notify();
    }

    /// What the card offers as Always allow for approval `a`: the kind its
    /// statement is (one kind only), off Production, never on the dry-run
    /// question or Jnana's question.
    pub(super) fn always_offer_for(&self, a: &Approval) -> super::allow::AlwaysOffer {
        let kind = jnana_db::AllowKind::of_script(&a.sql, self.engine());
        let production = a.confirm_name.is_some() || a.production;
        super::allow::always_offer(production, matches!(a.kind, ApprovalKind::DryRun), self.agent.as_ref().map(|g| g.ask_writes), kind, a.question.is_some())
    }

    /// The user's answers after block `id` (`None`: before the first).
    pub(super) fn render_answers(&self, after: Option<u64>, line_h: Pixels, cx: &Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme();
        self.collab
            .answers
            .iter()
            .filter(|(a, _)| *a == after)
            .map(|(_, l)| {
                let _ = line_h;
                // Phase 18: a quiet meta line in the body's column.
                h_flex()
                    .gap_3()
                    .px_4()
                    .pb_2()
                    .when(!self.narrow(), |d| d.child(super::view::margin_column(theme)))
                    .child(
                        h_flex()
                            .gap_2()
                            .font_family(theme.font_family.clone())
                            .text_size(rems(0.8))
                            .text_color(theme.muted_foreground)
                            .child(div().text_color(if l.declined { theme.muted_foreground } else { theme.success }).child(if l.declined { "⊘" } else { "✓" }))
                            .child(div().text_color(theme.foreground).when(l.declined, |d| d.line_through()).child(l.text.clone())),
                    )
                    .into_any_element()
            })
            .collect()
    }

    /// The card under the agent's line.
    /// The name of the write an approval is about: its dry run's (the
    /// user's, if they renamed it), else the one the agent sent.
    fn approval_name(&self, sql: &str) -> Option<String> {
        let key = crate::tab::sql_key(&crate::names::strip_names(sql));
        self.collab.dry_named.get(&key).map(|n| n.text.clone()).or_else(|| self.collab.mark.names.first().map(|n| crate::names::clean(n))).filter(|n| !n.is_empty())
    }

    pub(super) fn render_approval(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let a = self.collab.approval.as_ref()?;
        let name = self.agent_display_name()?;
        let theme = cx.theme();
        let connection = a.confirm_name.clone().unwrap_or_else(|| self.connection_name(cx));
        let mono = theme.mono_font_family.clone();
        // Phase 18 (8): labels in a 92 px hanging column, Inter 12 muted.
        let label = |text: &'static str| div().w(rems(6.1333)).flex_none().text_size(rems(0.8)).text_color(theme.muted_foreground).child(text);
        let row = |l: &'static str, v: AnyElement| h_flex().items_start().child(label(l)).child(div().flex_1().min_w_0().child(v)).into_any_element();
        let production = a.confirm_name.is_some();
        let dry_ask = matches!(a.kind, ApprovalKind::DryRun);
        // Grey and dashed: a dry run. Red (Production) or ochre, solid:
        // the real run. The card is the popover surface with the tone's
        // hairline (no tinted fill).
        let (tone, ui_tone) = if dry_ask {
            (theme.muted_foreground, jnana_ui::Tone::Muted)
        } else if production {
            (theme.danger, jnana_ui::Tone::Danger)
        } else {
            (theme.warning, jnana_ui::Tone::Warning)
        };
        let line = if dry_ask { theme.border } else { ui_tone.line(cx) };
        let (title, button) = title_and_button(a.kind, production, a.question.as_ref());
        let header = h_flex()
            .gap_2()
            .items_center()
            .px(rems(0.9333))
            .pt(rems(0.6667))
            .pb(rems(0.4))
            .child(if dry_ask {
                super::view::tag("Dry run", tone, None, true, theme)
            } else {
                super::view::tag("Real run", tone, Some(ui_tone.tint(cx)), false, theme)
            })
            .child(div().text_size(rems(0.8667)).font_weight(FontWeight::SEMIBOLD).child(title))
            // The card says the query's name once, beside its question
            // (board TerminalAsk), so you know which write you answer for.
            .children(self.approval_name(&a.sql).map(|n| div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).text_color(theme.foreground).child(n)))
            // The agent's mark is in the margin (it opens AgentDetails).
            .child(div().flex_1())
            .child(div().flex_none().text_color(theme.muted_foreground).text_size(rems(0.8)).child(format!("{name} asks before it writes on {connection}")));
        let mut rows: Vec<AnyElement> = vec![row("Why", div().child(a.reason.clone()).into_any_element())];
        // The gate's question: what the run does that the user is asked
        // about ("The statement has no WHERE clause…").
        if let Some(q) = a.question.as_ref().filter(|q| !q.description.trim().is_empty()) {
            rows.push(row("Check", div().text_color(theme.foreground).child(q.description.clone()).into_any_element()));
        }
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
                    rows.push(row("Dry run", self.render_dry_outcome(dry, cx)));
                    if let DryRun::RolledBack(report) = dry {
                        // The rows sit under the Dry run line that shows them.
                        if self.collab.show_rows
                            && let Some(t) = report.preview.as_ref().filter(|t| !t.rows.is_empty())
                        {
                            rows.push(row("", super::write_rows::render_rows(t, cx)));
                        }
                        if !report.changes.is_empty() {
                            let changes = v_flex().children(report.changes.iter().map(|c| div().font_family(mono.clone()).text_color(theme.foreground).child(c.text())));
                            rows.push(row("Changes", changes.into_any_element()));
                        }
                    }
                }
                rows.push(row("Runs as", div().child(self.runs_as(*commits && production, cx)).into_any_element()));
                if *commits && production {
                    rows.push(row("Commits", div().text_color(theme.foreground).child("Yes: it runs and commits in one step. No Commit bar after.").into_any_element()));
                }
            }
        }
        if let Some(typed) = a.typed.clone() {
            rows.push(row("Type", div().w(rems(16.)).child(Input::new(&typed).small()).into_any_element()));
        }
        let body = v_flex().gap(rems(0.2667)).px(rems(0.9333)).pb(rems(0.5333)).children(rows);
        let ok = self.can_run_approved(cx);
        let offer = self.always_offer_for(a);
        let always_kind = match offer {
            super::allow::AlwaysOffer::Offer(k) => Some((k, false)),
            super::allow::AlwaysOffer::Disabled(k) => Some((k, true)),
            super::allow::AlwaysOffer::Hidden => None,
        };
        // A hairline above the footer buttons.
        let footer = h_flex()
            .gap_2()
            .items_center()
            .mx(rems(0.9333))
            .pt(rems(0.5333))
            .pb(rems(0.6667))
            .border_t_1()
            .border_color(line)
            .when(dry_ask, |d| d.border_dashed())
            .text_size(rems(0.8))
            .text_color(theme.muted_foreground)
            .child(div().flex_1().min_w_0().child(match offer {
                super::allow::AlwaysOffer::Disabled(_) => "Production asks every time, so Always allow is off here. Esc is Don't run.".to_string(),
                _ => format!("{name} waits for your answer. Esc is Don't run."),
            }))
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
            // Always allow <Agent>'s <kind>: a plain outline (the label
            // carries it); on Production shown disabled, with its reason.
            .when_some(always_kind, |d, (kind, off)| {
                let (label, tip) = super::allow::always_copy(&name, kind, &connection, off);
                d.child(
                    Button::new("approval-always")
                        .outline()
                        .small()
                        .label(label)
                        .disabled(off)
                        .tooltip(tip)
                        .on_click(cx.listener(|this, _, _, cx| this.answer_always(cx))),
                )
            })
            .child({
                let b = Button::new("approval-run").small().label(button).disabled(!ok);
                let b = if production && !dry_ask {
                    b.danger()
                } else if a.question.is_some() && !dry_ask {
                    b.warning()
                } else {
                    b.primary()
                };
                b.on_click(cx.listener(|this, _, _, cx| this.answer_approval(true, cx)))
            });
        Some(
            h_flex()
                .id("terminal-approval")
                // A click in the card stays in it (the transcript's click
                // focuses the prompt).
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .items_start()
                .gap_3()
                .px_4()
                .pb_3()
                // The margin: the agent, and that it waits on you.
                .child(self.card_margin("terminal-card-agent", &name, true, cx))
                .child(
                    v_flex()
                        .mt(rems(0.5333))
                        .max_w(rems(50.6667))
                        .flex_1()
                        .min_w_0()
                        .font_family(theme.font_family.clone())
                        .text_size(rems(0.8667))
                        .line_height(rems(1.3333))
                        .rounded(rems(0.5333))
                        .border_1()
                        .border_color(line)
                        .when(dry_ask, |d| d.border_dashed())
                        .bg(theme.popover)
                        .overflow_hidden()
                        .child(header)
                        .child(body)
                        .child(footer),
                )
                .into_any_element(),
        )
    }

    /// The Dry run row: "Would update 3 rows in orders: 88102, 88140,
    /// 88177. Rolled back; nothing changed." and Show the rows.
    fn render_dry_outcome(&self, dry: &DryRun, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        match dry {
            DryRun::RolledBack(report) => {
                let would = report.would().map_or_else(|| "It ran".to_string(), |w| format!("{w}."));
                let can_show = report.preview.as_ref().is_some_and(|t| !t.rows.is_empty());
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(div().text_color(theme.foreground).child(would))
                    .child(div().text_color(theme.muted_foreground).child("Rolled back; nothing changed."))
                    .when(can_show, |d| {
                        let shown = self.collab.show_rows;
                        d.child(
                            Button::new("approval-show-rows")
                                .ghost()
                                .xsmall()
                                .label(if shown { "Hide the rows" } else { "Show the rows" })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.collab.show_rows = !this.collab.show_rows;
                                    cx.notify();
                                })),
                        )
                    })
                    .into_any_element()
            }
            DryRun::Failed(m) => div().text_color(theme.danger).child(format!("It failed: {m}. Running it would likely fail too.")).into_any_element(),
            DryRun::NotPossible(why) => div().child(format!("Not possible: {why}. Read it before you run it.")).into_any_element(),
        }
    }

    /// "jnana on shop-staging, in its own transaction".
    fn runs_as(&self, commits: bool, cx: &App) -> String {
        let user = self.block_at(cx).user;
        let at = format!("{user} on {}", self.connection_name(cx));
        if self.txn(cx).is_some() {
            format!("{at}, inside the open transaction; you commit or roll it back")
        } else if commits {
            format!("{at}, in its own transaction, committed in the same step")
        } else {
            format!("{at}, in its own transaction")
        }
    }

    /// The dry run's outcome, for the real run's card.
    pub fn set_last_dry_run(&mut self, dry: Option<DryRun>) {
        self.collab.last_dry = dry;
        self.collab.show_rows = false;
    }
}

#[cfg(test)]
mod tests {
    use super::{dry_run_short, engine_name, failure_line, statement_count};
    use crate::block::{Block, BlockAgent};
    use jnana_db::Engine;

    fn dry_block(statements: &[&str], added: &[&str]) -> Block {
        let mut b = Block::new(1, "SQL>".into(), String::new());
        b.statements = statements.iter().map(|s| s.to_string()).collect();
        b.agent = Some(BlockAgent {
            name: "Claude Code".into(),
            reason: "r".into(),
            step: None,
            from_history: false,
            dry_run: true,
            approved: None,
            added: added.iter().map(|s| s.to_string()).collect(),
            always_allowed: None,
            sent_by: None,
            confirmed: None,
            code_run: None,
            display: None,
        });
        b
    }

    #[test]
    fn a_single_oracle_write_s_dry_run_counts_its_statement_after_the_run_trims_its_semicolon() {
        // The live sequence: an unterminated SELECT (nothing ran), a PL/SQL
        // dry run that failed (ORA-12899), then a plain INSERT whose dry run
        // worked. The app passes the agent's SQL with its `;` trimmed.
        assert_eq!(statement_count("SELECT id FROM jnana_o", Engine::Oracle), 1);
        let plsql = "BEGIN UPDATE jnana_o SET note = 'way too long for twenty chars' WHERE id = 1; END;\n/";
        assert_eq!(statement_count(plsql, Engine::Oracle), 1);
        let insert = "INSERT INTO jnana_o (id, note) VALUES (3, '')";
        assert_eq!(statement_count(insert, Engine::Oracle), 1, "the trimmed statement still counts");
        let ok = dry_block(&["INSERT INTO jnana_o (id, note) VALUES (3, '')", "ROLLBACK"], &["ROLLBACK;"]);
        assert_eq!(dry_run_short(insert, Engine::Oracle, &ok), None, "a dry run that ran it passes");
        // A PL/SQL block without its `/` line counts as one too.
        assert_eq!(statement_count("BEGIN NULL; END;", Engine::Oracle), 1);
        // Several, the last without `;`.
        assert_eq!(statement_count("INSERT INTO t VALUES (1);\nUPDATE t SET a = 2", Engine::Oracle), 2);
        for engine in [Engine::Postgres, Engine::MySql] {
            assert_eq!(statement_count("UPDATE t SET a = 1 WHERE id = 1", engine), 1, "{engine:?}");
        }
    }

    #[test]
    fn a_plsql_write_whose_dry_run_ran_nothing_is_a_failed_dry_run() {
        let plsql = "BEGIN UPDATE jnana_o SET note = 't' WHERE id = 1; END;\n/";
        assert_eq!(statement_count(plsql, Engine::Oracle), 1, "the block ends at its / line");
        // The broken wrap ("…END;\n/;\nROLLBACK;"): only Jnana's ROLLBACK
        // reached the server, so the UPDATE inside was never tried.
        let nothing = dry_block(&["ROLLBACK"], &["ROLLBACK;"]);
        let why = dry_run_short(plsql, Engine::Oracle, &nothing).expect("never an OK");
        assert!(why.starts_with("The dry run ran 0 of the 1 statement in the input"), "{why}");
        // Wrapped right: the block ran, then the ROLLBACK undid it.
        let ran = dry_block(&["BEGIN UPDATE jnana_o SET note = 't' WHERE id = 1; END;", "ROLLBACK"], &["ROLLBACK;"]);
        assert_eq!(dry_run_short(plsql, Engine::Oracle, &ran), None);
        // Under a savepoint on PostgreSQL, two statements.
        let pg = dry_block(
            &["SAVEPOINT jnana_dry", "UPDATE t SET a = 1 WHERE id = 1", "ROLLBACK TO SAVEPOINT jnana_dry", "RELEASE SAVEPOINT jnana_dry"],
            &["SAVEPOINT jnana_dry;", "ROLLBACK TO SAVEPOINT jnana_dry;", "RELEASE SAVEPOINT jnana_dry;"],
        );
        let two = "UPDATE t SET a = 1 WHERE id = 1; UPDATE t SET a = 2 WHERE id = 2";
        assert!(dry_run_short(two, Engine::Postgres, &pg).is_some_and(|w| w.starts_with("The dry run ran 1 of the 2 statements")));
        assert_eq!(dry_run_short("UPDATE t SET a = 1 WHERE id = 1", Engine::Postgres, &pg), None);
        assert!(dry_run_short("  ", Engine::Postgres, &pg).is_some(), "no statement: no OK");
    }

    #[test]
    fn a_cancelled_approval_says_why_not_the_ten_minutes() {
        assert_eq!(super::cancelled_line("the agent stopped it.", "17:21"), "Not run. Cancelled: the agent stopped it · 17:21");
    }

    #[test]
    fn the_real_run_card_asks_the_gate_s_question_and_its_run_answers_it() {
        use super::{answer_text, title_and_button, ApprovalKind, ApprovalQuestion};
        let q = ApprovalQuestion {
            title: "Run DELETE on every row of jnana_q?".into(),
            description: "The statement has no WHERE clause, so it deletes every row.".into(),
            ok: "Run anyway".into(),
        };
        let real = ApprovalKind::Real { commits: false };
        assert_eq!(title_and_button(real, false, Some(&q)), (q.title.clone(), "Run anyway".to_string()));
        assert_eq!(answer_text(true, real, None, Some(&q)), "You chose Run anyway");
        assert_eq!(answer_text(true, ApprovalKind::Real { commits: true }, Some("prod"), Some(&q)), "Run anyway · you typed prod");
        assert_eq!(answer_text(false, real, None, Some(&q)), "Not run. You chose Don't run");
        // The dry-run question never takes it.
        assert_eq!(title_and_button(ApprovalKind::DryRun, false, Some(&q)).1, "Dry run");
        // Without a question, the card's own words stay.
        // Off Production the agent's card says Allow (canvas v11).
        assert_eq!(title_and_button(real, false, None), ("Run this write for real?".to_string(), "Allow".to_string()));
        assert_eq!(answer_text(true, real, None, None), "You chose Allow");
        assert_eq!(answer_text(true, ApprovalKind::Real { commits: true }, Some("prod"), None), "Run and commit · you typed prod");
        assert_eq!(answer_text(true, real, Some("prod"), None), "Run it · you typed prod");
    }

    #[test]
    fn engine_names() {
        assert_eq!(engine_name(Engine::MySql), "MySQL");
    }

    #[test]
    fn a_failed_dry_run_says_the_database_s_own_error_line() {
        let ora = ["", "ERROR at line 1:", "ORA-03405: End of query reached; no additional text should follow."];
        assert_eq!(failure_line(ora.into_iter()).as_deref(), Some("ORA-03405: End of query reached; no additional text should follow."));
        let marked = ["insert into nope values (1)", "            *", "ERROR at line 1:", "ORA-00942: table or view does not exist"];
        assert_eq!(failure_line(marked.into_iter()).as_deref(), Some("ORA-00942: table or view does not exist"));
        let pg = ["ERROR:  relation \"nope\" does not exist", "LINE 1: insert into nope values (1)"];
        assert_eq!(failure_line(pg.into_iter()).as_deref(), Some("ERROR:  relation \"nope\" does not exist"));
        let my = ["ERROR 1146 (42S02): Table 'shop.nope' doesn't exist"];
        assert_eq!(failure_line(my.into_iter()).as_deref(), Some("ERROR 1146 (42S02): Table 'shop.nope' doesn't exist"));
        assert_eq!(failure_line(["", "ERROR at line 3:"].into_iter()), None, "nothing but the header: the caller says it failed");
    }
}
