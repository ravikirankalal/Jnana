//! What an agent is told of a table tab before it acts on it (docs/PHASE32.md
//! section 8): the `tab_state` shape, and the version that stops a call made
//! on a tab that has since changed.
//!
//! Not here: reading a tab into these (the table tools), the answers of
//! `table_commit` and `table_rollback` (`table_end.rs`).

use std::collections::{BTreeMap, HashMap, VecDeque};

use serde_json::{Map, Value, json};

/// Rows listed in a `tab_state`, at most.
const LISTED: usize = 20;
/// Changes remembered; a caller that last looked before them looks again.
const KEPT: usize = 500;

/// A row by its key: each key column and its value (`None` is NULL).
pub type RowKey = Vec<(String, Option<String>)>;

/// Who changed something, or whose a change is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Who {
    User,
    Jnana,
    /// An agent: its session, which is what owns a change (two can carry
    /// one name), and the name the user knows it by.
    Agent { session: String, name: String },
}

impl Who {
    /// As told to the agent of session `me`: "you", "user", "Jnana" or the
    /// name.
    pub fn told(&self, me: &str) -> String {
        match self {
            Who::Agent { session, .. } if session == me => "you".into(),
            Who::Agent { name, .. } => name.clone(),
            Who::User => "user".into(),
            Who::Jnana => "Jnana".into(),
        }
    }
}

/// What happened to a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowEvent {
    Added,
    Deleted,
    Undone,
}

/// A part of the tab's table query.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryPart {
    Filter,
    Sort,
    Limit,
}

/// Something in a table tab that changed. Typing, scrolling, selection, the
/// clock and rows appended by Load more are not changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TabChange {
    Cell { key: RowKey, column: String },
    Row { key: RowKey, event: RowEvent },
    Query(QueryPart),
    Committed { deleted_rows: bool },
    RolledBack,
    /// The transaction ended: the tab no longer says whether by COMMIT or
    /// ROLLBACK.
    /// `of`: the sessions of the agents whose changes were in it.
    Ended { deleted_rows: bool, of: Vec<String> },
    /// An added row left the grid, undone.
    RowsRemoved,
    Failed,
    EditModeOff,
    Done,
    Reconnected,
    /// The table query ran again: rows may have other numbers, keys hold.
    Rerun,
    /// The tab's trail shows another table: nothing seen holds.
    Table,
}

/// What a call depends on.
#[derive(Debug, Clone, Copy)]
pub enum Call<'a> {
    /// `table_edit`: the rows it names; `by_number` when any is named so.
    Edit { keys: &'a [RowKey], by_number: bool },
    /// `table_mark`, the same.
    Mark { keys: &'a [RowKey], by_number: bool },
    /// `table_query`.
    Query,
    /// `table_commit` or `table_rollback`.
    End,
    /// `table_read`: never stopped.
    Read,
}

impl Call<'_> {
    fn stopped_by(&self, change: &TabChange) -> bool {
        use TabChange::*;
        // A key or a number would name a row of another table.
        if matches!(change, Table) {
            return !matches!(self, Call::Read);
        }
        match *self {
            Call::Read => false,
            Call::Query => matches!(change, Query(_)),
            Call::End => matches!(change, Cell { .. } | Row { .. } | RowsRemoved | Committed { .. } | RolledBack | Ended { .. } | Failed),
            Call::Edit { keys, by_number } | Call::Mark { keys, by_number } => {
                let edit = matches!(self, Call::Edit { .. });
                match change {
                    Table => true,
                    Cell { key, .. } | Row { key, .. } => keys.contains(key),
                    Query(_) | Rerun | Committed { deleted_rows: true } | Ended { deleted_rows: true, .. } | RowsRemoved | Done => by_number,
                    // What it believes is written isn't.
                    RolledBack | Ended { deleted_rows: false, .. } | Failed | EditModeOff | Reconnected => edit,
                    Committed { deleted_rows: false } => false,
                }
            }
        }
    }
}

/// A table tab's version and what each agent session has seen of it.
#[derive(Debug, Default)]
pub struct Versions {
    version: u64,
    log: VecDeque<(u64, Who, TabChange)>,
    seen: HashMap<String, u64>,
    /// The version each session was last given rows at: where its row
    /// numbers come from.
    numbered: HashMap<String, u64>,
}

