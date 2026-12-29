//! The metadata lane: one metadata session per connection behind a
//! scheduler with priorities, de-duplication and latest-wins slots.
//!
//! - [`MetaQueue`] is the pure queue core (unit-tested without a runtime).
//! - [`MetaScheduler`] holds it with one worker task that runs one job at a
//!   time on the metadata session, opened lazily at the first job.
//! - [`MetaTicket`] is a caller's claim on a job's result: a plain future,
//!   awaitable from any executor. Dropping it withdraws it from a queued job;
//!   a running job always runs to its end (metadata work drains, it is never
//!   aborted, so Oracle's single metadata session never desyncs).


use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::task::{Context, Poll};
use std::time::Instant;

use futures::future::BoxFuture;
use parking_lot::Mutex;
use tokio::sync::oneshot;

use crate::{ColumnInfo, DatabaseInfo, DbObject, DetailsPart, ObjectKind, Origin, PartialDetails, Plan, SchemaInfo, Tracer};

// ---------------------------------------------------------------------------
// Requests
// ---------------------------------------------------------------------------

/// How soon a metadata read is wanted: `Now` runs first; FIFO within one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum MetaPriority {
    Later,
    #[default]
    Soon,
    Now,
}

/// A reader's latest-wins slot: a new request in the slot replaces the
/// slot's queued one (see [`MetaQueue::push`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MetaSlot(u64);

impl MetaSlot {
    /// A slot no other reader has.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct MetaRequest {
    pub priority: MetaPriority,
    pub slot: Option<MetaSlot>,
    /// The result must come from a read that starts after this request (a
    /// Refresh): it shares a queued job, never one already running.
    pub fresh: bool,
}

impl MetaRequest {
    pub fn now(slot: Option<MetaSlot>) -> Self {
        Self { priority: MetaPriority::Now, slot, fresh: false }
    }

    pub fn soon() -> Self {
        Self { priority: MetaPriority::Soon, slot: None, fresh: false }
    }

    pub fn later() -> Self {
        Self { priority: MetaPriority::Later, slot: None, fresh: false }
    }

    /// See [`MetaRequest::fresh`].
    pub fn fresh(self) -> Self {
        Self { fresh: true, ..self }
    }
}

/// Why a ticket brought no result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MetaError {
    /// A later request in the same slot replaced it before it ran.
    Superseded,
    Failed(String),
}

impl std::fmt::Display for MetaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MetaError::Superseded => f.write_str("superseded by a later read"),
            MetaError::Failed(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for MetaError {}

/// What a job reads; equal keys share one job (except `Explain`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum MetaKey {
    Objects,
    /// The objects without sizes, where sizes are slow to read.
    ObjectNames,
    Columns(String, String),
    /// Every column of a schema (`None`: of every user schema).
    AllColumns(Option<String>),
    /// Every foreign key of a schema (`None`: of every user schema).
    ForeignKeys(Option<String>),
    Part(String, String, ObjectKind, DetailsPart),
    /// A table's full description (`None`: what a new one starts from).
    TableSchema(String, Option<String>),
    /// Primary keys and uniques of a schema (`None`: of every user schema).
    KeyTargets(Option<String>),
    /// A schema change's check, by its query.
    Check(String),
    /// Whether a schema already has an object of a table's name.
    NameTaken(String, String),
    Databases,
    Schemas(String),
    /// Unique: never shared.
    Explain(u64),
    Ping,
    /// The user's own code among a statement's names, by the query.
    Calls(String),
}

impl MetaKey {
    fn shareable(&self) -> bool {
        !matches!(self, MetaKey::Explain(_))
    }

