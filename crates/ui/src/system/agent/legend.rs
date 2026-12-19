//! Legend: the key under the log (canvas component Legend): each agent's
//! mark and name, the Stamp's look for your answers, and Jnana's own lines.

use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::{App, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div, rems};

use crate::system::{AgentMark, words};
use crate::AppIcon;

#[derive(IntoElement)]
pub struct Legend {
    id: SharedString,
    agents: Vec<SharedString>,
}

impl Legend {
    /// `id` is unique per legend; its marks and words derive theirs.
    pub fn new(id: impl Into<SharedString>, agents: impl IntoIterator<Item = impl Into<SharedString>>) -> Self {
        Self { id: id.into(), agents: agents.into_iter().map(Into::into).collect() }
    }
}

impl RenderOnce for Legend {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let muted = theme.muted_foreground;
        let id = |part: String| SharedString::from(format!("{}-{part}", self.id));
        h_flex()
            .w_full()
            .flex_wrap()
            .gap_x_3()
            .gap_y_1()
            .px(rems(0.875))
            .py_2()
            .border_t_1()
            .border_color(theme.border)
            .children(self.agents.into_iter().enumerate().map(|(i, agent)| {
                h_flex().gap_1p5().child(AgentMark::new(id(format!("mark-{i}")), agent.clone())).child(words(agent).id(id(format!("agent-{i}"))).text_xs().text_color(muted))
            }))
            .child(
                h_flex()
                    .gap_1p5()
                    .child(div().flex_none().w(rems(0.6667)).h_3().border_l_2().border_color(theme.foreground).bg(theme.background))
                    .child(words("Your answer").id(id("you".into())).text_xs().text_color(muted)),
            )
            .child(h_flex().gap_1p5().child(Icon::new(AppIcon::Database).xsmall().text_color(muted)).child(words("Jnana, for the agent").id(id("jnana".into())).text_xs().text_color(muted)))
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn it_keys_each_agent_your_answers_and_jnana(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| Legend::new("legend", ["Claude Code", "Codex"]).into_any_element());
        harness::look(cx, window, |window, _| {
            let mut labels = harness::labels(window);
            labels.sort();
            // The marks are bot faces now (phase 19): only the words are labels.
            assert_eq!(labels, ["Claude Code", "Codex", "Jnana, for the agent", "Your answer"]);
        });
    }
}
