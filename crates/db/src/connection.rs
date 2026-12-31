//! A live connection: what its sessions and lanes share ([`Shared`]), the
//! [`Connection`] that owns them, and everything the app asks of it: connect,
//! the query connection pool, sessions, events, close, and the metadata reads
//! (through the scheduler).
//!
//! Not here: the session ids, backends and event types ([`crate::sessions`]),
//! session setup, cancel detection and the lane openers ([`crate::setup`]),
//! one session's state machine (`session.rs`), the pool's rules (`pool.rs`).

use super::*;
use crate::unproven;

// ---------------------------------------------------------------------------
// The connection
// ---------------------------------------------------------------------------

/// The user's code and what each object was seen to do, until a refresh.
#[derive(Default)]
pub(crate) struct CodeCache {
    /// The list of the user's code, and when it was read.
    catalog: Option<(Instant, Arc<Vec<unproven::UserCode>>)>,
    /// The list is being read again in the background.
    reloading: bool,
    /// Held while the list is read for want of one, so that a statement waits
    /// for the read under way and doesn't ask a second.
    loading: Arc<tokio::sync::Mutex<()>>,
    answers: std::collections::HashMap<(String, String), unproven::Answer>,
}

/// The error of a connect that a fault of Jnana's own ended.
pub(crate) fn internal(user: String, said: String) -> ConnectError {
    ConnectError::new(connect::Stage::SignIn { user }, connect::ConnectErrorKind::Other, said, "Try again.", "")
        .said_by(connect::Speaker::Jnana)
}

/// A dictionary row's column, empty when null.
fn cell(row: &[Option<String>], at: usize) -> String {
    row.get(at).cloned().flatten().unwrap_or_default()
}

/// A dictionary row that says when an object changed.
fn stamp(row: &[Option<String>]) -> unproven::Stamp {
    unproven::Stamp { owner: cell(row, 0), name: cell(row, 1), kind: cell(row, 2), changed: cell(row, 3) }
}

/// What every session and lane of a connection shares.
pub(crate) struct Shared {
    pub profile: ConnectionProfile,
    /// The connection's tracer: the metadata and control lanes log with it
    /// (`session: None`); sessions log with [`Tracer::for_session`] copies.
    pub tracer: Tracer,
    /// S1 when connected, for `info` of the lanes.
    pub info: ServerInfo,
    pub(crate) history: Mutex<Option<Arc<History>>>,
    /// Confirm commits as set now ([`ConnectionProfile::confirm_commits`],
    /// changed with [`Connection::set_confirm_commits`], e.g. by the
    /// terminal's Autocommit checkbox): applies from the next statement.
    pub(crate) confirm_commits: std::sync::atomic::AtomicBool,
    pub transport: parking_lot::RwLock<connect::Transport>,
    /// One reconnect (and transport re-establishment) at a time.
    pub reconnecting: tokio::sync::Mutex<()>,
    /// Why the transport could not be established again, until it is: the
    /// reason a lane that finds it down passes on (a refused SSH password).
    pub(crate) transport_failure: Mutex<Option<String>>,
    pub control: control::ControlLane,
    pub(crate) capabilities: parking_lot::RwLock<Capabilities>,
    pub ids: Arc<session::IdSource>,
    pub fanout: Fanout,
    pub clock: Arc<dyn Clock>,
    pub meta: meta::MetaScheduler,
    pub(crate) code: parking_lot::Mutex<CodeCache>,
    /// The open sessions, for lookups from inside (the connection owns them).
    pub(crate) registry: parking_lot::RwLock<Vec<std::sync::Weak<UserSession>>>,
    /// The query connection pool (see [`pool`]).
    pub pool: Mutex<pool::PoolState>,
    /// The UI connection as last published.
    pub ui: Mutex<UiConnection>,
    /// The UI connection's server id, for its Activity lines.
    pub ui_pid: PidCell,
    /// The connection, for the pool's opens and closes (set once it exists).
    pub owner: OnceLock<std::sync::Weak<Connection>>,
}

impl Shared {
    /// Whether commits wait for the user's Commit: always
    /// ([`ConnectionProfile::confirms_commits`]).
    pub(crate) fn confirms_commits(&self) -> bool {
        self.profile.confirms_commits()
    }

    pub(crate) fn transport_alive(&self) -> bool {
        self.transport.read().alive()
    }

    pub(crate) fn session(&self, id: SessionId) -> Option<Arc<UserSession>> {
        self.registry.read().iter().filter_map(std::sync::Weak::upgrade).find(|s| s.id == id)
    }

    /// Whether a session of this connection is lost and not yet back. One
    /// being closed (the pool lets a lost one go) is not coming back.
    pub(crate) fn any_lost(&self) -> bool {
        self.registry
            .read()
            .iter()
            .filter_map(std::sync::Weak::upgrade)
            .any(|s| !s.is_closing() && s.snapshot().link != Link::Connected)
    }

    pub(crate) fn lane_target(&self) -> control::LaneTarget {
        let t = self.transport.read();
        control::LaneTarget { profile: t.resolved.clone(), endpoint: t.endpoint.clone() }
    }

    pub(crate) fn capabilities(&self) -> Capabilities {
        self.capabilities.read().clone()
    }

    pub(crate) fn set_capabilities(&self, caps: Capabilities) {
        // Published under the write lock: notifications keep the writes' order.
        let mut c = self.capabilities.write();
        if *c != caps {
            *c = caps.clone();
            self.fanout.publish(ConnectionEvent::Capabilities(caps));
        }
    }

    /// Opens the control lane where it has no session ([`control::ControlLane::ensure_open`]),
    /// publishing the capabilities that follow. `false`: it couldn't.
    pub(crate) async fn open_lane(&self, tracer: &Tracer) -> bool {
        let to = self.lane_target();
        match self.control.ensure_open(&to, tracer).await {
            Ok(false) => true,
            opened => {
                let cancel = self.control.path();
                let caps = Capabilities { engine: self.profile.engine.capabilities(), cancel, session_limit: self.pool_limit() };
                self.set_capabilities(caps);
                opened.is_ok()
            }
        }
    }

    /// One cancel request for `target` through the control lane; a lane
    /// reopened on the way publishes the new capabilities.
    /// `still`: see [`control::ControlLane::cancel`].
    pub(crate) async fn cancel_with(
        &self,
        target: &control::Target,
        tracer: &Tracer,
        still: &(dyn Fn() -> bool + Send + Sync),
        sending: &tokio::sync::RwLock<()>,
    ) -> Result<(), control::CancelError> {
        let to = self.lane_target();
        let r = self.control.cancel(target, &to, tracer, still, sending).await;
        let path = self.control.path();
        let caps = Capabilities { engine: self.profile.engine.capabilities(), cancel: path, session_limit: self.pool_limit() };
        self.set_capabilities(caps);
        r.map(|_| ())
    }

    /// The pool's limit now.
    pub(crate) fn pool_limit(&self) -> u8 {
        self.pool.lock().core.limit()
    }

    /// Updates the UI connection's state with `f` and publishes it.
    pub(crate) fn set_ui(&self, f: impl FnOnce(&mut UiConnection)) {
        let mut ui = self.ui.lock();
        let before = ui.clone();
        f(&mut ui);
        if *ui != before {
            self.fanout.publish(ConnectionEvent::UiConnection(ui.clone()));
        }
    }

    /// An early-stopped fetch's cancel (errors are logged by the lane).
    pub(crate) async fn cancel_target(&self, target: &control::Target, tracer: &Tracer) {
        // Awaited inside the fetch it stops: that statement is still the one.
        // Sent while its statement is still being answered: nothing waits.
        let _ = self.cancel_with(target, tracer, &|| true, &tokio::sync::RwLock::new(())).await;
    }

