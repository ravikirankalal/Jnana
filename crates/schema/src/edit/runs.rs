//! "What runs": the statements, which are the plan before, the progress while
//! they run and the report afterwards, and under them the button that sends
//! them.
//!
//! Not here: running them (`apply`), the view that holds this (`panel`), the
//! words about changes (`words`), the parts' look (`jnana_ui::system`).

use gpui_kit::{AnyElement, App, Context, IntoElement, ParentElement as _, Styled as _, div};
use gpui_kit::component::v_flex;
use jnana_connections::{ForeignKeys, Known};
use jnana_db::alter::{AlterPlan, AlterStep, ApplyReport, Change, DraftLine, Effect, KeyKind, LineState, StepState};
use jnana_ui::system::{ApplyBar, ChangePlan, MarkKind, PlanStep, Tone};

use super::apply::Phase;
use super::grid::{self, At, Part, Sheet};
use super::tab::{EditSchemaEvent, EditSchemaTab};
use super::words;

/// The name of the statements' side.
pub(super) const TITLE: &str = "What runs";

/// What the statements shown have come to.
struct Shown<'a> {
    plan: &'a AlterPlan,
    states: Option<&'a [StepState]>,
    running: bool,
}

/// The cell a change was made in.
fn made_at(tab: &EditSchemaTab, step: &AlterStep, change: &Change) -> At {
    let (Some(draft), Some(offer)) = (&tab.draft, &tab.reading.offer) else { return grid::at(Sheet::Table, 0, 0) };
    let column = |name: &str| {
        let line = draft.columns().iter().find(|c| c.value.name == name || c.from.as_deref() == Some(name));
        line.and_then(|c| grid::place(draft, offer, DraftLine::Column(c.id)))
    };
    let key = |name: &str| {
        let line = draft.keys().iter().find(|k| k.from.as_deref() == Some(name) || k.value.name == name);
        line.and_then(|k| grid::place(draft, offer, DraftLine::Key(k.id)))
    };
    let at = |found: Option<(Sheet, usize)>, cell| found.map(|(sheet, row)| grid::at(sheet, row, cell));
    let found = match change {
        Change::AddColumn { column: c, .. }
        | Change::DropColumn { column: c }
        | Change::DropDependent { column: c, .. }
        | Change::MoveColumn { column: c, .. } => at(column(c), grid::NAME),
        Change::RenameColumn { to, .. } => at(column(to), grid::NAME),
        Change::ColumnType { column: c, .. } => at(column(c), grid::KIND),
        Change::NotNull { column: c, .. } => at(column(c), grid::NOT_NULL),
        Change::Default { column: c, .. } | Change::Identity { column: c, .. } => at(column(c), grid::DEFAULT),
        Change::ColumnComment { column: c, .. } => at(column(c), grid::COMMENT),
        Change::AddKey { name, .. } | Change::DropKey { name, .. } => at(key(name), grid::OVER),
        Change::RenameKey { to, .. } => key(to).map(|(sheet, row)| {
            let cell = match sheet {
                Sheet::Keys(tab) => grid::cell_of(tab, Part::Name),
                _ => grid::NAME,
            };
            grid::at(sheet, row, cell)
        }),
        Change::TableComment { .. } => Some(grid::at(Sheet::Table, 0, grid::TABLE_COMMENT)),
        Change::CreateTable { .. } | Change::RenameTable { .. } => Some(grid::at(Sheet::Table, 0, grid::TABLE_NAME)),
    };
    // A new key's name is the engine's: its line is the statement's.
    let fallback = step.lines.first().and_then(|line| grid::place(draft, offer, *line));
    found.or_else(|| at(fallback, grid::OVER.min(1))).unwrap_or(grid::at(Sheet::Table, 0, 0))
}

impl EditSchemaTab {
    /// The tables whose foreign keys point to the column.
    fn pointing_at(&self, column: &str, cx: &App) -> Vec<String> {
        let keys = ForeignKeys::global(cx).read(cx);
        let Known::Known(into) = keys.into(self.connection, &self.schema, &self.name) else { return Vec::new() };
        let name: &str = &self.name;
        let mut tables: Vec<String> =
            into.iter().filter(|key| key.to_cols.iter().any(|c| c == column) && key.from.1 != name).map(|key| key.from.1.clone()).collect();
        tables.dedup();
        tables
    }

