//! HoldLine: what an agent holds and since when ("Holds Shop since
//! 16:40 · 1 terminal, nothing else open"), with Release on its right
//! (canvas component HoldLine). Release is a ConfirmPopover on a header
//! IconButton: nothing is released without its confirmation.

use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{App, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div, rems};

use crate::system::{ConfirmPopover, words};
use crate::AppIcon;

#[derive(IntoElement)]
pub struct HoldLine {
    id: SharedString,
    line: SharedString,
    sub: SharedString,
    release: Option<ConfirmPopover>,
}

impl HoldLine {
    /// `id` is unique per line; its words derive theirs from it.
    pub fn new(id: impl Into<SharedString>, line: impl Into<SharedString>, sub: impl Into<SharedString>) -> Self {
        Self { id: id.into(), line: line.into(), sub: sub.into(), release: None }
    }

    /// Release, with its confirmation (on a header IconButton).
    pub fn release(mut self, confirm: ConfirmPopover) -> Self {
        self.release = Some(confirm);
        self
    }
}

impl RenderOnce for HoldLine {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        h_flex()
            .w_full()
            .items_center()
            .gap_2()
            .pt_2()
            .border_t_1()
            .border_color(theme.border)
            .child(div().flex_none().w(rems(0.75)).flex().justify_center().child(Icon::new(AppIcon::Hold).xsmall().text_color(theme.muted_foreground)))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(words(self.line).id(SharedString::from(format!("{}-line", self.id))).w_full().text_sm())
                    .child(words(self.sub).id(SharedString::from(format!("{}-sub", self.id))).w_full().text_xs().text_color(theme.muted_foreground)),
            )
            .children(self.release.map(|r| div().flex_none().child(r)))
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::{IconButton, Tone, harness};

    #[gpui_kit::test]
    fn it_says_what_is_held_and_offers_release(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            HoldLine::new("hold", "Holds Shop since 16:40", "1 terminal, nothing else open")
                .release(ConfirmPopover::new("release-confirm", "Release Shop from Claude Code?", IconButton::in_header("release", AppIcon::Release, "Release Shop from Claude Code").tone(Tone::Danger)))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(harness::labels(window), ["Holds Shop since 16:40", "1 terminal, nothing else open"]);
            assert_eq!(window.find("release").label(), Some("Release Shop from Claude Code"));
        });
        let window = harness::mount(cx, |_, _| HoldLine::new("hold", "Holds Shop until 15:17", "Its terminals wait for it").into_any_element());
        harness::look(cx, window, |window, _| assert!(window.try_find("release").is_none(), "no Release without one"));
    }
}