impl Versions {
    pub fn version(&self) -> u64 {
        self.version
    }

    /// `who` changed the tab. An agent's own call passes its name, so that it
    /// never stops that agent.
    pub fn record(&mut self, who: Who, change: TabChange) {
        self.version += 1;
        self.log.push_back((self.version, who, change));
        if self.log.len() > KEPT {
            self.log.pop_front();
        }
    }

    /// `session` was just told the tab's state.
    pub fn told(&mut self, session: &str) {
        self.seen.insert(session.to_string(), self.version);
    }

    /// `session` was just given the rows: its row numbers are these.
    pub fn gave_rows(&mut self, session: &str) {
        self.numbered.insert(session.to_string(), self.version);
    }

    /// Whether `call` by the agent of `session` may run: `Err` says what
    /// changed since it looked (`expect` overrides what Jnana remembers).
    /// Either way the answer carries `tab_state`, so the session has now seen
    /// this version.
    pub fn check(&mut self, session: &str, call: Call<'_>, expect: Option<u64>) -> Result<(), Vec<String>> {
        let seen = expect.or_else(|| self.seen.get(session).copied());
        self.told(session);
        if matches!(call, Call::Read) {
            return Ok(());
        }
        let Some(seen) = seen else {
            // A new query depends on nothing the agent has to have seen.
            return match call {
                Call::Query | Call::Mark { keys: [], .. } => Ok(()),
                _ => Err(vec!["you have not seen this tab's state yet".into()]),
            };
        };
        if self.log.front().is_some_and(|(first, ..)| seen.saturating_add(1) < *first) {
            return Err(vec!["much has changed".into()]);
        }
        // A query run again since the rows were given moves their numbers,
        // though a later answer without rows told of the tab since.
        let by_number = matches!(call, Call::Edit { by_number: true, .. } | Call::Mark { by_number: true, .. });
        let numbered = self.numbered.get(session).copied().filter(|_| by_number && expect.is_none());
        // Another table holds until its rows are read: a call sent again
        // blind would name rows of it.
        let rows_at = self.numbered.get(session).copied();
        let unread = |v: u64| rows_at.is_none_or(|n| v > n);
        let since = |v: u64, change: &TabChange| {
            v > seen || (matches!(change, TabChange::Rerun) && numbered.is_some_and(|n| v > n)) || (matches!(change, TabChange::Table) && unread(v))
        };
        let mut changed: Vec<String> = Vec::new();
        for (_, who, change) in self.log.iter().filter(|(v, who, change)| since(*v, change) && !matches!(who, Who::Agent { session: by, .. } if by == session)) {
            // The user's transaction ending says nothing of what an agent
            // wrote, unless rows moved: its held write goes on.
            let not_its_own = !matches!(call, Call::End)
                && matches!(change, TabChange::Ended { deleted_rows: false, of } if !of.iter().any(|s| s == session));
            if !not_its_own && call.stopped_by(change) {
                let said = words(who, session, change);
                if !changed.contains(&said) {
                    changed.push(said);
                }
            }
        }
        if changed.is_empty() {
            return Ok(());
        }
        // Told now: the same call passes next, as the refusal says what moved
        // (another table: only once it is read).
        if numbered.is_some() && !changed.contains(&words(&Who::User, session, &TabChange::Table)) {
            self.gave_rows(session);
        }
        Err(changed)
    }
}

fn key_words(key: &RowKey) -> String {
    key.iter().map(|(c, v)| format!("{c}={}", v.as_deref().unwrap_or("NULL"))).collect::<Vec<_>>().join(", ")
}

