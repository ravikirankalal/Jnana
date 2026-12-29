//! Signing in to one host: what the form chose, then whatever further step
//! the server asks for that can be answered with what there is.
//! Not here: offering the agent's keys ([`super::agent`]), reading key files
//! ([`super::keys`]), the host's key ([`super::known_hosts`]).

use std::sync::Arc;

use russh::client::{AuthResult, Handle, KeyboardInteractiveAuthResponse};
use russh::keys::PrivateKeyWithHashAlg;
use russh::{MethodKind, MethodSet};

use super::reason::CANT_ANSWER;
use super::route::Hop;
use super::{Client, Env, SshAsk, SshAuth, agent, keys};

/// What one attempt came to.
pub(super) enum Step {
    Done,
    /// Accepted, and more is wanted.
    Partial(MethodSet),
    Refused(MethodSet),
}

impl From<AuthResult> for Step {
    fn from(result: AuthResult) -> Self {
        match result {
            AuthResult::Success => Step::Done,
            AuthResult::Failure { remaining_methods, partial_success: true } => Step::Partial(remaining_methods),
            AuthResult::Failure { remaining_methods, .. } => Step::Refused(remaining_methods),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum With {
    Password,
    Interactive,
    KeyFile,
    Keys,
}

pub(super) async fn sign_in(handle: &mut Handle<Client>, hop: &Hop, env: &Env) -> Result<(), String> {
    let shown = &hop.shown;
    let user = hop.user.clone();
    let mut left = match handle.authenticate_none(user.clone()).await.map_err(|e| e.to_string())? {
        AuthResult::Success => return Ok(()),
        AuthResult::Failure { remaining_methods, .. } => remaining_methods,
    };
    if left.is_empty() {
        left = MethodSet::client_supported();
    }
    let password = matches!(hop.auth, SshAuth::Password).then_some(hop.secret.as_str());
    let mut used: Vec<With> = Vec::new();
    let mut accepted: Option<&str> = None;
    // No server asks for more steps than these.
    for _ in 0..4 {
        let offered = |m| left.contains(&m);
        let with = match (accepted, &hop.auth) {
            (None, SshAuth::Password) if !offered(MethodKind::Password) && offered(MethodKind::KeyboardInteractive) => With::Interactive,
            (None, SshAuth::Password) => With::Password,
            (None, SshAuth::KeyFile(_)) => With::KeyFile,
            (None, SshAuth::Agent) => With::Keys,
            (Some(_), _) if offered(MethodKind::PublicKey) && !used.contains(&With::Keys) && !used.contains(&With::KeyFile) => With::Keys,
            (Some(_), _) if offered(MethodKind::Password) && password.is_some() && !used.contains(&With::Password) => With::Password,
            (Some(_), _) if offered(MethodKind::KeyboardInteractive) && !used.contains(&With::Interactive) => With::Interactive,
            (Some(first), _) => {
                return Err(format!("{shown} accepted {first} and wants a further step ({}), which Jnana can’t do yet.", words(&left)));
            }
        };
        used.push(with);
        let step: Step = match with {
            With::Password => handle.authenticate_password(user.clone(), hop.secret.clone()).await.map_err(|e| e.to_string())?.into(),
            // A saved password is sent once: not again as an answer.
            With::Interactive => interactive(handle, hop, env, password.filter(|_| !used[..used.len() - 1].contains(&With::Password))).await?,
            With::KeyFile => key_file(handle, hop).await?,
            With::Keys => agent::offer(handle, hop).await?,
        };
        let what = match with {
            With::Password => "the password",
            With::Interactive if password.is_some() => "the password",
            With::Interactive => "the answers",
            With::KeyFile => "the key",
            With::Keys if !hop.agents.is_empty() => "every key in the SSH agent",
            With::Keys => "every key",
        };
        match step {
            Step::Done => return Ok(()),
            Step::Partial(more) => {
                accepted = Some(if with == With::Keys { "a key" } else { what });
                left = more;
            }
            Step::Refused(more) => {
                let first = accepted.map(|a| format!("accepted {a}, then ")).unwrap_or_default();
                let takes = if matches!(with, With::KeyFile | With::Keys) && !more.is_empty() {
                    format!(" It accepts: {}.", words(&more))
                } else {
                    String::new()
                };
                return Err(format!("{shown} {first}refused {what} for {user}.{takes}"));
            }
        }
    }
    Err(format!("{shown} wants a further step than Jnana can do."))
}

fn words(methods: &MethodSet) -> String {
    methods.iter().map(<&str>::from).collect::<Vec<_>>().join(", ")
}

async fn key_file(handle: &mut Handle<Client>, hop: &Hop) -> Result<Step, String> {
    let SshAuth::KeyFile(path) = &hop.auth else { return Err("No key file is chosen.".into()) };
    let passphrase = (!hop.secret.is_empty()).then_some(hop.secret.as_str());
    let key = Arc::new(keys::load(path, passphrase)?);
    // As ssh: the certificate first, then the bare key.
    if let Some(certificate) = keys::certificate_beside(path) {
        let result = handle.authenticate_openssh_cert(hop.user.clone(), key.clone(), certificate).await.map_err(|e| e.to_string())?;
        if let step @ (Step::Done | Step::Partial(_)) = Step::from(result) {
            return Ok(step);
        }
    }
    let hash = handle.best_supported_rsa_hash().await.map_err(|e| e.to_string())?.flatten();
    let result = handle
        .authenticate_publickey(hop.user.clone(), PrivateKeyWithHashAlg::new(key, hash))
        .await
        .map_err(|e| e.to_string())?;
    Ok(result.into())
}

/// Whether a hidden prompt asks for the account's password, and not for a
/// code that only looks like one.
fn asks_password(prompt: &str) -> bool {
    let p = prompt.to_lowercase();
    p.contains("passw") && !["one-time", "otp", "verification", "token", "code"].iter().any(|w| p.contains(w))
}

/// keyboard-interactive: the saved password for a single password prompt;
/// anything else goes to whoever can ask the user, when there is one.
async fn interactive(handle: &mut Handle<Client>, hop: &Hop, env: &Env, password: Option<&str>) -> Result<Step, String> {
    let shown = &hop.shown;
    let mut reply =
        handle.authenticate_keyboard_interactive_start(hop.user.clone(), None::<String>).await.map_err(|e| e.to_string())?;
    // Whether anything has been asked: the saved password answers the first
    // question only.
    let (mut sent, mut asked_before) = (false, false);
    for _ in 0..8 {
        let answers = match reply {
            KeyboardInteractiveAuthResponse::Success => return Ok(Step::Done),
            KeyboardInteractiveAuthResponse::Failure { remaining_methods, partial_success } => {
                return Ok(if partial_success { Step::Partial(remaining_methods) } else { Step::Refused(remaining_methods) });
            }
            KeyboardInteractiveAuthResponse::InfoRequest { name, instructions, prompts } => match (prompts.as_slice(), password) {
                ([], _) => Vec::new(),
                ([one], Some(password)) if !asked_before && !one.echo && asks_password(&one.prompt) => {
                    (sent, asked_before) = (true, true);
                    vec![password.to_string()]
                }
                // Asked for the password again: the first answer was wrong.
                ([one], Some(_)) if sent && asks_password(&one.prompt) => return Ok(Step::Refused(MethodSet::empty())),
                _ => {
                    asked_before = true;
                    let asked: String = prompts.first().map(|p| p.prompt.trim().chars().take(80).collect()).unwrap_or_default();
                    let cant = || format!("{shown} asks for “{asked}”, {CANT_ANSWER}.");
                    let Some(ask) = &env.ask else { return Err(cant()) };
                    let question = SshAsk {
                        host: shown.clone(),
                        name,
                        instructions,
                        prompts: prompts.iter().map(|p| (p.prompt.clone(), p.echo)).collect(),
                    };
                    ask(question).await.ok_or_else(|| format!("Signing in to {shown} was cancelled."))?
                }
            },
        };
        reply = handle.authenticate_keyboard_interactive_respond(answers).await.map_err(|e| e.to_string())?;
    }
    Err(format!("{shown} kept asking questions; signing in was given up."))
}
