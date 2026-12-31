//! Running the plan: why it can't run now, the question asked first, the run
//! with each statement's state, Stop, and what is left and said afterwards.
//!
//! Not here: sending it (`server`, `jnana_db::alter`), drawing the bar and
//! the plan (`runs`).

use std::rc::Rc;

use gpui_kit::{App, Context, SharedString, Task};
use jnana_connections::{ConnStatus, ConnectionRegistry};
use jnana_db::{Environment, PRESS_NOT_COUNTED};
use jnana_db::alter::{AlterPlan, ApplyEvent, ApplyOutcome, ApplyReport, Change, Effect, NotStarted, StepState};
use jnana_ui::system::{CommitGuard, Tone};

use super::grid::{self, Sheet};
use super::server::{Pressed, Running, StopRun};
use super::tab::{EditSchemaEvent, EditSchemaTab};
use super::words;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
    /// Nothing heard yet: a query connection of its own is being waited for.
    Queued,
    Connecting,
    Checking,
    Running,
}

pub(super) struct Run {
    pub plan: AlterPlan,
    pub states: Vec<StepState>,
    pub phase: Phase,
    pub stopping: bool,
    /// What the last Cancel was answered, when it stopped nothing.
    pub refused: Option<SharedString>,
    stop: StopRun,
    _task: Task<()>,
}

#[derive(Default)]
pub(super) struct Applying {
    pub run: Option<Run>,
    /// The last run's plan and report, shown until the draft changes.
    pub last: Option<(AlterPlan, ApplyReport)>,
    /// What is said at the bar after a run or instead of one.
    pub said: Option<(Tone, SharedString)>,
    /// `said` is that the outcome isn't known until the table is read: what
    /// it says once it has been, if anything.
    pub once_read: Option<Option<SharedString>>,
    /// What the server said about each statement of the last run.
    pub heard: Vec<(usize, String)>,
    /// What the server made otherwise than asked.
    pub differs: Vec<String>,
    pub guard_open: bool,
    /// Apply was pressed without a session: it runs once there is one.
    waiting: bool,
    /// A test's run on its way.
    pub pretend: bool,
}

impl Applying {
    pub(super) fn is_running(&self) -> bool {
        self.run.is_some() || self.waiting || self.pretend
    }

    pub(super) fn running_plan(&self) -> Option<&AlterPlan> {
        self.run.as_ref().map(|run| &run.plan)
    }

    pub(super) fn is_waiting_for_connection(&self) -> bool {
        self.waiting
    }

    /// The draft moved on.
    pub(super) fn forget(&mut self) {
        self.last = None;
        (self.said, self.once_read) = (None, None);
        self.heard.clear();
        self.differs.clear();
        self.guard_open = false;
    }

    /// The statements that ran and stay, when a run ended part way.
    pub(super) fn left_done(&self) -> bool {
        self.last.as_ref().is_some_and(|(plan, report)| {
            !plan.all_or_nothing && report.outcome != ApplyOutcome::Applied && report.steps.iter().any(|step| matches!(step, StepState::Done { .. }))
        })
    }
}

impl EditSchemaTab {
    pub(super) fn connection_name(&self, cx: &App) -> SharedString {
        ConnectionRegistry::global(cx)
            .read(cx)
            .profile(self.connection)
            .map(|profile| SharedString::from(profile.display_name()))
            .unwrap_or_else(|| "The connection".into())
    }

    pub(super) fn is_production(&self, cx: &App) -> bool {
        ConnectionRegistry::global(cx).read(cx).profile(self.connection).is_some_and(|profile| profile.environment == Some(Environment::Production))
    }