    /// Whether the column is in the primary key the server has.
    fn was_primary(&self, column: &str) -> bool {
        let Some(draft) = &self.draft else { return false };
        draft.base().keys.iter().any(|key| key.kind == KeyKind::Primary && key.columns.iter().any(|c| c.name == column))
    }

    /// What dropping the column takes with it, beyond its values.
    fn goes_with(&self, column: &str, cx: &App) -> Vec<(Tone, String)> {
        let mut warnings = Vec::new();
        if self.was_primary(column) {
            warnings.push((Tone::Danger, words::PRIMARY_GOES.to_string()));
        }
        // Where the plan already says what will refuse the drop, it has said it.
        let refusal_known = self.plan.as_ref().and_then(|plan| plan.as_ref().ok()).is_some_and(|plan| {
            let mut effects = plan.steps.iter().flat_map(|step| &step.effects);
            effects.any(|effect| matches!(effect, Effect::WillBeRefused { column: c, .. } if c == column))
        });
        let tables = self.pointing_at(column, cx);
        if !tables.is_empty() && !refusal_known {
            warnings.push((Tone::Warning, words::refused_drop(&tables)));
        }
        warnings
    }

    /// The most serious thing to know about a line: what goes with a dropped
    /// column, what it deletes, what a check found, then what its statement
    /// costs when the statement is this line's alone.
    pub(super) fn worst_of(&self, line: DraftLine, cx: &App) -> Option<String> {
        let plan = self.plan.as_ref()?.as_ref().ok();
        let dropped = match (line, &self.draft) {
            (DraftLine::Column(id), Some(draft)) if self.state(line) == LineState::Dropped => draft.column_was(id).map(|was| was.name.clone()),
            _ => None,
        };
        // Nothing is more serious than that it won't happen.
        let server = match (line, &self.draft) {
            (DraftLine::Column(id), Some(draft)) => draft.column_was(id).map(|was| was.name.clone()),
            _ => None,
        };
        let refused = plan.zip(server).and_then(|(plan, column)| {
            let mut effects = plan.steps.iter().flat_map(|step| &step.effects);
            let found = effects.find(|effect| {
                matches!(effect, Effect::WillBeRefused { column: c, .. } | Effect::WontConvert { column: c, .. } if *c == column)
            })?;
            Some(words::effect(found, plan).1)
        });
        if refused.is_some() {
            return refused;
        }
        if let Some(column) = &dropped {
            if let Some((_, words)) = self.goes_with(column, cx).into_iter().next() {
                return Some(words);
            }
            let deletes = plan.and_then(|plan| {
                let effects = plan.steps.iter().flat_map(|step| &step.effects);
                let found = effects.into_iter().find(|effect| matches!(effect, Effect::DeletesValues { column: c, .. } if c == column))?;
                Some(words::effect(found, plan).1)
            });
            if deletes.is_some() {
                return deletes;
            }
        }
        let mut found: Vec<_> = self.found_in_the_way().into_iter().filter(|found| found.line == line).collect();
        // What is refused or lost before what is only worth knowing.
        found.sort_by_key(|found| !found.serious);
        if let Some(found) = found.into_iter().next() {
            return Some(found.words);
        }
        let plan = plan?;
        let own = plan.steps.iter().find(|step| step.lines == [line])?;
        own.effects.first().map(|effect| words::effect(effect, plan).1)
    }

    fn waiting_words(&self) -> String {
        format!("Waiting for another session’s lock on {}. New queries on it wait too.", self.title())
    }

