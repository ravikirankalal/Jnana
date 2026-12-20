//! ScanStrip: the thin strip that says Jnana is looking for databases and how
//! far it got (board "menu-rows-scan-strip", 19 Dec 2026): words for what is
//! being done, a count ("9 of 17 · 19 found"), a Stop that ends it, and the
//! `ProgressBar` under them, filled to the share done or sliding while that is
//! unknown. Two forms from one component: stacked (the palette's Connections
//! strip, the Where-Jnana-looks column's head), a `LoadingRow` with the bar
//! beneath it and Stop at its end; and `compact` (the status bar), one quiet
//! line of spinner, words and count with the bar beside them.
//!
//! It owns the layout, the gap, the Stop's look and the bar's width in the
//! compact form (5 rem). The owner owns the frame around it (the palette's
//! card, the status bar's segment and its click), what Stop does, and when the
//! strip is shown at all (never while nothing runs).
//!
//! Not here: the finished states of a scan ("Looked in 17 places", the Scan
//! again button, "3 found · 1 already saved": the screens', since they hold
//! buttons the strip must not decide), a bar with no words (`ProgressBar`), a
//! spinner and words that wait for something else (`LoadingRow`), and a
//! statement's run state (`StateMark`).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, ClickEvent, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, rems,
};

use crate::system::{LoadingRow, OnClick, ProgressBar, words};

/// The bar's width beside the words (the compact form).
const COMPACT_BAR: f32 = 5.0;

/// The strip.
#[derive(IntoElement)]
pub struct ScanStrip {
    id: SharedString,
    label: SharedString,
    detail: Option<SharedString>,
    count: Option<SharedString>,
    progress: Option<f32>,
    compact: bool,
    on_stop: Option<OnClick>,
}

impl ScanStrip {
    /// `id` is unique per strip: the strip (`{id}`), its words
    /// (`{id}-words`, `{id}-detail`, and the count as `{id}-elapsed` stacked
    /// or `{id}-count` compact), its bar (`{id}-bar`) and its Stop
    /// (`{id}-stop`) are named from it. `label` is what is being done
    /// ("Finding databases") and what a screen reader says for the bar.
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self { id: id.into(), label: label.into(), detail: None, count: None, progress: None, compact: false, on_stop: None }
    }

    /// One line under the label (stacked form only): where it is looking.
    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into()).filter(|d: &SharedString| !d.trim().is_empty());
        self
    }

    /// How far, in words: "9 of 17 · 19 found". An empty one draws nothing.
    pub fn count(mut self, count: impl Into<SharedString>) -> Self {
        self.count = Some(count.into()).filter(|c: &SharedString| !c.trim().is_empty());
        self
    }

    /// The share done, from 0 to 1. Without it the bar slides: the strip
    /// does not know how long the scan takes.
    pub fn progress(mut self, fraction: f32) -> Self {
        self.progress = Some(fraction.clamp(0., 1.));
        self
    }

    /// One quiet line with the bar beside it, for a bar that has little room
    /// (the status bar). It has no detail and no Stop.
    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    /// Stop was chosen (stacked form only). The strip never stops a scan
    /// itself: the owner does, and says so in its own words.
    pub fn on_stop(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_stop = Some(std::rc::Rc::new(handler));
        self
    }

    /// What a screen reader says for the strip: the label, then the count.
    fn spoken(&self) -> SharedString {
        match &self.count {
            Some(c) => format!("{} · {c}", self.label).into(),
            None => self.label.clone(),
        }
    }

    fn bar(&self) -> ProgressBar {
        let bar = ProgressBar::new(SharedString::from(format!("{}-bar", self.id)), self.label.clone());
        match self.progress {
            Some(fraction) => bar.value(fraction),
            None => bar,
        }
    }
}

