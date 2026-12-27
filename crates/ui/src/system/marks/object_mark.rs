//! ObjectMark: what a line of a left panel stands for (board `panel-marks`),
//! by the icon and hue its tab has: a table, view or materialized view, a
//! file, and, quiet, what opens no tab of its own (a folder, a schema, a
//! failed listing). The one rule: a coloured mark opens as a tab, and that
//! tab carries the same mark.
//!
//! It stands in a [`MarkColumn`] and is drawn in the tab bar's box at the tab
//! bar's size (`tab_kind_icon`), so the names beside it start where every
//! panel's do: the drawing is 14 px, the column 15. A line at rest takes the
//! hue of a tab behind the front one, a line in hand ([`ObjectMark::front`])
//! the front tab's. The panels and the title bar share one ground, so the
//! two are the same colour to the eye.
//!
//! Not here: the hues and sizes (`tab_line.rs`), the line and its state dot
//! (`ListRow`, `StatusDot`), what an agent is (`AgentMark`).

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, IntoElement, RenderOnce, Styled as _, Window};
use jnana_db::{EngineMark, ObjectKind};

use crate::system::{MarkColumn, Tone};
use crate::{AppIcon, TAB_ICON_EXTENT, TabKind, engine_icon, tab_icon, tab_icon_box, tab_kind_icon};

/// What the line is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Of {
    Tab(AppIcon, TabKind),
    /// It opens no tab, or can't.
    Quiet(AppIcon),
    Failed,
    Engine(EngineMark),
}

/// One line's mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq, IntoElement)]
pub struct ObjectMark {
    of: Of,
    front: bool,
}

impl ObjectMark {
    fn of(of: Of) -> Self {
        Self { of, front: false }
    }

    /// A table, or a view or materialized view in the views' own hue; a
    /// script that opens as a table's tab.
    pub fn table(kind: ObjectKind) -> Self {
        Self::of(Of::Tab(AppIcon::for_object(kind), TabKind::for_object(kind)))
    }

    /// A table or view the connection doesn't have: its icon, quiet.
    pub fn missing(kind: ObjectKind) -> Self {
        Self::of(Of::Quiet(AppIcon::for_object(kind)))
    }

    /// A .sql file.
    pub fn file() -> Self {
        Self::of(Of::Tab(AppIcon::Scripts, TabKind::File))
    }

    /// A folder, or a schema drawn as one.
    pub fn folder(open: bool) -> Self {
        Self::of(Of::Quiet(if open { AppIcon::SchemaOpen } else { AppIcon::Schema }))
    }

    /// A folder that could not be read.
    pub fn failed() -> Self {
        Self::of(Of::Failed)
    }

    /// A connection, by its database: its brand colour, at the same size.
    pub fn engine(mark: EngineMark) -> Self {
        Self::of(Of::Engine(mark))
    }

    /// The line in hand: selected, or the title of what is shown.
    pub fn front(mut self, front: bool) -> Self {
        self.front = front;
        self
    }
}

impl RenderOnce for ObjectMark {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let icon = match self.of {
            Of::Tab(icon, kind) => tab_kind_icon(icon, kind, self.front, cx),
            Of::Quiet(icon) => tab_icon(icon).text_color(cx.theme().muted_foreground),
            Of::Failed => tab_icon(AppIcon::Error).text_color(Tone::Danger.fg(cx)),
            // The brands' drawings fill their square, so the square itself is
            // the extent.
            Of::Engine(mark) => engine_icon(mark, cx).size(TAB_ICON_EXTENT),
        };
        MarkColumn::new(tab_icon_box(icon))
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::v_flex;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{ParentElement as _, TestAppContext, div};

    use super::*;
    use crate::system::{ListRow, harness};

    /// Whatever its mark, or without one, a line's name starts where the
    /// others' do and the line is as tall.
    #[gpui_kit::test]
    fn every_name_starts_on_one_line(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            v_flex()
                .child(ListRow::new("none", "orders").leading(MarkColumn::new(div())))
                .child(ListRow::new("table", "orders").leading(ObjectMark::table(ObjectKind::Table)))
                .child(ListRow::new("view", "orders").leading(ObjectMark::table(ObjectKind::MaterializedView).front(true)))
                .child(ListRow::new("gone", "orders").leading(ObjectMark::missing(ObjectKind::View)))
                .child(ListRow::new("file", "orders").leading(ObjectMark::file()))
                .child(ListRow::new("folder", "orders").leading(ObjectMark::folder(true)))
                .child(ListRow::new("failed", "orders").leading(ObjectMark::failed()))
                .child(ListRow::new("engine", "orders").leading(ObjectMark::engine(EngineMark::Oracle)))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let texts = gpui_kit::base::test_support::texts(window);
            let starts: Vec<_> = texts.iter().filter(|t| t.text() == "orders").map(|t| t.bounds().left()).collect();
            assert_eq!(starts.len(), 8, "every line says its name");
            assert!(starts.iter().all(|x| *x == starts[0]), "one line of names: {starts:?}");
            let height = window.find("none").bounds().size.height;
            for id in ["table", "view", "gone", "file", "folder", "failed", "engine"] {
                assert_eq!(window.find(id).bounds().size.height, height, "{id}: no taller for its mark");
            }
        });
    }
}
