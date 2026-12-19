//! ValueRow: a menu row that computes something in place and keeps it
//! (phase 22, DS22 part 6): the column menu's Aggregation rows (Count, Sum,
//! Average; TT5, TT5b). The label at the left; at the right end the value
//! (mono, tabular, right-aligned) and its slot: Σ to compute, the spinner
//! while it runs (a click cancels), ↻ to refresh or retry.
//!
//! The row is the control: the slot is not a Tab stop of its own, and one
//! ↵ on the selected row (the menu List's confirm) does what the slot does,
//! with the menu staying open. Values and their times are the table tab's
//! state, not the row's. [`ValueFooter`] is the section's scope line.

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex};
use gpui_kit::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, prelude::FluentBuilder as _, rems,
};

use crate::system::{IconButton, tabular_figures, words};
use crate::AppIcon;

/// Where a computed value stands.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum ValueState {
    /// Not computed yet: Σ.
    #[default]
    Idle,
    /// Computing: the spinner; a click cancels.
    Running,
    /// Computed: the value and when ("14:21"); ↻ refreshes.
    Value { value: SharedString, at: SharedString },
    /// Failed: two words at most in the value's place ("Timed out"), the
    /// whole error in the tooltip; ↻ retries.
    Failed { short: SharedString, full: SharedString },
    /// Not offered for this column, and why ("Only for numbers").
    Off(SharedString),
}

type OnActivate = Rc<dyn Fn(&mut Window, &mut App)>;

/// Design pixels as rems (Jnana's rem is 15 px).
fn dp(px: f32) -> gpui_kit::Rems {
    rems(px / 15.)
}

#[derive(IntoElement)]
pub struct ValueRow {
    id: SharedString,
    label: SharedString,
    column: SharedString,
    state: ValueState,
    selected: bool,
    on_activate: Option<OnActivate>,
}

impl ValueRow {
    /// `label` is the aggregate ("Sum"), `column` what it is of ("qty").
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>, column: impl Into<SharedString>) -> Self {
        Self { id: id.into(), label: label.into(), column: column.into(), state: ValueState::Idle, selected: false, on_activate: None }
    }

    pub fn state(mut self, state: ValueState) -> Self {
        self.state = state;
        self
    }

    /// The menu List's selection (pointer or ↑ ↓): the muted row.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// A click on the row or its slot: compute, cancel (while running) or
    /// refresh. The caller decides by the state it gave; the menu stays
    /// open. Never called while the row is off.
    pub fn on_activate(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_activate = Some(Rc::new(handler));
        self
    }

    /// What the row is called, by state ("Sum of qty, 17,486, as of 14:21").
    pub fn name(&self) -> SharedString {
        let of = format!("{} of {}", self.label, self.column);
        let lower = of.to_lowercase();
        match &self.state {
            ValueState::Idle => format!("Compute {lower}").into(),
            ValueState::Running => format!("Computing {lower}").into(),
            ValueState::Value { value, at } => format!("{of}, {value}, as of {at}").into(),
            ValueState::Failed { short, .. } => format!("{of}, {}", short.to_lowercase()).into(),
            ValueState::Off(why) => format!("{of}, {}", why.to_lowercase()).into(),
        }
    }

    /// The slot's tooltip: what a click does.
    fn slot_words(&self) -> SharedString {
        let lower = format!("{} of {}", self.label, self.column).to_lowercase();
        match &self.state {
            ValueState::Idle => format!("Compute {lower}").into(),
            ValueState::Running => format!("Cancel computing {lower}").into(),
            ValueState::Value { .. } => format!("Refresh {lower}").into(),
            ValueState::Failed { full, .. } => format!("Retry {lower} · {full}").into(),
            ValueState::Off(why) => why.clone(),
        }
    }
}

