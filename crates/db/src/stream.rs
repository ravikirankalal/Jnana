//! Row delivery shared by the backends: either collected into a [`ResultSet`]
//! (`run_script`) or streamed to the UI in chunks (`run_streaming`).

use std::time::{Duration, Instant};

use tokio::sync::mpsc;

use super::{Column, ResultBudget, ResultSet};

/// Rows in the first chunk: enough to fill a screen, sent as soon as they arrive.
pub const FIRST_CHUNK_ROWS: usize = 100;
/// Rows per later chunk.
pub const CHUNK_ROWS: usize = 2_000;
/// A partial chunk is flushed once it is this old, so slow fetches still paint.
const FLUSH_AFTER: Duration = Duration::from_millis(100);
/// A partial chunk is flushed once its cells' text is this long, so rows of
/// long values don't pile up before they are sent.
const CHUNK_TEXT: usize = 8 << 20;

/// One event of [`crate::Connection::run_streaming`]. `stmt` is the index of the
/// statement in the script.
#[derive(Debug)]
pub enum StreamEvent {
    /// A statement started.
    Started { stmt: usize, sql: String },
    /// The result columns; sent before the first `Rows`, also for zero rows.
    Columns { stmt: usize, columns: Vec<Column> },
    /// Row-major cells, `cells.len()` a multiple of the column count.
    Rows { stmt: usize, cells: Vec<Option<Box<str>>> },
    /// The statement finished.
    Done { stmt: usize, summary: StreamSummary },
}

#[derive(Debug, Clone)]
pub struct StreamSummary {
    pub sql: String,
    pub outcome: StreamOutcome,
    /// Server round-trip time, including fetching all delivered rows.
    pub elapsed: Duration,
    /// Time until the first rows were sent, if any were.
    pub first_rows_after: Option<Duration>,
    /// Why the statement failed, when `outcome` is an error.
    pub error_kind: Option<crate::ErrorKind>,
    /// Something to say about a statement that ran (the read-only drift it
    /// caused was restored).
    pub note: Option<String>,
    /// Whether the statement reached the server. `false` when it was
    /// refused, or not sent because the session was lost or replaced.
    pub sent: bool,
    /// Read, write or DDL, by the session's dialect at exec time.
    pub kind: crate::engine::StatementKind,
    /// What the server said about this statement, in order, read before
    /// its `Done` (never another statement's): PostgreSQL's notices;
    /// MariaDB/MySQL's SHOW WARNINGS when it reported any (severity
    /// `Warning`, `Note` or `Error`, message ending in `(Code n)`); Oracle's
    /// DBMS_OUTPUT lines (severity `OUTPUT`) once a statement enabled it.
    pub notices: Vec<Notice>,
    /// What the statement returned after its first result, in order
    /// (MariaDB/MySQL: a CALL's or a compound statement's further result
    /// sets, its closing OK, an error part-way). Their rows come here, not
    /// as `Rows` events.
    pub more: Vec<MoreResult>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamOutcome {
    Rows { count: usize, truncated: bool },
    Affected(u64),
    Error(String),
    /// The link dropped while the statement ran: it may or may not have
    /// taken effect (the driver's error; see the session's `SessionLost`).
    Unknown(String),
}

pub(crate) struct Sink<'a> {
    limit: usize,
    columns: Option<Vec<Column>>,
    rows: usize,
    truncated: bool,
    /// Collect mode: every cell. Stream mode: cells not yet sent.
    cells: Vec<Option<Box<str>>>,
    stream: Option<(&'a mpsc::Sender<StreamEvent>, usize)>,
    started: Instant,
    last_flush: Instant,
    first_rows_after: Option<Duration>,
    receiver_gone: bool,
    /// See [`Sink::set_cancelled`].
    cancelled: bool,
    /// See [`Sink::set_not_sent`].
    not_sent: bool,
    /// MySQL: the warnings the statement raised (its OK/EOF packets' count).
    warnings: u32,
    /// What the driver has to say about a statement that ran (Oracle: a
    /// unit created with compilation errors).
    note: Option<String>,
    /// MySQL: what a statement returned after its first result set (a
    /// CALL's further SELECTs, its final OK, an error part-way).
    more: Vec<MoreResult>,
    /// An error the server sent past the rows kept ([`Sink::set_late_error`]).
    late: Option<String>,
    /// The rows' own outcome, kept while that error is judged as a failure.
    shown: Option<crate::StreamOutcome>,
    /// PostgreSQL: the notices the statement raised, in order. After a
    /// user statement ran: everything the server said about it (see
    /// `UserSession::exec`).
    notices: Vec<Notice>,
    /// A query tab's run: the statement's server output (Oracle's
    /// DBMS_OUTPUT) is read right after it, before it is logged.
    reads_output: bool,
    /// MySQL: the AUTO_INCREMENT value an INSERT's reply carries (0: none).
    insert_id: u64,
    /// The room left for long values, and the column the next cell is of.
    budget: ResultBudget,
    at: usize,
    /// Stream mode: the text of the cells not yet sent.
    pending: usize,
}

/// Something the server said about a statement: a PostgreSQL notice
/// (`RAISE NOTICE`, a warning) as the server sent it, a MariaDB/MySQL
/// warning, or a line of Oracle's DBMS_OUTPUT.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// PostgreSQL: `NOTICE`, `WARNING`, `INFO`, `LOG`, `DEBUG`. MySQL:
    /// `Warning`, `Note`, `Error`. Oracle: `OUTPUT`.
    pub severity: &'static str,
    pub message: String,
    pub detail: Option<String>,
    pub hint: Option<String>,
}