    /// Records a user statement's run in History (queued; written in the
    /// background): the run itself (what ran, its outcome, who ran and
    /// named it), never its result's rows.
    pub(crate) fn record_history(
        self: &Arc<Self>,
        stmt: &str,
        class: StatementClass,
        elapsed: Duration,
        outcome: &StreamOutcome,
        status: &Result<String, String>,
        agent: Option<AgentNote>,
        sent: Option<history::SentRun>,
    ) {
        let history = self.history.lock().clone();
        let Some(history) = history else { return };
        let (ok, summary) = match status {
            Ok(s) => (true, s.clone()),
            Err(e) => (false, e.lines().next().unwrap_or_default().to_string()),
        };
        let rows = match outcome {
            StreamOutcome::Rows { count, .. } => Some(*count as u64),
            StreamOutcome::Affected(n) => Some(*n),
            StreamOutcome::Error(_) | StreamOutcome::Unknown(_) => None,
        };
        let run = history::NewRun {
            elapsed,
            rows,
            ok,
            summary,
            affected: match outcome {
                StreamOutcome::Affected(n) => Some(*n),
                _ => None,
            },
            error: status.as_ref().err().cloned(),
            ..self.new_run(stmt, class, agent)
        };
        // History is a convenience: queued, never failing the statement.
        match sent {
            Some(sent) => sent.finish(run),
            None => {
                history.record_run(run);
            }
        }
    }

    /// The statement about to be sent, held until its outcome is recorded,
    /// so that quitting meanwhile still records it. `None`: no History.
    pub(crate) fn history_sent(&self, stmt: &str, class: StatementClass, agent: Option<AgentNote>) -> Option<history::SentRun> {
        let history = self.history.lock().clone()?;
        Some(history.sent(self.new_run(stmt, class, agent)))
    }

    /// What is known of a run before it ends.
    fn new_run(&self, stmt: &str, class: StatementClass, agent: Option<AgentNote>) -> history::NewRun {
        let mut run = history::NewRun {
            connection: self.profile.id,
            engine: Some(self.profile.engine),
            sql: stmt.trim().to_string(),
            at: chrono::Local::now(),
            source: RUN_SOURCE.try_with(Clone::clone).unwrap_or(history::RunSource::Unknown),
            class: Some(class),
            ..Default::default()
        };
        if let Some(n) = current_run_name() {
            run.name = Some(n.name);
            run.named_by = Some(n.by);
            run.name_was = n.was;
            run.reason = n.reason;
        }
        // The agent's run (phase 17): its registered name and its code step.
        if let Some(a) = agent {
            run.agent_name = a.agent_name.map(|n| n.to_string());
            run.code = a.code;
        }
        run
    }

    /// The columns of one table or view, on the metadata lane.
    pub(crate) fn list_columns(&self, schema: &str, table: &str, r: MetaRequest) -> MetaTicket<Arc<Vec<ColumnInfo>>> {
        let (s, n) = (schema.to_string(), table.to_string());
        let tracer = self.tracer.clone();
        let work: meta::JobFn = Arc::new(move |b| {
            let (s, n, t) = (s.clone(), n.clone(), tracer.clone());
            Box::pin(async move {
                let v = match &*b {
                    meta::MetaBackend::Postgres(m) => m.list_columns(&s, &n, &t).await,
                    meta::MetaBackend::MySql(m) => m.list_columns(&s, &n, &t).await,
                    meta::MetaBackend::Oracle(m) => m.list_columns(&s, &n, &t).await,
                    #[cfg(any(test, feature = "test-support"))]
                    meta::MetaBackend::Fake => Ok(Vec::new()),
                }?;
                Ok(meta::MetaOutput::Columns(Arc::new(v)))
            })
        });
        self.meta.submit(meta::MetaKey::Columns(schema.into(), table.into()), r, work, |o| match o {
            meta::MetaOutput::Columns(v) => Some(v),
            _ => None,
        })
    }

    /// Re-establishes the transport when it is down (a dead tunnel), under
    /// the caller's `reconnecting` lock. Direct connections run the Reach
    /// and TLS stages again, as a reconnect always did; an additional session
    /// (`reuse_direct`) keeps a direct transport as it is.
    pub(crate) async fn ensure_transport(
        &self,
        reuse_direct: bool,
        progress: &(dyn Fn(Stage, StageState) + Send + Sync),
    ) -> Result<(), ConnectError> {
        let has_tunnel = self.transport.read().tunnel.is_some();
        if (has_tunnel || reuse_direct) && self.transport_alive() {
            // Beside a tunnel whose last hop says nothing, a second one is
            // built for the new session and those after it.
            let asked = self.transport.read().tunnel.as_ref().map(|t| t.answers());
            let silent = match asked {
                Some(answer) => !answer.await,
                None => false,
            };
            if !silent {
                return Ok(());
            }
        }
        // The profile is as it was when the connection opened: a secret kept
        // since (typed at that sign-in, or a later one) goes into it.
        let kept = self.transport.read().tunnel.as_ref().map(|t| t.kept.clone()).unwrap_or_default();
        let mut profile = self.profile.clone();
        if let Some(ssh) = profile.ssh.as_mut() {
            kept.iter().for_each(|worked| {
                crate::ssh::keep_ssh_secret(ssh, worked);
            });
        }
        let mut t = connect::establish_transport(&profile, progress)
            .await
            .inspect_err(|e| *self.transport_failure.lock() = Some(e.to_string()))?;
        *self.transport_failure.lock() = None;
        if let Some(tunnel) = t.tunnel.as_mut() {
            for worked in kept {
                if !tunnel.kept.iter().any(|newer| newer.hop == worked.hop) {
                    tunnel.kept.push(worked);
                }
            }
        }
        let old = std::mem::replace(&mut *self.transport.write(), t);
        // Nobody else's session is closed for a new one.
        if let Some(tunnel) = old.tunnel {
            tunnel.retire();
            // The control session went through it.
            self.control.drop_session();
        }
        Ok(())
    }

    /// Oracle `EXPLAIN PLAN` on the metadata lane (a `Now` job, never shared).
    /// `schema`: the tab session's current schema, so unqualified names
    /// resolve as they would in the tab.
    /// The statements that read by their words and can't be proven to only
    /// read where the session may only read ([`crate::unproven`]), each with
    /// why. `schema`: the session's current one. A lookup that fails proves
    /// nothing.
    pub(crate) async fn unproven_reads(&self, statements: &[String], schema: Option<&str>) -> Vec<unproven::HiddenWrite> {
        let engine = self.profile.engine;
        let schema = schema.map(str::to_string).unwrap_or_else(|| match engine {
            Engine::Oracle => self.profile.user.to_uppercase(),
            _ => String::new(),
        });
        let mut out = Vec::new();
        for statement in statements {
            if crate::safety::classify(statement, engine) != StatementClass::Read {
                continue;
            }
            let why = match self.why_not_a_read(statement, &schema).await {
                Ok(why) => why,
                Err(e) => Some(format!("Jnana couldn’t check what this statement calls ({e}), so it may change data.")),
            };
            if let Some(why) = why {
                out.push(unproven::HiddenWrite { statement: statement.clone(), why });
            }
        }
        out
    }

    async fn why_not_a_read(&self, statement: &str, schema: &str) -> Result<Option<String>, meta::MetaError> {
        let engine = self.profile.engine;
        // What its words alone decide asks nothing. Not a judgement with an
        // empty list: that called another schema's package a method.
        if let Some(why) = unproven::by_words_alone(statement, engine) {
            return Ok(Some(why));
        }
        if engine == Engine::MySql {
            return Ok(None);
        }
        let catalog = self.user_catalog().await?;
        let reached = match unproven::judge(statement, engine, schema, &catalog) {
            unproven::Judgement::Read => return Ok(None),
            unproven::Judgement::Write(why) => return Ok(Some(why)),
            unproven::Judgement::Look(reached) => reached,
        };
        self.forget_changed(&reached).await?;
        for call in reached {
            let key = (call.object.owner.clone(), call.object.name.clone());
            let root = call.object.clone();
            let known = self.code.lock().answers.get(&key).map(|a| a.verdict.clone());
            let verdict = match known {
                Some(verdict) => verdict,
                None => {
                    let answer = self.follow(call.object, &catalog).await?;
                    let verdict = answer.verdict.clone();
                    self.code.lock().answers.insert(key, answer);
                    verdict
                }
            };
            if let Some(opaque) = verdict {
                return Ok(Some(unproven::words_of(&call.written, &root, &opaque)));
            }
        }
        Ok(None)
    }

