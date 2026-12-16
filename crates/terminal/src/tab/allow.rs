//! Allow and Always allow (phase 14, canvas "Allow and Always allow", v11):
//! what the user always allows this tab's agent, on every connection (board
//! AC; the app keeps it current), the agent's COMMIT that goes without
//! asking (Jnana commits nothing by itself), and the strip's chip with its
//! switch.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _, Window, div, rems};
use jnana_db::AllowKind;

use super::{RunMark, TerminalEvent, TerminalTab};

/// What the user always allows this tab's agent (board AC: the agent's
/// grant is Jnana-wide, on every connection; the app keeps it current with
/// [`TerminalTab::set_allowances`]). The user's own commits have no Always
/// allow: the prompt's Autocommit tick is their one control.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TabAllowances {
    /// This tab's agent.
    pub agent: Option<AgentAllowance>,
}

/// The kinds an agent may run without asking, each with since when
/// ("16:58"). Jnana's safety questions are never asked on an agent's
/// statement (16 Dec), so no switch covers them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentAllowance {
    pub name: String,
    pub kinds: Vec<(AllowKind, String)>,
}

impl AgentAllowance {
    fn since(&self, kind: AllowKind) -> Option<&str> {
        self.kinds.iter().find(|(k, _)| *k == kind).map(|(_, s)| s.as_str())
    }
}

/// What [`TerminalTab::commit_automatically`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoCommit {
    /// The COMMIT runs now (its block carries the step; the line says how
    /// it ended).
    Started,
    /// A statement still runs: the COMMIT follows when it ends well.
    AfterRun,
    /// Not allowed or nothing to commit: the Commit bar asks as before.
    No,
}

/// An automatic commit in progress.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AutoCommitState {
    AfterRun { step: Option<u32>, asked: bool },
    Running { block: u64, line: String },
}

/// The approval card's Always allow: not shown, or shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AlwaysOffer {
    Hidden,
    Offer(AllowKind),
}

/// Whether the real-run card offers Always allow for its statement of
/// `kind` (`None`: nothing it writes). Never on the dry-run question, nor
/// where the agent already writes without asking (`ask_writes` false;
/// `None`: a guest run, where the app decides). The same on every
/// connection, Production included (the user's call: agent access is
/// uniform).
pub(crate) fn always_offer(dry_ask: bool, ask_writes: Option<bool>, kind: Option<AllowKind>) -> AlwaysOffer {
    let Some(kind) = kind else { return AlwaysOffer::Hidden };
    if dry_ask || ask_writes == Some(false) {
        return AlwaysOffer::Hidden;
    }
    AlwaysOffer::Offer(kind)
}

/// The card's Always allow label and tooltip.
pub(crate) fn always_copy(agent: &str) -> (String, String) {
    // The user's call: one write card, so one Always allow for every write
    // (its words and its tooltip name no kind). Board AC: the grant is the
    // agent's in Jnana, on every connection.
    let label = "Always allow writes".to_string();
    let tip = format!(
        "Allow this, and let {agent} write on every connection without asking. Each write commits with {agent}'s Autocommit, or when it sends COMMIT. Revoke it from the strip or Preferences › Agents."
    );
    (label, tip)
}

/// The answer line of Always allow: "Always allow Claude Code's writes ·
/// from now on its writes on every connection run without asking" (board
/// AC: the grant is the agent's, Jnana-wide).
pub(crate) fn always_answer(agent: &str, kind: AllowKind) -> String {
    let word = kind.word();
    format!("Always allow {agent}'s {word} · from now on its {word} on every connection run without asking")
}

/// The agent chip's text: "Claude Code: edits, commits".
pub(crate) fn agent_chip_text(allow: &AgentAllowance) -> Option<String> {
    let words: Vec<&str> = AllowKind::ALL.iter().filter(|k| allow.since(**k).is_some()).map(|k| k.word()).collect();
    (!words.is_empty()).then(|| format!("{}: {}", allow.name, words.join(", ")))
}

