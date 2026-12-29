//! The user's `~/.ssh/config`, read once for both its users: what it says of
//! a host being signed in to, and the forwards it declares.
//! Not here: what a profile makes of it ([`super::route`], `found`).

use std::path::{Path, PathBuf};

use crate::{SshAuth, SshHop};

/// The largest file read, and how deep `Include` goes.
const MAX_FILE: u64 = 1024 * 1024;
const MAX_DEPTH: usize = 8;

#[derive(Debug, Clone)]
enum Cond {
    Host(Vec<String>),
    /// `Match`: every `(criterion, patterns)` must hold.
    Match(Vec<(String, Vec<String>)>),
}

#[derive(Debug)]
struct Entry {
    /// Every condition that must hold: an included file's lines keep the
    /// block they were included in.
    conds: Vec<Cond>,
    /// The `Host` or `Match` line it stands under.
    block: usize,
    key: String,
    value: String,
}

#[derive(Debug, Default)]
pub(crate) struct SshConfig {
    entries: Vec<Entry>,
    /// Each `Host` line with a name without wildcards: its block, its name.
    declared: Vec<(usize, String)>,
    blocks: usize,
}

/// What ssh would connect with for one host; `None`: the file says nothing.
#[derive(Debug, Default, Clone)]
pub(crate) struct HostConfig {
    pub host_name: Option<String>,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub identity_files: Vec<String>,
    pub identities_only: bool,
    pub identity_agent: Option<String>,
    /// `ProxyJump`, when it came before any `ProxyCommand`.
    pub proxy_jump: Option<String>,
    pub proxy_command: Option<String>,
    pub host_key_alias: Option<String>,
    pub known_hosts: Vec<String>,
}

impl SshConfig {
    /// `home/.ssh/config` with what it includes; `None` without one.
    pub(crate) fn load(home: &Path) -> Result<Option<Self>, String> {
        let Some(text) = read(&home.join(".ssh/config"))? else { return Ok(None) };
        let mut config = Self::default();
        config.add(home, &text, &[], 0, 0);
        Ok(Some(config))
    }

    fn add(&mut self, home: &Path, text: &str, outer: &[Cond], outer_block: usize, depth: usize) {
        let mut own: Option<Cond> = None;
        let mut block = outer_block;
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once(|c: char| c.is_whitespace() || c == '=') else { continue };
            let key = key.to_ascii_lowercase();
            let value = value.trim();
            let value = value.strip_prefix('=').unwrap_or(value).trim();
            match key.as_str() {
                "host" => {
                    let patterns: Vec<String> = value.split_whitespace().map(|p| unquote(p).to_string()).collect();
                    self.blocks += 1;
                    block = self.blocks;
                    if let Some(name) = patterns.iter().find(|p| !p.contains(['*', '?', '!'])) {
                        self.declared.push((block, name.clone()));
                    }
                    own = Some(Cond::Host(patterns));
                }
                "match" => {
                    self.blocks += 1;
                    block = self.blocks;
                    own = Some(Cond::Match(criteria(value)));
                }
                "include" => {
                    if depth >= MAX_DEPTH {
                        continue;
                    }
                    let conds: Vec<Cond> = outer.iter().cloned().chain(own.clone()).collect();
                    for name in value.split_whitespace().take(16) {
                        let name = unquote(name);
                        let path = expand(home, name);
                        let path = if path.is_absolute() { path } else { home.join(".ssh").join(path) };
                        for path in matching(&path) {
                            if let Ok(Some(more)) = read(&path) {
                                self.add(home, &more, &conds, block, depth + 1);
                            }
                        }
                    }
                }
                _ => {
                    let conds = outer.iter().cloned().chain(own.clone()).collect();
                    self.entries.push(Entry { conds, block, key, value: value.to_string() });
                }
            }
        }
    }

    /// Whether a `Host` line names `name` itself.
    pub(crate) fn declares(&self, name: &str) -> bool {
        self.declared.iter().any(|(_, n)| n.eq_ignore_ascii_case(name))
    }

    /// What applies to `alias`, the name as typed; `user` as typed, or empty.
    /// The first value of each wins, as in OpenSSH.
    pub(crate) fn lookup(&self, alias: &str, user: &str) -> HostConfig {
        let mut found = HostConfig::default();
        for entry in &self.entries {
            let host = found.host_name.clone().unwrap_or_else(|| alias.to_string());
            let user_now = if user.is_empty() { found.user.clone().unwrap_or_default() } else { user.to_string() };
            if !entry.conds.iter().all(|c| holds(c, alias, &host, &user_now)) {
                continue;
            }
            let value = unquote(&entry.value);
            let first = |slot: &mut Option<String>| {
                slot.get_or_insert_with(|| value.to_string());
            };
            match entry.key.as_str() {
                "hostname" => {
                    found.host_name.get_or_insert_with(|| value.replace("%h", alias));
                }
                "user" => first(&mut found.user),
                "port" => found.port = found.port.or_else(|| value.parse().ok()),
                "identityfile" => found.identity_files.push(value.to_string()),
                "identitiesonly" => found.identities_only |= value.eq_ignore_ascii_case("yes"),
                "identityagent" => first(&mut found.identity_agent),
                "proxyjump" if found.proxy_command.is_none() => first(&mut found.proxy_jump),
                "proxycommand" if found.proxy_jump.is_none() => first(&mut found.proxy_command),
                "hostkeyalias" => first(&mut found.host_key_alias),
                "userknownhostsfile" if found.known_hosts.is_empty() => {
                    found.known_hosts = entry.value.split_whitespace().map(|p| unquote(p).to_string()).collect();
                }
                _ => {}
            }
        }
        let none = |v: &Option<String>| v.as_deref().is_some_and(|v| v.eq_ignore_ascii_case("none"));
        if none(&found.proxy_jump) {
            found.proxy_jump = None;
        }
        if none(&found.proxy_command) {
            found.proxy_command = None;
        }
        found
    }

    /// Each declared host with its own `LocalForward` values, in file order.
    pub(crate) fn declared(&self) -> impl Iterator<Item = (&str, Vec<&str>)> {
        self.declared.iter().map(|(block, name)| {
            let forwards = self.entries.iter().filter(|e| e.block == *block && e.key == "localforward");
            (name.as_str(), forwards.map(|e| e.value.as_str()).collect())
        })
    }

    /// Every `LocalForward` value, under whatever block.
    pub(crate) fn forwards(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().filter(|e| e.key == "localforward").map(|e| e.value.as_str())
    }
}

