//! EditLook: how a grid cell or row under an open edit looks (board
//! `edit-flow`), in one place for the app's grid and the boards: run and not
//! committed, on its way, kept and not run, refused, to be deleted, new. A
//! wash is laid under the value; the ink and the strike are the value's.
//!
//! Not here: the committed tick (`SavedMark`), the grid's cells themselves
//! (the query crate).

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{AnyElement, App, Hsla, IntoElement, Styled as _, div};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditLook {
    /// Run in the transaction, not committed.
    Ran,
    /// On its way to the server: still, muted.
    OnItsWay,
    /// Typed and kept, in no transaction.
    NotRun,
    /// The value the server refused.
    Refused,
    /// A row deleted in the transaction.
    Deleted,
    /// A delete that was rolled back and is kept.
    DeleteKept,
    /// A row inserted in the transaction.
    Inserted,
}

impl EditLook {
    /// The layer under the value, filling the cell (or the row); the caller's
    /// cell is `relative`.
    pub fn wash(self, cx: &App) -> Option<AnyElement> {
        let theme = cx.theme();
        let layer = div().absolute().inset_0();
        let layer = match self {
            EditLook::Ran => layer.bg(theme.warning.opacity(0.16)),
            EditLook::NotRun => layer.border_1().border_dashed().border_color(theme.warning),
            EditLook::Refused => layer.border_1().border_color(theme.danger),
            EditLook::Deleted => layer.bg(theme.danger.opacity(0.13)),
            EditLook::Inserted => layer.bg(theme.success.opacity(0.13)),
            EditLook::OnItsWay | EditLook::DeleteKept => return None,
        };
        Some(layer.into_any_element())
    }

    /// The value's ink, where it isn't the grid's own.
    pub fn ink(self, cx: &App) -> Option<Hsla> {
        let theme = cx.theme();
        match self {
            EditLook::OnItsWay | EditLook::Deleted | EditLook::DeleteKept => Some(theme.muted_foreground),
            EditLook::Refused => Some(theme.danger),
            EditLook::Ran | EditLook::NotRun | EditLook::Inserted => None,
        }
    }

    /// Whether the value is struck through.
    pub fn struck(self) -> bool {
        matches!(self, EditLook::Deleted | EditLook::DeleteKept)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

    use super::*;
    use crate::system::harness;

    /// A change on its way is told by its ink alone; a deleted value is
    /// struck whether or not the delete ran.
    #[gpui_kit::test]
    fn each_look_is_told_apart(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| div().into_any_element());
        harness::look(cx, window, |_, cx| {
            assert!(EditLook::OnItsWay.wash(cx).is_none() && EditLook::OnItsWay.ink(cx).is_some());
            assert!(EditLook::Ran.wash(cx).is_some() && EditLook::Ran.ink(cx).is_none());
            assert!(EditLook::NotRun.wash(cx).is_some());
            assert!(EditLook::Deleted.struck() && EditLook::DeleteKept.struck() && !EditLook::Ran.struck());
            assert!(EditLook::DeleteKept.wash(cx).is_none(), "not run: no tint");
        });
    }
}
