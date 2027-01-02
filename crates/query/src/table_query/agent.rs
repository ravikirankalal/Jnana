//! An agent in a table tab (phase 9c, board "The agent in a table tab"): it
//! uses the tab's own filter, sort and limit, marks rows with a note, and
//! changes rows in the tab's transaction like the user, marked as its own
//! (docs/PHASE32.md section 8): the write card over the grid, a line per call
//! with its reason (held, run, committed or failed, with why), and ending a
//! transaction that holds only its changes.
//!
//! Not here: the tools, their answers and the permission rules (the app's
//! `agents::table_tools`), checking and making one call's changes (`edit`),
//! sending the statements (`edit_driver`), the card's content (`table_card`).

mod edit;
mod table_card;

use std::collections::BTreeMap;
use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, EntityId, FontWeight, InteractiveElement as _,IntoElement as _, KeyDownEvent, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, rems,
};
use jnana_db::{AgentNote, EditFailureKind};
use jnana_db::sql::{Filter, FilterOp};
use jnana_ui::system::{AgentLine, Band, EntryKind, LineWho, MarkKind, WriteAnswer};
use jnana_ui::{CardAllow, CardKeys, Tone};

pub use edit::{AgentAdded, AgentCell, AgentEdit, AgentEditRefusal, AgentRan, PlannedCell, PlannedDelete, PlannedEdit, PlannedRow};
pub use table_card::{AgentCard, CardRow};
pub(super) use table_card::RECOGNISE;

use super::ResultsControls;
use super::edit_rows::row_of;
use super::journal::{Action, ActionState, Change, NewRow, StopCause, Target};
use crate::grid::Fetch;
use crate::tab::QueryTabEvent;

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
    /// A line per call of an agent's, for over the grid.
    lines: Vec<CallLine>,
    /// The calls that wait for the user's Commit or Roll back.
    held: Vec<Held>,
    /// The session of the agent that asked for the COMMIT or ROLLBACK.
    ender_session: String,
    /// Who the COMMIT or ROLLBACK on its way is for: (session, name), or
    /// `None` for the user.
    pub(super) end_actor: Option<(String, String)>,
    /// How the last transaction of this tab ended, and how many have.
    last_end: Option<LastEnd>,
    ends: u64,
    /// The change the last failed step stopped at, when the server said.
    refused_change: Option<RefusedChange>,
}

/// The change a failed step stopped at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedChange {
    /// "update", "delete" or "insert".
    pub kind: &'static str,
    /// Its shown row, when it is shown.
    pub row: Option<usize>,
    pub key: Vec<(String, Option<String>)>,
    pub column: Option<String>,
    pub value: Option<String>,
}

/// What a call's line over the grid says. A committed call's stays until the
/// next edit or Done, and so does one of a call that failed.
#[derive(Debug, Clone)]
struct CallLine {
    action: u32,
    by: AgentNote,
    did: Did,
    time: String,
    /// Its step in Activity, which a click opens.
    step: Option<u32>,
    committed: bool,
    failed: Option<Failed>,
}

/// What a call changes.
#[derive(Debug, Clone, Copy, Default)]
struct Did {
    cells: usize,
    added: usize,
    deleted: usize,
}

/// How a call's line words what it changes.
#[derive(Clone, Copy)]
enum Tense {
    Done,
    Sending,
    Waits,
    Committed,
}

impl Did {
    fn of(changes: &[Change]) -> Self {
        let mut did = Did::default();
        for change in changes {
            match change {
                Change::Cell { .. } => did.cells += 1,
                Change::Insert { .. } => did.added += 1,
                Change::Delete { .. } => did.deleted += 1,
            }
        }
        did
    }

    /// "edited 4 cells", "deleted 2 rows", "added a row", "waits to edit 2
    /// cells", "committed 4 cells".
    fn words(self, tense: Tense) -> String {
        let count = |n: usize, one: &str| format!("{} {one}{}", jnana_db::fmt::count(n as u64), if n == 1 { "" } else { "s" });
        let added = |n: usize| if n == 1 { "a row".to_string() } else { count(n, "row") };
        let (edit, delete, add) = match tense {
            Tense::Done => ("edited ", "deleted ", "added "),
            Tense::Sending => ("editing ", "deleting ", "adding "),
            Tense::Waits => ("edit ", "delete ", "add "),
            Tense::Committed => ("", "the delete of ", ""),
        };
        let mut parts = Vec::new();
        if self.cells > 0 {
            parts.push(format!("{edit}{}", count(self.cells, "cell")));
        }
        if self.deleted > 0 {
            parts.push(format!("{delete}{}", count(self.deleted, "row")));
        }
        if self.added > 0 {
            let rows = match tense {
                Tense::Committed if self.added == 1 => "a new row".to_string(),
                Tense::Committed => count(self.added, "new row"),
                _ => added(self.added),
            };
            parts.push(format!("{add}{rows}"));
        }
        let said = parts.join(", ");
        match tense {
            Tense::Done => said,
            Tense::Sending => format!("is {said}"),
            Tense::Waits => format!("waits to {said}"),
            Tense::Committed => format!("committed {said}"),
        }
    }
}

