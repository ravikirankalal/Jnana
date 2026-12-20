//! The head of a Terminal block (phase 25, board `terminal-line`): the first
//! line that says who ran it, what it is and how it ended, and the muted
//! second line for what the first cannot hold.
//!
//! First line, left to right: the who mark in its 1 rem column (the person,
//! the agent's bot which opens AgentDetails, both for an assisted run,
//! Jnana's own muted bot; drawn on every block, also in a terminal no agent
//! has worked in, so the column never sits empty), the query's name in semibold with the agent's
//! reason after it (the reason gives way first), then packed right: the time
//! it finished, the time taken (the ticking clock while it runs or waits),
//! and the outcome as an icon alone, its word on hover and in its accessible
//! label, as the Agent panel's rows do. With no outcome yet a filler keeps
//! the rightmost item an icon. Second line, only when there is something to
//! say: the agent's step (ShowStep), what you decided on its card, and
//! "Waiting for you" while a card under the block waits.
//!
//! A block has three invisible lines: the icon line (this who column, the
//! statement's ❯, the result surface's left edge), the text line (the name,
//! the second line, the statement and the result's text start on it, 1 rem
//! column plus a 0.25 rem gap in) and the right edge (the times, the outcome
//! icon and the result surface's right edge end on it).
//!
//! Not here: the statement, its result and the block's frame, selection and
//! transaction line (`view.rs`), what the transaction state is
//! (`block::txn_state`), the agent's details popover (`identity.rs`).

use gpui_kit::Role;
use jnana_ui::{Accent, MarkKind, StateMark, YouMark, tabular_figures};

use super::*;

/// Font option B (approved 20 Dec 2026), as the board's `Faces::chosen`: the
/// name Inter 0.875 rem semibold, the reason Inter 0.8125 rem, the times
/// JetBrains Mono 0.6875 rem.
const NAME_SIZE: f32 = 0.875;
const REASON_SIZE: f32 = 0.8125;
const TIME_SIZE: f32 = 0.6875;

/// The outcome icon, its word (hover) and what assistive tech hears.
struct Outcome {
    kind: MarkKind,
    tip: String,
    said: String,
}

impl Outcome {
    fn new(kind: MarkKind, word: impl Into<String>) -> Self {
        let word = word.into();
        Self { kind, said: word.clone(), tip: word }
    }

    /// Heard with more than the hover word ("Committed · 3.4 s").
    fn said(mut self, said: String) -> Self {
        self.said = said;
        self
    }
}