    /// One statement with its words, warnings and state.
    fn plan_step(&self, shown: &Shown, n: usize, step: &AlterStep, cx: &mut Context<Self>) -> PlanStep {
        let Some(draft) = &self.draft else { return PlanStep::new(format!("{};", step.sql)) };
        let mut drawn = PlanStep::new(format!("{};", step.sql));
        for change in &step.changes {
            let (kind, words) = words::change(draft, change);
            drawn = drawn.does(kind, words);
        }
        for effect in &step.effects {
            let (tone, words) = words::effect(effect, shown.plan);
            drawn = drawn.warns(tone, words);
            if let Effect::DeletesValues { column, .. } = effect {
                for (tone, words) in self.goes_with(column, cx) {
                    drawn = drawn.warns(tone, words);
                }
            }
        }
        // What the server said about it, in its words: no failure.
        if shown.states.is_some() {
            for (_, message) in self.applying.heard.iter().filter(|(step, _)| *step == n) {
                drawn = drawn.said(message.clone());
            }
        }
        if step.unbounded_wait {
            let stop = match self.server.cancel_unavailable(self.connection, cx) {
                Some(_) => "",
                None => " Stop it any time.",
            };
            drawn = drawn.warns(Tone::Warning, format!("Waits until other sessions are done with the table.{stop}"));
        }
        if let Some(privilege) = &step.lacks {
            drawn = drawn.warns(Tone::Danger, format!("You need the {privilege} privilege for this."));
        }
        let found: Vec<_> = self.found_in_the_way().into_iter().filter(|found| step.lines.contains(&found.line)).collect();
        let state = shown.states.and_then(|states| states.get(n));
        // A refusal gives the first of these as what it means: said once.
        let meant = usize::from(matches!(state, Some(StepState::Failed { lock_timeout: false, .. })));
        for found in found.iter().skip(meant) {
            let tone = if found.serious { Tone::Warning } else { Tone::Muted };
            drawn = drawn.warns(tone, found.words.clone());
        }
        let filter = found.iter().find_map(|found| found.filter.clone());
        drawn = match state {
            None => drawn,
            Some(StepState::NotRun) => drawn.state(MarkKind::NotRun),
            Some(StepState::Running) => drawn.state(MarkKind::Running),
            Some(StepState::WaitingForLock) => drawn.waits(self.waiting_words()),
            // Run, and still undone by what fails after it.
            Some(StepState::Done { .. }) if shown.running && shown.plan.all_or_nothing => drawn.state(MarkKind::Uncommitted),
            Some(StepState::Done { .. }) => drawn.state(MarkKind::Committed),
            Some(StepState::Stopped) => drawn.state(MarkKind::NotRun),
            Some(StepState::Undone) => drawn.state(MarkKind::RolledBack),
            Some(StepState::Unknown) => {
                drawn.unknown(match self.reading.done {
                    true => format!("It may or may not have run: check {} as it is now.", self.title()),
                    false => format!("It may or may not have run; {} is read again to see.", self.title()),
                })
            }
            Some(StepState::Failed { message, lock_timeout }) => {
                let means = match (lock_timeout, found.first()) {
                    (true, _) => "It gave up waiting for another session’s lock. Nothing is lost: apply when it is free.".to_string(),
                    (false, Some(found)) => found.words.clone(),
                    (false, None) => String::new(),
                };
                drawn.refused(message.clone(), means)
            }
        };
        if let Some(filter) = filter {
            let this = cx.weak_entity();
            drawn = drawn.fix("Show those rows", move |_, _, cx| {
                _ = this.update(cx, |_, cx| cx.emit(EditSchemaEvent::ShowRows { filter: Some(filter.clone()) }))
            });
        }
        drawn
    }