fn words(who: &Who, me: &str, change: &TabChange) -> String {
    let who = who.told(me);
    match change {
        TabChange::Cell { key, column } => format!("{who} edited {} ({column})", key_words(key)),
        TabChange::Row { event: RowEvent::Added, .. } => format!("{who} added a row"),
        TabChange::Row { key, event: RowEvent::Deleted } => format!("{who} deleted {}", key_words(key)),
        TabChange::Row { key, event: RowEvent::Undone } => format!("{who} undid a change to {}", key_words(key)),
        TabChange::Query(QueryPart::Filter) => "filter changed".into(),
        TabChange::Query(QueryPart::Sort) => "sort changed".into(),
        TabChange::Query(QueryPart::Limit) => "limit changed".into(),
        TabChange::Committed { .. } => format!("{who} committed"),
        TabChange::RolledBack => format!("{who} rolled back"),
        TabChange::Ended { .. } => "the transaction ended (committed or rolled back)".into(),
        TabChange::RowsRemoved => "an added row was taken back".into(),
        TabChange::Failed => "a change failed and everything was rolled back".into(),
        TabChange::EditModeOff => "edit mode was turned off".into(),
        TabChange::Done => "edit mode ended".into(),
        TabChange::Reconnected => "the tab reconnected".into(),
        TabChange::Rerun => "the table query ran again, so row numbers may have moved: read the rows, or name them by key".into(),
        TabChange::Table => "the tab shows another table now: read it before naming any row".into(),
    }
}

/// What a tab held at one look, to tell what changed by the next.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// The open changes, each with its column (`None` for a row's) and value.
    pub changes: Vec<(Waiting, Option<String>, Option<String>)>,
    /// The table query's filters, sort and limit, as text.
    pub query: [String; 3],
    pub editing: bool,
    /// How many transactions of the tab have ended.
    pub ends: u64,
    /// Committed deletes still shown, struck: leaving edit mode takes them
    /// out, which moves the row numbers.
    pub struck: usize,
    /// The tab's connection slot and the server's id of the session in it,
    /// when known.
    pub server: Option<(String, String)>,
    /// Which grid is on show: each run of the table query makes a new one.
    pub grid: Option<u64>,
    /// Which stop of the tab's trail is on show (`QueryTab::stop_id`; 0
    /// before the first look).
    pub stop: u64,
}

/// What differs from `before` to `after`, and who did it. A change that is
/// gone with the transaction's end, or else by an undo, is told as
/// `by_gone`'s: the tab doesn't say who.
pub fn changed(before: &Snapshot, after: &Snapshot, by_gone: &Who) -> Vec<(Who, TabChange)> {
    let mut out = Vec::new();
    // A row's number is not where a change is: a query run again moves it.
    // An added row is its number, its key coming only once it is inserted.
    let place = |c: &(Waiting, Option<String>, Option<String>)| {
        let key = if c.0.new_row.is_some() { Vec::new() } else { c.0.key.clone() };
        (c.0.kind, key, c.0.new_row, c.1.clone())
    };
    // Another table: its query, grid and edit mode are its own, not changes
    // to the one seen.
    if before.stop != 0 && before.stop != after.stop {
        return vec![(Who::User, TabChange::Table)];
    }
    if before.grid.zip(after.grid).is_some_and(|(a, b)| a != b) {
        out.push((Who::User, TabChange::Rerun));
    }
    for now in &after.changes {
        if before.changes.iter().any(|was| place(was) == place(now) && was.2 == now.2) {
            continue;
        }
        let (w, column, _) = now;
        let change = match w.kind {
            "delete" => TabChange::Row { key: w.key.clone(), event: RowEvent::Deleted },
            "insert" => TabChange::Row { key: w.key.clone(), event: RowEvent::Added },
            _ => TabChange::Cell { key: w.key.clone(), column: column.clone().unwrap_or_default() },
        };
        out.push((w.by.clone(), change));
    }
    let gone: Vec<_> = before.changes.iter().filter(|was| !after.changes.iter().any(|now| place(was) == place(now))).collect();
    if !gone.is_empty() && before.ends == after.ends {
        for (w, ..) in &gone {
            out.push((by_gone.clone(), TabChange::Row { key: w.key.clone(), event: RowEvent::Undone }));
        }
        // An added row taken back moves the numbers.
        if gone.iter().any(|c| c.0.kind == "insert") {
            out.push((by_gone.clone(), TabChange::RowsRemoved));
        }
    } else if !gone.is_empty() {
        let deleted_rows = gone.iter().any(|c| c.0.kind == "delete");
        let of = gone.iter().filter_map(|c| match &c.0.by {
            Who::Agent { session, .. } => Some(session.clone()),
            _ => None,
        });
        out.push((by_gone.clone(), TabChange::Ended { deleted_rows, of: of.collect() }));
    }
    if let (Some((slot, was)), Some((now_slot, is))) = (&before.server, &after.server)
        && slot == now_slot
        && was != is
    {
        out.push((Who::Jnana, TabChange::Reconnected));
    }
    for (i, part) in [QueryPart::Filter, QueryPart::Sort, QueryPart::Limit].into_iter().enumerate() {
        if before.query[i] != after.query[i] {
            out.push((Who::User, TabChange::Query(part)));
        }
    }
    if before.editing && !after.editing {
        out.push((Who::User, TabChange::EditModeOff));
        if before.struck > 0 {
            out.push((Who::User, TabChange::Done));
        }
    }
    out
}

