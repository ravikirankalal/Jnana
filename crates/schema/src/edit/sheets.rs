//! The left side drawn: the table, its columns and its keys as sheets of the
//! draft, the open cell with what it offers, and the line under them.
//!
//! Not here: what a cell holds (`grid`), the parts' look
//! (`jnana_ui::system`), the words about changes (`words`).

use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::Input;
use gpui_kit::component::v_flex;
use gpui_kit::{AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, div, relative};
use jnana_db::alter::{Draft, DraftLine, LineState, Offer};
use jnana_ui::system::{BottomLine, DraftCell, DraftRow, DraftSheet, DraftWidth, OpenCell, PickList};

use super::grid::{self, At, Sheet};
use super::offers;
use super::tab::EditSchemaTab;
use super::words;

const TOUCHED: &str = "Click a change to go to it";
fn rest() -> String {
    let key = words::secondary();
    format!("↵ edit · type to replace · {key}⌫ drop · {key}Z undo")
}
const TYPING: &str = "Tab right · ↵ below · Esc undo";
const CHOOSING: &str = "↑ ↓ choose · ↵ take it · Esc close the list";

/// What a cell is marked with beyond its value: by line and heading.
type Marks = Vec<(At, String)>;

impl EditSchemaTab {
    /// The cells that can't be kept or planned, and why.
    fn wrong(&self, draft: &Draft, offer: &Offer) -> Marks {
        let mut marks: Marks = Vec::new();
        if let Some((at, why)) = &self.cursor.says {
            marks.push((*at, why.clone()));
        }
        let problems = self.plan.as_ref().and_then(|plan| plan.as_ref().err()).map(Vec::as_slice).unwrap_or_default();
        for problem in problems {
            // A line being added isn't wrong for what it doesn't have yet.
            if self.cursor.pending == Some(problem.line) {
                continue;
            }
            let Some((sheet, row)) = grid::place(draft, offer, problem.line) else { continue };
            let cell = problem_cell(sheet, &problem.what);
            marks.push((grid::at(sheet, row, cell), words::problem(draft, problem)));
        }
        // A new key from a column of another type.
        for (row, column) in draft.columns().iter().enumerate().filter(|(_, column)| !column.dropped) {
            let Some(key) = grid::foreign_of(draft, column.id).filter(|key| key.from.is_none()) else { continue };
            let jnana_db::alter::KeyKind::Foreign(to) = &key.value.kind else { continue };
            let target = self.reading.targets.iter().find(|t| t.schema == to.schema && t.table == to.table && t.columns == to.columns);
            let Some(kind) = target.and_then(|target| target.types.first()) else { continue };
            if !kind.eq_ignore_ascii_case(&column.value.type_sql) {
                let label = grid::target_label(draft, &to.schema, &to.table, &to.columns);
                let why = format!("{label} is {kind}, {} is {}.", column.value.name, column.value.type_sql);
                marks.push((grid::at(Sheet::Columns, row, grid::TARGET), why));
            }
        }
        marks
    }

    fn table_rows(&self, draft: &Draft, wrong: &Marks) -> Vec<DraftRow> {
        let cell = |ix: usize, shown: DraftCell| match wrong.iter().find(|(at, _)| *at == grid::at(Sheet::Table, 0, ix)) {
            Some((_, why)) => shown.wrong(why.clone()),
            None => shown,
        };
        let mut name = match draft.name() {
            "" => DraftCell::quiet("Name the table"),
            name => DraftCell::text(name.to_string()),
        };
        let mut comment = DraftCell::text(draft.comment().unwrap_or_default().to_string());
        let changed = self.state(DraftLine::Table) == LineState::Changed;
        if changed {
            let base = draft.base();
            if draft.name() != base.name {
                name = name.was(base.name.clone());
            }
            if draft.comment() != base.comment.as_deref() {
                comment = comment.was(base.comment.clone().unwrap_or_default());
            }
        }
        let row = DraftRow::new(vec![cell(grid::TABLE_NAME, name), cell(grid::TABLE_COMMENT, comment)]);
        vec![if changed { row.changed() } else { row }]
    }

