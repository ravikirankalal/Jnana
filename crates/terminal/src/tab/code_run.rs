//! An agent's code run in the terminal (phase 17, part 17d). The app tags
//! the steps a run makes here; each step's block says so at the end of its
//! agent line ("· code run c4, step 6", decision 16). When the run ends
//! early (Stop code run, the agent left, a limit, the connection released),
//! the app calls [`TerminalTab::end_code_run`]: the statement the run is
//! running is cancelled ("Cancelled. · code run stopped", decision 19), and
//! whatever of the run waits for the user here closes, "Cancelled: the
//! agent's code run ended". Nothing else is touched: an open transaction
//! stays open for the user's Commit or Roll back (ending a run never
//! commits or rolls back), and what the user typed stays theirs.

use gpui_kit::{Context, Window};
use jnana_db::CancelledBy;

use super::approval::{AnswerLine, now};
use super::{ConfirmAnswer, ConfirmBy, TerminalTab};
use crate::block::{CodeRunStep, Line, LineKind, Mark};

/// The last line of a statement a run's end cancelled (decision 19).
pub const CODE_RUN_STOPPED: &str = "Cancelled. · code run stopped";
pub(super) const STOPPED_LINE: &str = CODE_RUN_STOPPED;
/// Why a waiting card or handed-over statement of the run closed.
pub const CODE_RUN_ENDED: &str = "Cancelled: the agent's code run ended";
const ENDED_WHY: &str = "the agent's code run ended";
/// The line under a block whose gate question the run's end left.
const QUESTION_LEFT: &str = "Not run · the agent's code run ended";

/// What [`TerminalTab::end_code_run`] ended in this terminal, for the
/// app's answer to the agent and Activity: each is something that did not
/// run (or stopped running), never something that ran.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CodeRunEnded {
    /// The block whose running statement was cancelled. Its cancel is
    /// asked of the server; the block ends Cancelled when the server
    /// answers (at once when nothing reached it).
    pub cancelled: Option<u64>,
    /// The write card (Allow / Don't run, Run it with the typed name, Run
    /// anyway) that waited for the user: closed, not run.
    pub card: Option<String>,
    /// The statement handed over with `ask_to_run`, still in the prompt:
    /// withdrawn, not run.
    pub ask: Option<String>,
    /// Jnana's question ("Run anyway, or Esc") on the run's block: left,
    /// its statement and those after it not run.
    pub question: Option<(u64, Vec<String>)>,
}

impl CodeRunEnded {
    /// Whether the run's end found anything of it here.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// Whether `tag` is a step of run `run`.
fn of_run(tag: Option<&CodeRunStep>, run: &str) -> bool {
    tag.is_some_and(|t| t.run == run)
}

impl super::collab::Collab {
    /// Whether the waiting card and the handed-over statement belong to
    /// run `run`.
    pub(crate) fn code_run_waits(&self, run: &str) -> (bool, bool) {
        (of_run(self.approval.as_ref().and_then(|a| a.code_run.as_ref()), run), of_run(self.ask.as_ref().and_then(|a| a.code_run.as_ref()), run))
    }
}

impl TerminalTab {
    /// The code-run step the agent's calls here belong to from now on
    /// (`None`: not a code run). Its blocks, its `ask_to_run` and its cards
    /// carry it until the app sets the next step or clears it. Set it
    /// before each step's call; clear it when the run ends.
    pub fn set_code_run_step(&mut self, step: Option<CodeRunStep>) {
        if step.is_none() {
            self.set_code_step_ref(None);
        }
        self.collab.code_run = step;
    }

    /// The step's full reference (run, step, code hash, saved code) for the
    /// Activity and history rows of the agent's runs here (17f). Set it
    /// with [`Self::set_code_run_step`]; clearing the step clears it too.
    pub fn set_code_step_ref(&mut self, step: Option<jnana_db::CodeStepRef>) {
        // A statement still running keeps its step on the session: its
        // history row is written when it ends, and a run's Stop clears the
        // tag first (live QA, Phase 17: the cancelled statement's row had
        // no code_run). The next statement sets the session's step anew.
        if step.is_none()
            && self.running.is_none()
            && let Some(session) = self.session()
        {
            session.set_code_step(None);
        }
        self.collab.code_step_ref = step;
    }

