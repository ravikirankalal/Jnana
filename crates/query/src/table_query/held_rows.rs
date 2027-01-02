//! The keyboard and the chosen cell while a table query's rows are replaced:
//! noted as the run starts, moved by the arrows pressed meanwhile, and handed
//! to the new grid, unless the person has put the keyboard elsewhere.
//!
//! Not here: which cell is which across two grids (`crate::grid`'s `whole`),
//! when a run starts and ends (`crate::tab`).

use gpui_kit::FocusHandle;

use super::*;
use crate::grid::Handover;

/// The rows' keyboard, held by the tab while they load.
pub(super) struct HeldRows {
    /// Where the keyboard is kept meanwhile.
    from: FocusHandle,
    handover: Handover,
    /// Arrows pressed since: rows down, columns right.
    moved: (isize, isize),
}

impl ResultsControls {
    /// A run is about to replace `table`'s rows, which have the keyboard:
    /// `from` holds it until the new ones are drawn.
    pub(crate) fn hold_rows(&mut self, table: &Entity<TableState<ResultsGrid>>, from: FocusHandle, cx: &App) {
        let keys = self.key_names();
        let handover = ResultsGrid::whole_handover(table.read(cx), &keys, true);
        self.held_rows = handover.map(|handover| HeldRows { from, handover, moved: (0, 0) });
    }

    /// Whether rows' keyboard is held.
    pub(crate) fn holds_rows(&self) -> bool {
        self.held_rows.is_some()
    }

    /// The run the arrows were pressed for is over with no rows: they go.
    pub(crate) fn forget_arrows(&mut self) {
        if let Some(held) = self.held_rows.as_mut() {
            held.moved = (0, 0);
            held.handover.forget_arrows();
        }
    }

    /// Nothing is held any more.
    pub(crate) fn drop_held_rows(&mut self) {
        self.held_rows = None;
    }

    /// Where the keyboard was held, for rows no new grid took (a load that
    /// failed, or the same grid kept).
    pub(crate) fn take_held_rows(&mut self) -> Option<FocusHandle> {
        self.held_rows.take().map(|held| held.from)
    }

    /// An arrow pressed while the rows load: the chosen cell moves by it
    /// once they are here. False for any other key, or with nothing held.
    pub(crate) fn move_held_rows(&mut self, key: &str) -> bool {
        let Some(held) = self.held_rows.as_mut() else { return false };
        let (down, right) = match key {
            "down" => (1, 0),
            "up" => (-1, 0),
            "right" => (0, 1),
            "left" => (0, -1),
            _ => return false,
        };
        held.moved = (held.moved.0 + down, held.moved.1 + right);
        true
    }

    /// `table` replaces `old`: an open panel, the chosen cell and, where it
    /// was held and is still where it was held, the keyboard go to it.
    pub(super) fn hand_over(
        &mut self,
        old: &Entity<TableState<ResultsGrid>>,
        table: &Entity<TableState<ResultsGrid>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        ResultsGrid::carry_place(old, table, cx);
        let (handover, from) = match self.held_rows.take() {
            Some(held) => (Some(held.handover.moved(held.moved)), Some(held.from)),
            None => (ResultsGrid::whole_handover(old.read(cx), &self.key_names(), false), None),
        };
        let Some(handover) = handover else { return };
        // Whether the keyboard is still there is asked when the grid is drawn.
        table.update(cx, |t, cx| {
            ResultsGrid::take_over(t, handover, window, cx);
            if let Some(from) = from {
                t.delegate_mut().take_keys_when_drawn(from);
                cx.notify();
            }
        });
    }

    fn key_names(&self) -> Vec<String> {
        match &self.meta {
            TableMeta::Ready { keys, .. } => keys.clone(),
            _ => Vec::new(),
        }
    }
}
