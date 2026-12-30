//! The user's `~/.ssh/config`, read once for both its users: what it says of
//! a host being signed in to, and the forwards it declares.
//! Not here: what a profile makes of it ([`super::route`], `found`).

use std::path::{Path, PathBuf};

use crate::{SshAuth, SshHop};

/// The largest file read, how deep `Include` goes, and how many files one
/// name in it may stand for. Past any of them the config is refused: what is
/// left out could have said how a host's key is checked.
const MAX_FILE: u64 = 1024 * 1024;
const MAX_DEPTH: usize = 8;
const MAX_MATCHES: usize = 256;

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
    /// Its file and line.
    at: (PathBuf, usize),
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
    pub identities_only: Option<bool>,
    pub identity_agent: Option<String>,
    pub strict_host_key_checking: Option<String>,
    pub revoked_host_keys: Option<String>,
    /// Never run.
    pub known_hosts_command: Option<String>,
    /// `ProxyJump`, when it came before any `ProxyCommand`.
    pub proxy_jump: Option<String>,
    pub proxy_command: Option<String>,
    /// The file and line `proxy_command` stands on.
    pub proxy_command_at: Option<(PathBuf, usize)>,
    pub proxy_use_fdpass: Option<bool>,
    pub hash_known_hosts: Option<bool>,
    pub host_key_alias: Option<String>,
    pub known_hosts: Vec<String>,
}

impl SshConfig {
    /// `home/.ssh/config` with what it includes; `None` without one.
    pub(crate) fn load(home: &Path) -> Result<Option<Self>, String> {
        let Some(text) = read(&home.join(".ssh/config"))? else { return Ok(None) };
        let mut config = Self::default();
        config.add(home, &home.join(".ssh/config"), &text, &[], 0, 0)?;
        Ok(Some(config))
    }

    fn add(&mut self, home: &Path, file: &Path, text: &str, outer: &[Cond], outer_block: usize, depth: usize) -> Result<(), String> {
        let mut own: Option<Cond> = None;
        let mut block = outer_block;
        for (number, line) in text.lines().enumerate() {
            let line = uncommented(line).trim();
            if line.is_empty() {
                continue;
            }
            let Some((key, value)) = line.split_once(|c: char| c.is_whitespace() || c == '=') else { continue };
            let key = key.to_ascii_lowercase();
            let value = value.trim();
            let value = value.strip_prefix('=').unwrap_or(value).trim();
            match key.as_str() {
                "host" => {
                    let patterns = arguments(value);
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
                        return Err(format!("Include {value} is nested too deeply"));
                    }
                    let conds: Vec<Cond> = outer.iter().cloned().chain(own.clone()).collect();
                    for name in arguments(value) {
                        let path = expand(home, &name);
                        let path = if path.is_absolute() { path } else { home.join(".ssh").join(path) };
                        for path in matching(&path)? {
                            if let Some(more) = read(&path)? {
                                self.add(home, &path, &more, &conds, block, depth + 1)?;
                            }
                        }
                    }
                }
                _ => {
                    let conds = outer.iter().cloned().chain(own.clone()).collect();
                    self.entries.push(Entry { conds, block, key, value: value.to_string(), at: (file.to_path_buf(), number + 1) });
                }
            }
        }
        Ok(())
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
                "identitiesonly" => {
                    found.identities_only.get_or_insert(value.eq_ignore_ascii_case("yes") || value.eq_ignore_ascii_case("true"));
                }
                "stricthostkeychecking" => first(&mut found.strict_host_key_checking),
                "revokedhostkeys" => first(&mut found.revoked_host_keys),
                "knownhostscommand" => first(&mut found.known_hosts_command),
                "identityagent" => first(&mut found.identity_agent),
                "proxyjump" if found.proxy_command.is_none() => first(&mut found.proxy_jump),
                // The shell's to read, quotes and all.
                "proxycommand" if found.proxy_jump.is_none() && found.proxy_command.is_none() => {
                    found.proxy_command = Some(entry.value.clone());
                    found.proxy_command_at = Some(entry.at.clone());
                }
                "proxyusefdpass" => {
                    found.proxy_use_fdpass.get_or_insert(value.eq_ignore_ascii_case("yes") || value.eq_ignore_ascii_case("true"));
                }
                "hashknownhosts" => {
                    found.hash_known_hosts.get_or_insert(value.eq_ignore_ascii_case("yes") || value.eq_ignore_ascii_case("true"));
                }
                "hostkeyalias" => first(&mut found.host_key_alias),
                "userknownhostsfile" if found.known_hosts.is_empty() => {
                    found.known_hosts = arguments(&entry.value);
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

/// The line without its comment: a `#` that starts a word outside quotes.
fn uncommented(line: &str) -> &str {
    let (mut quoted, mut spaced) = (false, true);
    for (at, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '#' if spaced && !quoted => return &line[..at],
            _ => {}
        }
        spaced = c.is_whitespace();
    }
    line
}

/// The words of a value; quotes keep spaces inside one.
fn arguments(value: &str) -> Vec<String> {
    let (mut out, mut word, mut quoted) = (Vec::new(), String::new(), false);
    for c in value.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !word.is_empty() {
                    out.push(std::mem::take(&mut word));
                }
            }
            c => word.push(c),
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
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

/// Only a file (never a FIFO or a device), of a sane size, that nobody else
/// can write. `None`: there is none.
fn read(path: &Path) -> Result<Option<String>, String> {
    let meta = match std::fs::metadata(path) {
        Ok(m) if m.is_file() => m,
        Ok(_) => return Err(format!("{} is not a file", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("couldn't read {} ({e})", path.display())),
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        // As ssh: whoever can write it can say which program or host to trust.
        let ours = meta.uid() == 0 || meta.uid() == unsafe { libc::getuid() };
        if !ours || meta.mode() & 0o022 != 0 {
            return Err(format!("bad owner or permissions on {}: others can write it (chmod 600)", path.display()));
        }
    }
    if meta.len() > MAX_FILE {
        return Err(format!("{} is too large to read", path.display()));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("couldn't read {} ({e})", path.display()))?;
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

/// The files an `Include` path names, sorted, with `*` and `?` in any of its
/// parts; hidden names are not matched by them, as in OpenSSH.
fn matching(path: &Path) -> Result<Vec<PathBuf>, String> {
    let mut found = vec![PathBuf::new()];
    for part in path.components() {
        let name = part.as_os_str().to_string_lossy().into_owned();
        if !name.contains(['*', '?']) {
            found.iter_mut().for_each(|p| p.push(part));
            continue;
        }
        let mut next = Vec::new();
        for dir in &found {
            let entries = match std::fs::read_dir(dir) {
                Ok(entries) => entries,
                Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => continue,
                Err(e) => return Err(format!("couldn't read {} ({e})", dir.display())),
            };
            for entry in entries {
                let entry = entry.map_err(|e| format!("couldn't read {} ({e})", dir.display()))?;
                let file = entry.file_name().to_string_lossy().into_owned();
                if !file.starts_with('.') && glob(&name, &file) {
                    next.push(entry.path());
                }
            }
        }
        next.sort();
        if next.len() > MAX_MATCHES {
            return Err(format!("Include {} stands for more than {MAX_MATCHES} files", path.display()));
        }
        found = next;
    }
    Ok(found)
}