    /// Why this user or connection may not change the table at all.
    pub(super) fn no_right(&self, cx: &App) -> Option<String> {
        let draft = self.draft.as_ref()?;
        let name = if draft.is_new_table() { draft.name() } else { &self.name };
        let connection = self.connection_name(cx);
        if ConnectionRegistry::global(cx).read(cx).profile(self.connection).is_some_and(|profile| profile.read_only) {
            return Some(words::read_only(&connection));
        }
        words::rights(&draft.base().rights, &self.schema, name, draft.is_new_table(), &connection)
    }

    /// Why the statements can't run now, whatever they are.
    pub(super) fn blocked(&self, cx: &App) -> Option<String> {
        let draft = self.draft.as_ref()?;
        let name = if draft.is_new_table() { draft.name() } else { &self.name };
        // A kept or a stale draft is compared with the table before anything.
        // Without a session Apply connects, and does that first.
        if !self.reading.done && self.server.connected(self.connection, cx) {
            return Some(format!("{name} has to be read and compared first."));
        }
        if let Some(why) = self.no_right(cx) {
            return Some(why);
        }
        if !draft.conflicts().is_empty() {
            return Some("Take back or redo the marked changes first.".into());
        }
        // The server would refuse the whole plan.
        let lacks = self.runnable().and_then(|plan| plan.steps.iter().find_map(|step| step.lacks.as_deref()));
        if let Some(privilege) = lacks {
            return Some(format!("You need the {privilege} privilege to change {name}."));
        }
        if self.is_new_table() {
            if self.taken.as_deref() == Some(draft.name()) {
                return Some(format!("{}.{} exists now: it is not created twice.", self.schema, draft.name()));
            }
            // A run that was cut off may have created it.
            if self.unfinished {
                return Some(format!("Checking first whether {name} was created…"));
            }
        }
        None
    }

    /// The plan, when there is one that can be run.
    pub(super) fn runnable(&self) -> Option<&AlterPlan> {
        // What was applied isn't run again while the table is being read.
        self.plan.as_ref().filter(|_| self.applied.is_none())?.as_ref().ok().filter(|plan| !plan.is_empty())
    }

    /// What is asked at the button, when something is.
    pub(super) fn question(&self, cx: &App) -> Option<CommitGuard> {
        let plan = self.runnable()?;
        let production = self.is_production(cx);
        if !plan.deletes_values() && !production {
            return None;
        }
        let changes: Vec<&Change> = plan.steps.iter().flat_map(|step| &step.changes).filter(|change| words::is_the_users(change)).collect();
        let dropped: Vec<&str> = changes
            .iter()
            .filter_map(|change| match change {
                Change::DropColumn { column } => Some(column.as_str()),
                _ => None,
            })
            .collect();
        let table = format!("{}.{}", self.schema, plan.table);
        let others = changes.len() - dropped.len();
        let question = match (dropped.is_empty(), others) {
            (true, n) => format!("Make {} to {table}?", words::counted(n, "change", "changes")),
            (false, 0) => format!("Drop {} from {table}?", dropped.join(", ")),
            (false, n) => format!("Drop {} and make {} to {table}?", dropped.join(", "), words::counted(n, "other change", "other changes")),
        };
        let also = plan.steps.iter().flat_map(|step| &step.effects).find_map(|effect| match effect {
            Effect::DeletesValues { column, rows } => {
                let rows = rows.map(|rows| format!(" in about {} rows", words::number(rows))).unwrap_or_default();
                Some(format!("The values in {column} are deleted{rows}."))
            }
            _ => None,
        });
        Some(CommitGuard {
            question: question.into(),
            strong: production.then(|| format!("On {}, which is Production.", self.connection_name(cx)).into()),
            also: also.map(Into::into),
            open: self.applying.guard_open,
        })
    }

    /// ⌘↵: shows the statements while they are out of sight; in sight, sends
    /// them, asking first where the button would. The question is answered at
    /// its own buttons, never by this key again.
    pub(super) fn press_apply(&mut self, cx: &mut Context<Self>) {
        if !self.keep(cx) {
            return;
        }
        if !self.panel_shown {
            return self.review(cx);
        }
        if self.is_applying() || self.blocked(cx).is_some() || self.runnable().is_none() {
            return;
        }
        if self.question(cx).is_some() {
            if self.applying.guard_open {
                return;
            }
            self.applying.guard_open = true;
            self.check_again(cx);
            return cx.notify();
        }
        self.apply(cx);
    }

