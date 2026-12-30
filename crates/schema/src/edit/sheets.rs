//! The page's cells drawn: the table's name and comment, the columns, the tabs
//! of keys and the sheet in front, each with its open cell, what it offers and
//! its line's menu; and the line under them.
//!
//! Not here: what a cell holds (`grid`), laying these out (`view`), the parts'
//! look (`jnana_ui::system`), the words about changes (`words`).

use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::{AnyElement, App, ClipboardItem, Context, IntoElement, SharedString, Styled as _, WeakEntity, Window};
use jnana_db::alter::{Draft, DraftLine, LineState, Offer, Problem, ProblemWhat};
use jnana_ui::system::{
    DraftCell, DraftRow, DraftSheet, DraftTitle, DraftWidth, OpenCell, PickList, SheetTab, SheetTabs,
};
use jnana_ui::{Accent, AppIcon};

use super::grid::{self, At, Part, Sheet, Tab};
use super::offers;
use super::refusals::Refusal;
use super::tab::EditSchemaTab;
use super::words;

const TOUCHED: &str = "Click a change to go to it";
const TYPING: &str = "Tab right · ↵ below · Esc undo";
const CHOOSING: &str = "↑ ↓ choose · ↵ take it · Esc close the list";

fn rest() -> String {
    format!("Double-click or ↵ to change any cell · the bin at a line’s end drops it, or {}⌫", words::secondary())
}

/// What a cell is marked with beyond its value: why it can't be kept or
/// planned.
type Marks = Vec<(At, String)>;

/// A tab's words: its label, what its button adds, and what it says empty.
fn tab_words(tab: Tab) -> (&'static str, &'static str, &'static str) {
    match tab {
        Tab::Foreign => ("Foreign keys", "New foreign key", "No foreign keys: no column has to match a row of another table."),
        Tab::Index => ("Indexes", "New index", "No indexes: one makes finding rows by its columns faster."),
        Tab::Unique => ("Unique", "New unique rule", "No unique rules: one refuses a second row with the same values."),
        Tab::Check => ("Checks", "New check", "No checks: one refuses rows its condition isn’t true for."),
    }
}

fn headings(tab: Tab) -> Vec<(&'static str, DraftWidth)> {
    grid::parts(tab)
        .iter()
        .map(|part| match part {
            Part::Over if tab == Tab::Check => ("Condition", DraftWidth::Phrase),
            Part::Over => ("Columns", DraftWidth::Phrase),
            Part::Target => ("Points to", DraftWidth::Phrase),
            Part::Rule => ("On delete", DraftWidth::Word),
            Part::Method => ("Method", DraftWidth::Word),
            Part::Name => ("Name", DraftWidth::Rest),
        })
        .collect()
}

/// One of the sheets' ids: each has its own place and widths.
fn sheet_id(sheet: Sheet) -> &'static str {
    match sheet {
        Sheet::Table => "edit-schema-title",
        Sheet::Columns => "edit-schema-columns",
        Sheet::Keys(Tab::Foreign) => "edit-schema-foreign",
        Sheet::Keys(Tab::Index) => "edit-schema-indexes",
        Sheet::Keys(Tab::Unique) => "edit-schema-unique",
        Sheet::Keys(Tab::Check) => "edit-schema-checks",
    }
}

