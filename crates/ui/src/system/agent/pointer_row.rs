//! PointerRow: where the user is waited for, one click away ("Waiting for
//! you in Terminal 2 ›"), canvas component PointerRow. A full-width row on
//! its tone's tint; the text truncates; a trailing ›. It decides nothing:
//! the only prompt is the tab's. Built on the kit's base Button (focus,
//! keyboard, role), since a kit Button sizes to its label and centres it.

use std::rc::Rc;

use gpui_kit::base::Button;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{App, ClickEvent, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, prelude::FluentBuilder as _};

use crate::system::{OnClick, Tone, words};
use crate::AppIcon;

#[derive(IntoElement)]
pub struct PointerRow {
    id: SharedString,
    text: SharedString,
    icon: AppIcon,
    tone: Tone,
    on_click: Option<OnClick>,
}

impl PointerRow {
    pub fn new(id: impl Into<SharedString>, text: impl Into<SharedString>) -> Self {
        Self { id: id.into(), text: text.into(), icon: AppIcon::Lasts, tone: Tone::Warning, on_click: None }
    }

    /// Lasts (a clock) by default.
    pub fn icon(mut self, icon: AppIcon) -> Self {
        self.icon = icon;
        self
    }

    /// Warning by default.
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    /// Goes there: the tab to the front, its prompt focused.
    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for PointerRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let fg = self.tone.fg(cx);
        // The kit's own hover, as lists and rows hover.
        let hover = cx.theme().list_hover;
        Button::new(self.id)
            .accessibility_label(self.text.clone())
            .w_full()
            .h_6()
            .justify_start()
            .gap_1p5()
            .px_2()
            .rounded(cx.theme().radius)
            .bg(self.tone.tint(cx))
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .child(Icon::new(self.icon).xsmall().text_color(fg))
            .child(words(self.text).flex_1().min_w_0().truncate().text_xs().font_weight(FontWeight::MEDIUM).text_color(fg))
            .child(words("›").text_xs().text_color(fg))
            .when_some(self.on_click, |b, f| b.on_click(move |e, w, cx| f(e, w, cx)))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn it_points_and_goes_there(cx: &mut TestAppContext) {
        let clicks = Rc::new(Cell::new(0));
        let seen = clicks.clone();
        let window = harness::mount(cx, move |_, _| {
            let seen = seen.clone();
            PointerRow::new("wait-7", "Waiting for you in Terminal 2").on_click(move |_, _, _| seen.set(seen.get() + 1)).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let row = window.find("wait-7");
            assert_eq!(row.label(), Some("Waiting for you in Terminal 2"));
            assert_eq!(row.role(), Some(gpui_kit::Role::Button));
        });
        harness::act(cx, window, |window, cx| window.click("wait-7", cx));
        assert_eq!(clicks.get(), 1);
    }
}
