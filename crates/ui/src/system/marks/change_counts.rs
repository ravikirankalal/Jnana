//! ChangeCounts: a grid's waiting changes counted by kind, each with its mark
//! and colour (edit pencil and warning, insert plus and success, delete minus
//! and danger), zeros left out (board `edit-flow`): "3 edits · 1 insert · 2
//! deletes", on the edit strip and over the commit dialog's table. One of each
//! is one row.
//!
//! Not here: which rows and values (`DiffTable`), the changes themselves
//! (the grid's edit session), or the dialog and strip around the words.
//! [`ChangeCounts::action`] is what the commit button is called.

use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div,
};

use crate::AppIcon;
use crate::system::{Tone, words};

#[derive(IntoElement)]
pub struct ChangeCounts {
    id: SharedString,
    edits: usize,
    inserts: usize,
    deletes: usize,
    brief: bool,
}

/// The kinds that have rows, in the order they are read.
fn kinds(edits: usize, inserts: usize, deletes: usize) -> Vec<(Tone, AppIcon, String)> {
    [(edits, Tone::Warning, AppIcon::Write, "edit"), (inserts, Tone::Success, AppIcon::Add, "insert"), (deletes, Tone::Danger, AppIcon::Delete, "delete")]
        .into_iter()
        .filter(|(count, ..)| *count > 0)
        .map(|(count, tone, icon, kind)| (tone, icon, format!("{count} {kind}{}", if count == 1 { "" } else { "s" })))
        .collect()
}

impl ChangeCounts {
    /// Rows that will be edited, inserted and deleted.
    pub fn new(id: impl Into<SharedString>, edits: usize, inserts: usize, deletes: usize) -> Self {
        Self { id: id.into(), edits, inserts, deletes, brief: false }
    }

    /// Only the total ("6 changes"), where there is no room for the kinds.
    pub fn brief(mut self) -> Self {
        self.brief = true;
        self
    }

    /// "3 edits · 1 insert · 2 deletes".
    pub fn text(edits: usize, inserts: usize, deletes: usize) -> String {
        kinds(edits, inserts, deletes).into_iter().map(|(.., said)| said).collect::<Vec<_>>().join(" · ")
    }

    /// The commit button's whole name: "Commit 3 edits, 1 insert and 2
    /// deletes". The button itself shows "Commit".
    pub fn action(edits: usize, inserts: usize, deletes: usize) -> String {
        let mut said: Vec<String> = kinds(edits, inserts, deletes).into_iter().map(|(.., said)| said).collect();
        let last = said.pop().unwrap_or_default();
        if said.is_empty() { format!("Commit {last}") } else { format!("Commit {} and {last}", said.join(", ")) }
    }
}

impl RenderOnce for ChangeCounts {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let total = self.edits + self.inserts + self.deletes;
        let all = if self.brief {
            format!("{total} {}", if total == 1 { "change" } else { "changes" })
        } else {
            Self::text(self.edits, self.inserts, self.deletes)
        };
        let id = self.id.clone();
        // A role, or the name is in no accessibility tree.
        let mut line = h_flex().id(self.id).test_support().role(Role::Group).aria_label(all.clone()).flex_none().gap_1p5().items_center();
        if self.brief {
            return line.child(words(all)).into_any_element();
        }
        for (ix, (tone, icon, said)) in kinds(self.edits, self.inserts, self.deletes).into_iter().enumerate() {
            if ix > 0 {
                line = line.child(div().text_color(muted).child("·"));
            }
            line = line.child(h_flex().gap_1().items_center().text_color(tone.fg(cx)).child(Icon::new(icon).xsmall()).child(words(said).id(SharedString::from(format!("{id}-{ix}")))));
        }
        line.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::v_flex;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::TestAppContext;

    use super::*;
    use crate::system::harness;

    /// Zeros are left out, the button is named with every kind, and a narrow
    /// strip says only the total.
    #[gpui_kit::test]
    fn it_counts_rows_by_kind(cx: &mut TestAppContext) {
        assert_eq!(ChangeCounts::text(3, 1, 2), "3 edits · 1 insert · 2 deletes");
        assert_eq!(ChangeCounts::text(0, 0, 1), "1 delete");
        assert_eq!(ChangeCounts::action(3, 1, 2), "Commit 3 edits, 1 insert and 2 deletes");
        assert_eq!(ChangeCounts::action(0, 0, 2), "Commit 2 deletes");
        let window = harness::mount_sized(cx, 500., 100., |_, _| {
            v_flex().child(ChangeCounts::new("all", 3, 0, 2)).child(ChangeCounts::new("brief", 3, 1, 2).brief()).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("all").label(), Some("3 edits · 2 deletes"));
            assert_eq!(window.find("brief").label(), Some("6 changes"));
        });
    }
}
