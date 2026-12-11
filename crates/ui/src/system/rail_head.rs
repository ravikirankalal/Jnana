//! RailHead: the head of one agent's thread in the log (canvas component
//! RailHead). The agent's mark sits on the thread line, then its name, the
//! steps and time it covers, and on its own line why it did them. The
//! entries under it (EventRow `rail`) continue the same line.

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{App, FontWeight, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div, prelude::FluentBuilder as _, rems};

use super::{AgentMark, Tone, words};

#[derive(IntoElement)]
pub struct RailHead {
    id: SharedString,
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
    /// `id` is unique per head (a log has several heads of one agent); its
    /// mark and words derive theirs from it.
    pub fn new(id: impl Into<SharedString>, actor: impl Into<SharedString>) -> Self {
        Self { id: id.into(), actor: actor.into(), meta: None, why: None }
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
        let id = |part: &str| SharedString::from(format!("{}-{part}", self.id));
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
                    .child(div().flex_none().ml(rems(-ON_LINE)).child(AgentMark::new(id("mark"), self.actor.clone())))
                    .child(words(self.actor.clone()).id(id("actor")).flex_none().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(Tone::Agent.fg(cx)))
                    .children(self.meta.map(|m| words(m).id(id("meta")).min_w_0().truncate().text_xs().text_color(muted))),
            )
            .when_some(self.why, |d, why| d.child(words(why).id(id("why")).pl(rems(ON_LINE)).text_xs().text_color(muted)))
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
        let window = harness::mount(cx, |_, _| RailHead::new("head-1", "Claude Code").meta("steps 5–7 · 16:53").why("Why: “find the refunds that are late”").into_any_element());
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("head-1-mark").label(), Some("Claude Code"));
            assert_eq!(harness::labels(window), ["Claude Code", "steps 5–7 · 16:53", "CC", "Why: “find the refunds that are late”"]);
            assert!(harness::left_of(window, "head-1-mark", "Claude Code"), "the mark leads the line");
        });
    }

    #[gpui_kit::test]
    fn without_a_reason_it_is_one_line(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| RailHead::new("head-1", "Codex").meta("").why("").into_any_element());
        harness::look(cx, window, |window, _| {
            assert_eq!(harness::labels(window), ["Codex", "Co"]);
            assert!(harness::left_of(window, "head-1-mark", "Codex"));
        });
    }

    /// QA crash (69162a6): two heads of one agent in one list, with the
    /// same words, drew two a11y nodes with one id. Each head's id keeps
    /// its mark and words apart.
    #[gpui_kit::test]
    fn two_heads_of_one_agent_draw_side_by_side(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            gpui_kit::component::v_flex()
                .child(RailHead::new("head-1", "Claude Code").meta("steps 1–2").why("Why: same"))
                .child(RailHead::new("head-2", "Claude Code").meta("steps 1–2").why("Why: same"))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(harness::labels(window).iter().filter(|l| *l == "CC").count(), 2);
            assert_eq!(window.find("head-2-mark").label(), Some("Claude Code"));
        });
    }
}
