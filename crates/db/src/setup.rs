//! Bringing a session up: the lane openers a connection hands its scheduler
//! (UI connection open and state), the cancel-path decision at connect, one
//! backend's open, and the session setup and safety checks every user
//! session runs.
//!
//! Not here: the connection and its pool ([`crate::connection`]), the
//! session types ([`crate::sessions`]), which statements setup runs
//! (`safety.rs`), the gate's rules (`gate.rs`).

use super::*;

/// Opens the metadata session of the connection behind `shared` (lazily,
/// at the first job): a plain session, no setup (it holds no user state).
pub(crate) fn meta_opener(shared: std::sync::Weak<Shared>) -> meta::Opener {
    Arc::new(move || {
        let shared = shared.clone();
        Box::pin(async move {
            let Some(shared) = shared.upgrade() else { anyhow::bail!("The connection was closed.") };
            let dial = shared.transport.read().dial();
            let (p, ep) = (&dial.resolved, &dial.endpoint);
            let b = tokio::time::timeout(connect::SIGN_IN_TIMEOUT, async {
                engine::open_meta(p, ep, &shared.info).await
            })
            .await
            .map_err(|_| anyhow::anyhow!("The UI connection did not open within {} s.", connect::SIGN_IN_TIMEOUT.as_secs()))??;
            // Its server id, for the popover and its Activity lines (best effort).
            let tracer = shared.tracer.on_lane(Lane::Ui, shared.ui_pid.clone());
            let id = b.session_id(&tracer).await;
            *shared.ui_pid.write() = id.clone();
            let now = shared.clock.now();
            shared.set_ui(|u| {
                u.open = true;
                u.session_id = id;
                u.busy = false;
                u.since = Some(now);
            });
            Ok(b)
        })
    })
}

/// How the UI connection's reads are published (opened, busy, idle).
pub(crate) fn ui_state(shared: std::sync::Weak<Shared>) -> meta::OnState {
    Arc::new(move |e| {
        let Some(shared) = shared.upgrade() else { return };
        let now = shared.clock.now();
        shared.set_ui(|u| match e {
            meta::UiEvent::Busy => u.busy = true,
            meta::UiEvent::Idle => {
                u.busy = false;
                u.since = Some(now);
            }
            meta::UiEvent::Closed => *u = UiConnection::default(),
        });
    })
}

/// Decides the connection's cancel path at connect (see [`control::cancel_path`]),
/// opening the control lane when the path needs it.
pub(crate) async fn detect_cancel(shared: &Arc<Shared>, s1: &Arc<UserSession>) -> control::CancelPath {
    let info = s1.server_info();
    let engine = shared.profile.engine;
    let (serial_known, has_alter_system, break_usable) = match &*s1.backend() {
        SessionBackend::Oracle(b) => {
            let usable = b.break_usable();
            let alter = if usable && control::ORACLE_BREAK_VERIFIED {
                None
            } else {
                // A server check (may Jnana cancel this way?), not a catalog read.
                as_own(OwnKind::ServerCheck, s1.session_row("SELECT COUNT(*) FROM session_privs WHERE privilege = 'ALTER SYSTEM'"))
                    .await
                    .ok()
                    .and_then(|r| r.first().cloned().flatten())
                    .map(|n| n.trim() != "0")
            };
            (!b.sid_serial().is_empty(), alter, usable)
        }
        _ => (true, None, false),
    };
    // Open the lane only when the path would use it.
    let without_lane =
        control::cancel_path(engine, &info.version, serial_known, has_alter_system, break_usable, Ok(()), &info.current_user);
    let path = if without_lane == control::CancelPath::ControlSession {
        let lane = shared.control.open(&shared.lane_target(), &shared.tracer).await;
        control::cancel_path(engine, &info.version, serial_known, has_alter_system, break_usable, lane, &info.current_user)
    } else {
        without_lane
    };
    shared.control.set_path(path.clone());
    path
}

