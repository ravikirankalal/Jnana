//! GroupRow: the line of a group or folder in a list of connections or
//! scripts (board "connections-rows", 20 Dec 2026): its folder in the first
//! mark column at the left, its name on the text line, its count after the
//! name, and, in the right-edge column, its fold chevron (down open, right
//! folded). It is a `ListRow` with those marks, so it has the row's height,
//! inset and three looks; its members and a group inside it are drawn one
//! `depth` further in (1.375 rem a level), so a member's mark stands under
//! the group's name.
//!
//! Not here: what the group does (fold, drop, rename, menus: the owner wraps
//! the row), the members (`ListRow`) or a heading over a section
//! (`SectionHeader`).

use std::rc::Rc;

use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{AnyElement, AnyView, App, IntoElement, RenderOnce, SharedString, Styled as _, Window};

use crate::AppIcon;
use crate::system::{ListRow, MarkColumn};

/// One group's or folder's line.
#[derive(IntoElement)]
pub struct GroupRow {
    id: SharedString,
    title: SharedString,
    meta: Vec<SharedString>,
    folded: bool,
    depth: u8,
    selected: bool,
    quiet: bool,
    editing: Option<AnyElement>,
    tooltip: Option<Rc<dyn Fn(&mut Window, &mut App) -> AnyView>>,
    trailing: Vec<AnyElement>,
}

impl GroupRow {
    /// `id` is unique per row; its title is `{id}-title`, its meta `{id}-meta`.
    pub fn new(id: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        Self { id: id.into(), title: title.into(), meta: Vec::new(), folded: false, depth: 0, selected: false, quiet: false, editing: None, tooltip: None, trailing: Vec::new() }
    }

    /// How many it holds, as the quiet word after the name.
    pub fn count(mut self, count: usize) -> Self {
        self.meta = vec![count.to_string().into()];
        self
    }

    /// Other quiet words after the name (a folder's location).
    pub fn meta<S: Into<SharedString>>(mut self, parts: impl IntoIterator<Item = S>) -> Self {
        self.meta = parts.into_iter().map(Into::into).collect();
        self
    }

    /// Folded (▸) or open (▾).
    pub fn folded(mut self, folded: bool) -> Self {
        self.folded = folded;
        self
    }

    /// How many levels the group is inside another.
    pub fn depth(mut self, depth: u8) -> Self {
        self.depth = depth;
        self
    }

    /// The row the list's selection is on.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// The selection drawn quieter, because the list is not the one in focus.
    pub fn quiet_selection(mut self) -> Self {
        self.quiet = true;
        self
    }

    /// The editor of a rename, in the name's place.
    pub fn editing(mut self, editor: impl IntoElement) -> Self {
        self.editing = Some(editor.into_any_element());
        self
    }

    /// A tooltip on the name, built the way the kit builds one.
    pub fn tooltip(mut self, build: impl Fn(&mut Window, &mut App) -> AnyView + 'static) -> Self {
        self.tooltip = Some(Rc::new(build));
        self
    }

    /// Content before the fold chevron (a folder's hover buttons).
    pub fn trailing(mut self, content: impl IntoElement) -> Self {
        self.trailing.push(content.into_any_element());
        self
    }
}

impl RenderOnce for GroupRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let chevron = if self.folded { AppIcon::Collapsed } else { AppIcon::Expanded };
        let mut row = ListRow::new(self.id, self.title)
            .selected(self.selected)
            .depth(self.depth)
            .leading(MarkColumn::new(Icon::new(AppIcon::Schema).small().text_color(muted)))
            .meta(self.meta);
        if self.quiet {
            row = row.quiet_selection();
        }
        if let Some(editor) = self.editing {
            row = row.editing(editor);
        }
        if let Some(build) = self.tooltip {
            row = row.tooltip(move |window, cx| build(window, cx));
        }
        for content in self.trailing {
            row = row.trailing(content);
        }
        row.trailing(MarkColumn::new(Icon::new(chevron).xsmall().text_color(muted)))
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::v_flex;
    use gpui_kit::{ParentElement as _, TestAppContext};
    use gpui_kit::px;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    /// A group says its name then its count; its folder is left of the name
    /// and its chevron at the end; a group inside another steps in; every
    /// group is a row's height.
    #[gpui_kit::test]
    fn a_group_has_its_folder_at_the_left_and_its_chevron_at_the_edge(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            v_flex()
                .w(px(300.))
                .child(GroupRow::new("grp-prod", "prod").count(1))
                .child(GroupRow::new("grp-finance", "finance").count(2).depth(1).folded(true))
                .child(GroupRow::new("grp-root", "reports").meta(["~/sql/shop"]).selected(true).trailing(crate::system::StatusDot::accent().id("grp-root-dot")))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(harness::labels(window), ["prod", "1", "finance", "2", "reports", "~/sql/shop"], "the name, then what follows it");
            let (a, b, c) = (window.find("grp-prod").bounds(), window.find("grp-finance").bounds(), window.find("grp-root").bounds());
            assert_eq!(a.size.height, b.size.height);
            assert_eq!(a.size.height, c.size.height);
            // 1.625 rem is 24.375 px at the harness's 15 px rem; the window lays out on whole device pixels (2x), so 24.5 px is the same height.
            assert!((a.size.height - ListRow::HEIGHT.to_pixels(window.rem_size())).abs() <= px(0.25), "a group is a row's height: {:?}", a.size.height);
            assert!(window.find("grp-finance-title").bounds().left() > window.find("grp-prod-title").bounds().left(), "a group inside a group steps in");
            assert!(window.find("grp-root-dot").bounds().right() < c.right(), "the chevron's column is after the row's other content");
        });
    }
}
