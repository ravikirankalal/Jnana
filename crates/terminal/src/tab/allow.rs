//! Allow and Always allow (phase 14, canvas "Allow and Always allow", v11):
//! what the user always allows this tab's agent, on every connection (board
//! AC; the app keeps it current), and the strip's chip with its switch.
//!
//! Not here: the card (`approval`); Jnana commits nothing by itself.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _, div, rems};
use jnana_db::AllowKind;

use super::{TerminalEvent, TerminalTab};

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

/// The approval card's Always allow: not shown, or shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AlwaysOffer {
    Hidden,
    Offer(AllowKind),
}

/// Whether the real-run card offers Always allow for its statement of
/// `kind` (`None`: nothing it writes). Never where the agent already writes
/// without asking (`ask_writes` false; `None`: a guest run, where the app
/// decides). The same on every connection, Production included (the user's
/// call: agent access is uniform).
pub(crate) fn always_offer(ask_writes: Option<bool>, kind: Option<AllowKind>) -> AlwaysOffer {
    let Some(kind) = kind else { return AlwaysOffer::Hidden };
    if ask_writes == Some(false) {
        return AlwaysOffer::Hidden;
    }
    AlwaysOffer::Offer(kind)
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
        assert_eq!(always_offer(Some(true), e), AlwaysOffer::Offer(AllowKind::Writes));
        assert_eq!(always_offer(Some(true), None), AlwaysOffer::Hidden, "nothing it writes");
        assert_eq!(always_offer(Some(false), e), AlwaysOffer::Hidden, "already read and write");
        assert_eq!(always_offer(None, e), AlwaysOffer::Offer(AllowKind::Writes), "a guest run: the app decides");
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