    /// Drops the remembered answers for `reached` that something changed
    /// under, by one read of when their objects last changed.
    async fn forget_changed(&self, reached: &[unproven::Reached]) -> Result<(), meta::MetaError> {
        let remembered: Vec<((String, String), unproven::Answer)> = {
            let code = self.code.lock();
            reached
                .iter()
                .filter_map(|call| {
                    let key = (call.object.owner.clone(), call.object.name.clone());
                    code.answers.get(&key).map(|answer| (key, answer.clone()))
                })
                .collect()
        };
        let mut objects: Vec<(String, String)> = remembered.iter().flat_map(|(_, a)| a.objects.iter().cloned()).collect();
        objects.sort();
        objects.dedup();
        let mut now = Vec::new();
        for chunk in objects.chunks(900) {
            now.extend(self.dictionary(unproven::stamps_sql(chunk)).await?.iter().map(|r| stamp(r)));
        }
        let mut code = self.code.lock();
        for (key, answer) in remembered {
            if !answer.holds(&now) {
                code.answers.remove(&key);
            }
        }
        Ok(())
    }

    /// The user's code. A list older than [`unproven::LIST_AGE`] is used
    /// while it is read again in the background. A statement waits for the
    /// read when there is none, or the one held is older than
    /// [`unproven::LIST_OLD`]; a read that fails, or takes longer than a
    /// metadata job may, proves nothing.
    async fn user_catalog(&self) -> Result<Arc<Vec<unproven::UserCode>>, meta::MetaError> {
        let held = {
            let mut code = self.code.lock();
            let held = code.catalog.clone().map(|(read, catalog)| (unproven::list_use(read.elapsed()), catalog));
            let held = held.filter(|(wanted, _)| *wanted != unproven::ListUse::Wait);
            let reload = held.as_ref().is_some_and(|(wanted, _)| *wanted == unproven::ListUse::AndReadAgain) && !code.reloading;
            code.reloading |= reload;
            held.map(|(_, catalog)| (catalog, reload))
        };
        let Some((catalog, reload)) = held else {
            let loading = self.code.lock().loading.clone();
            let _one = loading.lock().await;
            // Read while this one waited.
            let read = self.code.lock().catalog.clone();
            return match read {
                Some((when, catalog)) if unproven::list_use(when.elapsed()) != unproven::ListUse::Wait => Ok(catalog),
                _ => self.read_catalog().await,
            };
        };
        if reload {
            match self.owner.get().and_then(std::sync::Weak::upgrade) {
                Some(connection) => {
                    crate::spawn(async move {
                        if let Err(e) = connection.shared.read_catalog().await {
                            log::warn!("reading the user's code again: {e}");
                        }
                        connection.shared.code.lock().reloading = false;
                    });
                }
                None => self.code.lock().reloading = false,
            }
        }
        Ok(catalog)
    }

    async fn read_catalog(&self) -> Result<Arc<Vec<unproven::UserCode>>, meta::MetaError> {
        let rows = self.dictionary(unproven::catalog_sql(self.profile.engine)).await?;
        let mut found: Vec<unproven::UserCode> = rows
            .iter()
            .map(|r| unproven::UserCode {
                owner: cell(r, 0),
                name: cell(r, 1),
                kind: cell(r, 2),
                target: r.get(3).cloned().flatten().zip(r.get(4).cloned().flatten()),
            })
            .collect();
        // A synonym for a view counts where the view calls something.
        let views: std::collections::HashSet<(String, String)> = found
            .iter()
            .filter(|c| c.kind == "VIEW" && c.target.is_none())
            .map(|c| (c.owner.clone(), c.name.clone()))
            .collect();
        found.retain(|c| c.kind != "VIEW" || c.target.as_ref().is_none_or(|t| views.contains(t)));
        let catalog = Arc::new(found);
        self.code.lock().catalog = Some((Instant::now(), catalog.clone()));
        Ok(catalog)
    }

    /// What `root` reaches, all levels, and whether all of it only reads.
    async fn follow(&self, root: unproven::Object, catalog: &[unproven::UserCode]) -> Result<unproven::Answer, meta::MetaError> {
        let mut walk = unproven::Walk::new(root);
        let (mut read, mut stamps) = (Vec::new(), Vec::new());
        while let Some(batch) = walk.next_batch() {
            let references: Vec<unproven::Reference> = self
                .dictionary(unproven::references_sql(&batch))
                .await?
                .iter()
                .map(|r| unproven::Reference {
                    from: cell(r, 0),
                    owner: cell(r, 1),
                    name: cell(r, 2),
                    kind: cell(r, 3),
                    link: !cell(r, 4).is_empty(),
                    supplied: cell(r, 5) == "Y",
                })
                .collect();
            let objects = walk.expand(batch, &references);
            let mut units: Vec<unproven::Unit> = Vec::new();
            read.extend(objects.iter().map(|o| (o.owner.clone(), o.name.clone())));
            for line in self.dictionary(unproven::source_sql(&objects)).await?.iter() {
                let (owner, name, kind, text) = (cell(line, 0), cell(line, 1), cell(line, 2), cell(line, 3));
                if kind.starts_with(unproven::STAMP) {
                    stamps.push(stamp(line));
                    continue;
                }
                match units.last_mut().filter(|u| u.owner == owner && u.name == name && u.kind == kind) {
                    Some(unit) => unit.text.push_str(&text),
                    None => units.push(unproven::Unit { owner, name, kind, text }),
                }
            }
            walk.read(&objects, &units, catalog);
        }
        Ok(unproven::Answer::new(walk.verdict(), read, stamps))
    }

    async fn dictionary(&self, sql: String) -> Result<Arc<Vec<Vec<Option<String>>>>, meta::MetaError> {
        let tracer = self.tracer.clone();
        let key = meta::MetaKey::Calls(sql.clone());
        let work: meta::JobFn = Arc::new(move |b| {
            let (tracer, sql) = (tracer.clone(), sql.clone());
            Box::pin(async move {
                let rows = match &*b {
                    meta::MetaBackend::Oracle(m) => m.meta_query(&sql, &tracer).await?,
                    meta::MetaBackend::Postgres(m) => m.meta_query(&sql, &tracer).await?,
                    _ => Vec::new(),
                };
                Ok(meta::MetaOutput::Rows(Arc::new(rows)))
            })
        });
        let map: fn(meta::MetaOutput) -> Option<Arc<Vec<Vec<Option<String>>>>> = |o| match o {
            meta::MetaOutput::Rows(rows) => Some(rows),
            _ => None,
        };
        // Never an answer from a read that began before this one was asked.
        self.meta.submit(key, MetaRequest::now(None).fresh(), work, map).await
    }

    pub(crate) async fn oracle_explain(&self, stmt: &str, schema: Option<String>) -> Result<Arc<Plan>, meta::MetaError> {
        let tracer = self.tracer.clone();
        let stmt = stmt.to_string();
        let work: meta::JobFn = Arc::new(move |b| {
            let (tracer, stmt, schema) = (tracer.clone(), stmt.clone(), schema.clone());
            Box::pin(async move {
                match &*b {
                    meta::MetaBackend::Oracle(m) => {
                        m.explain(&stmt, schema.as_deref(), &tracer).await.map(|p| meta::MetaOutput::Plan(Arc::new(p)))
                    }
                    _ => anyhow::bail!("EXPLAIN PLAN is Oracle's"),
                }
            })
        });
        let map: fn(meta::MetaOutput) -> Option<Arc<Plan>> = |o| match o {
            meta::MetaOutput::Plan(p) => Some(p),
            _ => None,
        };
        self.meta.submit(meta::MetaKey::explain(), MetaRequest::now(None), work, map).await
    }
}

