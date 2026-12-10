//! RailHead: the head of one agent's thread in the log (canvas component
//! RailHead). The agent's mark sits on the thread line, then its name, the
//! steps and time it covers, and on its own line why it did them. The
//! entries under it (EventRow `rail`) continue the same line.

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{App, FontWeight, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div, prelude::FluentBuilder as _, rems};

use super::{AgentMark, Tone, words};

#[derive(IntoElement)]
pub struct RailHead {
    actor: SharedString,
    meta: Option<SharedString>,
    why: Option<SharedString>,
}

/// The thread line's distance from the list's edge (13 px), as EventRow's.
const RAIL_INSET: f32 = 0.8667;
/// Half the mark's width: the mark is centred on the line (9 px).
const ON_LINE: f32 = 0.6;

impl RailHead {
    /// `actor` is the agent's name ("Claude Code").
    pub fn new(actor: impl Into<SharedString>) -> Self {
        Self { actor: actor.into(), meta: None, why: None }
    }

    /// The steps and time it covers ("steps 5–7 · 16:53").
    pub fn meta(mut self, meta: impl Into<SharedString>) -> Self {
        self.meta = Some(meta.into()).filter(|m: &SharedString| !m.is_empty());
        self
    }

    /// Why the agent did them, in the user's words ("Why: “…”").
    pub fn why(mut self, why: impl Into<SharedString>) -> Self {
        self.why = Some(why.into()).filter(|w: &SharedString| !w.is_empty());
        self
    }
}

impl RenderOnce for RailHead {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        v_flex()
            .ml(rems(RAIL_INSET))
            .pt_1()
            .pb_0p5()
            .pr_2()
            .border_l_2()
            .border_color(Tone::Agent.tint(cx))
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .child(div().flex_none().ml(rems(-ON_LINE)).child(AgentMark::new(self.actor.clone())))
                    .child(words(self.actor).flex_none().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(Tone::Agent.fg(cx)))
                    .children(self.meta.map(|m| words(m).min_w_0().truncate().text_xs().text_color(muted))),
            )
            .when_some(self.why, |d, why| d.child(words(why).pl(rems(ON_LINE)).text_xs().text_color(muted)))
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn a_thread_starts_with_the_agents_mark_name_steps_and_why(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| RailHead::new("Claude Code").meta("steps 5–7 · 16:53").why("Why: “find the refunds that are late”").into_any_element());
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("agent-mark-Claude Code").label(), Some("Claude Code"));
            assert_eq!(harness::labels(window), ["Claude Code", "steps 5–7 · 16:53", "CC", "Why: “find the refunds that are late”"]);
            assert!(harness::left_of(window, "agent-mark-Claude Code", "Claude Code"), "the mark leads the line");
        });
    }

    #[gpui_kit::test]
    fn without_a_reason_it_is_one_line(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| RailHead::new("Codex").meta("").why("").into_any_element());
        harness::look(cx, window, |window, _| {
            assert_eq!(harness::labels(window), ["Codex", "Co"]);
            assert!(harness::left_of(window, "agent-mark-Codex", "Codex"));
        });
    }
}