    /// The statements and, under them, the button that sends them.
    pub(super) fn runs_column(&self, cx: &mut Context<Self>) -> AnyElement {
        let draft = self.draft.as_ref();
        let new_table = draft.is_some_and(|draft| draft.is_new_table());
        let current = self.plan.as_ref().and_then(|plan| plan.as_ref().ok());
        let shown = match (&self.applying.run, &self.applying.last) {
            (Some(run), _) => Some(Shown { plan: &run.plan, states: Some(&run.states), running: true }),
            (None, Some((plan, ApplyReport { steps, .. }))) => Some(Shown { plan, states: Some(steps), running: false }),
            (None, None) => current.map(|plan| Shown { plan, states: None, running: false }),
        };
        let places: Vec<Vec<At>> = shown
            .as_ref()
            .map(|shown| shown.plan.steps.iter().map(|step| step.changes.iter().map(|change| made_at(self, step, change)).collect()).collect())
            .unwrap_or_default();
        let selected = self.cursor.at;
        let steps: Vec<PlanStep> = shown
            .as_ref()
            .map(|shown| {
                let steps = shown.plan.steps.iter().enumerate();
                steps
                    .map(|(n, step)| {
                        let drawn = self.plan_step(shown, n, step, cx);
                        // The change made at the selected cell is lit.
                        match places.get(n).and_then(|places| places.iter().position(|at| *at == selected)) {
                            Some(change) => drawn.lit(change, clause(&step.sql, change, step.changes.len())),
                            None => drawn,
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();

        let changes = self.runnable().map_or(0, words::users_changes);
        let action = if new_table {
            "Create table".to_string()
        } else if self.applying.left_done() && changes > 0 {
            format!("Apply the {changes} left")
        } else if changes > 0 {
            format!("Apply {}", words::counted(changes, "change", "changes"))
        } else {
            "Apply".to_string()
        };

        let mut bar = ApplyBar::new("edit-schema-bar", action).foot();
        let loses = shown.as_ref().is_some_and(|shown| shown.plan.deletes_values());
        if loses {
            bar = bar.loses_data();
        }
        let said = self.bar_words(changes, cx);
        // With nothing to send and nothing to say there is no foot.
        let foot = self.is_applying() || changes > 0 || self.changes() > 0 || said.is_some();
        if let Some((tone, words)) = said {
            bar = bar.says(tone, words);
        }
        if self.is_applying() {
            bar = bar.running();
        } else if self.runnable().is_none() {
            let problems = self.plan.as_ref().is_some_and(|plan| plan.is_err());
            // A draft that can't be planned can still be thrown away.
            bar = if problems && self.changes() > 0 { bar.ready(false) } else { bar.nothing_yet() };
        } else {
            bar = bar.ready(self.blocked(cx).is_none());
            if let Some(question) = self.question(cx) {
                bar = bar.guard(question);
            }
        }
        let (on_guard, on_apply, on_stop) = (cx.weak_entity(), cx.weak_entity(), cx.weak_entity());
        bar = bar
            .on_guard(move |open, _, cx| {
                _ = on_guard.update(cx, |this, cx| {
                    if open {
                        this.keep(cx);
                    }
                    this.applying.guard_open = open;
                    cx.notify();
                })
            })
            .on_apply(move |_, _, cx| {
                _ = on_apply.update(cx, |this, cx| {
                    if this.keep(cx) {
                        this.apply(cx);
                    }
                })
            })
            .on_stop(move |_, _, cx| _ = on_stop.update(cx, |this, cx| this.stop(cx)));

        // A draft the user touched says what is still missing.
        let missing = match (&self.plan, draft) {
            (Some(Err(problems)), Some(draft)) if self.changes() > 0 => {
                let found = problems.iter().find(|problem| self.cursor.pending != Some(problem.line));
                found.map(|problem| words::problem(draft, problem))
            }
            _ => None,
        };
        let nothing = missing.unwrap_or_else(|| {
            let words = match new_table {
                true => "The CREATE TABLE is written here as soon as the table has a name.",
                false => "Change a cell, and the SQL that does it is written here. It runs only when you apply it.",
            };
            words.to_string()
        });
        let mut plan = ChangePlan::new("edit-schema-plan", steps).nothing("Nothing to run", nothing);
        if let Some(shown) = &shown
            && !shown.plan.is_empty()
        {
            let around = |statements: &[String]| statements.iter().map(|sql| format!("{sql};")).collect::<Vec<_>>().join("\n");
            plan = plan.within(around(&shown.plan.before), around(&shown.plan.after));
            if let Some(words) = folded(shown.plan) {
                plan = plan.folded(words);
            }
        }
        let go = cx.weak_entity();
        let plan = plan.on_go(move |step, change, window, cx| {
            if let Some(at) = places.get(step).and_then(|places| places.get(change)).copied() {
                _ = go.update(cx, |this, cx| this.go(at, window, cx));
            }
        });
        v_flex()
            .size_full()
            .child(div().flex_1().min_h_0().child(plan))
            .children(foot.then_some(bar))
            .into_any_element()
    }

    /// The line under the bar's buttons: how far a run is, what it ended in,
    /// why it can't run, or what a failure would leave behind.
    fn bar_words(&self, changes: usize, cx: &App) -> Option<(Tone, String)> {
        if let Some(run) = &self.applying.run {
            let waiting = run.states.iter().any(|state| *state == StepState::WaitingForLock);
            let words = match run.phase {
                _ if run.stopping => return Some((Tone::Muted, "Stopping…".to_string())),
                _ if waiting => self.waiting_words(),
                Phase::Queued => format!("Waiting for a free connection to {}…", self.connection_name(cx)),
                Phase::Connecting => format!("Connecting to {} first…", self.connection_name(cx)),
                Phase::Checking => format!("Reading {} again…", self.title()),
                Phase::Running => {
                    let at = run.states.iter().position(|state| matches!(state, StepState::Running)).map_or(run.states.len(), |at| at + 1);
                    format!("Running {at} of {}…", run.states.len())
                }
            };
            if let Some(refused) = &run.refused {
                return Some((Tone::Warning, format!("{words} {refused}")));
            }
            // Said from the start of the run, not only once Cancel is pressed.
            if let Some((title, lines)) = self.server.cancel_unavailable(self.connection, cx) {
                return Some((Tone::Warning, format!("{words} {title}. {}", lines.join(" "))));
            }
            return Some((if waiting { Tone::Warning } else { Tone::Muted }, words));
        }
        if self.applying.is_waiting_for_connection() {
            let words = match self.server.connected(self.connection, cx) {
                true => format!("Reading {} before applying…", self.title()),
                false => format!("Connecting to {} first…", self.connection_name(cx)),
            };
            return Some((Tone::Muted, words));
        }
        if let Some((tone, words)) = &self.applying.said {
            return Some((*tone, words.to_string()));
        }
        // Said on opening, before the work.
        if let Some(why) = self.no_right(cx) {
            return Some((Tone::Warning, format!("{why} You can draft and copy the SQL.")));
        }
        if let Some(why) = self.blocked(cx)
            && (changes > 0 || self.changes() > 0)
        {
            return Some((Tone::Warning, why));
        }
        let draft = self.draft.as_ref()?;
        // What stops a plan is said where its statements would stand.
        let plan = self.runnable()?;
        if !self.server.connected(self.connection, cx) {
            return Some((Tone::Muted, "Not connected: Apply connects first.".into()));
        }
        words::before_running(plan.engine, &draft.base().version, plan.all_or_nothing, plan.steps.len()).map(|words| (Tone::Muted, words))
    }
}

/// What goes around the statements, named on one line: "BEGIN, 10 s lock
/// limit, COMMIT". `None` when nothing does.
fn folded(plan: &AlterPlan) -> Option<String> {
    let mut words: Vec<String> = Vec::new();
    for sql in plan.before.iter().chain(&plan.after) {
        let word = if sql.to_lowercase().contains("lock") && sql.to_lowercase().contains("timeout") {
            "10 s lock limit".to_string()
        } else {
            sql.split_whitespace().next().unwrap_or_default().to_uppercase()
        };
        if !words.contains(&word) {
            words.push(word);
        }
    }
    (!words.is_empty()).then(|| words.join(", "))
}

/// The bytes of `sql` (with its semicolon) that say change `n` of `of`: its
/// line where the statement has one a change, else all of it.
fn clause(sql: &str, n: usize, of: usize) -> std::ops::Range<usize> {
    let lines: Vec<&str> = sql.split('\n').collect();
    if of > 1 && lines.len() == of + 1 {
        let start: usize = lines.iter().take(n + 1).map(|line| line.len() + 1).sum();
        if let Some(line) = lines.get(n + 1) {
            return start..start + line.len();
        }
    }
    0..sql.len()
}
