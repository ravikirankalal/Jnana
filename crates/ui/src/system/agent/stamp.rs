//! Stamp: what the user did, set apart from what the agent did ("You
//! allowed it at 16:41:18, in Terminal 2."), canvas component Stamp: a
//! foreground rule on the left, the page's background, the You icon.

use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::{App, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, rems};

use crate::system::words;
use crate::AppIcon;

#[derive(IntoElement)]
pub struct Stamp {
    id: SharedString,
    text: SharedString,
}

impl Stamp {
    /// `id` is unique per stamp (its row's id with a suffix): two stamps
    /// may say the same words.
    pub fn new(id: impl Into<SharedString>, text: impl Into<SharedString>) -> Self {
        Self { id: id.into(), text: text.into() }
    }
}

impl RenderOnce for Stamp {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        h_flex()
            .w_full()
            .items_start()
            .gap_1p5()
            .px_2()
            .py_0p5()
            .border_l_2()
            .border_color(theme.foreground)
            .rounded_r(theme.radius)
            .bg(theme.background)
            .child(Icon::new(AppIcon::You).xsmall().mt(rems(0.1875)).text_color(theme.foreground))
            .child(words(self.text).id(self.id).flex_1().min_w_0().text_xs().text_color(theme.foreground))
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn it_says_what_you_did(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| Stamp::new("stamp", "You allowed it at 16:41:18, in Terminal 2.").into_any_element());
        harness::look(cx, window, |window, _| assert_eq!(harness::labels(window), ["You allowed it at 16:41:18, in Terminal 2."]));
    }

    /// Two stamps with the same words, side by side: one node each.
    #[gpui_kit::test]
    fn two_stamps_with_the_same_words(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            gpui_kit::component::v_flex().child(Stamp::new("stamp-1", "You allowed it.")).child(Stamp::new("stamp-2", "You allowed it.")).into_any_element()
        });
        harness::look(cx, window, |window, _| assert_eq!(harness::labels(window), ["You allowed it.", "You allowed it."]));
    }
}