/// A result after a statement's first one ([`StreamSummary::more`]).
#[derive(Debug, Clone)]
pub enum MoreResult {
    /// A result set with its own columns and rows, cut at the row limit on
    /// its own (`truncated`).
    Rows(ResultSet),
    /// An OK: rows affected (the last one ends a CALL).
    Affected(u64),
    /// The statement failed here: the results before it did arrive.
    Error(String),
    /// Jnana stopped it here, between two calls, in its own words.
    Cancelled(String),
}

impl<'a> Sink<'a> {
    pub fn collect(limit: usize) -> Self {
        Self::new(limit, None)
    }

    pub fn stream(limit: usize, tx: &'a mpsc::Sender<StreamEvent>, stmt: usize) -> Self {
        Self::new(limit, Some((tx, stmt)))
    }

    fn new(limit: usize, stream: Option<(&'a mpsc::Sender<StreamEvent>, usize)>) -> Self {
        let now = Instant::now();
        Self {
            limit,
            columns: None,
            rows: 0,
            truncated: false,
            cells: Vec::new(),
            stream,
            started: now,
            last_flush: now,
            first_rows_after: None,
            receiver_gone: false,
            cancelled: false,
            not_sent: false,
            warnings: 0,
            note: None,
            more: Vec::new(),
            late: None,
            shown: None,
            notices: Vec::new(),
            reads_output: false,
            insert_id: 0,
            budget: ResultBudget::default(),
            at: 0,
            pending: 0,
        }
    }

    /// The same sink with `budget` as its room for long values.
    pub fn holding(mut self, budget: ResultBudget) -> Self {
        self.budget = budget;
        self
    }

    /// The statement's room for long values, for a driver that gathers a
    /// later result set's cells itself.
    pub fn budget(&mut self) -> &mut ResultBudget {
        &mut self.budget
    }

    pub fn set_insert_id(&mut self, id: u64) {
        self.insert_id = id;
    }

    pub fn insert_id(&self) -> u64 {
        self.insert_id
    }

    /// The same sink, reading the statement's server output (Oracle's
    /// DBMS_OUTPUT) right after it runs (a query tab's run).
    pub fn reading_output(mut self) -> Self {
        self.reads_output = true;
        self
    }

    pub fn reads_output(&self) -> bool {
        self.reads_output
    }

    /// Replaces the notices (everything the server said, once read).
    pub fn set_notices(&mut self, notices: Vec<Notice>) {
        self.notices = notices;
    }

    /// The most rows a result may hold (later result sets are cut there too).
    pub fn limit(&self) -> usize {
        self.limit
    }

    pub fn push_more(&mut self, m: MoreResult) {
        self.more.push(m);
    }

    /// The later results, to correct what a driver's counts meant.
    pub(crate) fn more_mut(&mut self) -> &mut Vec<MoreResult> {
        &mut self.more
    }

    /// The server's error among the rows dropped past the row limit: the
    /// statement failed, though the rows kept did arrive.
    pub fn set_late_error(&mut self, error: String) {
        self.late = Some(error.clone());
        self.more.push(MoreResult::Error(error));
    }

    pub fn late_error(&self) -> Option<&str> {
        self.late.as_deref()
    }

    pub(crate) fn keep_shown(&mut self, rows: crate::StreamOutcome) {
        self.shown = Some(rows);
    }

    pub(crate) fn take_shown(&mut self) -> Option<crate::StreamOutcome> {
        self.shown.take()
    }

    /// The error a statement ended with after its first result, if it did.
    pub fn more_error(&self) -> Option<&str> {
        self.more.iter().find_map(|m| match m {
            MoreResult::Error(e) | MoreResult::Cancelled(e) => Some(e.as_str()),
            _ => None,
        })
    }

    /// Jnana stopped the statement itself and worded the error: it is told as
    /// a cancel ([`crate::ErrorKind::Cancelled`]), not as the server's.
    pub fn set_cancelled(&mut self) {
        self.cancelled = true;
    }

    /// Whether Jnana stopped it, in its first result or a later one.
    pub fn cancelled(&self) -> bool {
        self.cancelled || self.more.iter().any(|m| matches!(m, MoreResult::Cancelled(_)))
    }

    /// The driver refused the statement before sending it: it is told as
    /// not sent ([`crate::ErrorKind::Refused`]).
    pub fn set_not_sent(&mut self) {
        self.not_sent = true;
    }

    pub fn not_sent(&self) -> bool {
        self.not_sent
    }

    /// The result sets after the first one.
    pub fn more_sets(&self) -> usize {
        self.more.iter().filter(|m| matches!(m, MoreResult::Rows(_))).count()
    }

    pub fn push_notice(&mut self, n: Notice) {
        self.notices.push(n);
    }

    pub fn notices(&self) -> &[Notice] {
        &self.notices
    }

    pub fn take_notices(&mut self) -> Vec<Notice> {
        std::mem::take(&mut self.notices)
    }

    pub fn take_more(&mut self) -> Vec<MoreResult> {
        std::mem::take(&mut self.more)
    }

    /// MySQL: adds a packet's warning count.
    pub fn add_warnings(&mut self, n: u16) {
        self.warnings = self.warnings.saturating_add(u32::from(n));
    }

    pub fn warnings(&self) -> u32 {
        self.warnings
    }

    pub fn set_note(&mut self, note: String) {
        self.note = Some(note);
    }

    pub fn take_note(&mut self) -> Option<String> {
        self.note.take()
    }

    pub fn has_columns(&self) -> bool {
        self.columns.is_some()
    }

    pub fn columns(&self) -> &[Column] {
        self.columns.as_deref().unwrap_or_default()
    }

    pub async fn set_columns(&mut self, columns: Vec<Column>) {
        if let Some((tx, stmt)) = self.stream {
            if tx.send(StreamEvent::Columns { stmt, columns: columns.clone() }).await.is_err() {
                self.receiver_gone = true;
            }
        }
        self.columns = Some(columns);
        // Age partial chunks from the first row, not from the start of the call.
        self.last_flush = Instant::now();
    }

    /// Names column `i`'s type once the driver has looked it up after the
    /// rows (a Postgres type created after the session's type list was
    /// read). The result gets the name; a streamed result has already sent
    /// its columns, so it keeps the fallback name until the next run.
    pub fn retype_column(&mut self, i: usize, type_name: &str, kind: crate::ValueKind) {
        if let Some(c) = self.columns.as_mut().and_then(|cs| cs.get_mut(i)) {
            c.type_name = type_name.to_string();
            c.kind = kind;
        }
    }

    /// Whether another row may be added. Returns false (and marks the result
    /// truncated) once the limit is reached, or when the receiver went away.
    pub fn accept(&mut self) -> bool {
        if self.receiver_gone {
            return false;
        }
        if self.rows >= self.limit {
            self.truncated = true;
            return false;
        }
        true
    }

    /// The fetch stopped before the server ran out of rows.
    pub fn stopped_early(&self) -> bool {
        self.truncated || self.receiver_gone
    }

    /// Nobody reads the rows any more.
    pub fn receiver_gone(&self) -> bool {
        self.receiver_gone
    }

    pub fn push(&mut self, cell: Option<Box<str>>) {
        let cell = match self.columns.as_deref().and_then(|c| c.get(self.at)) {
            Some(column) => self.budget.hold(column, cell),
            None => cell,
        };
        self.at += 1;
        self.pending = self.pending.saturating_add(cell.as_ref().map_or(0, |c| c.len()));
        self.cells.push(cell);
    }

    pub async fn end_row(&mut self) {
        self.rows += 1;
        self.at = 0;
        // A collected row with no columns is kept as one empty cell (see
        // [`ResultSet`]); a stream says its count when it is done.
        if self.stream.is_none() && self.columns().is_empty() {
            self.cells.push(None);
        }
        if self.stream.is_some() {
            let due = if self.first_rows_after.is_none() { FIRST_CHUNK_ROWS } else { CHUNK_ROWS };
            let ncols = self.columns().len().max(1);
            if self.cells.len() / ncols >= due || self.pending >= CHUNK_TEXT || self.last_flush.elapsed() >= FLUSH_AFTER {
                self.flush().await;
            }
        }
    }

    /// Sends pending rows (stream mode).
    pub async fn flush(&mut self) {
        let Some((tx, stmt)) = self.stream else { return };
        if self.cells.is_empty() {
            return;
        }
        let cells = std::mem::take(&mut self.cells);
        let large = self.pending >= CHUNK_TEXT;
        self.pending = 0;
        self.first_rows_after.get_or_insert_with(|| self.started.elapsed());
        self.last_flush = Instant::now();
        if tx.send(StreamEvent::Rows { stmt, cells }).await.is_err() {
            self.receiver_gone = true;
        } else if large && tx.reserve().await.is_err() {
            // A large chunk: the next one is gathered only once this one has
            // left the channel (the permit is given straight back).
            self.receiver_gone = true;
        }
    }

    pub fn row_count(&self) -> usize {
        self.rows
    }

    pub fn truncated(&self) -> bool {
        self.truncated
    }

    pub fn first_rows_after(&self) -> Option<Duration> {
        self.first_rows_after
    }

    /// Collect mode: the gathered result.
    pub fn into_result_set(self) -> ResultSet {
        ResultSet { columns: self.columns.unwrap_or_default(), cells: self.cells, truncated: self.truncated }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn feed(sink: &mut Sink<'_>, n: usize) {
        sink.set_columns(vec![Column::new("a", "INT4")]).await;
        for i in 0..n {
            if !sink.accept() {
                break;
            }
            sink.push(Some(i.to_string().into()));
            sink.end_row().await;
        }
        sink.flush().await;
    }

    #[test]
    fn collects_and_truncates() {
        crate::runtime().block_on(async {
            let mut sink = Sink::collect(10);
            feed(&mut sink, 25).await;
            assert!(sink.truncated());
            let rs = sink.into_result_set();
            assert_eq!(rs.row_count(), 10);
            assert_eq!(rs.cell(9, 0), Some("9"));
        });
    }

    /// Rows written out as they come: no total for long values, and a chunk
    /// goes once its text is long, however few its rows.
    #[test]
    fn long_values_streamed_without_a_total_are_whole_and_sent_in_small_chunks() {
        crate::runtime().block_on(async {
            const VALUE: usize = 1 << 20;
            const ROWS: usize = 80;
            let (tx, mut rx) = mpsc::channel(2);
            let producer = async {
                let mut sink = Sink::stream(usize::MAX, &tx, 0).holding(ResultBudget::per_value());
                sink.set_columns(vec![Column::new("t", "TEXT")]).await;
                for _ in 0..ROWS {
                    sink.push(Some("x".repeat(VALUE).into()));
                    sink.end_row().await;
                }
                sink.flush().await;
                drop(sink);
                drop(tx);
            };
            let consumer = async {
                let (mut rows, mut largest) = (0, 0);
                while let Some(ev) = rx.recv().await {
                    if let StreamEvent::Rows { cells, .. } = ev {
                        assert!(cells.iter().all(|c| c.as_deref().is_some_and(|c| c.len() == VALUE)));
                        rows += cells.len();
                        largest = largest.max(cells.len() * VALUE);
                    }
                }
                (rows, largest)
            };
            let ((), (rows, largest)) = tokio::join!(producer, consumer);
            assert_eq!(rows, ROWS);
            assert!(largest <= CHUNK_TEXT, "{largest}");
        });
    }

    #[test]
    fn streams_first_chunk_then_big_chunks() {
        crate::runtime().block_on(async {
            let (tx, mut rx) = mpsc::channel(64);
            let producer = async {
                let mut sink = Sink::stream(5_000, &tx, 0);
                feed(&mut sink, 4_500).await;
                assert!(!sink.truncated());
                assert!(sink.first_rows_after().is_some());
                drop(sink);
                drop(tx);
            };
            let consumer = async {
                let mut sizes = Vec::new();
                while let Some(ev) = rx.recv().await {
                    match ev {
                        StreamEvent::Columns { columns, .. } => assert_eq!(columns.len(), 1),
                        StreamEvent::Rows { cells, .. } => sizes.push(cells.len()),
                        other => panic!("{other:?}"),
                    }
                }
                sizes
            };
            let ((), sizes) = tokio::join!(producer, consumer);
            assert_eq!(sizes.iter().sum::<usize>(), 4_500);
            assert_eq!(sizes[0], FIRST_CHUNK_ROWS);
            assert!(sizes.iter().all(|&n| n <= CHUNK_ROWS));
        });
    }
}
