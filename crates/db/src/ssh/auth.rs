//! Signing in to one host: what the form chose, then whatever further step
//! the server asks for that can be answered with what there is, asking the
//! person for a secret that isn't saved only once it is needed.
//! Not here: offering the agent's keys ([`super::agent`]), reading key files
//! ([`super::keys`]), the host's key ([`super::known_hosts`]), connecting
//! again after a server stopped waiting ([`super`]).

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use parking_lot::Mutex;
use russh::client::{AuthResult, Handle, KeyboardInteractiveAuthResponse};
use russh::keys::PrivateKeyWithHashAlg;
use russh::{MethodKind, MethodSet};

use super::route::Hop;
use super::ask::{self, SshAnswer, SshPrompt, SshQuestion, SshSecret};
use super::{Client, SshAuth, agent, asked_of, keys, ssh_reason};

/// The most of a server's words shown, and of one prompt.
const MOST_SAID: usize = 4000;
const MOST_PROMPT: usize = 500;
/// The most prompts a server may put at once.
const MOST_PROMPTS: usize = 10;

/// A server's text for the card: cleaned, and never the saved secret back.
fn clean(text: &str, secret: &str, most: usize) -> String {
    let text = if secret.chars().count() >= 3 { text.replace(secret, "••••") } else { text.to_string() };
    ask::shown(&text, most)
}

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

