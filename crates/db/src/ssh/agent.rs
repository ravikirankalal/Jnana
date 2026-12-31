//! Signing in without a chosen key: the keys and certificates the SSH agent
//! holds, and key files, in the order ssh would try them.
//! Not here: a key file the form names ([`super::auth`]).

use russh::MethodSet;
use russh::client::Handle;
use russh::keys::{PrivateKey, PrivateKeyWithHashAlg};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
#[cfg(unix)]
use std::sync::atomic::Ordering;

use super::auth::Step;
use super::route::Hop;
use super::{Client, keys, ssh_reason};

/// The files ssh tries by itself.
const DEFAULT_KEYS: [&str; 3] = ["id_ed25519", "id_ecdsa", "id_rsa"];

/// The key files to read without a passphrase, and what was in the way.
#[derive(Default)]
struct Files {
    keys: Vec<(std::path::PathBuf, PrivateKey)>,
    notes: Vec<String>,
}

impl Files {
    /// `named`: the config names it, so that it isn't there is worth saying.
    fn read(&mut self, path: &std::path::Path, named: bool) {
        if !named && !path.is_file() {
            return;
        }
        match keys::load(path, None) {
            Ok(key) => self.keys.push((path.to_path_buf(), key)),
            Err(e) => self.notes.push(e),
        }
    }
}

/// The files ssh tries by itself, those that are there.
fn default_paths(hop: &Hop) -> Vec<std::path::PathBuf> {
    // Beside the user's known_hosts: `~/.ssh`.
    let Some(dir) = hop.ssh_dir.as_deref() else { return Vec::new() };
    DEFAULT_KEYS.iter().map(|name| dir.join(name)).filter(|p| p.is_file()).collect()
}

/// The public half of the key in `path`, without its passphrase if it can.
fn public_of(path: &std::path::Path) -> Option<russh::keys::PublicKey> {
    let mut public = path.as_os_str().to_os_string();
    public.push(".pub");
    russh::keys::load_public_key(std::path::Path::new(&public))
        .ok()
        .or_else(|| keys::load(path, None).ok().map(|k| k.public_key().clone()))
}

/// What was offered, as a refusal says it.
fn offered(from_agent: bool, from_files: bool) -> &'static str {
    match (from_agent, from_files) {
        (true, true) => "every key in the SSH agent and every key file",
        (true, false) => "every key in the SSH agent",
        (false, _) => "every key file",
    }
}

fn too_many(shown: &str, tried: usize) -> String {
    format!(
        "The connection to {shown} broke while signing in, after {tried} keys. If the server ended it, it may allow only so many tries (MaxAuthTries): name the right key in ~/.ssh/config (IdentityFile), or choose a key file."
    )
}

/// `held`: the agent has keys, none of which the config lets be offered.
fn nothing(why: Option<String>, held: bool, notes: &[String]) -> String {
    let mut message = match why {
        Some(why) => format!("{why} No key in ~/.ssh could be used. Choose a key file instead."),
        None if held => "None of the keys the SSH agent holds is one ~/.ssh/config names (IdentitiesOnly), and no named key file could be used.".to_string(),
        None if !notes.is_empty() => "The SSH agent holds no keys, and no key file could be used.".to_string(),
        None => "The SSH agent holds no keys. Add one with ssh-add, or choose a key file.".to_string(),
    };
    for note in notes {
        message.push(' ');
        message.push_str(note);
    }
    message
}

/// The keys the SSH config names that want their passphrase and weren't
/// offered by an agent: for the person to open, after everything else.
pub(super) async fn locked(hop: &Hop) -> Vec<std::path::PathBuf> {
    let held = held(hop).await;
    let in_agent = |path: &std::path::Path| {
        public_of(path).is_some_and(|key| held.contains(&key.fingerprint(russh::keys::ssh_key::HashAlg::Sha256).to_string()))
    };
    hop.identity_files
        .iter()
        .filter(|path| keys::load(path, None).is_err_and(|e| ssh_reason(&e) == "Key needs a passphrase") && !in_agent(path))
        .cloned()
        .collect()
}

