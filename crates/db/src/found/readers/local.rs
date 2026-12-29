//! What runs here: Docker and Podman containers (their clients are
//! `docker`'s), and `~/.ssh/config` forwards to a database port. The port
//! probes are async and live in `scan`.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::docker::{State, list};
use super::util::{expand, hit, keep};
use super::{Hit, Read};
use crate::ssh::config::{SshConfig, parse_jump};
use crate::{ConnectionProfile, Engine, SshAuth, SshHop, SshTunnel};

/// The longest both clients together may take, under the place's own limit.
const CONTAINERS_LIMIT: Duration = Duration::from_secs(8);

/// Running containers of Docker and Podman, with the password each was
/// started with (found connections sign in with it). The note says what
/// state each installed client is in.
pub(crate) fn containers(home: &Path, clients: &[PathBuf]) -> Read {
    let until = Instant::now() + CONTAINERS_LIMIT;
    let mut hits = Vec::new();
    let (mut installed, mut running) = (false, false);
    let mut troubles = Vec::new();
    for (program, label) in [("docker", "Docker"), ("podman", "Podman")] {
        let state = list(program, home, clients, until);
        installed |= !matches!(state, State::NotInstalled);
        match state {
            State::NotInstalled => {}
            State::NotRunning => troubles.push(format!("{label} not running")),
            State::NoPermission => troubles.push(format!("no permission to use {label}")),
            State::Silent => troubles.push(format!("{label} didn't answer")),
            State::Failed => troubles.push(format!("{label} couldn't be read")),
            State::Elsewhere(to) => troubles.push(format!("{label} points to another computer ({to}); not read")),
            State::Running(containers) => {
                running = true;
                for c in containers {
                    let mut p = c.found.to_profile();
                    if let Some(pw) = crate::discover::container_password(c.found.engine, c.found.user.as_deref(), &c.env) {
                        p.password = pw;
                    }
                    let name = c.found.container.clone().unwrap_or_default();
                    hits.push(hit("docker", label, Some(format!("container {name} ({})", c.image)), p));
                }
            }
        }
        keep(&hits);
    }
    let mut notes = Vec::new();
    if !installed {
        notes.push("Not installed".to_string());
    } else if running && hits.is_empty() {
        notes.push("Running, no databases".to_string());
    } else if hits.iter().any(|h| h.source.has_password) {
        notes.push("password from the container".to_string());
    }
    notes.extend(troubles);
    Read { hits, found: None, note: (!notes.is_empty()).then(|| notes.join(" · ")) }
}

pub(crate) fn ssh_config_path(home: &Path) -> PathBuf {
    home.join(".ssh/config")
}

/// The local ports the configuration's `LocalForward`s take, whatever they
/// lead to.
pub(crate) fn forwarded_ports(home: &Path) -> Vec<u16> {
    let Ok(Some(config)) = SshConfig::load(home) else { return Vec::new() };
    config
        .forwards()
        // `[bind:]port host:hostport`
        .filter_map(|v| v.split_whitespace().next()?.rsplit([':', '/']).next()?.parse().ok())
        .collect()
}

pub(crate) fn ssh(home: &Path) -> Read {
    let config = match SshConfig::load(home) {
        Ok(Some(c)) => c,
        Ok(None) => return Read::note("No SSH config"),
        Err(e) => return Read::note(e),
    };
    let hits = forwards_to_databases(home, &config);
    let n = hits.len();
    let note = Some(if n == 0 { "No forwards to a database port".to_string() } else { format!("{n} forward{} to a database port", if n == 1 { "" } else { "s" }) });
    Read { hits, found: None, note }
}

/// The engine a remote port means: its usual ports, and the common
/// alternates.
fn engine_for_port(port: u16) -> Option<Engine> {
    Engine::ALL.into_iter().find(|e| e.alternate_ports().contains(&port))
}

/// `[bind:]port host:hostport`: where it leads.
fn remote_of(forward: &str) -> Option<(String, u16)> {
    let (host, port) = forward.split_whitespace().nth(1)?.rsplit_once(':')?;
    Some((host.trim_matches(['[', ']']).to_string(), port.parse().ok()?))
}

/// `Host` blocks with `LocalForward` to a database port: each as a
/// connection to that host and port through an SSH tunnel to the block's
/// host (Jnana opens its own tunnel; the forward need not be running).
fn forwards_to_databases(home: &Path, config: &SshConfig) -> Vec<Hit> {
    let mut out = Vec::new();
    for (alias, forwards) in config.declared() {
        let found = config.lookup(alias, "");
        for (host, port) in forwards.into_iter().filter_map(remote_of) {
            let Some(engine) = engine_for_port(port) else { continue };
            let mut p = ConnectionProfile::new(engine);
            p.host = host;
            p.port = port;
            let mut t = SshTunnel::new(found.host_name.clone().unwrap_or_else(|| alias.to_string()), found.user.clone().unwrap_or_default());
            if let Some(port) = found.port {
                t.port = port;
            }
            if let Some(id) = found.identity_files.first() {
                t.auth = SshAuth::KeyFile(expand(home, id));
            }
            if let Some(jumps) = &found.proxy_jump {
                t.jumps = jumps.split(',').map(|j| jump_hop(config, parse_jump(j.trim()))).collect();
            }
            p.ssh = Some(t);
            p.name = format!("{} via {alias}", p.suggested_name());
            out.push(hit("ssh", "~/.ssh/config", Some(format!("SSH through {alias}")), p));
        }
    }
    out
}

/// A jump given as an alias resolves through its own entries.
fn jump_hop(config: &SshConfig, written: SshHop) -> SshHop {
    let found = config.lookup(&written.host, &written.user);
    SshHop {
        host: found.host_name.unwrap_or(written.host),
        port: if written.port != 22 { written.port } else { found.port.unwrap_or(22) },
        port_given: None,
        user: if written.user.is_empty() { found.user.unwrap_or_default() } else { written.user },
        ..written
    }
}