/// Ends once the server has closed the connection.
async fn hung_up(handle: &Handle<Client>) {
    while !handle.is_closed() {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// What the person typed of Jnana's own questions in one sign-in.
#[derive(Default)]
pub(super) struct Typed {
    pub secret: Option<SshSecret>,
    /// To be saved once it has signed in.
    pub keep: bool,
    /// The server closed the connection while the person was answering:
    /// nothing was sent on it.
    pub hung_up: bool,
}

/// Why nothing can be sent when a secret is to be asked for: a passphrase the
/// key file needs, or a password that isn't saved.
pub(super) fn needs_secret(hop: &Hop) -> bool {
    match &hop.auth {
        SshAuth::Password => hop.secret.is_empty(),
        SshAuth::KeyFile(path) => locked(path, &hop.secret),
        SshAuth::Agent => false,
    }
}

/// Whether `secret` doesn't open the key file and another could. Anything
/// else is said by the sign-in.
fn locked(path: &Path, secret: &str) -> bool {
    let passphrase = (!secret.is_empty()).then_some(secret);
    keys::load(path, passphrase).is_err_and(|e| matches!(ssh_reason(&e), "Key needs a passphrase" | "Wrong passphrase"))
}

/// Asks for one of Jnana's own secrets and takes it into `hop`. The question
/// stays up though the server stops waiting: what is typed goes to the next
/// connection ([`Typed::hung_up`]).
async fn own(hop: &mut Hop, question: SshQuestion, typed: &Mutex<Typed>) -> Result<(), String> {
    let (told, host) = (question.told(), question.server().host.clone());
    let one = |texts: Vec<SshSecret>, keep| texts.into_iter().next().map(|text| (text, keep));
    let answer = match ask::ask(question, None, std::future::pending()).await {
        ask::Reply::Answered(SshAnswer::Texts(texts)) => one(texts, false),
        ask::Reply::Answered(SshAnswer::Keep(texts)) => one(texts, true),
        ask::Reply::Waits => return Err(told),
        _ => None,
    };
    let (secret, keep) = answer.ok_or_else(|| format!("Signing in to {host} was cancelled."))?;
    hop.secret = secret.expose().to_string();
    *typed.lock() = Typed { secret: Some(secret), keep, hung_up: false };
    Ok(())
}

/// Before what was typed is sent: not on a connection the server has closed,
/// and not what it has refused already.
async fn may_send(handle: &Handle<Client>, hop: &Hop, typed: &Mutex<Typed>) -> Result<(), String> {
    if handle.is_closed() {
        typed.lock().hung_up = true;
        return Err(format!("{} stopped waiting for your answer.", hop.shown));
    }
    match super::sent_to(hop).await.refused_before() {
        Some(words) => Err(words),
        None => Ok(()),
    }
}

/// Where the typed secret of a hop goes when it is to be saved.
fn save_hop(hop: &Hop) -> Option<usize> {
    hop.written.is_some().then_some(hop.declared)
}

/// What was typed, or why there is nothing: `told` for who started this
/// without a person there.
fn typed(reply: ask::Reply, shown: &str, told: String) -> Result<Vec<String>, String> {
    match reply {
        ask::Reply::Answered(SshAnswer::Texts(texts)) => Ok(texts.iter().map(|t| t.expose().to_string()).collect()),
        ask::Reply::Waits => Err(told),
        ask::Reply::HungUp => Err(format!("{shown} stopped waiting for your answer.")),
        ask::Reply::Answered(_) => Err(format!("Signing in to {shown} was cancelled.")),
    }
}

pub(super) fn expired(shown: &str) -> String {
    format!("{shown} says the password has expired. Change it with ssh, then save the new one.")
}

/// `waiting` is set while the SSH agent may be asking to use a key.
pub(super) async fn sign_in(
    handle: &mut Handle<Client>,
    hop: &Hop,
    waiting: &AtomicBool,
    typed_here: &Mutex<Typed>,
) -> Result<(), String> {
    let mut hop = hop.clone();
    let shown = &hop.shown.clone();
    let user = hop.user.clone();
    let mut left = match handle.authenticate_none(user.clone()).await.map_err(|e| e.to_string())? {
        AuthResult::Success => return Ok(()),
        AuthResult::Failure { remaining_methods, .. } => remaining_methods,
    };
    if left.is_empty() {
        left = MethodSet::client_supported();
    }
    let by_password = matches!(hop.auth, SshAuth::Password);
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
            (Some(_), _) if offered(MethodKind::Password) && by_password && !used.contains(&With::Password) => With::Password,
            (Some(_), _) if offered(MethodKind::KeyboardInteractive) && !used.contains(&With::Interactive) => With::Interactive,
            (Some(_), _) if offered(MethodKind::Password) && !by_password && !used.contains(&With::Asked) => With::Asked,
            (Some(first), _) => {
                return Err(format!("{shown} accepted {first} and wants a further step ({}), which Jnana can’t do yet.", words(&left)));
            }
        };
        used.push(with);
        let mut tried = "";
        // Whether a saved password goes into this step's prompt.
        let answers_prompt = by_password && !used[..used.len() - 1].contains(&With::Password);
        let step: Step = match with {
            With::Password => {
                if hop.secret.is_empty() {
                    let question =
                        SshQuestion::Password { server: asked_of(&hop), user: user.clone(), save_hop: save_hop(&hop), again: false };
                    own(&mut hop, question, typed_here).await?;
                    may_send(handle, &hop, typed_here).await?;
                }
                tokio::time::timeout(PASSWORD_ANSWER, handle.authenticate_password(user.clone(), hop.secret.clone()))
                    .await
                    .map_err(|_| format!("{shown} didn’t answer the password. It may have expired and want changing: sign in once with ssh to see."))?
                    .map_err(|e| e.to_string())?
                    .into()
            }
            // The form has one secret, the key's: this one can't be saved.
            With::Asked => {
                let question = SshQuestion::Password { server: asked_of(&hop), user: user.clone(), save_hop: None, again: false };
                let told = question.told();
                let reply = ask::ask(question, None, hung_up(handle)).await;
                let answer = typed(reply, shown, told)?.into_iter().next().unwrap_or_default();
                handle.authenticate_password(user.clone(), answer).await.map_err(|e| e.to_string())?.into()
            }
            // A saved password is sent once: not again as an answer.
            With::Interactive => interactive(handle, &mut hop, answers_prompt, typed_here).await?,
            With::KeyFile => key_file(handle, &mut hop, typed_here).await?,
            With::Keys => match agent::offer(handle, &hop, waiting).await {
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
            With::Interactive if answers_prompt => "the password",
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

async fn key_file(handle: &mut Handle<Client>, hop: &mut Hop, typed: &Mutex<Typed>) -> Result<Step, String> {
    let SshAuth::KeyFile(path) = hop.auth.clone() else { return Err("No key file is chosen.".into()) };
    let path = &path;
    // The server takes keys: now the passphrase is needed.
    let mut again = false;
    while locked(path, &hop.secret) {
        let question = SshQuestion::Passphrase { server: asked_of(hop), key_file: path.clone(), save_hop: save_hop(hop), again };
        own(hop, question, typed).await?;
        again = true;
    }
    if again {
        may_send(handle, hop, typed).await?;
    }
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

/// keyboard-interactive: with `by_password`, the password for a single
/// password prompt (asked for first when it isn't saved); anything else is
/// asked of the person, in the server's words.
async fn interactive(handle: &mut Handle<Client>, hop: &mut Hop, by_password: bool, typed_here: &Mutex<Typed>) -> Result<Step, String> {
    let shown = &hop.shown.clone();
    let mut reply =
        handle.authenticate_keyboard_interactive_start(hop.user.clone(), None::<String>).await.map_err(|e| e.to_string())?;
    // The prompt the saved password answered, and whether anything has been
    // asked: it answers the first question only.
    let (mut answered, mut asked_before): (Option<String>, bool) = (None, false);
    // What the person was last asked.
    let mut last: Option<Vec<String>> = None;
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
                if prompts.len() > MOST_PROMPTS {
                    return Err(format!("{shown} asked more than {MOST_PROMPTS} questions at once; signing in was given up."));
                }
                match (prompts.as_slice(), by_password) {
                    ([], _) => Vec::new(),
                    ([one], true) if !asked_before && !one.echo && asks_password(&one.prompt) => {
                        (answered, asked_before) = (Some(one.prompt.clone()), true);
                        if hop.secret.is_empty() {
                            let question = SshQuestion::Password {
                                server: asked_of(hop),
                                user: hop.user.clone(),
                                save_hop: save_hop(hop),
                                again: false,
                            };
                            own(hop, question, typed_here).await?;
                            may_send(handle, hop, typed_here).await?;
                        }
                        vec![hop.secret.clone()]
                    }
                    // The same question again: the answer was wrong.
                    ([one], _) if answered.as_deref() == Some(one.prompt.as_str()) => {
                        return Ok(Step::Refused(MethodSet::empty()));
                    }
                    _ => {
                        asked_before = true;
                        let texts: Vec<String> = prompts.iter().map(|p| p.prompt.clone()).collect();
                        let question = SshQuestion::ServerAsks {
                            server: asked_of(hop),
                            name: clean(&name, &hop.secret, MOST_PROMPT),
                            instructions: clean(&instructions, &hop.secret, MOST_SAID),
                            prompts: prompts.iter().map(|p| SshPrompt { text: clean(&p.prompt, &hop.secret, MOST_PROMPT), echo: p.echo }).collect(),
                            again: last.as_ref() == Some(&texts),
                        };
                        last = Some(texts);
                        let told = question.told();
                        let reply = ask::ask(question, None, hung_up(handle)).await;
                        self::typed(reply, shown, told)?
                    }
                }
            }
        };
        reply = handle.authenticate_keyboard_interactive_respond(answers).await.map_err(|e| e.to_string())?;
    }
    Err(format!("{shown} kept asking questions; signing in was given up."))
}