/// A `ProxyJump` entry, `[ssh://][user@]host[:port]` with an IPv6 address in
/// brackets, as a hop as written.
pub(crate) fn parse_jump(spec: &str) -> SshHop {
    let spec = spec.strip_prefix("ssh://").unwrap_or(spec).trim_end_matches('/');
    let (user, rest) = spec.rsplit_once('@').unwrap_or(("", spec));
    let (host, port) = match rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
        Some((host, tail)) => (host, tail.strip_prefix(':').and_then(|p| p.parse().ok())),
        None => match rest.split_once(':') {
            Some((host, port)) if !port.contains(':') => (host, port.parse().ok()),
            _ => (rest, None),
        },
    };
    let port_given = Some(port.is_some());
    SshHop { host: host.into(), port: port.unwrap_or(22), port_given, user: user.into(), auth: SshAuth::Agent, secret: String::new() }
}

fn unquote(value: &str) -> &str {
    value.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(value)
}

fn criteria(value: &str) -> Vec<(String, Vec<String>)> {
    let mut words = value.split_whitespace();
    let mut out = Vec::new();
    while let Some(word) = words.next() {
        let word = word.to_ascii_lowercase();
        let patterns = match word.trim_start_matches('!') {
            "all" | "canonical" | "final" => Vec::new(),
            _ => words.next().map(|w| unquote(w).split(',').map(str::to_string).collect()).unwrap_or_default(),
        };
        out.push((word, patterns));
    }
    out
}

fn holds(cond: &Cond, alias: &str, host: &str, user: &str) -> bool {
    match cond {
        Cond::Host(patterns) => matches_list(patterns, alias),
        // `exec`, `canonical` and what else isn't read: the block is not
        // applied rather than guessed at.
        Cond::Match(criteria) => criteria.iter().all(|(word, patterns)| {
            let (negated, word) = match word.strip_prefix('!') {
                Some(w) => (true, w),
                None => (false, word.as_str()),
            };
            let held = match word {
                "all" => true,
                "host" => matches_list(patterns, host),
                "originalhost" => matches_list(patterns, alias),
                "user" => matches_list(patterns, user),
                _ => return false,
            };
            held != negated
        }),
    }
}

/// Whether `name` matches a pattern list: one positive pattern, and no
/// negated one.
pub(super) fn matches_list<S: AsRef<str>>(patterns: &[S], name: &str) -> bool {
    let mut matched = false;
    for pattern in patterns {
        let pattern = pattern.as_ref();
        match pattern.strip_prefix('!') {
            Some(not) if glob(not, name) => return false,
            Some(_) => {}
            None => matched |= glob(pattern, name),
        }
    }
    matched
}

/// `*` and `?`, without regard to case.
fn glob(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let n: Vec<char> = name.to_lowercase().chars().collect();
    let (mut i, mut j, mut star) = (0, 0, None);
    while j < n.len() {
        if i < p.len() && p[i] == '*' {
            star = Some((i, j));
            i += 1;
        } else if i < p.len() && (p[i] == '?' || p[i] == n[j]) {
            i += 1;
            j += 1;
        } else if let Some((si, sj)) = star {
            i = si + 1;
            j = sj + 1;
            star = Some((si, sj + 1));
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == '*')
}

/// `~` and `$HOME` at the start of a path.
pub(super) fn expand(home: &Path, s: &str) -> PathBuf {
    let s = unquote(s.trim());
    match s.strip_prefix("~/").or_else(|| s.strip_prefix("$HOME/")).or_else(|| s.strip_prefix("${HOME}/")) {
        Some(rest) => home.join(rest),
        None if s == "~" => home.to_path_buf(),
        None => PathBuf::from(s),
    }
}

/// Only a file (never a FIFO or a device), of a sane size.
fn read(path: &Path) -> Result<Option<String>, String> {
    let meta = match std::fs::metadata(path) {
        Ok(m) if m.is_file() => m,
        Ok(_) => return Ok(None),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("couldn't read {} ({e})", path.display())),
    };
    if meta.len() > MAX_FILE {
        return Err(format!("{} is too large to read", path.display()));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("couldn't read {} ({e})", path.display()))?;
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

/// The files an `Include` path names, sorted; hidden files are not matched
/// by `*`, as in OpenSSH.
fn matching(path: &Path) -> Vec<PathBuf> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (Some(_), Some(dir)) = (name.find(['*', '?']), path.parent()) else { return vec![path.to_path_buf()] };
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            let n = e.file_name();
            let n = n.to_string_lossy();
            !n.starts_with('.') && glob(&name, &n)
        })
        .map(|e| e.path())
        .take(32)
        .collect();
    out.sort();
    out
}
