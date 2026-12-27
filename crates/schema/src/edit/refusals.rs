//! What is known beforehand to be refused, and at which cell: what a plan
//! still misses, and from the plan, the checks and how a type fits its values.
//!
//! Not here: the checks themselves (`checks`), marking the cells (`sheets`),
//! counting them in the path row (`view`).

use jnana_db::alter::{CheckWhat, DraftLine, Effect, LineState, TypeFit};

use super::grid::{self, At, Part, Sheet};
use super::offers;
use super::sheets;
use super::tab::EditSchemaTab;
use super::words;

/// One thing that will be refused.
pub(super) struct Refusal {
    pub at: At,
    pub why: String,
}

/// The column cell a check is about.
fn check_cell(what: &CheckWhat) -> usize {
    match what {
        CheckWhat::Nulls { .. } | CheckWhat::NewNotNull { .. } => grid::NOT_NULL,
        CheckWhat::TooLong { .. } | CheckWhat::HasValues { .. } | CheckWhat::TypeNeedsEmpty { .. } => grid::KIND,
        _ => grid::NAME,
    }
}

impl EditSchemaTab {
    /// Each cell once, in the page's order.
    pub(super) fn refusals(&self, cx: &gpui_kit::App) -> Vec<Refusal> {
        let (Some(draft), Some(offer)) = (&self.draft, &self.reading.offer) else { return Vec::new() };
        if self.applied.is_some() {
            return Vec::new();
        }
        let mut found: Vec<Refusal> = Vec::new();
        let column = |id, cell| grid::place(draft, offer, DraftLine::Column(id)).map(|(sheet, row)| grid::at(sheet, row, cell));
        // What is still missing stops the whole plan.
        let problems = self.plan.as_ref().and_then(|plan| plan.as_ref().err()).map(Vec::as_slice).unwrap_or_default();
        for problem in problems.iter().filter(|problem| self.cursor.pending != Some(problem.line)) {
            if let Some((sheet, row)) = grid::place(draft, offer, problem.line) {
                let at = grid::at(sheet, row, sheets::problem_cell(sheet, &problem.what));
                found.push(Refusal { at, why: words::problem(draft, problem) });
            }
        }
        for check in self.found_in_the_way().into_iter().filter(|check| check.refuses) {
            let Some((sheet, row)) = grid::place(draft, offer, check.line) else { continue };
            let cell = match sheet {
                Sheet::Columns => check_cell(&check.what),
                Sheet::Keys(tab) if matches!(check.what, CheckWhat::Orphans { .. }) => grid::cell_of(tab, Part::Target),
                _ => grid::OVER,
            };
            found.push(Refusal { at: grid::at(sheet, row, cell), why: check.words });
        }
        if let Some(plan) = self.plan.as_ref().and_then(|plan| plan.as_ref().ok()) {
            for step in &plan.steps {
                for effect in &step.effects {
                    let (name, cell) = match effect {
                        Effect::WillBeRefused { column, .. } => (column, grid::NAME),
                        Effect::WontConvert { column, .. } => (column, grid::KIND),
                        _ => continue,
                    };
                    let line = draft.columns().iter().find(|c| c.from.as_deref() == Some(name.as_str()));
                    if let Some(at) = line.and_then(|line| column(line.id, cell)) {
                        found.push(Refusal { at, why: words::effect(effect, plan).1 });
                    }
                }
            }
        }
        let context = self.fit_context(cx);
        for line in draft.columns().iter().filter(|line| !line.dropped) {
            // A type the server won't convert the values into.
            if let Some(was) = draft.column_was(line.id)
                && was.type_sql != line.value.type_sql
                && let TypeFit::WontConvert(why) = draft.type_fit(line.id, &line.value.type_sql, &context)
                && let Some(at) = column(line.id, grid::KIND)
            {
                let why = format!("{} can't become {}: {}, so this will be refused.", line.value.name, line.value.type_sql, offers::unfit(&why));
                found.push(Refusal { at, why });
            }
            // A new key from a column of another type.
            let Some(key) = grid::foreign_of(draft, line.id).filter(|key| key.from.is_none()) else { continue };
            let jnana_db::alter::KeyKind::Foreign(to) = &key.value.kind else { continue };
            let Some(kind) = draft.target_type(line.id, &context) else { continue };
            if !kind.eq_ignore_ascii_case(&line.value.type_sql)
                && self.state(DraftLine::Key(key.id)) == LineState::Added
                && let Some(at) = column(line.id, grid::TARGET)
            {
                let label = grid::target_label(draft, &to.schema, &to.table, &to.columns);
                found.push(Refusal { at, why: format!("{label} is {kind}, {} is {}.", line.value.name, line.value.type_sql) });
            }
        }
        // One mark a cell: the first said of it.
        let mut cells: Vec<At> = Vec::new();
        found.retain(|refusal| {
            let new = !cells.contains(&refusal.at);
            cells.push(refusal.at);
            new
        });
        found.sort_by_key(|refusal| (refusal.at.sheet, refusal.at.row, refusal.at.cell));
        found
    }
}
