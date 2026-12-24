//! LineDiff: the lines an agent changed in a file (canvas component
//! LineDiff, phase 17), in mono. Added lines are the agent's: on its tint,
//! with its 2 px bar and a "+" (as the file's tab shows them). Removed
//! lines are muted and struck through, with their old number. Context is
//! plain. Other line numbers are the file's after the edit. Long lines
//! wrap. Folded, it ends "N more
//! lines"; a click opens the file at those lines. It only shows: ⌘Z in the
//! tab undoes the edit.
//!
//! Not here: the diff table of a grid's changed rows and columns
//! (`DiffTable`, in `rows/`).

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    App, ClickEvent, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, prelude::FluentBuilder as _, rems,
};

use crate::system::{OnClick, Tone, words};

/// What happened to a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffSign {
    Added,
    Removed,
    Context,
}

/// One line of a diff. `n` is its number in the file after the edit; for a
/// removed line, its number before the edit (QA 17-42), when known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine {
    pub n: Option<u32>,
    pub sign: DiffSign,
    pub text: SharedString,
}

impl DiffLine {
    pub fn added(n: u32, text: impl Into<SharedString>) -> Self {
        Self { n: Some(n), sign: DiffSign::Added, text: text.into() }
    }

    /// A removed line whose old number isn't known.
    pub fn removed(text: impl Into<SharedString>) -> Self {
        Self { n: None, sign: DiffSign::Removed, text: text.into() }
    }

    /// A removed line, with its number in the file before the edit.
    pub fn removed_at(old: u32, text: impl Into<SharedString>) -> Self {
        Self { n: Some(old), sign: DiffSign::Removed, text: text.into() }
    }

    pub fn context(n: u32, text: impl Into<SharedString>) -> Self {
        Self { n: Some(n), sign: DiffSign::Context, text: text.into() }
    }
}

#[derive(IntoElement)]
pub struct LineDiff {
    id: SharedString,
    lines: Vec<DiffLine>,
    more: Option<usize>,
    on_open: Option<OnClick>,
}

/// The number column (24 px) and the sign's (12 px).
const NUMBER_W: f32 = 1.6;
const SIGN_W: f32 = 0.8;

impl LineDiff {
    pub fn new(id: impl Into<SharedString>, lines: Vec<DiffLine>) -> Self {
        Self { id: id.into(), lines, more: None, on_open: None }
    }

    /// Lines folded away ("12 more lines"); `None` or 0 when all show.
    pub fn more(mut self, more: Option<usize>) -> Self {
        self.more = more.filter(|n| *n > 0);
        self
    }

    /// Opens the file at those lines.
    pub fn on_open(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_open = Some(Rc::new(handler));
        self
    }

    /// Its accessible label: "Changed 2 lines, replacing 1".
    pub fn spoken(&self) -> String {
        let count = |sign| self.lines.iter().filter(|l| l.sign == sign).count();
        let (added, removed) = (count(DiffSign::Added), count(DiffSign::Removed));
        let lines = if added == 1 { "1 line".to_string() } else { format!("{added} lines") };
        if removed == 0 { format!("Changed {lines}") } else { format!("Changed {lines}, replacing {removed}") }
    }
}

