//! The hosts to sign in to, in order: a profile's hops as `~/.ssh/config`
//! resolves them, with the jumps it adds. What the form says wins.
//! Not here: reading the file ([`super::config`]), connecting ([`super`]).

use std::path::PathBuf;

use super::config::{HostConfig, SshConfig, expand, parse_jump};
use super::{Env, SshAuth, SshHop, SshTunnel};

/// How many jumps a config may chain before it is taken for a circle.
const MAX_JUMPS: usize = 8;

#[derive(Debug)]
pub(super) struct Hop {
    /// As shown in the steps: the profile's label, or the jump the config adds.
    pub label: String,
    /// What the messages call it: the host as written.
    pub shown: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: SshAuth,
    pub secret: String,
    pub identity_files: Vec<PathBuf>,
    pub identities_only: bool,
    /// The agents' sockets, the one to try first first.
    pub agents: Vec<PathBuf>,
    /// The config reaches it through a command, which isn't run.
    pub proxy_command: bool,
    /// The host as written means something only in the config.
    pub alias: bool,
    /// `~/.ssh`, where the keys ssh tries by itself are.
    pub ssh_dir: Option<PathBuf>,
    /// The name its key is recorded under.
    pub known_as: String,
    pub known_hosts: Vec<PathBuf>,
    /// Which of the profile's hops it is, or leads to.
    pub declared: usize,
    /// Added by the config's `ProxyJump`.
    pub added: bool,
}

/// The way to the tunnel's host.
pub(super) struct Route {
    pub hops: Vec<Hop>,
    /// Through the config's jumps instead, for a first host typed in full
    /// that can't be reached directly.
    pub otherwise: Option<Vec<Hop>>,
}

/// `Err`: the profile's hop that can't be resolved, and why.
pub(super) fn route(ssh: &SshTunnel, env: &Env) -> Result<Route, (usize, String)> {
    let config = match &env.home {
        Some(home) => SshConfig::load(home).map_err(|e| (0, format!("The SSH config can’t be used: {e}.")))?.unwrap_or_default(),
        None => SshConfig::default(),
    };
    let declared = ssh.hops();
    let Some((first, rest)) = declared.split_first() else { return Ok(Route { hops: Vec::new(), otherwise: None }) };
    let rest: Vec<(usize, &SshHop)> = (1..).zip(rest).collect();
    let after = |mut way: Vec<Hop>| {
        way.extend(rest.iter().map(|(i, hop)| resolve(hop, *i, false, &config, env).0));
        way
    };
    let through_jumps = || {
        let mut way = Vec::new();
        lead_to(first, 0, false, &config, env, &mut Vec::new(), &mut way).map(|()| way)
    };
    // As ssh: only the first host's own way there is the config's to say.
    let (direct, found) = resolve(first, 0, false, &config, env);
    // A host typed in full was reached directly before the config was read:
    // that way goes first. A config whose jumps lead nowhere offers none.
    if found.proxy_jump.is_some() && !direct.alias {
        let otherwise = through_jumps().ok().map(&after);
        return Ok(Route { hops: after(vec![direct]), otherwise });
    }
    Ok(Route { hops: after(through_jumps().map_err(|e| (0, e))?), otherwise: None })
}

/// Adds `hop` after the jumps its config asks for.
fn lead_to(
    hop: &SshHop,
    declared: usize,
    added: bool,
    config: &SshConfig,
    env: &Env,
    seen: &mut Vec<String>,
    out: &mut Vec<Hop>,
) -> Result<(), String> {
    let (resolved, found) = resolve(hop, declared, added, config, env);
    if let Some(jumps) = &found.proxy_jump {
        if seen.len() >= MAX_JUMPS || seen.contains(&hop.host) {
            return Err(format!("The ProxyJump of {} in ~/.ssh/config leads back to itself.", hop.host));
        }
        seen.push(hop.host.clone());
        for (at, spec) in jumps.split(',').enumerate() {
            let jump = parse_jump(spec.trim());
            if at == 0 {
                lead_to(&jump, declared, true, config, env, seen, out)?;
            } else {
                out.push(resolve(&jump, declared, true, config, env).0);
            }
        }
    }
    // Named only if the direct way fails: a host saved before the config
    // was read may well be reached without it.
    let proxy_command = found.proxy_jump.is_none() && found.proxy_command.is_some();
    out.push(Hop { proxy_command, ..resolved });
    Ok(())
}

