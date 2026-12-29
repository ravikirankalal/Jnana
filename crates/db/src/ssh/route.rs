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
    pub agent: Option<PathBuf>,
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

/// `Err`: the profile's hop that can't be resolved, and why.
pub(super) fn route(ssh: &SshTunnel, env: &Env) -> Result<Vec<Hop>, (usize, String)> {
    let config = match &env.home {
        Some(home) => SshConfig::load(home).map_err(|e| (0, format!("The SSH config can’t be used: {e}.")))?.unwrap_or_default(),
        None => SshConfig::default(),
    };
    let mut out = Vec::new();
    for (i, hop) in ssh.hops().iter().enumerate() {
        // As ssh: only the first host's own way there is the config's to say.
        if i == 0 {
            lead_to(hop, i, false, &config, env, &mut Vec::new(), &mut out).map_err(|e| (i, e))?;
        } else {
            out.push(resolve(hop, i, false, &config, env).0);
        }
    }
    Ok(out)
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
    } else if found.proxy_command.is_some() {
        return Err(format!(
            "{} is reached by a ProxyCommand in ~/.ssh/config, which Jnana doesn’t run yet. Use ProxyJump, or open the tunnel yourself.",
            hop.host
        ));
    }
    out.push(resolved);
    Ok(())
}

fn resolve(hop: &SshHop, declared: usize, added: bool, config: &SshConfig, env: &Env) -> (Hop, HostConfig) {
    let typed = hop.host.trim().trim_start_matches('[').trim_end_matches(']').to_string();
    let found = config.lookup(&typed, &hop.user);
    let host = found.host_name.clone().unwrap_or_else(|| typed.clone());
    // 22 is the form's default: taken as not said.
    let port = if hop.port != 22 { hop.port } else { found.port.unwrap_or(22) };
    let user = match (&hop.user, &found.user) {
        (typed, _) if !typed.is_empty() => typed.clone(),
        (_, Some(user)) => user.clone(),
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
    let agent = match found.identity_agent.as_deref() {
        None | Some("SSH_AUTH_SOCK") => env.auth_sock.clone(),
        Some(v) if v.eq_ignore_ascii_case("none") => None,
        Some(v) => match v.strip_prefix('$') {
            Some(name) => std::env::var_os(name.trim_matches(['{', '}'])).map(PathBuf::from),
            None => Some(path(v)),
        },
    };
    let mut known_hosts: Vec<PathBuf> = if !found.known_hosts.is_empty() {
        found.known_hosts.iter().map(|f| path(f)).collect()
    } else if env.home.is_some() {
        vec![home.join(".ssh/known_hosts"), home.join(".ssh/known_hosts2")]
    } else {
        Vec::new()
    };
    known_hosts.extend(env.system_known_hosts.iter().cloned());
    let resolved = Hop {
        label: hop.label(),
        shown: typed,
        known_as: found.host_key_alias.clone().unwrap_or_else(|| host.clone()),
        identity_files: found.identity_files.iter().map(|f| path(f)).collect(),
        identities_only: found.identities_only,
        agent,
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
