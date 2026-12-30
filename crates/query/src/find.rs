//! Find in results (⌘F while the grid has focus): the find field in the
//! output bar ("3 of 12", previous, next, close) and the matching itself.
//!
//! [`FindBar`] only edits the query and asks for moves ([`FindEvent`]); the
//! grid keeps the matches ([`FindMatches`]), so they follow its sort, filter
//! and hidden columns.

use std::collections::HashSet;

use gpui_kit::base::TestSupportExt as _;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _,
    rems,
};
use jnana_ui::AppIcon;
use jnana_ui::system::IconButton;

/// The matches of one query over a grid: data row and data column of each
/// matching cell, in the order shown (rows, then columns left to right).
#[derive(Debug, Default, Clone)]
pub struct FindMatches {
    /// Lower-cased; empty finds nothing.
    needle: String,
    hits: Vec<(usize, usize)>,
    set: HashSet<(usize, usize)>,
    current: Option<usize>,
    /// Cells not searched: their values could not be shown.
    unsearched: usize,
    /// A large result not searched yet: nothing is said of it.
    pending: bool,
}

impl FindMatches {
    pub fn new(query: &str) -> Self {
        Self { needle: query.to_lowercase(), ..Self::default() }
    }

    /// `query`, its matches still to be found.
    pub fn pending(query: &str) -> Self {
        Self { pending: true, ..Self::new(query) }
    }

    pub fn is_pending(&self) -> bool {
        self.pending
    }

    pub fn needle(&self) -> &str {
        &self.needle
    }

    /// Whether `value` holds the query (case-insensitive).
    pub fn matches(&self, value: Option<&str>) -> bool {
        !self.needle.is_empty() && value.is_some_and(|v| v.to_lowercase().contains(&self.needle))
    }

    /// Sets the matches (in the order shown); the current one stays when it
    /// still matches, else the first becomes current.
    pub fn set_hits(&mut self, hits: Vec<(usize, usize)>) {
        let keep = self.current.and_then(|i| self.hits.get(i).copied());
        self.set = hits.iter().copied().collect();
        self.current = match keep.and_then(|k| hits.iter().position(|h| *h == k)) {
            Some(i) => Some(i),
            None if hits.is_empty() => None,
            None => Some(0),
        };
        self.hits = hits;
        self.pending = false;
    }

    pub fn set_unsearched(&mut self, cells: usize) {
        self.unsearched = cells;
    }

    pub fn len(&self) -> usize {
        self.hits.len()
    }

    pub fn is_empty(&self) -> bool {
        self.hits.is_empty()
    }

    /// Data row and column of the current match.
    pub fn current(&self) -> Option<(usize, usize)> {
        self.current.and_then(|i| self.hits.get(i).copied())
    }

    pub fn is_hit(&self, data_row: usize, data_col: usize) -> bool {
        self.set.contains(&(data_row, data_col))
    }

    /// Moves to the next match (`forward`) or the previous one, wrapping.
    pub fn step(&mut self, forward: bool) -> Option<(usize, usize)> {
        let n = self.hits.len();
        if n == 0 {
            return None;
        }
        self.current = Some(match self.current {
            None => 0,
            Some(i) if forward => (i + 1) % n,
            Some(i) => (i + n - 1) % n,
        });
        self.current()
    }

