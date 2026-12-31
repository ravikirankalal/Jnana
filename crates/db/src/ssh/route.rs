//! The hosts to sign in to, in order: a profile's hops as `~/.ssh/config`
//! resolves them, with the jumps it adds. What the form says wins.
//! Not here: reading the file ([`super::config`]), connecting ([`super`]).

use std::path::PathBuf;

use super::config::{HostConfig, SshConfig, expand, parse_jump};
use super::known_hosts::KnownHosts;
use super::tokens::{Tokens, expand_path};
use super::{Env, SshAuth, SshHop, SshSecret, SshTunnel};

/// How many jumps a config may chain before it is taken for a circle.
const MAX_JUMPS: usize = 8;

/// No `Debug`: it holds the saved secret.
#[derive(Clone)]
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
    /// Passphrases typed for the config's keys while this hop is reached.
    pub unlocked: Vec<(PathBuf, SshSecret)>,
    pub identity_files: Vec<PathBuf>,
    pub identities_only: bool,
    /// The agents' sockets, the one to try first first.
    pub agents: Vec<PathBuf>,
    /// The config reaches it through a program.
    pub proxy: Option<Proxy>,
    /// How the way led to it, as a question says it (set as it is reached).
    pub reached: String,
    /// The user's own known_hosts, where an agreed key is written.
    pub record_to: Option<PathBuf>,
    pub hash_known: bool,
    /// `StrictHostKeyChecking accept-new` or `no`: a new key is taken.
    pub takes_new: bool,
    /// The host as written means something only in the config.
    pub alias: bool,
    /// `~/.ssh`, where the keys ssh tries by itself are.
    pub ssh_dir: Option<PathBuf>,
    /// The name and port its key is recorded under: an alias of its own
    /// (`HostKeyAlias`) has no port.
    pub known_as: String,
    pub known_port: u16,
    pub known_hosts: Vec<PathBuf>,
    pub revoked_keys: Option<PathBuf>,
    /// `StrictHostKeyChecking yes`: an unrecorded key is refused.
    pub strict: bool,
    /// The config names a command for host keys, which isn't run.
    pub known_hosts_command: bool,
    /// Why it isn't connected to at all.
    pub refused: Option<String>,
    /// Which of the profile's hops it is, or leads to.
    pub declared: usize,
    /// Added by the config's `ProxyJump`.
    pub added: bool,
    /// The host, port and user as the profile has this hop; `None` for one
    /// the config added.
    pub written: Option<(String, u16, String)>,
}

/// Whether a name can only be a name: no leading "-", no space, control or
/// unseen character, nothing a shell reads. Every host's must be; a user's
/// where it goes into a program.
pub(super) fn safe_name(name: &str) -> bool {
    !name.starts_with('-')
        && !name.chars().any(|c| c.is_whitespace() || c.is_control() || super::ask::unseen(c) || "'\"`$\\;&<>|(){}".contains(c))
}

/// A `ProxyCommand` line, and where it stands.
#[derive(Clone)]
pub(super) struct Proxy {
    pub line: String,
    pub file: PathBuf,
    pub at: usize,
    /// The address is tried first: the host can show who it is there.
    pub direct_first: bool,
}

