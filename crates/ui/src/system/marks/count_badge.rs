//! CountBadge: a highlighted count, on a bar control's top-right corner
//! (phase 22, DS22 part 3: the Activity toggle's rows) or in a row beside
//! what it counts (the output's Activity tab). The kit Badge's rules (hidden at 0,
//! "99+" from 100) with Jnana's tokens: the accent fill with on-accent
//! figures (the kit's white figures read 2.7 : 1 on the dark accent), 14 px
//! tall, 10 px tabular figures.
//!
//! The owner lays it over its corner ([`crate::system::IconButton::count`]), inside
//! the owner's box: flush with its top-right corner, a wider badge growing
//! inward over the icon. Phase 22 hung it 3 px above and up to 9 px past
//! the corner, so on the 28 px line under a table tab's rows the badge
//! crossed the line's top border and was cut (found by the phase 23 boards).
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
    in_row: bool,
}

impl CountBadge {
    pub fn new(count: usize) -> Self {
        Self { count, id: None, in_row: false }
    }

    /// Stands in its owner's row, after the words, not on the corner.
    pub fn in_row(mut self) -> Self {
        self.in_row = true;
        self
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
        // Flush with the owner's top-right corner, inside its box. Sizes in
        // rems of Jnana's 15 px.
        let id = self.id.unwrap_or_else(|| "count-badge".into());
        h_flex()
            .id(id)
            .test_support()
            .when(text.is_none(), |badge| badge.hidden())
            .map(|badge| if self.in_row { badge.flex_none() } else { badge.absolute().top_0().right_0() })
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
