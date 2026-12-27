//! ConfirmPopover: a destructive command's confirmation, anchored to its
//! button (canvas component ConfirmPopover): the object and verb as the
//! title ("Release Shop from Claude Code?"), each consequence on its own
//! line (strong when it changes what the user has), Cancel and the danger
//! button. Cancel holds the focus, so Return never confirms; Esc or a click
//! outside closes. Wraps the kit's Popover (anchored top right).

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{App, ClickEvent, FocusHandle, FontWeight, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div, rems};

use crate::system::{IconButton, OnClick, words};
use crate::{AppIcon, PopupTrigger as _};

type OnOpenChange = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// What opens the confirmation: an icon button, or a worded one
/// ("Release…", phase 20's panel header).
enum Trigger {
    Icon(IconButton),
    Button(Button),
    /// Unseen, only a place: nothing to press.
    Nothing(Button),
}

#[derive(IntoElement)]
pub struct ConfirmPopover {
    id: SharedString,
    title: SharedString,
    trigger: Trigger,
    lines: Vec<(SharedString, bool)>,
    confirm: (SharedString, AppIcon),
    cancel: SharedString,
    over: bool,
    open: bool,
    on_open_change: Option<OnOpenChange>,
    on_confirm: Option<OnClick>,
}

impl ConfirmPopover {
    /// `title` names the object and the verb, with a question mark.
    pub fn new(id: impl Into<SharedString>, title: impl Into<SharedString>, trigger: IconButton) -> Self {
        Self { id: id.into(), title: title.into(), trigger: Trigger::Icon(trigger), lines: Vec::new(), confirm: ("Confirm".into(), AppIcon::Warning), cancel: "Cancel".into(), over: false, open: false, on_open_change: None, on_confirm: None }
    }

    /// The same confirmation opened by a worded button ("Release…").
    pub fn with_button(id: impl Into<SharedString>, title: impl Into<SharedString>, trigger: Button) -> Self {
        Self { trigger: Trigger::Button(trigger), ..Self::new(id, title, IconButton::new("unused", AppIcon::Warning, "")) }
    }

    /// Phase 21b: opened from a menu item (the Agent panel's ⋯ › Release…),
    /// with no button of its own: it shows anchored where it is placed
    /// (the caller puts it at the menu's button), opened by [`Self::open`].
    pub fn anchored(id: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        let id: SharedString = id.into();
        let anchor = Button::new(SharedString::from(format!("{id}-anchor"))).ghost().xsmall().w_0().h_0().p_0().border_0().invisible();
        Self { trigger: Trigger::Nothing(anchor), ..Self::new(id, title, IconButton::new("unused", AppIcon::Warning, "")) }
    }

    /// A consequence, in plain words.
    pub fn line(mut self, text: impl Into<SharedString>) -> Self {
        self.lines.push((text.into(), false));
        self
    }

    /// A consequence that changes what the user has (in the foreground).
    pub fn strong_line(mut self, text: impl Into<SharedString>) -> Self {
        self.lines.push((text.into(), true));
        self
    }

    /// The danger button's verb and icon ("Release connection", Release).
    pub fn confirm(mut self, label: impl Into<SharedString>, icon: AppIcon) -> Self {
        self.confirm = (label.into(), icon);
        self
    }

    /// The quiet button's words, in place of "Cancel" ("Keep editing"). It
    /// still holds the focus.
    pub fn cancel(mut self, label: impl Into<SharedString>) -> Self {
        self.cancel = label.into();
        self
    }

