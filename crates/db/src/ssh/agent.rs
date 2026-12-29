//! Signing in without a chosen key: the keys and certificates the SSH agent
//! holds, and key files, in the order ssh would try them.
//! Not here: a key file the form names ([`super::auth`]).

use russh::MethodSet;
use russh::client::Handle;
use russh::keys::{PrivateKey, PrivateKeyWithHashAlg};
use std::sync::Arc;

use super::auth::Step;
use super::route::Hop;
use super::{Client, keys};

/// The files ssh tries by itself.
const DEFAULT_KEYS: [&str; 3] = ["id_ed25519", "id_ecdsa", "id_rsa"];

/// The key files to read without a passphrase, and what was in the way.
#[derive(Default)]
struct Files {
    keys: Vec<(std::path::PathBuf, PrivateKey)>,
    notes: Vec<String>,
}

impl Files {
    fn read(&mut self, path: &std::path::Path) {
        if !path.is_file() {
            return;
        }
        match keys::load(path, None) {
            Ok(key) => self.keys.push((path.to_path_buf(), key)),
            Err(e) => self.notes.push(e),
        }
    }
}

fn default_files(hop: &Hop) -> Files {
    let mut files = Files::default();
    // Beside the user's known_hosts: `~/.ssh`.
    if let Some(dir) = hop.ssh_dir.as_deref() {
        for name in DEFAULT_KEYS {
            files.read(&dir.join(name));
        }
    }
    files
}

fn too_many(shown: &str, tried: usize) -> String {
    format!(
        "{shown} ended the connection after {tried} keys: it allows only so many tries (MaxAuthTries). Name the right key in ~/.ssh/config (IdentityFile), or choose a key file."
    )
}

fn nothing(why: Option<String>, notes: &[String]) -> String {
    let mut message = match why {
        Some(why) => format!("{why} No key in ~/.ssh could be used. Choose a key file instead."),
        None => "The SSH agent holds no keys. Add one with ssh-add, or choose a key file.".to_string(),
    };
    for note in notes {
        message.push(' ');
        message.push_str(note);
    }
    message
}

async fn offer_file(handle: &mut Handle<Client>, user: &str, path: &std::path::Path, key: PrivateKey) -> Result<Step, russh::Error> {
    let key = Arc::new(key);
    if let Some(certificate) = keys::certificate_beside(path) {
        let step = Step::from(handle.authenticate_openssh_cert(user, key.clone(), certificate).await?);
        if matches!(step, Step::Done | Step::Partial(_)) {
            return Ok(step);
        }
    }
    let hash = handle.best_supported_rsa_hash().await?.flatten();
    Ok(handle.authenticate_publickey(user, PrivateKeyWithHashAlg::new(key, hash)).await?.into())
}