/// One change waiting in the tab, uncommitted or not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    /// "update", "delete" or "insert".
    pub kind: &'static str,
    /// The row's number as shown, when it is shown.
    pub row: Option<usize>,
    pub key: RowKey,
    pub by: Who,
    /// An added row's number (`new3`).
    pub new_row: Option<usize>,
}

/// A table tab as an agent is told of it. Only `state_version` is always in
/// the JSON; what is empty is left out.
#[derive(Debug, Default, Clone)]
pub struct TabState {
    pub version: u64,
    /// The table on show ("public.orders"), which rows and keys are of.
    pub table: Option<String>,
    /// The tables a tab went through by foreign key, its own first, and which
    /// of them is on show; told once there is more than one.
    pub trail: Vec<String>,
    pub trail_at: usize,
    pub held_by: Option<Who>,
    pub production: bool,
    pub edit_mode: bool,
    pub uncommitted: Vec<Waiting>,
    /// What was not run, and why ("failed", "idle", "disconnected",
    /// "deadlock", "commit_unknown").
    pub not_run: Vec<Waiting>,
    pub not_run_because: Option<&'static str>,
    /// Sent with a COMMIT whose answer never came: it may be written, so it
    /// is neither uncommitted nor not run.
    pub may_have_committed: Vec<Waiting>,
    /// The cell the user is typing in: its row and column.
    pub typing: Option<(RowKey, String)>,
    /// "edit", "query" or "load".
    pub running: Option<&'static str>,
    /// `{filters, any, sort, limit, shown, more_on_server}`.
    pub query: Option<Value>,
    /// Ticked and struck rows still shown from a commit.
    pub committed_changed: usize,
    pub committed_deleted: usize,
}

impl TabState {
    /// The `tab_state` told to the agent `me`.
    pub fn json(&self, me: &str) -> Value {
        let mut out = Map::new();
        out.insert("state_version".into(), json!(self.version.to_string()));
        if let Some(table) = &self.table {
            out.insert("table".into(), json!(table));
        }
        if self.trail.len() > 1 {
            out.insert("trail".into(), json!(self.trail));
            out.insert("trail_at".into(), json!(self.trail_at));
        }
        if let Some(held) = &self.held_by {
            out.insert("held_by".into(), json!(held.told(me)));
        }
        if self.production {
            out.insert("production".into(), json!(true));
        }
        if self.edit_mode {
            out.insert("edit_mode".into(), json!(true));
        }
        if !self.uncommitted.is_empty() {
            let mut counts: BTreeMap<&str, BTreeMap<String, usize>> = BTreeMap::new();
            for w in &self.uncommitted {
                *counts.entry(w.kind).or_default().entry(w.by.told(me)).or_default() += 1;
            }
            let mut uncommitted = json!(counts);
            listed(&mut uncommitted, &self.uncommitted, me, self.running != Some("query"));
            out.insert("uncommitted".into(), uncommitted);
        }
        if !self.not_run.is_empty() {
            let mut not_run = json!({ "count": self.not_run.len() });
            if let Some(because) = self.not_run_because {
                not_run["because"] = json!(because);
            }
            listed(&mut not_run, &self.not_run, me, self.running != Some("query"));
            out.insert("not_run".into(), not_run);
        }
        if !self.may_have_committed.is_empty() {
            let mut unknown = json!({ "count": self.may_have_committed.len(), "because": "commit_unknown" });
            listed(&mut unknown, &self.may_have_committed, me, self.running != Some("query"));
            out.insert("may_have_committed".into(), unknown);
        }
        if let Some((key, column)) = &self.typing {
            out.insert("typing".into(), json!({ "key": key_json(key), "column": column }));
        }
        if let Some(running) = self.running {
            out.insert("running".into(), json!(running));
        }
        if let Some(query) = &self.query {
            out.insert("query".into(), query.clone());
        }
        let mut shown = Map::new();
        if self.committed_changed > 0 {
            shown.insert("changed".into(), json!(self.committed_changed));
        }
        if self.committed_deleted > 0 {
            shown.insert("deleted".into(), json!(self.committed_deleted));
        }
        if !shown.is_empty() {
            out.insert("committed_shown".into(), Value::Object(shown));
        }
        Value::Object(out)
    }
}