    /// It opens over its button, which stands at the foot of a panel.
    pub fn over(mut self) -> Self {
        self.over = true;
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    /// The trigger, Cancel, Esc or a click outside asks to open or close.
    pub fn on_open_change(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_open_change = Some(Rc::new(handler));
        self
    }

    pub fn on_confirm(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_confirm = Some(Rc::new(handler));
        self
    }

    /// The Cancel button's id ("{id}-cancel") and the confirm's ("{id}-confirm").
    pub fn part(id: &str, part: &str) -> SharedString {
        format!("{id}-{part}").into()
    }
}

impl RenderOnce for ConfirmPopover {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let cancel_focus: FocusHandle = window.use_keyed_state(ConfirmPopover::part(&self.id, "cancel-focus"), cx, |_, cx| cx.focus_handle()).read(cx).clone();
        // Opened from elsewhere (the strip's "Release connection…"), not by
        // its trigger: Cancel takes the focus all the same, once it shows.
        let was_open = window.use_keyed_state(ConfirmPopover::part(&self.id, "was-open"), cx, |_, _| false);
        if self.open && !*was_open.read(cx) && !cancel_focus.is_focused(window) {
            let focus = cancel_focus.clone();
            window.defer(cx, move |window, cx| focus.focus(window, cx));
        }
        was_open.update(cx, |was, _| *was = self.open);
        let (cancel_id, confirm_id) = (ConfirmPopover::part(&self.id, "cancel"), ConfirmPopover::part(&self.id, "confirm"));
        let title = self.title;
        let title_id = ConfirmPopover::part(&self.id, "title");
        let line_id = self.id.clone();
        let lines = Rc::new(self.lines);
        let (confirm_label, confirm_icon) = self.confirm;
        let on_confirm = self.on_confirm;
        let cancel_label = self.cancel;
        let close = self.on_open_change.clone();
        let focus = cancel_focus.clone();
        let anchor = if self.over { gpui_kit::Anchor::BottomRight } else { gpui_kit::Anchor::TopRight };
        let popover = Popover::new(self.id).anchor(anchor).open(self.open).track_focus(&cancel_focus);
        let popover = match self.trigger {
            Trigger::Icon(icon) => popover.trigger(icon),
            Trigger::Button(button) => popover.trigger(button.opens_a_popup()),
            Trigger::Nothing(anchor) => popover.trigger(anchor),
        };
        let popover = popover
            .content(move |_, _, cx| {
                let theme = cx.theme().clone();
                let (close, confirm) = (close.clone(), on_confirm.clone());
                v_flex()
                    .w(rems(18.))
                    .gap_2()
                    .child(words(title.clone()).id(title_id.clone()).text_sm().font_weight(FontWeight::MEDIUM))
                    .child(v_flex().gap_1().children(lines.iter().enumerate().map(|(i, (text, strong))| {
                        h_flex()
                            .items_start()
                            .gap_2()
                            .child(div().flex_none().mt(rems(0.4375)).size_1().rounded_full().bg(theme.muted_foreground))
                            .child(words(text.clone()).id(ConfirmPopover::part(&line_id, &format!("line-{i}"))).flex_1().min_w_0().text_xs().text_color(if *strong { theme.foreground } else { theme.muted_foreground }))
                    })))
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .child(Button::new(cancel_id.clone()).outline().small().label(cancel_label.clone()).track_focus(&focus).on_click(move |_, window, cx| {
                                if let Some(close) = &close {
                                    close(false, window, cx);
                                }
                            }))
                            .child(Button::new(confirm_id.clone()).danger().small().icon(Icon::new(confirm_icon)).label(confirm_label.clone()).on_click(move |e, window, cx| {
                                if let Some(confirm) = &confirm {
                                    confirm(e, window, cx);
                                }
                            })),
                    )
            });
        match self.on_open_change {
            Some(change) => popover.on_open_change(move |open, window, cx| change(*open, window, cx)),
            None => popover,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::{Tone, harness};

    #[gpui_kit::test]
    fn it_opens_from_its_button_with_cancel_focused(cx: &mut TestAppContext) {
        let open = Rc::new(Cell::new(false));
        let confirmed = Rc::new(Cell::new(0));
        let (state, done) = (open.clone(), confirmed.clone());
        let window = harness::mount(cx, move |_, _| {
            let (set, done) = (state.clone(), done.clone());
            ConfirmPopover::new("release-confirm", "Release Shop from Claude Code?", IconButton::in_header("release", AppIcon::Release, "Release Shop from Claude Code").tone(Tone::Danger))
                .strong_line("Its terminal Terminal 2 becomes yours. Nothing in it is closed.")
                .line("Claude Code is told you released it.")
                .confirm("Release connection", AppIcon::Release)
                .cancel("Keep it")
                .open(state.get())
                .on_open_change(move |to, _, _| set.set(to))
                .on_confirm(move |_, _, _| done.set(done.get() + 1))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| assert!(window.try_find("release-confirm-cancel").is_none(), "closed"));
        harness::act(cx, window, |window, cx| window.click("release", cx));
        assert!(open.get(), "the button asks to open");
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("release-confirm-cancel").focused(), Some(true), "Cancel holds the focus");
            let labels = harness::labels(window);
            assert!(labels.contains(&"Release Shop from Claude Code?".to_string()), "{labels:?}");
            assert!(labels.contains(&"Claude Code is told you released it.".to_string()), "{labels:?}");
            assert_eq!(window.find("release-confirm-cancel").label(), Some("Keep it"), "the quiet button's own words");
        });
        harness::act(cx, window, |window, cx| window.click("release-confirm-confirm", cx));
        assert_eq!(confirmed.get(), 1);
        // Return goes to Cancel, which holds the focus: it closes, never confirms.
        harness::act(cx, window, |window, cx| window.press("enter", cx));
        assert_eq!(confirmed.get(), 1, "Return never confirms");
        assert!(!open.get(), "Return on Cancel asks to close");
    }
}