#[cfg(unix)]
pub(super) async fn offer(handle: &mut Handle<Client>, hop: &Hop) -> Result<Step, String> {
    use russh::keys::agent::AgentIdentity;
    use russh::keys::agent::client::AgentClient;

    let mut agents = Vec::new();
    // Each key with the agent that holds it.
    let mut held: Vec<(usize, AgentIdentity)> = Vec::new();
    let mut why = hop.agents.is_empty().then(|| "No SSH agent is running (SSH_AUTH_SOCK is not set).".to_string());
    for socket in &hop.agents {
        match AgentClient::connect_uds(socket).await {
            Err(_) => why = why.or_else(|| Some(format!("No SSH agent answers on {}.", socket.display()))),
            Ok(mut client) => match client.request_identities().await {
                Ok(identities) => {
                    held.extend(identities.into_iter().map(|id| (agents.len(), id)));
                    agents.push(client);
                }
                Err(e) => why = why.or_else(|| Some(format!("The SSH agent did not answer: {e}."))),
            },
        }
    }
    // One that answered with nothing is no trouble to report beside another.
    if !agents.is_empty() {
        why = None;
    }

    // What the config names comes first, from the agent where it holds it.
    enum Candidate {
        Held(usize),
        File(std::path::PathBuf, PrivateKey),
    }
    let mut order = Vec::new();
    let mut used = vec![false; held.len()];
    let mut notes = Vec::new();
    for path in &hop.identity_files {
        let mut public = std::path::PathBuf::from(path).into_os_string();
        public.push(".pub");
        let public = russh::keys::load_public_key(std::path::Path::new(&public))
            .ok()
            .or_else(|| keys::load(path, None).ok().map(|k| k.public_key().clone()));
        let at = public.and_then(|p| held.iter().position(|(_, id)| id.public_key().key_data() == p.key_data()));
        match at {
            Some(at) if !used[at] => {
                used[at] = true;
                order.push(Candidate::Held(at));
            }
            Some(_) => {}
            None => {
                let mut files = Files::default();
                files.read(path);
                notes.append(&mut files.notes);
                order.extend(files.keys.into_iter().map(|(p, k)| Candidate::File(p, k)));
            }
        }
    }
    if !hop.identities_only {
        order.extend((0..held.len()).filter(|i| !used[*i]).map(Candidate::Held));
    }
    if held.is_empty() && hop.identity_files.is_empty() {
        let mut files = default_files(hop);
        notes.append(&mut files.notes);
        order.extend(files.keys.into_iter().map(|(p, k)| Candidate::File(p, k)));
    }
    if order.is_empty() {
        return Err(nothing(why, &notes));
    }

    let mut tried = 0;
    let mut left = MethodSet::empty();
    let mut unsigned = None;
    for candidate in order {
        if handle.is_closed() {
            return Err(too_many(&hop.shown, tried));
        }
        let result: Result<Step, String> = match candidate {
            Candidate::File(path, key) => offer_file(handle, &hop.user, &path, key).await.map_err(|e| e.to_string()),
            Candidate::Held(at) => {
                let (from, identity) = &held[at];
                let Some(signer) = agents.get_mut(*from) else { continue };
                let hash = handle.best_supported_rsa_hash().await.map_err(|e| e.to_string())?.flatten();
                match identity {
                    AgentIdentity::PublicKey { key, .. } => {
                        let hash = hash.filter(|_| key.algorithm().is_rsa());
                        handle.authenticate_publickey_with(hop.user.clone(), key.clone(), hash, signer).await
                    }
                    AgentIdentity::Certificate { certificate, .. } => {
                        let hash = hash.filter(|_| certificate.algorithm().is_rsa());
                        handle.authenticate_certificate_with(hop.user.clone(), certificate.clone(), hash, signer).await
                    }
                }
                .map(Step::from)
                .map_err(|e| e.to_string())
            }
        };
        match result {
            Ok(Step::Refused(more)) => {
                tried += 1;
                // A server always names what it takes; none named is a
                // connection it has ended.
                if more.is_empty() || handle.is_closed() {
                    return Err(too_many(&hop.shown, tried));
                }
                left = more;
            }
            Ok(step) => return Ok(step),
            // This one couldn't sign; the others still may.
            Err(_) if handle.is_closed() => return Err(too_many(&hop.shown, tried)),
            Err(e) => unsigned = unsigned.or(Some(e)),
        }
    }
    match unsigned {
        Some(e) if tried == 0 => Err(format!("The SSH agent couldn’t sign: {e}")),
        _ => Ok(Step::Refused(left)),
    }
}

/// Without an agent to talk to: the key files alone.
#[cfg(not(unix))]
pub(super) async fn offer(handle: &mut Handle<Client>, hop: &Hop) -> Result<Step, String> {
    let mut files = if hop.identity_files.is_empty() { default_files(hop) } else { Files::default() };
    for path in &hop.identity_files {
        files.read(path);
    }
    if files.keys.is_empty() {
        let why = "Signing in with the SSH agent is not supported on this system yet.".to_string();
        return Err(nothing(Some(why), &files.notes));
    }
    let mut left = MethodSet::empty();
    for (tried, (path, key)) in files.keys.into_iter().enumerate() {
        if handle.is_closed() {
            return Err(too_many(&hop.shown, tried));
        }
        match offer_file(handle, &hop.user, &path, key).await.map_err(|e| e.to_string())? {
            Step::Refused(more) => left = more,
            step => return Ok(step),
        }
    }
    Ok(Step::Refused(left))
}