    /// A unique Explain key.
    pub(crate) fn explain() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        MetaKey::Explain(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct JobId(u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct WaiterId(u64);

// ---------------------------------------------------------------------------
// The pure queue
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct Job {
    id: JobId,
    key: MetaKey,
    priority: MetaPriority,
    waiters: Vec<WaiterId>,
    running: bool,
}

/// Jobs by priority (FIFO within one, by id), the waiters of each job, and
/// each slot's queued waiter.
#[derive(Debug, Default)]
pub(crate) struct MetaQueue {
    jobs: Vec<Job>,
    /// Each slot's queued waiters: one, or several sharing one job.
    slot_queued: HashMap<MetaSlot, Vec<WaiterId>>,
    waiter_slot: HashMap<WaiterId, MetaSlot>,
    last_job: u64,
    last_waiter: u64,
}

impl MetaQueue {
    /// Adds a waiter for `key`. It shares a queued or running job with the
    /// same key (raising a queued one's priority), else a new job is
    /// queued. In a slot, it replaces the slot's queued waiter, which is
    /// returned `Superseded`; the replaced job goes when nobody else waits
    /// for it. A slot's running job is never replaced.
    pub fn push(&mut self, key: MetaKey, req: MetaRequest) -> (JobId, WaiterId, Vec<(WaiterId, MetaError)>) {
        let mut superseded = Vec::new();
        if let Some(slot) = req.slot
            && let Some(old) = self.slot_queued.get(&slot).cloned()
        {
            let same_key = old.iter().all(|&w| self.job_of(w).is_some_and(|j| j.key == key && key.shareable()));
            if !same_key {
                for w in old {
                    self.withdraw(w);
                    superseded.push((w, MetaError::Superseded));
                }
            }
        }
        self.last_waiter += 1;
        let waiter = WaiterId(self.last_waiter);
        let shared = key.shareable().then(|| self.jobs.iter_mut().find(|j| j.key == key && !(req.fresh && j.running))).flatten();
        let job = match shared {
            Some(job) => {
                job.waiters.push(waiter);
                if !job.running && req.priority > job.priority {
                    job.priority = req.priority;
                }
                (job.id, job.running)
            }
            None => {
                self.last_job += 1;
                let id = JobId(self.last_job);
                self.jobs.push(Job { id, key, priority: req.priority, waiters: vec![waiter], running: false });
                (id, false)
            }
        };
        if let Some(slot) = req.slot
            && !job.1
        {
            self.slot_queued.entry(slot).or_default().push(waiter);
            self.waiter_slot.insert(waiter, slot);
        }
        (job.0, waiter, superseded)
    }

    fn job_of(&self, waiter: WaiterId) -> Option<&Job> {
        self.jobs.iter().find(|j| j.waiters.contains(&waiter))
    }

    fn forget_slot(&mut self, waiter: WaiterId) {
        if let Some(slot) = self.waiter_slot.remove(&waiter)
            && let Some(queued) = self.slot_queued.get_mut(&slot)
        {
            queued.retain(|w| *w != waiter);
            if queued.is_empty() {
                self.slot_queued.remove(&slot);
            }
        }
    }

    /// A ticket was dropped: its waiter leaves its job. A queued job nobody
    /// waits for any more is removed before it starts; a running one keeps
    /// running.
    pub fn withdraw(&mut self, waiter: WaiterId) {
        self.forget_slot(waiter);
        let Some(at) = self.jobs.iter().position(|j| j.waiters.contains(&waiter)) else { return };
        let job = &mut self.jobs[at];
        job.waiters.retain(|w| *w != waiter);
        if job.waiters.is_empty() && !job.running {
            self.jobs.remove(at);
        }
    }

    /// The next job to run (highest priority, then oldest), now running.
    pub fn next(&mut self) -> Option<(JobId, MetaKey)> {
        let job = self
            .jobs
            .iter_mut()
            .filter(|j| !j.running)
            .max_by(|a, b| a.priority.cmp(&b.priority).then(b.id.cmp(&a.id)))?;
        job.running = true;
        let (id, key, waiters) = (job.id, job.key.clone(), job.waiters.clone());
        // A slot's job that started is no longer its queued one.
        for w in waiters {
            self.forget_slot(w);
        }
        Some((id, key))
    }

    /// `job` ended: its waiters, to deliver to.
    pub fn finish(&mut self, job: JobId) -> Vec<WaiterId> {
        match self.jobs.iter().position(|j| j.id == job) {
            Some(at) => self.jobs.remove(at).waiters,
            None => Vec::new(),
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    fn queued(&self) -> usize {
        self.jobs.iter().filter(|j| !j.running).count()
    }
}

// ---------------------------------------------------------------------------
// Backends and results
// ---------------------------------------------------------------------------

/// The one metadata session of a connection.
pub(crate) enum MetaBackend {
    Postgres(crate::engine::postgres::catalog::PgMeta),
    MySql(crate::engine::mysql::catalog::MyMeta),
    Oracle(crate::engine::oracle::catalog::OraMeta),
    /// No session: [`FakeMeta`]'s jobs never touch it.
    #[cfg(any(test, feature = "test-support"))]
    Fake,
}

impl MetaBackend {
    /// Its server session id (pid / thread / SID), read once after it opens.
    pub(crate) async fn session_id(&self, t: &Tracer) -> Option<String> {
        let rows = match self {
            MetaBackend::Postgres(m) => m.meta_query("SELECT pg_backend_pid()::text", t).await,
            MetaBackend::MySql(m) => m.meta_query("SELECT CAST(CONNECTION_ID() AS CHAR)", t).await,
            MetaBackend::Oracle(m) => m.meta_query("SELECT SYS_CONTEXT('USERENV', 'SID') FROM dual", t).await,
            #[cfg(any(test, feature = "test-support"))]
            MetaBackend::Fake => return None,
        };
        rows.ok()?.into_iter().next()?.into_iter().next().flatten()
    }

    pub(crate) async fn ping(&self) -> bool {
        match self {
            MetaBackend::Postgres(m) => m.ping().await,
            MetaBackend::MySql(m) => m.ping().await,
            MetaBackend::Oracle(m) => m.ping().await,
            #[cfg(any(test, feature = "test-support"))]
            MetaBackend::Fake => true,
        }
    }

    pub(crate) async fn close(&self) {
        match self {
            MetaBackend::Postgres(m) => m.close().await,
            MetaBackend::MySql(_) => {}
            MetaBackend::Oracle(m) => m.close().await,
            #[cfg(any(test, feature = "test-support"))]
            MetaBackend::Fake => {}
        }
    }
}

/// Databases on the server, for the "pick database" step. MySQL: its
/// databases (schemas); Oracle: the current container (`current`).
pub(crate) async fn databases(b: &MetaBackend, current: &str, t: &Tracer) -> anyhow::Result<Vec<DatabaseInfo>> {
    let rows = match b {
        MetaBackend::Postgres(m) => {
            m.meta_query(
                "SELECT datname, CASE WHEN has_database_privilege(oid, 'CONNECT') THEN pg_database_size(oid)::text END
FROM pg_database WHERE NOT datistemplate AND datallowconn ORDER BY 1",
                t,
            )
            .await?
        }
        MetaBackend::MySql(m) => {
            m.meta_query(
                "SELECT s.SCHEMA_NAME, CAST(SUM(t.DATA_LENGTH + t.INDEX_LENGTH) AS CHAR)
FROM information_schema.SCHEMATA s LEFT JOIN information_schema.TABLES t ON t.TABLE_SCHEMA = s.SCHEMA_NAME
WHERE s.SCHEMA_NAME NOT IN ('information_schema', 'performance_schema', 'mysql', 'sys')
GROUP BY s.SCHEMA_NAME ORDER BY 1",
                t,
            )
            .await?
        }
        MetaBackend::Oracle(_) => vec![vec![Some(current.to_string()), None]],
        #[cfg(any(test, feature = "test-support"))]
        MetaBackend::Fake => Vec::new(),
    };
    Ok(rows
        .into_iter()
        .filter_map(|r| {
            let name = r.first().cloned().flatten()?;
            Some(DatabaseInfo {
                current: name == current,
                size_bytes: r.get(1).cloned().flatten().and_then(|s| s.parse::<f64>().ok()).map(|f| f as i64),
                name,
            })
        })
        .collect())
}

/// Schemas of database `db` with their table and view counts, for the
/// "pick schema" step. PostgreSQL reads another database than
/// `current_db` through a short-lived connection to it (at `dial`).
pub(crate) async fn schemas(
    b: &MetaBackend,
    db: &str,
    current_db: &str,
    current_schema: Option<&str>,
    dial: &crate::connect::Dial,
    t: &Tracer,
) -> anyhow::Result<Vec<SchemaInfo>> {
    let pg_sql = "SELECT n.nspname,
       count(*) FILTER (WHERE c.relkind IN ('r', 'p', 'f'))::text,
       count(*) FILTER (WHERE c.relkind IN ('v', 'm'))::text
FROM pg_namespace n LEFT JOIN pg_class c ON c.relnamespace = n.oid
WHERE n.nspname NOT IN ('pg_catalog', 'information_schema')
  AND n.nspname NOT LIKE 'pg_toast%' AND n.nspname NOT LIKE 'pg_temp%'
GROUP BY 1 ORDER BY 1";
    let rows: Vec<Vec<Option<String>>> = match b {
        MetaBackend::Postgres(m) if db.is_empty() || db == current_db => m.meta_query(pg_sql, t).await?,
        MetaBackend::Postgres(_) => {
            use sqlx::{ConnectOptions as _, Row as _};
            let mut p = dial.resolved.clone();
            p.database = db.to_string();
            let started = Instant::now();
            let mut c = crate::engine::postgres::driver::PgSession::options(&p, &dial.endpoint)
                .connect()
                .await
                .map_err(|e| anyhow::anyhow!(crate::engine::postgres::driver::describe_error(&e)))?;
            let result = sqlx::raw_sql(pg_sql).fetch_all(&mut c).await;
            let _ = sqlx::Connection::close(c).await;
            let rows = result.map_err(|e| anyhow::anyhow!(crate::engine::postgres::driver::describe_error(&e)))?;
            t.record(Origin::Internal, &format!("-- in {db}\n{pg_sql}"), started, Ok(format!("{} rows", rows.len())));
            rows.iter()
                .map(|r| (0..3).map(|i| r.try_get_unchecked::<Option<&str>, _>(i).ok().flatten().map(str::to_string)).collect())
                .collect()
        }
        #[cfg(any(test, feature = "test-support"))]
        MetaBackend::Fake => Vec::new(),
        MetaBackend::MySql(m) => {
            let sql = format!(
                "SELECT {lit}, CAST(COALESCE(SUM(TABLE_TYPE = 'BASE TABLE'), 0) AS CHAR), CAST(COALESCE(SUM(TABLE_TYPE = 'VIEW'), 0) AS CHAR)
FROM information_schema.TABLES WHERE TABLE_SCHEMA = {lit}",
                lit = crate::engine::Dialect::quote_literal(&crate::engine::mysql::DIALECT, db, Default::default())
            );
            m.meta_query(&sql, t).await?
        }
        MetaBackend::Oracle(m) => {
            m.meta_query(
                "SELECT u.username,
       (SELECT COUNT(*) FROM all_tables t WHERE t.owner = u.username),
       (SELECT COUNT(*) FROM all_views v WHERE v.owner = u.username)
FROM all_users u WHERE u.oracle_maintained = 'N' ORDER BY 1",
                t,
            )
            .await?
        }
    };
    let num = |v: Option<&Option<String>>| v.cloned().flatten().and_then(|s| s.trim().parse::<u64>().ok()).unwrap_or(0);
    Ok(rows
        .into_iter()
        .filter_map(|r| {
            let name = r.first().cloned().flatten()?;
            Some(SchemaInfo { current: current_schema == Some(name.as_str()), tables: num(r.get(1)), views: num(r.get(2)), name })
        })
        .collect())
}

/// A job's result, shared by every waiter.
#[derive(Clone)]
pub(crate) enum MetaOutput {
    Objects(Arc<Vec<DbObject>>),
    Columns(Arc<Vec<ColumnInfo>>),
    AllColumns(Arc<Vec<crate::catalog::CatalogColumn>>),
    ForeignKeys(Arc<Vec<crate::catalog::ForeignKey>>),
    Part(Arc<PartialDetails>),
    TableSchema(Arc<crate::alter::TableSchema>),
    KeyTargets(Arc<Vec<crate::alter::KeyTarget>>),
    Check(Arc<crate::alter::CheckAnswer>),
    NameTaken(bool),
    Databases(Arc<Vec<DatabaseInfo>>),
    Schemas(Arc<Vec<SchemaInfo>>),
    Plan(Arc<Plan>),
    Ping(bool),
    Rows(Arc<Vec<Vec<Option<String>>>>),
}

/// One job's work, run on the metadata session; called again once after a
/// reopen (internal reads are idempotent).
pub(crate) type JobFn = Arc<dyn Fn(Arc<MetaBackend>) -> BoxFuture<'static, anyhow::Result<MetaOutput>> + Send + Sync>;

/// What the UI connection did, for its published state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UiEvent {
    /// A read started.
    Busy,
    /// A read ended.
    Idle,
    /// The session was found dead or closed.
    Closed,
}

/// Told every [`UiEvent`] (from the worker, outside the queue's lock).
pub(crate) type OnState = Arc<dyn Fn(UiEvent) + Send + Sync>;

/// Opens the metadata session.
pub(crate) type Opener = Arc<dyn Fn() -> BoxFuture<'static, anyhow::Result<MetaBackend>> + Send + Sync>;

type Delivery = oneshot::Sender<Result<MetaOutput, MetaError>>;

struct State {
    queue: MetaQueue,
    work: HashMap<JobId, JobFn>,
    deliver: HashMap<WaiterId, Delivery>,
    /// Shut down: nothing is admitted or dispatched any more; only the
    /// running job drains.
    closed: bool,
}

struct Shared {
    state: Mutex<State>,
    wake: tokio::sync::Notify,
    opener: Opener,
    tracer: Tracer,
    /// Logged when the session opens ("-- connect … (UI connection)").
    label: String,
    on_state: Option<OnState>,
    /// The open metadata session; only the worker replaces it.
    backend: Mutex<Option<Arc<MetaBackend>>>,
    /// A session was opened before: the next open is a reopen (Activity
    /// says "reconnected", not "connected").
    opened_before: std::sync::atomic::AtomicBool,
    /// How long one read may take ([`crate::limits::META_JOB`]).
    job_limit: Mutex<std::time::Duration>,
}

impl Shared {
    fn state(&self, e: UiEvent) {
        if let Some(f) = &self.on_state {
            f(e);
        }
    }

    /// Stops admitting and dispatching jobs: queued jobs are removed and
    /// their tickets answered "closed"; the running job drains.
    fn shut_down(&self) {
        let deliveries: Vec<Delivery> = {
            let mut st = self.state.lock();
            st.closed = true;
            let queued: Vec<JobId> = st.queue.jobs.iter().filter(|j| !j.running).map(|j| j.id).collect();
            let mut out = Vec::new();
            for id in queued {
                st.work.remove(&id);
                for w in st.queue.finish(id) {
                    out.extend(st.deliver.remove(&w));
                }
            }
            out
        };
        for d in deliveries {
            let _ = d.send(Err(MetaError::Failed("The connection was closed.".into())));
        }
        self.wake.notify_one();
    }

    fn withdraw(&self, waiter: WaiterId) {
        let mut s = self.state.lock();
        s.deliver.remove(&waiter);
        s.queue.withdraw(waiter);
        // A removed queued job takes its work with it.
        let live: std::collections::HashSet<JobId> = s.queue.jobs.iter().map(|j| j.id).collect();
        s.work.retain(|id, _| live.contains(id));
    }
}

// ---------------------------------------------------------------------------
// Tickets
// ---------------------------------------------------------------------------

/// A claim on one metadata read's result: a future resolving to the result
/// (or [`MetaError`]), awaitable from any executor. Dropping it withdraws
/// the claim; it never stops a running read.
pub struct MetaTicket<T> {
    rx: Option<oneshot::Receiver<Result<MetaOutput, MetaError>>>,
    waiter: Option<(WaiterId, Weak<Shared>)>,
    map: fn(MetaOutput) -> Option<T>,
    /// A result known when the ticket was made (an immediate failure).
    ready: Option<Result<T, MetaError>>,
}

impl<T> MetaTicket<T> {
    fn failed(e: MetaError, map: fn(MetaOutput) -> Option<T>) -> Self {
        Self { rx: None, waiter: None, map, ready: Some(Err(e)) }
    }
}

impl<T> Unpin for MetaTicket<T> {}

impl<T> Future for MetaTicket<T> {
    type Output = Result<T, MetaError>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        if let Some(r) = self.ready.take() {
            self.waiter = None;
            return Poll::Ready(r);
        }
        let Some(rx) = self.rx.as_mut() else {
            return Poll::Ready(Err(MetaError::Failed("The metadata read already ended.".into())));
        };
        match Pin::new(rx).poll(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(r) => {
                self.rx = None;
                self.waiter = None;
                let map = self.map;
                Poll::Ready(match r {
                    Ok(Ok(out)) => map(out).ok_or_else(|| MetaError::Failed("unexpected metadata result".into())),
                    Ok(Err(e)) => Err(e),
                    Err(_) => Err(MetaError::Failed("The connection was closed.".into())),
                })
            }
        }
    }
}

impl<T> Drop for MetaTicket<T> {
    fn drop(&mut self) {
        if let Some((waiter, shared)) = self.waiter.take()
            && let Some(shared) = shared.upgrade()
        {
            shared.withdraw(waiter);
        }
    }
}

// ---------------------------------------------------------------------------
// The scheduler
// ---------------------------------------------------------------------------

/// One metadata session behind a queue, with one worker.
pub(crate) struct MetaScheduler {
    shared: Arc<Shared>,
}

impl MetaScheduler {
    /// Starts the worker on the database runtime. Nothing connects until
    /// the first job.
    pub(crate) fn new(opener: Opener, tracer: Tracer, label: String, on_state: Option<OnState>) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(State { queue: MetaQueue::default(), work: HashMap::new(), deliver: HashMap::new(), closed: false }),
            wake: tokio::sync::Notify::new(),
            opener,
            tracer,
            label,
            on_state,
            backend: Mutex::new(None),
            opened_before: std::sync::atomic::AtomicBool::new(false),
            job_limit: Mutex::new(crate::limits::META_JOB.get()),
        });
        let worker = Arc::downgrade(&shared);
        crate::runtime().spawn(run_worker(worker));
        Self { shared }
    }

