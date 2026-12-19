//! LoadingRow: a spinner followed by words, for a place that is waiting for
//! something ("Loading tables…"), with a line of detail beneath and the time
//! so far on the right when there is one (board
//! "rows-headers-empty-loading").
//!
//! One look: the spinner is muted and sits at the size the words ask for
//! (extra small beside a single quiet line, small beside a headline with a
//! detail); with a detail the words are the headline (foreground, medium),
//! without one they are quiet (muted).
//!
//! Not here: a determinate progress bar (`ProgressBar`), a running
//! statement's own mark (`StateMark`), and the card, panel or strip a
//! screen puts a loading row inside (its frame, its Stop button).

use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{App, FontWeight, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window};

use crate::system::{tabular_figures, words};

#[derive(IntoElement)]
pub struct LoadingRow {
    words: SharedString,
    detail: Option<SharedString>,
    elapsed: Option<SharedString>,
}

impl LoadingRow {
    /// What is being waited for: "Loading tables…".
    pub fn new(words: impl Into<SharedString>) -> Self {
        Self { words: words.into(), detail: None, elapsed: None }
    }

    /// A line beneath the words: what is being looked at or why it takes
    /// time ("Ports 5432, 3306 and 1521, and running containers").
    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// The time so far, on the right, in the code face ("0:07").
    pub fn elapsed(mut self, elapsed: impl Into<SharedString>) -> Self {
        self.elapsed = Some(elapsed.into());
        self
    }
}

impl RenderOnce for LoadingRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let mono = theme.mono_font_family.clone();
        let headline = self.detail.is_some();
        let spinner = Spinner::new().color(muted);
        let spinner = if headline { spinner.small() } else { spinner.xsmall() };
        let main = if headline {
            words(self.words).id("loading-words").text_sm().font_weight(FontWeight::MEDIUM)
        } else {
            words(self.words).id("loading-words").text_sm().text_color(muted)
        };
        h_flex()
            .w_full()
            .items_center()
            .gap_2()
            .px_2()
            .py_2()
            .child(spinner)
            .child(v_flex().flex_1().min_w_0().gap_0p5().child(main).children(self.detail.map(|d| words(d).id("loading-detail").text_xs().text_color(muted))))
            .children(self.elapsed.map(|e| words(e).id("loading-elapsed").flex_none().font_family(mono).font_features(tabular_figures()).text_xs().text_color(muted)))
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn it_says_what_it_waits_for(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| LoadingRow::new("Loading tables…").into_any_element());
        harness::look(cx, window, |window, _| assert_eq!(harness::labels(window), ["Loading tables…"]));
    }

    #[gpui_kit::test]
    fn detail_and_elapsed_follow_the_words(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            LoadingRow::new("Checking localhost and Docker…").detail("Ports 5432, 3306 and 1521, and running containers").elapsed("0:07").into_any_element()
        });
        harness::look(cx, window, |window, _| {
            // Labels are listed by their top edge: the time, centred beside
            // the two lines, comes before the detail.
            let mut labels = harness::labels(window);
            assert_eq!(labels.first().map(String::as_str), Some("Checking localhost and Docker…"));
            labels.sort();
            assert_eq!(labels, ["0:07", "Checking localhost and Docker…", "Ports 5432, 3306 and 1521, and running containers"]);
        });
    }
}