/// A live connection: one transport (resolved profile, SSH tunnel, TLS),
/// a control lane that carries only cancel, a metadata lane (one session
/// behind a scheduler), and 1..=limit user sessions (S1 opened at connect).
/// `Send + Sync`; share it as `Arc<Connection>`.
pub struct Connection {
    pub profile: ConnectionProfile,
    /// S1's server details at connect.
    pub info: ServerInfo,
    /// See [`Connection::signin_literal_style`].
    signin: (crate::LiteralStyle, Option<crate::sql::ServerSettings>),
    pub tracer: Tracer,
    pub(crate) shared: Arc<Shared>,
    pub(crate) sessions: parking_lot::RwLock<Vec<Arc<UserSession>>>,
    /// One `open_session` at a time; `true` once `close` began (an open
    /// under way then ends, see `close_wanted`).
    pub(crate) opening: tokio::sync::Mutex<bool>,
    /// `true` once [`Connection::close`] was asked for: an open under way
    /// gives up.
    pub(crate) close_wanted: tokio::sync::watch::Sender<bool>,
    /// The lanes' keep-alive.
    pub(crate) upkeep: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// Closes idle query connections.
    pub(crate) reaper: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// Terminal tabs' own connections (outside the pool's limit).
    pub(crate) terminals: parking_lot::RwLock<Vec<Arc<UserSession>>>,
    /// Terminal ids taken by opens under way (not in `terminals` yet), so
    /// two opens at once never pick the same id.
    pub(crate) terminals_opening: parking_lot::Mutex<Vec<SessionId>>,
}

/// Jnana's first reads on a new session, each with an end. A read that does
/// not answer leaves the session mid-statement, so the caller drops it; one
/// the server refuses only leaves the value unknown.
async fn first_reads(user: &UserSession) -> Result<(), ConnectError> {
    let limit = limits::SESSION_STEP.get();
    let profile = &user.shared.profile;
    let schema = opening(Opening::First, as_own(OwnKind::ServerCheck, user.refresh_current_schema()));
    // The read has its own end (`own_exec`): no answer is told by the flag.
    let _ = schema.await;
    if user.read_unanswered() {
        return Err(not_answering(profile, "Reading its current schema", limit));
    }
    // Oracle: DBMS_OUTPUT on, so a block's PUT_LINE shows in the tab.
    let output = opening(Opening::First, as_own(OwnKind::RestoreSettings, user.enable_tab_output()));
    tokio::time::timeout(limit, output).await.map_err(|_| not_answering(profile, "Turning on DBMS_OUTPUT", limit))
}

/// The connect error of a new session that did not answer `what`.
fn not_answering(profile: &ConnectionProfile, what: &str, limit: Duration) -> ConnectError {
    ConnectError::new(
        connect::Stage::Open { target: profile.database.clone() },
        connect::ConnectErrorKind::Timeout,
        "The new session didn’t answer.",
        format!("{what} took longer than {} s. Try again.", limit.as_secs()),
        "",
    )
    .said_by(connect::Speaker::Jnana)
}

/// The session's link, for the status dot.
pub type SessionStatus = Link;

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Connection>();
    assert_send_sync::<ActivityLog>();
};

/// How long [`Connection::close`] lets runs drain before it closes sockets.
pub(crate) const CLOSE_DRAIN: Duration = Duration::from_secs(5);

impl Connection {
    /// [`Connection::connect_staged`] without progress reports.
    pub async fn open(profile: ConnectionProfile, log: ActivityLog) -> Result<Arc<Self>> {
        Self::connect_staged(profile, log, |_, _| {}).await.map_err(|e| anyhow::anyhow!(e))
    }

    /// Connects stage by stage: `Reach(host:port) → Tunnel (per SSH hop, then
    /// the forward) → TLS → SignIn(user) → Open(database)`, reporting each
    /// stage through `progress`, for session S1 (with its setup, checks and
    /// upkeep). Then opens the control lane and decides the cancel
    /// capability, without stages; a lane failure is not fatal. The
    /// metadata session opens at the first metadata read.
    pub async fn connect_staged(
        profile: ConnectionProfile,
        log: ActivityLog,
        progress: impl Fn(Stage, StageState) + Send + Sync,
    ) -> Result<Arc<Self>, ConnectError> {
        // Also for a caller on a runtime of its own.
        tls::install_provider();
        let user = profile.user.clone();
        crate::contained("connecting", Box::pin(Self::connect_now(profile, log, progress)))
            .await
            .unwrap_or_else(|said| Err(internal(user, said)))
    }

    async fn connect_now(
        profile: ConnectionProfile,
        log: ActivityLog,
        progress: impl Fn(Stage, StageState) + Send + Sync,
    ) -> Result<Arc<Self>, ConnectError> {
        // The lanes' activity is announced through an open query connection
        // (any: the pool may close any of them).
        let owner: Arc<std::sync::OnceLock<std::sync::Weak<Shared>>> = Arc::default();
        let hook = owner.clone();
        let on_append: Arc<dyn Fn(u64) + Send + Sync> = Arc::new(move |seq| {
            let Some(shared) = hook.get().and_then(std::sync::Weak::upgrade) else { return };
            let any = shared.registry.read().iter().find_map(std::sync::Weak::upgrade);
            if let Some(u) = any {
                u.actor.apply(session::Input::LogAppended { seq });
            }
        });
        let tracer = Tracer { on_append: Some(on_append), ..Tracer::new(log, profile.display_name(), Some(profile.id)).with_engine(profile.engine) };
        // A failed connect is logged too (until 0.1.0-alpha.11 only a success
        // was, so a debug log said nothing about why a connection failed).
        let failed = |e: &ConnectError| {
            log::warn!(
                target: "jnana::db",
                "connecting {} ({} {}) failed at {:?}: {} {} {}",
                profile.display_name(),
                profile.engine.label(),
                connect::host_port(&profile.host, profile.port),
                e.stage,
                e.title,
                e.hint,
                e.message,
            );
        };
        let transport = connect::establish_transport(&profile, &progress).await.inspect_err(&failed)?;
        let dial = transport.dial();
        let limit = profile.session_limit();
        let s1_tracer = tracer.for_session(SessionId::FIRST, Arc::new(|_| {}));
        let label = format!("-- connect {} {} (query connection 1 of {limit})", profile.engine.label(), profile.target());
        let (backend, info) =
            opening(Opening::First, connect::open_session(&dial, &s1_tracer, &label, &progress)).await.inspect_err(&failed)?;
        let ui_pid: PidCell = Arc::default();
        let ui_tracer = tracer.on_lane(Lane::Ui, ui_pid.clone());
        let ui_label = format!("-- connect {} {} (UI connection)", profile.engine.label(), profile.target());
        let shared = Arc::new_cyclic(|weak: &std::sync::Weak<Shared>| Shared {
            info: info.clone(),
            history: Mutex::new(None),
            confirm_commits: std::sync::atomic::AtomicBool::new(profile.confirm_commits),
            transport: parking_lot::RwLock::new(transport),
            reconnecting: tokio::sync::Mutex::new(()),
            transport_failure: Mutex::new(None),
            control: control::ControlLane::new(profile.engine),
            capabilities: parking_lot::RwLock::new(Capabilities {
                engine: profile.engine.capabilities(),
                cancel: control::CancelPath::Unavailable(control::CancelUnavailable::LaneFailed { message: "not opened".into() }),
                session_limit: limit,
            }),
            ids: Arc::default(),
            fanout: Fanout::default(),
            clock: Arc::new(SystemClock),
            meta: meta::MetaScheduler::new(meta_opener(weak.clone()), ui_tracer, ui_label, Some(ui_state(weak.clone()))),
            code: Default::default(),
            registry: Default::default(),
            pool: Mutex::new(pool::PoolState::new(pool::PoolCore::new(limit))),
            ui: Mutex::new(UiConnection::default()),
            ui_pid,
            owner: OnceLock::new(),
            tracer: tracer.clone(),
            profile: profile.clone(),
        });
        let s1 = UserSession::new(SessionId::FIRST, shared.clone(), backend, info.clone(), Some(dial.reach));
        s1.goes_by(dial.way.clone());
        let _ = owner.set(Arc::downgrade(&shared));
        shared.registry.write().push(Arc::downgrade(&s1));
        shared.pool.lock().core.add_idle(SessionId::FIRST, shared.clock.now());
        // The cancel connection opens here too (its `-- connect` row).
        let ready = async {
            first_reads(&s1).await?;
            // Past the lane's own open limit: only Oracle's read on S1 is left.
            let limit = connect::SIGN_IN_TIMEOUT + limits::SESSION_STEP.get();
            let silent = || not_answering(&profile, "Checking how to cancel a statement", limit);
            let cancel = tokio::time::timeout(limit, opening(Opening::First, detect_cancel(&shared, &s1))).await.map_err(|_| silent())?;
            if s1.read_unanswered() {
                return Err(silent());
            }
            Ok::<_, ConnectError>(cancel)
        };
        let cancel = match ready.await {
            Ok(cancel) => cancel,
            Err(e) => {
                s1.close(CLOSE_DRAIN, "-- disconnect: the new session did not answer").await;
                failed(&e);
                return Err(e);
            }
        };
        *shared.capabilities.write() = Capabilities { engine: profile.engine.capabilities(), cancel, session_limit: limit };
        session::start_upkeep(&s1);
        // As the server gave them at sign-in, before any statement of the
        // user's: what a tab with no session of its own goes by.
        let signin = (s1.literal_style(), s1.server_settings());
        let conn = Arc::new(Self {
            profile,
            signin,
            info,
            tracer,
            shared,
            sessions: parking_lot::RwLock::new(vec![s1]),
            opening: tokio::sync::Mutex::new(false),
            close_wanted: tokio::sync::watch::Sender::new(false),
            upkeep: Mutex::new(None),
            reaper: Mutex::new(None),
            terminals: parking_lot::RwLock::new(Vec::new()),
            terminals_opening: parking_lot::Mutex::new(Vec::new()),
        });
        let _ = conn.shared.owner.set(Arc::downgrade(&conn));
        // The snapshot with S1, published as the subscription's first `Pool`.
        conn.shared.pool_step(|_| Vec::new());
        conn.start_lane_upkeep();
        conn.start_reaper();
        // A read-only connection's first read wants the list of the user's
        // code ([`crate::unproven`]): read ahead, so that it seldom waits.
        if conn.profile.read_only && conn.profile.engine != Engine::MySql {
            let connection = conn.clone();
            crate::spawn(async move {
                if let Err(e) = connection.shared.user_catalog().await {
                    log::warn!("reading the user's code ahead: {e}");
                }
            });
        }
        Ok(conn)
    }

