//! CountBadge: a highlighted count in a row, beside what it counts (the
//! output's Activity tab, a Filter button's conditions). The kit Badge's rules
//! (hidden at 0, "99+" from 100) with Jnana's tokens: the accent fill with
//! on-accent figures (the kit's white figures read 2.7 : 1 on the dark
//! accent), 14 px tall, 10 px tabular figures.
//!
//! Never over a corner: outside its owner's box it was cut by the line's
//! border (phase 23), and inside a 24 px button it covered the icon (board
//! `table-query-bar`, narrow).
//!
//! Not here: what is counted and when it is seen (the owner's).

use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::{
    App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, TestSupportExt as _, Window,
    prelude::FluentBuilder as _, rems,
};

use crate::system::tabular_figures;

#[derive(IntoElement)]
pub struct CountBadge {
    count: usize,
    id: Option<SharedString>,
}

impl CountBadge {
    pub fn new(count: usize) -> Self {
        Self { count, id: None }
    }

    /// Its owner's id with `-count`, so tests find it.
    pub(crate) fn owned_by(mut self, owner: &str) -> Self {
        self.id = Some(format!("{owner}-count").into());
        self
    }

    /// The figures it shows, or `None` for none (never "0").
    pub fn text(count: usize) -> Option<SharedString> {
        match count {
            0 => None,
            1..=99 => Some(count.to_string().into()),
            _ => Some("99+".into()),
        }
    }
}

impl RenderOnce for CountBadge {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let text = Self::text(self.count);
        // Sizes in rems of Jnana's 15 px.
        let id = self.id.unwrap_or_else(|| "count-badge".into());
        h_flex()
            .id(id)
            .test_support()
            .when(text.is_none(), |badge| badge.hidden())
            .flex_none()
            .h(rems(14. / 15.))
            .min_w(rems(14. / 15.))
            .px(rems(3. / 15.))
            .justify_center()
            .items_center()
            .rounded_full()
            .bg(theme.primary)
            .text_color(theme.primary_foreground)
            .text_size(rems(10. / 15.))
            .font_weight(FontWeight::SEMIBOLD)
            .font_features(tabular_figures())
            .when_some(text, |badge, text| badge.child(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The kit Badge's rules: none at 0, the number to 99, then "99+".
    #[test]
    fn it_counts_like_the_kit_badge() {
        assert_eq!(CountBadge::text(0), None);
        assert_eq!(CountBadge::text(1).as_deref(), Some("1"));
        assert_eq!(CountBadge::text(99).as_deref(), Some("99"));
        assert_eq!(CountBadge::text(100).as_deref(), Some("99+"));
    }
}