pub(super) async fn offer_file(
    handle: &mut Handle<Client>,
    user: &str,
    path: &std::path::Path,
    key: PrivateKey,
) -> Result<Step, russh::Error> {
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

/// How long an agent has to list what it holds.
#[cfg(unix)]
const LISTING: std::time::Duration = std::time::Duration::from_secs(2);

/// The fingerprints of the keys the hop's agents hold now.
#[cfg(unix)]
pub(super) async fn held(hop: &Hop) -> Vec<String> {
    use russh::keys::agent::client::AgentClient;

    let mut held = Vec::new();
    for socket in &hop.agents {
        let listed = async { AgentClient::connect_uds(socket).await.ok()?.request_identities().await.ok() };
        if let Ok(Some(identities)) = tokio::time::timeout(LISTING, listed).await {
            held.extend(identities.iter().map(|id| id.public_key().fingerprint(russh::keys::ssh_key::HashAlg::Sha256).to_string()));
        }
    }
    held
}

#[cfg(not(unix))]
pub(super) async fn held(_: &Hop) -> Vec<String> {
    Vec::new()
}

/// With the outcome, what was offered ([`offered`]).
#[cfg(unix)]
pub(super) async fn offer(handle: &mut Handle<Client>, hop: &Hop, waiting: &AtomicBool) -> Result<(Step, &'static str), String> {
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
    // The config's identity files, else ssh's own: with `IdentitiesOnly`
    // they are all that may be offered.
    let configured = !hop.identity_files.is_empty();
    let named = match (configured, hop.identities_only) {
        (true, _) => hop.identity_files.clone(),
        (false, true) => default_paths(hop),
        (false, false) => Vec::new(),
    };
    for path in &named {
        let at = public_of(path).and_then(|p| held.iter().position(|(_, id)| id.public_key().key_data() == p.key_data()));
        match at {
            Some(at) if !used[at] => {
                used[at] = true;
                order.push(Candidate::Held(at));
            }
            Some(_) => {}
            None => {
                let mut files = Files::default();
                files.read(path, configured);
                notes.append(&mut files.notes);
                order.extend(files.keys.into_iter().map(|(p, k)| Candidate::File(p, k)));
            }
        }
    }
    if !hop.identities_only {
        order.extend((0..held.len()).filter(|i| !used[*i]).map(Candidate::Held));
        // With none named, ssh's own files follow the agent's keys.
        if !configured {
            for path in default_paths(hop) {
                let in_agent = public_of(&path).is_some_and(|p| held.iter().any(|(_, id)| id.public_key().key_data() == p.key_data()));
                if !in_agent {
                    let mut files = Files::default();
                    files.read(&path, false);
                    notes.append(&mut files.notes);
                    order.extend(files.keys.into_iter().map(|(p, k)| Candidate::File(p, k)));
                }
            }
        }
    }
    if order.is_empty() {
        return Err(nothing(why, !held.is_empty(), &notes));
    }
    let (mut from_agent, mut from_files) = (false, false);

    let mut tried = 0;
    let mut left = MethodSet::empty();
    let mut unsigned = None;
    for candidate in order {
        if handle.is_closed() {
            return Err(too_many(&hop.shown, tried));
        }
        let result: Result<Step, String> = match candidate {
            Candidate::File(path, key) => {
                from_files = true;
                offer_file(handle, &hop.user, &path, key).await.map_err(|e| e.to_string())
            }
            Candidate::Held(at) => {
                from_agent = true;
                let (from, identity) = &held[at];
                let Some(signer) = agents.get_mut(*from) else { continue };
                let hash = handle.best_supported_rsa_hash().await.map_err(|e| e.to_string())?.flatten();
                // The agent may ask the user first.
                waiting.store(true, Ordering::SeqCst);
                let signed = match identity {
                    AgentIdentity::PublicKey { key, .. } => {
                        let hash = hash.filter(|_| key.algorithm().is_rsa());
                        handle.authenticate_publickey_with(hop.user.clone(), key.clone(), hash, signer).await
                    }
                    AgentIdentity::Certificate { certificate, .. } => {
                        let hash = hash.filter(|_| certificate.algorithm().is_rsa());
                        handle.authenticate_certificate_with(hop.user.clone(), certificate.clone(), hash, signer).await
                    }
                };
                waiting.store(false, Ordering::SeqCst);
                signed.map(Step::from).map_err(|e| e.to_string())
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
            Ok(step) => return Ok((step, offered(from_agent, from_files))),
            // This one couldn't sign; the others still may.
            Err(_) if handle.is_closed() => return Err(too_many(&hop.shown, tried)),
            Err(e) => unsigned = unsigned.or(Some(e)),
        }
    }
    match unsigned {
        Some(e) if tried == 0 => Err(format!("The SSH agent couldn’t sign: {e}")),
        _ => Ok((Step::Refused(left), offered(from_agent, from_files))),
    }
}

/// Without an agent to talk to: the key files alone.
#[cfg(not(unix))]
pub(super) async fn offer(handle: &mut Handle<Client>, hop: &Hop, _: &AtomicBool) -> Result<(Step, &'static str), String> {
    let configured = !hop.identity_files.is_empty();
    let mut files = Files::default();
    for path in if configured { hop.identity_files.clone() } else { default_paths(hop) } {
        files.read(&path, configured);
    }
    if files.keys.is_empty() {
        let why = "Signing in with the SSH agent is not supported on this system yet.".to_string();
        return Err(nothing(Some(why), false, &files.notes));
    }
    let mut left = MethodSet::empty();
    for (tried, (path, key)) in files.keys.into_iter().enumerate() {
        if handle.is_closed() {
            return Err(too_many(&hop.shown, tried));
        }
        match offer_file(handle, &hop.user, &path, key).await.map_err(|e| e.to_string())? {
            Step::Refused(more) => left = more,
            step => return Ok((step, offered(false, true))),
        }
    }
    Ok((Step::Refused(left), offered(false, true)))
}
