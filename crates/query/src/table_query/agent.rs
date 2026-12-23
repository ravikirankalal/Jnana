//! An agent in a table tab (phase 9c, board "The agent in a table tab"): it
//! uses the tab's own filter, sort and limit, marks rows with a note, and
//! changes rows in the tab's transaction like the user, marked as its own
//! (docs/PHASE32.md section 8): the write card over the grid, a line per call
//! with its reason, and ending a transaction that holds only its changes.
//!
//! Not here: the tools, their answers and the permission rules (the app's
//! `agents::table_tools`), sending the statements (`edit_driver`), the card's
//! content (`table_card`).

mod table_card;

use std::collections::BTreeMap;
use std::rc::Rc;

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, FontWeight, InteractiveElement as _, IntoElement as _, KeyDownEvent, ParentElement as _, Styled as _, Window, div,
    rems,
};
use jnana_db::AgentNote;
use jnana_db::sql::{Filter, FilterOp};
use jnana_ui::system::{AgentLine, EntryKind, LineWho, MarkKind, WriteAnswer};
use jnana_ui::{CardAllow, CardKeys};

pub use table_card::{AgentCard, CardRow};

use super::ResultsControls;
use super::journal::{Action, ActionState, Author, Change, StopCause, Target};
use crate::grid::Fetch;

/// Calls shown over the grid, at most; earlier ones are counted.
const LINES: usize = 3;

/// The agent's side of the grid's edits.
#[derive(Default)]
pub(super) struct AgentWork {
    /// The card waiting for the user, or just answered.
    card: Option<Asking>,
    /// Cards asked so far: each has its own number.
    asked: u64,
    /// The agent that asked for the COMMIT or ROLLBACK about to be sent.
    pub(super) ender: Option<AgentNote>,
    /// When each agent's action was made, for its line.
    times: BTreeMap<u32, String>,
}

struct Asking {
    id: u64,
    /// The call's [`AgentTicket`], while it lives.
    alive: std::rc::Weak<()>,
    card: AgentCard,
    keys: CardKeys,
    answer: Option<WriteAnswer>,
}

/// One cell an agent sets: a view row (0-based, as `agent_rows` numbers
/// them), a column and its value (`None` is NULL).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentCell {
    pub row: usize,
    pub column: String,
    pub value: Option<String>,
}

/// A cell of a checked edit.
#[derive(Debug, Clone)]
pub struct PlannedCell {
    data_row: usize,
    col: usize,
    pub row: usize,
    pub column: String,
    pub key: Vec<(String, Option<String>)>,
    pub before: Option<String>,
    pub value: Option<String>,
}

/// Why an edit can't be made: nothing of it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentEditRefusal {
    pub message: String,
    /// The user's own values stand in the way.
    pub users: bool,
}

/// Where one of the agent's actions, or its COMMIT or ROLLBACK, stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentOutcome {
    /// Waiting or at the server.
    Sending,
    /// Run in the open transaction (an action), or landed (an end).
    Done,
    /// Not run, or the transaction is gone: why ("refused", "deadlock",
    /// "stopped", "commit_unknown"…) and the server's words.
    Failed { why: &'static str, words: String, refused: Option<String> },
    /// The user ended or gave up the change before Jnana could say.
    Gone,
}

fn why(cause: StopCause) -> &'static str {
    match cause {
        StopCause::Refused => "refused",
        StopCause::Deadlock => "deadlock",
        StopCause::LockTimeout => "lock_timeout",
        StopCause::ConnectionLost => "disconnected",
        StopCause::Idle => "idle",
        StopCause::Ended => "ended",
        StopCause::NotSent => "not_sent",
        StopCause::Stopped => "stopped",
        StopCause::CommitRefused => "commit_refused",
        StopCause::CommitUnknown => "commit_unknown",
    }
}

fn named(agent: &AgentNote) -> &str {
    agent.agent_name.as_deref().unwrap_or(&agent.name)
}

/// The session that owns `action`; `None`: the user's.
fn owner(action: &Action) -> Option<&str> {
    action.by.as_ref().map(|a| a.session.as_str())
}

/// A call's claim on the card it put up; dropped with the call.
pub struct AgentTicket {
    id: u64,
    alive: Rc<()>,
}

/// Why a checked edit wasn't made after all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentRunRefused {
    /// The user's changes are there: it waits.
    Wait,
    Cannot(String),
}