/// A call whose work is gone: what its line says, and the band under it.
#[derive(Debug, Clone)]
struct Failed {
    /// Said after the agent's name.
    said: String,
    mark: MarkKind,
    word: &'static str,
    band: Option<(String, Tone, Option<String>)>,
    /// The newest change when it failed: a newer one is the next edit.
    after: u32,
}

/// The band under a failed call's line: the reason in Jnana's words, its
/// tone, and the server's own text.
fn failed_words(kind: EditFailureKind, refused: Option<&str>, server: &str, cut: &str) -> (String, Tone, Option<String>) {
    use EditFailureKind as Kind;
    let words = match kind {
        Kind::NotRun => "Not run: nothing of this edit was sent.".to_string(),
        Kind::Refused => format!("{} was refused.", refused.unwrap_or("The change")),
        Kind::Deadlock => "The server ended a deadlock by rolling this back.".to_string(),
        Kind::LockTimeout => "Another session held the row for too long.".to_string(),
        Kind::ConnectionLost => format!("{cut}, so the server rolls it back."),
        Kind::Stopped => "Stopped and rolled back.".to_string(),
        Kind::Ended => "The transaction had ended, so nothing of it is changed.".to_string(),
        Kind::CommitRefused => "Commit refused and rolled back.".to_string(),
        Kind::CommitUnknown => format!("{cut} during COMMIT. It may or may not have committed."),
    };
    let words = match kind {
        Kind::NotRun | Kind::CommitUnknown => words,
        _ => format!("{words} Nothing of yours was in the transaction."),
    };
    let tone = if matches!(kind, Kind::Refused | Kind::CommitRefused) { Tone::Danger } else { Tone::Warning };
    let server = server.trim();
    (words, tone, (kind != Kind::Stopped && !server.is_empty()).then(|| server.to_string()))
}

fn now() -> String {
    chrono::Local::now().format("%H:%M:%S").to_string()
}

/// One line as it is to be drawn.
struct Drawn<'a> {
    id: String,
    by: &'a AgentNote,
    /// After the name.
    said: String,
    state: Option<(MarkKind, &'static str)>,
    time: &'a str,
    step: Option<u32>,
}

/// A call held behind the user's changes; its line goes with it.
pub struct AgentHeld(#[allow(dead_code)] Rc<()>);

struct Held {
    alive: std::rc::Weak<()>,
    by: AgentNote,
    did: Did,
    time: String,
    step: Option<u32>,
}

impl AgentWork {
    /// Edit mode starts afresh: the last round's committed and failed calls go.
    pub(super) fn forget_ended_lines(&mut self) {
        self.lines.retain(|l| !l.committed && l.failed.is_none());
    }

    /// The next edit: the failed calls have been seen.
    pub(super) fn next_edit(&mut self, newest: u32) {
        self.lines.retain(|l| l.failed.as_ref().is_none_or(|f| newest <= f.after));
    }

    /// The agent of the end about to be sent, when one asked for it.
    pub(super) fn ending_for(&self) -> Option<(String, String)> {
        self.ender.as_ref().map(|a| (self.ender_session.clone(), named(a).to_string()))
    }
}

/// Who ended a transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EndedBy {
    User,
    /// Jnana, after a failure or on its own.
    Jnana,
    Agent { session: String, name: String },
}

/// How the tab's last transaction ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastEnd {
    /// "committed", "rolled_back" or "unknown".
    pub end: &'static str,
    pub by: EndedBy,
    /// Why Jnana ended it ("refused", "idle", "commit_unknown"…).
    pub cause: Option<&'static str>,
    /// "14:02".
    pub at: String,
    /// The rows it held.
    pub rows: usize,
}

struct Asking {
    id: u64,
    /// The call's [`AgentTicket`], while it lives.
    alive: std::rc::Weak<()>,
    card: AgentCard,
    keys: CardKeys,
    answer: Option<WriteAnswer>,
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
    /// The rows of `rows` added and not committed: (row, its number).
    pub added: Vec<(usize, usize)>,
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
    /// Values in `rows` that could not be shown: their text is a marker.
    pub unshown: usize,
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
    /// Kept, and its COMMIT may or may not have gone through.
    Unknown,
}