/// Opens one user session of `profile` at `ep`, logging `label`.
pub(crate) async fn open_backend_at(
    profile: &ConnectionProfile,
    ep: &connect::Endpoint,
    tracer: &Tracer,
    label: &str,
) -> Result<(SessionBackend, ServerInfo)> {
    let started = Instant::now();
    // A reconnect's probe reads the new session's details.
    let opened = as_own(OwnKind::ServerCheck, engine::open_session(profile, ep, tracer)).await;
    as_own_now(OwnKind::Reconnect, || match &opened {
        Ok((_, info)) => tracer.record(Origin::Internal, label, started, Ok(format!("connected · {}", info.version))),
        Err(e) => tracer.record(Origin::Internal, label, started, Err(format!("{e:#}"))),
    });
    opened
}

/// Why the session setup failed: the detail line and the server's answer
/// (or the statement), for the connect error at `Stage::Open`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SetupError {
    pub hint: String,
    pub message: String,
}

/// Runs the session setup of `p` (see [`safety::setup_statements`]) on a
/// fresh backend, logged as Internal activity, then checks that the server
/// holds the safety settings ([`safety::safety_checks`]). The profile's
/// session SQL passes the gate first ([`gate::Source::Setup`]). Every user
/// session runs it.
pub(crate) async fn run_setup(backend: &SessionBackend, p: &ConnectionProfile, info: &ServerInfo, tracer: &Tracer) -> Result<(), SetupError> {
    let mariadb = info.version.starts_with("MariaDB");
    let own = safety::session_sql(p);
    let state = gate::GateState::idle(Epoch::FIRST);
    if let gate::Verdict::Refuse(r) =
        gate::evaluate(gate::Mode::of(p), p.engine, gate::prefs(), state, gate::Source::Setup, &own, &p.display_name())
    {
        tracer.record(Origin::Internal, &r.statement, Instant::now(), Err(r.message.clone()));
        return Err(SetupError { hint: r.message, message: r.statement });
    }
    for stmt in safety::setup_statements(p, mariadb) {
        let started = Instant::now();
        let mut sink = stream::Sink::collect(0);
        let status = match backend.execute(&stmt, &[], &mut sink, None).await {
            Ok(Exec::Error(e)) => Err(e),
            Err(e) => Err(format!("{e:#}")),
            Ok(_) => Ok("set".to_string()),
        };
        tracer.record(Origin::Internal, &stmt, started, status.clone());
        if let Err(e) = status {
            return Err(SetupError {
                hint: "A statement in Session setup SQL (or a safety or engine setting) was refused. Fix it in Advanced.".into(),
                message: format!("{stmt}\n{e}"),
            });
        }
    }
    for check in safety::safety_checks(p, &info.version) {
        let started = Instant::now();
        let mut sink = stream::Sink::collect(1);
        let read = match backend.execute(check.sql, &[], &mut sink, None).await {
            Ok(Exec::Rows) => Ok(sink.into_result_set().cell(0, 0).unwrap_or_default().trim().to_string()),
            Ok(Exec::Affected(_)) => Err("no rows".to_string()),
            Ok(Exec::Error(e)) => Err(e),
            Err(e) => Err(format!("{e:#}")),
        };
        tracer.record(Origin::Internal, check.sql, started, read.clone());
        match read {
            Ok(v) if v.eq_ignore_ascii_case(check.expect) => {}
            Ok(v) => {
                return Err(SetupError { hint: check.detail.into(), message: format!("{} returned {v}.", check.sql) });
            }
            Err(e) => return Err(SetupError { hint: check.detail.into(), message: e }),
        }
    }
    if p.engine.capabilities().reads_sql_mode {
        // The literal preview escapes as the server will (open item C9).
        const SQL_MODE: &str = "SELECT @@session.sql_mode";
        let started = Instant::now();
        let mut sink = stream::Sink::collect(1);
        let read = match backend.execute(SQL_MODE, &[], &mut sink, None).await {
            Ok(Exec::Rows) => Ok(sink.into_result_set().cell(0, 0).unwrap_or_default().to_string()),
            Ok(Exec::Affected(_)) => Err("no rows".to_string()),
            Ok(Exec::Error(e)) => Err(e),
            Err(e) => Err(format!("{e:#}")),
        };
        tracer.record(Origin::Internal, SQL_MODE, started, read.as_ref().map(|_| "1 row".to_string()).map_err(Clone::clone));
        // A failed read keeps the default style: it only shapes previews.
        if let (Ok(mode), SessionBackend::MySql(b)) = (read, backend) {
            b.set_literal_style(engine::LiteralStyle::from_sql_mode(&mode));
        }
    }
    Ok(())
}
