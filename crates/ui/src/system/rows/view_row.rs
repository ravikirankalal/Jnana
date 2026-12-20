//! The Views menu's parts (phase 22, DS22 part 4, TT7 and TT8): one past
//! view of a table tab in the bar's own words ([`ViewRow`]), the heading
//! ([`ViewsHeading`]) and the Previous / Next footer ([`ViewsFooter`]).
//!
//! The menu itself is a kit Popover holding a kit List (the List's
//! delegate owns the selection, ↑ ↓, Enter and Esc); each of its items is a
//! ViewRow. The current row and the selected one open to their SQL: at most
//! three lines, the third fading out (GPUI has no mask, so a gradient from
//! transparent to the block's colour lies over it).

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, ElementId, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString,
    StatefulInteractiveElement as _, StyledText, Styled as _, Window, div, linear_color_stop, linear_gradient, prelude::FluentBuilder as _, rems,
};

use crate::system::{OnClick, words};
use crate::actions::{NextView, PreviousView, TABLE_CONTEXT};
use crate::{Shortcut, sql_hl};

/// The most lines of SQL an open row shows.
const SQL_LINES: usize = 3;
/// One line of the SQL block (12 / 18 mono), and its top padding.
const SQL_LINE: f32 = 18.;
const SQL_PAD_Y: f32 = 6.;

/// Design pixels as rems (Jnana's rem is 15 px).
fn dp(px: f32) -> gpui_kit::Rems {
    rems(px / 15.)
}

/// One past view of the table: its summary ("qty >= 2 · sort cart_id ↑ ·
/// 2 hidden"), when it was shown, and the SQL it runs.
#[derive(IntoElement)]
pub struct ViewRow {
    id: ElementId,
    summary: SharedString,
    sql: SharedString,
    time: Option<SharedString>,
    current: bool,
    selected: bool,
    on_click: Option<OnClick>,
}

impl ViewRow {
    pub fn new(id: impl Into<ElementId>, summary: impl Into<SharedString>, sql: impl Into<SharedString>) -> Self {
        Self { id: id.into(), summary: summary.into(), sql: sql.into(), time: None, current: false, selected: false, on_click: None }
    }

    /// When it was on screen ("now", "12 min ago"); always shown.
    pub fn time(mut self, time: impl Into<SharedString>) -> Self {
        self.time = Some(time.into());
        self
    }

    /// The view on screen: tinted, ✓, always open to its SQL.
    pub fn current(mut self, current: bool) -> Self {
        self.current = current;
        self
    }

    /// The list's selection (pointer or ↑ ↓): a muted fill, open to its SQL.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Shows this view (the List's confirm does the same from Enter).
    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    /// What a screen reader says: the summary, whether it is on screen,
    /// and when.
    fn name(&self) -> SharedString {
        let mut name = self.summary.to_string();
        if self.current {
            name.push_str(", current view");
        }
        if let Some(time) = &self.time {
            name.push_str(", ");
            name.push_str(time);
        }
        name.into()
    }
}

impl RenderOnce for ViewRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let name = self.name();
        let open = self.current || self.selected;
        let line = h_flex()
            .h(dp(28.))
            .px(dp(8.))
            .gap(dp(8.))
            .items_center()
            // ✓ in its own 14 px column, so every summary starts in line.
            .child(
                div()
                    .w(dp(14.))
                    .flex_none()
                    .text_size(dp(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.primary)
                    .when(self.current, |d| d.child("✓")),
            )
            .child(words(self.summary.clone()).id(ElementId::NamedChild(std::sync::Arc::new(self.id.clone()), "summary".into())).flex_1().min_w_0().truncate().text_size(dp(13.)))
            .when_some(self.time.clone(), |row, time| {
                row.child(
                    words(time)
                        .id(ElementId::NamedChild(std::sync::Arc::new(self.id.clone()), "time".into()))
                        .flex_none()
                        .text_size(dp(12.))
                        .text_color(theme.muted_foreground),
                )
            });
        let sql = open.then(|| {
            let hl = sql_hl::highlights(&self.sql, &theme);
            let text = StyledText::new(hl.line.clone()).with_highlights(hl.line_styles.clone());
            div().pl(dp(30.)).pr(dp(8.)).pb(dp(8.)).child(
                div()
                    .relative()
                    .overflow_hidden()
                    .px(dp(10.))
                    .py(dp(SQL_PAD_Y))
                    .rounded(dp(5.))
                    .bg(theme.background)
                    .border_1()
                    .border_color(theme.border)
                    .font_family(theme.mono_font_family.clone())
                    .text_size(dp(12.))
                    .line_height(dp(SQL_LINE))
                    .text_color(theme.foreground)
                    .child(div().line_clamp(SQL_LINES).child(text))
                    // The third line fades out toward its end; with fewer
                    // lines the overlay lies over the padding, clipped.
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .top(dp(SQL_PAD_Y + SQL_LINE * (SQL_LINES - 1) as f32))
                            .h(dp(SQL_LINE))
                            .bg(linear_gradient(90., linear_color_stop(theme.background.opacity(0.), 0.5), linear_color_stop(theme.background, 1.))),
                    ),
            )
        });
        let on_click = self.on_click;
        let muted = theme.muted;
        v_flex()
            .id(self.id)
            .test_support()
            .w_full()
            .min_w_0()
            .rounded(dp(6.))
            .aria_label(name)
            .when(self.current, |d| d.bg(crate::tokens::primary_tint(cx)))
            .when(!self.current && self.selected, |d| d.bg(muted))
            .when(!self.current && !self.selected, |d| d.hover(move |s| s.bg(muted)))
            .when_some(on_click, |d, f| d.cursor_pointer().on_click(move |e, w, cx| f(e, w, cx)))
            .child(line)
            .children(sql)
    }
}

