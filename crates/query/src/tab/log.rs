//! What a tab's Activity holds (phase 29): the statement log's entries of
//! this tab's runs, the tab's own unsent and transaction rows, and the rows
//! each result returned, assembled oldest first into blocks.
//!
//! "This tab's" entries are every statement a run the tab started sent: the
//! user's and an agent's runs, paging, grid edits, and Jnana's own
//! statements around them. Each run's request carries the tab's tag
//! ([`QueryTab::activity_tag`]) and the log keeps it on every row. The log
//! keeps outcomes as words, never rows, so the tab keeps each result's first
//! rows itself, in memory, gone with the tab.
//!
//! Not here: drawing the blocks ([`super::log_ui`]), what was never sent
//! ([`super::not_sent`]), the log itself (`jnana_connections`).

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui_kit::{App, Context, EntityId, FocusHandle, ScrollHandle, SharedString, Subscription};
use jnana_activity::groups::Own;
use jnana_connections::{LogEvent, StatementLog};
use jnana_db::{ActivityEntry, Engine, Origin, TxnId};
use jnana_terminal::grid_host::MountedGrid;
use jnana_ui::sql_hl::Styles;
use jnana_ui::system::{BlockCommandMenu, BlockOpen, NoteTone, TxnEnding};

use super::not_sent::NotSentRow;
use super::{OutputBody, QueryTab};

/// Statements a tab's Activity keeps.
pub(super) const KEPT_ENTRIES: usize = 500;
/// Results whose rows are kept (older blocks keep their words).
const KEPT_RESULTS: usize = 50;
/// Rows kept of each result.
pub(super) const KEPT_ROWS: usize = 500;
/// Rows kept of each result in a table tab, however many its grid holds.
const TABLE_KEPT_ROWS: usize = 100;
/// Rows of earlier runs that were never sent.
const KEPT_PAST: usize = 200;

/// How each transaction this tab saw ended. The tab writes it when the news
/// arrives; a block reads it while drawing, so there is one copy of the fact.
pub(super) type TxnEndings = Rc<RefCell<HashMap<TxnId, TxnEnding>>>;

/// The first rows of one result. The cells are shared, never copied, with
/// every tab opened on them ([`super::opened`]).
#[derive(Clone)]
pub(super) struct KeptResult {
    pub(super) columns: Vec<jnana_db::Column>,
    pub(super) cells: Arc<Vec<Option<Box<str>>>>,
    /// Rows the result had, kept or not.
    pub(super) total: usize,
    /// How many result sets the statement returned; this is the first.
    pub(super) sets: usize,
    pub(super) source: Source,
}

impl KeptResult {
    /// How many rows are kept.
    pub(super) fn kept(&self) -> usize {
        self.cells.len() / self.columns.len().max(1)
    }

    /// Rows a test puts in Activity by hand.
    #[cfg(test)]
    pub(super) fn of(columns: Vec<jnana_db::Column>, cells: Vec<Option<Box<str>>>, total: usize) -> Self {
        let source = Source { sql: "select * from orders".into(), engine: Engine::Postgres, number: 1, name: None, agent: None, grid: None };
        Self { columns, cells: Arc::new(cells), total, sets: 1, source }
    }
}

/// Where a result came from: what a tab opened on it says and does.
#[derive(Clone)]
pub(super) struct Source {
    pub(super) sql: String,
    pub(super) engine: Engine,
    /// The statement's number in the file when it ran (1-based).
    pub(super) number: usize,
    /// The query's name then; `None`: "Statement n".
    pub(super) name: Option<SharedString>,
    pub(super) agent: Option<SharedString>,
    /// The result tab's grid the rows were taken from.
    pub(super) grid: Option<EntityId>,
}

/// What a statement's block and menu say that takes work to make: made once
/// (an entry never changes) and shared by every draw.
pub(super) struct BlockText {
    pub(super) sql: SharedString,
    pub(super) name: Option<SharedString>,
    /// The statement as "Copy statement" writes it.
    pub(super) copied: SharedString,
    /// A bound statement written with its values.
    pub(super) literal: Option<SharedString>,
}

/// A kept result's words, made once (kept rows never change).
#[derive(Default)]
pub(super) struct ResultText {
    /// The grid's spoken name, with the rows shown and whether the grid was
    /// there.
    pub(super) said: Option<(usize, bool, SharedString)>,
}

