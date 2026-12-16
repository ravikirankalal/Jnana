//! Row delivery shared by the backends: either collected into a [`ResultSet`]
//! (`run_script`) or streamed to the UI in chunks (`run_streaming`).

use std::time::{Duration, Instant};

use tokio::sync::mpsc;

use super::{Column, ResultSet};

/// Rows in the first chunk: enough to fill a screen, sent as soon as they arrive.
pub const FIRST_CHUNK_ROWS: usize = 100;
/// Rows per later chunk.
pub const CHUNK_ROWS: usize = 2_000;
/// A partial chunk is flushed once it is this old, so slow fetches still paint.
const FLUSH_AFTER: Duration = Duration::from_millis(100);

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
    /// A copy of the result for History, while within its limits.
    capture: Option<CaptureBuf>,
    /// MySQL: the warnings the statement raised (its OK/EOF packets' count).
    warnings: u32,
    /// What the driver has to say about a statement that ran (Oracle: a
    /// unit created with compilation errors).
    note: Option<String>,
    /// MySQL: what a statement returned after its first result set (a
    /// CALL's further SELECTs, its final OK, an error part-way).
    more: Vec<More>,
    /// PostgreSQL: the notices the statement raised, in order. After a
    /// user statement ran: everything the server said about it (see
    /// `UserSession::exec`).
    notices: Vec<Notice>,
    /// A query tab's run: the statement's server output (Oracle's
    /// DBMS_OUTPUT) is read right after it, before it is logged.
    reads_output: bool,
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

/// A result after a statement's first one ([`Sink::push_more`]).
#[derive(Debug)]
pub(crate) enum More {
    Rows(ResultSet),
    /// An OK packet: rows affected (the last one ends a CALL).
    Done(u64),
    Error(String),
}

/// The copy [`Sink::start_capture`] keeps.
struct CaptureBuf {
    max_rows: usize,
    max_bytes: usize,
    columns: Vec<(String, String)>,
    cells: Vec<Option<Box<str>>>,
    /// The canonical encoding's size so far.
    bytes: usize,
    over: bool,
}

/// What a capturing sink saw ([`Sink::take_capture`]).
#[derive(Debug)]
pub(crate) enum Captured {
    /// The whole result, within the limits.
    Complete(crate::history::CapturedResult),
    /// Over the row or byte limit.
    TooLarge,
    /// The fetch stopped early (the row limit, or the receiver went away).
    Incomplete,
}

impl<'a> Sink<'a> {
    /// Also keeps a copy of the result for History, up to `max_rows` rows
    /// and `max_bytes` of its encoding (past either, the copy is dropped).
    pub fn start_capture(&mut self, max_rows: usize, max_bytes: usize) {
        self.capture = Some(CaptureBuf {
            max_rows,
            max_bytes,
            columns: Vec::new(),
            cells: Vec::new(),
            bytes: crate::history::codec_header_bytes(),
            over: false,
        });
    }

    /// The captured result (`None` when not capturing).
    pub fn take_capture(&mut self) -> Option<Captured> {
        let c = self.capture.take()?;
        Some(if c.over {
            Captured::TooLarge
        } else if self.stopped_early() {
            Captured::Incomplete
        } else {
            Captured::Complete(crate::history::CapturedResult { columns: c.columns, cells: c.cells })
        })
    }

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
            capture: None,
            warnings: 0,
            note: None,
            more: Vec::new(),
            notices: Vec::new(),
            reads_output: false,
        }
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

    pub fn push_more(&mut self, m: More) {
        self.more.push(m);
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

    pub fn more_is_empty(&self) -> bool {
        self.more.is_empty()
    }

    pub fn take_more(&mut self) -> Vec<More> {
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
        if let Some(c) = &mut self.capture {
            c.bytes += columns.iter().map(crate::history::codec_column_bytes).sum::<usize>();
            c.columns = columns.iter().map(|col| (col.name.clone(), col.type_name.clone())).collect();
            if c.bytes > c.max_bytes {
                c.over = true;
            }
        }
        self.columns = Some(columns);
        // Age partial chunks from the first row, not from the start of the call.
        self.last_flush = Instant::now();
    }

    /// Names column `i`'s type once the driver has looked it up after the
    /// rows (a Postgres type created after the session's type list was
    /// read). The result and History get the name; a streamed result has
    /// already sent its columns, so it keeps the fallback name until the
    /// next run.
    pub fn retype_column(&mut self, i: usize, type_name: &str, kind: crate::ValueKind) {
        if let Some(c) = self.columns.as_mut().and_then(|cs| cs.get_mut(i)) {
            c.type_name = type_name.to_string();
            c.kind = kind;
        }
        if let Some(c) = self.capture.as_mut().and_then(|c| c.columns.get_mut(i)) {
            c.1 = type_name.to_string();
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

    pub fn push(&mut self, cell: Option<Box<str>>) {
        if let Some(c) = &mut self.capture
            && !c.over
        {
            c.bytes += crate::history::codec_cell_bytes(&cell);
            if c.bytes > c.max_bytes {
                c.over = true;
                c.cells = Vec::new();
            } else {
                c.cells.push(cell.clone());
            }
        }
        self.cells.push(cell);
    }

    pub async fn end_row(&mut self) {
        self.rows += 1;
        if let Some(c) = &mut self.capture
            && !c.over
            && self.rows > c.max_rows
        {
            c.over = true;
            c.cells = Vec::new();
        }
        if self.stream.is_some() {
            let due = if self.first_rows_after.is_none() { FIRST_CHUNK_ROWS } else { CHUNK_ROWS };
            let ncols = self.columns().len().max(1);
            if self.cells.len() / ncols >= due || self.last_flush.elapsed() >= FLUSH_AFTER {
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
        self.first_rows_after.get_or_insert_with(|| self.started.elapsed());
        self.last_flush = Instant::now();
        if tx.send(StreamEvent::Rows { stmt, cells }).await.is_err() {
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

    #[test]
    fn captures_for_history_within_limits() {
        crate::runtime().block_on(async {
            let captured = |limit: usize, max_rows: usize, max_bytes: usize, rows: usize| async move {
                let mut sink = Sink::collect(limit);
                sink.start_capture(max_rows, max_bytes);
                feed(&mut sink, rows).await;
                sink.take_capture()
            };
            let Some(Captured::Complete(r)) = captured(1_000, 10, 1 << 20, 5).await else { panic!("kept") };
            assert_eq!(r.row_count(), 5);
            assert_eq!(r.columns, [("a".to_string(), "INT4".to_string())]);
            // The byte count is the encoding's, exactly.
            let exact = r.encode().len();
            assert!(matches!(captured(1_000, 10, exact, 5).await, Some(Captured::Complete(_))));
            assert!(matches!(captured(1_000, 10, exact - 1, 5).await, Some(Captured::TooLarge)));
            assert!(matches!(captured(1_000, 10, 1 << 20, 10).await, Some(Captured::Complete(_))));
            assert!(matches!(captured(1_000, 10, 1 << 20, 11).await, Some(Captured::TooLarge)));
            assert!(matches!(captured(3, 10, 1 << 20, 5).await, Some(Captured::Incomplete)), "cut by the row limit");
            let mut plain = Sink::collect(10);
            feed(&mut plain, 2).await;
            assert!(plain.take_capture().is_none(), "not capturing");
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
