//! PanelBar: the top row of a list panel (phase 21b, canvas "Jnana phase
//! 21b: panel headers", approved 14 Dec 2026, Plan item 1 and the H1
//! header treatment). A 32 px row on the chrome surface (`title_bar`) with
//! a hairline under it: the panel's name (14 px semibold, foreground),
//! then at the row's end a Filter button and the panel's own buttons. The
//! name starts on the rows' left line (1 rem in) and the last button's glyph
//! is centred on the right-edge line (board "connections-rows").
//!
//! The filter field shows only when asked for: Filter, or ⌘F with focus in
//! the panel ([`FocusPanelFilter`]), opens a kit Input (small, cleanable,
//! a Filter prefix) over the name, focused. Esc or clearing it folds it
//! back; while it holds text it stays open, focus elsewhere or not, so a
//! filtered list always shows its filter. ⌘F in the open field selects its
//! text. Same at every width.
//!
//! The panel keeps its own [`InputState`] (and its subscription that
//! filters the list); [`PanelFilter`] adds when the field shows:
//!
//! ```ignore
//! let input = cx.new(|cx| InputState::new(window, cx).placeholder("Filter files and queries"));
//! let filter = cx.new(|cx| PanelFilter::new(input.clone(), window, cx));
//! filter.update(cx, |f, _| f.return_focus_to(list_focus.clone()));
//! cx.observe(&filter, |_, _, cx| cx.notify()).detach(); // redraw when it opens or folds
//! // render: the panel's root carries its key context ("ScriptsTree") and
//! //   .on_action(move |_: &FocusPanelFilter, window, cx| filter.update(cx, |f, cx| f.show(window, cx)))
//! PanelBar::new("scripts-bar", "Scripts", &filter).action(add_button).action(refresh_button)
//! ```
//!
//! For a smaller place (the Agent panel's hold line), the two halves alone,
//! xsmall: [`panel_filter_button`] and [`PanelFilterField`].

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Size, h_flex};
use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable as _, FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton,
    ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, rems,
};
use gpui_kit::component::tooltip::Tooltip;

use crate::AppIcon;
use crate::actions::FocusPanelFilter;

/// The open field's key context: ⌘F there selects its text (bound on
/// `PanelFilter > Input`, after the kit Input's own Search, actions.rs).
pub const PANEL_FILTER_CONTEXT: &str = "PanelFilter";

/// Whether a panel's filter field shows, over the panel's own input.
pub struct PanelFilter {
    input: Entity<InputState>,
    open: bool,
    return_focus: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    _subscription: Subscription,
}

impl PanelFilter {
    /// `input` is the panel's filter input: the panel still filters from
    /// its value, as before.
    pub fn new(input: Entity<InputState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe_in(&input, window, |this: &mut Self, input, event: &InputEvent, window, cx| match event {
            // Focus left an empty field: it folds. With text it stays.
            InputEvent::Blur if input.read(cx).value().is_empty() => this.set_open(false, cx),
            // Emptied with focus elsewhere (a panel cleared it): it folds.
            // The field's own ✕ folds through `fold` (PanelFilterField).
            InputEvent::Change if input.read(cx).value().is_empty() && !input.read(cx).focus_handle(cx).is_focused(window) => {
                this.set_open(false, cx)
            }
            _ => cx.notify(),
        });
        Self { input, open: false, return_focus: None, _subscription: subscription }
    }

    /// Where focus goes when Esc folds the field (the panel's list).
    pub fn return_focus_to(&mut self, focus: FocusHandle) {
        self.return_focus = Some(Rc::new(move |window, cx| focus.focus(window, cx)));
    }

    /// The same, for a list without a public focus handle (the kit Tree:
    /// `TreeState::focus`).
    pub fn on_fold(&mut self, focus: impl Fn(&mut Window, &mut App) + 'static) {
        self.return_focus = Some(Rc::new(focus));
    }

    /// The panel's input.
    pub fn input(&self) -> &Entity<InputState> {
        &self.input
    }

    /// Whether the field shows (asked for, or holding text).
    pub fn is_open(&self, cx: &App) -> bool {
        self.open || !self.input.read(cx).value().is_empty()
    }