/// One filter, as an agent gives it.
#[derive(Debug, Clone)]
pub struct AgentFilter {
    pub column: String,
    pub op: FilterOp,
    pub value: String,
    pub value2: String,
}

/// The rows a table tab shows, for an agent.
#[derive(Debug, Clone)]
pub struct TableRows {
    pub columns: Vec<String>,
    /// Each column's type, as the server names it.
    pub types: Vec<String>,
    /// The primary key's columns (empty until the edit check has read
    /// them, and for a table without one).
    pub keys: Vec<String>,
    /// Per column: NOT NULL (all false until the edit check has read them).
    pub not_null: Vec<bool>,
    /// View rows, in the order shown, with typed values applied; `None` is
    /// NULL.
    pub rows: Vec<Vec<Option<String>>>,
    /// Per row in `rows`: it has uncommitted changes.
    pub pending: Vec<bool>,
    /// Rows shown in all (more than `rows` when cut).
    pub shown: usize,
    /// The server had more than the limit fetched.
    pub truncated: bool,
    /// Rows are still arriving: these are the ones that have.
    pub still_loading: bool,
    /// The load was stopped part-way: these are only the rows that had come.
    pub stopped_early: bool,
    /// What the empty state says when no rows show.
    pub empty: Option<String>,
}

/// Where an uncommitted change stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingState {
    /// Run in the open transaction, not committed.
    Ran,
    /// On its way to the server.
    Running,
    /// Typed and kept, in no transaction.
    NotRun,
}

/// One uncommitted change, for an agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingChange {
    /// "update", "delete" or "insert".
    pub kind: &'static str,
    /// The view row (0-based, as `agent_rows` numbers them); `None` for a
    /// row the local filter hides, or a new one.
    pub row: Option<usize>,
    /// The row's key as committed; empty for a new row.
    pub key: Vec<(String, Option<String>)>,
    pub column: Option<String>,
    /// The value committed (`None` is NULL).
    pub old: Option<String>,
    /// The value the transaction holds, or would (`None` is NULL).
    pub new: Option<String>,
    pub state: PendingState,
    /// The agent whose change it is, by name, for showing; `None`: the
    /// user's.
    pub by: Option<String>,
    /// The agent's session, which is what owns it.
    pub session: Option<String>,
}

/// What the grid holds after edits that the table query would not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AfterSave {
    /// The line under the rows, when something is not as the query would
    /// show it.
    pub message: Option<String>,
    pub no_longer_match: Vec<usize>,
    pub may_be_out_of_order: Vec<usize>,
    pub not_found: Vec<usize>,
    pub shows_typed: Vec<usize>,
    pub cannot_edit: Vec<usize>,
}

impl AfterSave {
    /// Whether the rows on show are not what the table query would return.
    pub fn differs(&self) -> bool {
        self.message.is_some()
    }
}

/// The refusal of NULL in a NOT NULL column: "email is NOT NULL".
pub fn not_null_error(column: &str) -> String {
    format!("{column} is NOT NULL")
}

/// A filter operator from a word ("=", "contains", "is_null"…).
pub fn filter_op(word: &str) -> Option<FilterOp> {
    Some(match word.trim().to_lowercase().replace([' ', '-'], "_").as_str() {
        "=" | "==" | "eq" => FilterOp::Eq,
        "!=" | "<>" | "ne" => FilterOp::Ne,
        ">" | "gt" => FilterOp::Gt,
        "<" | "lt" => FilterOp::Lt,
        ">=" | "ge" => FilterOp::Ge,
        "<=" | "le" => FilterOp::Le,
        "between" => FilterOp::Between,
        "contains" => FilterOp::Contains,
        "not_contains" => FilterOp::NotContains,
        "starts_with" => FilterOp::StartsWith,
        "ends_with" => FilterOp::EndsWith,
        "is_true" => FilterOp::IsTrue,
        "is_false" => FilterOp::IsFalse,
        "is_null" => FilterOp::IsNull,
        "is_not_null" => FilterOp::IsNotNull,
        _ => return None,
    })
}

