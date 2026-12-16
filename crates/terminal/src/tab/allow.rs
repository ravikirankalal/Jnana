//! Allow and Always allow (phase 14, canvas "Allow and Always allow", v11):
//! what the user always allows on this tab's connection (the app keeps it
//! current), the commits Jnana makes without asking, Jnana's questions a
//! kind covers, and the strip's chips with their per-kind switches.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _, Window, div, rems};
use jnana_db::{AllowKind, CoveredQuestion, Reason};

use super::{RunMark, TerminalEvent, TerminalTab};

/// What the user always allows on this tab's connection, for the tab's
/// agent and for the user (the app keeps it current with
/// [`TerminalTab::set_allowances`]; on Production only the agent's).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TabAllowances {
    /// This tab's agent on this connection.
    pub agent: Option<AgentAllowance>,
    /// Always allow my commits (off Production).
    pub your_commits: bool,
}

/// The kinds an agent may run without asking, each with since when
/// ("16:58"), and Jnana's questions they cover (each by its own switch).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentAllowance {
    pub name: String,
    pub kinds: Vec<(AllowKind, String)>,
    pub covered: Vec<CoveredQuestion>,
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
/// `kind` (`None`: mixed kinds, PL/SQL, DO blocks, procedure calls). Never
/// on the dry-run question or a card asking Jnana's question, nor where the
/// agent already writes without asking (`ask_writes` false; `None`: a guest
/// run, where the app decides). The same on every connection, Production
/// included (the user's call: agent access is uniform).
pub(crate) fn always_offer(dry_ask: bool, ask_writes: Option<bool>, kind: Option<AllowKind>, question: bool) -> AlwaysOffer {
    let Some(kind) = kind else { return AlwaysOffer::Hidden };
    if dry_ask || question || ask_writes == Some(false) {
        return AlwaysOffer::Hidden;
    }
    AlwaysOffer::Offer(kind)
}

/// The card's Always allow label and tooltip.
pub(crate) fn always_copy(agent: &str, connection: &str) -> (String, String) {
    // The user's call: one write card, so one Always allow for every write
    // (its words and its tooltip name no kind).
    let label = "Always allow writes".to_string();
    let tip = format!(
        "Allow this, and let {agent} write on {connection} without asking. Each write commits with {agent}'s Autocommit, or when it sends COMMIT. Revoke it from the strip or Preferences › Agents."
    );
    (label, tip)
}

/// The answer line of Always allow: "Always allow Claude Code's writes ·
/// from now on its writes on Staging Postgres run without asking".
pub(crate) fn always_answer(agent: &str, kind: AllowKind, connection: &str) -> String {
    let word = kind.word();
    format!("Always allow {agent}'s {word} · from now on its {word} on {connection} run without asking")
}

/// What a covered question says it was: "DROP is", "Deletes on every row
/// are".
fn covered_what(q: CoveredQuestion) -> &'static str {
    match q {
        CoveredQuestion::EveryRowEdit => "Edits on every row are",
        CoveredQuestion::EveryRowDelete => "Deletes on every row are",
        CoveredQuestion::Drop => "DROP is",
    }
}

/// The muted line of a statement that ran past Jnana's question `reasons`
/// because the agent's allowance covers every one of them: "Run without
/// asking · DROP is always allowed for Claude Code's schema changes · since
/// 17:20". `None` when any reason isn't covered (it asks).
pub(crate) fn covered_line(allow: &AgentAllowance, reasons: &[Reason]) -> Option<String> {
    if reasons.is_empty() {
        return None;
    }
    let mut parts = Vec::new();
    for r in reasons {
        let q = CoveredQuestion::of_reason(r).filter(|q| allow.covered.contains(q))?;
        let since = allow.since(q.kind())?;
        let part = format!("{} always allowed for {}'s {} · since {since}", covered_what(q), allow.name, q.kind().word());
        if !parts.contains(&part) {
            parts.push(part);
        }
    }
    Some(format!("Run without asking · {}", parts.join("; ")))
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
    let when = since.map(|s| format!("since {s}")).unwrap_or_else(|| "asks each time".into());
    (label.to_string(), format!("{what} · {when}"))
}

impl TerminalTab {
    /// What the user always allows here, kept current by the app: drives
    /// the chips, the commits made without asking and the questions a
    /// kind covers. An agent's apply on every connection, Production
    /// included; your own Always allow my commits never on Production.
    pub fn set_allowances(&mut self, allowances: TabAllowances, cx: &mut Context<Self>) {
        let allowances = if self.is_production(cx) { TabAllowances { your_commits: false, ..allowances } } else { allowances };
        if self.allowances != allowances {
            self.allowances = allowances;
            cx.notify();
        }
    }

