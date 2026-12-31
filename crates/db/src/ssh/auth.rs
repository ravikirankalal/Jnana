//! Signing in to one host: what the form chose, then whatever further step
//! the server asks for that can be answered with what there is, asking the
//! person for a secret that isn't saved only once it is needed.
//! Not here: offering the agent's keys ([`super::agent`]), reading key files
//! ([`super::keys`]), the host's key ([`super::known_hosts`]), connecting
//! again after a server stopped waiting ([`super`]).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use parking_lot::Mutex;
use russh::client::{AuthResult, Handle, KeyboardInteractiveAuthResponse};
use russh::keys::{PrivateKey, PrivateKeyWithHashAlg};
use russh::{MethodKind, MethodSet};
use tokio::io::AsyncRead;

use super::route::Hop;
use crate::refused::Turn;
use super::ask::{self, SshAnswer, SshPrompt, SshQuestion, SshSecret, Trying};
use super::watched::Watch;
use super::{Client, LATER, SshAuth, Why, agent, asked_of, keys, ssh_reason};

/// The most of a server's words shown, and of one prompt.
const MOST_SAID: usize = 4000;
const MOST_PROMPT: usize = 500;
/// The most prompts a server may put at once.
const MOST_PROMPTS: usize = 10;

/// A server's text for the card: never a secret back, saved or typed, then
/// cleaned and cut.
fn clean(text: &str, secrets: &[String], most: usize) -> String {
    ask::shown(&crate::outside::masked(text, secrets), most)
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

/// What the person typed of Jnana's own questions in one sign-in.
#[derive(Default)]
pub(super) struct Typed {
    pub secret: Option<SshSecret>,
    /// To be saved once it has signed in.
    pub keep: bool,
    /// The server closed the connection while the person was answering:
    /// nothing was sent on it.
    pub hung_up: bool,
    /// Passphrases typed for keys the SSH config names, kept for another
    /// connection of this attempt and never saved.
    pub unlocked: Vec<(PathBuf, SshSecret)>,
    /// The server accepted the hop's own secret, as that secret, on this
    /// connection: only then is a typed one worth saving.
    pub accepted: bool,
    /// Held from before the typed secret is sent until its outcome is noted
    /// (or this attempt is dropped).
    pub turn: Option<Turn>,
    /// The typed secret while it is on its way: other connects that would ask
    /// for the same wait for it.
    pub trying: Option<(Trying, SshSecret)>,
    /// This connection was given up to wait for another's outcome: with
    /// none open, then another.
    pub wait: Option<Wait>,
    /// Why it failed, where what happens next depends on it.
    pub why: Option<Why>,
    /// The connection was cut off before anything secret could go on it.
    pub cut: bool,
    /// A password went out on this connection.
    pub password_sent: bool,
    /// The fingerprint of the key this connection's server showed.
    pub server_key: Option<String>,
    /// The key the hop's secret was typed for: it goes to no other.
    pub typed_for: Option<String>,
    /// What the person typed, to be taken out of anything said back; shared
    /// with the program that carries the connection.
    pub mask: Arc<parking_lot::Mutex<Vec<String>>>,
}

/// `words` as the failure, with why.
fn because(typed: &Mutex<Typed>, why: Why, words: String) -> String {
    typed.lock().why = Some(why);
    words
}

/// What of another connect's this one waits for.
pub(super) enum Wait {
    /// The turn to send the secret it now has ([`Typed::trying`]).
    Turn,
    /// The secret another was given for this question, and whether it works.
    Secret(SshQuestion),
}

/// Whether signing in may ask for a secret: a password or a passphrase that
/// isn't saved. A saved passphrase that doesn't open its key is found later,
/// by the sign-in, rather than by unlocking the key twice.
pub(super) fn needs_secret(hop: &Hop) -> bool {
    match &hop.auth {
        SshAuth::Password => hop.secret.is_empty(),
        SshAuth::KeyFile(path) => hop.secret.is_empty() && locked(path),
        // One the config names may be asked for.
        SshAuth::Agent => hop.identity_files.iter().any(|path| hop.unlocked.iter().all(|(p, _)| p != path) && locked(path)),
    }
}

/// Whether the key file wants a passphrase (no unlocking).
fn locked(path: &Path) -> bool {
    keys::load(path, None).is_err_and(|e| ssh_reason(&e) == "Key needs a passphrase")
}

/// Asks for one of Jnana's own secrets; `true` with it: save it once it has
/// signed in. The question stays up though the server stops waiting: what is
/// typed goes to the next connection ([`Typed::hung_up`]). One another
/// connect of this connection was given, and that worked, is taken without
/// asking; one still on its way is waited for without this connection
/// ([`Wait::Secret`]).
async fn ask_own(question: SshQuestion, typed: &Mutex<Typed>) -> Result<(SshSecret, bool, Option<Trying>), String> {
    let server_key = typed.lock().server_key.clone();
    match ask::typed_before(&question, server_key.as_deref()) {
        Some(ask::Before::Known(known)) => return Ok((known?, false, None)),
        Some(ask::Before::OnItsWay) => {
            typed.lock().wait = Some(Wait::Secret(question));
            return Err(LATER.into());
        }
        None => {}
    }
    let asked = question.clone();
    let (told, host) = (question.told(), question.server().host.clone());
    let one = |texts: Vec<SshSecret>, keep| texts.into_iter().next().map(|text| (text, keep));
    let answer = match ask::ask(question, None, std::future::pending()).await {
        ask::Reply::Answered(SshAnswer::Texts(texts)) => one(texts, false),
        ask::Reply::Answered(SshAnswer::Keep(texts)) => one(texts, true),
        ask::Reply::Waits => return Err(because(typed, Why::Waits, told)),
        _ => None,
    };
    let (secret, keep) = answer.ok_or_else(|| because(typed, Why::Cancelled, format!("Signing in to {host} was cancelled.")))?;
    Ok((secret, keep, Trying::of(&asked, server_key.as_deref())))
}

/// [`ask_own`] for the hop's own password or passphrase, taken into it.
async fn own(hop: &mut Hop, question: SshQuestion, typed: &Mutex<Typed>) -> Result<(), String> {
    // One that didn't do is no longer on its way (nor to be waited for).
    typed.lock().trying = None;
    let since = crate::refused::mark();
    let (secret, keep, trying) = ask_own(question, typed).await?;
    hop.secret = secret.expose().to_string();
    super::sent_to(hop).await.typed_anew(since);
    let mut typed = typed.lock();
    typed.mask.lock().push(secret.expose().to_string());
    typed.trying = trying.map(|trying| (trying, secret.clone()));
    (typed.secret, typed.keep) = (Some(secret), keep);
    Ok(())
}

/// The server ended the connection on which something typed was to go, or
/// went: to be sent on another.
fn gone(hop: &Hop, typed: &Mutex<Typed>) -> String {
    typed.lock().hung_up = true;
    format!("{} stopped waiting for your answer.", hop.shown)
}

/// Nothing is sent on a connection the server has closed. The library may not
/// have seen it yet, or be reading nothing: the stream is asked.
fn still_there<S: AsyncRead + Unpin>(
    handle: &Handle<Client>,
    watch: &Watch<S>,
    hop: &Hop,
    typed: &Mutex<Typed>,
) -> Result<(), String> {
    if handle.is_closed() || watch.is_closed() {
        return Err(gone(hop, typed));
    }
    Ok(())
}

/// A send that failed (a refusal is no failure): with something typed on this
/// connection, the server stopped waiting.
fn unsent(e: russh::Error, hop: &Hop, typed: &Mutex<Typed>) -> String {
    let entered = {
        let typed = typed.lock();
        typed.secret.is_some() || !typed.unlocked.is_empty()
    };
    if entered { gone(hop, typed) } else { e.to_string() }
}

/// Before the hop's typed secret is sent: it is this connect's turn to send
/// it (several may have been given the same one), it hasn't been refused, and
/// the server is still there after the wait.
async fn may_send<S: AsyncRead + Unpin>(
    handle: &Handle<Client>,
    watch: &Watch<S>,
    hop: &Hop,
    typed: &Mutex<Typed>,
) -> Result<(), String> {
    match super::turn_now(&super::sent_to(hop).await)? {
        Some(turn) => typed.lock().turn = turn,
        // Another sends it: this connection doesn't stay open meanwhile.
        None => {
            typed.lock().wait = Some(Wait::Turn);
            return Err(LATER.into());
        }
    }
    still_there(handle, watch, hop, typed)
}

/// The key in `path`, which the SSH config names and wants its passphrase,
/// asked for now that it is about to be offered.
async fn unlock<S: AsyncRead + Unpin>(
    handle: &Handle<Client>,
    watch: &Watch<S>,
    hop: &Hop,
    path: &Path,
    typed: &Mutex<Typed>,
) -> Result<PrivateKey, String> {
    if let Some((_, secret)) = hop.unlocked.iter().find(|(p, _)| p == path) {
        return keys::open(path, Some(secret.expose().to_string())).await;
    }
    let mut again = false;
    loop {
        // Nothing to save it in: the form has no field for this key.
        let question = SshQuestion::Passphrase { server: asked_of(hop), key_file: path.to_path_buf(), save_hop: None, again };
        let (secret, _, trying) = ask_own(question, typed).await?;
        match keys::open(path, Some(secret.expose().to_string())).await {
            Ok(key) => {
                // It opened the key: that proves it, for those that wait too.
                if let Some(trying) = &trying {
                    trying.worked(&secret);
                }
                typed.lock().unlocked.push((path.to_path_buf(), secret));
                still_there(handle, watch, hop, typed)?;
                return Ok(key);
            }
            Err(e) if ssh_reason(&e) == "Wrong passphrase" => again = true,
            Err(e) => return Err(e),
        }
    }
}

/// What offering keys came to, with what was offered; or why no key could be.
type Offered = Result<(Step, &'static str), String>;

/// Offers the keys the agent and the files have, then those the SSH config
/// names that need their passphrase. An error of its own ends the sign-in:
/// the passphrase was not given.
async fn keys_offered<S: AsyncRead + Unpin>(
    handle: &mut Handle<Client>,
    watch: &Watch<S>,
    hop: &Hop,
    waiting: &AtomicBool,
    typed: &Mutex<Typed>,
) -> Result<Offered, String> {
    let mut offered = agent::offer(handle, hop, waiting).await;
    if matches!(offered, Ok((Step::Done | Step::Partial(_), _))) || handle.is_closed() {
        return Ok(offered);
    }
    for path in agent::locked(hop).await {
        let key = unlock(handle, watch, hop, &path, typed).await?;
        let step = agent::offer_file(handle, &hop.user, &path, key).await.map_err(|e| unsent(e, hop, typed))?;
        let done = !matches!(step, Step::Refused(_));
        offered = Ok((step, "every key file"));
        if done {
            break;
        }
    }
    Ok(offered)
}

/// Where the typed secret of a hop goes when it is to be saved.
fn save_hop(hop: &Hop) -> Option<usize> {
    hop.written.is_some().then_some(hop.declared)
}

/// What was typed, or why there is nothing: `told` for who started this
/// without a person there.
fn typed(reply: ask::Reply, shown: &str, told: String, state: &Mutex<Typed>) -> Result<Vec<String>, String> {
    match reply {
        ask::Reply::Answered(SshAnswer::Texts(texts)) => {
            let texts: Vec<String> = texts.iter().map(|t| t.expose().to_string()).collect();
            state.lock().mask.lock().extend(texts.iter().cloned());
            Ok(texts)
        }
        ask::Reply::Waits => Err(because(state, Why::Waits, told)),
        ask::Reply::HungUp => Err(format!("{shown} stopped waiting for your answer.")),
        ask::Reply::Answered(_) => Err(because(state, Why::Cancelled, format!("Signing in to {shown} was cancelled."))),
    }
}

/// The connection ended while signing in, with no answer.
fn broke(typed: &Mutex<Typed>, shown: &str) -> String {
    because(typed, Why::Broke, format!("The connection to {shown} broke while signing in: nothing says whether the sign-in was accepted."))
}

pub(super) fn expired(shown: &str) -> String {
    format!("{shown} says the password has expired. Change it with ssh, then save the new one.")
}

/// `waiting` is set while the SSH agent may be asking to use a key.
pub(super) async fn sign_in<S: AsyncRead + Unpin>(
    handle: &mut Handle<Client>,
    hop: &Hop,
    waiting: &AtomicBool,
    typed_here: &Mutex<Typed>,
    watch: &Watch<S>,
) -> Result<(), String> {
    let mut hop = hop.clone();
    let shown = &hop.shown.clone();
    let user = hop.user.clone();
    let mut left = match handle.authenticate_none(user.clone()).await.map_err(|e| e.to_string())? {
        AuthResult::Success => return Ok(()),
        AuthResult::Failure { remaining_methods, .. } => remaining_methods,
    };
    // The library says the same of a connection that ended without an
    // answer as of a refusal: nothing has been sent on this one.
    if left.is_empty() && (handle.is_closed() || watch.is_closed()) {
        return Err(broke(typed_here, shown));
    }
    if left.is_empty() {
        left = MethodSet::client_supported();
    }
    let by_password = matches!(hop.auth, SshAuth::Password);
    let mut used: Vec<With> = Vec::new();
    let mut accepted: Option<&str> = None;
    // The person has answered the server's own questions: a refusal from
    // here on says nothing of the saved secret.
    let mut answered = false;
    // Why the keys alone didn't do, while the server's prompts are tried.
    let mut keys_said: Option<(String, Option<Why>)> = None;
    let by_agent = matches!(hop.auth, SshAuth::Agent);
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
            // With the agent, as ssh: the server's prompts after the keys,
            // or in their place.
            (None, SshAuth::Agent)
                if offered(MethodKind::KeyboardInteractive)
                    && !used.contains(&With::Interactive)
                    && (used.contains(&With::Keys) || !offered(MethodKind::PublicKey)) =>
            {
                With::Interactive
            }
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
        // Whether the password went into one of this step's prompts.
        let mut password_went = false;
        // Whether a saved password goes into this step's prompt.
        let answers_prompt = by_password && !used[..used.len() - 1].contains(&With::Password);
        let step: Step = match with {
            With::Password => {
                if hop.secret.is_empty() {
                    let question =
                        SshQuestion::Password { server: asked_of(&hop), user: user.clone(), save_hop: save_hop(&hop), again: false };
                    own(&mut hop, question, typed_here).await?;
                    may_send(handle, watch, &hop, typed_here).await?;
                }
                typed_here.lock().password_sent = true;
                tokio::time::timeout(PASSWORD_ANSWER, handle.authenticate_password(user.clone(), hop.secret.clone()))
                    .await
                    .map_err(|_| {
                        let words = format!("{shown} didn’t answer the password. It may have expired and want changing: sign in once with ssh to see.");
                        because(typed_here, Why::PasswordNotTaken, words)
                    })?
                    .map_err(|e| unsent(e, &hop, typed_here))?
                    .into()
            }
            // The form has one secret, the key's: this one can't be saved.
            With::Asked => {
                let question = SshQuestion::Password { server: asked_of(&hop), user: user.clone(), save_hop: None, again: false };
                let told = question.told();
                let reply = ask::ask(question, None, watch.closed()).await;
                let answer = typed(reply, shown, told, typed_here)?.into_iter().next().unwrap_or_default();
                typed_here.lock().password_sent = true;
                handle.authenticate_password(user.clone(), answer).await.map_err(|e| e.to_string())?.into()
            }
            // A saved password is sent once: not again as an answer.
            With::Interactive => {
                interactive(handle, &mut hop, answers_prompt, typed_here, watch, &mut answered, &mut password_went).await?
            }
            With::KeyFile => key_file(handle, watch, &mut hop, typed_here).await?,
            With::Keys => match keys_offered(handle, watch, &hop, waiting, typed_here).await? {
                Ok((step, offered)) => {
                    tried = offered;
                    step
                }
                // No key to offer a server that was to take a password.
                Err(_) if key_first => return Err(not_offered("passwords", &left)),
                // Nor one that has prompts of its own as well.
                Err(e) if by_agent && accepted.is_none() && left.contains(&MethodKind::KeyboardInteractive) && !handle.is_closed() => {
                    keys_said = Some((e, typed_here.lock().why.take()));
                    continue;
                }
                Err(e) => return Err(e),
            },
        };
        // A refusal is only what the server said. The library reports a
        // connection that ended without an answer as one naming no way left.
        if let Step::Refused(more) = &step
            && more.is_empty()
            && (handle.is_closed() || watch.is_closed())
        {
            return Err(broke(typed_here, shown));
        }
        let what = match with {
            With::Password => "the password",
            // Typed for this sign-in: nothing saved is wrong.
            With::Asked => "that password",
            With::Interactive if answers_prompt => "the password",
            With::Interactive => "the answers",
            With::KeyFile => "the key",
            With::Keys => tried,
        };
        if matches!(step, Step::Done | Step::Partial(_)) && (matches!(with, With::Password | With::KeyFile) || password_went) {
            typed_here.lock().accepted = true;
        }
        match step {
            Step::Done => return Ok(()),
            Step::Partial(more) => {
                accepted = Some(if with == With::Keys { "a key" } else { what });
                left = more;
            }
            Step::Refused(_) if key_first => return Err(not_offered("passwords", &left)),
            Step::Refused(_) if answered => {
                return Err(because(typed_here, Why::CodeRefused, format!("{shown} didn’t accept the password or the code for {user}.")));
            }
            Step::Refused(more)
                if with == With::Keys && by_agent && accepted.is_none() && more.contains(&MethodKind::KeyboardInteractive) =>
            {
                let said = format!("{shown} refused {what} for {user}. It accepts: {}.", words(&more));
                keys_said = Some((said, Some(Why::KeyRefused)));
                left = more;
            }
            Step::Refused(more) => {
                // Refused without a question: what the keys came to stands.
                if with == With::Interactive
                    && let Some((said, why)) = keys_said.take()
                {
                    typed_here.lock().why = why;
                    return Err(said);
                }
                let first = accepted.map(|a| format!("accepted {a}, then ")).unwrap_or_default();
                let takes = if matches!(with, With::KeyFile | With::Keys) && !more.is_empty() {
                    format!(" It accepts: {}.", words(&more))
                } else {
                    String::new()
                };
                let why = match with {
                    With::Password => Why::PasswordRefused,
                    With::Asked => Why::PasswordNotTaken,
                    With::Interactive if answers_prompt => Why::PasswordRefused,
                    With::Interactive => Why::AnswersRefused,
                    With::KeyFile | With::Keys => Why::KeyRefused,
                };
                return Err(because(typed_here, why, format!("{shown} {first}refused {what} for {user}.{takes}")));
            }
        }
    }
    Err(format!("{shown} wants a further step than Jnana can do."))
}

fn words(methods: &MethodSet) -> String {
    methods.iter().map(<&str>::from).collect::<Vec<_>>().join(", ")
}

async fn key_file<S: AsyncRead + Unpin>(
    handle: &mut Handle<Client>,
    watch: &Watch<S>,
    hop: &mut Hop,
    typed: &Mutex<Typed>,
) -> Result<Step, String> {
    let SshAuth::KeyFile(path) = hop.auth.clone() else { return Err("No key file is chosen.".into()) };
    let path = &path;
    // The server takes keys: now the passphrase is needed.
    let mut again = false;
    let key = loop {
        let passphrase = (!hop.secret.is_empty()).then(|| hop.secret.clone());
        match keys::open(path, passphrase).await {
            Ok(key) => break Arc::new(key),
            Err(e) if matches!(ssh_reason(&e), "Key needs a passphrase" | "Wrong passphrase") => {
                let question = SshQuestion::Passphrase { server: asked_of(hop), key_file: path.clone(), save_hop: save_hop(hop), again };
                own(hop, question, typed).await?;
                again = true;
            }
            Err(e) => return Err(e),
        }
    };
    if again {
        if let Some((trying, secret)) = &typed.lock().trying {
            trying.worked(secret);
        }
        may_send(handle, watch, hop, typed).await?;
    }
    // As ssh: the certificate first, then the bare key.
    if let Some(certificate) = keys::certificate_beside(path) {
        let result = handle.authenticate_openssh_cert(hop.user.clone(), key.clone(), certificate).await.map_err(|e| unsent(e, hop, typed))?;
        if let step @ (Step::Done | Step::Partial(_)) = Step::from(result) {
            return Ok(step);
        }
    }
    let hash = handle.best_supported_rsa_hash().await.map_err(|e| unsent(e, hop, typed))?.flatten();
    let result = handle
        .authenticate_publickey(hop.user.clone(), PrivateKeyWithHashAlg::new(key, hash))
        .await
        .map_err(|e| unsent(e, hop, typed))?;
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
async fn interactive<S: AsyncRead + Unpin>(
    handle: &mut Handle<Client>,
    hop: &mut Hop,
    by_password: bool,
    typed_here: &Mutex<Typed>,
    watch: &Watch<S>,
    person_answered: &mut bool,
    password_went: &mut bool,
) -> Result<Step, String> {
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
                    return Err(because(typed_here, Why::PasswordExpired, expired(shown)));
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
                            may_send(handle, watch, hop, typed_here).await?;
                        }
                        *password_went = true;
                        typed_here.lock().password_sent = true;
                        vec![hop.secret.clone()]
                    }
                    // The same question again: the answer was wrong.
                    ([one], _) if answered.as_deref() == Some(one.prompt.as_str()) => {
                        return Ok(Step::Refused(MethodSet::empty()));
                    }
                    _ => {
                        asked_before = true;
                        let texts: Vec<String> = prompts.iter().map(|p| p.prompt.clone()).collect();
                        let mut secrets = typed_here.lock().mask.lock().clone();
                        secrets.push(hop.secret.clone());
                        let question = SshQuestion::ServerAsks {
                            server: asked_of(hop),
                            name: clean(&name, &secrets, MOST_PROMPT),
                            instructions: clean(&instructions, &secrets, MOST_SAID),
                            prompts: prompts.iter().map(|p| SshPrompt { text: clean(&p.prompt, &secrets, MOST_PROMPT), echo: p.echo }).collect(),
                            again: last.as_ref() == Some(&texts),
                        };
                        last = Some(texts);
                        let told = question.told();
                        // The library doesn't read while this waits.
                        let reply = ask::ask(question, None, watch.closed()).await;
                        let texts = self::typed(reply, shown, told, typed_here)?;
                        *person_answered = true;
                        texts
                    }
                }
            }
        };
        reply = handle.authenticate_keyboard_interactive_respond(answers).await.map_err(|e| unsent(e, hop, typed_here))?;
    }
    Err(format!("{shown} kept asking questions; signing in was given up."))
}
