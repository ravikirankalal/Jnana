//! CountBadge: a count on a bar control's top-right corner (phase 22, DS22
//! part 3): the Activity toggle's rows. The kit Badge's rules (hidden at 0,
//! "99+" from 100) with Jnana's tokens: the accent fill with on-accent
//! figures (the kit's white figures read 2.7 : 1 on the dark accent), 14 px
//! tall, 10 px tabular figures. A wider badge grows outward from the corner.
//!
//! The owner lays it over its corner ([`super::IconButton::count`]).

use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::{App, FontWeight, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, prelude::FluentBuilder as _, rems};

use super::tabular_figures;

#[derive(IntoElement)]
pub struct CountBadge {
    count: usize,
}

impl CountBadge {
    pub fn new(count: usize) -> Self {
        Self { count }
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
        // 3 px above the corner; one figure 5 px past it, two 7, "99+" 9.
        // Sizes in rems of Jnana's 15 px.
        let past: f32 = match text.as_ref().map(|t| t.len()).unwrap_or(0) {
            0 | 1 => 5.,
            2 => 7.,
            _ => 9.,
        };
        h_flex()
            .when(text.is_none(), |badge| badge.hidden())
            .absolute()
            .top(rems(-3. / 15.))
            .right(rems(-past / 15.))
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