/// A switch's label and hint in the chip's menu: "Writes without asking",
/// "INSERT, UPDATE, DELETE, … · since 16:58" (or "· asks each time").
pub(crate) fn switch_copy(kind: AllowKind, since: Option<&str>) -> (String, String) {
    let label = match kind {
        AllowKind::Writes => "Writes without asking",
    };
    // It covers code blocks too (the user's call): say so.
    let what = format!("{}, and code blocks (DO, PL/SQL, CALL)", kind.verbs());
    // Board AC: the agent's grant is Jnana's, not a connection's.
    let when = since.map(|s| format!("on every connection since {s}")).unwrap_or_else(|| "asks each time".into());
    (label.to_string(), format!("{what} · {when}"))
}

impl TerminalTab {
    /// What the user always allows the agent, kept current by the app:
    /// drives the chip and the questions its grant covers. The same on
    /// every connection, Production included.
    pub fn set_allowances(&mut self, allowances: TabAllowances, cx: &mut Context<Self>) {
        if self.allowances != allowances {
            self.allowances = allowances;
            cx.notify();
        }
    }

    pub fn allowances(&self) -> &TabAllowances {
        &self.allowances
    }

    /// Whether block `id` is the agent's own run: then Jnana's safety
    /// question is never asked on it (the user's call, 16 Dec: its write
    /// card or Always allow writes decided), and it runs with nothing
    /// extra (the user: "drop the note"). Yours and assisted runs keep "Run
    /// anyway".
    pub(super) fn skips_question(&self, id: u64) -> bool {
        self.blocks.iter().any(|b| b.id == id && b.run_by == crate::block::RunBy::Agent)
    }

    /// Jnana commits nothing by itself any more: an agent's transaction
    /// ends with its Autocommit or its own COMMIT ([`Self::commit_for_agent`]),
    /// yours with the Autocommit tick or the Commit bar (board AC). Always
    /// `No`; kept for the app's callers until they go.
    pub fn commit_automatically(&mut self, step: Option<u32>, window: &mut Window, cx: &mut Context<Self>) -> AutoCommit {
        self.commit_allowed(step, false, window, cx)
    }

    /// The agent's own COMMIT (it asked for it; the app held it): allowing
    /// its writes allowed committing them, so it goes through without
    /// asking, even after the agent's own BEGIN, as the agent's block
    /// (`step`), with the line "Committed · Qa21Bot's COMMIT · its writes
    /// were allowed · 17:06". With your writes in the transaction `No`: it
    /// stays held for your Commit bar (an agent never commits your writes).
    /// Production alike.
    pub fn commit_for_agent(&mut self, step: Option<u32>, window: &mut Window, cx: &mut Context<Self>) -> AutoCommit {
        self.commit_allowed(step, true, window, cx)
    }