impl ResultsControls {
    /// Sets the table query (filters, sorts, limit) and runs it, as the
    /// filter popover and the header's sort do. `None` keeps that part.
    pub fn agent_query(
        &mut self,
        filters: Option<(Vec<AgentFilter>, bool)>,
        sorts: Option<Vec<(String, bool)>>,
        limit: Option<Option<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.table.is_none() {
            return Err("not a table tab".into());
        }
        // Running the query again replaces the grid and with it the changes
        // on show: never behind the user's back.
        let pending = self.pending_changes();
        if pending > 0 {
            return Err(format!(
                "{} uncommitted {} in the grid; ask the user to Commit or Roll back first",
                pending,
                if pending == 1 { "change" } else { "changes" }
            ));
        }
        let types: Vec<(String, String)> = self
            .grid()
            .map(|g| g.read(cx).delegate().columns().iter().map(|c| (c.name.clone(), c.type_name.clone())).collect())
            .unwrap_or_default();
        let type_of = |c: &str| types.iter().find(|(n, _)| n.eq_ignore_ascii_case(c)).map(|(_, t)| t.clone());
        if let Some((filters, any)) = filters {
            let mut built = Vec::new();
            for f in filters {
                let ty = type_of(&f.column).ok_or_else(|| format!("no column {} in the table", f.column))?;
                let mut filter = Filter::new(f.column, ty, f.op, f.value);
                filter.value2 = f.value2;
                built.push(filter);
            }
            self.query.filters = built;
            self.query.any = any;
        }
        if let Some(sorts) = sorts {
            if let Some((bad, _)) = sorts.iter().find(|(c, _)| type_of(c).is_none()) {
                return Err(format!("no column {bad} in the table"));
            }
            self.query.sorts = sorts;
        }
        if let Some(limit) = limit {
            self.query.limit = limit;
        }
        self.agent_note = None;
        self.agent_set = Some(self.query.clone());
        self.query_changed(window, cx);
        Ok(())
    }

    /// Whether the bar's pills are the agent's (17l): it set the table
    /// query and the user hasn't changed it since.
    pub fn agent_pills(&self) -> bool {
        self.agent_set.as_ref().is_some_and(|q| *q == self.query && q.is_refined())
    }

    /// Whether the grid shows the table query's rows (not the user's own
    /// statement's), so the agent can filter and mark them.
    pub fn agent_ready(&self) -> bool {
        self.shown.as_ref().is_some_and(|s| s.from_table && s.table.upgrade().is_some())
    }

    /// Shows the table's rows again (⌘0).
    pub fn agent_show_table(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_table(window, cx);
    }

    /// Whether the check that the table can be edited is still running.
    pub fn agent_edit_check_pending(&self) -> bool {
        matches!(self.meta, super::TableMeta::Unknown | super::TableMeta::Loading)
    }

    /// The rows on show, at most `max`.
    pub fn agent_rows(&self, max: usize, cx: &App) -> Option<TableRows> {
        let grid = self.grid()?;
        let g = grid.read(cx).delegate();
        let columns: Vec<String> = g.columns().iter().map(|c| c.name.clone()).collect();
        let types: Vec<String> = g.columns().iter().map(|c| c.type_name.clone()).collect();
        let (keys, not_null_names) = match &self.meta {
            super::TableMeta::Ready { keys, not_null, .. } => (keys.clone(), not_null.clone()),
            _ => (Vec::new(), Vec::new()),
        };
        let not_null = columns.iter().map(|c| not_null_names.iter().any(|n| n.eq_ignore_ascii_case(c))).collect();
        let shown = g.row_count();
        let n = shown.min(max);
        let rows = (0..n).map(|r| (0..columns.len()).map(|c| g.shown_value(r, c)).collect()).collect();
        let pending = (0..n).map(|r| g.data_row(r).is_some_and(|d| (0..columns.len()).any(|c| g.mark(d, c).is_some()))).collect();
        let empty = (shown == 0).then(|| g.empty_text().title);
        // Live QA (12 Dec): a table tab showing 100 of 250 rows said
        // truncated: false. The grid's flag is only the row cap; the limit
        // leaving more to page through is the paging line's.
        let still_loading = g.fetch() == Fetch::Arriving || self.is_paging();
        let stopped_early = g.fetch() == Fetch::Stopped;
        // What the tab knows of the server, not the limit's size: after Load
        // all nothing is left.
        let truncated = g.truncated() || still_loading || self.shown.as_ref().is_some_and(|s| s.has_more);
        Some(TableRows { columns, types, keys, not_null, rows, pending, shown, truncated, still_loading, stopped_early, empty })
    }

