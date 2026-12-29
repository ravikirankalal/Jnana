//! What runs here: Docker and Podman containers (their clients are
//! `docker`'s), and `~/.ssh/config` forwards to a database port. The port
//! probes are async and live in `scan`.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::docker::{State, list};
use super::util::{expand, hit, keep, read_text};
use super::{Hit, Read};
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

/// `~/.ssh/config` with what it includes; `None` without one.
fn config_text(home: &Path) -> Result<Option<String>, String> {
    let Some(mut text) = read_text(&ssh_config_path(home))? else { return Ok(None) };
    // `Include` once; relative paths are under ~/.ssh, and a `*` in the file
    // name (`config.d/*`) is expanded.
    let includes: Vec<String> = text
        .lines()
        .filter_map(|l| {
            let l = l.trim();
            let (k, v) = l.split_once(char::is_whitespace)?;
            k.eq_ignore_ascii_case("include").then(|| v.trim().to_string())
        })
        .collect();
    for inc in includes.iter().flat_map(|v| v.split_whitespace()).take(16) {
        let p = if inc.starts_with('~') || inc.starts_with('/') { expand(home, inc) } else { home.join(".ssh").join(inc) };
        for p in matching(&p) {
            if let Ok(Some(more)) = read_text(&p) {
                text.push('\n');
                text.push_str(&more);
            }
        }
    }
    Ok(Some(text))
}

/// The local ports the configuration's `LocalForward`s take, whatever they
/// lead to.
pub(crate) fn forwarded_ports(home: &Path) -> Vec<u16> {
    let text = config_text(home).ok().flatten().unwrap_or_default();
    text.lines()
        .filter_map(|line| {
            let (k, v) = line.trim().split_once(|c: char| c.is_whitespace() || c == '=')?;
            if !k.eq_ignore_ascii_case("localforward") {
                return None;
            }
            // `[bind:]port host:hostport`
            let local = v.trim().trim_start_matches('=').trim().split_whitespace().next()?;
            local.rsplit([':', '/']).next()?.parse().ok()
        })
        .collect()
}

pub(crate) fn ssh(home: &Path) -> Read {
    let text = match config_text(home) {
        Ok(Some(t)) => t,
        Ok(None) => return Read::note("No SSH config"),
        Err(e) => return Read::note(e),
    };
    let hits = ssh_config_parse(home, &text);
    let n = hits.len();
    let note = Some(if n == 0 { "No forwards to a database port".to_string() } else { format!("{n} forward{} to a database port", if n == 1 { "" } else { "s" }) });
    Read { hits, found: None, note }
}

/// The files an `Include` path names, sorted; hidden files are not matched
/// by `*`, as in OpenSSH.
fn matching(path: &Path) -> Vec<PathBuf> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (Some((before, after)), Some(dir)) = (name.split_once('*'), path.parent()) else { return vec![path.to_path_buf()] };
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            let n = e.file_name();
            let n = n.to_string_lossy();
            !n.starts_with('.') && n.len() >= before.len() + after.len() && n.starts_with(before) && n.ends_with(after)
        })
        .map(|e| e.path())
        .take(32)
        .collect();
    out.sort();
    out
}

/// The engine a remote port means: its usual ports, and the common
/// alternates.
fn engine_for_port(port: u16) -> Option<Engine> {
    Engine::ALL.into_iter().find(|e| e.alternate_ports().contains(&port))
}

/// `Host` blocks with `LocalForward` to a database port: each as a
/// connection to that host and port through an SSH tunnel to the block's
/// host (Jnana opens its own tunnel; the forward need not be running).
pub(crate) fn ssh_config_parse(home: &Path, text: &str) -> Vec<Hit> {
    #[derive(Default)]
    struct Block {
        alias: String,
        host_name: Option<String>,
        user: Option<String>,
        port: Option<u16>,
        identity: Option<String>,
        jump: Option<String>,
        forwards: Vec<(String, u16)>,
    }
    let mut blocks: Vec<Block> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (k, v) = match line.split_once(|c: char| c.is_whitespace() || c == '=') {
            Some((k, v)) => (k.trim().to_ascii_lowercase(), v.trim().trim_start_matches('=').trim().to_string()),
            None => continue,
        };
        if k == "host" {
            // The first pattern without wildcards names the block.
            let alias = v.split_whitespace().find(|a| !a.contains(['*', '?', '!'])).unwrap_or("").to_string();
            blocks.push(Block { alias, ..Block::default() });
            continue;
        }
        if k == "match" {
            blocks.push(Block::default());
            continue;
        }
        let Some(b) = blocks.last_mut() else { continue };
        match k.as_str() {
            "hostname" => b.host_name = Some(v),
            "user" => b.user = Some(v),
            "port" => b.port = v.parse().ok(),
            "identityfile" => {
                b.identity.get_or_insert(v);
            }
            "proxyjump" => b.jump = Some(v),
            "localforward" => {
                // `[bind:]port host:hostport`
                let mut parts = v.split_whitespace();
                let _local = parts.next();
                let Some(remote) = parts.next() else { continue };
                let (h, p) = match remote.rsplit_once(':') {
                    Some((h, p)) => (h.trim_matches(['[', ']']).to_string(), p.parse::<u16>().ok()),
                    None => continue,
                };
                if let Some(p) = p {
                    b.forwards.push((h, p));
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for b in blocks.iter().filter(|b| !b.alias.is_empty()) {
        for (host, port) in &b.forwards {
            let Some(engine) = engine_for_port(*port) else { continue };
            let mut p = ConnectionProfile::new(engine);
            p.host = host.clone();
            p.port = *port;
            let mut t = SshTunnel::new(b.host_name.clone().unwrap_or_else(|| b.alias.clone()), b.user.clone().unwrap_or_default());
            if let Some(port) = b.port {
                t.port = port;
            }
            if let Some(id) = &b.identity {
                t.auth = SshAuth::KeyFile(expand(home, id));
            }
            if let Some(jump) = b.jump.as_deref().filter(|j| !j.eq_ignore_ascii_case("none")) {
                t.jumps = jump.split(',').map(|j| jump_hop(&blocks_lookup(&blocks, j.trim()))).collect();
            }
            p.ssh = Some(t);
            p.name = format!("{} via {}", p.suggested_name(), b.alias);
            out.push(hit("ssh", "~/.ssh/config", Some(format!("SSH through {}", b.alias)), p));
        }
    }

    /// A jump given as an alias resolves through its own block.
    fn blocks_lookup(blocks: &[Block], jump: &str) -> (String, Option<String>, Option<u16>) {
        let (user, rest) = match jump.split_once('@') {
            Some((u, r)) => (Some(u.to_string()), r),
            None => (None, jump),
        };
        let (host, port) = match rest.rsplit_once(':') {
            Some((h, p)) if p.parse::<u16>().is_ok() => (h.to_string(), p.parse().ok()),
            _ => (rest.to_string(), None),
        };
        match blocks.iter().find(|b| b.alias == host) {
            Some(b) => (b.host_name.clone().unwrap_or(host), user.or_else(|| b.user.clone()), port.or(b.port)),
            None => (host, user, port),
        }
    }
    fn jump_hop((host, user, port): &(String, Option<String>, Option<u16>)) -> SshHop {
        SshHop { host: host.clone(), port: port.unwrap_or(22), user: user.clone().unwrap_or_default(), auth: SshAuth::Agent, secret: String::new() }
    }
    out
}