    /// `asked`: the agent asked for this COMMIT (no BEGIN guard, "Committed
    /// · …"); else Jnana commits by itself ("Committed automatically · …").
    fn commit_allowed(&mut self, step: Option<u32>, asked: bool, window: &mut Window, cx: &mut Context<Self>) -> AutoCommit {
        // A statement still runs (e.g. the one the user just said Run anyway
        // to): commit when it ends, if it's still allowed then.
        if self.running.is_some() {
            if !self.auto_commit_allowed(asked) {
                return AutoCommit::No;
            }
            self.auto_commit = Some(AutoCommitState::AfterRun { step, asked });
            return AutoCommit::AfterRun;
        }
        if self.txn(cx).is_none() || self.console.txn_failed() || (!asked && self.began_txn()) {
            return AutoCommit::No;
        }
        let before = self.blocks.last().map(|b| b.id);
        let line = match self.txn_writers() {
            // The agent's own COMMIT of a transaction holding only its
            // writes (the user's call: "Agent never asks for commit, it only
            // asks for write permission, which automatically gives it commit
            // permission"): each write was allowed, once or always, so its
            // COMMIT runs without asking, as the agent's own. Jnana never
            // commits an agent's transaction by itself: its Autocommit does.
            (Some(agent), false) if asked => {
                let guest = self.agent.is_none().then(|| agent.clone());
                let shown = self.shown_agent_name(&agent);
                let reason = format!("Committed · {shown}'s COMMIT · its writes were allowed");
                self.mark_next_run(RunMark::default());
                if !self.run_as_agent("COMMIT;", &reason, step, guest.as_deref(), window, cx) {
                    self.mark_next_run(RunMark::default());
                    return AutoCommit::No;
                }
                self.commit_waiter = None;
                reason
            }
            _ => return AutoCommit::No,
        };
        match self.blocks.last().map(|b| b.id).filter(|id| Some(*id) != before) {
            // The line goes up when the COMMIT has ended, saying how.
            Some(block) => {
                self.auto_commit = Some(AutoCommitState::Running { block, line });
                AutoCommit::Started
            }
            None => AutoCommit::No,
        }
    }

    /// Whether an automatic commit waits for a run or a COMMIT to end.
    pub fn auto_commit_pending(&self) -> bool {
        self.auto_commit.is_some()
    }

    /// Whether the open transaction's commit goes without asking: only the
    /// agent's own COMMIT (`asked`) of only its writes (allowing a write
    /// allows committing it).
    fn auto_commit_allowed(&self, asked: bool) -> bool {
        match self.txn_writers() {
            (Some(_), false) => asked,
            // The running statement may be the first write: who wrote it
            // decides when it ends.
            (None, false) => asked,
            _ => false,
        }
    }

    /// Block `id` ended (`ok`: it succeeded): the automatic COMMIT's line,
    /// or the commit that waited for this run.
    pub(super) fn auto_commit_after(&mut self, id: u64, ok: bool, window: &mut Window, cx: &mut Context<Self>) {
        match self.auto_commit.take() {
            Some(AutoCommitState::Running { block, line }) if block == id => {
                let at = chrono::Local::now().format("%H:%M").to_string();
                let text = if ok { format!("{line} · {at}") } else { format!("Not committed: the automatic COMMIT failed · {at}") };
                self.add_auto_line(text, !ok);
            }
            Some(AutoCommitState::AfterRun { step, asked }) if ok => {
                self.commit_allowed(step, asked, window, cx);
            }
            Some(AutoCommitState::AfterRun { .. }) => {}
            other => self.auto_commit = other,
        }
    }

    fn add_auto_line(&mut self, text: String, declined: bool) {
        let after = self.blocks.last().map(|b| b.id);
        self.collab.answers.push((after, super::approval::AnswerLine { text, declined }));
    }

