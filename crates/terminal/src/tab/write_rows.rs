//! The rows a write would change, under the approval card's Dry run row
//! (phase 10, "Show the rows"): the dry run's preview SELECT, as they are
//! now. A few rows and columns; the block above has them all.

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{AnyElement, App, IntoElement as _, ParentElement as _, Styled as _, div, rems};

use crate::Table;

const ROWS: usize = 8;
const COLUMNS: usize = 8;

pub(super) fn render_rows(t: &Table, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let cols = t.columns.len().min(COLUMNS);
    let cell = |text: String, head: bool| {
        div()
            .w(rems(7.5))
            .flex_none()
            .px(rems(0.375))
            .truncate()
            .text_color(if head { theme.muted_foreground } else { theme.foreground })
            .child(text)
    };
    let header = h_flex().children(t.columns.iter().take(cols).map(|c| cell(c.clone(), true)));
    let rows = t.rows.iter().take(ROWS).enumerate().map(|(i, r)| {
        h_flex()
            .when(i > 0, |d| d.border_t_1().border_color(theme.border))
            .children(r.iter().take(cols).map(|v| cell(v.clone().unwrap_or_else(|| "NULL".into()), false)))
    });
    let more = t.rows.len().saturating_sub(ROWS);
    v_flex()
        .py(rems(0.25))
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .bg(theme.background)
        .font_family(theme.mono_font_family.clone())
        .text_size(theme.mono_font_size * 0.92)
        .overflow_hidden()
        .child(header.pb(rems(0.125)).border_b_1().border_color(theme.border))
        .children(rows)
        .when(more > 0, |d| d.child(div().px(rems(0.375)).pt(rems(0.125)).text_color(theme.muted_foreground).child(format!("and {more} more in the dry run above"))))
        .into_any_element()
}