    fn column_rows(&self, draft: &Draft, offer: &Offer, wrong: &Marks, refused: &[DraftLine]) -> Vec<DraftRow> {
        draft
            .columns()
            .iter()
            .enumerate()
            .map(|(row, column)| {
                let id = column.id;
                let text = |cell| grid::column_text(draft, offer, id, cell);
                let shown = |cell: usize, value: DraftCell| {
                    let value = match grid::column_was_text(draft, offer, id, cell) {
                        Some(was) if was != text(cell) => value.was(was),
                        _ => value,
                    };
                    match wrong.iter().find(|(at, _)| *at == grid::at(Sheet::Columns, row, cell)) {
                        Some((_, why)) => value.wrong(why.clone()),
                        None => value,
                    }
                };
                let default = text(grid::DEFAULT);
                let default = if column.value.identity.is_some() { DraftCell::quiet(default) } else { DraftCell::code(default) };
                let line = DraftRow::new(vec![
                    shown(grid::KEY, DraftCell::key(grid::is_primary(draft, id))),
                    shown(grid::NAME, DraftCell::text(text(grid::NAME))),
                    shown(grid::KIND, DraftCell::text(text(grid::KIND))),
                    shown(grid::NOT_NULL, DraftCell::tick(!column.value.nullable)),
                    shown(grid::DEFAULT, default),
                    shown(grid::TARGET, DraftCell::target(text(grid::TARGET))),
                    shown(grid::COMMENT, DraftCell::text(text(grid::COMMENT))),
                ]);
                let line = match self.state(DraftLine::Column(id)) {
                    LineState::Added => line.added(),
                    LineState::Dropped => line.dropped(),
                    LineState::Changed => line.changed(),
                    LineState::Unchanged if grid::column_differs(draft, offer, id) => line.changed(),
                    LineState::Unchanged => line,
                };
                if refused.contains(&DraftLine::Column(id)) { line.refused() } else { line }
            })
            .collect()
    }

    fn key_rows(&self, draft: &Draft, offer: &Offer, wrong: &Marks, refused: &[DraftLine]) -> Vec<DraftRow> {
        grid::keys(draft, offer)
            .into_iter()
            .enumerate()
            .map(|(row, key)| {
                let shown = |cell: usize, value: DraftCell| {
                    let value = match grid::key_was_text(draft, key.id, cell) {
                        Some(was) if !key.dropped && was != grid::key_text(draft, key, cell) => value.was(was),
                        _ => value,
                    };
                    match wrong.iter().find(|(at, _)| *at == grid::at(Sheet::Keys, row, cell)) {
                        Some((_, why)) => value.wrong(why.clone()),
                        None => value,
                    }
                };
                let text = |cell| grid::key_text(draft, key, cell);
                let over = match key.value.kind {
                    jnana_db::alter::KeyKind::Check(_) => DraftCell::code(text(grid::OVER)),
                    _ => DraftCell::text(text(grid::OVER)),
                };
                let line = DraftRow::new(vec![
                    DraftCell::text(text(grid::KEY_KIND)),
                    shown(grid::OVER, over),
                    shown(grid::KEY_TARGET, DraftCell::target(text(grid::KEY_TARGET))),
                    shown(grid::ON_DELETE, DraftCell::text(text(grid::ON_DELETE))),
                    shown(grid::KEY_NAME, DraftCell::text(text(grid::KEY_NAME))),
                ]);
                let line = match self.state(DraftLine::Key(key.id)) {
                    LineState::Added => line.added(),
                    LineState::Dropped => line.dropped(),
                    LineState::Changed => line.changed(),
                    LineState::Unchanged => line,
                };
                if refused.contains(&DraftLine::Key(key.id)) { line.refused() } else { line }
            })
            .collect()
    }