/// One uncommitted change, for an agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingChange {
    /// "update", "delete" or "insert".
    pub kind: &'static str,
    /// The view row (0-based, as `agent_rows` numbers them); `None` for a
    /// row that isn't among those shown (the table query no longer returns
    /// it).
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
    /// The action that made it (the latest, for a cell): `undo` takes `c3`.
    pub id: u32,
    /// The number of the added row it is about (`new3`).
    pub new_row: Option<usize>,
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
        // Open changes are kept: the run carries each to its row by key.
        let types: Vec<(String, String)> = self
            .grid()
            .map(|g| g.read(cx).delegate().columns().iter().map(|c| (c.name.clone(), c.type_name.clone())).collect())
            .unwrap_or_default();
        let type_of = |c: &str| types.iter().find(|(n, _)| n.eq_ignore_ascii_case(c)).map(|(_, t)| t.clone());
        if let Some((filters, any)) = filters {
            let mut built = Vec::new();
            for f in filters {
                let ty = type_of(&f.column).ok_or_else(|| format!("no column {} in the table", f.column))?;
                if matches!(f.op, FilterOp::Contains | FilterOp::NotContains)
                    && self.table.as_ref().is_some_and(|t| !jnana_db::sql::can_search(t.engine, &ty))
                {
                    return Err(format!("\"contains\" can't search {} ({ty}): use another condition", f.column));
                }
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

    /// Whether the table query's conditions and sort are the agent's (17l):
    /// it set the query and the user hasn't changed it since.
    pub fn agent_pills(&self) -> bool {
        self.agent_set.as_ref().is_some_and(|q| *q == self.query && q.is_refined())
    }

    /// Whether the grid shows the table query's rows (not the user's own
    /// statement's), so the agent can filter and mark them.
    pub fn agent_ready(&self) -> bool {
        self.shown.as_ref().is_some_and(|s| s.from_table && s.table.upgrade().is_some())
    }

    /// Which grid is on show: every run of the table query makes a new one,
    /// and with it row numbers may move.
    pub fn agent_grid(&self) -> Option<EntityId> {
        self.grid().map(|g| g.entity_id())
    }

    /// Shows the table's rows again (⌘0).
    pub fn agent_show_table(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_table_for(false, window, cx);
    }

    /// Whether the check that the table can be edited is still running.
    pub fn agent_edit_check_pending(&self) -> bool {
        // Only a check under way has an answer to come: asked for and still
        // not started, there is no live connection to read the columns on.
        matches!(self.meta, super::TableMeta::Loading)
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
        let rows = (0..n).map(|r| (0..columns.len()).map(|c| g.shown_value(r, c).map(|v| crate::cut_for_agent(&types[c], v))).collect()).collect();
        let pending = (0..n).map(|r| g.data_row(r).is_some_and(|d| (0..columns.len()).any(|c| g.mark(d, c).is_some()))).collect();
        let added = (0..n).filter_map(|r| g.data_row(r).filter(|d| g.is_new(*d)).and_then(|d| g.new_row_id(d)).map(|id| (r, id))).collect();
        let empty = (shown == 0).then(|| g.empty_text().title);
        // Live QA (12 Dec): a table tab showing 100 of 250 rows said
        // truncated: false. The grid's flag is only the row cap; the limit
        // leaving more to page through is the paging line's.
        let still_loading = g.fetch() == Fetch::Arriving || self.is_paging();
        let stopped_early = g.fetch() == Fetch::Stopped;
        // What the tab knows of the server, not the limit's size: after Load
        // all nothing is left.
        let truncated = g.truncated() || still_loading || self.shown.as_ref().is_some_and(|s| s.has_more);
        let unshown = (0..n).map(|r| g.unshown_in(r, None)).sum();
        Some(TableRows { columns, types, keys, not_null, rows, pending, added, shown, truncated, still_loading, stopped_early, empty, unshown })
    }

    /// Every uncommitted change in the grid, cell by cell.
    pub fn agent_pending_changes(&self, cx: &App) -> Vec<PendingChange> {
        let Some(grid) = self.edits.grid.as_ref() else { return Vec::new() };
        let g = grid.read(cx).delegate();
        // A new row has nothing committed: its key is what it holds.
        let key = |row: usize| -> Vec<(String, Option<String>)> {
            g.key_columns()
                .iter()
                .map(|&k| (g.column_name(k).unwrap_or_default().to_string(), g.committed_value(row, k).or_else(|| g.is_new(row).then(|| g.current_value(row, k)).flatten())))
                .collect()
        };
        // While the table query runs again, the changes are still on the grid
        // they were made in: the number is the row's on the grid shown.
        let shown = self.grid();
        let moved = shown.as_ref().filter(|s| *s != grid).map(|s| s.read(cx).delegate());
        let view = |row: usize, key: &[(String, Option<String>)]| match (&shown, moved) {
            (None, _) => None,
            (Some(_), Some(other)) => (0..other.row_count()).find(|&r| other.data_row(r).is_some_and(|d| edit::holds(other, d, key))),
            (Some(_), None) => g.view_row(row),
        };
        // The last change of a cell is the one that stands.
        let mut out: BTreeMap<(Target, Option<usize>), PendingChange> = BTreeMap::new();
        for action in self.edits.journal.actions() {
            let state = match action.state {
                ActionState::Ran => PendingState::Ran,
                ActionState::Running | ActionState::Waiting => PendingState::Running,
                _ if action.unknown => PendingState::Unknown,
                _ => PendingState::NotRun,
            };
            let by = action.by.as_ref().map(|a| named(&a.note).to_string());
            let session = action.by.as_ref().map(|a| a.session.clone());
            for change in &action.changes {
                let (at, change) = match change {
                    Change::Cell { row: at, column, .. } => {
                        let Some(row) = row_of(g, *at) else { continue };
                        (
                            (*at, Some(*column)),
                            PendingChange {
                                kind: "update",
                                row: view(row, &key(row)),
                                key: key(row),
                                column: g.column_name(*column).map(str::to_string),
                                old: g.committed_value(row, *column),
                                new: g.current_value(row, *column),
                                state,
                                by: by.clone(),
                                session: session.clone(),
                                id: action.id,
                                new_row: g.new_row_id(row).filter(|_| g.is_new(row)),
                            },
                        )
                    }
                    Change::Delete { row: at } => {
                        let Some(row) = row_of(g, *at) else { continue };
                        // An added row holds its insert already, so its delete
                        // stands beside that and not instead of it.
                        let beside = matches!(at, Target::New(_)).then_some(usize::MAX);
                        (
                            (*at, beside),
                            PendingChange { kind: "delete", row: view(row, &key(row)), key: key(row), column: None, old: None, new: None, state, by: by.clone(), session: session.clone(), id: action.id, new_row: g.new_row_id(row).filter(|_| g.is_new(row)) },
                        )
                    }
                    Change::Insert { new_id } => {
                        let row = g.new_row_at(*new_id);
                        // The key is told only where the server gave one.
                        let given = matches!(self.edits.journal.new_row(*new_id), NewRow::Inserted(Some(_)));
                        (
                            (Target::New(*new_id), None),
                            PendingChange {
                                kind: "insert",
                                row: row.and_then(|r| view(r, &key(r))),
                                key: row.filter(|_| given).map(|r| key(r)).unwrap_or_default(),
                                column: None,
                                old: None,
                                new: None,
                                state,
                                by: by.clone(),
                                session: session.clone(),
                                id: action.id,
                                new_row: Some(*new_id),
                            },
                        )
                    }
                };
                out.insert(at, change);
            }
        }
        // Long binary values are told as `agent_rows` tells them.
        let cut = |column: &str, value: Option<String>| {
            let type_name = g.columns().iter().find(|c| c.name == column).map(|c| c.type_name.as_str()).unwrap_or_default();
            value.map(|v| crate::cut_for_agent(type_name, v))
        };
        out.into_values()
            .map(|mut change| {
                if let Some(column) = change.column.clone() {
                    change.old = cut(&column, change.old.take());
                    change.new = cut(&column, change.new.take());
                }
                change.key = std::mem::take(&mut change.key).into_iter().map(|(name, v)| {
                    let v = cut(&name, v);
                    (name, v)
                }).collect();
                change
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
        self.edits.journal.users_hand()
            || self.edits.journal.actions().iter().any(|a| !matches!(a.state, ActionState::NotRun | ActionState::Failed) && owner(a) != Some(session))
    }

    /// Whether the user has undone something in the open transaction, which
    /// makes it theirs too.
    pub fn agent_users_hand(&self) -> bool {
        self.edits.journal.users_hand()
    }

    /// The session's word that the open transaction was rolled back for being
    /// idle, for the headless tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn idle_rollback_for_test(&mut self, cx: &mut Context<Self>) {
        let Some(txn) = self.edits.txn.as_ref().map(|t| t.id) else { return };
        let event = crate::txn::TxEvent::RolledBack {
            connection: jnana_connections::SessionKey::new(uuid::Uuid::nil(), jnana_db::SessionId::FIRST),
            txn,
            cause: jnana_db::RollbackCause::Timeout,
            tab: None,
            held: Default::default(),
        };
        self.edit_txn_event(&event, cx);
    }

    /// How long until the open transaction is rolled back if left idle.
    pub fn agent_rollback_in(&self, cx: &App) -> Option<std::time::Duration> {
        let key = self.edits.txn.as_ref()?.key?;
        crate::txn::Transactions::try_global(cx)?.read(cx).open(key)?.remaining(std::time::Instant::now())
    }

    /// When the open transaction began ("14:02 +05:30", local), as the
    /// session says.
    pub fn agent_since(&self, cx: &App) -> Option<String> {
        let key = self.edits.txn.as_ref()?.key?;
        let open = crate::txn::Transactions::try_global(cx)?.read(cx).open(key)?.opened_at();
        Some((chrono::Local::now() - chrono::Duration::from_std(open.elapsed()).ok()?).format("%H:%M %:z").to_string())
    }

    /// The change the server refused, when it named one.
    pub fn agent_refused_change(&self) -> Option<&RefusedChange> {
        self.edits.agent.refused_change.as_ref()
    }

    /// Which change a failed step stopped at: its kind, data row, data column
    /// and value.
    pub(super) fn note_refused(&mut self, change: Option<(&'static str, Option<usize>, Option<usize>, Option<String>)>, cx: &App) {
        self.edits.agent.refused_change = change.and_then(|(kind, row, column, value)| {
            let g = self.edits.grid.as_ref()?.read(cx).delegate();
            let key = row.map(|row| {
                g.key_columns()
                    .iter()
                    .map(|&k| (g.column_name(k).unwrap_or_default().to_string(), g.committed_value(row, k).or_else(|| g.current_value(row, k)).map(|v| jnana_db::stand_in_words(&v).to_string())))
                    .collect()
            });
            Some(RefusedChange {
                kind,
                row: row.and_then(|row| g.view_row(row)),
                key: key.unwrap_or_default(),
                column: column.and_then(|c| g.column_name(c).map(str::to_string)),
                value,
            })
        });
    }

    /// How many transactions of this tab have ended.
    pub fn agent_ends(&self) -> u64 {
        self.edits.agent.ends
    }

    /// Whether `session`'s write must wait for the user: their changes (or
    /// another agent's) are uncommitted, or they are typing in the grid.
    pub fn agent_blocked(&self, session: &str, cx: &App) -> bool {
        self.agent_must_wait(session) || self.agent_user_typing(cx)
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
        !self.edits.journal.users_hand() && !self.edits.journal.is_empty() && self.edits.journal.actions().iter().all(|a| owner(a) == Some(session))
    }

    /// Whether what the tab keeps, not run, is `session`'s changes and no one
    /// else's, so forgetting them (its ROLLBACK) loses nothing of the user's.
    /// Never after a lost COMMIT: they may have been saved.
    pub fn agent_own_kept(&self, session: &str) -> bool {
        self.edits.journal.stop().is_some_and(|s| s.cause != StopCause::CommitUnknown) && self.agent_owns_all(session)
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
        self.edits.agent.ender_session = session.to_string();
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
        // Its registered name, read before the stop takes its changes.
        let name = self
            .edits
            .journal
            .actions()
            .iter()
            .filter_map(|a| a.by.as_ref())
            .find(|by| by.session == session)
            .map_or_else(|| "the agent".into(), |by| std::sync::Arc::from(named(&by.note)));
        let note = self.edits.journal.actions().iter().filter_map(|a| a.by.as_ref()).find(|by| by.session == session).map(|by| by.note.clone());
        let taken = self.stop_action(id, session, note, cx);
        // The agent's own call: it never counts as a person's press.
        self.edits.agents_press = Some(name);
        taken
    }

    /// `agent`: the note of the agent whose own stop this is, `None` for the
    /// user's.
    fn stop_action(&mut self, id: u32, session: &str, agent: Option<AgentNote>, cx: &mut Context<Self>) -> bool {
        if self.agent_owns_all(session) {
            if agent.is_some() {
                self.edits.agent.ender_session = session.to_string();
            }
            self.roll_back_as(agent, cx);
            self.edits.stopped_by_agent = true;
            return true;
        }
        let dropped = self.edits.journal.drop_unrun(id);
        self.drive(cx);
        cx.notify();
        dropped
    }

    /// The user's Stop for the agent's action. As [`Self::agent_stop_action`],
    /// and where the action runs beside the user's changes its statement is
    /// cancelled all the same: the transaction is rolled back, every value
    /// kept as not run. Only the statement of this action is ever cancelled:
    /// false when it has run already (it stays, uncommitted), whatever is on
    /// its way now.
    pub fn agent_user_stop_action(&mut self, id: u32, session: &str, cx: &mut Context<Self>) -> bool {
        if self.stop_action(id, session, None, cx) {
            return true;
        }
        let running = self.edits.journal.actions().iter().any(|a| a.id == id && a.state == ActionState::Running);
        running && self.stop_running_edit(cx)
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
            if self.agent_asking() {
                jnana_connections::acts::unanswered(self.tab.entity_id(), cx);
            }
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
            let did = match answer {
                WriteAnswer::Deny => jnana_connections::acts::Did::Denied,
                _ => jnana_connections::acts::Did::Allowed,
            };
            jnana_connections::acts::by_user(self.tab.entity_id(), did, cx);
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

    /// The cell the user is typing in: its row's key and its column.
    pub fn agent_typing(&self, cx: &App) -> Option<(Vec<(String, Option<String>)>, String)> {
        let grid = self.grid()?;
        let g = grid.read(cx).delegate();
        let (row, col) = g.typing_cell()?;
        let key = g
            .key_columns()
            .iter()
            .map(|&k| (g.column_name(k).unwrap_or_default().to_string(), g.committed_value(row, k).or_else(|| g.current_value(row, k)).map(|v| jnana_db::stand_in_words(&v).to_string())))
            .collect();
        Some((key, g.column_name(col).unwrap_or_default().to_string()))
    }

    /// The rows still shown from a commit: changed, deleted.
    pub fn agent_committed_shown(&self, cx: &App) -> (usize, usize) {
        self.grid().map_or((0, 0), |g| g.read(cx).delegate().committed_shown())
    }

    /// How the last transaction ended.
    pub fn agent_last_end(&self) -> Option<&LastEnd> {
        self.edits.agent.last_end.as_ref()
    }

    /// The transaction has just ended as `end`.
    pub(super) fn note_end(&mut self, end: &'static str, by: EndedBy, cause: Option<&'static str>, rows: usize) {
        // Read by agents only, so it carries its offset.
        let at = chrono::Local::now().format("%H:%M %:z").to_string();
        self.edits.agent.last_end = Some(LastEnd { end, by, cause, at, rows });
        self.edits.agent.ends += 1;
        // Told before the journal lets go of them: what had run is written.
        if end == "committed" {
            let ran: Vec<u32> = self.edits.journal.actions().iter().filter(|a| a.state == ActionState::Ran).map(|a| a.id).collect();
            for line in self.edits.agent.lines.iter_mut().filter(|l| ran.contains(&l.action)) {
                line.committed = true;
            }
        }
    }

    /// A call of `by`'s made `action`.
    pub(super) fn agent_line_made(&mut self, action: u32, by: AgentNote) {
        let actions = self.edits.journal.actions();
        let kept: Vec<u32> = actions.iter().map(|a| a.id).collect();
        let did = actions.iter().find(|a| a.id == action).map(|a| Did::of(&a.changes)).unwrap_or_default();
        self.edits.agent.lines.retain(|l| !l.committed && kept.contains(&l.action));
        self.edits.agent.lines.push(CallLine { action, by, did, time: now(), step: None, committed: false, failed: None });
    }

    /// `by`'s call of `edit` (its step `step`) waits for the user's Commit or
    /// Roll back: a line says so until what this returns is dropped.
    pub fn agent_hold(&mut self, by: AgentNote, edit: &AgentEdit, step: u32, cx: &mut Context<Self>) -> AgentHeld {
        let alive = Rc::new(());
        let did = Did { cells: edit.cells.len(), added: edit.add.len(), deleted: edit.delete.len() };
        self.edits.agent.held.retain(|h| h.alive.strong_count() > 0);
        self.edits.agent.held.push(Held { alive: Rc::downgrade(&alive), by, did, time: now(), step: Some(step) });
        cx.notify();
        AgentHeld(alive)
    }

    /// The agents' calls whose work is in the journal, as they stand: what a
    /// failure may take with it.
    pub(super) fn agent_calls_open(&self) -> Vec<(u32, ActionState)> {
        let actions = self.edits.journal.actions();
        self.edits
            .agent
            .lines
            .iter()
            .filter(|l| !l.committed && l.failed.is_none())
            .filter_map(|l| actions.iter().find(|a| a.id == l.action).map(|a| (a.id, a.state)))
            .collect()
    }

    /// A step failed: each of `calls` whose work went with it says so, and,
    /// where nothing of the user's was stopped (their band tells it then), a
    /// band gives the reason and the server's words.
    pub(super) fn agent_calls_failed(&mut self, calls: Vec<(u32, ActionState)>, kind: EditFailureKind, server: &str, cut: &str) {
        let journal = &self.edits.journal;
        let gone: Vec<(u32, ActionState)> = calls
            .into_iter()
            .filter(|(id, _)| journal.actions().iter().find(|a| a.id == *id).is_none_or(|a| matches!(a.state, ActionState::NotRun | ActionState::Failed)))
            .collect();
        let sending = gone.iter().find(|(_, s)| *s == ActionState::Running).map(|(id, _)| *id);
        let Some(banded) = sending.or_else(|| gone.iter().map(|(id, _)| *id).max()) else { return };
        let after = journal.last_id();
        let mut band = journal.stop().is_none().then(|| failed_words(kind, self.edits.refused.as_deref(), server, cut));
        // What had run before the call that failed went with it.
        let earlier = gone.iter().filter(|(id, was)| sending.is_some() && sending != Some(*id) && *was == ActionState::Ran).count();
        if let (Some((words, ..)), Some(line)) = (&mut band, self.edits.agent.lines.iter().find(|l| l.action == banded))
            && earlier > 0
        {
            let edits = if earlier == 1 { "earlier edit".to_string() } else { format!("{earlier} earlier edits") };
            words.push_str(&format!(" {}’s {edits} rolled back with it.", named(&line.by)));
        }
        for line in &mut self.edits.agent.lines {
            let Some(&(_, was)) = gone.iter().find(|(id, _)| *id == line.action) else { continue };
            let (said, mark, word) = match kind {
                _ if sending != Some(line.action) && was == ActionState::Ran => (line.did.words(Tense::Done), MarkKind::RolledBack, "Rolled back"),
                _ if sending != Some(line.action) => ("’s edit wasn’t run".to_string(), MarkKind::NotRun, "Not run"),
                EditFailureKind::NotRun => ("’s edit wasn’t run".to_string(), MarkKind::NotRun, "Not run"),
                EditFailureKind::Stopped => ("’s edit was stopped; rolled back".to_string(), MarkKind::RolledBack, "Rolled back"),
                _ => ("’s edit failed; rolled back".to_string(), MarkKind::RolledBack, "Rolled back"),
            };
            line.failed = Some(Failed { said, mark, word, band: band.clone().filter(|_| line.action == banded), after });
        }
    }

    /// The step in Activity of the call that made `action`.
    pub fn agent_line_step(&mut self, action: u32, step: u32) {
        if let Some(line) = self.edits.agent.lines.iter_mut().find(|l| l.action == action) {
            line.step = Some(step);
        }
    }

    /// Rows with a change in the journal.
    pub(super) fn open_rows_changed(&self) -> usize {
        let counts = self.edits.journal.counts();
        counts.edits + counts.inserts + counts.deletes
    }

    /// Who asked for the end that just answered.
    pub(super) fn end_asker(&mut self) -> EndedBy {
        match self.edits.agent.end_actor.take() {
            Some((session, name)) => EndedBy::Agent { session, name },
            None => EndedBy::User,
        }
    }

    /// The step in flight failed: when the transaction went with it, said as
    /// Jnana's end of it.
    pub(super) fn note_failed_end(&mut self, kind: jnana_db::EditFailureKind, rows: usize) {
        use jnana_db::EditFailureKind as Kind;
        let cause = match kind {
            Kind::NotRun => "not_sent",
            Kind::Refused => "refused",
            Kind::Deadlock => "deadlock",
            Kind::LockTimeout => "lock_timeout",
            Kind::ConnectionLost => "disconnected",
            Kind::Ended => "ended",
            Kind::Stopped => "stopped",
            Kind::CommitRefused => "commit_refused",
            Kind::CommitUnknown => "commit_unknown",
        };
        let end = if kind == Kind::CommitUnknown { "unknown" } else { "rolled_back" };
        self.note_end(end, EndedBy::Jnana, Some(cause), rows);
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

    /// The card that waits, over the grid.
    pub(super) fn render_card(&self, cx: &Context<Self>) -> Option<AnyElement> {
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
                .hold(div().w_full().p_2(), |_, _, _| {})
                .on_action(cx.listener(move |this, _: &CardAllow, window, cx| {
                    if allow.is_focused(window) {
                        this.agent_answer(id, WriteAnswer::Allow, cx);
                    } else {
                        // A focused button's own ↵: Deny's denies.
                        cx.propagate();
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

    /// The agents' calls over the grid, each with its reason (boards
    /// `edit-flow`, `agent-reasons`), the newest first: held behind the
    /// user's changes, not committed yet, committed with nothing edited
    /// since, or failed (then with a band for the reason); the last two while
    /// edit mode is on. A click opens the call's step in Activity.
    pub(super) fn render_lines(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let actions = self.edits.journal.actions();
        let work = &self.edits.agent;
        let held = work.held.iter().enumerate().filter(|(_, h)| h.alive.strong_count() > 0).map(|(n, h)| Drawn {
            id: format!("table-agent-held-{n}"),
            by: &h.by,
            said: h.did.words(Tense::Waits),
            state: Some((MarkKind::Waiting, "Waiting for your Commit or Roll back")),
            time: &h.time,
            step: h.step,
        });
        let mut shown: Vec<Drawn> = held.collect();
        shown.extend(work.lines.iter().rev().filter_map(|line| {
            let (said, state) = match (&line.failed, actions.iter().find(|a| a.id == line.action)) {
                (Some(failed), _) => {
                    // "RaviBot’s edit failed" has no space after the name.
                    (self.editing.then(|| failed.said.clone())?, Some((failed.mark, failed.word)))
                }
                _ if line.committed => ((self.editing && actions.is_empty()).then(|| line.did.words(Tense::Committed))?, Some((MarkKind::Committed, "Committed"))),
                (None, Some(action)) => match action.state {
                    ActionState::Ran => (line.did.words(Tense::Done), Some((MarkKind::Uncommitted, "Not committed"))),
                    ActionState::NotRun if action.unknown => (line.did.words(Tense::Done), Some((MarkKind::Failed, "Outcome unknown"))),
                    ActionState::NotRun | ActionState::Failed => (line.did.words(Tense::Done), Some((MarkKind::NotRun, "Not run"))),
                    _ => (line.did.words(Tense::Sending), None),
                },
                (None, None) => return None,
            };
            Some(Drawn { id: format!("table-agent-line-{}", line.action), by: &line.by, said, state, time: &line.time, step: line.step })
        }));
        let mut out = Vec::new();
        if !shown.is_empty() {
            let more = shown.len().saturating_sub(LINES);
            let earlier = (more > 0).then(|| {
                let past = &shown[LINES..];
                let who = named(past[0].by);
                let by = if past.iter().all(|c| named(c.by) == who) { format!(" by {who}") } else { String::new() };
                let what = format!("{more} earlier {}{by}", if more == 1 { "call" } else { "calls" });
                AgentLine::new("table-agent-earlier", EntryKind::Run, what, LineWho::Agent(who.to_string().into()), past[0].time.to_string()).quiet().hairline()
            });
            shown.truncate(LINES);
            let lines = shown.into_iter().enumerate().map(|(n, call)| {
                let who = named(call.by).to_string();
                // "RaviBot edited 4 cells", "RaviBot’s edit failed".
                let gap = if call.said.starts_with('’') { "" } else { " " };
                let what = format!("{who}{gap}{}", call.said);
                let id = call.id;
                let line = AgentLine::new(id.clone(), EntryKind::Run, what, LineWho::Agent(who.into()), call.time.to_string())
                    .writes()
                    .reason(call.by.reason.as_deref().unwrap_or_default().to_string());
                let line = if n > 0 { line.hairline() } else { line };
                let line = match call.state {
                    Some((mark, word)) => line.state(mark, word),
                    None => line,
                };
                let step = call.step;
                div()
                    .id(format!("{id}-open"))
                    .test_support()
                    .w_full()
                    .when(step.is_some(), |d| d.cursor_pointer())
                    .child(line)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(step) = step {
                            _ = this.tab.update(cx, |_, cx| cx.emit(QueryTabEvent::ShowAgentStep(step)));
                        }
                    }))
            });
            out.push(v_flex().flex_none().w_full().bg(Tone::Agent.faint(cx)).border_b_1().border_color(cx.theme().border).children(lines).children(earlier).into_any_element());
        }
        out.extend(work.lines.iter().filter(|_| self.editing).filter_map(|line| {
            let (words, tone, detail) = line.failed.as_ref()?.band.clone()?;
            let band = Band::sub_header(format!("table-agent-failed-{}", line.action)).tone(tone).words(words, detail.map(SharedString::from));
            Some(band.into_any_element())
        }));
        out
    }

    /// The note that goes with the rows an agent marked, under the grid.
    pub(super) fn render_note(&self, cx: &Context<Self>) -> Option<AnyElement> {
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
                        .text_color(theme.link)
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