    /// Queues `work` under `key` and returns the caller's ticket.
    pub(crate) fn submit<T>(&self, key: MetaKey, req: MetaRequest, work: JobFn, map: fn(MetaOutput) -> Option<T>) -> MetaTicket<T> {
        let (tx, rx) = oneshot::channel();
        let superseded = {
            // Admitted before shutdown, or refused: one lock decides.
            let mut s = self.shared.state.lock();
            if s.closed {
                return MetaTicket::failed(MetaError::Failed("The connection is closed.".into()), map);
            }
            let (job, waiter, superseded) = s.queue.push(key, req);
            s.work.entry(job).or_insert(work);
            s.deliver.insert(waiter, tx);
            let superseded: Vec<(Delivery, MetaError)> =
                superseded.into_iter().filter_map(|(w, e)| s.deliver.remove(&w).map(|d| (d, e))).collect();
            let live: std::collections::HashSet<JobId> = s.queue.jobs.iter().map(|j| j.id).collect();
            s.work.retain(|id, _| live.contains(id));
            (superseded, waiter)
        };
        let (superseded, waiter) = superseded;
        for (d, e) in superseded {
            let _ = d.send(Err(e));
        }
        self.shared.wake.notify_one();
        MetaTicket { rx: Some(rx), waiter: Some((waiter, Arc::downgrade(&self.shared))), map, ready: None }
    }