fn key_json(key: &RowKey) -> Value {
    Value::Object(key.iter().map(|(c, v)| (c.clone(), json!(v))).collect())
}

/// `rows` (one entry per row and author, at most [`LISTED`]) and `more`. A
/// row with no number isn't in the results, said once they are all there
/// (`settled`).
fn listed(into: &mut Value, changes: &[Waiting], me: &str, settled: bool) {
    let mut rows: Vec<&Waiting> = Vec::new();
    for w in changes {
        if !rows.iter().any(|r| r.key == w.key && r.row == w.row && r.new_row == w.new_row && r.by == w.by) {
            rows.push(w);
        }
    }
    let more = rows.len().saturating_sub(LISTED);
    into["rows"] = rows
        .iter()
        .take(LISTED)
        .map(|w| {
            let mut row = json!({ "key": key_json(&w.key), "by": w.by.told(me) });
            match w.row {
                Some(n) => row["row"] = json!(n),
                None if settled => row["in_results"] = json!(false),
                None => {}
            }
            row
        })
        .collect();
    if more > 0 {
        into["more"] = json!(more);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(id: &str) -> RowKey {
        vec![("id".into(), Some(id.into()))]
    }

    fn cell(id: &str) -> TabChange {
        TabChange::Cell { key: key(id), column: "total".into() }
    }

    fn bot(session: &str) -> Who {
        Who::Agent { session: session.into(), name: "Bot".into() }
    }

    #[test]
    fn open_then_edit_then_commit_is_never_refused() {
        let mut v = Versions::default();
        v.told("s");
        let keys = [key("1")];
        assert_eq!(v.check("s", Call::Edit { keys: &keys, by_number: true }, None), Ok(()));
        v.record(bot("s"), cell("1"));
        assert_eq!(v.check("s", Call::End, None), Ok(()));
        // Another session of the same name is another agent.
        v.record(bot("t"), cell("1"));
        assert!(v.check("s", Call::End, None).is_err());
        assert_eq!((bot("t").told("s"), bot("s").told("s")), ("Bot".to_string(), "you".to_string()));
    }

    #[test]
    fn only_what_matters_stops_a_call_and_the_refusal_counts_as_seen() {
        let mut v = Versions::default();
        v.told("s");
        v.record(Who::User, cell("900"));
        let keys = [key("5")];
        let edit = Call::Edit { keys: &keys, by_number: true };
        assert_eq!(v.check("s", edit, None), Ok(()), "another row");
        v.record(Who::User, cell("5"));
        assert_eq!(v.check("s", edit, None), Err(vec!["user edited id=5 (total)".to_string()]));
        assert_eq!(v.check("s", edit, None), Ok(()), "told now");
        v.record(Who::User, TabChange::Query(QueryPart::Sort));
        assert_eq!(v.check("s", edit, None), Err(vec!["sort changed".to_string()]), "numbers moved");
        v.record(Who::User, TabChange::Query(QueryPart::Sort));
        assert_eq!(v.check("s", Call::Edit { keys: &keys, by_number: false }, None), Ok(()), "a key survives a sort");
        v.record(Who::Jnana, TabChange::RolledBack);
        assert!(v.check("s", Call::Mark { keys: &keys, by_number: false }, None).is_ok(), "a mark writes nothing");
        assert!(v.check("s", edit, Some(0)).is_err(), "expect_version overrides");
        v.record(Who::User, cell("2"));
        assert!(v.check("s", Call::Read, None).is_ok());
    }

    #[test]
    fn a_session_that_never_looked_looks_first() {
        let mut v = Versions::default();
        assert!(v.check("s", Call::End, None).is_err());
        assert!(v.check("s", Call::End, None).is_ok());
    }

    /// A change gone while the transaction goes on was undone; a row taken
    /// back, or struck rows leaving at Done, move the numbers.
    #[test]
    fn an_undo_is_told_as_one_and_moved_rows_stop_numbers() {
        let insert = (Waiting { kind: "insert", row: Some(2), key: Vec::new(), by: bot("s"), new_row: Some(1) }, None, None);
        let held = |changes, ends, editing, struck| Snapshot { changes, ends, editing, struck, ..Default::default() };
        let undone = changed(&held(vec![insert.clone()], 0, true, 0), &held(Vec::new(), 0, true, 0), &Who::User);
        assert!(undone.iter().any(|(_, c)| *c == TabChange::RowsRemoved), "{undone:?}");
        assert!(!undone.iter().any(|(_, c)| matches!(c, TabChange::Ended { .. })), "{undone:?}");
        let ended = changed(&held(vec![insert], 0, true, 0), &held(Vec::new(), 1, true, 0), &Who::User);
        assert!(ended.iter().any(|(_, c)| matches!(c, TabChange::Ended { .. })), "{ended:?}");
        let done = changed(&held(Vec::new(), 1, true, 1), &held(Vec::new(), 1, false, 0), &Who::User);
        let mut v = Versions::default();
        v.told("s");
        for (who, change) in done {
            v.record(who, change);
        }
        let keys = [key("5")];
        assert!(v.check("s", Call::Mark { keys: &keys, by_number: true }, None).is_err());
        // Another server session in the same slot is a reconnect.
        let on = |slot: &str, pid: &str| Snapshot { server: Some((slot.into(), pid.into())), ..Default::default() };
        assert!(changed(&on("a", "1"), &on("a", "2"), &Who::User).iter().any(|(_, c)| *c == TabChange::Reconnected));
        assert!(changed(&on("a", "1"), &on("b", "2"), &Who::User).is_empty(), "another slot is no reconnect");
    }

    #[test]
    fn another_table_stops_every_call_until_its_rows_are_read() {
        let on = |stop| Snapshot { stop, grid: Some(stop), ..Default::default() };
        assert_eq!(changed(&on(1), &on(2), &Who::User), vec![(Who::User, TabChange::Table)]);
        let mut v = Versions::default();
        v.told("s");
        v.gave_rows("s");
        v.record(Who::User, TabChange::Table);
        let keys = [key("5")];
        let edit = Call::Edit { keys: &keys, by_number: false };
        assert!(v.check("s", edit, None).is_err());
        assert!(v.check("s", edit, None).is_err(), "sent again blind, still refused");
        assert!(v.check("s", Call::Query, None).is_err());
        assert!(v.check("s", Call::End, None).is_err());
        assert!(v.check("s", Call::Read, None).is_ok());
        v.gave_rows("s");
        assert!(v.check("s", edit, None).is_ok());
    }

    #[test]
    fn what_is_empty_is_left_out_and_rows_are_counted_and_capped() {
        assert_eq!(TabState { version: 7, ..Default::default() }.json("s"), json!({ "state_version": "7" }));
        let change = |n: usize, by: Who| Waiting { kind: "update", row: Some(n), key: key(&n.to_string()), by, new_row: None };
        let mut uncommitted: Vec<Waiting> = (0..25).map(|n| change(n, bot("s"))).collect();
        uncommitted.push(change(0, Who::User));
        let told = TabState { uncommitted, ..Default::default() }.json("s");
        assert_eq!(told["uncommitted"]["update"], json!({ "you": 25, "user": 1 }));
        assert_eq!((told["uncommitted"]["rows"].as_array().map(Vec::len), &told["uncommitted"]["more"]), (Some(20), &json!(6)));
    }
}
