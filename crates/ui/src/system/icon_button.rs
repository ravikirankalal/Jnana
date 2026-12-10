//! IconButton: an icon-only command whose label is required (its tooltip
//! and accessible name), canvas component IconButton. Wraps the kit's
//! Button (ghost by default, or outline; small, or xsmall to fit a 20 px
//! text line).

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Icon, Selectable as _, Sizable as _};
use gpui_kit::{App, ClickEvent, IntoElement, RenderOnce, SharedString, Styled as _, Window, prelude::FluentBuilder as _};

use super::{OnClick, Tone};
use crate::AppIcon;

#[derive(IntoElement)]
pub struct IconButton {
    id: SharedString,
    icon: AppIcon,
    label: SharedString,
    outline: bool,
    tone: Tone,
    xsmall: bool,
    pressed: bool,
    expanded: Option<bool>,
    on_click: Option<OnClick>,
}

impl IconButton {
    /// `label` names what it does ("Release Shop from Claude Code"): the
    /// tooltip and what a screen reader says.
    pub fn new(id: impl Into<SharedString>, icon: AppIcon, label: impl Into<SharedString>) -> Self {
        Self { id: id.into(), icon, label: label.into(), outline: false, tone: Tone::Normal, xsmall: false, pressed: false, expanded: None, on_click: None }
    }

    /// Bordered: a command that stands on its own (Release).
    pub fn outline(mut self) -> Self {
        self.outline = true;
        self
    }

    /// Borderless (the default): a command inside a row.
    pub fn ghost(mut self) -> Self {
        self.outline = false;
        self
    }

    /// What the icon means (Danger for Release).
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    /// Fits a line of text (20 px), for a button inside an entry.
    pub fn xsmall(mut self) -> Self {
        self.xsmall = true;
        self
    }

    /// Shown pressed: what it opens is open.
    pub fn pressed(mut self, pressed: bool) -> Self {
        self.pressed = pressed;
        self
    }

    /// It opens and closes something: whether that is open (aria-expanded).
    pub fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = Some(expanded);
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for IconButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let button = Button::new(self.id)
            .icon(Icon::new(self.icon).text_color(self.tone.fg(cx)))
            .tooltip(self.label.clone())
            .accessibility_label(self.label)
            .selected(self.pressed);
        let button = if self.outline { button.outline() } else { button.ghost() };
        let button = if self.xsmall { button.xsmall() } else { button.small() };
        button.when_some(self.expanded, |b, open| b.aria_expanded(open)).when_some(self.on_click, |b, f| b.on_click(move |e, w, cx| f(e, w, cx)))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{ParentElement as _, TestAppContext};

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn its_label_names_it_and_a_click_reaches_it(cx: &mut TestAppContext) {
        let clicks = Rc::new(Cell::new(0));
        let seen = clicks.clone();
        let window = harness::mount(cx, move |_, _| {
            let seen = seen.clone();
            IconButton::new("release", AppIcon::Release, "Release Shop from Claude Code")
                .outline()
                .tone(Tone::Danger)
                .on_click(move |_, _, _| seen.set(seen.get() + 1))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let b = window.find("release");
            assert_eq!(b.label(), Some("Release Shop from Claude Code"));
            assert_eq!(b.expanded(), None, "it opens nothing");
        });
        harness::act(cx, window, |window, cx| window.click("release", cx));
        assert_eq!(clicks.get(), 1);
    }

    #[gpui_kit::test]
    fn a_toggle_says_whether_it_is_open(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            gpui_kit::div()
                .child(IconButton::new("answer-open", AppIcon::Answer, "Exact answer").xsmall().pressed(true).expanded(true))
                .child(IconButton::new("answer-shut", AppIcon::Answer, "Exact answer").xsmall().expanded(false))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let (open, shut) = (window.find("answer-open"), window.find("answer-shut"));
            // Pressed is the look of an open toggle; assistive technology
            // hears it as expanded (the kit's selected style isn't announced).
            assert_eq!((open.expanded(), shut.expanded()), (Some(true), Some(false)));
        });
    }
}