    /// Jobs waiting to run (not the running one).
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn queued(&self) -> usize {
        self.shared.state.lock().queue.queued()
    }

    /// Whether the metadata session is open (the keep-alive pings only then).
    pub(crate) fn is_open(&self) -> bool {
        self.shared.backend.lock().is_some()
    }

    /// Stops taking jobs; the worker ends after the running one, and the
    /// metadata session is closed.
    pub(crate) async fn close(&self) {
        self.shared.shut_down();
        let backend = self.shared.backend.lock().take();
        if let Some(b) = backend {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(2), b.close()).await;
        }
        self.shared.state(UiEvent::Closed);
    }
}

impl Drop for MetaScheduler {
    fn drop(&mut self) {
        self.shared.shut_down();
    }
}

async fn open_backend(shared: &Shared) -> Result<Arc<MetaBackend>, String> {
    if let Some(b) = shared.backend.lock().clone() {
        return Ok(b);
    }
    let started = Instant::now();
    let again = shared.opened_before.load(std::sync::atomic::Ordering::Relaxed);
    let how = if again { crate::Opening::Again } else { crate::Opening::First };
    // Its rows say what they were for: the session id read is a server
    // check, the `-- connect` row the (re)connect.
    let opened = crate::opening(how, async {
        let opened = crate::as_own(crate::OwnKind::ServerCheck, (shared.opener)()).await.map_err(|e| format!("{e:#}"));
        crate::as_own_now(crate::OwnKind::Reconnect, || {
            shared.tracer.record(
                Origin::Internal,
                &shared.label,
                started,
                opened.as_ref().map(|_| "opened".to_string()).map_err(Clone::clone),
            )
        });
        opened
    })
    .await;
    let b = Arc::new(opened?);
    shared.opened_before.store(true, std::sync::atomic::Ordering::Relaxed);
    // Published only while the scheduler is open; one that opened during
    // shutdown is retired at once.
    let late = {
        let mut slot = shared.backend.lock();
        if shared.state.lock().closed {
            true
        } else {
            *slot = Some(b.clone());
            false
        }
    };
    if late {
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), b.close()).await;
        return Err("The connection was closed.".into());
    }
    Ok(b)
}

