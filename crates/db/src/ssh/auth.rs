//! Signing in to one host: what the form chose, then whatever further step
//! the server asks for that can be answered with what there is.
//! Not here: offering the agent's keys ([`super::agent`]), reading key files
//! ([`super::keys`]), the host's key ([`super::known_hosts`]).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use russh::client::{AuthResult, Handle, KeyboardInteractiveAuthResponse};
use russh::keys::PrivateKeyWithHashAlg;
use russh::{MethodKind, MethodSet};

use super::reason::CANT_ANSWER;
use super::route::Hop;
use super::{Client, Env, SshAsk, SshAuth, agent, keys};

/// How long a password waits for its answer. A server that wants it changed
/// says so in a message the SSH library lets pass, and then nothing comes.
const PASSWORD_ANSWER: Duration = Duration::from_secs(10);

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
    /// A password after a key: the form has one secret, the key's.
    Asked,
    Interactive,
    KeyFile,
    Keys,
}

fn also_password(shown: &str) -> String {
    format!("{shown} also asks for a password, which Jnana can’t ask for yet.")
}

pub(super) fn expired(shown: &str) -> String {
    format!("{shown} says the password has expired. Change it with ssh, then save the new one.")
}

/// `waiting` is set while a person may have to act: an agent asking to use a
/// key, or a question of the server's.
pub(super) async fn sign_in(handle: &mut Handle<Client>, hop: &Hop, env: &Env, waiting: &AtomicBool) -> Result<(), String> {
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
    let not_offered = |what: &str, takes: &MethodSet| format!("{shown} doesn’t take {what} for {user}: it accepts {}.", words(takes));
    // No server asks for more steps than these.
    for _ in 0..4 {
        let offered = |m| left.contains(&m);
        // The form says password and the server wants a key first: the
        // agent's or ssh's own, then the password.
        let mut key_first = false;
        let with = match (accepted, &hop.auth) {
            (None, SshAuth::Password) if !offered(MethodKind::Password) && offered(MethodKind::KeyboardInteractive) => With::Interactive,
            (None, SshAuth::Password) if !offered(MethodKind::Password) => {
                if !offered(MethodKind::PublicKey) {
                    return Err(not_offered("passwords", &left));
                }
                key_first = true;
                With::Keys
            }
            (None, SshAuth::Password) => With::Password,
            (None, _) if !offered(MethodKind::PublicKey) => return Err(not_offered("keys", &left)),
            (None, SshAuth::KeyFile(_)) => With::KeyFile,
            (None, SshAuth::Agent) => With::Keys,
            (Some(_), _) if offered(MethodKind::PublicKey) && !used.contains(&With::Keys) && !used.contains(&With::KeyFile) => With::Keys,
            (Some(_), _) if offered(MethodKind::Password) && password.is_some() && !used.contains(&With::Password) => With::Password,
            (Some(_), _) if offered(MethodKind::KeyboardInteractive) && !used.contains(&With::Interactive) => With::Interactive,
            (Some(_), _) if offered(MethodKind::Password) && password.is_none() && !used.contains(&With::Asked) => With::Asked,
            (Some(first), _) => {
                return Err(format!("{shown} accepted {first} and wants a further step ({}), which Jnana can’t do yet.", words(&left)));
            }
        };
        used.push(with);
        let mut tried = "";
        let step: Step = match with {
            With::Password => tokio::time::timeout(PASSWORD_ANSWER, handle.authenticate_password(user.clone(), hop.secret.clone()))
                .await
                .map_err(|_| format!("{shown} didn’t answer the password. It may have expired and want changing: sign in once with ssh to see."))?
                .map_err(|e| e.to_string())?
                .into(),
            // Asked of the person, when something can ask.
            With::Asked => {
                let Some(ask) = &env.ask else { return Err(also_password(shown)) };
                let question = SshAsk {
                    host: shown.clone(),
                    name: String::new(),
                    instructions: String::new(),
                    prompts: vec![("Password:".into(), false)],
                };
                waiting.store(true, Ordering::SeqCst);
                let answers = ask(question).await;
                waiting.store(false, Ordering::SeqCst);
                let answer = answers.and_then(|a| a.into_iter().next()).ok_or_else(|| format!("Signing in to {shown} was cancelled."))?;
                handle.authenticate_password(user.clone(), answer).await.map_err(|e| e.to_string())?.into()
            }
            // A saved password is sent once: not again as an answer.
            With::Interactive => {
                let password = password.filter(|_| !used[..used.len() - 1].contains(&With::Password));
                interactive(handle, hop, env, password, waiting).await?
            }
            With::KeyFile => key_file(handle, hop).await?,
            With::Keys => match agent::offer(handle, hop, waiting).await {
                Ok((step, offered)) => {
                    tried = offered;
                    step
                }
                // No key to offer a server that was to take a password.
                Err(_) if key_first => return Err(not_offered("passwords", &left)),
                Err(e) => return Err(e),
            },
        };
        let what = match with {
            With::Password => "the password",
            // Typed for this sign-in: nothing saved is wrong.
            With::Asked => "that password",
            With::Interactive if password.is_some() => "the password",
            With::Interactive => "the answers",
            With::KeyFile => "the key",
            With::Keys => tried,
        };
        match step {
            Step::Done => return Ok(()),
            Step::Partial(more) => {
                accepted = Some(if with == With::Keys { "a key" } else { what });
                left = more;
            }
            Step::Refused(_) if key_first => return Err(not_offered("passwords", &left)),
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

/// Whether a prompt asks for a password that is to replace the saved one.
fn asks_new_password(prompt: &str) -> bool {
    let p = prompt.to_lowercase();
    p.contains("new") && p.contains("passw")
}

/// Whether a hidden prompt asks for the account's password, and not for a
/// code that only looks like one.
fn asks_password(prompt: &str) -> bool {
    let p = prompt.to_lowercase();
    p.contains("passw") && !["new", "one-time", "otp", "verification", "token", "code"].iter().any(|w| p.contains(w))
}

/// keyboard-interactive: the saved password for a single password prompt;
/// anything else goes to whoever can ask the user, when there is one.
async fn interactive(
    handle: &mut Handle<Client>,
    hop: &Hop,
    env: &Env,
    password: Option<&str>,
    waiting: &AtomicBool,
) -> Result<Step, String> {
    let shown = &hop.shown;
    let mut reply =
        handle.authenticate_keyboard_interactive_start(hop.user.clone(), None::<String>).await.map_err(|e| e.to_string())?;
    // The prompt the saved password answered, and whether anything has been
    // asked: it answers the first question only.
    let (mut answered, mut asked_before): (Option<String>, bool) = (None, false);
    for _ in 0..8 {
        let answers = match reply {
            KeyboardInteractiveAuthResponse::Success => return Ok(Step::Done),
            KeyboardInteractiveAuthResponse::Failure { remaining_methods, partial_success } => {
                return Ok(if partial_success { Step::Partial(remaining_methods) } else { Step::Refused(remaining_methods) });
            }
            KeyboardInteractiveAuthResponse::InfoRequest { name, instructions, prompts } => {
                if prompts.iter().any(|p| asks_new_password(&p.prompt)) {
                    return Err(expired(shown));
                }
                match (prompts.as_slice(), password) {
                    ([], _) => Vec::new(),
                    ([one], Some(password)) if !asked_before && !one.echo && asks_password(&one.prompt) => {
                        (answered, asked_before) = (Some(one.prompt.clone()), true);
                        vec![password.to_string()]
                    }
                    // The same question again: the answer was wrong.
                    ([one], _) if answered.as_deref() == Some(one.prompt.as_str()) => {
                        return Ok(Step::Refused(MethodSet::empty()));
                    }
                    _ => {
                        asked_before = true;
                        let asked: String = prompts.first().map(|p| p.prompt.trim().chars().take(80).collect()).unwrap_or_default();
                        let after_a_key = !matches!(hop.auth, SshAuth::Password) && prompts.iter().any(|p| asks_password(&p.prompt));
                        let cant = || if after_a_key { also_password(shown) } else { format!("{shown} asks for “{asked}”, {CANT_ANSWER}.") };
                        let Some(ask) = &env.ask else { return Err(cant()) };
                        let question = SshAsk {
                            host: shown.clone(),
                            name,
                            instructions,
                            prompts: prompts.iter().map(|p| (p.prompt.clone(), p.echo)).collect(),
                        };
                        waiting.store(true, Ordering::SeqCst);
                        let answers = ask(question).await;
                        waiting.store(false, Ordering::SeqCst);
                        answers.ok_or_else(|| format!("Signing in to {shown} was cancelled."))?
                    }
                }
            }
        };
        reply = handle.authenticate_keyboard_interactive_respond(answers).await.map_err(|e| e.to_string())?;
    }
    Err(format!("{shown} kept asking questions; signing in was given up."))
}