impl RenderOnce for ValueRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let name = self.name();
        let tip = self.slot_words();
        let off = matches!(self.state, ValueState::Off(_));
        let part = |s: &str| SharedString::from(format!("{}-{s}", self.id));
        let act = self.on_activate.clone().filter(|_| !off);
        let value = match &self.state {
            ValueState::Value { value, .. } => Some(
                words(value.clone())
                    .id(part("value"))
                    .font_family(theme.mono_font_family.clone())
                    .text_size(dp(12.5))
                    .font_features(tabular_figures())
                    .text_color(theme.foreground),
            ),
            ValueState::Failed { short, .. } => Some(words(short.clone()).id(part("value")).text_size(dp(12.5)).text_color(theme.danger)),
            _ => None,
        };
        // The slot: a bar button, icon only, or the spinner; pulled out
        // 5 px so its icon ends on the row's 8 px inset.
        let slot = match &self.state {
            ValueState::Running => div()
                .size(dp(24.))
                .flex()
                .items_center()
                .justify_center()
                .child(Spinner::new().color(theme.muted_foreground).with_size(dp(14.).to_pixels(window.rem_size())))
                .into_any_element(),
            state => {
                let icon = if matches!(state, ValueState::Idle | ValueState::Off(_)) { AppIcon::Compute } else { AppIcon::Refresh };
                let button = IconButton::in_bar(part("slot"), icon, tip.clone());
                let button = if let ValueState::Off(why) = state { button.disabled_because(why.clone()) } else { button };
                let button = match act.clone() {
                    Some(act) => button.on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        act(window, cx)
                    }),
                    None => button,
                };
                button.into_any_element()
            }
        };
        // The menu's own hover and selection colour (the kit's PopupMenu).
        let muted = theme.accent;
        h_flex()
            .id(self.id.clone())
            .test_support()
            .h(dp(28.))
            // The menu's own rows: inset 4 px from its edge, words 8 px in.
            .mx(dp(4.))
            .pl(dp(8.))
            .pr(dp(8.))
            .gap(dp(8.))
            .items_center()
            .rounded(dp(6.))
            .aria_label(name)
            .when(off, |d| d.opacity(0.5))
            .when(self.selected && !off, |d| d.bg(muted))
            .when(!self.selected && !off, |d| d.hover(move |s| s.bg(muted)))
            .when_some(act, |d, act| d.cursor_pointer().on_click(move |_, window, cx| act(window, cx)))
            .child(words(self.label.clone()).id(part("label")).flex_1().min_w_0().truncate().text_size(dp(13.)))
            .children(value)
            .child(div().flex_none().mr(dp(-5.)).child(slot))
    }
}

/// The section's foot: what the values count over and when ("All rows
/// matching the filters · as of 14:21").
#[derive(IntoElement)]
pub struct ValueFooter {
    filtered: bool,
    at: Option<SharedString>,
}

impl ValueFooter {
    /// `filtered`: a filter is on, so the values are over the rows it keeps.
    pub fn new(filtered: bool) -> Self {
        Self { filtered, at: None }
    }

    /// When the newest value was computed ("14:21").
    pub fn at(mut self, at: impl Into<SharedString>) -> Self {
        self.at = Some(at.into());
        self
    }

    pub fn text(&self) -> SharedString {
        let scope = if self.filtered { "All rows matching the filters" } else { "All rows" };
        match &self.at {
            Some(at) => format!("{scope} · as of {at}").into(),
            None => scope.into(),
        }
    }
}

impl RenderOnce for ValueFooter {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let text = self.text();
        // In line with the rows' words: 4 px inset + 8 px.
        h_flex().px(dp(12.)).py(dp(4.)).child(words(text).id("value-footer").text_size(dp(11.5)).text_color(cx.theme().muted_foreground))
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{TestAppContext, px};

    use super::*;
    use crate::system::harness;

    #[test]
    fn it_is_named_by_its_state() {
        let row = |s| ValueRow::new("sum", "Sum", "qty").state(s).name();
        assert_eq!(row(ValueState::Idle), "Compute sum of qty");
        assert_eq!(row(ValueState::Running), "Computing sum of qty");
        assert_eq!(row(ValueState::Value { value: "17,486".into(), at: "14:21".into() }), "Sum of qty, 17,486, as of 14:21");
        assert_eq!(row(ValueState::Failed { short: "Timed out".into(), full: "canceling statement due to statement timeout".into() }), "Sum of qty, timed out");
        assert_eq!(row(ValueState::Off("Only for numbers".into())), "Sum of qty, only for numbers");
        assert_eq!(ValueFooter::new(true).at("14:21").text(), "All rows matching the filters · as of 14:21");
        assert_eq!(ValueFooter::new(false).at("14:21").text(), "All rows · as of 14:21");
    }

    /// The whole row is the target; an off row does nothing.
    #[gpui_kit::test]
    fn the_row_computes_and_an_off_row_does_nothing(cx: &mut TestAppContext) {
        let hits = Rc::new(std::cell::Cell::new(0));
        let seen = hits.clone();
        let window = harness::mount(cx, move |_, _| {
            let (a, b) = (seen.clone(), seen.clone());
            gpui_kit::component::v_flex()
                .w(px(240.))
                .child(ValueRow::new("sum", "Sum", "qty").on_activate(move |_, _| a.set(a.get() + 1)))
                .child(ValueRow::new("avg", "Average", "note").state(ValueState::Off("Only for numbers".into())).on_activate(move |_, _| b.set(b.get() + 10)))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("sum").label(), Some("Compute sum of qty"));
            assert_eq!(window.find("sum").bounds().size.height, px(28.));
        });
        harness::act(cx, window, |window, cx| window.click("sum", cx));
        harness::act(cx, window, |window, cx| window.click("avg", cx));
        assert_eq!(hits.get(), 1, "only the row that is on");
    }
}
