//! IconButton: an icon-only command whose label is required (its tooltip
//! and accessible name), canvas component IconButton. Wraps the kit's
//! Button. Where it sits decides its look, here and nowhere else:
//!
//! | Role | Where | Look |
//! | --- | --- | --- |
//! | [`IconButton::new`] | inside an entry or a line of text (the answer `{ }`) | ghost, xsmall (20 px) |
//! | [`IconButton::in_header`] | a page or header command on its own (Release) | outline, small (26 px) |

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Icon, Selectable as _, Sizable as _};
use gpui_kit::{App, ClickEvent, IntoElement, RenderOnce, SharedString, Styled as _, Window, prelude::FluentBuilder as _};

use super::{OnClick, Tone};
use crate::AppIcon;

/// Where the button sits; each fixes its variant and size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Inline,
    Header,
}

#[derive(IntoElement)]
pub struct IconButton {
    id: SharedString,
    icon: AppIcon,
    label: SharedString,
    role: Role,
    tone: Tone,
    pressed: bool,
    expanded: Option<bool>,
    on_click: Option<OnClick>,
    focus: Option<gpui_kit::FocusHandle>,
}

impl IconButton {
    /// A command inside an entry or a line of text. `label` names what it
    /// does ("Exact answer"): the tooltip and what a screen reader says.
    pub fn new(id: impl Into<SharedString>, icon: AppIcon, label: impl Into<SharedString>) -> Self {
        Self { id: id.into(), icon, label: label.into(), role: Role::Inline, tone: Tone::Normal, pressed: false, expanded: None, on_click: None, focus: None }
    }

    /// A composite that shows the button only on hover or focus (EventRow)
    /// tracks its focus.
    pub(crate) fn track_focus(mut self, focus: &gpui_kit::FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    /// A page or header command that stands on its own ("Release Shop from
    /// Claude Code").
    pub fn in_header(id: impl Into<SharedString>, icon: AppIcon, label: impl Into<SharedString>) -> Self {
        Self { role: Role::Header, ..Self::new(id, icon, label) }
    }

    /// What the icon means (Danger for Release).
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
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

/// A popover's trigger (ConfirmPopover): open shows it pressed.
impl gpui_kit::component::Selectable for IconButton {
    fn selected(self, selected: bool) -> Self {
        self.pressed(selected)
    }

    fn is_selected(&self) -> bool {
        self.pressed
    }
}

impl RenderOnce for IconButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let button = Button::new(self.id)
            .icon(Icon::new(self.icon).text_color(self.tone.fg(cx)))
            .tooltip(self.label.clone())
            .accessibility_label(self.label)
            .selected(self.pressed);
        let button = match self.role {
            Role::Inline => button.ghost().xsmall(),
            Role::Header => button.outline().small(),
        };
        button
            .when_some(self.focus, |b, focus| b.track_focus(&focus))
            .when_some(self.expanded, |b, open| b.aria_expanded(open)).when_some(self.on_click, |b, f| b.on_click(move |e, w, cx| f(e, w, cx)))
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
            IconButton::in_header("release", AppIcon::Release, "Release Shop from Claude Code")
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
                .child(IconButton::new("answer-open", AppIcon::Answer, "Exact answer").pressed(true).expanded(true))
                .child(IconButton::new("answer-shut", AppIcon::Answer, "Exact answer").expanded(false))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let (open, shut) = (window.find("answer-open"), window.find("answer-shut"));
            // Pressed is the look of an open toggle; assistive technology
            // hears it as expanded (the kit's selected style isn't announced).
            assert_eq!((open.expanded(), shut.expanded()), (Some(true), Some(false)));
        });
    }

    /// The role decides the size: inline fits a 20 px line, a header
    /// command is the 26 px control.
    #[gpui_kit::test]
    fn where_it_sits_decides_its_size(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            gpui_kit::div()
                .child(IconButton::new("inline", AppIcon::Answer, "Exact answer"))
                .child(IconButton::in_header("header", AppIcon::Release, "Release"))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let (inline, header) = (window.find("inline").bounds().size, window.find("header").bounds().size);
            assert!(inline.height < header.height, "inline {inline:?} is smaller than header {header:?}");
            assert_eq!(inline.width, inline.height, "square");
            assert_eq!(header.width, header.height, "square");
        });
    }
}