    /// Filter, or ⌘F: shows the field, focused, its text selected (so ⌘F
    /// in the open field selects its text).
    pub fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = true;
        cx.notify();
        self.input.update(cx, |i, cx| {
            i.focus(window, cx);
            i.select_all(window, cx);
        });
    }

    /// Esc: clears the field (the list shows everything again), folds it,
    /// and gives focus back to the panel.
    pub fn fold(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.input.read(cx).value().is_empty() {
            self.input.update(cx, |i, cx| i.clean(window, cx));
        }
        self.set_open(false, cx);
        if let Some(focus) = self.return_focus.clone() {
            focus(window, cx);
        }
    }

    /// A click on the bar's name: focus goes to the panel's list, so the
    /// panel's keys (⌘F) keep working.
    pub fn focus_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(focus) = self.return_focus.clone() {
            focus(window, cx);
        }
    }

    /// Clears and folds the field, focus untouched (a step brought forward
    /// from elsewhere must show).
    pub fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.input.read(cx).value().is_empty() {
            self.input.update(cx, |i, cx| i.clean(window, cx));
        }
        self.set_open(false, cx);
    }

    fn set_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.open = open;
        cx.notify();
    }
}

/// The panel's top row: name, Filter, the panel's buttons.
#[derive(IntoElement)]
pub struct PanelBar {
    id: SharedString,
    name: SharedString,
    filter: Entity<PanelFilter>,
    disabled: bool,
    filters: Option<SharedString>,
    actions: Vec<AnyElement>,
}

impl PanelBar {
    /// `id` is unique per panel ("scripts-bar"); its parts derive theirs
    /// from it (`{id}-name`, `{id}-filter`, `{id}-field`).
    pub fn new(id: impl Into<SharedString>, name: impl Into<SharedString>, filter: &Entity<PanelFilter>) -> Self {
        Self { id: id.into(), name: name.into(), filter: filter.clone(), disabled: false, filters: None, actions: Vec::new() }
    }

    /// What the panel's filter narrows ("tables"): the button is named
    /// "Filter tables", so that no two in sight are called the same.
    pub fn filters(mut self, what: impl Into<SharedString>) -> Self {
        self.filters = Some(what.into());
        self
    }

    /// Nothing to filter (not connected): the Filter button rests disabled.
    pub fn filter_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// One of the panel's own buttons, after Filter (make it with
    /// [`crate::bar_icon_button`]).
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }
}

impl RenderOnce for PanelBar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (chrome, border, fg) = (theme.title_bar, theme.border, theme.foreground);
        let open = self.filter.read(cx).is_open(cx);
        h_flex()
            .id(self.id.clone())
            .flex_none()
            .w_full()
            .h(crate::BAR_HEIGHT)
            .items_center()
            .gap(rems(0.25))
            // The panel's three lines (board "connections-rows"): the name
            // starts on the left line (the marks' column, 1 rem in); the last
            // button's glyph is centred on the right line (the edge column,
            // its centre 1.5 rem in: a 1.6 rem button, so 0.7 rem of padding).
            .pl(rems(1.))
            .pr(rems(0.7))
            .bg(chrome)
            .border_b_1()
            .border_color(border)
            .map(|row| {
                if open {
                    row.child(div().flex_1().min_w_0().child(PanelFilterField::new(format!("{}-field", self.id), &self.filter)))
                } else {
                    let name = self.name.clone();
                    let tip = name.clone();
                    let focus = self.filter.clone();
                    // The name and the space after it: a click there keeps
                    // focus in the panel (its list), so ⌘F still answers.
                    row.child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .items_center()
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                focus.update(cx, |f, cx| f.focus_panel(window, cx));
                                // A focusable ancestor (the workspace) would
                                // take the focus next, on the same mouse down
                                // (GPUI's track_focus listener): prevent it.
                                window.prevent_default();
                            })
                            .child(
                                div()
                                    .id(SharedString::from(format!("{}-name", self.id)))
                                    .test_support()
                                    .aria_label(name.clone())
                                    .flex_initial()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(rems(14. / 15.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    // The whole name when it truncates ("Connecti…").
                                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                                    .child(name),
                            ),
                    )
                    .child({
                        let filter = self.filter.clone();
                        let said: SharedString = self.filters.as_ref().map_or_else(|| "Filter".into(), |what| format!("Filter {what}").into());
                        crate::system::IconButton::in_bar(format!("{}-filter", self.id), AppIcon::Filter, said)
                            .shortcut(Box::new(FocusPanelFilter), None)
                            .when(self.disabled, |b| b.disabled_because("nothing to filter"))
                            .on_click(move |_, window, cx| filter.update(cx, |f, cx| f.show(window, cx)))
                    })
                }
            })
            .children(self.actions)
    }
}