    /// Closes idle query connections after [`IDLE_CLOSE`], keeping one
    /// (checked every 15 s; nothing is sent while none is due).
    fn start_reaper(self: &Arc<Self>) {
        let shared = Arc::downgrade(&self.shared);
        let task = runtime().spawn(async move {
            loop {
                // Every 15 s, or sooner when idle connections close sooner
                // (a timeout set for tests).
                let every = shared
                    .upgrade()
                    .map(|s| s.pool.lock().core.idle_close() / 4)
                    .map_or(Duration::from_secs(15), |d| d.clamp(Duration::from_millis(100), Duration::from_secs(15)));
                tokio::time::sleep(every).await;
                let Some(shared) = shared.upgrade() else { break };
                let now = shared.clock.now();
                if shared.pool.lock().core.next_reap().is_some_and(|due| due <= now) {
                    shared.pool_step(|c| c.reap(now));
                }
            }
        });
        *self.reaper.lock() = Some(task);
    }

    /// Pings the control lane and the metadata session at the profile's
    /// keep-alive interval.
    fn start_lane_upkeep(self: &Arc<Self>) {
        let Some(every) = self.profile.keep_alive else { return };
        let weak = Arc::downgrade(self);
        let task = runtime().spawn(async move {
            let mut tick = tokio::time::interval(every);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            tick.tick().await;
            loop {
                tick.tick().await;
                let Some(conn) = weak.upgrade() else { break };
                conn.shared.control.ping().await;
                if conn.shared.meta.is_open() {
                    let work: meta::JobFn = Arc::new(|_| Box::pin(async { Ok(meta::MetaOutput::Ping(true)) }));
                    let ticket = conn.shared.meta.submit(meta::MetaKey::Ping, MetaRequest::later(), work, |o| match o {
                        meta::MetaOutput::Ping(alive) => Some(alive),
                        _ => None,
                    });
                    drop(conn);
                    let _ = ticket.await;
                }
            }
        });
        *self.upkeep.lock() = Some(task);
    }

    pub fn engine(&self) -> Engine {
        self.profile.engine
    }

    /// How the server read literals at sign-in (MySQL: its SQL mode), for
    /// SQL written where no session of its own is known yet: never taken from
    /// a session in use, whose settings are its tab's.
    pub fn signin_literal_style(&self) -> crate::LiteralStyle {
        self.signin.0
    }

    /// How the server read text at sign-in, where it says.
    pub fn signin_server_settings(&self) -> Option<crate::sql::ServerSettings> {
        self.signin.1
    }

    /// What the connection can do (cancel path, session limit).
    pub fn capabilities(&self) -> Capabilities {
        self.shared.capabilities()
    }

    /// Query connections the pool may hold now (the profile's, or the last
    /// [`Connection::set_pool_limit`]).
    pub fn session_limit(&self) -> u8 {
        self.shared.pool_limit()
    }

    /// The open query connections, by id.
    pub fn sessions(&self) -> Vec<Arc<UserSession>> {
        let mut v = self.sessions.read().clone();
        v.sort_by_key(|s| s.id);
        v
    }

    /// Which server sessions hold the locks server session `blocked` waits on
    /// (an id from [`UserSession::server_session_id`]), asked on the
    /// connection's control lane since the waiting session is busy. Cheap
    /// enough to ask once a second while a statement runs. Never an error:
    /// what can't be asked is [`BlockedBy::Unknown`].
    pub async fn blockers(&self, blocked: i64) -> BlockedBy {
        self.shared.control.blockers(blocked).await
    }

    /// [`Connection::blockers`] of `session` (any connection's session:
    /// only its server id is used).
    pub async fn blocked_by(&self, session: &UserSession) -> BlockedBy {
        match session.server_session_id() {
            Some(id) => self.blockers(id).await,
            None => BlockedBy::Unknown("the session's server id is unknown".into()),
        }
    }

    /// The open session `id`: a query connection, or a terminal's
    /// (ids never collide: terminals are 101 and up).
    pub fn session(&self, id: SessionId) -> Option<Arc<UserSession>> {
        self.pool_session(id).or_else(|| self.terminals.read().iter().find(|s| s.id == id).cloned())
    }

    /// The open query connection `id` (not a terminal's).
    fn pool_session(&self, id: SessionId) -> Option<Arc<UserSession>> {
        self.sessions.read().iter().find(|s| s.id == id).cloned()
    }

    /// The open query connection with the lowest id (connection-wide reads:
    /// the database name, the default schema). `None` while the pool has
    /// none open (the last one is being replaced).
    pub fn any_session(&self) -> Option<Arc<UserSession>> {
        self.sessions().into_iter().next()
    }

    // -----------------------------------------------------------------------
    // The pool
    // -----------------------------------------------------------------------

    /// The query connection pool as last published.
    pub fn pool(&self) -> PoolSnapshot {
        self.shared.pool.lock().published().clone()
    }

    /// A query connection for `who` now, without waiting or opening one:
    /// the one it holds (pinned), else a free one when no run waits.
    pub fn try_acquire(&self, who: Borrower) -> Option<Lease> {
        self.shared.try_acquire(who)
    }

    /// A query connection for `who`'s next run: the one it holds, else the
    /// one it used last when free, else any free one, else a new one under
    /// the limit, else after waiting (first in, first out). Dropping the
    /// future cancels the wait.
    pub fn acquire(&self, who: Borrower) -> Acquire {
        self.shared.acquire(who)
    }

    /// `who` (a tab) closed or moved to another connection: the connection
    /// it holds goes back to the pool, or is closed when it holds a
    /// transaction or session state; its waits end.
    pub fn release(&self, who: Borrower) {
        self.shared.pool_release(who);
    }

    /// A new limit for the pool, applied at once (Edit connection ›
    /// Connections): free connections above it close; busy ones when freed.
    /// How long a free query connection stays open unused before the pool
    /// closes it (one always stays open); [`IDLE_CLOSE`] unless changed,
    /// as the live tests do.
    pub fn set_idle_close(&self, after: Duration) {
        self.shared.pool.lock().core.set_idle_close(after);
    }

