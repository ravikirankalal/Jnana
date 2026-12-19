//! MetaLine: the small muted line of facts about a thing, its parts joined by
//! one " · " ("public · table", "3 columns · 12 rows", "shop-pg · 1.2 s"),
//! board "list-rows-meta" (19 Dec 2026). It owns the separator, the 12 px
//! muted look and the rule that an empty part is skipped, so a row never
//! shows "a ·  · b" or a trailing " · ". With no part left it draws nothing.
//!
//! `truncate()` keeps it to one line with an ellipsis (a row's meta beside a
//! title); by default it wraps like any words.
//!
//! Not here: a note under a control (`Caption`, free-standing words), a
//! labelled fact (`FactList`), a header's right-hand words (`SectionHeader::meta`),
//! and words built for a tooltip or an accessible name (plain strings).

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{AnyElement, App, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div};

use crate::system::words;

/// The one separator between parts.
const SEPARATOR: &str = " · ";

/// One line of muted facts.
#[derive(IntoElement)]
pub struct MetaLine {
    id: SharedString,
    items: Vec<SharedString>,
    truncate: bool,
}

impl MetaLine {
    /// `id` is unique per line (it names the words in the tree).
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self { id: id.into(), items: Vec::new(), truncate: false }
    }

    /// One part. An empty one is skipped.
    pub fn item(mut self, text: impl Into<SharedString>) -> Self {
        self.items.push(text.into());
        self
    }

    /// Several parts, in order. Empty ones are skipped.
    pub fn items<S: Into<SharedString>>(mut self, texts: impl IntoIterator<Item = S>) -> Self {
        self.items.extend(texts.into_iter().map(Into::into));
        self
    }

    /// One line, cut with an ellipsis where it is too wide.
    pub fn truncate(mut self) -> Self {
        self.truncate = true;
        self
    }
}

impl RenderOnce for MetaLine {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let parts: Vec<&str> = self.items.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
        if parts.is_empty() {
            return div().into_any_element();
        }
        let line = words(SharedString::from(parts.join(SEPARATOR))).id(self.id).text_xs().text_color(cx.theme().muted_foreground);
        if self.truncate { div().min_w_0().truncate().child(line).into_any_element() } else { line.into_any_element() }
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn parts_are_joined_by_one_separator_and_empty_ones_are_skipped(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            gpui_kit::component::v_flex()
                .child(MetaLine::new("meta-a").item("public").item("").item("table").item("   "))
                .child(MetaLine::new("meta-b").items(["3 columns", "12 rows"]).truncate())
                .child(MetaLine::new("meta-none").item("").item(" "))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(harness::labels(window), ["public · table", "3 columns · 12 rows"], "nothing is drawn for a line with no parts");
        });
    }
}