/// The Filter button: shows the field. `Size::XSmall` for the Agent
/// panel's hold line (a 20 px ghost button, 14 px glyph); otherwise the
/// bar's (16 px glyph, as every bar button).
pub fn panel_filter_button(id: impl Into<SharedString>, filter: &Entity<PanelFilter>, what: &str, size: Size) -> Button {
    let filter = filter.clone();
    let said = SharedString::from(format!("Filter {what}"));
    let id: SharedString = id.into();
    let button = match size {
        Size::XSmall => Button::new(id).ghost().xsmall().child(Icon::new(AppIcon::Filter).size(rems(14. / 15.))).p_0().size(rems(20. / 15.)),
        _ => crate::bar_icon_button(id, AppIcon::Filter),
    };
    button
        .accessibility_label(said.clone())
        .tooltip_with_action(said, &FocusPanelFilter, None)
        .on_click(move |_, window, cx| filter.update(cx, |f, cx| f.show(window, cx)))
}

/// The open field: the kit Input with a Filter prefix and, while it holds
/// text, a ✕ that folds it like Esc; ⌘F selects its text.
#[derive(IntoElement)]
pub struct PanelFilterField {
    id: SharedString,
    filter: Entity<PanelFilter>,
    size: Size,
}

impl PanelFilterField {
    /// Small, as in the PanelBar row.
    pub fn new(id: impl Into<SharedString>, filter: &Entity<PanelFilter>) -> Self {
        Self { id: id.into(), filter: filter.clone(), size: Size::Small }
    }

    /// The Agent panel's hold line: the kit's 20 px xsmall Input.
    pub fn xsmall(mut self) -> Self {
        self.size = Size::XSmall;
        self
    }
}

impl RenderOnce for PanelFilterField {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let input = self.filter.read(cx).input().clone();
        let (on_esc, on_find, on_clear) = (self.filter.clone(), self.filter.clone(), self.filter.clone());
        let prefix = match self.size {
            Size::XSmall => Icon::new(AppIcon::Filter).xsmall(),
            _ => Icon::new(AppIcon::Filter).small(),
        };
        // Its own ✕ in place of the kit's (which only empties the field):
        // clearing folds it like Esc and gives the list the focus back.
        let clear = (!input.read(cx).value().is_empty()).then(|| {
            Button::new(SharedString::from(format!("{}-clear", self.id)))
                .ghost()
                .xsmall()
                .icon(AppIcon::Close)
                .accessibility_label("Clear")
                .tooltip("Clear")
                .on_click(move |_, window, cx| on_clear.update(cx, |f, cx| f.fold(window, cx)))
        });
        div()
            .key_context(PANEL_FILTER_CONTEXT)
            .w_full()
            .min_w_0()
            .capture_key_down(move |e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "escape" && !e.keystroke.modifiers.modified() {
                    window.prevent_default();
                    cx.stop_propagation();
                    on_esc.update(cx, |f, cx| f.fold(window, cx));
                }
            })
            .on_action(move |_: &FocusPanelFilter, window, cx| on_find.update(cx, |f, cx| f.show(window, cx)))
            .child(Input::new(&input).id(self.id).with_size(self.size).prefix(prefix.text_color(muted)).when_some(clear, |field, clear| field.suffix(clear)))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, TestAppContext};

    use super::*;
    use crate::system::harness;

    /// QA 21b: a click on the bar's name keeps the focus in the panel (its
    /// list), even under a focusable ancestor (the workspace), so ⌘F still
    /// answers.
    #[gpui_kit::test]
    fn a_click_on_the_name_gives_the_list_the_focus(cx: &mut TestAppContext) {
        type Parts = (Entity<PanelFilter>, FocusHandle, FocusHandle);
        let parts: Rc<RefCell<Option<Parts>>> = Rc::default();
        let made = parts.clone();
        let window = harness::mount(cx, move |window, cx| {
            let (filter, list, outer) = made
                .borrow_mut()
                .get_or_insert_with(|| {
                    let input = cx.new(|cx| InputState::new(window, cx));
                    let filter = cx.new(|cx| PanelFilter::new(input, window, cx));
                    let list = cx.focus_handle();
                    let to = list.clone();
                    filter.update(cx, |f, _| f.return_focus_to(to));
                    (filter, list, cx.focus_handle())
                })
                .clone();
            div()
                .id("outer")
                .track_focus(&outer)
                .size_full()
                .child(PanelBar::new("bar", "Scripts", &filter))
                .child(div().id("list").track_focus(&list).h_8())
                .into_any_element()
        });
        let list = parts.borrow().as_ref().map(|p| p.1.clone()).expect("drawn once");
        harness::act(cx, window, |window, cx| window.click("bar-name", cx));
        harness::look(cx, window, |window, _| assert!(list.is_focused(window), "the list has the focus"));
    }
}