/// Closes the open session, if any; the next job opens a new one. The close
/// runs beside the worker, which a silent server must not hold up.
fn drop_session(shared: &Shared) {
    let Some(b) = shared.backend.lock().take() else { return };
    tokio::spawn(async move {
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), b.close()).await;
    });
    shared.state(UiEvent::Closed);
}

/// Runs one job within its limit ([`crate::limits`]): a server that does not
/// answer costs the session, never the jobs behind it.
async fn run_job(shared: &Shared, key: &MetaKey, work: &JobFn) -> Result<MetaOutput, MetaError> {
    if *key == MetaKey::Ping {
        let b = shared.backend.lock().clone();
        let alive = match b {
            Some(b) => tokio::time::timeout(crate::limits::PING.get(), b.ping()).await.unwrap_or(false),
            None => true,
        };
        if !alive {
            drop_session(shared);
        }
        return Ok(MetaOutput::Ping(alive));
    }
    let limit = *shared.job_limit.lock();
    match tokio::time::timeout(limit, read_job(shared, work)).await {
        Ok(result) => result,
        Err(_) => {
            drop_session(shared);
            Err(MetaError::Failed(format!(
                "The server didn\u{2019}t answer within {} s, so this read was given up and the UI connection closed. Try again.",
                limit.as_secs()
            )))
        }
    }
}

/// One job's read: on the open session; if it fails and the session no
/// longer answers, reopens once and runs it once more.
async fn read_job(shared: &Shared, work: &JobFn) -> Result<MetaOutput, MetaError> {
    let backend = open_backend(shared).await.map_err(MetaError::Failed)?;
    match work(backend.clone()).await {
        Ok(out) => Ok(out),
        Err(e) => {
            if backend.ping().await {
                return Err(MetaError::Failed(format!("{e:#}")));
            }
            shared.backend.lock().take();
            let backend = open_backend(shared).await.map_err(MetaError::Failed)?;
            work(backend).await.map_err(|e| MetaError::Failed(format!("{e:#}")))
        }
    }
}

/// Holds the scheduler while the worker waits (it ends with the scheduler:
/// `close` and `Drop` wake it).
struct WakeOnDrop(Arc<Shared>);

async fn run_worker(shared: Weak<Shared>) {
    loop {
        let Some(s) = shared.upgrade() else { return };
        let next = {
            let mut st = s.state.lock();
            if st.closed {
                return;
            }
            st.queue.next().map(|(id, key)| {
                let work = st.work.remove(&id);
                (id, key, work)
            })
        };
        match next {
            Some((id, key, work)) => {
                // The keep-alive is not a read the user's popover counts.
                let counted = key != MetaKey::Ping;
                if counted {
                    s.state(UiEvent::Busy);
                }
                let result = match &work {
                    // A panic ends the read, never the worker behind it.
                    Some(w) => match crate::contained("reading the database", Box::pin(run_job(&s, &key, w))).await {
                        Ok(result) => result,
                        Err(said) => {
                            drop_session(&s);
                            Err(MetaError::Failed(said))
                        }
                    },
                    None => Err(MetaError::Failed("lost job".into())),
                };
                if counted {
                    s.state(UiEvent::Idle);
                }
                let deliveries: Vec<Delivery> = {
                    let mut st = s.state.lock();
                    let waiters = st.queue.finish(id);
                    waiters.into_iter().filter_map(|w| st.deliver.remove(&w)).collect()
                };
                for d in deliveries {
                    let _ = d.send(result.clone());
                }
            }
            None => {
                // The permit of a `notify_one` sent meanwhile is kept.
                let wake = WakeOnDrop(s);
                wake.0.wake.notified().await;
            }
        }
    }
}

/// A metadata lane without a server, for headless UI tests: the real
/// queue and worker, with jobs that start (and are recorded) but answer
/// only after [`FakeMeta::release`]. So a test sees what the readers ask
/// for and how the queue holds it: at most one running job per lane.
#[cfg(any(test, feature = "test-support"))]
pub struct FakeMeta {
    scheduler: MetaScheduler,
    started: Arc<Mutex<Vec<String>>>,
    release: tokio::sync::watch::Sender<bool>,
    objects: Mutex<Vec<DbObject>>,
    /// Object lists answer at once, without waiting for a release.
    objects_ungated: std::sync::atomic::AtomicBool,
    /// Sizes are read after the names ([`FakeMeta::set_names_first`]).
    names_first: std::sync::atomic::AtomicBool,
    /// Object lists fail with this message ([`FakeMeta::fail_objects`]).
    objects_error: Arc<Mutex<Option<String>>>,
    /// Opening the session fails with this message ([`FakeMeta::fail_connect`]).
    connect_error: Arc<Mutex<Option<String>>>,
    /// The next read finds the session lost ([`FakeMeta::lose_connection`]).
    lose_next: Arc<std::sync::atomic::AtomicBool>,
    /// What [`FakeMeta::foreign_keys`] answers ([`FakeMeta::set_foreign_keys`]).
    keys: Mutex<Vec<crate::catalog::ForeignKey>>,
    /// Foreign key reads fail with this message.
    keys_error: Arc<Mutex<Option<String>>>,
    /// What the column reads answer once set ([`FakeMeta::set_columns`]).
    columns: Mutex<Option<Vec<crate::catalog::CatalogColumn>>>,
    /// Column reads fail with this message.
    columns_error: Arc<Mutex<Option<String>>>,
}

/// What a read on a lost [`FakeMeta`] session answers: the message a real
/// lost session gives.
#[cfg(any(test, feature = "test-support"))]
pub const FAKE_LOST: &str = crate::SESSION_LOST;

#[cfg(any(test, feature = "test-support"))]
impl Default for FakeMeta {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(any(test, feature = "test-support"))]
impl FakeMeta {
    pub fn new() -> Self {
        let connect_error: Arc<Mutex<Option<String>>> = Arc::default();
        let refuse = connect_error.clone();
        let opener: Opener = Arc::new(move || {
            let refused = refuse.lock().clone();
            Box::pin(async move {
                match refused {
                    Some(e) => Err(anyhow::anyhow!(e)),
                    None => Ok(MetaBackend::Fake),
                }
            })
        });
        let tracer = Tracer::new(crate::ActivityLog::default(), "fake".into(), None);
        let (release, _) = tokio::sync::watch::channel(false);
        Self {
            scheduler: MetaScheduler::new(opener, tracer, "-- connect (UI connection)".into(), None),
            started: Arc::default(),
            release,
            objects: Mutex::default(),
            objects_ungated: Default::default(),
            names_first: Default::default(),
            objects_error: Arc::default(),
            connect_error,
            lose_next: Arc::default(),
            keys: Mutex::default(),
            keys_error: Arc::default(),
            columns: Mutex::default(),
            columns_error: Arc::default(),
        }
    }