    pub fn set_pool_limit(&self, limit: u8) {
        let now = self.shared.clock.now();
        self.shared.pool_step(|c| c.set_limit(limit, now));
        let mut caps = self.shared.capabilities();
        caps.session_limit = self.shared.pool_limit();
        self.shared.set_capabilities(caps);
    }

    /// Opens the next query connection (lowest free id): sign in, setup,
    /// checks, upkeep. Logged "-- connect … (query connection 2 of 4)". The
    /// pool decides when (it keeps the limit); called directly, it opens one
    /// the pool does not hand out. [`Connection::close`] ends an open under
    /// way instead of waiting for it.
    pub async fn open_session(&self) -> Result<Arc<UserSession>, OpenSessionError> {
        let mut close_wanted = self.close_wanted.subscribe();
        // Another open may be waiting on a person, without a limit: said,
        // rather than waited behind.
        let closing = self.unless_asked(self.opening.lock()).await?;
        if *closing {
            return Err(OpenSessionError::Closed);
        }
        let wanted = async move {
            let _ = close_wanted.wait_for(|wanted| *wanted).await;
        };
        // A half-open session is dropped with the future: its socket closes.
        tokio::select! {
            biased;
            () = wanted => Err(OpenSessionError::Closed),
            opened = crate::contained("connecting", Box::pin(self.open_session_now())) => opened
                .unwrap_or_else(|said| Err(OpenSessionError::Connect(internal(self.profile.user.clone(), said)))),
        }
    }

    /// `free`, unless what holds it is asking a person about this
    /// connection's SSH tunnel: then that is the answer.
    pub(crate) async fn unless_asked<F: std::future::Future>(&self, free: F) -> Result<F::Output, OpenSessionError> {
        tokio::select! {
            biased;
            got = free => Ok(got),
            words = crate::ssh::ask::waits_for_person(self.profile.id) => Err(OpenSessionError::Connect(ConnectError::new(
                connect::Stage::SignIn { user: self.profile.user.clone() },
                connect::ConnectErrorKind::WaitingForUser,
                words,
                "It waits for your answer in Jnana. Nothing ran.",
                "",
            ))),
        }
    }

    /// The open itself; the caller holds the `opening` lock.
    async fn open_session_now(&self) -> Result<Arc<UserSession>, OpenSessionError> {
        let open: Vec<SessionId> = self.sessions.read().iter().map(|s| s.id).collect();
        let id = next_session_id(&open, *MAX_SESSIONS_RANGE.end())?;
        let dial = {
            let _r = self.unless_asked(self.shared.reconnecting.lock()).await?;
            self.shared.ensure_transport(true, &|_, _| {}).await.map_err(OpenSessionError::Connect)?;
            self.shared.transport.read().dial()
        };
        let label = format!(
            "-- connect {} {} (query connection {} of {})",
            self.engine().label(),
            self.profile.target(),
            id.number(),
            self.session_limit()
        );
        let s_tracer = self.tracer.for_session(id, Arc::new(|_| {}));
        // A further session refused for want of room: the open ones go on.
        let others = !open.is_empty();
        let (backend, info) = opening(Opening::First, connect::open_session(&dial, &s_tracer, &label, &|_, _| {}))
            .await
            .map_err(|mut e| {
                if others && e.title.starts_with(connect::NO_FREE_CONNECTION) {
                    e.hint = format!("The connection already open keeps working. {}", e.hint);
                }
                OpenSessionError::Connect(e)
            })?;
        let user = UserSession::new(id, self.shared.clone(), backend, info.clone(), Some(dial.reach));
        user.goes_by(dial.way.clone());
        // Bounded: this open holds the open lock.
        if let Err(e) = first_reads(&user).await {
            log::warn!("open session {id}: {}", e.hint);
            user.close(CLOSE_DRAIN, "-- disconnect: the new session did not answer").await;
            return Err(OpenSessionError::Connect(e));
        }
        {
            // Opened, then its first State, ahead of any of its events.
            let mut sessions = self.sessions.write();
            user.actor.with_snapshot(|snap| {
                self.shared.fanout.publish(ConnectionEvent::SessionOpened { session: id, info });
                self.shared.fanout.session(id, &SessionEvent::State(snap.clone()));
            });
            sessions.push(user.clone());
            self.shared.registry.write().push(Arc::downgrade(&user));
        }
        session::start_upkeep(&user);
        // A session opened in a lost one's place is a session come back.
        user.open_lane_again();
        Ok(user)
    }

    /// Rolls back an open transaction (Internal, cause SessionLost), logs
    /// off, publishes `SessionClosed`.
    pub async fn close_session(&self, id: SessionId) {
        self.close_session_as(id, &format!("-- close session {id}")).await;
    }

    /// [`Connection::close_session`], logging `label` (why the pool closed it).
    pub(crate) async fn close_session_as(&self, id: SessionId, label: &str) {
        // A terminal closes with its tab (`close_terminal`), never here.
        let Some(user) = self.pool_session(id) else { return };
        user.close(CLOSE_DRAIN, label).await;
        // Only this instance: a session opened meanwhile may reuse the id.
        let removed = {
            let mut sessions = self.sessions.write();
            let before = sessions.len();
            sessions.retain(|s| !Arc::ptr_eq(s, &user));
            self.shared.registry.write().retain(|s| s.upgrade().is_some_and(|s| !Arc::ptr_eq(&s, &user)));
            sessions.len() != before
        };
        if !removed {
            return;
        }
        self.shared.fanout.publish(ConnectionEvent::SessionClosed { session: id });
    }

    /// Every session, the pool's and the terminals'.
    fn everyone(&self) -> Vec<Arc<UserSession>> {
        self.sessions().into_iter().chain(self.terminals.read().iter().cloned()).collect()
    }

    /// The tunnels the connection goes by now: the newest, and any older one
    /// that still carries a session.
    fn ways(&self) -> Vec<crate::ssh::TunnelWay> {
        let newest = self.shared.transport.read().tunnel.as_ref().map(|t| t.way());
        newest.into_iter().chain(self.everyone().iter().filter_map(|s| s.way())).collect()
    }

    /// Whether an SSH tunnel of the connection says nothing just now. Nothing
    /// is closed for it ([`Self::close_silent_tunnel`] is the person's).
    pub fn tunnel_silent(&self) -> bool {
        self.ways().iter().any(|w| w.is_silent())
    }

    /// The person's Reconnect of a silent tunnel: it is closed, with what
    /// went through it; [`Self::reconnect_lost`] then opens another. Only
    /// when every session through it with a change open is in `seen`, asked
    /// about; else nothing is closed, and those sessions are returned.
    pub fn close_silent_tunnel(&self, seen: &[SilentSession]) -> Result<(), Vec<SilentSession>> {
        // Called from the window's thread too.
        let _runtime = crate::runtime().enter();
        let through: Vec<Arc<UserSession>> = self.everyone().into_iter().filter(|s| s.through_silent_tunnel()).collect();
        // Every one is decided, and held from starting anything, before the
        // tunnel is touched.
        let (mut held, mut kept) = (Vec::new(), Vec::new());
        for s in &through {
            let asked = seen.iter().find(|a| a.session == s.id && a.open).map(|a| (a.epoch, a.txn));
            if s.actor.apply(crate::session::Input::Replace { asked, only_lost: false }).kept {
                kept.push(s.as_seen());
            } else {
                held.push(s.clone());
            }
        }
        if kept.is_empty() {
            for way in self.ways() {
                if way.is_silent() {
                    way.close();
                }
            }
            through.iter().for_each(|s| s.lost_with_tunnel());
        }
        for s in held {
            s.actor.apply(crate::session::Input::Unseal);
        }
        if kept.is_empty() { Ok(()) } else { Err(kept) }
    }

    /// Whether the connection goes by an SSH tunnel that has closed.
    pub fn tunnel_closed(&self) -> bool {
        self.shared.transport.read().tunnel.as_ref().is_some_and(|t| !t.is_alive())
    }

    /// Every idle session on a tunnel that has closed is lost: said at once,
    /// not when one is next used. Those on another tunnel are left alone.
    pub fn lose_with_tunnel(&self) {
        // Called from the window's thread.
        let _runtime = crate::runtime().enter();
        self.everyone().iter().for_each(|s| s.lost_with_tunnel());
    }

