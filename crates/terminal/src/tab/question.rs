//! The agent's question to the user, in the terminal it works in (phase 9
//! decision 9, board "Agent asks you a question"): the question, its
//! options, Something else, Skip and Answer. The view draws it; the agents'
//! `ask_user` tool asks and reads the answer.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{AppContext as _, Context, Entity, Subscription, Window};

use super::TerminalTab;

/// One choice the agent offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionOption {
    pub label: String,
    /// A short line on what choosing it means.
    pub detail: Option<String>,
}

/// What the user did with the question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuestionAnswer {
    Answered(String),
    Skipped,
}

/// The question waiting for the user.
pub(crate) struct Pending {
    pub text: String,
    pub options: Vec<QuestionOption>,
    pub step: Option<u32>,
    /// The chosen option; `options.len()` is Something else.
    pub chosen: usize,
    /// Something else, when the agent allows it.
    pub other: Option<Entity<InputState>>,
    _other_events: Option<Subscription>,
}

impl Pending {
    pub fn other_chosen(&self) -> bool {
        self.chosen >= self.options.len()
    }
}

/// Two question texts are the same question when they match word for word,
/// spacing aside.
pub(crate) fn same_question(a: &str, b: &str) -> bool {
    super::collab::one_line(a) == super::collab::one_line(b)
}

impl super::collab::Collab {
    /// See [`TerminalTab::question_open_for`].
    pub(crate) fn question_open_for(&self, text: &str) -> Option<Option<u32>> {
        if let Some(q) = self.question.as_ref() {
            return same_question(&q.text, text).then_some(q.step);
        }
        match (&self.answered, &self.answered_for) {
            (Some(_), Some((asked, step))) if same_question(asked, text) => Some(*step),
            _ => None,
        }
    }

    /// See [`TerminalTab::take_question_answer`].
    pub(crate) fn take_answer(&mut self) -> Option<QuestionAnswer> {
        self.answered_for = None;
        self.answered.take()
    }
}

impl TerminalTab {
    /// The text of the agent's question shown above the prompt and still
    /// waiting for the user's answer (Release names it as cancelled).
    pub fn open_question(&self) -> Option<&str> {
        self.collab.question.as_ref().map(|q| q.text.as_str())
    }

    /// The step of question `text` when it is still the agent's to collect:
    /// waiting for the user, or answered after the agent stopped waiting.
    /// Asking it again then waits on (or returns) that one.
    pub fn question_open_for(&self, text: &str) -> Option<Option<u32>> {
        self.collab.question_open_for(text)
    }

    /// Shows the agent's question above the prompt. One at a time: a new
    /// question replaces one the user hasn't answered (the agent stopped
    /// waiting for it); returns that one's step.
    pub fn ask_question(
        &mut self,
        text: &str,
        options: Vec<QuestionOption>,
        allow_other: bool,
        step: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<u32>, String> {
        if self.agent.is_none() {
            return Err("not an agent's terminal".into());
        }
        if options.is_empty() && !allow_other {
            return Err("give \"options\", or allow_other, so the user can answer".into());
        }
        let replaced = self.collab.question.take().and_then(|q| q.step);
        let other = (allow_other || options.is_empty()).then(|| cx.new(|cx| InputState::new(window, cx).placeholder("Something else")));
        let events = other.as_ref().map(|input| {
            cx.subscribe_in(input, window, |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Focus | InputEvent::Change => this.choose_other(cx),
                InputEvent::PressEnter { .. } => this.answer_question(false, window, cx),
                InputEvent::Blur => {}
            })
        });
        self.collab.answered = None;
        self.collab.answered_for = None;
        self.collab.question = Some(Pending {
            text: text.trim().to_string(),
            chosen: 0,
            options,
            step,
            other,
            _other_events: events,
        });
        self.scroll.scroll_to_bottom();
        cx.notify();
        Ok(replaced)
    }

    /// Takes the user's answer for the agent: once taken, asking the same
    /// question again asks anew.
    pub fn take_question_answer(&mut self) -> Option<QuestionAnswer> {
        self.collab.take_answer()
    }

    pub(crate) fn pending_question(&self) -> Option<&Pending> {
        self.collab.question.as_ref()
    }

    /// The user's answer to the last question, once given.
    pub fn question_answer(&self) -> Option<&QuestionAnswer> {
        self.collab.answered.as_ref()
    }

    /// Chooses option `ix` (`options.len()` is Something else).
    pub fn choose_option(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(q) = self.collab.question.as_mut() else { return };
        q.chosen = ix.min(q.options.len());
        if q.other_chosen() {
            if let Some(other) = q.other.clone() {
                other.update(cx, |s, cx| s.focus(window, cx));
            }
        }
        cx.notify();
    }

    fn choose_other(&mut self, cx: &mut Context<Self>) {
        if let Some(q) = self.collab.question.as_mut() {
            if !q.other_chosen() {
                q.chosen = q.options.len();
                cx.notify();
            }
        }
    }

    /// Answer (or Skip). Something else needs text; without it nothing
    /// happens. The prompt gets the focus back.
    pub fn answer_question(&mut self, skip: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(q) = self.collab.question.as_ref() else { return };
        let answer = if skip {
            QuestionAnswer::Skipped
        } else if let Some(o) = q.options.get(q.chosen) {
            QuestionAnswer::Answered(o.label.clone())
        } else {
            let text = q.other.as_ref().map(|o| o.read(cx).value().trim().to_string()).unwrap_or_default();
            if text.is_empty() {
                return;
            }
            QuestionAnswer::Answered(text)
        };
        self.collab.answered_for = Some((q.text.clone(), q.step));
        self.collab.question = None;
        self.collab.answered = Some(answer);
        self.focus_prompt(window, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Pending, QuestionAnswer};
    use crate::tab::collab::Collab;

    fn asked(text: &str, step: u32) -> Collab {
        let mut c = Collab::default();
        c.question = Some(Pending { text: text.into(), options: Vec::new(), step: Some(step), chosen: 0, other: None, _other_events: None });
        c
    }

    #[test]
    fn asking_the_same_question_again_waits_on_the_open_one() {
        let c = asked("Commit it?", 3);
        assert_eq!(c.question_open_for("Commit  it?"), Some(Some(3)));
        assert_eq!(c.question_open_for("Roll it back?"), None);
    }

    #[test]
    fn an_answer_given_after_the_agent_stopped_waiting_is_collected_once() {
        let mut c = Collab::default();
        c.answered = Some(QuestionAnswer::Answered("Committed".into()));
        c.answered_for = Some(("Commit it?".into(), Some(5)));
        assert_eq!(c.question_open_for("Commit it?"), Some(Some(5)));
        assert_eq!(c.question_open_for("Something else?"), None);
        assert_eq!(c.take_answer(), Some(QuestionAnswer::Answered("Committed".into())));
        assert_eq!(c.question_open_for("Commit it?"), None, "taken: the same question asks anew");
    }
}