    /// Selection, the open cell and the handlers of one sheet.
    fn wired(&self, sheet: Sheet, mut sheet_of: DraftSheet, cx: &mut Context<Self>) -> DraftSheet {
        let at = self.cursor.at;
        let (on_cell, on_undo) = (cx.weak_entity(), cx.weak_entity());
        sheet_of = sheet_of
            .on_cell(move |row, cell, times, window, cx| _ = on_cell.update(cx, |this, cx| this.press(grid::at(sheet, row, cell), times, window, cx)))
            .on_undo(move |row, _, cx| {
                _ = on_undo.update(cx, |this, cx| {
                    this.keep(cx);
                    this.take_back(grid::at(sheet, row, 0), cx);
                })
            });
        if at.sheet != sheet {
            return sheet_of;
        }
        sheet_of = sheet_of.selected(at.row, at.cell);
        let Some(field) = &self.cursor.field else { return sheet_of };
        let (input, lit) = (field.input.clone(), field.lit);
        sheet_of = sheet_of.open(at.row, at.cell, move |_, _: &mut App| {
            let field = Input::new(&input).appearance(false).bordered(false).xsmall().px_0().w_full();
            OpenCell::new("edit-schema-open", field).into_any_element()
        });
        let offered = self.offers(cx);
        if offered.is_empty() {
            return sheet_of;
        }
        let this = cx.weak_entity();
        let note = match (self.hidden_offers(cx), offers::note(at)) {
            (0, note) => note.map(String::from),
            (more, note) => Some(format!("{more} more, type to find.{}", note.map(|note| format!(" {note}")).unwrap_or_default())),
        };
        sheet_of.beneath(move |_, _: &mut App| {
            let this = this.clone();
            let mut list = PickList::new("edit-schema-list").lit(lit);
            let mut group = "";
            for choice in &offered {
                if choice.group != group {
                    group = &choice.group;
                    list = list.heading(group.to_string());
                }
                list = list.item(choice.label.clone(), choice.detail.clone());
            }
            if let Some(note) = &note {
                list = list.note(note.clone());
            }
            list.on_pick(move |ix, window, cx| _ = this.update(cx, |this, cx| this.pick(ix, window, cx))).into_any_element()
        })
    }

    /// The line under the sheets: why, what is in the way, or what the keys do.
    fn hint(&self, draft: &Draft, offer: &Offer, wrong: &Marks, cx: &App) -> String {
        let at = self.cursor.at;
        if let Some((_, why)) = wrong.iter().find(|(marked, _)| *marked == at) {
            return why.clone();
        }
        if let Some(warning) = grid::line(draft, offer, at).and_then(|line| self.worst_of(line, cx)) {
            return warning;
        }
        if let (Some(query), Some(rows)) = (self.query(cx), self.matches(cx))
            && rows.is_empty()
        {
            return format!("No column of {} has “{query}” in its name.", self.title());
        }
        if self.cursor.field.is_some() {
            return if self.offers(cx).is_empty() { TYPING.into() } else { CHOOSING.into() };
        }
        if draft.is_new_table() && draft.name().is_empty() {
            return "Name the table · ↵ its first column".into();
        }
        let was = match grid::line(draft, offer, at) {
            Some(DraftLine::Column(id)) => grid::column_was_text(draft, offer, id, at.cell).filter(|was| *was != grid::column_text(draft, offer, id, at.cell)),
            _ => None,
        };
        match was {
            Some(was) if was.is_empty() => format!("was empty · ↵ edit · {}Z undo", words::secondary()),
            Some(was) => format!("was {was} · ↵ edit · {}Z undo", words::secondary()),
            None if self.changes() > 0 && at.sheet == Sheet::Table => TOUCHED.into(),
            None => rest(),
        }
    }