/// An entry of a line's menu; the page has the keyboard again after it.
fn item(this: &WeakEntity<EditSchemaTab>, label: String, run: impl Fn(&mut EditSchemaTab, &mut Window, &mut Context<EditSchemaTab>) + 'static) -> PopupMenuItem {
    let this = this.clone();
    PopupMenuItem::new(label).on_click(move |_, window, cx| {
        _ = this.update(cx, |tab, cx| {
            tab.focus.focus(window, cx);
            run(tab, window, cx);
            cx.notify();
        })
    })
}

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
            let Some(at) = problem_at(draft, offer, problem) else { continue };
            marks.push((at, words::problem(draft, problem)));
        }
        marks
    }

    /// A cell with what it was, why it can't be so, or that it will be
    /// refused.
    fn marked(&self, at: At, cell: DraftCell, was: Option<String>, wrong: &Marks, refusals: &[Refusal]) -> DraftCell {
        let cell = match was {
            Some(was) => cell.was(was),
            None => cell,
        };
        if let Some((_, why)) = wrong.iter().find(|(marked, _)| *marked == at) {
            return cell.wrong(why.clone());
        }
        match refusals.iter().find(|refusal| refusal.at == at) {
            Some(refusal) => cell.will_be_refused(refusal.why.clone()),
            None => cell,
        }
    }

    /// The table's name and comment, above everything.
    pub(super) fn title_line(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(draft) = &self.draft else { return gpui_kit::div().into_any_element() };
        let base = draft.base();
        let mut name = match draft.name() {
            "" => DraftCell::quiet("Name the table"),
            name => DraftCell::text(name.to_string()),
        };
        let mut comment = match draft.comment() {
            Some(comment) => DraftCell::text(comment.to_string()),
            None => DraftCell::quiet("Add a comment"),
        };
        if !draft.is_new_table() {
            if draft.name() != base.name {
                name = name.was(base.name.clone());
            }
            if draft.comment() != base.comment.as_deref() {
                comment = comment.was(base.comment.clone().unwrap_or_default());
            }
        }
        if let Some((at, why)) = &self.cursor.says
            && at.sheet == Sheet::Table
        {
            if at.cell == grid::TABLE_NAME {
                name = name.wrong(why.clone());
            } else {
                comment = comment.wrong(why.clone());
            }
        }
        let on_cell = cx.weak_entity();
        let title = DraftTitle::new(sheet_id(Sheet::Table), name, comment).on_cell(move |cell, times, window, cx| {
            _ = on_cell.update(cx, |this, cx| this.press(grid::at(Sheet::Table, 0, cell), times, window, cx))
        });
        let at = self.cursor.at;
        if at.sheet != Sheet::Table {
            return title.into_any_element();
        }
        let title = title.selected(at.cell);
        match &self.cursor.field {
            Some(field) => {
                let input = Input::new(&field.input).appearance(false).bordered(false).small().px_0().w_full();
                title.open(at.cell, OpenCell::new("edit-schema-open", input)).into_any_element()
            }
            None => title.into_any_element(),
        }
    }

    fn column_rows(&self, draft: &Draft, offer: &Offer, wrong: &Marks, refusals: &[Refusal], refused: &[DraftLine]) -> Vec<DraftRow> {
        draft
            .columns()
            .iter()
            .enumerate()
            .map(|(row, column)| {
                let id = column.id;
                let text = |cell| grid::column_text(draft, offer, id, cell);
                let default = text(grid::DEFAULT);
                let default = if column.value.identity.is_some() { DraftCell::quiet(default) } else { DraftCell::code(default) };
                let values = [
                    DraftCell::keys(grid::is_primary(draft, id), grid::leads_to(draft, id)),
                    DraftCell::name(text(grid::NAME)),
                    DraftCell::data_type(text(grid::KIND)),
                    DraftCell::tick(!column.value.nullable),
                    default.if_empty("No default"),
                    DraftCell::target(text(grid::TARGET)).if_empty("Points to no table"),
                    DraftCell::text(text(grid::COMMENT)).if_empty("No comment"),
                ];
                let cells = values.into_iter().enumerate().map(|(cell, value)| {
                    let was = grid::column_was_text(draft, offer, id, cell).filter(|was| *was != text(cell));
                    self.marked(grid::at(Sheet::Columns, row, cell), value, was, wrong, refusals)
                });
                let line = DraftRow::new(cells.collect());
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

    fn key_rows(&self, draft: &Draft, offer: &Offer, tab: Tab, wrong: &Marks, refusals: &[Refusal], refused: &[DraftLine]) -> Vec<DraftRow> {
        grid::keys(draft, offer, tab)
            .into_iter()
            .enumerate()
            .map(|(row, key)| {
                let cells = grid::parts(tab).iter().enumerate().map(|(cell, part)| {
                    let text = grid::key_text(draft, key, *part);
                    let value = match part {
                        Part::Over if tab == Tab::Check => DraftCell::code(text.clone()),
                        Part::Over => DraftCell::name(text.clone()),
                        Part::Target => DraftCell::target(text.clone()).if_empty("Choose what it points to"),
                        Part::Method => DraftCell::text(text.clone()).if_empty("The server’s own method"),
                        Part::Rule | Part::Name => DraftCell::text(text.clone()),
                    };
                    let was = grid::key_was_text(draft, key.id, *part).filter(|was| !key.dropped && *was != text);
                    self.marked(grid::at(Sheet::Keys(tab), row, cell), value, was, wrong, refusals)
                });
                let line = DraftRow::new(cells.collect());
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

    /// Selection, the open cell with what it offers, and the handlers of a
    /// sheet.
    fn wired(&self, sheet: Sheet, lines: DraftSheet, cx: &mut Context<Self>) -> DraftSheet {
        let (on_cell, on_undo, on_drop) = (cx.weak_entity(), cx.weak_entity(), cx.weak_entity());
        let mut lines = lines
            .on_cell(move |row, cell, times, window, cx| _ = on_cell.update(cx, |this, cx| this.press(grid::at(sheet, row, cell), times, window, cx)))
            .on_undo(move |row, window, cx| {
                _ = on_undo.update(cx, |this, cx| {
                    this.go(grid::at(sheet, row, 1), window, cx);
                    this.take_back(grid::at(sheet, row, 0), cx);
                })
            })
            .on_drop_line(move |row, window, cx| {
                _ = on_drop.update(cx, |this, cx| {
                    this.go(grid::at(sheet, row, 1), window, cx);
                    this.drop_line(cx);
                })
            });
        let at = self.cursor.at;
        if at.sheet != sheet {
            return lines;
        }
        lines = lines.selected(at.row, at.cell);
        let Some(field) = &self.cursor.field else { return lines };
        let (input, lit) = (field.input.clone(), field.lit);
        lines = lines.open(at.row, at.cell, move |_, _: &mut App| {
            let field = Input::new(&input).appearance(false).bordered(false).small().px_0().w_full();
            OpenCell::new("edit-schema-open", field).into_any_element()
        });
        let offered = self.offers(cx);
        if offered.is_empty() {
            return lines;
        }
        let this = cx.weak_entity();
        let note = offers::note(at);
        lines.beneath(move |_, _: &mut App| {
            let this = this.clone();
            let mut list = PickList::new("edit-schema-list").lit(lit);
            if let Some(note) = note {
                list = list.note(note);
            }
            let mut group = "";
            for choice in &offered {
                if choice.group != group {
                    group = &choice.group;
                    list = list.heading(group.to_string());
                }
                list = list.item(choice.label.clone(), choice.detail.clone());
                if let Some(family) = choice.family {
                    list = list.data_type(family);
                }
                if choice.unfit {
                    list = list.unfit();
                }
            }
            list.on_pick(move |ix, window, cx| _ = this.update(cx, |this, cx| this.pick(ix, window, cx))).into_any_element()
        })
    }

    /// The columns: the main sheet.
    pub(super) fn columns_sheet(&self, refusals: &[Refusal], refused: &[DraftLine], cx: &mut Context<Self>) -> DraftSheet {
        let (Some(draft), Some(offer)) = (&self.draft, &self.reading.offer) else {
            return DraftSheet::new(sheet_id(Sheet::Columns), Vec::new(), Vec::new());
        };
        let wrong = self.wrong(draft, offer);
        let headings = vec![
            ("Key", DraftWidth::Mark),
            ("Name", DraftWidth::Word),
            ("Type", DraftWidth::Word),
            ("Not null", DraftWidth::Short),
            ("Default", DraftWidth::Word),
            ("Points to", DraftWidth::Word),
            ("Comment", DraftWidth::Rest),
        ];
        let rows = self.column_rows(draft, offer, &wrong, refusals, refused);
        let add = cx.weak_entity();
        // A long name (1) narrows before its type is cut.
        let mut sheet = DraftSheet::new(sheet_id(Sheet::Columns), headings, rows).numbered().roomy().gives_way(1).keeps(&self.widths[0]).add("New column").on_add(
            move |_, window, cx| {
                _ = add.update(cx, |this, cx| {
                    if this.keep(cx) && this.add_column().is_some() {
                        this.open(None, window, cx);
                    }
                })
            },
        );
        let can_move = if draft.is_new_table() { offer.reorder_new } else { offer.reorder };
        if can_move && self.editable() {
            let moved = cx.weak_entity();
            sheet = sheet.on_move(move |from, to, _, cx| _ = moved.update(cx, |this, cx| this.move_line_of(from, to, cx)));
        }
        let lines: Vec<(String, bool, bool)> = draft
            .columns()
            .iter()
            .map(|column| {
                let changed = self.state(DraftLine::Column(column.id)) != LineState::Unchanged || grid::column_differs(draft, offer, column.id);
                (column.value.name.clone(), changed, column.dropped)
            })
            .collect();
        let this = cx.weak_entity();
        let sheet = sheet.menu(move |row, menu, _, _| {
            let Some((name, changed, dropped)) = lines.get(row).cloned() else { return menu };
            let copied = name.clone();
            let line = grid::at(Sheet::Columns, row, grid::NAME);
            let mut menu = menu;
            if !dropped {
                menu = menu
                    .item(item(&this, format!("Index on {name}"), move |tab, _, cx| tab.index_on(row, cx)))
                    .item(item(&this, format!("Drop {name}"), move |tab, window, cx| {
                        tab.go(line, window, cx);
                        tab.drop_line(cx);
                    }));
            }
            if changed {
                menu = menu.item(item(&this, "Undo changes".into(), move |tab, _, cx| tab.take_back(line, cx)));
            }
            menu.separator().item(item(&this, "Copy name".into(), move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()))))
        });
        self.wired(Sheet::Columns, sheet, cx)
    }

    /// The sheet of the tab in front.
    pub(super) fn keys_sheet(&self, refusals: &[Refusal], refused: &[DraftLine], cx: &mut Context<Self>) -> DraftSheet {
        let tab = self.front;
        let sheet = Sheet::Keys(tab);
        let (Some(draft), Some(offer)) = (&self.draft, &self.reading.offer) else {
            return DraftSheet::new(sheet_id(sheet), Vec::new(), Vec::new());
        };
        let wrong = self.wrong(draft, offer);
        let widths = 1 + grid::tabs(offer).iter().position(|t| *t == tab).unwrap_or_default();
        let rows = self.key_rows(draft, offer, tab, &wrong, refusals, refused);
        let lines: Vec<(bool, bool)> = grid::keys(draft, offer, tab)
            .iter()
            .map(|key| (key.dropped, self.state(DraftLine::Key(key.id)) != LineState::Unchanged))
            .collect();
        let this = cx.weak_entity();
        let drawn = DraftSheet::new(sheet_id(sheet), headings(tab), rows).roomy().nothing(tab_words(tab).2).keeps(&self.widths[widths]).menu(
            move |row, menu, _, _| {
                let (gone, changed) = lines.get(row).copied().unwrap_or((false, false));
                let line = grid::at(sheet, row, grid::OVER);
                let mut menu = menu;
                if !gone {
                    menu = menu.item(item(&this, "Drop it".into(), move |tab, window, cx| {
                        tab.go(line, window, cx);
                        tab.drop_line(cx);
                    }));
                }
                if changed {
                    menu = menu.item(item(&this, "Undo changes".into(), move |tab, _, cx| tab.take_back(line, cx)));
                }
                menu
            },
        );
        self.wired(sheet, drawn, cx)
    }

    /// The tabs, each with what waits in it.
    pub(super) fn key_tabs(&self, refusals: &[Refusal], cx: &mut Context<Self>) -> SheetTabs {
        let shown = match &self.reading.offer {
            Some(offer) => grid::tabs(offer),
            None => vec![Tab::Foreign],
        };
        let selected = shown.iter().position(|tab| *tab == self.front).unwrap_or_default();
        let (select, order) = (cx.weak_entity(), shown.clone());
        let mut tabs = SheetTabs::new("edit-schema-kinds", selected, move |n, window, cx| {
            if let Some(tab) = order.get(n).copied() {
                _ = select.update(cx, |this, cx| this.show_tab(tab, window, cx));
            }
        });
        for tab in shown {
            let lines = match (&self.draft, &self.reading.offer) {
                (Some(draft), Some(offer)) => grid::keys(draft, offer, tab),
                _ => Vec::new(),
            };
            let icon = match tab {
                Tab::Foreign => AppIcon::ForeignKey,
                Tab::Index => AppIcon::Index,
                Tab::Unique => AppIcon::Unique,
                Tab::Check => AppIcon::Checks,
            };
            let changed = lines.iter().any(|key| self.state(DraftLine::Key(key.id)) != LineState::Unchanged);
            let refused = refusals.iter().any(|refusal| refusal.at.sheet == Sheet::Keys(tab));
            let drawn = SheetTab::new(icon, tab_words(tab).0, lines.len()).changed(changed).refused(refused);
            tabs = tabs.tab(if tab == Tab::Foreign { drawn.hue(Accent::ForeignKey) } else { drawn });
        }
        let front = self.front;
        tabs.add(
            tab_words(front).1,
            cx.listener(move |this, _, window, cx| {
                if this.keep(cx) && this.add_key(front) {
                    this.open(None, window, cx);
                    // An index or a rule is nothing but its columns: the list
                    // of them is there to choose from.
                    this.show_list(cx);
                }
            }),
        )
    }

    /// The line under the page: why, what is in the way, or what the keys do.
    pub(super) fn hint(&self, refusals: &[Refusal], cx: &App) -> SharedString {
        let (Some(draft), Some(offer)) = (&self.draft, &self.reading.offer) else { return SharedString::default() };
        let at = self.cursor.at;
        if let Some((_, why)) = self.wrong(draft, offer).iter().find(|(marked, _)| *marked == at) {
            return why.clone().into();
        }
        if self.cursor.field.is_some() {
            return if self.offers(cx).is_empty() { TYPING.into() } else { CHOOSING.into() };
        }
        // What the open panel says is not said twice.
        if !self.panel_shown {
            if let Some(refusal) = refusals.iter().find(|refusal| refusal.at == at) {
                return refusal.why.clone().into();
            }
            if let Some(warning) = grid::line(draft, offer, at).and_then(|line| self.worst_of(line, cx)) {
                return warning.into();
            }
        }
        if let (Some(query), Some(rows)) = (self.query(cx), self.matches(cx))
            && rows.is_empty()
        {
            return format!("No column of {} has “{query}” in its name.", self.title()).into();
        }
        if draft.is_new_table() && draft.name().is_empty() {
            return "Name the table · ↵ its first column".into();
        }
        if at.sheet == Sheet::Columns && matches!(at.cell, grid::KEY) {
            return "Space, or a click on the selected cell, puts it into the primary key or takes it out".into();
        }
        if at.sheet == Sheet::Columns && at.cell == grid::NOT_NULL {
            return "Space or a click turns it · ↵ goes on".into();
        }
        let was = match grid::line(draft, offer, at) {
            Some(DraftLine::Column(id)) => grid::column_was_text(draft, offer, id, at.cell).filter(|was| *was != grid::column_text(draft, offer, id, at.cell)),
            _ => None,
        };
        match was {
            Some(was) if was.is_empty() => format!("was empty · ↵ edit · {}Z undo", words::secondary()).into(),
            Some(was) => format!("was {was} · ↵ edit · {}Z undo", words::secondary()).into(),
            None if self.changes() > 0 && at.sheet == Sheet::Table => TOUCHED.into(),
            None => rest().into(),
        }
    }
}

/// Where a problem is said. The primary key has no sheet of its own: a column
/// it names that is dropped is told at that column's key.
pub(super) fn problem_at(draft: &Draft, offer: &Offer, problem: &Problem) -> Option<At> {
    if let ProblemWhat::ColumnDropped { column } = &problem.what
        && let DraftLine::Key(id) = problem.line
        && draft.key(id).is_some_and(|key| grid::tab_of(&key.value.kind).is_none())
        && let Some(row) = draft.columns().iter().position(|c| c.dropped && c.value.name == *column)
    {
        return Some(grid::at(Sheet::Columns, row, grid::KEY));
    }
    let (sheet, row) = grid::place(draft, offer, problem.line)?;
    Some(grid::at(sheet, row, problem_cell(sheet, &problem.what)))
}

/// The cell a problem is said at, on its line.
fn problem_cell(sheet: Sheet, what: &ProblemWhat) -> usize {
    use ProblemWhat as What;
    match (sheet, what) {
        (Sheet::Table, _) => grid::TABLE_NAME,
        (Sheet::Columns, What::TypeMissing) => grid::KIND,
        (Sheet::Columns, What::IdentityNotAdded) => grid::DEFAULT,
        (Sheet::Columns, _) => grid::NAME,
        (Sheet::Keys(tab), What::NameTaken | What::NameMissing) => grid::cell_of(tab, Part::Name),
        (Sheet::Keys(tab), What::ColumnCount) => grid::cell_of(tab, Part::Target),
        (Sheet::Keys(_), _) => grid::OVER,
    }
}