impl RenderOnce for ScanStrip {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, primary) = (theme.muted_foreground, theme.primary);
        let spoken = self.spoken();
        let id = self.id.clone();
        let part = |suffix: &str| SharedString::from(format!("{id}-{suffix}"));
        if self.compact {
            let bar = self.bar();
            return h_flex()
                .id(self.id.clone())
                .aria_label(spoken)
                .test_support()
                .gap_2()
                .items_center()
                .text_xs()
                .text_color(muted)
                .child(Spinner::new().xsmall().color(muted))
                .child(words(self.label).id(part("words")))
                .children(self.count.map(|c| words(c).id(part("count"))))
                .child(div().w(rems(COMPACT_BAR)).flex_none().child(bar))
                .into_any_element();
        }
        let bar = self.bar();
        let mut row = LoadingRow::new(self.label).id(id.clone());
        if let Some(detail) = self.detail {
            row = row.detail(detail);
        }
        if let Some(count) = self.count {
            row = row.elapsed(count);
        }
        let on_stop = self.on_stop;
        v_flex()
            .id(self.id.clone())
            .aria_label(spoken)
            .test_support()
            .w_full()
            .gap_1()
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().min_w_0().child(row))
                    .when_some(on_stop, |d, f| {
                        d.child(
                            Button::new(part("stop"))
                                .ghost()
                                .xsmall()
                                .compact()
                                .tab_stop(false)
                                .text_color(primary)
                                .label("Stop")
                                .on_click(move |e, w, cx| f(e, w, cx)),
                        )
                    }),
            )
            .child(bar)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{TestAppContext, px};

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn the_stacked_strip_names_the_work_its_count_and_its_bar(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            v_flex()
                .w(px(360.))
                .child(ScanStrip::new("scan-a", "Finding and importing").detail("Looking in DBeaver").count("5 of 17").progress(0.3).on_stop(|_, _, _| {}))
                .child(ScanStrip::new("scan-b", "Looking in 3 places").count("  "))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let words = harness::labels(window);
            for w in ["Finding and importing", "Looking in DBeaver", "5 of 17", "Looking in 3 places"] {
                assert!(words.contains(&w.to_string()), "{w} in {words:?}");
            }
            // The kit's Button draws its words as plain text inside the button, not as a Label node; they are the button's name.
            assert_eq!(window.find("scan-a-stop").label(), Some("Stop"), "the Stop button says Stop");
            assert!(!words.iter().any(|w| w.trim().is_empty()), "an empty count draws nothing: {words:?}");
            assert_eq!(window.find("scan-a-bar").label(), Some("Finding and importing"), "the bar is named for the work");
            assert!(window.find("scan-a-bar").bounds().top() >= window.find("scan-a-words").bounds().bottom(), "the bar is under the words");
            assert!(window.find("scan-a-elapsed").bounds().left() > window.find("scan-a-words").bounds().right(), "the count is at the end");
            assert_eq!(window.find("scan-a").label(), Some("Finding and importing · 5 of 17"));
        });
    }

    #[gpui_kit::test]
    fn the_compact_strip_is_one_line_with_the_bar_beside_the_words(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| ScanStrip::new("scan-c", "Finding databases").count("9 of 17 · 19 found").progress(0.5).compact().into_any_element());
        harness::look(cx, window, |window, _| {
            assert_eq!(harness::labels(window), ["Finding databases", "9 of 17 · 19 found"]);
            assert!(window.find("scan-c-bar").bounds().left() >= window.find("scan-c-count").bounds().right(), "the bar is beside the words");
            assert_eq!(window.find("scan-c").label(), Some("Finding databases · 9 of 17 · 19 found"));
        });
    }

    #[gpui_kit::test]
    fn stop_reaches_the_owner_and_does_nothing_else(cx: &mut TestAppContext) {
        let stops = Rc::new(Cell::new(0));
        let seen = stops.clone();
        let window = harness::mount(cx, move |_, _| {
            let seen = seen.clone();
            ScanStrip::new("scan-d", "Finding databases").on_stop(move |_, _, _| seen.set(seen.get() + 1)).into_any_element()
        });
        harness::look(cx, window, |_, _| {});
        harness::act(cx, window, |window, cx| window.click("scan-d-stop", cx));
        assert_eq!(stops.get(), 1);
    }
}
