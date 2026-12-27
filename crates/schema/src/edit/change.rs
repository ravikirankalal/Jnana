//! Each change of the draft: the history behind undo and redo, adding,
//! dropping, turning, moving and taking back, and the plan that follows.
//!
//! Not here: typed text (`commit`, `typing`), which key does what (`keys`),
//! the checks (`checks`).

use gpui_kit::Context;
use jnana_db::Engine;
use jnana_db::alter::{Draft, DraftLine, ForeignRef, KeyKind, LineId, NewKey};

use super::grid::{self, At, Sheet, Tab};
use super::tab::{EditSchemaEvent, EditSchemaTab};

/// What the draft was before each change, and after each one taken back; the
/// nearest at the end.
#[derive(Default)]
pub(super) struct History {
    before: Vec<Draft>,
    after: Vec<Draft>,
}

impl History {
    pub(super) fn clear(&mut self) {
        self.before.clear();
        self.after.clear();
    }

    pub(super) fn push(&mut self, draft: Draft) {
        self.before.push(draft);
        self.after.clear();
    }

    /// Takes the last step off without a redo: a line that never got what it
    /// needs was never added.
    pub(super) fn drop_last(&mut self) -> Option<Draft> {
        self.before.pop()
    }
}

impl EditSchemaTab {
    /// Whether the draft can be changed now.
    pub(super) fn editable(&self) -> bool {
        self.draft.is_some() && !self.is_applying() && self.applied.is_none()
    }

    /// Changes the draft, as one step of undo. Nothing if nothing differs.
    pub(super) fn change(&mut self, cx: &mut Context<Self>, with: impl FnOnce(&mut Draft)) {
        if !self.editable() {
            return;
        }
        let Some(draft) = &mut self.draft else { return };
        let before = draft.clone();
        with(draft);
        if *draft == before {
            return;
        }
        self.history.push(before);
        self.moved_on(cx);
    }

    /// The draft is another one: what was said of the old one goes.
    pub(super) fn moved_on(&mut self, cx: &mut Context<Self>) {
        self.applying.forget();
        self.settle();
        self.recompute(cx);
        cx.emit(EditSchemaEvent::DraftChanged);
        cx.notify();
    }

    /// The statements and the checks of the draft as it is.
    pub(super) fn recompute(&mut self, cx: &mut Context<Self>) {
        self.plan = self.draft.as_ref().map(Draft::plan);
        self.states = self.draft.as_ref().map(|draft| {
            std::iter::once(DraftLine::Table)
                .chain(draft.columns().iter().map(|column| DraftLine::Column(column.id)))
                .chain(draft.keys().iter().map(|key| DraftLine::Key(key.id)))
                .map(|line| (line, draft.line_state(line)))
                .collect()
        });
        self.check(cx);
    }

    /// The selection stays on a line that is there.
    pub(super) fn settle(&mut self) {
        let (Some(draft), Some(offer)) = (&self.draft, &self.reading.offer) else { return };
        let at = &mut self.cursor.at;
        let count = grid::count(draft, offer, at.sheet);
        if count == 0 {
            *at = grid::at(Sheet::Columns, 0, grid::NAME);
        } else {
            at.row = at.row.min(count - 1);
        }
    }

    pub(super) fn undo(&mut self, cx: &mut Context<Self>) {
        if !self.editable() {
            return;
        }
        if let (Some(draft), Some(before)) = (&mut self.draft, self.history.before.pop()) {
            self.history.after.push(std::mem::replace(draft, before));
            self.moved_on(cx);
        }
    }

    pub(super) fn redo(&mut self, cx: &mut Context<Self>) {
        if !self.editable() {
            return;
        }
        if let (Some(draft), Some(after)) = (&mut self.draft, self.history.after.pop()) {
            self.history.before.push(std::mem::replace(draft, after));
            self.moved_on(cx);
        }
    }

    /// Every change goes; undo brings them back.
    pub(super) fn discard(&mut self, cx: &mut Context<Self>) {
        self.cursor.close();
        self.change(cx, |draft| {
            let base = draft.base().clone();
            *draft = if draft.is_new_table() { Draft::new_table(base) } else { Draft::of(base) };
        });
    }

    /// ⌘⌫: the selected column or key is to be dropped.
    pub(super) fn drop_line(&mut self, cx: &mut Context<Self>) {
        let (Some(draft), Some(offer)) = (&self.draft, &self.reading.offer) else { return };
        match grid::line(draft, offer, self.cursor.at) {
            Some(DraftLine::Column(id)) => self.change(cx, |draft| draft.drop_column(id)),
            Some(DraftLine::Key(id)) => self.change(cx, |draft| draft.drop_key(id)),
            _ => {}
        }
    }

    /// The button at a line's end: all that was changed in it goes.
    pub(super) fn take_back(&mut self, at: At, cx: &mut Context<Self>) {
        let (Some(draft), Some(offer)) = (&self.draft, &self.reading.offer) else { return };
        let Some(line) = grid::line(draft, offer, at) else { return };
        // A key that went with its column comes back with it.
        let line = match line {
            DraftLine::Key(id) => draft.key(id).and_then(|key| key.dropped_with).map_or(line, DraftLine::Column),
            line => line,
        };
        self.change(cx, |draft| {
            // Keeping a dropped column only undoes the drop: a key made over
            // it since stays.
            if let DraftLine::Column(id) = line
                && draft.column(id).is_some_and(|column| !column.dropped)
            {
                take_back_cells(draft, id);
            }
            draft.take_back(line);
        });
    }