    /// Runs the plan, connecting first where there is no session.
    pub(super) fn apply(&mut self, cx: &mut Context<Self>) {
        self.applying.guard_open = false;
        self.check_again(cx);
        if self.is_applying() || self.blocked(cx).is_some() || self.runnable().is_none() {
            return cx.notify();
        }
        if !self.server.connected(self.connection, cx) {
            self.applying.waiting = true;
            self.applying.said = None;
            let connection = self.connection;
            ConnectionRegistry::global(cx).update(cx, |registry, cx| registry.connect(connection, jnana_connections::Asked::ByItself, cx));
            return cx.notify();
        }
        self.start(cx);
    }

    /// The connection Apply waits for couldn't be made: nothing ran.
    pub(super) fn give_up_waiting(&mut self, cx: &mut Context<Self>) {
        if !self.applying.waiting {
            return;
        }
        let said = match ConnectionRegistry::global(cx).read(cx).status(self.connection) {
            ConnStatus::Failed(_) => (Tone::Danger, format!("Couldn’t connect to {}: nothing ran.", self.connection_name(cx))),
            // The user cancelled the connect.
            ConnStatus::Idle => (Tone::Muted, "Connecting was cancelled: nothing ran.".to_string()),
            _ => return,
        };
        self.applying.waiting = false;
        self.applying.said = Some((said.0, said.1.into()));
    }

    /// The table has been read for the Apply that waited for a session.
    /// `changed`: someone else changed it, so the user looks first.
    pub(super) fn run_waiting(&mut self, changed: bool, cx: &mut Context<Self>) {
        if !self.applying.waiting {
            return;
        }
        self.applying.waiting = false;
        self.applying.said = changed.then(|| (Tone::Warning, "The table changed since your draft was made: nothing ran. Look at the changes and apply again.".into()));
        if !changed && self.blocked(cx).is_none() && self.runnable().is_some() {
            self.start(cx);
        }
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        let Some(plan) = self.runnable().cloned() else { return };
        self.cursor.close();
        self.applying.forget();
        cx.emit(EditSchemaEvent::ShowRuns);
        let title = self.full_title();
        let Running { events: mut heard, report, stop } = self.server.apply(self.connection, plan.clone(), cx.entity_id(), title, cx);
        // One task, so that what was sent before the report is heard before it.
        let task = cx.spawn(async move |this, cx| {
            let mut report = report;
            loop {
                tokio::select! {
                    biased;
                    Some(event) = heard.recv() => {
                        if this.update(cx, |this, cx| this.heard_of_run(event, cx)).is_err() {
                            break;
                        }
                    }
                    report = &mut report => {
                        _ = this.update(cx, |this, cx| {
                            while let Ok(event) = heard.try_recv() {
                                this.heard_of_run(event, cx);
                            }
                            this.finish(report, cx);
                        });
                        break;
                    }
                }
            }
        });
        let states = vec![StepState::NotRun; plan.steps.len()];
        self.applying.run = Some(Run { plan, states, phase: Phase::Queued, stopping: false, refused: None, stop, _task: task });
        cx.notify();
    }

    fn heard_of_run(&mut self, event: ApplyEvent, cx: &mut Context<Self>) {
        let Some(run) = &mut self.applying.run else { return };
        match event {
            ApplyEvent::Connecting => run.phase = Phase::Connecting,
            ApplyEvent::Checking => run.phase = Phase::Checking,
            ApplyEvent::Step { index, state } => {
                run.phase = Phase::Running;
                if let Some(held) = run.states.get_mut(index) {
                    *held = state;
                }
            }
            ApplyEvent::Said { index, messages } => self.applying.heard.extend(messages.into_iter().map(|message| (index, message))),
        }
        cx.notify();
    }

