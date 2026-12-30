//! What Jnana may contact without being asked: only a database on this
//! computer, and what it takes to sign in to one.
//!
//! Not here: who listens on a local port (`listening`); when a check or a
//! sign-in happens, and that it happens once (`connections::discovery`).

use std::path::Path;

use super::listening::{self, Listener, Listening};
use crate::{ConnectionProfile, Engine, Environment};

/// Whether `host` names this computer.
pub fn is_local(host: &str) -> bool {
    matches!(host.trim().to_ascii_lowercase().as_str(), "localhost" | "127.0.0.1" | "::1" | "0.0.0.0" | "host.docker.internal")
}

/// Whether opening `p` is meant to reach no other computer: a local host and
/// no SSH tunnel. A TNS alias is judged by the address it resolves to, never
/// by the host saved beside it; one that doesn't resolve is not here.
pub fn ends_here(p: &ConnectionProfile) -> bool {
    p.ssh.is_none() && p.reach_target().is_some_and(|(host, _)| is_local(&host))
}

/// Whether Jnana may knock on `p`'s port without being asked: it ends here,
/// and what listens is of this computer (a server, a container, or a process
/// only another account sees). A forward and a process Jnana doesn't know are
/// left alone; where nobody listens there is nothing to knock on.
pub fn may_knock(p: &ConnectionProfile, listening: &Listening) -> bool {
    ends_here(p) && p.reach_target().is_some_and(|(_, port)| local_listener(listening.of(port)))
}

/// Whether what listens may be contacted: the port probe's rule too.
pub(crate) fn local_listener(listener: Listener) -> bool {
    matches!(listener, Listener::Server | Listener::Database | Listener::Container | Listener::Hidden)
}

/// Whether Jnana may sign in to `p` without being asked. Never Production,
/// never Oracle without a password, and only where the port is a local
/// database server's or a database container's, and nobody else's beside it.
pub fn may_sign_in(p: &ConnectionProfile, listening: &Listening) -> bool {
    if !ends_here(p) || p.environment == Some(Environment::Production) {
        return false;
    }
    if p.engine == Engine::Oracle && p.password.is_empty() {
        return false;
    }
    let Some((_, port)) = p.reach_target() else { return false };
    matches!(listening.of(port), Listener::Server | Listener::Database) && !listening.shared(port)
}

/// [`may_sign_in`] with this computer's ports as they are now.
pub async fn may_sign_in_now(p: &ConnectionProfile) -> bool {
    if !ends_here(p) {
        return false;
    }
    let ports: Vec<u16> = p.reach_target().map(|(_, port)| port).into_iter().collect();
    let home = dirs::home_dir().unwrap_or_default();
    let listening = tokio::task::spawn_blocking(move || listening::now(&home, &ports)).await.unwrap_or_default();
    may_sign_in(p, &listening)
}

/// The ports of this computer as they are now, with the SSH forwards of
/// `home`'s configuration; containers are asked about when something listens
/// on one of `ports`. Blocking.
pub fn listening_now(home: &Path, ports: &[u16]) -> Listening {
    listening::now(home, ports)
}