    /// Space, a click or ↵ on Key or Not null.
    pub(super) fn turn(&mut self, cx: &mut Context<Self>) {
        let at = self.cursor.at;
        let (Some(draft), Some(offer)) = (&self.draft, &self.reading.offer) else { return };
        let Some(DraftLine::Column(id)) = grid::line(draft, offer, at) else { return };
        let primary = grid::is_primary(draft, id);
        let Some(column) = draft.column(id) else { return };
        let why = match at.cell {
            grid::NOT_NULL if primary => Some("A primary key is always not null."),
            grid::NOT_NULL if column.value.identity.is_some() => Some("A column the database numbers is always not null."),
            _ => None,
        };
        if let Some(why) = why {
            self.cursor.says = Some((at, why.into()));
            return cx.notify();
        }
        let nullable = column.value.nullable;
        match at.cell {
            grid::KEY => self.change(cx, |draft| draft.set_primary(id, !primary)),
            grid::NOT_NULL => self.change(cx, |draft| draft.set_nullable(id, !nullable)),
            _ => {}
        }
    }

    /// A new column, its name open to be typed. It is added once it has one.
    pub(super) fn add_column(&mut self) -> Option<LineId> {
        if !self.editable() {
            return None;
        }
        let draft = self.draft.as_mut()?;
        let before = draft.clone();
        let id = draft.add_column();
        let kind = if draft.base().engine == Engine::Oracle { "VARCHAR2(255)" } else { "text" };
        draft.set_column_type(id, kind);
        self.cursor.at = grid::at(Sheet::Columns, draft.columns().len() - 1, grid::NAME);
        self.history.push(before);
        self.cursor.pending = Some(DraftLine::Column(id));
        Some(id)
    }

    /// "Index on {column}" from a column's menu.
    pub(super) fn index_on(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(column) = self.draft.as_ref().and_then(|draft| draft.columns().get(row)).map(|column| column.id) else { return };
        self.keep(cx);
        self.front = Tab::Index;
        self.change(cx, |draft| {
            let id = draft.add_key(NewKey::Index);
            draft.set_key_columns(id, &[(column, false)]);
        });
    }

    /// A new key of the tab's kind, its columns (a check's condition) open to
    /// be typed.
    pub(super) fn add_key(&mut self, tab: Tab) -> bool {
        if !self.editable() {
            return false;
        }
        let what = match tab {
            Tab::Foreign => {
                NewKey::Foreign(ForeignRef { schema: String::new(), table: String::new(), columns: Vec::new(), on_delete: Default::default(), on_update: Default::default() })
            }
            Tab::Index => NewKey::Index,
            Tab::Unique => NewKey::Unique,
            Tab::Check => NewKey::Check,
        };
        self.front = tab;
        let (Some(draft), Some(offer)) = (&mut self.draft, &self.reading.offer) else { return false };
        let before = draft.clone();
        let id = draft.add_key(what);
        let Some((sheet, row)) = grid::place(draft, offer, DraftLine::Key(id)) else { return false };
        self.cursor.at = grid::at(sheet, row, grid::OVER);
        self.history.push(before);
        self.cursor.pending = Some(DraftLine::Key(id));
        true
    }

    /// Takes away a new line that never got what makes it one, as if it was
    /// never added. Whether there was one.
    pub(super) fn forget_pending(&mut self) -> bool {
        let Some(line) = self.cursor.pending.take() else { return false };
        let Some(draft) = &mut self.draft else { return false };
        let empty = match line {
            DraftLine::Column(id) => draft.column(id).is_some_and(|column| column.value.name.is_empty()),
            DraftLine::Key(id) => draft.key(id).is_some_and(|key| match &key.value.kind {
                KeyKind::Check(condition) => condition.is_empty(),
                _ => key.value.columns.is_empty(),
            }),
            DraftLine::Table => false,
        };
        if empty && let Some(before) = self.history.drop_last() {
            *draft = before;
            self.settle();
        }
        empty
    }

    /// ⌥⇧↑ ⌥⇧↓: the selected column one place `by`.
    pub(super) fn reorder(&mut self, by: isize, cx: &mut Context<Self>) {
        let at = self.cursor.at;
        if at.sheet == Sheet::Columns && let Some(to) = at.row.checked_add_signed(by) {
            self.move_line_of(at.row, to, cx);
        }
    }

    /// The column in line `from` goes to line `to`, where the engine keeps an
    /// order of columns.
    pub(super) fn move_line_of(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        let (Some(draft), Some(offer)) = (&self.draft, &self.reading.offer) else { return };
        let can = if draft.is_new_table() { offer.reorder_new } else { offer.reorder };
        let Some(column) = draft.columns().get(from) else { return };
        if !can || column.dropped || to >= draft.columns().len() || !self.editable() {
            return;
        }
        let id = column.id;
        self.cursor.at = grid::at(Sheet::Columns, to, self.cursor.at.cell);
        self.change(cx, |draft| draft.move_column(id, to));
    }
}

/// Puts back what a column's line shows of its keys: the key over it alone
/// and its place in the primary key.
fn take_back_cells(draft: &mut Draft, id: LineId) {
    let alone = |draft: &Draft, key: LineId| {
        draft.key(key).is_some_and(|key| matches!(key.value.kind, KeyKind::Foreign(_)) && key.value.columns.iter().all(|c| c.column == id))
    };
    let foreign: Vec<LineId> = draft.keys().iter().map(|key| key.id).filter(|key| alone(draft, *key)).collect();
    for key in foreign {
        draft.take_back(DraftLine::Key(key));
    }
    let Some(was) = draft.column_was(id).map(|was| was.name.clone()) else { return };
    let was_primary = draft.base().keys.iter().any(|key| key.kind == KeyKind::Primary && key.columns.iter().any(|c| c.name == was));
    if was_primary != grid::is_primary(draft, id) {
        draft.set_primary(id, was_primary);
    }
}
