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

impl TerminalTab {
    /// Shows the agent's question above the prompt. One at a time.
    pub fn ask_question(
        &mut self,
        text: &str,
        options: Vec<QuestionOption>,
        allow_other: bool,
        step: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.agent.is_none() {
            return Err("not an agent's terminal".into());
        }
        if self.collab.question.is_some() {
            return Err("the user hasn't answered your last question yet".into());
        }
        if options.is_empty() && !allow_other {
            return Err("give \"options\", or allow_other, so the user can answer".into());
        }
        let other = (allow_other || options.is_empty()).then(|| cx.new(|cx| InputState::new(window, cx).placeholder("Something else")));
        let events = other.as_ref().map(|input| {
            cx.subscribe_in(input, window, |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Focus | InputEvent::Change => this.choose_other(cx),
                InputEvent::PressEnter { .. } => this.answer_question(false, window, cx),
                InputEvent::Blur => {}
            })
        });
        self.collab.answered = None;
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
        Ok(())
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
        self.collab.question = None;
        self.collab.answered = Some(answer);
        self.focus_prompt(window, cx);
        cx.notify();
    }
}
