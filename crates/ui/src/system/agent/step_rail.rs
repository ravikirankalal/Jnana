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

use crate::system::{Tone, words};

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
    run: Option<RunBand>,
}

/// A code run on the rail: one band from its start to its end (or now,
/// while it lives), with the spans it waited for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunBand {
    pub start: DateTime<Local>,
    /// `None` while the run lives.
    pub end: Option<DateTime<Local>>,
    /// When it waited for the user: from, and until (`None`: still waiting).
    pub waits: Vec<(DateTime<Local>, Option<DateTime<Local>>)>,
}

/// Where a slot stands in the run's band.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InBand {
    Out,
    Run,
    Waited,
}

impl StepRail {
    /// `slots`: steps per slot, oldest first, the last ending at `now`.
    pub fn new(id: impl Into<SharedString>, slots: &[u8], now: DateTime<Local>) -> Self {
        Self { id: id.into(), slots: slots.to_vec(), now, label: None, hot: false, picked: None, on_pick: None, run: None }
    }

    /// A code run's band: in-band slots in the agent's tint with a 2 px
    /// line while it lives (Warning where it waited for you), Muted once it
    /// ended; its last slot's right edge 2 px live, 1 px ended.
    pub fn run(mut self, band: RunBand) -> Self {
        self.run = Some(band);
        self
    }

    /// Where slot `i` stands in the run's band.
    pub(crate) fn in_band(&self, i: usize) -> InBand {
        let Some(band) = &self.run else { return InBand::Out };
        let n = self.slots.len();
        let back = |k: usize| self.now - chrono::Duration::seconds(k as i64 * SLOT_SECS);
        let (from, to) = (back(n - i), back(n - 1 - i));
        let overlaps = |start: DateTime<Local>, end: Option<DateTime<Local>>| start < to && end.unwrap_or(self.now) > from;
        if !overlaps(band.start, band.end) {
            InBand::Out
        } else if band.waits.iter().any(|(s, e)| overlaps(*s, *e)) {
            InBand::Waited
        } else {
            InBand::Run
        }
    }

    /// The band's last slot.
    fn band_end(&self) -> Option<usize> {
        (0..self.slots.len()).rev().find(|i| self.in_band(*i) != InBand::Out)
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
        let run = match &self.run {
            Some(r) if r.end.is_none() => "; a code run is live",
            Some(_) => "; a code run ended",
            None => "",
        };
        format!("{} in the last {minutes} minutes, newest on the right{run}", steps_words(total))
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
        let band_last = self.band_end();
        let ticks: Vec<_> = (0..n)
            .map(|i| {
                let count = self.slots[i];
                let k = count.min(3) as f32;
                let picked = self.picked == Some(i);
                let band = self.in_band(i);
                let live = self.run.as_ref().is_some_and(|r| r.end.is_none());
                // The band's tone: Agent while it lives (Warning where it
                // waited for you), Muted once it ended.
                let band_tone = match band {
                    InBand::Out => None,
                    _ if !live => Some(Tone::Muted),
                    InBand::Waited => Some(Tone::Warning),
                    InBand::Run => Some(Tone::Agent),
                };
                let color = if picked {
                    Tone::Agent.fg(cx)
                } else if band_tone.is_some() {
                    // Zero-step slots in the band draw no tick.
                    if count == 0 { gpui_kit::transparent_black() } else if live { Tone::Agent.fg(cx) } else { theme.muted_foreground }
                } else if count == 0 {
                    theme.border
                } else if self.hot && i + 2 >= n {
                    Tone::Agent.fg(cx)
                } else {
                    theme.muted_foreground
                };
                let tip: SharedString = match band {
                    InBand::Out => self.slot_words(i),
                    InBand::Run => format!("{} · in the code run", self.slot_words(i)),
                    InBand::Waited => format!("{} · the run waiting for you", self.slot_words(i)),
                }
                .into();
                let band_end = band_tone.is_some() && band_last == Some(i);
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
                    .when_some(band_tone.filter(|_| !picked), |d, tone| {
                        d.bg(tone.tint(cx))
                            .border_b_2()
                            .border_color(tone.fg(cx))
                            .when(band_end, |d| if live { d.border_r_2() } else { d.border_r_1() })
                    })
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

    /// A run from 16:53:10 to now that waited for you 16:54:05–16:54:30.
    #[test]
    fn a_code_run_draws_one_band_with_its_waits() {
        let at = |h, m, s| Local.with_ymd_and_hms(2026, 12, 11, h, m, s).unwrap();
        let band = RunBand { start: at(16, 53, 10), end: None, waits: vec![(at(16, 54, 5), Some(at(16, 54, 30)))] };
        let rail = StepRail::new("rail", &slots(), now()).run(band.clone());
        // Slot 23 is 16:52:40–16:53:00: before the run.
        assert_eq!(rail.in_band(23), InBand::Out);
        assert_eq!(rail.in_band(24), InBand::Run, "16:53:00–16:53:20 holds its start");
        assert_eq!(rail.in_band(27), InBand::Waited, "16:54:00–16:54:20");
        assert_eq!(rail.in_band(28), InBand::Waited, "16:54:20–16:54:40");
        assert_eq!(rail.in_band(29), InBand::Run);
        assert_eq!(rail.band_end(), Some(29));
        assert_eq!(rail.spoken(), "7 steps in the last 10 minutes, newest on the right; a code run is live");
        let ended = StepRail::new("rail", &slots(), now()).run(RunBand { end: Some(at(16, 54, 10)), ..band });
        assert_eq!(ended.band_end(), Some(27));
        assert_eq!(ended.in_band(28), InBand::Out);
        assert!(ended.spoken().ends_with("; a code run ended"));
        assert_eq!(StepRail::new("rail", &slots(), now()).in_band(29), InBand::Out, "no run, no band");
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