    /// The strip's chips: the agent's (its blue) and yours (neutral), each
    /// opening its switches.
    pub(super) fn render_allow_chips(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme();
        let mut chips = Vec::new();
        if let Some(allow) = self.allowances.agent.as_ref()
            && let Some(text) = agent_chip_text(allow)
        {
            let me = cx.entity().downgrade();
            let allow = allow.clone();
            // A quiet tag (phase 18: chips stop being blue).
            let (border, muted) = (theme.border, theme.muted_foreground);
            chips.push(
                Popover::new("allow-chip-agent")
                    .trigger(Button::new("allow-chip-agent-button").outline().xsmall().label(text).text_color(muted))
                    .content(move |_, _, _| {
                        let rows = AllowKind::ALL.iter().map(|kind| {
                            let kind = *kind;
                            let since = allow.since(kind).map(str::to_string);
                            let (label, hint) = switch_copy(kind, since.as_deref());
                            let (me, name) = (me.clone(), allow.name.clone());
                            h_flex()
                                .gap_3()
                                .py(rems(0.25))
                                .child(v_flex().flex_1().min_w_0().child(div().child(label.clone())).child(div().text_xs().text_color(muted).child(hint)))
                                .child(Switch::new(("allow-switch", kind as usize)).checked(since.is_some()).accessibility_label(label).on_change(move |on: &bool, _, cx| {
                                    let (on, name) = (*on, name.clone());
                                    _ = me.update(cx, |_, cx| cx.emit(TerminalEvent::SetAllowed { agent: Some(name), kind, on }));
                                }))
                        });
                        let me = me.clone();
                        v_flex()
                            .w(rems(20.))
                            .text_sm()
                            .children(rows)
                            .child(div().mt_1().pt_1().border_t_1().border_color(border).child(
                                Button::new("allow-open-prefs").ghost().xsmall().label("Preferences › Agents…").on_click(move |_, _, cx| {
                                    _ = me.update(cx, |_, cx| cx.emit(TerminalEvent::OpenAgentPrefs));
                                }),
                            ))
                    })
                    .into_any_element(),
            );
        }
        chips
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claude(kinds: &[(AllowKind, &str)]) -> AgentAllowance {
        AgentAllowance { name: "Claude Code".into(), kinds: kinds.iter().map(|(k, s)| (*k, s.to_string())).collect() }
    }

    #[test]
    fn the_card_offers_always_allow_only_for_one_kind() {
        let e = Some(AllowKind::Writes);
        // The same on every connection, Production included.
        assert_eq!(always_offer(false, Some(true), e), AlwaysOffer::Offer(AllowKind::Writes));
        assert_eq!(always_offer(false, Some(true), None), AlwaysOffer::Hidden, "nothing it writes");
        assert_eq!(always_offer(true, Some(true), e), AlwaysOffer::Hidden, "never on the dry-run question");
        assert_eq!(always_offer(false, Some(false), e), AlwaysOffer::Hidden, "already read and write");
        assert_eq!(always_offer(false, None, e), AlwaysOffer::Offer(AllowKind::Writes), "a guest run: the app decides");
    }

    #[test]
    fn always_allow_names_the_owner_and_the_kind() {
        let (label, tip) = always_copy("Claude Code");
        // One write card: "Always allow writes", no kind in its words.
        assert_eq!(label, "Always allow writes");
        // Board AC: the grant is the agent's, on every connection.
        assert!(tip.starts_with("Allow this, and let Claude Code write on every connection without asking. Each write commits with Claude Code's Autocommit, or when it sends COMMIT."), "{tip}");
        assert!(!tip.contains("commits as it runs"), "Always allow is permission to write, never to commit");
        // Live QA 13 Dec: no automatic dry run, so none is promised.
        assert!(!tip.contains("dry-run"), "{tip}");
        assert_eq!(
            always_answer("Claude Code", AllowKind::Writes),
            "Always allow Claude Code's writes · from now on its writes on every connection run without asking"
        );
    }

    #[test]
    fn the_chip_and_its_switches_name_the_kinds() {
        // No commits grant (the user's call): writes only.
        let a = claude(&[(AllowKind::Writes, "16:58")]);
        assert_eq!(agent_chip_text(&a).as_deref(), Some("Claude Code: writes"));
        assert_eq!(agent_chip_text(&claude(&[])), None);
        assert_eq!(
            switch_copy(AllowKind::Writes, Some("16:58")),
            ("Writes without asking".into(), format!("{}, and code blocks (DO, PL/SQL, CALL) · on every connection since 16:58", AllowKind::Writes.verbs()))
        );
        assert_eq!(switch_copy(AllowKind::Writes, None).1, format!("{}, and code blocks (DO, PL/SQL, CALL) · asks each time", AllowKind::Writes.verbs()));
        let hint = switch_copy(AllowKind::Writes, None).1;
        assert!(hint.contains("DROP") && hint.contains(", and code blocks (DO, PL/SQL, CALL)"), "it says what it covers: {hint}");
    }
}
