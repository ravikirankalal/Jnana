//! The known_hosts files of the user and the system: what is recorded of a
//! host, and what the key or certificate it shows is to that.
//! Not here: asking the server ([`super`]), the ssh config ([`super::config`]).

use std::path::{Path, PathBuf};

use russh::keys::{Algorithm, Certificate, PublicKey, ssh_key};
use ssh_key::{Fingerprint, HashAlg};

use super::config::matches_list;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Marker {
    Plain,
    CertAuthority,
    Revoked,
}

#[derive(Debug)]
struct Record {
    marker: Marker,
    hosts: String,
    /// `None`: a kind of key that can't be read here. The host is recorded
    /// all the same.
    key: Option<PublicKey>,
    file: PathBuf,
    line: usize,
}

#[derive(Debug, Default)]
pub(super) struct KnownHosts {
    records: Vec<Record>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Verdict {
    Known,
    Unknown,
    Changed { file: PathBuf, line: usize },
    Revoked { file: PathBuf, line: usize },
}

impl KnownHosts {
    /// Every file of `files` that exists. One that exists and can't be read
    /// is an error: taking it for empty would accept any key.
    pub(super) fn load(files: &[PathBuf]) -> Result<Self, String> {
        let mut known = Self::default();
        for file in files {
            match std::fs::read(file) {
                Ok(bytes) => known.add(file, &String::from_utf8_lossy(&bytes)),
                Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => {}
                Err(e) => {
                    return Err(format!("Can’t read {}: {e}. Jnana can’t check the host’s key without that known_hosts file.", file.display()));
                }
            }
        }
        Ok(known)
    }

    fn add(&mut self, file: &Path, text: &str) {
        for (at, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut words = line.split_whitespace();
            let Some(mut hosts) = words.next() else { continue };
            let marker = match hosts {
                "@cert-authority" => Marker::CertAuthority,
                "@revoked" => Marker::Revoked,
                w if w.starts_with('@') => continue,
                _ => Marker::Plain,
            };
            if marker != Marker::Plain {
                let Some(next) = words.next() else { continue };
                hosts = next;
            }
            let (Some(kind), Some(data)) = (words.next(), words.next()) else { continue };
            if !["ssh-", "ecdsa-", "sk-"].iter().any(|p| kind.starts_with(p)) {
                continue;
            }
            let key = russh::keys::parse_public_key_base64(data).ok();
            self.records.push(Record { marker, hosts: hosts.to_string(), key, file: file.to_path_buf(), line: at + 1 });
        }
    }

    /// The plain records of `host:port`, and whether they are of that very
    /// port. A host on another port than 22 with none of its own is looked up
    /// by its bare name, as ssh does.
    fn recorded(&self, host: &str, port: u16) -> (Vec<&Record>, bool) {
        let of = |name: &str| self.records.iter().filter(|r| r.marker == Marker::Plain && names(&r.hosts, name)).collect::<Vec<_>>();
        let here = of(&spec(host, port));
        if !here.is_empty() || port == 22 {
            return (here, true);
        }
        (of(&spec(host, 22)), false)
    }

    /// The kinds of key `host:port` is recorded with, to ask for first.
    pub(super) fn algorithms(&self, host: &str, port: u16) -> Vec<Algorithm> {
        self.recorded(host, port).0.iter().filter_map(|r| r.key.as_ref().map(PublicKey::algorithm)).collect()
    }

    fn marked(&self, marker: Marker, host: &str, port: u16) -> impl Iterator<Item = &Record> {
        let (here, bare) = (spec(host, port), spec(host, 22));
        self.records.iter().filter(move |r| r.marker == marker && (names(&r.hosts, &here) || names(&r.hosts, &bare)))
    }

    /// The authorities trusted to sign `host:port`'s certificate.
    pub(super) fn authorities(&self, host: &str, port: u16) -> Vec<Fingerprint> {
        self.marked(Marker::CertAuthority, host, port).filter_map(|r| r.key.as_ref().map(|k| k.fingerprint(HashAlg::Sha256))).collect()
    }

    pub(super) fn check(&self, host: &str, port: u16, key: &PublicKey) -> Verdict {
        let same = |r: &&Record| r.key.as_ref().is_some_and(|k| k.key_data() == key.key_data());
        if let Some(r) = self.marked(Marker::Revoked, host, port).find(same) {
            return Verdict::Revoked { file: r.file.clone(), line: r.line };
        }
        let (records, this_port) = self.recorded(host, port);
        if records.iter().any(same) {
            return Verdict::Known;
        }
        let of_its_kind = records.iter().find(|r| r.key.as_ref().is_some_and(|k| k.algorithm() == key.algorithm()));
        match of_its_kind.or(records.first()) {
            // A bare-name record says nothing against another port's key.
            Some(r) if this_port => Verdict::Changed { file: r.file.clone(), line: r.line },
            _ => Verdict::Unknown,
        }
    }

    /// Whether the certificate `host:port` shows is one to sign in under:
    /// signed by a recorded authority, for this host, in its time.
    pub(super) fn trusts(&self, host: &str, port: u16, certificate: &Certificate) -> Result<(), String> {
        if !certificate.cert_type().is_host() {
            return Err("it is not a host certificate".into());
        }
        if !matches_list(certificate.valid_principals(), host) {
            return Err(format!("it is not made out to {host}"));
        }
        if !certificate.critical_options().is_empty() {
            return Err("it carries an option Jnana doesn’t know".into());
        }
        let revoked = self.marked(Marker::Revoked, host, port).filter_map(|r| r.key.as_ref()).any(|k| {
            k.key_data() == certificate.signature_key() || k.key_data() == certificate.public_key()
        });
        if revoked {
            return Err("it, or the authority that signed it, is revoked".into());
        }
        let authorities = self.authorities(host, port);
        certificate.validate(authorities.iter()).map_err(|_| "no recorded authority vouches for it now".to_string())
    }
}

/// The name a host is recorded under.
fn spec(host: &str, port: u16) -> String {
    let host = host.to_lowercase();
    if port == 22 { host } else { format!("[{host}]:{port}") }
}

/// Whether a record's host field names `name`: hashed, or a pattern list.
fn names(hosts: &str, name: &str) -> bool {
    match hosts.strip_prefix("|1|") {
        Some(hashed) => {
            let Some((salt, hash)) = hashed.split_once('|') else { return false };
            let (Some(salt), Some(hash)) = (base64(salt), base64(hash)) else { return false };
            let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, &salt);
            ring::hmac::verify(&key, name.as_bytes(), &hash).is_ok()
        }
        None => matches_list(&hosts.split(',').collect::<Vec<_>>(), name),
    }
}

fn base64(text: &str) -> Option<Vec<u8>> {
    let (mut out, mut bits, mut have) = (Vec::new(), 0u32, 0);
    for c in text.bytes().take_while(|c| *c != b'=') {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = (bits << 6) | u32::from(v);
        have += 6;
        if have >= 8 {
            have -= 8;
            out.push((bits >> have) as u8);
        }
    }
    Some(out)
}