    /// The three sheets and the line under them.
    pub(super) fn sheets(&self, refused: &[DraftLine], cx: &mut Context<Self>) -> AnyElement {
        let (Some(draft), Some(offer)) = (&self.draft, &self.reading.offer) else { return div().into_any_element() };
        let wrong = self.wrong(draft, offer);
        let table = DraftSheet::new(
            "edit-schema-table",
            vec![("Table", DraftWidth::Phrase), ("Comment", DraftWidth::Rest)],
            self.table_rows(draft, &wrong),
        );
        let columns = DraftSheet::new(
            "edit-schema-columns",
            vec![
                ("Key", DraftWidth::Mark),
                ("Column", DraftWidth::Word),
                ("Type", DraftWidth::Word),
                ("Not null", DraftWidth::Short),
                ("Default", DraftWidth::Word),
                ("Points to", DraftWidth::Word),
                ("Comment", DraftWidth::Rest),
            ],
            self.column_rows(draft, offer, &wrong, refused),
        )
        .numbered()
        .add("New column");
        let mut keys = DraftSheet::new(
            "edit-schema-keys",
            vec![
                ("Key or index", DraftWidth::Word),
                ("Columns", DraftWidth::Phrase),
                ("Points to", DraftWidth::Word),
                ("On delete", DraftWidth::Word),
                ("Name", DraftWidth::Rest),
            ],
            self.key_rows(draft, offer, &wrong, refused),
        )
        .add("Foreign key")
        .add("Index")
        .add("Unique");
        if offer.checks {
            keys = keys.add("Check");
        }
        let (add_column, add_key) = (cx.weak_entity(), cx.weak_entity());
        let can_move = if draft.is_new_table() { offer.reorder_new } else { offer.reorder };
        let columns = match can_move && self.editable() {
            true => {
                let moved = cx.weak_entity();
                columns.on_move(move |from, to, _, cx| _ = moved.update(cx, |this, cx| this.move_line_of(from, to, cx)))
            }
            false => columns,
        };
        let columns = columns.on_add(move |_, window, cx| {
            _ = add_column.update(cx, |this, cx| {
                if this.keep(cx) && this.add_column().is_some() {
                    this.open(None, window, cx);
                }
            })
        });
        let keys = keys.on_add(move |which, window, cx| {
            _ = add_key.update(cx, |this, cx| {
                if this.keep(cx) && this.add_key(which) {
                    this.open(None, window, cx);
                }
            })
        });
        let count = words::counted(draft.columns().len(), "column", "columns");
        let count = match self.changes() {
            0 => count,
            n => format!("{count}, {}", words::counted(n, "change", "changes")),
        };
        let hint: SharedString = self.hint(draft, offer, &wrong, cx).into();
        v_flex()
            .id("edit-schema-left")
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .gap_3()
                    .child(div().flex_none().w_full().child(self.wired(Sheet::Table, table, cx)))
                    .child(self.wired(Sheet::Columns, columns, cx))
                    .child(v_flex().w_full().min_h_0().max_h(relative(0.4)).flex_shrink_0().child(self.wired(Sheet::Keys, keys, cx))),
            )
            .child(BottomLine::new().count(Some(count.into())).hint(Some(hint)))
            .into_any_element()
    }
}

/// The cell a problem is said at.
fn problem_cell(sheet: Sheet, what: &jnana_db::alter::ProblemWhat) -> usize {
    use jnana_db::alter::ProblemWhat as What;
    match (sheet, what) {
        (Sheet::Table, _) => grid::TABLE_NAME,
        (Sheet::Columns, What::TypeMissing) => grid::KIND,
        (Sheet::Columns, What::IdentityNotAdded) => grid::DEFAULT,
        (Sheet::Columns, _) => grid::NAME,
        (Sheet::Keys, What::NameTaken | What::NameMissing) => grid::KEY_NAME,
        (Sheet::Keys, What::ColumnCount) => grid::KEY_TARGET,
        (Sheet::Keys, _) => grid::OVER,
    }
}
