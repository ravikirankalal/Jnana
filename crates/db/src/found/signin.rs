//! The read-only sign-in try for a found connection: reach the server
//! (through its SSH tunnel when it has one), sign in, read the version,
//! disconnect. Nothing is run beyond what opening a session reads (version,
//! database, user, session id); the session setup and Session SQL are not.

use std::time::Duration;

use super::{SignIn, trouble};
use crate::connect::{self, ConnectError, ConnectErrorKind};
use crate::{ActivityLog, ConnectionProfile, Engine, Tracer};

/// The whole try, tunnel included.
const LIMIT: Duration = Duration::from_secs(5);

/// Connects read only with a short limit (5 s), runs nothing but the
/// handshake and a version query, disconnects. Never retries.
pub async fn try_sign_in(p: &ConnectionProfile) -> SignIn {
    if p.user.trim().is_empty() {
        return SignIn::NeedsYou { what: "Enter the user name".into() };
    }
    let _turn = super::reach::CONTACTS.acquire().await;
    match crate::ssh::ask::within(LIMIT, attempt(p)).await {
        Ok(s) => s,
        Err(()) => SignIn::Unreachable { message: format!("No answer within {} s.", LIMIT.as_secs()) },
    }
}

async fn attempt(p: &ConnectionProfile) -> SignIn {
    let mut p = p.clone();
    p.read_only = true;
    p.session_sql.clear();
    // Looking around never asks, leaves a question or takes an unknown SSH
    // server: such a find stays untried.
    let transport = match crate::ssh::ask::quietly(connect::establish_transport(&p, &|_, _| {})).await {
        Ok(t) => t,
        Err(e) if e.kind == ConnectErrorKind::WaitingForUser => return SignIn::Untried,
        Err(e) => return from_error(&p, &e, None),
    };
    let dial = transport.dial();
    // A log of its own: the try is not the user's activity on a connection.
    let tracer = Tracer::new(ActivityLog::default(), p.display_name(), None);
    let opened = crate::open_backend_at(&dial.resolved, &dial.endpoint, &tracer, "-- sign-in check").await;
    match opened {
        Ok((backend, info)) => {
            backend.close().await;
            drop(transport);
            let user = if info.current_user.is_empty() { p.user.clone() } else { info.current_user };
            SignIn::Ok { user, server: info.version }
        }
        Err(e) => {
            drop(transport);
            let e = connect::classify(&dial.resolved, &format!("{e:#}"));
            let server = server_version(&dial.resolved).await;
            from_error(&p, &e, server)
        }
    }
}

/// What a failed connect means for a found connection.
pub(crate) fn from_error(p: &ConnectionProfile, e: &ConnectError, server: Option<String>) -> SignIn {
    let message = if e.message.trim().is_empty() { e.title.clone() } else { e.message.clone() };
    let lower = message.to_ascii_lowercase();
    let wants_password = lower.contains("no password")
        || lower.contains("password authentication")
        || lower.contains("using password: no")
        || lower.contains("password is required")
        || lower.contains("ora-01017");
    if matches!(
        e.kind,
        ConnectErrorKind::Unreachable | ConnectErrorKind::PortClosed { .. } | ConnectErrorKind::Timeout | ConnectErrorKind::TunnelFailed { .. }
    ) {
        return SignIn::Unreachable { message: e.title.clone() };
    }
    // What is not about the password says what it is.
    if let Some(what) = trouble::of(e, &message).and_then(|kind| trouble::sentence(kind, p)) {
        return SignIn::NeedsYou { what };
    }
    match e.kind {
        _ if p.password.is_empty() && (wants_password || e.kind == ConnectErrorKind::AuthFailed) => SignIn::NoPassword,
        _ if e.title.contains("tnsnames.ora") => SignIn::NeedsYou { what: e.title.clone() },
        ConnectErrorKind::AuthFailed => SignIn::Refused { message, server },
        _ => SignIn::NeedsYou { what: trouble::failed(&message) },
    }
}

/// The server's version when it says it before sign-in (MySQL's greeting);
/// `None` otherwise or through a tunnel.
async fn server_version(p: &ConnectionProfile) -> Option<String> {
    if p.engine != Engine::MySql || p.ssh.is_some() {
        return None;
    }
    let f = tokio::time::timeout(Duration::from_secs(1), crate::discover::probe_port(&p.host, p.port)).await.ok()??;
    f.version.map(|v| format!("{} {v}", f.product))
}