    /// "3 of 12", "No matches", or nothing before anything is typed.
    pub fn label(&self) -> Option<String> {
        if self.needle.is_empty() || self.pending {
            return None;
        }
        let found = match self.current {
            _ if self.hits.is_empty() => "No matches".to_string(),
            Some(i) => format!("{} of {}", jnana_db::fmt::count(i as u64 + 1), jnana_db::fmt::count(self.hits.len() as u64)),
            None => jnana_db::fmt::count(self.hits.len() as u64),
        };
        Some(match self.unsearched {
            0 => found,
            n => format!("{found} · {} not searched", jnana_db::fmt::count(n as u64)),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FindEvent {
    /// The query changed.
    Changed(String),
    Next,
    Previous,
    Closed,
}

/// The find field shown in the output bar while find is open.
pub struct FindBar {
    input: Entity<InputState>,
    open: bool,
    /// What the grid reports for the current query ("3 of 12").
    label: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<FindEvent> for FindBar {}

impl FindBar {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find in results"));
        let subscriptions = vec![cx.subscribe_in(&input, window, |_, input, event: &InputEvent, _, cx| match event {
            InputEvent::Change => cx.emit(FindEvent::Changed(input.read(cx).value().to_string())),
            InputEvent::PressEnter { shift, .. } => {
                cx.emit(if *shift { FindEvent::Previous } else { FindEvent::Next });
            }
            _ => {}
        })];
        Self { input, open: false, label: None, _subscriptions: subscriptions }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn query(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

    /// The automation driver's typing: opens the field holding `text`.
    #[cfg(debug_assertions)]
    pub fn type_query(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.to_string();
        self.input.update(cx, |input, cx| input.set_value(text, window, cx));
        self.open(window, cx);
    }

    /// Opens the field (or keeps it open) with its text selected for typing over.
    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = true;
        self.input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        cx.emit(FindEvent::Changed(self.query(cx)));
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        if self.open {
            self.open = false;
            cx.emit(FindEvent::Closed);
            cx.notify();
        }
    }

    pub fn set_label(&mut self, label: Option<String>, cx: &mut Context<Self>) {
        let label = label.map(SharedString::from);
        if label != self.label {
            self.label = label;
            cx.notify();
        }
    }
}

impl Focusable for FindBar {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.read(cx).focus_handle(cx)
    }
}

impl Render for FindBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().into_any_element();
        }
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        h_flex()
            .id("find-in-results")
            .gap_1()
            .px_2()
            .items_center()
            // Esc in the field closes find (the tab would otherwise cancel).
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.close(cx);
                }
            }))
            .child(
                // 220 px wide, as the find field of the board.
                div().w(rems(14.667)).child(
                    Input::new(&self.input)
                        .id("find-results-input")
                        .aria_label("Find in results")
                        .xsmall()
                        .prefix(Icon::new(AppIcon::Search).xsmall().text_color(muted))
                        .when_some(self.label.clone(), |input, label| {
                            input.suffix(
                                div()
                                    .id("find-count")
                                    .test_support()
                                    .aria_label(label.clone())
                                    .flex_none()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(label),
                            )
                        }),
                ),
            )
            .child(
                IconButton::new("find-previous", AppIcon::Up, "Previous match")
                    .tooltip("Previous match · Shift+Enter")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(FindEvent::Previous))),
            )
            .child(
                IconButton::new("find-next", AppIcon::Expanded, "Next match")
                    .tooltip("Next match · Enter")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(FindEvent::Next))),
            )
            .child(
                IconButton::new("find-close", AppIcon::Close, "Close find")
                    .tooltip("Close find · Esc")
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_step_and_label() {
        let mut m = FindMatches::new("Refunded");
        assert!(m.matches(Some("refunded")) && !m.matches(None) && !m.matches(Some("paid")));
        m.set_hits(vec![(0, 2), (3, 2), (7, 2)]);
        assert_eq!(m.label().as_deref(), Some("1 of 3"));
        assert_eq!(m.step(true), Some((3, 2)));
        assert_eq!(m.step(true), Some((7, 2)));
        assert_eq!(m.step(true), Some((0, 2)), "wraps");
        assert_eq!(m.step(false), Some((7, 2)));
        // New hits keep the current match when it is still one.
        m.set_hits(vec![(7, 2), (9, 1)]);
        assert_eq!(m.label().as_deref(), Some("1 of 2"));
        assert!(m.is_hit(9, 1) && !m.is_hit(0, 2));
        m.set_hits(vec![]);
        assert_eq!(m.label().as_deref(), Some("No matches"));
        assert_eq!(FindMatches::new("").label(), None);
    }

    #[test]
    fn find_ignores_case_beyond_ascii_and_never_matches_null() {
        let m = FindMatches::new("ÜBER");
        assert!(m.matches(Some("Füße über alles")));
        assert!(!m.matches(None), "NULL is not the text NULL");
        assert!(!FindMatches::new("").matches(Some("anything")), "an empty query finds nothing");
        assert!(FindMatches::new("null").matches(Some("nullable")));
    }

    #[test]
    fn stepping_without_or_with_one_match() {
        let mut m = FindMatches::new("x");
        assert_eq!(m.step(true), None);
        assert_eq!(m.current(), None);
        m.set_hits(vec![(4, 0)]);
        assert_eq!(m.step(true), Some((4, 0)), "one match wraps to itself");
        assert_eq!(m.step(false), Some((4, 0)));
        // The current match gone from new hits: the first becomes current.
        m.set_hits(vec![(1, 1), (2, 2)]);
        assert_eq!(m.current(), Some((1, 1)));
        assert_eq!(m.label().as_deref(), Some("1 of 2"));
        assert_eq!(m.step(false), Some((2, 2)), "back from the first wraps to the last");
    }
}