fn resolve(hop: &SshHop, declared: usize, added: bool, config: &SshConfig, env: &Env) -> (Hop, HostConfig) {
    let typed = hop.host.trim().trim_start_matches('[').trim_end_matches(']').to_string();
    let found = config.lookup(&typed, &hop.user);
    let host = found.host_name.clone().unwrap_or_else(|| typed.clone());
    // A name that only means something in the config: one it gives another
    // address, or a short name it declares. A host typed in full is not one.
    let alias = !host.eq_ignore_ascii_case(&typed)
        || (config.declares(&typed) && !typed.contains('.') && typed.parse::<std::net::IpAddr>().is_err());
    // What the person set wins. 22 saved before it was kept whether they set
    // it stays 22 for a host typed in full.
    let port = match hop.port_given {
        _ if hop.port != 22 => hop.port,
        Some(true) => 22,
        None if !alias => 22,
        _ => found.port.unwrap_or(22),
    };
    // Likewise the user: a saved sign-in without one went as this computer's.
    let user = match (&hop.user, &found.user) {
        (typed, _) if !typed.is_empty() => typed.clone(),
        (_, Some(user)) if alias || hop.port_given.is_some() => user.clone(),
        _ => env.user.clone(),
    };
    let home = env.home.clone().unwrap_or_default();
    let path = |s: &str| {
        let s = s
            .replace("%d", &home.to_string_lossy())
            .replace("%h", &host)
            .replace("%r", &user)
            .replace("%u", &env.user)
            .replace("%p", &port.to_string());
        expand(&home, &s)
    };
    let auth = match &hop.auth {
        SshAuth::KeyFile(p) => SshAuth::KeyFile(expand(&home, &p.to_string_lossy())),
        other => other.clone(),
    };
    let mut agents: Vec<PathBuf> = match found.identity_agent.as_deref() {
        None | Some("SSH_AUTH_SOCK") => env.auth_sock.clone(),
        Some(v) if v.eq_ignore_ascii_case("none") => None,
        Some(v) => match v.strip_prefix('$') {
            Some(name) => std::env::var_os(name.trim_matches(['{', '}'])).map(PathBuf::from),
            None => Some(path(v)),
        },
    }
    .into_iter()
    .collect();
    // For a host typed in full, this computer's agent still counts.
    if !alias
        && let Some(own) = env.auth_sock.clone()
        && !agents.contains(&own)
    {
        agents.push(own);
    }
    let mut known_hosts: Vec<PathBuf> = if !found.known_hosts.is_empty() {
        found.known_hosts.iter().map(|f| path(f)).collect()
    } else if env.home.is_some() {
        vec![home.join(".ssh/known_hosts"), home.join(".ssh/known_hosts2")]
    } else {
        Vec::new()
    };
    known_hosts.extend(env.system_known_hosts.iter().cloned());
    let resolved = Hop {
        // A jump the config adds is named with the user and port it goes by.
        label: if added { SshHop { host: typed.clone(), port, user: user.clone(), ..hop.clone() }.label() } else { hop.label() },
        shown: typed,
        known_as: found.host_key_alias.clone().unwrap_or_else(|| host.clone()),
        identity_files: found.identity_files.iter().map(|f| path(f)).collect(),
        identities_only: found.identities_only && alias,
        agents,
        proxy_command: false,
        alias,
        ssh_dir: env.home.as_ref().map(|h| h.join(".ssh")),
        known_hosts,
        host,
        port,
        user,
        auth,
        secret: hop.secret.clone(),
        declared,
        added,
    };
    (resolved, found)
}