    pub fn allowances(&self) -> &TabAllowances {
        &self.allowances
    }

    /// The agent's allowance, when it is this block's agent.
    pub(super) fn allowance_for(&self, agent: &str) -> Option<&AgentAllowance> {
        self.allowances.agent.as_ref().filter(|a| a.name == agent)
    }

    /// The line for an agent's statement in block `id` going past Jnana's
    /// question `reasons`, when the agent's allowance covers them all.
    pub(super) fn covered_past(&self, id: u64, reasons: &[Reason]) -> Option<String> {
        let b = self.blocks.iter().find(|b| b.id == id && b.run_by == crate::block::RunBy::Agent)?;
        let name = b.agent.as_ref()?.name.as_str();
        covered_line(self.allowance_for(name)?, reasons)
    }

    /// Commits the open transaction without asking, when the user always
    /// allows it: the agent's commits for a transaction holding only its
    /// writes, or yours for one holding only yours. The COMMIT block runs
    /// as the agent's, with `step` and the reason "Committed automatically
    /// · Always allow for Claude Code"; when it has ended a line says how
    /// ("… · 17:06", or "Not committed: the automatic COMMIT failed").
    /// Never a transaction begun on purpose (BEGIN). While a statement
    /// still runs it waits for it (`AfterRun`). `No`: nothing done, the
    /// Commit bar asks as before. The app calls it after the agent's write
    /// runs; the tab calls it for your own statements.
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
            // Production too: `your_commits` is never set there
            // (`set_allowances`), an agent's commits are (uniform access).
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
            (None, true) if !asked && self.allowances.your_commits => {
                self.end_transaction(true, window, cx);
                "Committed automatically · your Always allow".to_string()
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

    /// Whether the open transaction's commit goes without asking: the
    /// agent's own COMMIT (`asked`) of only its writes always (allowing a
    /// write allows committing it); yours automatically by your own rule.
    fn auto_commit_allowed(&self, asked: bool) -> bool {
        match self.txn_writers() {
            (Some(_), false) => asked,
            (None, true) => !asked && self.allowances.your_commits,
            // The running statement may be the first write: who wrote it
            // decides when it ends.
            (None, false) => asked || self.allowances.your_commits,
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
        if self.allowances.your_commits {
            let me = cx.entity().downgrade();
            let (border, muted) = (theme.border, theme.muted_foreground);
            chips.push(
                Popover::new("allow-chip-yours")
                    .trigger(Button::new("allow-chip-yours-button").outline().xsmall().label("Your commits: always allowed").text_color(muted))
                    .content(move |_, _, _| {
                        let (me_switch, me_prefs) = (me.clone(), me.clone());
                        v_flex()
                            .w(rems(20.))
                            .text_sm()
                            .child(
                                h_flex()
                                    .gap_3()
                                    .py(rems(0.25))
                                    .child(v_flex().flex_1().min_w_0().child(div().child("My commits without asking")).child(div().text_xs().text_color(muted).child("your own transactions")))
                                    .child(Switch::new("allow-switch-yours").checked(true).accessibility_label("My commits without asking").on_change(move |on: &bool, _, cx| {
                                        let on = *on;
                                        _ = me_switch.update(cx, |_, cx| cx.emit(TerminalEvent::SetYourCommits { on }));
                                    })),
                            )
                            .child(div().mt_1().pt_1().border_t_1().border_color(border).child(
                                Button::new("allow-open-prefs-yours").ghost().xsmall().label("Preferences › Agents…").on_click(move |_, _, cx| {
                                    _ = me_prefs.update(cx, |_, cx| cx.emit(TerminalEvent::OpenAgentPrefs));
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

    fn claude(kinds: &[(AllowKind, &str)], covered: &[CoveredQuestion]) -> AgentAllowance {
        AgentAllowance { name: "Claude Code".into(), kinds: kinds.iter().map(|(k, s)| (*k, s.to_string())).collect(), covered: covered.to_vec() }
    }

    #[test]
    fn the_card_offers_always_allow_only_for_one_kind() {
        let e = Some(AllowKind::Writes);
        // The same on every connection, Production included.
        assert_eq!(always_offer(false, Some(true), e, false), AlwaysOffer::Offer(AllowKind::Writes));
        assert_eq!(always_offer(false, Some(true), None, false), AlwaysOffer::Hidden, "mixed kinds, PL/SQL, DO, CALL");
        assert_eq!(always_offer(true, Some(true), e, false), AlwaysOffer::Hidden, "never on the dry-run question");
        assert_eq!(always_offer(false, Some(true), e, true), AlwaysOffer::Hidden, "never on Jnana's question");
        assert_eq!(always_offer(false, Some(false), e, false), AlwaysOffer::Hidden, "already read and write");
        assert_eq!(always_offer(false, None, e, false), AlwaysOffer::Offer(AllowKind::Writes), "a guest run: the app decides");
    }

    #[test]
    fn always_allow_names_the_owner_and_the_kind() {
        let (label, tip) = always_copy("Claude Code", "Staging Postgres");
        // One write card: "Always allow writes", no kind in its words.
        assert_eq!(label, "Always allow writes");
        assert!(tip.starts_with("Allow this, and let Claude Code write on Staging Postgres without asking. Each write commits with Claude Code's Autocommit, or when it sends COMMIT."), "{tip}");
        assert!(!tip.contains("commits as it runs"), "Always allow is permission to write, never to commit");
        // Live QA 13 Dec: no automatic dry run, so none is promised.
        assert!(!tip.contains("dry-run"), "{tip}");
        // The same on Production (agent access is uniform).
        assert!(always_copy("Claude Code", "Shop Production").1.starts_with("Allow this, and let Claude Code write on Shop Production"));
        assert_eq!(
            always_answer("Claude Code", AllowKind::Writes, "Staging Postgres"),
            "Always allow Claude Code's writes · from now on its writes on Staging Postgres run without asking"
        );
    }

    #[test]
    fn a_covered_question_runs_past_only_when_every_reason_is_covered() {
        let drop = Reason::ImplicitCommit { verb: "DROP".into(), engine: jnana_db::Engine::Postgres };
        let schema = claude(&[(AllowKind::Writes, "17:20")], &[CoveredQuestion::Drop]);
        if CoveredQuestion::of_reason(&drop) == Some(CoveredQuestion::Drop) {
            assert_eq!(covered_line(&schema, std::slice::from_ref(&drop)).as_deref(), Some("Run without asking · DROP is always allowed for Claude Code's writes · since 17:20"));
            // The switch is off: it asks.
            assert_eq!(covered_line(&claude(&[(AllowKind::Writes, "17:20")], &[]), std::slice::from_ref(&drop)), None);
        }
        let every = Reason::UnboundedWrite { verb: "DELETE".into(), table: Some("jnana_q".into()) };
        let deletes = claude(&[(AllowKind::Writes, "16:00")], &[CoveredQuestion::EveryRowDelete]);
        assert_eq!(covered_line(&deletes, std::slice::from_ref(&every)).as_deref(), Some("Run without asking · Deletes on every row are always allowed for Claude Code's writes · since 16:00"));
        // The kind itself isn't allowed: it asks.
        assert_eq!(covered_line(&claude(&[], &[CoveredQuestion::EveryRowDelete]), std::slice::from_ref(&every)), None);
        // EXPLAIN ANALYZE is never covered.
        let analyze = Reason::AnalyzeRuns { verb: "DELETE".into() };
        assert_eq!(covered_line(&deletes, &[every, analyze]), None);
        assert_eq!(covered_line(&deletes, &[]), None);
    }

    #[test]
    fn the_chip_and_its_switches_name_the_kinds() {
        // No commits grant (the user's call): writes only.
        let a = claude(&[(AllowKind::Writes, "16:58")], &[]);
        assert_eq!(agent_chip_text(&a).as_deref(), Some("Claude Code: writes"));
        assert_eq!(agent_chip_text(&claude(&[], &[])), None);
        assert_eq!(
            switch_copy(AllowKind::Writes, Some("16:58")),
            ("Writes without asking".into(), format!("{}, and code blocks (DO, PL/SQL, CALL) · since 16:58", AllowKind::Writes.verbs()))
        );
        assert_eq!(switch_copy(AllowKind::Writes, None).1, format!("{}, and code blocks (DO, PL/SQL, CALL) · asks each time", AllowKind::Writes.verbs()));
        let hint = switch_copy(AllowKind::Writes, None).1;
        assert!(hint.contains("DROP") && hint.contains(", and code blocks (DO, PL/SQL, CALL)"), "it says what it covers: {hint}");
    }
}