/// The menu's first line: "Recent views of lab.cart_lines", and while the
/// current view is the only one, how the list fills.
#[derive(IntoElement)]
pub struct ViewsHeading {
    table: SharedString,
    only_current: bool,
}

impl ViewsHeading {
    /// `table` as the path row names it ("lab.cart_lines").
    pub fn new(table: impl Into<SharedString>) -> Self {
        Self { table: table.into(), only_current: false }
    }

    /// No other view yet: a quiet line says how one is added. Draw it
    /// after the current row.
    pub fn only_current(mut self, only: bool) -> Self {
        self.only_current = only;
        self
    }
}

/// The quiet line under the only row (DS22 part 4, "Only the current view").
pub const NO_OTHER_VIEWS: &str = "No other views yet. A filter, sort or column change adds one.";

impl RenderOnce for ViewsHeading {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        v_flex()
            .w_full()
            .child(
                h_flex()
                    .h(dp(24.))
                    .px(dp(8.))
                    .child(words(format!("Recent views of {}", self.table)).id("views-heading").text_size(dp(12.)).text_color(muted)),
            )
            .when(self.only_current, |d| {
                d.child(h_flex().h(dp(28.)).px(dp(8.)).child(words(NO_OTHER_VIEWS).id("views-empty").text_size(dp(12.)).text_color(muted)))
            })
    }
}

/// The menu's foot: Previous view and Next view with their keys; the one
/// with nowhere to go is off.
#[derive(IntoElement, Default)]
pub struct ViewsFooter {
    previous: Option<OnClick>,
    next: Option<OnClick>,
}

impl ViewsFooter {
    pub fn new() -> Self {
        Self::default()
    }

    /// There is an older view; a click shows it.
    pub fn previous(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.previous = Some(Rc::new(handler));
        self
    }

    /// There is a newer view; a click shows it.
    pub fn next(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.next = Some(Rc::new(handler));
        self
    }
}

fn foot_row(id: &'static str, label: &'static str, keys: Shortcut, on: Option<OnClick>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted;
    let enabled = on.is_some();
    h_flex()
        .id(id)
        .test_support()
        .h(dp(28.))
        .px(dp(8.))
        .pl(dp(30.))
        .gap(dp(8.))
        .rounded(dp(6.))
        .aria_label(SharedString::from(if enabled { label.to_string() } else { format!("{label}, none") }))
        .text_size(dp(13.))
        .text_color(if enabled { theme.foreground } else { theme.muted_foreground })
        .when(!enabled, |d| d.opacity(0.5))
        .when_some(on, |d, f| d.cursor_pointer().hover(move |s| s.bg(muted)).on_click(move |e, w, cx| f(e, w, cx)))
        .child(div().flex_1().child(label))
        .child(div().text_color(theme.muted_foreground).child(keys))
        .into_any_element()
}

impl RenderOnce for ViewsFooter {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        v_flex()
            .w_full()
            .pt(dp(4.))
            .border_t_1()
            .border_color(cx.theme().border)
            .child(foot_row("views-previous", "Previous view", Shortcut::new(Box::new(PreviousView), Some(TABLE_CONTEXT)).plain(), self.previous, cx))
            .child(foot_row("views-next", "Next view", Shortcut::new(Box::new(NextView), Some(TABLE_CONTEXT)).plain(), self.next, cx))
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{TestAppContext, px};

    use super::*;
    use crate::system::harness;

    const SQL: &str = "SELECT * FROM lab.cart_lines WHERE qty >= 2 ORDER BY cart_id ASC LIMIT 100";

    /// The current row and the selected one open to their SQL; a row at
    /// rest is one line; each is named by its summary, state and time.
    #[gpui_kit::test]
    fn current_and_selected_rows_open_to_their_sql(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            v_flex()
                .w(px(560.))
                .child(ViewsHeading::new("lab.cart_lines"))
                .child(ViewRow::new("v-now", "qty >= 2 · sort cart_id ↑ · 2 hidden", SQL).time("now").current(true))
                .child(ViewRow::new("v-old", "gift_wrap = true · 1 hidden", "SELECT * FROM lab.cart_lines WHERE gift_wrap = true LIMIT 100").time("12 min ago"))
                .child(ViewRow::new("v-sel", "All rows · sort added_at ↓", "SELECT * FROM lab.cart_lines ORDER BY added_at DESC LIMIT 100").time("4 min ago").selected(true))
                .child(ViewsFooter::new().previous(|_, _, _| {}))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("v-now").label(), Some("qty >= 2 · sort cart_id ↑ · 2 hidden, current view, now"));
            let (now, old, sel) = (window.find("v-now").bounds(), window.find("v-old").bounds(), window.find("v-sel").bounds());
            assert_eq!(old.size.height, px(28.), "a row at rest is one line");
            assert!(now.size.height > old.size.height, "the current row is open");
            assert!(sel.size.height > old.size.height, "the selected row is open");
            assert!(harness::labels(window).iter().any(|l| l == "Recent views of lab.cart_lines"));
            assert_eq!(window.find("views-next").label(), Some("Next view, none"), "nowhere newer to go");
            assert_eq!(window.find("views-previous").label(), Some("Previous view"));
        });
    }

    #[gpui_kit::test]
    fn only_the_current_view_says_how_the_list_fills(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| ViewsHeading::new("lab.cart_lines").only_current(true).into_any_element());
        harness::look(cx, window, |window, _| assert!(harness::labels(window).iter().any(|l| l == NO_OTHER_VIEWS)));
    }
}
