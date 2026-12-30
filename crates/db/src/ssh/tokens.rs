//! A path as the ssh config writes it: `~`, `${VAR}` and the `%` tokens ssh
//! expands. What can't be expanded is an error, never an empty word.
//! Not here: which settings are paths ([`super::route`]).

use std::path::{Path, PathBuf};

/// What the tokens stand for, for one host.
pub(super) struct Tokens<'a> {
    pub home: &'a Path,
    /// `%h`: the host connected to.
    pub host: &'a str,
    /// `%n`: the host as written.
    pub written: &'a str,
    /// `%k`: `HostKeyAlias`, or the host as written.
    pub known_as: &'a str,
    pub port: u16,
    /// `%r`.
    pub user: &'a str,
    /// `%u`.
    pub local_user: &'a str,
    /// `%j`: the jump.
    pub jump: &'a str,
}

/// `Err`: the part that can't be expanded.
pub(super) fn expand_path(path: &str, t: &Tokens) -> Result<PathBuf, String> {
    let home = t.home.to_string_lossy();
    let path = match path.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("{home}{rest}"),
        Some(_) => return Err(path.to_string()),
        None => path.to_string(),
    };
    let mut out = String::new();
    let mut chars = path.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '$' if chars.peek() == Some(&'{') => {
                chars.next();
                let name: String = chars.by_ref().take_while(|c| *c != '}').collect();
                out.push_str(&std::env::var(&name).map_err(|_| format!("${{{name}}}"))?);
            }
            '%' => match chars.next() {
                Some('%') => out.push('%'),
                Some('d') => out.push_str(&home),
                Some('h') => out.push_str(t.host),
                Some('n') => out.push_str(t.written),
                Some('k') => out.push_str(t.known_as),
                Some('p') => out.push_str(&t.port.to_string()),
                Some('r') => out.push_str(t.user),
                Some('u') => out.push_str(t.local_user),
                Some('j') => out.push_str(t.jump),
                Some('l') => out.push_str(&local_host()?),
                Some('L') => out.push_str(local_host()?.split('.').next().unwrap_or_default()),
                #[cfg(unix)]
                Some('i') => out.push_str(&unsafe { libc::getuid() }.to_string()),
                Some('C') => {
                    let text = format!("{}{}{}{}{}", local_host()?, t.host, t.port, t.user, t.jump);
                    let hash = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, text.as_bytes());
                    out.extend(hash.as_ref().iter().map(|b| format!("{b:02x}")));
                }
                other => return Err(format!("%{}", other.map(String::from).unwrap_or_default())),
            },
            c => out.push(c),
        }
    }
    Ok(PathBuf::from(out))
}

#[cfg(unix)]
fn local_host() -> Result<String, String> {
    let mut buffer = [0u8; 256];
    if unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) } != 0 {
        return Err("%l".into());
    }
    let end = buffer.iter().position(|b| *b == 0).unwrap_or(buffer.len());
    Ok(String::from_utf8_lossy(&buffer[..end]).into_owned())
}

#[cfg(not(unix))]
fn local_host() -> Result<String, String> {
    std::env::var("COMPUTERNAME").map_err(|_| "%l".into())
}