    /// Reconnects every lost session, terminals' included (the status bar's
    /// Reconnect: an explicit user action).
    pub async fn reconnect_lost(&self) -> Result<(), ConnectError> {
        self.reconnect_giving_up(&[]).await
    }

    /// The sessions the server has stopped answering, as they are now.
    pub fn silent_sessions(&self) -> Vec<SilentSession> {
        self.everyone().iter().filter_map(|s| s.silent()).collect()
    }

    /// [`Connection::reconnect_lost`], and also the silent sessions of `seen`,
    /// giving up what is open on them: the person's Reconnect alone, after
    /// they were asked about each one in `seen` with a change open. A session
    /// that isn't in `seen`, or has a change they weren't asked about, is
    /// left alone.
    pub async fn reconnect_giving_up(&self, seen: &[SilentSession]) -> Result<(), ConnectError> {
        let mut first_err = None;
        let all = self.everyone();
        // A tunnel that is gone and that a session on it hasn't noticed yet:
        // it is lost, so that Reconnect has what to do.
        all.iter().for_each(|s| s.lost_with_tunnel());
        for s in all {
            let done = if matches!(s.snapshot().link, Link::Lost) {
                s.reconnect_staged(|_, _| {}).await
            } else if let Some(seen) = seen.iter().find(|seen| seen.session == s.id) {
                s.give_up_silent(*seen).await
            } else {
                continue;
            };
            if let Err(e) = done {
                first_err.get_or_insert(e);
            }
        }
        first_err.map_or(Ok(()), Err)
    }

    /// Every change of the connection from now on (see [`ConnectionEvents`]).
    pub fn events(&self) -> ConnectionEvents {
        // Held to the registration: a session opening meanwhile publishes
        // its SessionOpened either before (listed here) or after (received).
        // Terminals' sessions are listed too (their transactions and links
        // are projected like the pool's). Lock order: sessions, terminals.
        let sessions = self.sessions.read();
        let terminals = self.terminals.read();
        let sessions: Vec<Arc<UserSession>> = sessions.iter().chain(terminals.iter()).cloned().collect();
        // Every session's snapshot, the pool's and the registration happen
        // under their locks, so no event of theirs falls in between (lock
        // order: sessions, then the pool, then the fanout).
        let mut first = vec![ConnectionEvent::Capabilities(self.capabilities())];
        fn subscribe_under(
            sessions: &[Arc<UserSession>],
            first: &mut Vec<ConnectionEvent>,
            shared: &Shared,
        ) -> ConnectionEvents {
            match sessions.split_first() {
                None => {
                    let pool = shared.pool.lock();
                    let ui = shared.ui.lock();
                    first.push(ConnectionEvent::Pool(pool.published().clone()));
                    first.push(ConnectionEvent::UiConnection(ui.clone()));
                    shared.fanout.subscribe(std::mem::take(first))
                }
                Some((s, rest)) => s.actor.with_snapshot(|snap| {
                    first.push(ConnectionEvent::SessionOpened { session: s.id, info: s.server_info() });
                    first.push(ConnectionEvent::Session { session: s.id, event: SessionEvent::State(snap.clone()) });
                    subscribe_under(rest, first, shared)
                }),
            }
        }
        subscribe_under(&sessions, &mut first, &self.shared)
    }

    /// Records every user statement run on this connection in `history`.
    pub fn set_history(&self, history: Option<Arc<History>>) {
        *self.shared.history.lock() = history;
    }

    /// Confirm commits on or off without reconnecting (the terminal's
    /// Autocommit checkbox, 13 Dec): from each session's next statement.
    /// A transaction already open stays open. Production confirms anyway.
    pub fn set_confirm_commits(&self, on: bool) {
        self.shared.confirm_commits.store(on, std::sync::atomic::Ordering::Relaxed);
    }