    /// Cancels the running statement; on PostgreSQL all is undone.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if self.applying.waiting {
            self.applying.waiting = false;
            self.applying.said = Some((Tone::Muted, "Cancelled before anything ran.".into()));
            cx.emit(EditSchemaEvent::DraftChanged);
            return cx.notify();
        }
        let Some(run) = &mut self.applying.run else { return };
        // A press after an explanation changes nothing until it is known to
        // have counted.
        if run.refused.is_none() {
            run.stopping = true;
        }
        let stop = run.stop.clone();
        let Some(answer) = stop(cx) else {
            // Nothing was sent yet: there is no answer to wait for.
            let steps = vec![StepState::NotRun; run.plan.steps.len()];
            self.finish(ApplyReport { outcome: ApplyOutcome::NotStarted(NotStarted::Stopped), steps, left_over: None }, cx);
            return cx.notify();
        };
        // A Cancel that stopped nothing says so, never "Stopping…" for good.
        cx.spawn(async move |this, cx| {
            let pressed = answer.await;
            _ = this.update(cx, |this, cx| {
                let Some(run) = &mut this.applying.run else { return };
                match pressed {
                    Pressed::Ignored => return,
                    Pressed::Stopping => (run.stopping, run.refused) = (true, None),
                    Pressed::Said(words) => {
                        // A press that didn't count is added to the cost told.
                        let words = match &run.refused {
                            Some(cost) if words.starts_with(PRESS_NOT_COUNTED) && !cost.contains(PRESS_NOT_COUNTED) => format!("{cost} {words}"),
                            _ => words,
                        };
                        (run.stopping, run.refused) = (false, Some(words.into()));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn finish(&mut self, report: ApplyReport, cx: &mut Context<Self>) {
        let Some(run) = self.applying.run.take() else { return };
        let plan = run.plan;
        let done = report.steps.iter().filter(|step| matches!(step, StepState::Done { .. })).count();
        let engine = self.draft.as_ref().map(|draft| words::server_name(draft.base().engine, &draft.base().version)).unwrap_or("The server");
        let left_over = report.left_over.clone();
        let mut read_again = false;
        let mut changed_from = None;
        let said: (Tone, String) = match &report.outcome {
            ApplyOutcome::Applied => {
                let count = words::users_changes(&plan);
                changed_from = Some(self.name.clone());
                self.name = plan.table.clone().into();
                // The sheets stay, locked, until the table is read: then
                // what was made otherwise can be told.
                self.applied = self.draft.clone();
                self.ran = report.done_lines(&plan);
                self.history.clear();
                self.checks.clear();
                self.plan = None;
                self.cursor.close();
                read_again = true;
                (Tone::Muted, format!("Applied {}.", words::counted(count, "change", "changes")))
            }
            ApplyOutcome::NotStarted(why) => match why {
                NotStarted::Changed(now) => {
                    self.took((**now).clone(), cx);
                    (Tone::Warning, "The table changed since your draft was made: nothing ran. Look at the changes and apply again.".into())
                }
                NotStarted::Unread(why) | NotStarted::Refused(why) => (Tone::Danger, format!("Nothing ran. {why}")),
                NotStarted::Stopped => (Tone::Muted, "Cancelled before anything ran.".into()),
            },
            ApplyOutcome::Failed { step, lock_timeout, message } => {
                let lock = lock_timeout.then_some(" It gave up waiting for another session’s lock; apply when it is free.").unwrap_or_default();
                let mut words = if plan.all_or_nothing {
                    format!("Nothing changed: the table is as it was.{lock}")
                } else if done == 0 {
                    format!("Nothing ran: the table is as it was.{lock}")
                } else {
                    format!("{engine} can’t undo what ran: it is done and stays. The rest is still in your draft.{lock}")
                };
                // A statement of the plan says its own words below; the COMMIT
                // and what is sent around them have only this place.
                if step.is_none() {
                    words = format!("{message} {words}");
                }
                (Tone::Warning, words)
            }
            ApplyOutcome::Stopped if plan.all_or_nothing || done == 0 => (Tone::Muted, "Cancelled: nothing changed.".into()),
            ApplyOutcome::Stopped => (Tone::Warning, format!("Cancelled. {engine} can’t undo what ran: it is done and stays. The rest is still in your draft.")),
            ApplyOutcome::Unknown { message } => {
                read_again = true;
                changed_from = Some(self.name.clone());
                let words = format!("{message} What took effect is not known until {} is read again.", self.title());
                (Tone::Warning, words)
            }
        };
        if !plan.all_or_nothing && done > 0 && report.outcome != ApplyOutcome::Applied {
            read_again = true;
            changed_from = Some(self.name.clone());
            let renamed = plan.steps.iter().zip(&report.steps).any(|(step, state)| {
                matches!(state, StepState::Done { .. }) && step.changes.iter().any(|change| matches!(change, Change::RenameTable { .. }))
            });
            if renamed || self.name.is_empty() {
                self.name = plan.table.clone().into();
            }
        }
        let said = match left_over {
            Some(left) => (Tone::Warning, format!("{} {left}", said.1)),
            None => said,
        };
        // What ran is part of the table now, however the server wrote it back.
        if report.outcome != ApplyOutcome::Applied && !plan.all_or_nothing {
            self.ran = report.done_lines(&plan);
        }
        // Without an answer a new table may be there: it is looked for first.
        if matches!(report.outcome, ApplyOutcome::Unknown { .. }) && self.is_new_table() {
            self.unfinished = true;
        }
        self.applying.said = Some((said.0, said.1.into()));
        // Once the table has been read, "not known until it is read" goes;
        // a statement the server may still be running stays said.
        self.applying.once_read = match &report.outcome {
            ApplyOutcome::Unknown { message } => Some(message.contains("may still run").then(|| {
                format!("{} was read again. The statement may still run on the server: check before you apply again.", self.title()).into()
            })),
            _ => None,
        };
        // A rename that may have taken effect: where the old name can't be
        // read, the new one is looked for, or Apply stays off for good.
        let renames = plan.steps.iter().flat_map(|step| &step.changes).any(|change| matches!(change, Change::RenameTable { .. }));
        match &report.outcome {
            ApplyOutcome::Unknown { .. } if renames && *self.name != *plan.table => self.reading.renamed_to = Some(plan.table.clone()),
            ApplyOutcome::Applied => self.reading.renamed_to = None,
            // This run didn't get to read the table either.
            ApplyOutcome::NotStarted(NotStarted::Unread(_)) if self.reading.renamed_to.is_some() => read_again = true,
            _ => {}
        }
        if report.outcome != ApplyOutcome::Applied {
            cx.emit(EditSchemaEvent::ShowRuns);
        }
        self.applying.last = Some((plan, report));
        // A refused statement brings its line forward, on its tab.
        if let (Some(draft), Some(offer)) = (&self.draft, &self.reading.offer)
            && let Some((sheet, row)) = self.refused_lines().into_iter().find_map(|line| grid::place(draft, offer, line))
        {
            if let Sheet::Keys(tab) = sheet {
                self.front = tab;
            }
            let cell = if sheet == Sheet::Columns { grid::NAME } else { grid::OVER };
            self.cursor.at = grid::at(sheet, row, cell);
        }
        if read_again {
            self.reading.done = false;
            self.read(cx);
        }
        if let Some(was) = changed_from {
            cx.emit(EditSchemaEvent::TableChanged { was });
        }
        cx.emit(EditSchemaEvent::DraftChanged);
        cx.notify();
    }
}
