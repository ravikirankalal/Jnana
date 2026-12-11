//! StepRail: the agent's steps over the last 10 minutes, one tick per 20 s
//! slot, newest on the right (canvas component StepRail, option A). A
//! tick's height is its steps (capped at 3); an empty slot is a 2 px dash so
//! the rail never jumps. While the agent works, the two newest slots are
//! blue.
//!
//! The rail is one keyboard stop with an accessible label ("11 steps in
//! the last 10 minutes, newest on the right"). Hovering a tick names its
//! 20 s and its steps; clicking one with steps picks it (the log selects
//! those steps); ← → move the pick between slots that have steps.

use std::rc::Rc;

use chrono::{DateTime, Local};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::{
    App, FocusHandle, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, prelude::FluentBuilder as _, rems,
};

use super::{Tone, words};

/// The rail's slots: 30 …
pub const RAIL_SLOTS: usize = 30;
/// … of 20 s each: 10 minutes.
pub const SLOT_SECS: i64 = 20;

type OnPick = Rc<dyn Fn(usize, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct StepRail {
    id: SharedString,
    slots: Vec<u8>,
    now: DateTime<Local>,
    label: Option<SharedString>,
    hot: bool,
    picked: Option<usize>,
    on_pick: Option<OnPick>,
}

impl StepRail {
    /// `slots`: steps per slot, oldest first, the last ending at `now`.
    pub fn new(id: impl Into<SharedString>, slots: &[u8], now: DateTime<Local>) -> Self {
        Self { id: id.into(), slots: slots.to_vec(), now, label: None, hot: false, picked: None, on_pick: None }
    }

    /// The words beside the rail ("Waiting 20 s", "11 steps in 10 min").
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// The agent is working now: its two newest slots show it.
    pub fn hot(mut self, hot: bool) -> Self {
        self.hot = hot;
        self
    }

    /// The slot whose steps are selected in the log.
    pub fn picked(mut self, slot: Option<usize>) -> Self {
        self.picked = slot;
        self
    }

    /// A slot with steps was picked (click, or ← →).
    pub fn on_pick(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_pick = Some(Rc::new(handler));
        self
    }

    /// The rail's accessible label.
    pub fn spoken(&self) -> String {
        let total: usize = self.slots.iter().map(|n| *n as usize).sum();
        let minutes = self.slots.len() as i64 * SLOT_SECS / 60;
        format!("{} in the last {minutes} minutes, newest on the right", steps_words(total))
    }

    /// A tick's hover words: "16:54:00 – 16:54:20 · 3 steps".
    pub fn slot_words(&self, slot: usize) -> String {
        let n = self.slots.len();
        let back = |k: usize| self.now - chrono::Duration::seconds(k as i64 * SLOT_SECS);
        let (from, to) = (back(n - slot), back(n - 1 - slot));
        let count = self.slots.get(slot).copied().unwrap_or(0) as usize;
        format!("{} – {} · {}", from.format("%H:%M:%S"), to.format("%H:%M:%S"), steps_words(count))
    }

    /// The pick after ← (`forward` false) or → from the current one: the
    /// nearest slot with steps that way; from no pick, the newest such slot.
    pub fn next_pick(&self, forward: bool) -> Option<usize> {
        let has = |i: &usize| self.slots[*i] > 0;
        match self.picked {
            None => (0..self.slots.len()).rev().find(has),
            Some(at) if forward => (at + 1..self.slots.len()).find(has).or(Some(at)),
            Some(at) => (0..at).rev().find(has).or(Some(at)),
        }
    }
}

fn steps_words(n: usize) -> String {
    match n {
        0 => "No steps".into(),
        1 => "1 step".into(),
        n => format!("{n} steps"),
    }
}

impl RenderOnce for StepRail {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let focus: FocusHandle = window.use_keyed_state(SharedString::from(format!("{}-focus", self.id)), cx, |_, cx| cx.focus_handle()).read(cx).clone();
        let spoken = self.spoken();
        let n = self.slots.len();
        let (left, right) = (self.next_pick(false), self.next_pick(true));
        let ticks: Vec<_> = (0..n)
            .map(|i| {
                let count = self.slots[i];
                let k = count.min(3) as f32;
                let picked = self.picked == Some(i);
                let color = if picked {
                    Tone::Agent.fg(cx)
                } else if count == 0 {
                    theme.border
                } else if self.hot && i + 2 >= n {
                    Tone::Agent.fg(cx)
                } else {
                    theme.muted_foreground
                };
                let tip: SharedString = self.slot_words(i).into();
                let pick = self.on_pick.clone().filter(|_| count > 0);
                let focus = focus.clone();
                div()
                    .id(("tick", i))
                    .aria_label(tip.clone())
                    .test_support()
                    .flex_none()
                    .h_4()
                    .w(rems(0.4))
                    .flex()
                    .items_end()
                    .when(picked, |d| d.bg(Tone::Agent.tint(cx)).rounded_sm())
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .when_some(pick, |d, pick| {
                        d.cursor_pointer().on_click(move |_, window, cx| {
                            focus.focus(window, cx);
                            pick(i, window, cx);
                        })
                    })
                    .child(div().w(rems(0.25)).h(if count == 0 { rems(0.125) } else { rems(0.25 * (1. + k)) }).rounded_sm().bg(color))
            })
            .collect();
        let on_key = self.on_pick.clone();
        h_flex()
            .w_full()
            .items_end()
            .gap_2()
            .child(
                h_flex()
                    .id(self.id.clone())
                    .role(gpui_kit::Role::Group)
                    .aria_label(SharedString::from(spoken))
                    .test_support()
                    .track_focus(&focus.clone().tab_stop(true))
                    .flex_none()
                    .h_4()
                    .items_end()
                    .rounded_sm()
                    .focus_visible(|s| s.border_1().border_color(Tone::Agent.line(cx)))
                    .when_some(on_key, |d, pick| {
                        d.on_key_down(move |event, window, cx| {
                            let to = match event.keystroke.key.as_str() {
                                "left" => left,
                                "right" => right,
                                _ => return,
                            };
                            if let Some(to) = to {
                                cx.stop_propagation();
                                pick(to, window, cx);
                            }
                        })
                    })
                    .children(ticks),
            )
            // One line, always: beside the rail when it fits, else under
            // it, cut with an ellipsis only when even that is too narrow
            // (QA D1: it wrapped one character wide at 247 pt).
            .flex_wrap()
            .gap_y_1()
            .children(self.label.map(|l| words(l).id(SharedString::from(format!("{}-label", self.id))).flex_grow_1().min_w_0().truncate().text_xs().text_color(theme.muted_foreground)))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use chrono::TimeZone as _;
    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    fn now() -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 12, 11, 16, 55, 0).unwrap()
    }

    fn slots() -> Vec<u8> {
        let mut s = vec![0u8; RAIL_SLOTS];
        s[23] = 1;
        s[26] = 2;
        s[27] = 3;
        s[29] = 1;
        s
    }

    #[test]
    fn ten_minutes_in_twenty_second_slots() {
        assert_eq!(RAIL_SLOTS as i64 * SLOT_SECS, 600);
        let rail = StepRail::new("rail", &slots(), now());
        assert_eq!(rail.spoken(), "7 steps in the last 10 minutes, newest on the right");
        assert_eq!(rail.slot_words(27), "16:54:00 – 16:54:20 · 3 steps");
        assert_eq!(rail.slot_words(29), "16:54:40 – 16:55:00 · 1 step");
        assert_eq!(rail.slot_words(0), "16:45:00 – 16:45:20 · No steps");
    }

    #[test]
    fn arrows_move_between_slots_with_steps() {
        let rail = StepRail::new("rail", &slots(), now());
        assert_eq!(rail.next_pick(false), Some(29), "from no pick: the newest");
        let rail = rail.picked(Some(27));
        assert_eq!(rail.next_pick(false), Some(26));
        assert_eq!(rail.next_pick(true), Some(29), "skips the empty slot");
        let rail = StepRail::new("rail", &slots(), now()).picked(Some(23));
        assert_eq!(rail.next_pick(false), Some(23), "the oldest stays");
    }

    #[gpui_kit::test]
    fn a_click_or_an_arrow_picks_a_slot(cx: &mut TestAppContext) {
        let picked = Rc::new(Cell::new(None::<usize>));
        let state = picked.clone();
        let window = harness::mount(cx, move |_, _| {
            let set = state.clone();
            StepRail::new("rail", &slots(), now()).label("Waiting 20 s").picked(state.get()).on_pick(move |i, _, _| set.set(Some(i))).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("rail").label(), Some("7 steps in the last 10 minutes, newest on the right"));
            assert_eq!(window.find(("tick", 27usize)).label(), Some("16:54:00 – 16:54:20 · 3 steps"));
            assert_eq!(harness::labels(window), ["Waiting 20 s"]);
        });
        harness::act(cx, window, |window, cx| window.click(("tick", 5usize), cx));
        assert_eq!(picked.get(), None, "an empty slot picks nothing");
        harness::act(cx, window, |window, cx| window.click(("tick", 27usize), cx));
        assert_eq!(picked.get(), Some(27));
        harness::act(cx, window, |window, cx| window.press("left", cx));
        assert_eq!(picked.get(), Some(26), "← moves to the previous slot with steps");
        harness::act(cx, window, |window, cx| window.press("right", cx));
        harness::act(cx, window, |window, cx| window.press("right", cx));
        assert_eq!(picked.get(), Some(29), "→ skips the empty slot");
        harness::look(cx, window, |window, _| assert_eq!(window.find("rail").focused(), Some(true), "one keyboard stop"));
    }
}