    /// The flag [`Connection::set_confirm_commits`] last set (not counting
    /// Production).
    pub fn confirm_commits_flag(&self) -> bool {
        self.shared.confirm_commits.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The server certificate seen while connecting, when TLS was used.
    pub fn server_certificate(&self) -> Option<CertInfo> {
        self.shared.transport.read().cert.clone()
    }

    /// Cancels every unfinished run and waits for the drains (at most 5 s),
    /// then rolls back open transactions and logs off every session; closes
    /// the lanes. Past the drain, the sockets are closed.
    pub async fn close(&self) {
        let started = Instant::now();
        // An open under way ends now; none starts later.
        self.close_wanted.send_replace(true);
        let mut closing = self.opening.lock().await;
        *closing = true;
        self.shared.pool_close();
        if let Some(t) = self.reaper.lock().take() {
            t.abort();
        }
        let mut sessions = self.sessions();
        sessions.extend(self.terminals.write().drain(..));
        for s in &sessions {
            s.abandon_runs();
        }
        let deadline = Instant::now() + CLOSE_DRAIN;
        futures::future::join_all(
            sessions.iter().map(|s| s.close(deadline.saturating_duration_since(Instant::now()), "-- disconnect")),
        )
        .await;
        if let Some(t) = self.upkeep.lock().take() {
            t.abort();
        }
        self.shared.meta.close().await;
        self.shared.control.close().await;
        self.shared.transport.write().tunnel.take();
        for s in &sessions {
            self.shared.fanout.publish(ConnectionEvent::SessionClosed { session: s.id });
        }
        self.tracer.record(Origin::Internal, "-- disconnect", started, Ok("closed".into()));
        self.shared.fanout.close();
    }

    /// A ready-to-run preview query for a table, in this engine's dialect.
    pub fn preview_sql(&self, obj: &DbObject, limit: usize) -> String {
        preview_sql(self.engine(), obj, limit)
    }

    // -----------------------------------------------------------------------
    // Metadata, through the scheduler
    // -----------------------------------------------------------------------

    pub(crate) fn submit<T>(
        &self,
        key: meta::MetaKey,
        r: MetaRequest,
        work: impl Fn(Arc<meta::MetaBackend>, Tracer) -> futures::future::BoxFuture<'static, Result<meta::MetaOutput>> + Send + Sync + 'static,
        map: fn(meta::MetaOutput) -> Option<T>,
    ) -> MetaTicket<T> {
        let tracer = self.tracer.clone();
        let work: meta::JobFn = Arc::new(move |b| work(b, tracer.clone()));
        self.shared.meta.submit(key, r, work, map)
    }

    /// The statements that read by their words and may still change something
    /// ([`crate::unproven`]): what an agent asks its write card for.
    pub async fn unproven_writes(&self, statements: &[String], schema: Option<&str>) -> Vec<unproven::HiddenWrite> {
        self.shared.unproven_reads(statements, schema).await
    }

    /// Whether a list of objects is worth reading in two steps: MariaDB
    /// opens every table to say its rows and size, so its names come first
    /// ([`Connection::list_object_names`]).
    pub fn object_names_first(&self) -> bool {
        self.profile.engine == Engine::MySql && self.info.version.contains("MariaDB")
    }

    /// [`Connection::list_objects`] without row estimates and sizes, from
    /// what opens no table. Only where [`Connection::object_names_first`]
    /// says so; elsewhere it is the whole list.
    pub fn list_object_names(&self, r: MetaRequest) -> MetaTicket<Arc<Vec<DbObject>>> {
        if !self.object_names_first() {
            return self.list_objects(r);
        }
        self.submit(
            meta::MetaKey::ObjectNames,
            r,
            |b, t| {
                Box::pin(async move {
                    let v = match &*b {
                        meta::MetaBackend::MySql(m) => m.list_object_names(&t).await?,
                        _ => Vec::new(),
                    };
                    Ok(meta::MetaOutput::Objects(Arc::new(v)))
                })
            },
            |o| match o {
                meta::MetaOutput::Objects(v) => Some(v),
                _ => None,
            },
        )
    }

    /// Tables, views and materialized views outside system schemas.
    pub fn list_objects(&self, r: MetaRequest) -> MetaTicket<Arc<Vec<DbObject>>> {
        // A Refresh (and the reload after DDL) forgets what code was seen to do.
        if r.fresh {
            *self.shared.code.lock() = Default::default();
        }
        self.submit(
            meta::MetaKey::Objects,
            r,
            |b, t| {
                Box::pin(async move {
                    let v = match &*b {
                        meta::MetaBackend::Postgres(m) => m.list_objects(&t).await,
                        meta::MetaBackend::MySql(m) => m.list_objects(&t).await,
                        meta::MetaBackend::Oracle(m) => m.list_objects(&t).await,
                        #[cfg(any(test, feature = "test-support"))]
                        meta::MetaBackend::Fake => Ok(Vec::new()),
                    }?;
                    Ok(meta::MetaOutput::Objects(Arc::new(v)))
                })
            },
            |o| match o {
                meta::MetaOutput::Objects(v) => Some(v),
                _ => None,
            },
        )
    }

    /// The columns of one table or view.
    pub fn list_columns(&self, schema: &str, table: &str, r: MetaRequest) -> MetaTicket<Arc<Vec<ColumnInfo>>> {
        self.shared.list_columns(schema, table, r)
    }

    /// Every column of `schema`, or of every user schema (`None`), in one
    /// dictionary query (phase 14f): `(schema, table, column)`, ordered by
    /// schema, table and column position. System schemas are left out, as
    /// in [`Connection::list_objects`]. On Oracle before 23ai the defaults
    /// are not read (`None`).
    pub fn all_columns(&self, schema: Option<&str>, r: MetaRequest) -> MetaTicket<Arc<Vec<CatalogColumn>>> {
        let s = schema.map(str::to_string);
        self.submit(
            meta::MetaKey::AllColumns(s.clone()),
            r,
            move |b, t| {
                let s = s.clone();
                Box::pin(async move {
                    let v = match &*b {
                        meta::MetaBackend::Postgres(m) => m.all_columns(s.as_deref(), &t).await,
                        meta::MetaBackend::MySql(m) => m.all_columns(s.as_deref(), &t).await,
                        meta::MetaBackend::Oracle(m) => m.all_columns(s.as_deref(), &t).await,
                        #[cfg(any(test, feature = "test-support"))]
                        meta::MetaBackend::Fake => Ok(Vec::new()),
                    }?;
                    Ok(meta::MetaOutput::AllColumns(Arc::new(v)))
                })
            },
            |o| match o {
                meta::MetaOutput::AllColumns(v) => Some(v),
                _ => None,
            },
        )
    }

    /// Every foreign key whose referencing table is in `schema`, or in any
    /// user schema (`None`), in one dictionary query (phase 14f), so the
    /// keys that point at a table come from one call too. Multi-column keys
    /// keep their column order. Ordered by schema, table and key name.
    pub fn foreign_keys(&self, schema: Option<&str>, r: MetaRequest) -> MetaTicket<Arc<Vec<ForeignKey>>> {
        let s = schema.map(str::to_string);
        self.submit(
            meta::MetaKey::ForeignKeys(s.clone()),
            r,
            move |b, t| {
                let s = s.clone();
                Box::pin(async move {
                    let v = match &*b {
                        meta::MetaBackend::Postgres(m) => m.foreign_keys(s.as_deref(), &t).await,
                        meta::MetaBackend::MySql(m) => m.foreign_keys(s.as_deref(), &t).await,
                        meta::MetaBackend::Oracle(m) => m.foreign_keys(s.as_deref(), &t).await,
                        #[cfg(any(test, feature = "test-support"))]
                        meta::MetaBackend::Fake => Ok(Vec::new()),
                    }?;
                    Ok(meta::MetaOutput::ForeignKeys(Arc::new(v)))
                })
            },
            |o| match o {
                meta::MetaOutput::ForeignKeys(v) => Some(v),
                _ => None,
            },
        )
    }

    /// One part of a table's details, for the inspector tab that shows it:
    /// on Oracle each part is its own dictionary queries, so only what is
    /// looked at is read. The other engines read everything at once and
    /// return every part. A DDL that could not be read is `Ok` with `ddl: Err`.
    pub fn table_details_part(
        &self,
        schema: &str,
        name: &str,
        kind: ObjectKind,
        part: DetailsPart,
        r: MetaRequest,
    ) -> MetaTicket<Arc<PartialDetails>> {
        let (s, n) = (schema.to_string(), name.to_string());
        let key_part = if self.engine().capabilities().details_by_part { part } else { DetailsPart::Columns };
        self.submit(
            meta::MetaKey::Part(s.clone(), n.clone(), kind, key_part),
            r,
            move |b, t| {
                let (s, n) = (s.clone(), n.clone());
                Box::pin(async move {
                    let partial = match &*b {
                        meta::MetaBackend::Postgres(m) => {
                            let details = m.table_details(&s, &n, &t).await?;
                            PartialDetails { details, parts: DetailsPart::ALL.to_vec() }
                        }
                        meta::MetaBackend::MySql(m) => {
                            let details = m.table_details(&s, &n, &t).await?;
                            PartialDetails { details, parts: DetailsPart::ALL.to_vec() }
                        }
                        #[cfg(any(test, feature = "test-support"))]
                        meta::MetaBackend::Fake => PartialDetails { details: TableDetails::empty(&s, &n, kind), parts: vec![part] },
                        meta::MetaBackend::Oracle(m) => {
                            let mut details = TableDetails::empty(&s, &n, kind);
                            match part {
                                DetailsPart::Columns => {
                                    (details.columns, details.comment, details.row_estimate) =
                                        m.columns_part(&s, &n, kind, &t).await?;
                                }
                                DetailsPart::Indexes => {
                                    (details.indexes, details.size_bytes) = m.indexes_part(&s, &n, &t).await?;
                                }
                                DetailsPart::Constraints => details.constraints = m.constraints_part(&s, &n, &t).await?,
                                DetailsPart::Ddl => details.ddl = m.ddl(&s, &n, kind, &t).await.map_err(|e| format!("{e:#}")),
                            }
                            PartialDetails { details, parts: vec![part] }
                        }
                    };
                    Ok(meta::MetaOutput::Part(Arc::new(partial)))
                })
            },
            |o| match o {
                meta::MetaOutput::Part(v) => Some(v),
                _ => None,
            },
        )
    }

    /// Databases on the server, for the "pick database" step. MySQL: its
    /// databases (schemas); Oracle: the current container.
    pub fn list_databases(&self, r: MetaRequest) -> MetaTicket<Arc<Vec<DatabaseInfo>>> {
        let current = self.any_session().map(|s| s.server_info().current_database).unwrap_or_else(|| self.info.current_database.clone());
        self.submit(
            meta::MetaKey::Databases,
            r,
            move |b, t| {
                let current = current.clone();
                Box::pin(async move { Ok(meta::MetaOutput::Databases(Arc::new(meta::databases(&b, &current, &t).await?))) })
            },
            |o| match o {
                meta::MetaOutput::Databases(v) => Some(v),
                _ => None,
            },
        )
    }

    /// Schemas of database `db` with their table and view counts, for the
    /// "pick schema" step. PostgreSQL reads another database through a
    /// short-lived connection to it (as a metadata job); MySQL's schema is
    /// the database itself; Oracle lists the users that own objects.
    pub fn list_schemas(&self, db: &str, r: MetaRequest) -> MetaTicket<Arc<Vec<SchemaInfo>>> {
        let current_schema = self.any_session().and_then(|s| s.current_schema());
        let current_db = self.any_session().map(|s| s.server_info().current_database).unwrap_or_else(|| self.info.current_database.clone());
        let db = db.to_string();
        let shared = Arc::downgrade(&self.shared);
        self.submit(
            meta::MetaKey::Schemas(db.clone()),
            r,
            move |b, t| {
                let (db, current_schema, current_db, shared) = (db.clone(), current_schema.clone(), current_db.clone(), shared.clone());
                Box::pin(async move {
                    let Some(shared) = shared.upgrade() else { anyhow::bail!("The connection was closed.") };
                    let dial = shared.transport.read().dial();
                    let list = meta::schemas(&b, &db, &current_db, current_schema.as_deref(), &dial, &t).await?;
                    Ok(meta::MetaOutput::Schemas(Arc::new(list)))
                })
            },
            |o| match o {
                meta::MetaOutput::Schemas(v) => Some(v),
                _ => None,
            },
        )
    }
}