/// What drawing Activity has cost, for the headless tests of scrolling.
#[cfg(test)]
#[derive(Default)]
pub(super) struct Work {
    /// Statements coloured since the tab opened.
    pub(super) styled: std::cell::Cell<usize>,
    /// Blocks built in full by the last draw.
    pub(super) built: usize,
    /// Draws that asked for one more frame for a grid's height.
    pub(super) refits: usize,
    /// Time spent in `render_log` since the tab opened.
    pub(super) spent: std::time::Duration,
    /// Draws of the tab itself, and the time its own `render` took.
    pub(super) tabs: usize,
    pub(super) tab_spent: std::time::Duration,
}

/// A result waiting for its log entry to be read.
struct Pending {
    /// The log's last entry before its run.
    since: u64,
    sql: String,
    rows: KeptResult,
}

/// A block's identity, stable across draws.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Key {
    /// A statement of the log.
    Entry(u64),
    /// Jnana's own statements folded, by the first of them.
    Reads(u64),
    /// A row never sent: where it sits and its key.
    Unsent(u64, String),
}

/// One block, oldest first.
pub(super) enum Block<'a> {
    Entry(&'a ActivityEntry),
    /// Jnana's own statements while folded.
    Reads(Vec<&'a ActivityEntry>),
    /// `current`: the row's index among the newest run's own rows.
    Unsent { row: &'a NotSentRow, current: Option<usize> },
}

impl<'a> Block<'a> {
    /// The blocks, oldest first: the entries, the tab's rows among them by
    /// where each was written, and, unless shown, runs of Jnana's own
    /// statements folded into one by what they are (a failed or cancelled
    /// one is never folded). Of the log's fields alone, so a draw can change
    /// the others while it holds the list.
    pub(super) fn list(
        entries: &'a VecDeque<ActivityEntry>,
        past: &'a VecDeque<NotSentRow>,
        reads_open: &HashSet<u64>,
        current: &'a [NotSentRow],
        show_reads: bool,
    ) -> Vec<Block<'a>> {
        let mut rows: Vec<(&NotSentRow, Option<usize>)> =
            past.iter().map(|r| (r, None)).chain(current.iter().enumerate().map(|(ix, r)| (r, Some(ix)))).collect();
        // Stable: rows added at the same point keep the tab's order.
        rows.sort_by_key(|(r, _)| r.anchor);
        let mut rows = rows.into_iter().peekable();
        let mut out: Vec<Block<'a>> = Vec::new();
        let folds = |e: &ActivityEntry| !show_reads && e.origin == Origin::Internal && e.status.is_ok();
        for e in entries {
            while let Some((row, current)) = rows.next_if(|(r, _)| r.anchor < e.seq) {
                out.push(Block::Unsent { row, current });
            }
            if folds(e) && !reads_open.contains(&e.seq) {
                match out.last_mut() {
                    Some(Block::Reads(list)) if Own::heading_for(list[0]) == Own::heading_for(e) => list.push(e),
                    _ => out.push(Block::Reads(vec![e])),
                }
            } else {
                out.push(Block::Entry(e));
            }
        }
        out.extend(rows.map(|(row, current)| Block::Unsent { row, current }));
        out
    }

    pub(super) fn key(&self) -> Key {
        match self {
            Block::Entry(e) => Key::Entry(e.seq),
            Block::Reads(list) => Key::Reads(list[0].seq),
            Block::Unsent { row, .. } => Key::Unsent(row.anchor, row.key.to_string()),
        }
    }
}

/// Everything Activity's drawing reads from the tab. Its view compares this
/// with what it last drew, and draws again only when it differs: **whatever
/// [`QueryTab::render_log`] comes to read must be added here**, or the log
/// goes stale.
///
/// Not here: what redraws the view by itself (a grid, the find field, a
/// hover or a scroll inside the log, a theme, size or focus change).
#[derive(PartialEq)]
pub(super) struct LogFacts {
    /// Entries never change once read: their number and both ends say
    /// which they are.
    entries: (usize, Option<u64>, Option<u64>),
    /// Nor do kept rows: which statements have them.
    results: Vec<u64>,
    grids: usize,
    reads_open: HashSet<u64>,
    /// Never-sent and transaction rows, earlier runs' and the newest's.
    past: Vec<NotSentRow>,
    current: Vec<NotSentRow>,
    endings: HashMap<TxnId, TxnEnding>,
    selected: Option<Key>,
    /// The find bar: the match shown and what is searched.
    find: Option<(usize, String)>,
    /// Scrolls asked for, which only a draw carries out.
    scrolls: u64,
    show_reads: bool,
    engine: Option<Engine>,
}

impl QueryTab {
    pub(super) fn log_facts(&self, cx: &App) -> LogFacts {
        let log = &self.log;
        LogFacts {
            entries: (log.entries.len(), log.entries.front().map(|e| e.seq), log.entries.back().map(|e| e.seq)),
            results: log.results.keys().copied().collect(),
            grids: log.grids.len(),
            reads_open: log.reads_open.clone(),
            past: log.past.iter().cloned().collect(),
            current: self.not_sent.clone(),
            endings: log.endings.borrow().clone(),
            selected: log.selected.clone(),
            find: log.find.as_ref().map(|f| f.facts(cx)),
            scrolls: log.scrolls,
            show_reads: jnana_ui::AppPrefs::global(cx).is_show_internal(),
            engine: self.engine(cx),
        }
    }
}

/// The tab row's last count of the blocks, and what it was counted from.
struct Count {
    /// The entries' number and ends; the earlier rows' number, the folds
    /// opened, whether reads show, and how many blocks were seen.
    of: ((usize, Option<u64>, Option<u64>), (usize, usize, bool, usize)),
    past: Option<NotSentRow>,
    current: Vec<NotSentRow>,
    said: (usize, bool),
}

/// The state of a tab's Activity.
pub(super) struct TabLog {
    /// Oldest first.
    pub(super) entries: VecDeque<ActivityEntry>,
    /// The last log entry read.
    cursor: u64,
    /// The log's last entry when the current run began.
    pub(super) run_since: u64,
    /// The grids of the current run whose rows are kept already.
    kept_grids: HashSet<EntityId>,
    pending: Vec<Pending>,
    pub(super) results: BTreeMap<u64, KeptResult>,
    /// The grids the blocks draw, made when first drawn.
    pub(super) grids: HashMap<u64, MountedGrid>,
    /// A grid drew past its box this frame: draw once more.
    pub(super) refit: std::cell::Cell<bool>,
    /// Folds of Jnana's own statements the user opened, by their first one.
    pub(super) reads_open: HashSet<u64>,
    /// Unsent rows of earlier runs.
    pub(super) past: VecDeque<NotSentRow>,
    count: Option<Count>,
    /// Each drawn statement's and result's words, by entry.
    pub(super) texts: RefCell<HashMap<u64, Rc<BlockText>>>,
    pub(super) words: RefCell<HashMap<u64, ResultText>>,
    #[cfg(test)]
    pub(super) work: Work,
    pub(super) selected: Option<Key>,
    pub(super) focus: FocusHandle,
    pub(super) scroll: ScrollHandle,
    /// Each block's child index in the scroll container last frame.
    pub(super) items: Vec<(Key, usize)>,
    /// Blocks drawn as spacers that were on screen after all: drawn in full
    /// next frame.
    pub(super) seen: Rc<RefCell<HashSet<Key>>>,
    /// A block was scrolled to on purpose: this frame doesn't pull the view
    /// back to the foot.
    pub(super) aimed: bool,
    /// Scrolls asked for from outside a draw ([`Self::to_foot`],
    /// [`Self::to_block`]).
    scrolls: u64,
    /// Blocks built at least once, so their height is a real one.
    pub(super) measured: HashSet<Key>,
    /// Each statement's colours and whether it only reads, made once per
    /// text, engine and theme (the first field is the theme's).
    pub(super) styles: RefCell<(usize, HashMap<(Engine, SharedString), (Rc<Styles>, bool)>)>,
    /// Grids made since the tab opened: a second look makes none.
    pub(super) mounts: usize,
    /// When Activity was last brought forward, until its frame is drawn
    /// (`JNANA_TIMING`).
    pub(super) switched: Option<Instant>,
    /// When Activity last drew (`JNANA_TIMING`).
    pub(super) drew_at: Option<Instant>,
    /// The chosen block's menu as last drawn, for opening it by keyboard.
    pub(super) commands: Option<BlockCommandMenu>,
    /// The chosen block's Open, when it has one: what Enter does.
    pub(super) opener: Option<BlockOpen>,
    pub(super) find: Option<super::log_ui::Find>,
    pub(super) endings: TxnEndings,
    pub(super) _subscription: Option<Subscription>,
}

impl TabLog {
    pub(super) fn new(cx: &mut Context<QueryTab>) -> Self {
        // Bare test apps have no log; a tab then has its own rows alone.
        let subscription = StatementLog::try_global(cx).map(|log| {
            cx.subscribe(&log, |this, _, event: &LogEvent, cx| {
                match event {
                    LogEvent::Cleared => this.log.clear(),
                    LogEvent::Appended { .. } => {}
                }
                this.sync_log(cx);
                cx.notify();
            })
        });
        Self {
            entries: VecDeque::new(),
            cursor: 0,
            run_since: 0,
            kept_grids: HashSet::new(),
            pending: Vec::new(),
            results: BTreeMap::new(),
            grids: HashMap::new(),
            refit: Default::default(),
            reads_open: HashSet::new(),
            past: VecDeque::new(),
            count: None,
            texts: Default::default(),
            words: Default::default(),
            #[cfg(test)]
            work: Default::default(),
            selected: None,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            items: Vec::new(),
            seen: Default::default(),
            aimed: false,
            scrolls: 0,
            measured: HashSet::new(),
            styles: Default::default(),
            mounts: 0,
            switched: None,
            drew_at: None,
            commands: None,
            opener: None,
            find: None,
            endings: Default::default(),
            _subscription: subscription,
        }
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.pending.clear();
        self.results.clear();
        self.grids.clear();
        self.past.clear();
        self.count = None;
        self.texts.borrow_mut().clear();
        self.words.borrow_mut().clear();
        self.items.clear();
        self.seen.borrow_mut().clear();
        self.measured.clear();
        self.styles.borrow_mut().1.clear();
        self.selected = None;
        self.opener = None;
    }

    /// The next draw is at the foot.
    pub(super) fn to_foot(&mut self) {
        self.scrolls += 1;
        self.scroll.scroll_to_bottom();
    }

    /// The next draw shows the block at `ix`, and stays there.
    pub(super) fn to_block(&mut self, ix: usize) {
        self.scrolls += 1;
        self.aimed = true;
        self.scroll.scroll_to_item(ix);
    }

    /// A row of the run that just ended moves to the history of the log.
    pub(super) fn archive(&mut self, rows: impl IntoIterator<Item = NotSentRow>) {
        for mut row in rows {
            // Nothing of an earlier run is offered again from here.
            row.act = None;
            self.past.push_back(row);
        }
        while self.past.len() > KEPT_PAST {
            self.past.pop_front();
        }
    }

    /// The blocks, oldest first: entries and unsent rows in the order they
    /// happened, Jnana's own statements folded unless `show_reads` (a failed
    /// one is never folded).
    pub(super) fn blocks<'a>(&'a self, current: &'a [NotSentRow], show_reads: bool) -> Vec<Block<'a>> {
        Block::list(&self.entries, &self.past, &self.reads_open, current, show_reads)
    }

    fn resolve(&mut self) {
        let mut waiting = Vec::new();
        for p in std::mem::take(&mut self.pending) {
            let found = self.entries.iter().find(|e| e.seq > p.since && !self.results.contains_key(&e.seq) && same_statement(&e.sql, &p.sql));
            match found {
                Some(e) => {
                    self.results.insert(e.seq, p.rows);
                }
                None => waiting.push(p),
            }
        }
        let over = waiting.len().saturating_sub(KEPT_RESULTS);
        waiting.drain(..over);
        self.pending = waiting;
        while self.results.len() > KEPT_RESULTS {
            if let Some((seq, _)) = self.results.pop_first() {
                self.grids.remove(&seq);
                self.words.borrow_mut().remove(&seq);
            }
        }
    }
}

/// Whether the log's statement is the one a result came from.
fn same_statement(logged: &str, ran: &str) -> bool {
    let trim = |s: &str| s.trim().trim_end_matches(';').trim_end().to_string();
    trim(logged) == trim(ran)
}

impl QueryTab {
    /// The tag every run of this tab carries into Activity.
    pub fn activity_tag(&self) -> u64 {
        self.me.as_u64()
    }

    /// A transaction this tab's runs wrote in has ended: its blocks say so,
    /// matched by the transaction itself, never by SQL text or time.
    pub(super) fn mark_txn_ended(&mut self, txn: TxnId, ending: TxnEnding, cx: &mut Context<Self>) {
        self.log.endings.borrow_mut().insert(txn, ending);
        cx.notify();
    }

    /// How the transaction `e` ran in ended, if this tab saw it end.
    pub fn txn_ending_of(&self, e: &ActivityEntry) -> Option<TxnEnding> {
        e.txn.and_then(|txn| self.log.endings.borrow().get(&txn).copied())
    }

    /// The log's last entry now: what a run's entries come after. The
    /// user's own run also brings Activity to its foot, as their ↵ does in a
    /// Terminal; an agent's leaves a scrolled view where it is.
    pub(super) fn mark_run_start(&mut self, cx: &App) {
        if self.run_by.is_none() {
            self.log.to_foot();
        }
        self.log.run_since = StatementLog::try_global(cx).map_or(0, |log| log.read(cx).activity().last_seq());
    }

    /// Reads what the log has that the tab has not.
    pub(super) fn sync_log(&mut self, cx: &App) {
        let Some(log) = StatementLog::try_global(cx) else { return };
        let log = log.read(cx).activity().clone();
        let tag = self.activity_tag();
        let fresh: Vec<ActivityEntry> = log.since(self.log.cursor).into_iter().filter(|e| e.tab == Some(tag)).collect();
        self.log.cursor = log.last_seq();
        self.colour_logged(&fresh, cx);
        self.log.entries.extend(fresh);
        while self.log.entries.len() > KEPT_ENTRIES {
            if let Some(old) = self.log.entries.pop_front() {
                self.log.texts.borrow_mut().remove(&old.seq);
            }
        }
        self.log.resolve();
    }

    /// Keeps the first rows of each result the run returned.
    pub(super) fn keep_results(&mut self, cx: &App) {
        let most = if self.table.is_some() { TABLE_KEPT_ROWS } else { KEPT_ROWS };
        for (ix, output) in self.outputs.iter().enumerate() {
            // A stopped read's rows stay in the grid alone, as not all of it.
            let (OutputBody::Rows(table), None) = (&output.body, &output.error) else { continue };
            if !self.log.kept_grids.insert(table.entity_id()) {
                continue;
            }
            let (columns, cells, total) = table.read(cx).delegate().first_rows(most);
            let since = self.log.run_since;
            let sets = output.more.len() + 1;
            let source = Source {
                sql: output.sql.clone(),
                engine: output.engine,
                number: output.statement.unwrap_or(ix) + 1,
                name: if self.table.is_some() { Some("Rows".into()) } else { output.name.clone().map(SharedString::from) },
                agent: output.agent.clone().map(SharedString::from),
                grid: Some(table.entity_id()),
            };
            let rows = KeptResult { columns, cells: Arc::new(cells), total, sets, source };
            self.log.pending.push(Pending { since, sql: output.sql.clone(), rows });
        }
        self.sync_log(cx);
    }

    /// How many statements Activity holds, and whether any after the first
    /// `seen` failed or was refused (what the tab row says of the ones not
    /// looked at).
    pub(super) fn log_count(&mut self, seen: usize, cx: &App) -> (usize, bool) {
        self.sync_log(cx);
        let show_reads = jnana_ui::AppPrefs::global(cx).is_show_internal();
        // Kept: the tab row asks on every draw of the tab.
        let log = &self.log;
        let of = (
            (log.entries.len(), log.entries.front().map(|e| e.seq), log.entries.back().map(|e| e.seq)),
            (log.past.len(), log.reads_open.len(), show_reads, seen),
        );
        if let Some(count) = &log.count
            && count.of == of
            && count.past.as_ref() == log.past.back()
            && count.current == self.not_sent
        {
            return count.said;
        }
        let blocks = log.blocks(&self.not_sent, show_reads);
        let bad = blocks.iter().skip(seen).any(|block| match block {
            Block::Entry(e) => !e.status.is_ok(),
            Block::Unsent { row, .. } => !matches!(row.tone, NoteTone::Info),
            Block::Reads(_) => false,
        });
        let said = (blocks.len(), bad);
        drop(blocks);
        self.log.count = Some(Count { of, past: self.log.past.back().cloned(), current: self.not_sent.clone(), said });
        said
    }
}