impl Hop {
    /// Whether its own key or authority is on record: a host that can show
    /// who it is. One whose files can't be read counts, and is refused there.
    fn is_recorded(&self) -> bool {
        KnownHosts::load(&self.known_hosts).map_or(true, |known| known.names_host(&self.known_as, self.known_port))
    }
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
    // A host typed in full whose key is on record was reached directly before
    // the config was read: that way goes first. Without a record, nothing
    // would tell that host from another at its address: the config's way.
    if found.proxy_jump.is_some() && !direct.alias && direct.is_recorded() {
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
    let (mut resolved, found) = resolve(hop, declared, added, config, env);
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
    if found.proxy_jump.is_none() && let Some(line) = found.proxy_command.clone() {
        if found.proxy_use_fdpass == Some(true) {
            resolved.refused.get_or_insert_with(|| {
                format!("The ProxyCommand of {} uses ProxyUseFdpass, which Jnana doesn’t support.", resolved.shown)
            });
        }
        let (file, at) = found.proxy_command_at.clone().unwrap_or_default();
        // Without a record nothing would tell that host from another at its
        // address: only the program leads to it.
        let direct_first = !resolved.alias && resolved.is_recorded();
        resolved.proxy = Some(Proxy { line, file, at, direct_first });
    }
    out.push(resolved);
    Ok(())
}

/// Where the config puts a hop as written.
pub(super) struct Address {
    pub typed: String,
    pub host: String,
    pub port: u16,
    /// The host as written means something only in the config.
    pub alias: bool,
}

pub(super) fn address(hop: &SshHop, config: &SshConfig) -> (Address, HostConfig) {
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
    (Address { typed, host, port, alias }, found)
}

/// Every host on the way `ssh` takes, in order, as the `host:port` the config
/// makes of each, its own jumps included; a first host reached through a
/// program says which. Which servers, not who signs in to them. Nothing is
/// read but the config.
pub(super) fn way(ssh: &SshTunnel, config: &SshConfig) -> Vec<String> {
    let mut out = Vec::new();
    for (at, hop) in ssh.hops().iter().enumerate() {
        if at == 0 {
            lead_way(hop, config, 0, &mut out);
        } else {
            out.push(stop(hop, config).0);
        }
    }
    out
}

/// [`lead_to`] for [`way`].
fn lead_way(hop: &SshHop, config: &SshConfig, depth: usize, out: &mut Vec<String>) {
    let (text, address, found) = stop(hop, config);
    match &found.proxy_jump {
        Some(jumps) if depth < MAX_JUMPS => {
            for (at, spec) in jumps.split(',').enumerate() {
                let jump = parse_jump(spec.trim());
                if at == 0 {
                    lead_way(&jump, config, depth + 1, out);
                } else {
                    out.push(stop(&jump, config).0);
                }
            }
        }
        _ => {
            if let Some(line) = &found.proxy_command {
                // The program's name and the host alone: the rest may hold a
                // secret, and even a digest of one could be guessed from the
                // disk.
                let program = format!("{} {} {}", program_name(line), address.host.to_ascii_lowercase(), ssh_destination(line));
                let digest = program.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
                out.push(format!("program-{digest:016x}"));
            }
        }
    }
    out.push(text);
}

/// The program a command line runs, without its folder: past `exec` and the
/// variables set for it.
fn program_name(line: &str) -> &str {
    let word = line.split_whitespace().find(|w| *w != "exec" && !w.contains('=')).unwrap_or_default();
    file_name(word)
}

fn file_name(word: &str) -> &str {
    let word = word.trim_matches(['"', '\'']);
    word.rsplit(['/', '\\']).next().unwrap_or(word)
}

/// The host an `ssh` in the command line goes to (`ssh -W %h:%p bastion`),
/// without its user: the bastion, where the line has one.
fn ssh_destination(line: &str) -> String {
    let mut words = line.split_whitespace().skip_while(|w| file_name(w) != "ssh").skip(1);
    while let Some(word) = words.next() {
        match word.strip_prefix('-') {
            // Options may stand together (`-qW`): the first that takes a value
            // takes the rest of the word, or the next one (`-p 22`, `-p22`).
            Some(options) => {
                if options.find(|c: char| "BbcDEeFIiJLlmOopQRSWw".contains(c)).is_some_and(|at| at + 1 == options.len()) {
                    words.next();
                }
            }
            None => {
                let word = word.trim_matches(['"', '\'']);
                return word.rsplit('@').next().unwrap_or(word).to_ascii_lowercase();
            }
        }
    }
    String::new()
}

fn stop(hop: &SshHop, config: &SshConfig) -> (String, Address, HostConfig) {
    let (address, found) = address(hop, config);
    (crate::connect::host_port(&address.host.to_ascii_lowercase(), address.port), address, found)
}

fn resolve(hop: &SshHop, declared: usize, added: bool, config: &SshConfig, env: &Env) -> (Hop, HostConfig) {
    let (Address { typed, host, port, alias }, found) = address(hop, config);
    // Likewise the user: a saved sign-in without one went as this computer's.
    let user = match (&hop.user, &found.user) {
        (typed, _) if !typed.is_empty() => typed.clone(),
        (_, Some(user)) if alias || hop.port_given.is_some() => user.clone(),
        _ => env.user.clone(),
    };
    let home = env.home.clone().unwrap_or_default();
    let known_as = found.host_key_alias.clone().unwrap_or_else(|| host.clone());
    let known_port = if found.host_key_alias.is_some() { 22 } else { port };
    let tokens = Tokens {
        home: &home,
        host: &host,
        written: &typed,
        known_as: found.host_key_alias.as_deref().unwrap_or(&typed),
        port,
        user: &user,
        local_user: &env.user,
        jump: found.proxy_jump.as_deref().unwrap_or_default(),
    };
    // A key file or socket that can't be expanded is simply not found.
    let path = |s: &str| expand_path(s, &tokens).unwrap_or_else(|_| PathBuf::from(s));
    let mut refused = None;
    // What says which key is right has to be read, or nothing is trusted.
    let mut checked = |setting: &str, s: &str| {
        expand_path(s, &tokens)
            .map_err(|part| {
                refused = Some(format!(
                    "{setting} in ~/.ssh/config has {part}, which Jnana can’t expand, so the key of {typed} can’t be checked without that known_hosts file."
                ));
            })
            .ok()
    };
    let none = |s: &&String| !s.eq_ignore_ascii_case("none");
    let mut known_hosts: Vec<PathBuf> = if !found.known_hosts.is_empty() {
        found.known_hosts.iter().filter(none).filter_map(|f| checked("UserKnownHostsFile", f)).collect()
    } else if env.home.is_some() {
        vec![home.join(".ssh/known_hosts"), home.join(".ssh/known_hosts2")]
    } else {
        Vec::new()
    };
    // As ssh: the first of the user's own files is the one written.
    let record_to = known_hosts.first().filter(|file| file.as_os_str() != "/dev/null").cloned();
    // Names go into a shell's command line and into known_hosts: one that
    // could mean something there is refused, as ssh does.
    let alias_of_key = found.host_key_alias.as_deref();
    let hosts = [("host", typed.as_str()), ("host", host.as_str())];
    let bad = hosts
        .into_iter()
        .chain(alias_of_key.map(|name| ("HostKeyAlias", name)))
        .find(|(_, name)| !safe_name(name))
        // A company's user names hold "\", "@", spaces and "$": what a shell
        // reads is refused only where the name goes into one (`%r`).
        .or_else(|| Some(("user", user.as_str())).filter(|(_, name)| name.starts_with('-') || name.chars().any(char::is_control)));
    let unsafe_name = bad.map(|(what, name)| {
        format!(
            "Jnana won’t pass on the {what} name “{}”: it has characters that could run a command or trust another server, so nothing ran.",
            super::ask::shown(name, 80)
        )
    });
    let says = found.strict_host_key_checking.as_deref().unwrap_or_default().to_ascii_lowercase();
    let takes_new = matches!(says.as_str(), "no" | "off" | "false" | "accept-new");
    known_hosts.extend(env.system_known_hosts.iter().cloned());
    let revoked_keys = found.revoked_host_keys.as_ref().filter(none).and_then(|f| checked("RevokedHostKeys", f));
    let auth = match &hop.auth {
        SshAuth::KeyFile(p) => SshAuth::KeyFile(expand(&home, &p.to_string_lossy())),
        other => other.clone(),
    };
    let no_agent = found.identity_agent.as_deref().is_some_and(|v| v.eq_ignore_ascii_case("none"));
    let mut agents: Vec<PathBuf> = match found.identity_agent.as_deref() {
        _ if no_agent => None,
        None | Some("SSH_AUTH_SOCK") => env.auth_sock.clone(),
        Some(v) => match v.strip_prefix('$').filter(|v| !v.starts_with('{')) {
            Some(name) => std::env::var_os(name).map(PathBuf::from),
            None => Some(path(v)),
        },
    }
    .into_iter()
    .collect();
    // For a host typed in full, this computer's agent still counts.
    if !alias
        && !no_agent
        && let Some(own) = env.auth_sock.clone()
        && !agents.contains(&own)
    {
        agents.push(own);
    }
    let resolved = Hop {
        // A jump the config adds is named with the user and port it goes by.
        label: if added { SshHop { host: typed.clone(), port, user: user.clone(), ..hop.clone() }.label() } else { hop.label() },
        identity_files: found.identity_files.iter().map(|f| path(f)).collect(),
        identities_only: found.identities_only.unwrap_or(false),
        agents,
        proxy: None,
        reached: String::new(),
        record_to,
        hash_known: found.hash_known_hosts == Some(true),
        takes_new,
        alias,
        ssh_dir: env.home.as_ref().map(|h| h.join(".ssh")),
        known_as,
        known_port,
        known_hosts,
        revoked_keys,
        strict: found.strict_host_key_checking.as_deref().is_some_and(|v| v.eq_ignore_ascii_case("yes") || v.eq_ignore_ascii_case("true")),
        known_hosts_command: found.known_hosts_command.as_ref().filter(none).is_some(),
        refused: unsafe_name.or(refused),
        written: (!added).then(|| (hop.host.clone(), hop.port, hop.user.clone())),
        shown: typed.clone(),
        host: host.clone(),
        port,
        user: user.clone(),
        auth,
        secret: hop.secret.clone(),
        unlocked: Vec::new(),
        declared,
        added,
    };
    (resolved, found)
}