    /// Every uncommitted change in the grid, cell by cell.
    pub fn agent_pending_changes(&self, cx: &App) -> Vec<PendingChange> {
        let Some(grid) = self.edits.grid.as_ref() else { return Vec::new() };
        let g = grid.read(cx).delegate();
        let key = |row: usize| -> Vec<(String, Option<String>)> {
            g.key_columns().iter().map(|&k| (g.column_name(k).unwrap_or_default().to_string(), g.committed_value(row, k))).collect()
        };
        // The last change of a cell is the one that stands.
        let mut out: BTreeMap<(Target, Option<usize>), PendingChange> = BTreeMap::new();
        for action in self.edits.journal.actions() {
            let state = match action.state {
                ActionState::Ran => PendingState::Ran,
                ActionState::Running | ActionState::Waiting => PendingState::Running,
                _ => PendingState::NotRun,
            };
            let by = action.by.as_ref().map(|a| named(&a.note).to_string());
            let session = action.by.as_ref().map(|a| a.session.clone());
            for change in &action.changes {
                let (at, change) = match change {
                    Change::Cell { row: at @ Target::Fetched(row), column, .. } => (
                        (*at, Some(*column)),
                        PendingChange {
                            kind: "update",
                            row: g.view_row(*row),
                            key: key(*row),
                            column: g.column_name(*column).map(str::to_string),
                            old: g.committed_value(*row, *column),
                            new: g.current_value(*row, *column),
                            state,
                            by: by.clone(),
                            session: session.clone(),
                        },
                    ),
                    Change::Delete { row: at @ Target::Fetched(row) } => {
                        ((*at, None), PendingChange { kind: "delete", row: g.view_row(*row), key: key(*row), column: None, old: None, new: None, state, by: by.clone(), session: session.clone() })
                    }
                    Change::Insert { new_id } => {
                        ((Target::New(*new_id), None), PendingChange { kind: "insert", row: None, key: Vec::new(), column: None, old: None, new: None, state, by: by.clone(), session: session.clone() })
                    }
                    // A new row's cells and delete are its insert's.
                    _ => continue,
                };
                out.insert(at, change);
            }
        }
        out.into_values().collect()
    }

    /// Checks an edit of cells by the agent `session`: all of them can be
    /// made, or none is.
    pub fn agent_plan_edit(&self, cells: &[AgentCell], session: &str, cx: &App) -> Result<Vec<PlannedCell>, AgentEditRefusal> {
        let refused = |message: String| AgentEditRefusal { message, users: false };
        let users = |message: String| AgentEditRefusal { message, users: true };
        if self.edit_availability(cx) != super::EditAvailability::Enabled {
            return Err(refused("this table's rows can't be edited (it needs a primary key, and a table rather than a view)".into()));
        }
        let grid = self.grid().ok_or_else(|| refused("the tab shows no rows yet".into()))?;
        let g = grid.read(cx).delegate();
        if g.is_typing() {
            return Err(users("the user is typing in this table".into()));
        }
        if self.edits.journal.stop().is_some() {
            return Err(users("changes are kept and not run in this tab; the user runs or forgets them first".into()));
        }
        let keys = self.key_columns(cx).ok_or_else(|| refused("this table has no primary key".into()))?;
        let theirs = self.agent_pending_changes(cx);
        cells
            .iter()
            .map(|cell| {
                let col = g
                    .columns()
                    .iter()
                    .position(|c| c.name.eq_ignore_ascii_case(&cell.column))
                    .ok_or_else(|| refused(format!("no column {} in the table", cell.column)))?;
                let column = g.columns()[col].name.clone();
                let data_row = g.data_row(cell.row).ok_or_else(|| refused(format!("row {} is past the rows shown (rows are 0-based)", cell.row)))?;
                if cell.value.is_none() && self.is_not_null(&column) {
                    return Err(refused(not_null_error(&column)));
                }
                if theirs.iter().any(|p| p.row == Some(cell.row) && p.session.as_deref() != Some(session) && (p.kind != "update" || p.column.as_deref() == Some(column.as_str()))) {
                    return Err(users(format!("row {}, {column} holds a change that isn't yours", cell.row)));
                }
                Ok(PlannedCell {
                    data_row,
                    col,
                    row: cell.row,
                    key: keys.iter().map(|&k| (g.columns()[k].name.clone(), g.committed_value(data_row, k).or_else(|| g.current_value(data_row, k)))).collect(),
                    before: g.current_value(data_row, col),
                    value: cell.value.clone(),
                    column,
                })
            })
            .collect()
    }

