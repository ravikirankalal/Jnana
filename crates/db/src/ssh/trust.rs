//! What a person agreed to about a server's key: written to known_hosts as
//! ssh writes it, or kept until Jnana quits. And the changed key last met,
//! which nothing agrees to.
//! Not here: reading known_hosts ([`super::known_hosts`]), the question
//! ([`super::ask`]).

use std::collections::HashMap;
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use parking_lot::Mutex;
use russh::keys::{Algorithm, EcdsaCurve, PublicKey, ssh_key};
use uuid::Uuid;

/// The keys agreed to in this run, by host and port.
static ONCE: LazyLock<Mutex<HashMap<(String, u16), Vec<Agreed>>>> = LazyLock::new(Default::default);

struct Agreed {
    fingerprint: String,
    kind: Algorithm,
    /// "Connect once": nothing else remembers it, so another key is a change.
    once: bool,
}

pub(super) fn fingerprint(key: &PublicKey) -> String {
    key.fingerprint(ssh_key::HashAlg::Sha256).to_string()
}

pub(super) fn once(host: &str, port: u16, key: &PublicKey, once: bool) {
    let agreed = Agreed { fingerprint: fingerprint(key), kind: key.algorithm(), once };
    ONCE.lock().entry((host.to_lowercase(), port)).or_default().push(agreed);
}

pub(super) fn agreed_once(host: &str, port: u16, key: &PublicKey) -> bool {
    let fingerprint = fingerprint(key);
    ONCE.lock().get(&(host.to_lowercase(), port)).is_some_and(|keys| keys.iter().any(|a| a.fingerprint == fingerprint))
}

/// The key `host` was connected to once with, where `key` is not one agreed
/// to.
pub(super) fn changed_since_once(host: &str, port: u16, key: &PublicKey) -> Option<String> {
    if agreed_once(host, port, key) {
        return None;
    }
    ONCE.lock().get(&(host.to_lowercase(), port))?.iter().find(|a| a.once).map(|a| a.fingerprint.clone())
}

/// The kinds of key agreed to for `host`, asked for first.
pub(super) fn once_kinds(host: &str, port: u16) -> Vec<Algorithm> {
    ONCE.lock().get(&(host.to_lowercase(), port)).map(|keys| keys.iter().map(|a| a.kind.clone()).collect()).unwrap_or_default()
}

/// "ED25519", "ECDSA, 256 bits", "RSA, 3072 bits".
pub(super) fn kind_words(key: &PublicKey) -> String {
    match key.algorithm() {
        Algorithm::Ed25519 => "ED25519".into(),
        Algorithm::Ecdsa { curve } => {
            let bits = match curve {
                EcdsaCurve::NistP256 => 256,
                EcdsaCurve::NistP384 => 384,
                EcdsaCurve::NistP521 => 521,
            };
            format!("ECDSA, {bits} bits")
        }
        Algorithm::Rsa { .. } => match key.key_data().rsa() {
            Some(rsa) => format!("RSA, {} bits", rsa.n().as_positive_bytes().map_or(0, |n| n.len() * 8)),
            None => "RSA".into(),
        },
        other => other.to_string(),
    }
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= chunk.len() { LETTERS[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// The name a line records: `host`, or `[host]:port`, hashed as
/// `HashKnownHosts` does.
fn name_field(host: &str, port: u16, hashed: bool) -> Result<String, String> {
    // A pattern, a list, a marker or a second line would trust the key for
    // other hosts, ssh's included.
    if host.is_empty()
        || host.starts_with('-')
        || host.chars().any(|c| c.is_whitespace() || c.is_control() || super::ask::unseen(c) || ",*?!#@|[]".contains(c))
    {
        return Err("That host name can’t be written to known_hosts.".to_string());
    }
    let host = host.to_lowercase();
    let name = if port == 22 { host } else { format!("[{host}]:{port}") };
    if !hashed {
        return Ok(name);
    }
    let mut salt = [0u8; 20];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut salt).map_err(|_| "no random numbers".to_string())?;
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, &salt);
    Ok(format!("|1|{}|{}", base64(&salt), base64(ring::hmac::sign(&key, name.as_bytes()).as_ref())))
}

/// Adds one line to `file`, leaving the others as they are. The folder and
/// the file are made as ssh makes them: for this user alone.
pub(super) fn remember(file: &Path, host: &str, port: u16, key: &PublicKey, hashed: bool) -> Result<(), String> {
    let cant = |e: std::io::Error| format!("Can’t add the key to {}: {e}.", file.display());
    let key = PublicKey::new(key.key_data().clone(), "").to_openssh().map_err(|e| format!("The key can’t be written: {e}."))?;
    let line = format!("{} {}\n", name_field(host, port, hashed)?, key.trim_end());
    if let Some(folder) = file.parent().filter(|f| !f.as_os_str().is_empty() && !f.exists()) {
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(folder).map_err(cant)?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true).append(true).create(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut open = options.open(file).map_err(cant)?;
    // A last line without its newline would take this one onto itself.
    let mut last = [b'\n'];
    if open.seek(SeekFrom::End(0)).map_err(cant)? > 0 {
        open.seek(SeekFrom::End(-1)).map_err(cant)?;
        open.read_exact(&mut last).map_err(cant)?;
    }
    let text = if last == [b'\n'] { line } else { format!("\n{line}") };
    open.write_all(text.as_bytes()).map_err(cant)
}

/// A host whose key is not the recorded one: refused, and shown beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshChangedKey {
    pub host: String,
    pub file: PathBuf,
    pub line: usize,
    /// Fingerprints.
    pub recorded: String,
    pub shown: String,
}

static CHANGED: LazyLock<Mutex<HashMap<Uuid, SshChangedKey>>> = LazyLock::new(Default::default);

/// The changed key the last connect of `profile` met, if it met one.
pub fn ssh_changed_key(profile: Uuid) -> Option<SshChangedKey> {
    CHANGED.lock().get(&profile).cloned()
}

pub(super) fn note_changed(profile: Uuid, changed: Option<SshChangedKey>) {
    let mut all = CHANGED.lock();
    match changed {
        Some(changed) => all.insert(profile, changed),
        None => all.remove(&profile),
    };
}