    /// How long a read may go unanswered from now on, in place of
    /// [`crate::limits::META_JOB`].
    pub fn set_job_limit(&self, limit: std::time::Duration) {
        *self.scheduler.shared.job_limit.lock() = limit;
    }

    /// The columns from now on: [`FakeMeta::list_columns`] answers its
    /// table's and [`FakeMeta::all_columns`] its schema's.
    pub fn set_columns(&self, columns: Vec<crate::catalog::CatalogColumn>) {
        *self.columns.lock() = Some(columns);
    }

    /// Column reads fail with `error` from now on (`None`: they answer
    /// again).
    pub fn fail_columns(&self, error: Option<&str>) {
        *self.columns_error.lock() = error.map(str::to_string);
    }

    /// The foreign keys from now on; a read answers those of its schema.
    pub fn set_foreign_keys(&self, keys: Vec<crate::catalog::ForeignKey>) {
        *self.keys.lock() = keys;
    }

    /// Foreign key reads fail with `error` from now on (`None`: they answer
    /// again).
    pub fn fail_foreign_keys(&self, error: Option<&str>) {
        *self.keys_error.lock() = error.map(str::to_string);
    }

    /// Object lists fail with `error` from now on (`None`: they answer
    /// again): the explorer's "couldn't load" state.
    pub fn fail_objects(&self, error: Option<&str>) {
        *self.objects_error.lock() = error.map(str::to_string);
    }

    /// The metadata session can't be opened from now on: every read fails
    /// with `error` and [`FakeMeta::is_open`] is false (`None`: it opens
    /// again at the next read). An open session is closed at once.
    pub fn fail_connect(&self, error: Option<&str>) {
        *self.connect_error.lock() = error.map(str::to_string);
        if error.is_some() && self.scheduler.shared.backend.lock().take().is_some() {
            self.scheduler.shared.state(UiEvent::Closed);
        }
    }