    /// Whether edit mode is on.
    pub fn agent_editing(&self) -> bool {
        self.editing
    }

    /// Why changes are kept and not run, when they are.
    pub fn agent_stop_cause(&self) -> Option<&'static str> {
        self.edits.journal.stop().map(|s| why(s.cause))
    }

    /// Whether uncommitted changes that are not `session`'s hold the tab's
    /// transaction, one still being typed included (kept, unrun values hold
    /// no transaction).
    pub fn agent_must_wait(&self, session: &str) -> bool {
        self.edits.journal.actions().iter().any(|a| !matches!(a.state, ActionState::NotRun | ActionState::Failed) && owner(a) != Some(session))
    }

    /// What the card for `cells` shows.
    pub fn agent_card_rows(&self, cells: &[PlannedCell], cx: &App) -> (Vec<String>, Vec<usize>, Vec<CardRow>) {
        let Some(grid) = self.grid() else { return Default::default() };
        let g = grid.read(cx).delegate();
        let columns: Vec<String> = g.columns().iter().map(|c| c.name.clone()).collect();
        let mut rows: BTreeMap<usize, CardRow> = BTreeMap::new();
        for cell in cells {
            rows.entry(cell.row)
                .or_insert_with(|| CardRow {
                    kind: jnana_ui::system::DiffKind::Edit,
                    values: (0..columns.len()).map(|c| g.current_value(cell.data_row, c)).collect(),
                    set: BTreeMap::new(),
                })
                .set
                .insert(cell.col, cell.value.clone());
        }
        (columns, self.key_columns(cx).unwrap_or_default(), rows.into_values().collect())
    }

    /// Whether `session`'s write must wait for the user: their changes (or
    /// another agent's) are uncommitted, or they are typing in the grid.
    pub fn agent_blocked(&self, session: &str, cx: &App) -> bool {
        self.agent_must_wait(session) || self.agent_user_typing(cx)
    }

    /// Runs a checked edit as one action of `session`'s: edit mode comes on,
    /// the values show at once and the statements go. `Ok(None)` when every
    /// value is already what the cell holds. Checked and made in one update,
    /// so the user can't come between: [`AgentRunRefused::Wait`] when their
    /// changes are there, nothing of the call made.
    pub fn agent_run_edit(
        &mut self,
        cells: &[PlannedCell],
        by: AgentNote,
        session: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<u32>, AgentRunRefused> {
        if !self.editing {
            self.toggle_edit(window, cx);
        }
        let cannot = || AgentRunRefused::Cannot("edit mode can't be turned on in this tab".into());
        if !self.editing {
            return Err(cannot());
        }
        // What the user typed and nobody has taken yet is theirs first.
        self.take_typed(cx);
        if self.agent_blocked(session, cx) {
            return Err(AgentRunRefused::Wait);
        }
        let grid = self.grid().ok_or_else(cannot)?;
        if self.edits.journal.is_empty() {
            self.edits.grid = Some(grid.clone());
        }
        let changes = grid.update(cx, |t, cx| {
            let g = t.delegate_mut();
            let mut changes = Vec::new();
            for cell in cells {
                let was = g.committed_value(cell.data_row, cell.col);
                let Some(view) = g.view_row(cell.data_row) else { continue };
                if g.set_cell_value(view, cell.col, cell.value.clone()) {
                    changes.push(Change::Cell { row: Target::Fetched(cell.data_row), column: cell.col, value: cell.value.clone(), was });
                }
            }
            // The journal is told here, with whose they are.
            _ = g.take_typed();
            cx.notify();
            changes
        });
        let author = Author { note: by, session: session.to_string() };
        let Some(id) = self.edits.journal.push_by(changes, false, Some(author)) else { return Ok(None) };
        self.edits.agent.times.insert(id, chrono::Local::now().format("%H:%M:%S").to_string());
        self.drive(cx);
        cx.notify();
        Ok(Some(id))
    }

    /// Where action `id` stands.
    pub fn agent_outcome(&self, id: u32) -> AgentOutcome {
        if let Some(stop) = self.edits.journal.dropped(id) {
            return AgentOutcome::Failed { why: why(stop.cause), words: stop.words.clone(), refused: self.edits.refused.clone() };
        }
        match self.edits.journal.actions().iter().find(|a| a.id == id).map(|a| a.state) {
            None => AgentOutcome::Gone,
            Some(ActionState::Ran) => AgentOutcome::Done,
            Some(ActionState::NotRun | ActionState::Failed) => self.agent_failure(),
            Some(_) => AgentOutcome::Sending,
        }
    }

    fn agent_failure(&self) -> AgentOutcome {
        match self.edits.journal.stop() {
            Some(stop) => AgentOutcome::Failed { why: why(stop.cause), words: stop.words.clone(), refused: self.edits.refused.clone() },
            None => AgentOutcome::Gone,
        }
    }

    /// The value the cell of `cell` holds now: the server's once it ran.
    pub fn agent_value(&self, cell: &PlannedCell, cx: &App) -> Option<String> {
        self.grid()?.read(cx).delegate().current_value(cell.data_row, cell.col)
    }

    /// After a failure was told to the agent: its kept values are dropped,
    /// so they hold nobody (the user's own stay).
    pub fn agent_drop_failed(&mut self, session: &str, cx: &mut Context<Self>) {
        let ids: Vec<u32> = self
            .edits
            .journal
            .actions()
            .iter()
            .filter(|a| matches!(a.state, ActionState::NotRun | ActionState::Failed) && owner(a) == Some(session))
            .map(|a| a.id)
            .collect();
        for id in ids {
            self.edits.journal.drop_unrun(id);
        }
        self.drive(cx);
        cx.notify();
    }

    /// Whether every uncommitted change in the tab is `session`'s.
    pub fn agent_owns_all(&self, session: &str) -> bool {
        !self.edits.journal.is_empty() && self.edits.journal.actions().iter().all(|a| owner(a) == Some(session))
    }

    /// Commits (or rolls back) the transaction of `session`'s own changes;
    /// false when there is nothing of only its own to end, or a change of it
    /// has not run.
    pub fn agent_end(&mut self, commit: bool, by: AgentNote, session: &str, cx: &mut Context<Self>) -> bool {
        // The user's left-over typing is theirs, and takes this from the
        // agent.
        self.take_typed(cx);
        if !self.agent_owns_all(session) {
            return false;
        }
        self.edits.agent.ender = Some(by);
        if !self.edits.journal.ask_end_by(commit, session) {
            self.edits.agent.ender = None;
            return false;
        }
        self.drive(cx);
        cx.notify();
        true
    }

    /// Where the COMMIT or ROLLBACK asked with [`Self::agent_end`] stands.
    pub fn agent_end_outcome(&self, session: &str) -> AgentOutcome {
        if let Some(stop) = self.edits.journal.end_failed() {
            return AgentOutcome::Failed { why: why(stop.cause), words: stop.words.clone(), refused: None };
        }
        if !self.edits.journal.actions().iter().any(|a| owner(a) == Some(session)) {
            return AgentOutcome::Done;
        }
        if self.edits.journal.stop().is_some() {
            return self.agent_failure();
        }
        AgentOutcome::Sending
    }

    /// The agent's Stop for its action: taken back before it is sent, or the
    /// whole transaction rolled back when it holds only the agent's changes.
    /// False when it runs beside the user's changes, which Stop would cost.
    pub fn agent_stop_action(&mut self, id: u32, session: &str, cx: &mut Context<Self>) -> bool {
        if self.agent_owns_all(session) {
            self.roll_back_edits(cx);
            return true;
        }
        let dropped = self.edits.journal.drop_unrun(id);
        self.drive(cx);
        cx.notify();
        dropped
    }

    /// Puts the card over the grid, unless another call's card is there:
    /// then whose it is, and the caller waits in line. The card is this
    /// call's alone: only its ticket takes the answer. A card whose call is
    /// gone (its ticket dropped) makes way.
    pub fn agent_ask(&mut self, card: AgentCard, cx: &mut Context<Self>) -> Result<AgentTicket, String> {
        if let Some(waiting) = self.edits.agent.card.as_ref().filter(|a| a.alive.strong_count() > 0) {
            return Err(waiting.card.agent.clone());
        }
        self.edits.agent.asked += 1;
        let ticket = AgentTicket { id: self.edits.agent.asked, alive: Rc::default() };
        self.edits.agent.card = Some(Asking { id: ticket.id, alive: Rc::downgrade(&ticket.alive), card, keys: CardKeys::new(cx), answer: None });
        cx.notify();
        Ok(ticket)
    }

    /// Whether a card waits.
    pub fn agent_asking(&self) -> bool {
        self.edits.agent.card.as_ref().is_some_and(|a| a.answer.is_none())
    }

    /// The user's answer to `ticket`'s card, once; the card goes with it.
    pub fn agent_take_answer(&mut self, ticket: &AgentTicket, cx: &mut Context<Self>) -> Option<WriteAnswer> {
        let answer = self.edits.agent.card.as_ref().filter(|a| a.id == ticket.id)?.answer?;
        self.edits.agent.card = None;
        cx.notify();
        Some(answer)
    }

    /// Takes `ticket`'s card back: nothing of it runs.
    pub fn agent_withdraw(&mut self, ticket: &AgentTicket, cx: &mut Context<Self>) {
        if self.edits.agent.card.as_ref().is_some_and(|a| a.id == ticket.id) {
            self.edits.agent.card = None;
            cx.notify();
        }
    }

    /// The user's answer to card `id`. Allow is off while the tab holds
    /// changes of theirs.
    pub fn agent_answer(&mut self, id: u64, answer: WriteAnswer, cx: &mut Context<Self>) {
        let blocked = self.users_changes();
        if let Some(asking) = self.edits.agent.card.as_mut().filter(|a| a.id == id)
            && (answer == WriteAnswer::Deny || !blocked)
        {
            asking.answer = Some(answer);
            cx.notify();
        }
    }

    fn users_changes(&self) -> bool {
        self.edits.journal.actions().iter().any(|a| a.by.is_none())
    }

    /// What the grid holds after edits that the table query would not
    /// (`None` when nothing differs).
    pub fn agent_after_save(&self, cx: &App) -> Option<AfterSave> {
        let grid = self.grid()?;
        let g = grid.read(cx).delegate();
        let [no_longer_match, may_be_out_of_order, not_found, shows_typed, cannot_edit] = g.saved_row_lists();
        let after = AfterSave { message: self.saved_words(cx), no_longer_match, may_be_out_of_order, not_found, shows_typed, cannot_edit };
        (after != AfterSave::default()).then_some(after)
    }

    /// Whether the user is typing in one of the grid's cells now.
    pub fn agent_user_typing(&self, cx: &App) -> bool {
        self.grid().is_some_and(|g| g.read(cx).delegate().is_typing())
    }

    /// The agent `old` was renamed `new`: its note under the grid says so.
    pub fn rename_agent_note(&mut self, old: &str, new: &str, cx: &mut Context<Self>) {
        if let Some((by, _)) = self.agent_note.as_mut().filter(|(by, _)| by == old) {
            *by = new.to_string();
            cx.notify();
        }
    }

    /// Marks shown rows (0-based) and puts a note under the grid; empty
    /// rows and no note clear them.
    pub fn agent_mark(&mut self, rows: &[usize], note: Option<(String, String)>, cx: &mut Context<Self>) -> Result<(), String> {
        let grid = self.grid().ok_or("the tab shows no rows yet")?;
        let shown = grid.read(cx).delegate().row_count();
        if let Some(bad) = rows.iter().find(|r| **r >= shown) {
            return Err(format!("the tab shows {shown} rows; row {bad} is past them (rows are 0-based)"));
        }
        grid.update(cx, |t, cx| {
            t.delegate_mut().set_marked(rows);
            if let Some(first) = rows.first() {
                t.scroll_to_row(*first, cx);
            }
            cx.notify();
        });
        self.agent_note = note;
        cx.notify();
        Ok(())
    }

    /// Rows with an uncommitted change.
    pub fn agent_pending(&self, _: &App) -> usize {
        self.pending_changes()
    }

    /// What an agent has to say over the grid: its note, the card that waits
    /// and a line per call still uncommitted.
    pub(super) fn render_agent_note(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let note = self.render_note(cx);
        let card = self.render_card(cx);
        let lines = self.render_lines(cx);
        if note.is_none() && card.is_none() && lines.is_none() {
            return None;
        }
        Some(v_flex().flex_none().w_full().children(lines).children(card).children(note).into_any_element())
    }

    fn render_card(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let asking = self.edits.agent.card.as_ref().filter(|a| a.answer.is_none() && a.alive.strong_count() > 0)?;
        let me = cx.entity().downgrade();
        // A click answers the card it was drawn on, never a later one.
        let id = asking.id;
        let card = table_card::write_card("table-agent-card", &asking.card).on_answer(move |answer, _, cx| {
            _ = me.update(cx, |this, cx| this.agent_answer(id, answer, cx));
        });
        let card = if self.users_changes() { card.blocked(table_card::USER_CHANGED) } else { card };
        let (allow, decline) = (asking.keys.clone(), asking.keys.clone());
        Some(
            asking
                .keys
                .hold(div().w_full().px_3().py_1(), |_, _, _| {})
                .on_action(cx.listener(move |this, _: &CardAllow, window, cx| {
                    if allow.is_focused(window) {
                        this.agent_answer(id, WriteAnswer::Allow, cx);
                    }
                }))
                .on_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
                    if e.keystroke.key == "escape" && decline.has_focus(window, cx) {
                        cx.stop_propagation();
                        this.agent_answer(id, WriteAnswer::Deny, cx);
                    }
                }))
                .child(card)
                .into_any_element(),
        )
    }

    // -- calls over the grid -------------------------------------------------

    /// The agents' calls not yet committed, each with its reason (board
    /// "agent-reasons"), oldest first.
    fn render_lines(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let calls: Vec<_> = self.edits.journal.actions().iter().filter_map(|a| a.by.as_ref().map(|by| (a, by))).collect();
        if calls.is_empty() {
            return None;
        }
        let earlier = calls.len().saturating_sub(LINES);
        let more = (earlier > 0).then(|| {
            let what = if earlier == 1 { "1 earlier call".to_string() } else { format!("{earlier} earlier calls") };
            AgentLine::new("table-agent-earlier", EntryKind::Run, what, LineWho::Agent(named(&calls[0].1.note).to_string().into()), "").quiet()
        });
        let lines = calls.into_iter().skip(earlier).enumerate().map(|(n, (action, by))| {
            let cells = action.changes.len();
            let noun = if cells == 1 { "change" } else { "changes" };
            let time = self.edits.agent.times.get(&action.id).cloned().unwrap_or_default();
            let who = named(&by.note).to_string();
            let line = AgentLine::new(format!("table-agent-line-{}", action.id), EntryKind::Run, format!("{who} made {cells} {noun}"), LineWho::Agent(who.into()), time)
                .writes()
                .reason(by.note.reason.as_deref().unwrap_or_default().to_string());
            let line = if n > 0 || earlier > 0 { line.hairline() } else { line };
            match action.state {
                ActionState::Ran => line.state(MarkKind::Uncommitted, "Not committed"),
                ActionState::NotRun | ActionState::Failed => line.state(MarkKind::NotRun, "Not run"),
                _ => line,
            }
        });
        Some(v_flex().w_full().bg(jnana_ui::Tone::Agent.faint(cx)).border_b_1().border_color(cx.theme().border).children(more).children(lines).into_any_element())
    }

    fn render_note(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let (by, note) = self.agent_note.as_ref()?;
        let theme = cx.theme();
        Some(
            h_flex()
                .flex_none()
                .items_start()
                .gap(rems(0.375))
                .mx_3()
                .my_1p5()
                .px_3()
                .py_1()
                .rounded(theme.radius)
                .bg(jnana_ui::Tone::Agent.faint(cx))
                .text_size(rems(0.8))
                .child(
                    h_flex()
                        .flex_none()
                        .gap(rems(0.25))
                        .items_center()
                        .text_color(theme.primary)
                        .font_weight(FontWeight::SEMIBOLD)
                        // The agent's mark opens its AgentDetails, as in Activity.
                        .child(jnana_ui::agent_details("table-agent-note-details", by, cx).trigger(jnana_ui::AgentTrigger::Mark))
                        .child(by.clone()),
                )
                .child(div().min_w_0().child(note.clone()))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::filter_op;
    use jnana_db::sql::FilterOp;

    #[test]
    fn filter_words() {
        assert_eq!(filter_op(">="), Some(FilterOp::Ge));
        assert_eq!(filter_op("is null"), Some(FilterOp::IsNull));
        assert_eq!(filter_op("starts-with"), Some(FilterOp::StartsWith));
        assert_eq!(filter_op("like"), None);
    }
}