impl RenderOnce for LineDiff {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let spoken = self.spoken();
        let id = self.id.clone();
        let part = move |p: &str, i: usize| SharedString::from(format!("{id}-{p}-{i}"));
        let rows = self.lines.into_iter().enumerate().map(|(i, line)| {
            let (added, removed) = (line.sign == DiffSign::Added, line.sign == DiffSign::Removed);
            let sign = match line.sign {
                DiffSign::Added => "+",
                DiffSign::Removed => "−",
                DiffSign::Context => "",
            };
            h_flex()
                .w_full()
                .min_w_0()
                .items_start()
                .gap_1()
                .pr(rems(0.4))
                .map(|d| {
                    if added {
                        // The 2 px bar stands in the 6 px inset.
                        d.pl(rems(0.2667)).border_l_2().border_color(Tone::Agent.fg(cx)).bg(Tone::Agent.tint(cx))
                    } else {
                        d.pl(rems(0.4)).when(removed, |d| d.bg(Tone::Muted.faint(cx)))
                    }
                })
                .child(words(line.n.map(|n| n.to_string()).unwrap_or_default()).id(part("n", i)).flex_none().w(rems(NUMBER_W)).text_right().text_color(theme.muted_foreground))
                .child(words(sign).id(part("sign", i)).flex_none().w(rems(SIGN_W)).text_color(if added { Tone::Agent.fg(cx) } else { theme.muted_foreground }))
                .child(
                    words(line.text)
                        .id(part("text", i))
                        // A long line wraps within the text column (QA 17-42:
                        // it was cut with "…").
                        .flex_1()
                        .min_w_0()
                        .map(|w| if removed { w.text_color(theme.muted_foreground).line_through().text_decoration_color(theme.muted_foreground) } else { w.text_color(theme.foreground) }),
                )
        });
        let more = self.more.map(|n| {
            let text = if n == 1 { "1 more line".to_string() } else { format!("{n} more lines") };
            // Under the text, past the number and sign columns.
            div().pl(rems(0.4 + NUMBER_W + SIGN_W + 0.5)).pt_0p5().child(words(text).id(SharedString::from(format!("{}-more", self.id))).text_xs().text_color(theme.muted_foreground))
        });
        let on_open = self.on_open;
        v_flex()
            .id(self.id.clone())
            .role(Role::Group)
            .aria_label(SharedString::from(spoken))
            .test_support()
            .w_full()
            .min_w_0()
            .py_1()
            .overflow_hidden()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .font_family(theme.mono_font_family.clone())
            .text_xs()
            .children(rows)
            .children(more)
            .when_some(on_open, |d, open| d.cursor_pointer().hover(|s| s.border_color(Tone::Agent.line(cx))).on_click(move |e, w, cx| open(e, w, cx)))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    fn lines() -> Vec<DiffLine> {
        vec![
            DiffLine::context(4, "select date_trunc('month', placed_at) as month,"),
            DiffLine::removed_at(5, "       sum(total) as revenue"),
            DiffLine::added(5, "       sum(total) filter (where status <> 'cancelled') as revenue,"),
            DiffLine::added(6, "       count(*) as orders"),
        ]
    }

    #[test]
    fn it_says_what_changed() {
        assert_eq!(LineDiff::new("d", lines()).spoken(), "Changed 2 lines, replacing 1");
        assert_eq!(LineDiff::new("d", vec![DiffLine::added(1, "x")]).spoken(), "Changed 1 line");
    }

    #[gpui_kit::test]
    fn removed_lines_keep_their_old_number_and_a_click_opens_the_file(cx: &mut TestAppContext) {
        let opened = Rc::new(Cell::new(0));
        let seen = opened.clone();
        let window = harness::mount(cx, move |_, _| {
            let seen = seen.clone();
            LineDiff::new("edit-9", lines()).more(Some(12)).on_open(move |_, _, _| seen.set(seen.get() + 1)).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let labels: Vec<String> = harness::labels(window).into_iter().filter(|l| !l.is_empty()).collect();
            assert_eq!(
                labels,
                [
                    "4",
                    "select date_trunc('month', placed_at) as month,",
                    "5",
                    "−",
                    "       sum(total) as revenue",
                    "5",
                    "+",
                    "       sum(total) filter (where status <> 'cancelled') as revenue,",
                    "6",
                    "+",
                    "       count(*) as orders",
                    "12 more lines",
                ],
                "a removed line keeps its old number"
            );
            assert_eq!(window.find("edit-9").label(), Some("Changed 2 lines, replacing 1"));
        });
        harness::act(cx, window, |window, cx| window.click("edit-9", cx));
        assert_eq!(opened.get(), 1);
        assert_eq!(DiffLine::removed("x").n, None, "an unknown old number draws none");
    }

    /// QA 17-42: a long line wraps, whole, instead of being cut with "…".
    #[gpui_kit::test]
    fn a_long_line_wraps_whole(cx: &mut TestAppContext) {
        let long = "select id, customer_id, total, status from orders where placed_at < now() - interval '30 days' and status = 'pending' order by placed_at";
        let window = harness::mount(cx, move |_, _| {
            LineDiff::new("edit-10", vec![DiffLine::added(3, "short"), DiffLine::added(4, long)]).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let (short, long_line) = (window.find("edit-10-text-0").bounds(), window.find("edit-10-text-1").bounds());
            assert!(long_line.size.height > short.size.height * 1.5, "wraps onto more lines: {long_line:?} vs {short:?}");
            assert!(harness::labels(window).iter().any(|l| l == long), "the whole line is there");
        });
    }
}