    /// The code-run step set now.
    pub fn code_run_step(&self) -> Option<&CodeRunStep> {
        self.collab.code_run.as_ref()
    }

    /// A note line of the agent's in this terminal, not a run (e.g. a
    /// saved-code step: "Saved code 'Table sizes' for reuse"): drawn as the
    /// agent line, with its name, the page's `step` (or the run's tag) and
    /// `text`, and saved with the blocks. `None` when this is not an
    /// agent's terminal; else the note's block id.
    pub fn push_agent_note(&mut self, text: &str, step: Option<u32>, code_run: Option<CodeRunStep>, cx: &mut Context<Self>) -> Option<u64> {
        let agent = self.agent.as_ref()?;
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        let name = agent.name.to_string();
        let display = self.agent_display_name().filter(|d| *d != name);
        let id = self.next_block;
        self.next_block += 1;
        let mut b = crate::Block::new(id, String::new(), String::new());
        b.agent_note = true;
        b.mark = Mark::Ok;
        b.run_by = crate::RunBy::Agent;
        b.finished = Some(chrono::Local::now());
        b.agent = Some(crate::BlockAgent {
            name,
            reason: text.to_string(),
            step,
            from_history: false,
            dry_run: false,
            approved: None,
            added: Vec::new(),
            always_allowed: None,
            sent_by: None,
            code_run,
            display,
            autocommit: None,
        });
        self.blocks.push(b);
        self.follow(cx);
        self.save(cx);
        cx.notify();
        Some(id)
    }

    /// The code-run step block `id` was, when it was one.
    pub fn block_code_run(&self, id: u64) -> Option<&CodeRunStep> {
        self.block_by_id(id)?.agent.as_ref()?.code_run.as_ref()
    }

    /// Run `run` ended before its code did (Stop code run, the agent left,
    /// a limit, the connection released). In this terminal: its running
    /// statement is cancelled and its block reads "Cancelled. · code run
    /// stopped"; the rest of a split input does not run; its waiting card
    /// and its handed-over statement close with "Cancelled: the agent's code
    /// run ended"; a gate question on its block is left. Says what it ended
    /// (empty when nothing of the run was here). Never commits, rolls back
    /// or touches the user's own runs.
    /// `by` is who ended it, for the cancelled statement's Activity row:
    /// the user (Stop code run, a release), the agent (by its registered
    /// name) or Jnana (quitting, a time, step or memory limit).
    pub fn end_code_run_by(&mut self, run: &str, by: CancelledBy, window: &mut Window, cx: &mut Context<Self>) -> CodeRunEnded {
        self.end_code_run_as(run, Some(by), window, cx)
    }

    /// [`Self::end_code_run_by`] naming the agent working here (by its
    /// registered name; no one when it registered none), for the tests:
    /// the app always says who ended the run.
    #[cfg(test)]
    pub(crate) fn end_code_run(&mut self, run: &str, window: &mut Window, cx: &mut Context<Self>) -> CodeRunEnded {
        let by = self.agent_canceller();
        self.end_code_run_as(run, by, window, cx)
    }