impl TerminalTab {
    /// A block's two head lines (see the module's header).
    pub(super) fn block_head(&self, ix: usize, block: &Block, by: RunBy, kinds: bool, pending: bool, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let id = block.id;
        let who = self.who_mark(block, by, kinds, cx);
        let has_who = who.is_some();
        let (title, reason) = self.head_words(block, by);
        let renaming = self.renaming.as_ref().filter(|(b, ..)| *b == id);
        let middle = match renaming {
            Some((_, field, _)) => h_flex()
                .flex_1()
                .min_w_0()
                .gap_2()
                .items_center()
                .child(div().w(rems(20.)).min_w_0().child(Input::new(field).xsmall()))
                .child(
                    Button::new(("terminal-name-jnana", id as usize))
                        .ghost()
                        .xsmall()
                        .label("Let Jnana name it")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.renaming = None;
                            this.rename_block(id, None, cx);
                            this.focus_prompt(window, cx);
                        })),
                ),
            None => {
                let name = title.clone().map(|t| {
                    div()
                        .id(("terminal-block-title", id))
                        .test_support()
                        .role(Role::Label)
                        .aria_label(t.clone())
                        .flex_none()
                        .max_w_full()
                        .truncate()
                        .text_color(theme.foreground)
                        .font_family(UI_FACE)
                        .text_size(rems(NAME_SIZE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(t)
                });
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .gap(rems(0.8))
                    .whitespace_nowrap()
                    .children(name)
                    .children(reason.map(|r| div().min_w_0().truncate().font_family(UI_FACE).text_size(rems(REASON_SIZE)).text_color(theme.muted_foreground).child(r)))
            }
        };
        // Rename stays beside the right edge for your own named statements.
        let rename = (by == RunBy::You && title.is_some() && renaming.is_none()).then(|| {
            Button::new(("terminal-name-rename", id as usize)).ghost().xsmall().text_color(theme.muted_foreground).child("Rename").on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.start_rename(id, window, cx);
            }))
        });
        let at = block.finished.map(|at| {
            let said = at.format("%H:%M:%S").to_string();
            div()
                .id(("terminal-block-at", id))
                .test_support()
                .role(Role::Label)
                .aria_label(format!("finished at {said}"))
                .flex_none()
                .font_family(MONO_FACE)
                .text_size(rems(TIME_SIZE))
                .font_features(tabular_figures())
                .text_color(theme.muted_foreground)
                .child(said)
        });
        let outcome = self.block_outcome(ix, block, cx);
        let first = prose_text(h_flex(), theme)
            .id(("terminal-block-head", id))
            .test_support()
            .w_full()
            .min_w_0()
            .items_center()
            .gap_1()
            // The icon line: the who mark, the statement's ❯ and the result's
            // left edge stand on it. The column is kept without a mark, so
            // the name always starts on the text line.
            .child(div().flex_none().min_w(rems(1.)).flex().justify_center().children(who))
            .child(middle)
            .children(rename)
            .children(at)
            .children(self.time_taken(block, cx))
            .child(match outcome {
                Some(Outcome { kind, tip, said }) => div()
                    .id(("terminal-block-state", id))
                    .test_support()
                    .role(Role::Image)
                    .aria_label(said)
                    .flex_none()
                    .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                    .child(StateMark::new(kind).tight())
                    .into_any_element(),
                // Nothing to say yet: a filler keeps the last item an icon.
                None => StateMark::new(MarkKind::Filler).tight().into_any_element(),
            });
        // The second line: the step, what you decided, and a card waiting.
        let step = if has_who && matches!(by, RunBy::Agent | RunBy::Assisted) { self.step_link(block, cx) } else { None };
        let decided = block.decided.clone().map(|d| {
            let ink = if block.mark == Mark::Cancelled && d.starts_with(super::super::approval::DENIED_WORD) { theme.danger } else { theme.muted_foreground };
            div().id(("terminal-block-decided", id)).test_support().role(Role::Label).aria_label(d.clone()).flex_none().text_color(ink).font_weight(FontWeight::MEDIUM).child(d)
        });
        // Its outcome already is Waiting for you when the card asks about
        // this very statement (it hasn't run): never the line twice.
        let status_waits = self.pending_confirm().is_some_and(|(pid, ..)| pid == id);
        let waiting = (pending && !status_waits).then(|| {
            h_flex()
                .id(("terminal-block-waiting", id))
                .test_support()
                .role(Role::Label)
                .aria_label("Waiting for you")
                .child(StateMark::new(MarkKind::Waiting).with_word("Waiting for you", theme.warning))
        });
        let second = (step.is_some() || decided.is_some() || waiting.is_some()).then(|| {
            meta_text(h_flex(), theme)
                .w_full()
                .min_w_0()
                .items_center()
                .gap(rems(0.8))
                .whitespace_nowrap()
                .overflow_hidden()
                .text_color(theme.muted_foreground)
                // Starts on the text line: the 1 rem column and its gap.
                .pl(rems(1.25))
                .children(step)
                .children(decided)
                .children(waiting)
        });
        v_flex().w_full().min_w_0().gap(rems(0.1333)).child(first).children(second).into_any_element()
    }

    /// Who ran it, as a bare mark: the person's, the agent's (it opens
    /// AgentDetails), both for a run you asked for, or Jnana's own muted
    /// bot. On every block, whether or not an agent has worked in this
    /// terminal (board `terminal-line`): the 1 rem column the icon line, the
    /// ❯ and the text line are measured from is never left without its mark.
    /// The bare You and Agent marks sit in a wrapper the tree reads
    /// (`terminal-block-who-<id>`, an image named "You" / the agent).
    pub(super) fn who_mark(&self, block: &Block, by: RunBy, _kinds: bool, cx: &Context<Self>) -> Option<AnyElement> {
        let named = |label: String, mark: AnyElement| {
            div().id(("terminal-block-who", block.id)).test_support().role(Role::Image).aria_label(label).flex_none().child(mark).into_any_element()
        };
        // 17i, Run 7 (B2): the registered name the block was made under
        // ("RaviBot"), a guest's included, never the program's.
        let name = block
            .agent
            .as_ref()
            .map(|a| self.block_agent_shown(a))
            .or_else(|| self.agent_display_name())
            .unwrap_or_else(|| self.held_write_agent());
        let you = || YouMark::new(format!("terminal-you-{}", block.id)).small();
        Some(match by {
            RunBy::You => named("You".to_string(), you().into_any_element()),
            RunBy::Agent => named(name.clone(), self.agent_details(format!("terminal-agent-{}", block.id), &name, AgentTrigger::Mark, cx)),
            RunBy::Assisted => h_flex()
                .id(("terminal-block-who", block.id))
                .test_support()
                .role(Role::Label)
                .aria_label(format!("You, with {name}"))
                .flex_none()
                .gap(rems(0.2))
                .items_center()
                .child(you())
                .child(self.agent_details(format!("terminal-agent-{}", block.id), &name, AgentTrigger::Mark, cx))
                .into_any_element(),
            RunBy::Jnana => jnana_ui::AgentMark::new(format!("terminal-jnana-{}", block.id), "Jnana").muted().small().into_any_element(),
        })
    }

    /// The agent's step as a quiet dotted-underline button on the second
    /// line: it shows the step on the Agent page (ShowStep), with the step
    /// in its accessible label ("RaviBot, code run c4, step 6").
    pub(super) fn step_link(&self, block: &Block, cx: &Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme();
        let a = block.agent.as_ref()?;
        let step = a.step?;
        let label = CodeRunStep::step_label(a.code_run.as_ref(), Some(step)).unwrap_or_default();
        let name = self.block_agent_shown(a);
        Some(
            Button::new(("terminal-step", block.id as usize))
                .text()
                .xsmall()
                .accessibility_label(format!("{name}, {label}"))
                // The canvas draws it dotted; GPUI's underline is solid or
                // wavy, so it is solid in the faint rule colour.
                .child(meta_text(div(), theme).flex_none().text_color(theme.muted_foreground).underline().text_decoration_color(rule_color(theme)).child(label))
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(TerminalEvent::ShowStep(step));
                }))
                .into_any_element(),
        )
    }

    /// The query's name and the agent's reason (4): the name of your own
    /// statement is Jnana's generated one unless you gave one; BEGIN, COMMIT
    /// and ROLLBACK are never named. The reason is left out when it says the
    /// same as the name; a run without asking says whose allowance it was.
    fn head_words(&self, block: &Block, by: RunBy) -> (Option<String>, Option<String>) {
        let agent = block.agent.as_ref().filter(|_| matches!(by, RunBy::Agent | RunBy::Assisted));
        let control = !block.statements.is_empty() && block.statements.iter().all(|s| crate::names::is_command(s));
        // Jnana's COMMIT alone on its block (a read sat between it and the
        // write) is named "Commit", as the Agent panel names it.
        let title = if block.jnanas_commit() {
            Some("Commit".to_string())
        } else {
            block.name.as_ref().filter(|_| !control).map(|n| n.text.clone()).filter(|_| agent.is_some() || !block.is_running())
        };
        let mut reason = agent.map(|a| a.reason.clone()).filter(|r| !r.is_empty());
        if let (Some(t), Some(r)) = (title.as_ref(), reason.as_ref())
            && crate::names::reason_repeats_name(t, r)
        {
            reason = None;
        }
        let allowance = agent
            .and_then(|a| a.always_allowed.clone())
            .map(|how| how.strip_prefix("Always allowed").map(|r| r.trim_start_matches([' ', '·']).to_string()).unwrap_or(how))
            .filter(|r| !r.is_empty());
        let reason = reason.or(allowance).or_else(|| (by == RunBy::Jnana).then(|| "From your change in Terminal settings".to_string()));
        (title, reason)
    }

    /// The time taken, steel blue and tabular, no clock glyph: what you
    /// waited, with the server's own time and where the rest went in its
    /// tooltip (Run 8). While it runs or waits on your transaction it is the
    /// ticking clock.
    fn time_taken(&self, block: &Block, cx: &Context<Self>) -> Option<AnyElement> {
        let time = Accent::RunTime.color(cx);
        let text = |id: &'static str, said: String, tip: Option<String>, shown: String| {
            let d = div().id((id, block.id)).test_support().role(Role::Label).aria_label(said).flex_none().font_family(MONO_FACE).text_size(rems(TIME_SIZE)).font_features(tabular_figures()).text_color(time).child(shown);
            match tip {
                Some(tip) => d.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)).into_any_element(),
                None => d.into_any_element(),
            }
        };
        if block.mark == Mark::Running {
            let elapsed = self.running.as_ref().filter(|r| r.block == block.id).map(|r| r.started.elapsed()).unwrap_or_default();
            let clock = prompt::clock(elapsed);
            return Some(if self.run_blocked(block.id) {
                text("terminal-block-wait-clock", format!("Waiting {clock}"), None, clock)
            } else {
                text("terminal-block-clock", format!("Running {clock}"), None, clock)
            });
        }
        if block.statements.is_empty() {
            return None;
        }
        let took = prompt::duration(block.elapsed);
        let tip = block.took.clone().or_else(|| block.server.map(|s| format!("{} on the server", prompt::duration(s))));
        Some(text("terminal-block-time", tip.clone().unwrap_or_else(|| format!("took {took}")), tip, took))
    }

    /// The outcome icon (phase 19, ER5/ER6): the spinner while it runs, two
    /// ochre bars while it waits on you, ⊘ when refused, cancelled or not
    /// run; otherwise its transaction state ([`block::txn_state`]), or the
    /// blue tick for a query that only read. `None` while there is nothing
    /// to say.
    fn block_outcome(&self, ix: usize, block: &Block, cx: &Context<Self>) -> Option<Outcome> {
        let waits = self.pending_confirm().is_some_and(|(id, ..)| id == block.id);
        let waiting = || Outcome::new(MarkKind::Waiting, "Waiting for you");
        Some(match block.mark {
            _ if waits => waiting(),
            // Your open transaction holds what it needs (a row lock): the
            // waiting mark, as a held write's; its clock ticks beside it.
            Mark::Running if self.run_blocked(block.id) => waiting(),
            Mark::Running => {
                let elapsed = self.running.as_ref().filter(|r| r.block == block.id).map(|r| r.started.elapsed()).unwrap_or_default();
                Outcome::new(MarkKind::Running, "Running").said(format!("Running · {}", prompt::clock(elapsed)))
            }
            Mark::Refused => Outcome::new(MarkKind::Refused, "Refused"),
            // Boards WC, AN: a card's outcome is the block's own state
            // ("Denied · 18:42", "Not run · no answer"); its words are also
            // on the second line.
            Mark::Cancelled if let Some(decided) = block.decided.clone() => Outcome::new(MarkKind::NotRun, decided),
            Mark::Cancelled => {
                let not_run = block.denied || block.lines.first().is_some_and(|l| l.text.starts_with("Not run"));
                Outcome::new(MarkKind::NotRun, if not_run { "Not run" } else { "Cancelled" })
            }
            Mark::Ok | Mark::Error => {
                let state = self.block_txn(ix, block, cx).0;
                // A query that read and ended: its block is known not to have
                // written, and it has no state of its own to name (as the
                // Agent panel's rows): the blue tick.
                let read = block.mark == Mark::Ok
                    && !block.statements.is_empty()
                    && !self.block_writes(block)
                    && !block.statements.iter().all(|s| crate::names::is_command(s))
                    && matches!(state, None | Some(block::TxnState::Committed | block::TxnState::Autocommitted | block::TxnState::InTransaction));
                if read {
                    return Some(Outcome::new(MarkKind::Read, "Read"));
                }
                let state = state?;
                // Heard with its time: "Committed · 3.4 s".
                let said = match state {
                    block::TxnState::Committed | block::TxnState::Autocommitted => format!("{} · {}", state.words(), prompt::duration(block.elapsed)),
                    _ => state.words().to_string(),
                };
                Outcome::new(txn_mark(state), state.words()).said(said)
            }
        })
    }
}