    /// The next read finds the connection lost: it fails with [`FAKE_LOST`]
    /// and the session closes ([`FakeMeta::is_open`] false); the read
    /// after it opens a new session.
    pub fn lose_connection(&self) {
        self.lose_next.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Whether the metadata session is open.
    pub fn is_open(&self) -> bool {
        self.scheduler.is_open()
    }

    /// What [`FakeMeta::list_objects`] answers from now on.
    pub fn set_objects(&self, objects: Vec<DbObject>) {
        *self.objects.lock() = objects;
    }

    /// Object lists answer at once from now on (the schema catalog's load
    /// on connect), while other reads still wait for [`FakeMeta::release`].
    pub fn ungate_objects(&self) {
        self.objects_ungated.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Like `Connection::list_objects`: the objects set with [`FakeMeta::set_objects`].
    pub fn list_objects(&self, r: MetaRequest) -> MetaTicket<Arc<Vec<DbObject>>> {
        let out = MetaOutput::Objects(Arc::new(self.objects.lock().clone()));
        // With names first, this is the slow read: it waits for the release.
        let ungated = self.objects_ungated.load(std::sync::atomic::Ordering::SeqCst) && !self.object_names_first();
        let at_once = ungated || self.objects_error.lock().is_some();
        self.job(MetaKey::Objects, "objects".into(), r, out, at_once, |o| match o {
            MetaOutput::Objects(v) => Some(v),
            _ => None,
        })
    }

    /// A server whose sizes are read after its names (MariaDB).
    pub fn set_names_first(&self, first: bool) {
        self.names_first.store(first, std::sync::atomic::Ordering::SeqCst);
    }

    /// Like `Connection::object_names_first`.
    pub fn object_names_first(&self) -> bool {
        self.names_first.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Like `Connection::list_object_names`.
    pub fn list_object_names(&self, r: MetaRequest) -> MetaTicket<Arc<Vec<DbObject>>> {
        let names = self.objects.lock().iter().map(|o| DbObject { row_estimate: None, size_bytes: None, ..o.clone() }).collect();
        let at_once = self.objects_ungated.load(std::sync::atomic::Ordering::SeqCst) || self.objects_error.lock().is_some();
        self.job(MetaKey::ObjectNames, "object names".into(), r, MetaOutput::Objects(Arc::new(names)), at_once, |o| match o {
            MetaOutput::Objects(v) => Some(v),
            _ => None,
        })
    }

    fn gated<T>(&self, key: MetaKey, label: String, req: MetaRequest, out: MetaOutput, map: fn(MetaOutput) -> Option<T>) -> MetaTicket<T> {
        self.job(key, label, req, out, false, map)
    }

    /// A job that is recorded when it starts and answers on release, or at
    /// once when `at_once`.
    fn job<T>(&self, key: MetaKey, label: String, req: MetaRequest, out: MetaOutput, at_once: bool, map: fn(MetaOutput) -> Option<T>) -> MetaTicket<T> {
        let started = self.started.clone();
        let rx = self.release.subscribe();
        let objects = matches!(key, MetaKey::Objects | MetaKey::ObjectNames);
        let keys_error = match key {
            MetaKey::ForeignKeys(_) => Some(self.keys_error.clone()),
            MetaKey::Columns(..) | MetaKey::AllColumns(_) => Some(self.columns_error.clone()),
            _ => None,
        };
        let (objects_error, lose_next, shared) = (self.objects_error.clone(), self.lose_next.clone(), self.scheduler.shared.clone());
        let work: JobFn = Arc::new(move |_| {
            let (started, label, out, mut rx) = (started.clone(), label.clone(), out.clone(), rx.clone());
            let failed = if lose_next.swap(false, std::sync::atomic::Ordering::SeqCst) {
                // As a dead session: closed, the next read reopens.
                if shared.backend.lock().take().is_some() {
                    shared.state(UiEvent::Closed);
                }
                Some(FAKE_LOST.to_string())
            } else if objects {
                objects_error.lock().clone()
            } else {
                keys_error.as_ref().and_then(|e| e.lock().clone())
            };
            Box::pin(async move {
                started.lock().push(label);
                if let Some(e) = failed {
                    return Err(anyhow::anyhow!(e));
                }
                if !at_once {
                    let _ = rx.wait_for(|released| *released).await;
                }
                Ok(out)
            })
        });
        self.scheduler.submit(key, req, work, map)
    }

    /// Like `Connection::table_details_part`: answers the asked part, empty.
    pub fn table_details_part(
        &self,
        schema: &str,
        name: &str,
        kind: ObjectKind,
        part: DetailsPart,
        r: MetaRequest,
    ) -> MetaTicket<Arc<PartialDetails>> {
        let details = crate::TableDetails::empty(schema, name, kind);
        let out = MetaOutput::Part(Arc::new(PartialDetails { details, parts: vec![part] }));
        let key = MetaKey::Part(schema.into(), name.into(), kind, part);
        self.gated(key, format!("{schema}.{name}"), r, out, |o| match o {
            MetaOutput::Part(p) => Some(p),
            _ => None,
        })
    }

    /// Like `Connection::list_columns`: one primary-key column `id`, or the
    /// table's of [`FakeMeta::set_columns`].
    pub fn list_columns(&self, schema: &str, table: &str, r: MetaRequest) -> MetaTicket<Arc<Vec<ColumnInfo>>> {
        let id = ColumnInfo {
            name: "id".into(),
            data_type: "integer".into(),
            nullable: false,
            primary_key: true,
            foreign_key: false,
            default: None,
            bind_type: None,
            generated: false,
            comment: None,
        };
        let columns = match &*self.columns.lock() {
            Some(all) => all.iter().filter(|(s, t, _)| s == schema && t == table).map(|(_, _, c)| c.clone()).collect(),
            None => vec![id],
        };
        let out = MetaOutput::Columns(Arc::new(columns));
        let key = MetaKey::Columns(schema.into(), table.into());
        self.gated(key, format!("{schema}.{table}"), r, out, |o| match o {
            MetaOutput::Columns(c) => Some(c),
            _ => None,
        })
    }

    /// Like `Connection::all_columns`: none until [`FakeMeta::set_columns`].
    pub fn all_columns(&self, schema: Option<&str>, r: MetaRequest) -> MetaTicket<Arc<Vec<crate::catalog::CatalogColumn>>> {
        let key = MetaKey::AllColumns(schema.map(str::to_string));
        let held = self.columns.lock().iter().flatten().filter(|(s, ..)| schema.is_none_or(|want| s == want)).cloned().collect();
        self.gated(key, format!("columns of {}", schema.unwrap_or("*")), r, MetaOutput::AllColumns(Arc::new(held)), |o| match o {
            MetaOutput::AllColumns(c) => Some(c),
            _ => None,
        })
    }

    /// Like `Connection::foreign_keys`: those of
    /// [`FakeMeta::set_foreign_keys`] (none until set).
    pub fn foreign_keys(&self, schema: Option<&str>, r: MetaRequest) -> MetaTicket<Arc<Vec<crate::catalog::ForeignKey>>> {
        let key = MetaKey::ForeignKeys(schema.map(str::to_string));
        let held = self.keys.lock().iter().filter(|k| schema.is_none_or(|s| k.from.0 == s)).cloned().collect();
        self.gated(key, format!("foreign keys of {}", schema.unwrap_or("*")), r, MetaOutput::ForeignKeys(Arc::new(held)), |o| match o {
            MetaOutput::ForeignKeys(k) => Some(k),
            _ => None,
        })
    }

    /// What the jobs that started read ("schema.name"), in order.
    pub fn started(&self) -> Vec<String> {
        self.started.lock().clone()
    }

    /// Jobs waiting behind the running one.
    pub fn queued(&self) -> usize {
        self.scheduler.queued()
    }

    /// Lets every job, running or to come, answer.
    pub fn release(&self) {
        // `send` keeps nothing while no job listens yet: a release before
        // the first job would be lost.
        self.release.send_replace(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(p: MetaPriority) -> MetaRequest {
        MetaRequest { priority: p, slot: None, fresh: false }
    }

    fn cols(t: &str) -> MetaKey {
        MetaKey::Columns("s".into(), t.into())
    }

    #[test]
    fn priority_then_fifo() {
        let mut q = MetaQueue::default();
        q.push(cols("later"), req(MetaPriority::Later));
        q.push(cols("soon1"), req(MetaPriority::Soon));
        q.push(cols("now"), req(MetaPriority::Now));
        q.push(cols("soon2"), req(MetaPriority::Soon));
        let order: Vec<MetaKey> = std::iter::from_fn(|| q.next().map(|(_, k)| k)).collect();
        assert_eq!(order, vec![cols("now"), cols("soon1"), cols("soon2"), cols("later")]);
    }

    #[test]
    fn same_key_shares_and_raises() {
        let mut q = MetaQueue::default();
        q.push(cols("a"), req(MetaPriority::Soon));
        let (j1, w1, _) = q.push(cols("b"), req(MetaPriority::Later));
        let (j2, w2, _) = q.push(cols("b"), req(MetaPriority::Now));
        assert_eq!(j1, j2);
        assert_eq!(q.next().map(|(_, k)| k), Some(cols("b")), "raised to Now");
        assert_eq!(q.finish(j1), vec![w1, w2]);
    }

    #[test]
    fn a_slot_replaces_its_queued_job() {
        let mut q = MetaQueue::default();
        let slot = Some(MetaSlot::new());
        let (_, w1, s1) = q.push(cols("a"), MetaRequest { priority: MetaPriority::Now, slot, fresh: false });
        assert!(s1.is_empty());
        let (j2, w2, s2) = q.push(cols("b"), MetaRequest { priority: MetaPriority::Now, slot, fresh: false });
        assert_eq!(s2, vec![(w1, MetaError::Superseded)]);
        assert_eq!(q.queued(), 1, "the replaced job went");
        assert_eq!(q.next(), Some((j2, cols("b"))));
        assert_eq!(q.finish(j2), vec![w2]);
    }

    #[test]
    fn a_slot_replaces_every_waiter_of_its_queued_job() {
        let mut q = MetaQueue::default();
        let slot = Some(MetaSlot::new());
        let r = MetaRequest { priority: MetaPriority::Now, slot, fresh: false };
        let (_, w1, _) = q.push(cols("a"), r);
        let (_, w2, s2) = q.push(cols("a"), r);
        assert!(s2.is_empty(), "the same read is shared");
        let (j3, _, s3) = q.push(cols("b"), r);
        assert_eq!(s3, vec![(w1, MetaError::Superseded), (w2, MetaError::Superseded)]);
        assert_eq!(q.queued(), 1, "the read of a went: nobody waits for it");
        assert_eq!(q.next(), Some((j3, cols("b"))));
    }

    #[test]
    fn a_slot_never_replaces_its_running_job() {
        let mut q = MetaQueue::default();
        let slot = Some(MetaSlot::new());
        let (j1, w1, _) = q.push(cols("a"), MetaRequest { priority: MetaPriority::Now, slot, fresh: false });
        assert_eq!(q.next(), Some((j1, cols("a"))));
        let (j2, _, s2) = q.push(cols("b"), MetaRequest { priority: MetaPriority::Now, slot, fresh: false });
        assert!(s2.is_empty(), "the running job is not replaced");
        let (_, w3, s3) = q.push(cols("c"), MetaRequest { priority: MetaPriority::Now, slot, fresh: false });
        assert_eq!(s3.len(), 1, "the queued one is");
        assert_eq!(q.finish(j1), vec![w1], "the running job delivers");
        assert_eq!(q.queued(), 1);
        let (j3, _) = q.next().unwrap();
        assert_ne!(j3, j2);
        assert_eq!(q.finish(j3), vec![w3]);
    }

    #[test]
    fn a_shared_queued_job_stays_for_its_other_waiter() {
        let mut q = MetaQueue::default();
        let slot = Some(MetaSlot::new());
        let (j1, w1, _) = q.push(cols("a"), MetaRequest { priority: MetaPriority::Now, slot, fresh: false });
        let (_, w_other, _) = q.push(cols("a"), req(MetaPriority::Soon));
        let (_, _, s) = q.push(cols("b"), MetaRequest { priority: MetaPriority::Now, slot, fresh: false });
        assert_eq!(s, vec![(w1, MetaError::Superseded)]);
        assert_eq!(q.queued(), 2, "a is still queued for the other waiter");
        let (first, _) = q.next().unwrap();
        let (second, _) = q.next().unwrap();
        let a = if first == j1 { first } else { second };
        assert_eq!(q.finish(a), vec![w_other]);
    }

    #[test]
    fn withdrawing() {
        let mut q = MetaQueue::default();
        let (_, w, _) = q.push(cols("a"), req(MetaPriority::Soon));
        q.withdraw(w);
        assert_eq!(q.queued(), 0, "the last waiter's withdrawal removes a queued job");
        assert_eq!(q.next(), None);

        let (j, w, _) = q.push(cols("b"), req(MetaPriority::Soon));
        assert!(q.next().is_some());
        q.withdraw(w);
        assert!(q.finish(j).is_empty(), "a running job keeps running and delivers to nobody");
    }

    #[test]
    fn a_fresh_request_never_joins_a_running_job() {
        let mut q = MetaQueue::default();
        let (j1, _, _) = q.push(MetaKey::Objects, req(MetaPriority::Soon));
        assert!(q.next().is_some());
        let fresh = MetaRequest { priority: MetaPriority::Soon, slot: None, fresh: true };
        let (j2, _, _) = q.push(MetaKey::Objects, fresh);
        assert_ne!(j1, j2, "a read that began before the Refresh can't answer it");
        let (j3, _, _) = q.push(MetaKey::Objects, req(MetaPriority::Soon));
        assert!(j3 == j1 || j3 == j2);
        let (j4, _, _) = q.push(MetaKey::Objects, fresh);
        assert_eq!(j4, j2, "a queued job starts later: it may be shared");
    }

    #[test]
    fn explain_keys_are_never_shared() {
        let mut q = MetaQueue::default();
        let k = MetaKey::explain();
        let (j1, _, _) = q.push(k.clone(), req(MetaPriority::Now));
        let (j2, _, _) = q.push(k, req(MetaPriority::Now));
        assert_ne!(j1, j2);
        assert_ne!(MetaKey::explain(), MetaKey::explain());
    }

    /// A read that never answers ends at its limit: the reader is told, the
    /// session goes, and the read behind it runs on a new one.
    #[test]
    fn a_read_the_server_never_answers_ends_and_the_next_one_runs() {
        crate::runtime().block_on(async {
            let fake = FakeMeta::new();
            fake.ungate_objects();
            fake.set_job_limit(std::time::Duration::from_millis(200));
            // Held: released by nobody, as from a frozen server.
            let stuck = fake.list_columns("public", "t", MetaRequest::now(None));
            let waiting = fake.list_objects(MetaRequest::soon());
            let e = stuck.await.expect_err("given up").to_string();
            assert!(e.contains("didn\u{2019}t answer"), "{e}");
            assert!(waiting.await.is_ok(), "the next read is not blocked");
            assert!(fake.is_open(), "on a session of its own");
        });
    }

    /// The fake's failure switches for the explorer's error states.
    #[test]
    fn fake_meta_fails_and_loses_on_request() {
        crate::runtime().block_on(async {
            let fake = FakeMeta::new();
            fake.ungate_objects();
            fake.release();
            assert!(fake.list_objects(MetaRequest::soon()).await.is_ok());
            assert!(fake.is_open());
            // A failed object listing; other reads still answer.
            fake.fail_objects(Some("permission denied for schema nfs"));
            let e = fake.list_objects(MetaRequest::soon()).await.expect_err("fails");
            assert_eq!(e.to_string(), "permission denied for schema nfs");
            assert!(fake.list_columns("public", "t", MetaRequest::soon()).await.is_ok());
            fake.fail_objects(None);
            assert!(fake.list_objects(MetaRequest::soon()).await.is_ok());
            // A lost connection: the next read fails and the session closes;
            // the one after reopens.
            fake.lose_connection();
            let e = fake.list_columns("public", "t", MetaRequest::soon()).await.expect_err("lost");
            assert_eq!(e.to_string(), FAKE_LOST);
            assert!(!fake.is_open());
            assert!(fake.list_objects(MetaRequest::soon()).await.is_ok());
            assert!(fake.is_open());
            // The session can't be opened.
            fake.fail_connect(Some("connection refused"));
            assert!(!fake.is_open());
            let e = fake.list_objects(MetaRequest::soon()).await.expect_err("refused");
            assert_eq!(e.to_string(), "connection refused");
            fake.fail_connect(None);
            assert!(fake.list_objects(MetaRequest::soon()).await.is_ok());
        });
    }
}