    fn end_code_run_as(&mut self, run: &str, by: Option<CancelledBy>, window: &mut Window, cx: &mut Context<Self>) -> CodeRunEnded {
        let mut ended = CodeRunEnded::default();
        if of_run(self.collab.code_run.as_ref(), run) {
            self.set_code_run_step(None);
        }
        // The statement it runs now.
        if let Some(id) = self.running.as_ref().map(|r| r.block)
            && of_run(self.block_code_run(id), run)
        {
            self.collab.code_run_stopped = Some(id);
            ended.cancelled = Some(id);
            // Who ended its code run stopped this statement.
            self.cancel_with(by, cx);
            // Still running: the server answers the cancel, and the block
            // ends with the line then.
        }
        let (card, ask) = self.collab.code_run_waits(run);
        if card {
            ended.card = self.collab.approval.as_ref().map(|a| a.sql.clone());
            self.withdraw_approval_because(ENDED_WHY, cx);
        }
        // Live QA D7: a write of the run held by your open transaction (no
        // card yet) is withdrawn too: the Commit bar's waiting line goes,
        // and it never gets a card once you commit.
        if of_run(self.collab.held_write_run.as_ref(), run)
            && let Some(sql) = self.withdraw_held_write(ENDED_WHY, cx)
        {
            ended.card = ended.card.or(Some(sql));
        }
        if ask && let Some(a) = self.collab.ask.take() {
            // Withdrawn, not declined: the user never answered it. The
            // prompt is cleared only if it still holds what was handed over.
            if super::collab::one_line(&self.input(cx)) == super::collab::one_line(&a.sql) {
                self.set_input("", window, cx);
            }
            self.add_answer(AnswerLine { text: format!("Not run. {CODE_RUN_ENDED} · {}", now()), declined: true });
            ended.ask = Some(a.asked);
        }
        // Jnana's question on one of its blocks ("Run anyway, or Esc").
        if let Some(block) = self.confirm.as_ref().map(|c| c.block)
            && of_run(self.block_code_run(block), run)
            && let Some(c) = self.confirm.take()
        {
            self.last_confirm = Some((c.block, ConfirmAnswer::Esc, ConfirmBy::Agent));
            let mut not_run = c.not_run.clone();
            not_run.extend(self.rest.drain(..).map(|p| p.input));
            if let Some(b) = self.block_mut(c.block) {
                b.lines.retain(|l| !(l.kind == LineKind::Muted && l.text == super::RUN_ANYWAY_HINT));
                b.lines.push(Line::muted(QUESTION_LEFT));
                if b.mark == Mark::Running {
                    b.mark = Mark::Refused;
                }
            }
            ended.question = Some((c.block, not_run));
        }
        if !ended.is_empty() {
            self.save(cx);
            cx.notify();
        }
        ended
    }
}

#[cfg(test)]
mod tests {
    use super::{CODE_RUN_ENDED, CODE_RUN_STOPPED, CodeRunEnded, of_run};
    use crate::block::CodeRunStep;
    use crate::tab::collab::{Ask, Collab};

    #[test]
    fn the_lines_say_what_the_owner_decided() {
        assert_eq!(CODE_RUN_STOPPED, "Cancelled. · code run stopped");
        assert_eq!(CODE_RUN_ENDED, "Cancelled: the agent's code run ended");
        assert!(CodeRunEnded::default().is_empty());
        assert!(!CodeRunEnded { cancelled: Some(3), ..Default::default() }.is_empty());
    }

    #[test]
    fn only_the_run_s_own_waits_close() {
        let tag = CodeRunStep::new("c4", 2);
        assert!(of_run(Some(&tag), "c4"));
        assert!(!of_run(Some(&tag), "c5"), "another run's step stays");
        assert!(!of_run(None, "c4"), "a call outside any run stays");

        let mut c = Collab::default();
        assert_eq!(c.code_run_waits("c4"), (false, false));
        c.ask = Some(Ask { sql: "SELECT 1".into(), asked: "SELECT 1".into(), name: String::new(), reason: "r".into(), step: Some(9), code_run: Some(tag), guest: None });
        assert_eq!(c.code_run_waits("c4"), (false, true));
        assert_eq!(c.code_run_waits("c3"), (false, false));
        c.ask.as_mut().unwrap().code_run = None;
        assert_eq!(c.code_run_waits("c4"), (false, false), "an ask the agent made outside the run is not the run's");
    }
}
