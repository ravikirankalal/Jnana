//! What an SSH tunnel asks a person, who may answer, and the desk where a
//! question waits: a new server, the server's own prompts, a passphrase or
//! password of Jnana's own, a program to allow. Only a person in the window
//! answers ([`by_person`]); anything Jnana or an agent started parks the
//! question and ends, having sent nothing more.
//!
//! Not here: what each answer does (`trust`, `program`, `auth`), or how it is
//! drawn (the app).

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use tokio::sync::{oneshot, watch};
use uuid::Uuid;

use super::SshTunnel;

/// The server a question is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshServer {
    /// As the profile or the SSH config names it.
    pub host: String,
    pub port: u16,
    /// "directly", "through jump-1.example.com (2 of 3)".
    pub reached: String,
    /// The profile's hop (of `SshTunnel::hops`) it is, or leads to.
    pub hop: usize,
}

/// One of a server's own prompts, control characters stripped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshPrompt {
    pub text: String,
    /// What is typed may be shown.
    pub echo: bool,
}

/// What is asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshQuestion {
    /// A server whose key no known_hosts file has. Nothing secret has gone to
    /// it. Answered with [`SshAnswer::Trust`], [`SshAnswer::Once`] or
    /// [`SshAnswer::Cancel`].
    NewServer {
        server: SshServer,
        /// "ED25519", "ECDSA, 256 bits", "RSA, 3072 bits".
        key_type: String,
        /// "SHA256:…".
        fingerprint: String,
        /// Where [`SshAnswer::Trust`] writes.
        known_hosts: PathBuf,
    },
    /// The server's own words (keyboard-interactive), whole. Answered with
    /// [`SshAnswer::Texts`], one per prompt. Never saved.
    ServerAsks {
        server: SshServer,
        name: String,
        instructions: String,
        prompts: Vec<SshPrompt>,
        /// The same prompt as the last answer's.
        again: bool,
    },
    /// Jnana's own question: the passphrase of a key file. One text.
    Passphrase {
        server: SshServer,
        key_file: PathBuf,
        /// The profile's hop whose secret it would be; `None`: it can't be
        /// saved (a jump the SSH config added).
        save_hop: Option<usize>,
        /// The last one didn't open the key.
        again: bool,
    },
    /// Jnana's own question: a password that isn't saved. One text.
    Password { server: SshServer, user: String, save_hop: Option<usize>, again: bool },
    /// A `ProxyCommand` not allowed yet for this host. Answered with
    /// [`SshAnswer::Allow`] or [`SshAnswer::Cancel`] ("Not now").
    Program {
        server: SshServer,
        /// As it will run, the config's tokens expanded.
        command: String,
        /// Its name alone ("cloudflared"), for the step and the dialog.
        program: String,
        file: PathBuf,
        line: usize,
        /// The command allowed before, when it has changed since.
        before: Option<String>,
    },
}

impl SshServer {
    /// The host as a sentence names it: with the port when it isn't 22, since
    /// several servers can be one address.
    pub fn named(&self) -> String {
        if self.port == 22 { self.host.clone() } else { crate::connect::host_port(&self.host, self.port) }
    }
}

/// A typed secret: never printed.
#[derive(Clone, PartialEq, Eq)]
pub struct SshSecret(String);

impl SshSecret {
    pub fn new(typed: impl Into<String>) -> Self {
        Self(typed.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for SshSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SshSecret(…)")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshAnswer {
    /// Trust and remember.
    Trust,
    /// Connect once: kept in memory until Jnana quits.
    Once,
    /// Allow this command for this host.
    Allow,
    Texts(Vec<SshSecret>),
    /// [`SshAnswer::Texts`] for Jnana's own questions, to be saved once it
    /// has signed in ([`take_ssh_worked`]).
    Keep(Vec<SshSecret>),
    /// Cancel, or "Not now".
    Cancel,
}

/// A question that waits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshWaiting {
    pub id: u64,
    pub profile: Uuid,
    /// The connection's name.
    pub connection: String,
    pub question: SshQuestion,
    /// A connect holds its server open for the answer. Otherwise nobody
    /// pressed Connect, and nothing is held.
    pub live: bool,
    /// The server stopped waiting; only "Try again" is left.
    pub stopped: bool,
}

impl SshWaiting {
    /// The few words of the header, a row and a strip.
    pub fn words(&self) -> String {
        if self.stopped {
            return format!("{} stopped waiting for your answer", self.question.server().named());
        }
        self.question.words()
    }
}

impl SshQuestion {
    pub fn server(&self) -> &SshServer {
        match self {
            Self::NewServer { server, .. }
            | Self::ServerAsks { server, .. }
            | Self::Passphrase { server, .. }
            | Self::Password { server, .. }
            | Self::Program { server, .. } => server,
        }
    }

    pub fn words(&self) -> String {
        let host = &self.server().named();
        match self {
            Self::NewServer { .. } => format!("{host} is new"),
            Self::ServerAsks { prompts, .. } if prompts.iter().any(|p| p.text.to_lowercase().contains("code")) => {
                format!("{host} asks for a code")
            }
            Self::ServerAsks { .. } => format!("{host} asks a question"),
            Self::Passphrase { .. } => "your SSH key needs its passphrase".into(),
            Self::Password { .. } => format!("{host} asks for a password"),
            Self::Program { program, .. } => format!("{program} needs your OK"),
        }
    }

    /// What a connect nobody pressed, an agent's included, is told.
    pub fn told(&self) -> String {
        let host = &self.server().named();
        let what = match self {
            Self::NewServer { .. } => {
                format!("{host} is an SSH server Jnana has not met before. Only the user can say, in Jnana, whether to trust it.")
            }
            Self::ServerAsks { .. } | Self::Password { .. } => {
                format!("{host} asks for something only the user can give, in Jnana.")
            }
            Self::Passphrase { .. } => format!("The SSH key for {host} needs its passphrase, which only the user can type, in Jnana."),
            Self::Program { program, .. } => {
                format!("Reaching {host} runs {program}, which only the user can allow, in Jnana.")
            }
        };
        format!("{what} Nothing ran. Connect again once they have answered.")
    }
}

/// What answering did.
/// A secret the person asked to keep, after it signed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshWorked {
    pub profile: Uuid,
    /// The profile's hop (of `SshTunnel::hops`) it signed in to.
    pub hop: usize,
    /// That hop as the profile had it then.
    pub host: String,
    pub port: u16,
    pub user: String,
    pub secret: SshSecret,
}

static WORKED: LazyLock<Mutex<Vec<SshWorked>>> = LazyLock::new(Default::default);

/// The secrets to save, each handed out once. [`ssh_waiting_changes`] fires
/// when there is one.
pub fn take_ssh_worked() -> Vec<SshWorked> {
    std::mem::take(&mut *WORKED.lock())
}

/// Puts `worked` into its hop of `ssh`, unless that hop now leads elsewhere
/// or signs in as someone else. `true`: save the profile.
pub fn keep_ssh_secret(ssh: &mut SshTunnel, worked: &SshWorked) -> bool {
    let secret = worked.secret.expose().to_string();
    let same = |host: &str, port: u16, user: &str| host == worked.host && port == worked.port && user == worked.user;
    if let Some(jump) = ssh.jumps.get_mut(worked.hop) {
        let found = same(&jump.host, jump.port, &jump.user);
        if found {
            jump.secret = secret;
        }
        found
    } else if worked.hop == ssh.jumps.len() && same(&ssh.host, ssh.port, &ssh.user) {
        ssh.secret = secret;
        true
    } else {
        false
    }
}

pub(super) fn worked(worked: SshWorked) {
    WORKED.lock().push(worked);
    changed();
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SshAnswered {
    /// The connect that asked goes on.
    Sent,
    /// Nobody was holding a server open: connect again ([`by_person`]), which
    /// uses what was agreed to, or asks afresh.
    ConnectAgain,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshAnswerError {
    /// It was answered or withdrawn meanwhile.
    Gone,
    /// What was agreed to couldn't be kept (known_hosts, Jnana's settings).
    Failed(String),
}

/// Keeps what an answer agrees to, when no connect is left to do it.
pub(super) type Keep = Box<dyn FnOnce(&SshAnswer) -> Result<(), String> + Send>;

struct Entry {
    info: SshWaiting,
    /// The connects holding a server open for the answer, each under a
    /// number of its own; none: the question is parked.
    replies: Vec<(u64, oneshot::Sender<SshAnswer>)>,
    keep: Option<Keep>,
}

impl Entry {
    /// Gives `answer` to every connect that waits; `false` when none was left
    /// to take it.
    fn send(replies: Vec<(u64, oneshot::Sender<SshAnswer>)>, answer: &SshAnswer) -> bool {
        replies.into_iter().fold(false, |sent, (_, reply)| reply.send(answer.clone()).is_ok() || sent)
    }
}

/// Whether two connects may wait for one answer: not a server's own prompts,
/// whose codes are each connection's own.
fn shared(question: &SshQuestion) -> bool {
    !matches!(question, SshQuestion::ServerAsks { .. })
}

/// The server and key a new-server question is about.
fn server_key(question: &SshQuestion) -> Option<(&str, u16, &str)> {
    match question {
        SshQuestion::NewServer { server, fingerprint, .. } => Some((&server.host, server.port, fingerprint)),
        _ => None,
    }
}

#[derive(Default)]
struct Desk {
    next: u64,
    waiting: Vec<Entry>,
    /// What is kept for the connects of a connection only while some are
    /// under way.
    under_way: HashMap<Uuid, usize>,
    /// Questions the person cancelled, and up to which connect.
    cancelled: Vec<(Uuid, SshQuestion, u64)>,
    /// Typed secrets the server refused: what for, up to which connect, and
    /// what was said.
    refused: Vec<(Uuid, String, u64, String)>,
    /// Typed secrets that have worked, and those being tried, by connection
    /// and what they are for. In memory, never saved from here.
    worked: HashMap<(Uuid, String), SshSecret>,
    trying: HashMap<(Uuid, String), usize>,
}

impl Desk {
    /// Forgets what was kept for `profile`: nothing of it is under way.
    fn forget(&mut self, profile: Uuid) {
        self.cancelled.retain(|(p, _, _)| *p != profile);
        self.refused.retain(|(p, ..)| *p != profile);
        self.worked.retain(|(p, _), _| *p != profile);
    }
}

/// What a secret question is for: the server and user, or the server and key
/// file. `None` for a question that asks for no secret of Jnana's.
/// Also which hop, by which way, and the key the server showed: two that only
/// share a name share nothing.
fn secret_for(question: &SshQuestion, server_key: Option<&str>) -> Option<String> {
    let at = |server: &SshServer| {
        format!("{} hop {} {} {}", server.named(), server.hop, server.reached, server_key.unwrap_or_default())
    };
    match question {
        SshQuestion::Password { server, user, .. } => Some(format!("password {} {user}", at(server))),
        SshQuestion::Passphrase { server, key_file, .. } => Some(format!("passphrase {} {}", at(server), key_file.display())),
        _ => None,
    }
}

/// One connect under way for a connection.
struct UnderWay(Uuid, u64);

impl UnderWay {
    fn new(profile: Uuid) -> Self {
        let mut desk = DESK.lock();
        desk.next += 1;
        *desk.under_way.entry(profile).or_default() += 1;
        Self(profile, desk.next)
    }
}

impl Drop for UnderWay {
    fn drop(&mut self) {
        let mut desk = DESK.lock();
        let left = desk.under_way.entry(self.0).or_default();
        *left = left.saturating_sub(1);
        if *left == 0 {
            desk.under_way.remove(&self.0);
            desk.forget(self.0);
        }
    }
}

/// A typed secret on its way to the server: who would ask for the same waits
/// for it instead.
pub(super) struct Trying(Uuid, String);

impl Trying {
    pub(super) fn of(question: &SshQuestion, server_key: Option<&str>) -> Option<Self> {
        let trying = Self(profile(), secret_for(question, server_key)?);
        *DESK.lock().trying.entry((trying.0, trying.1.clone())).or_default() += 1;
        Some(trying)
    }

    /// The server refused it: the connects under way that would ask for the
    /// same end with `words` too, without a card of their own.
    pub(super) fn refused(&self, words: &str) {
        let mut desk = DESK.lock();
        let upto = desk.next;
        desk.refused.push((self.0, self.1.clone(), upto, words.to_string()));
    }

    /// The server took it (or it opened its key): it serves those that wait.
    pub(super) fn worked(&self, secret: &SshSecret) {
        DESK.lock().worked.insert((self.0, self.1.clone()), secret.clone());
        changed();
    }
}

impl Drop for Trying {
    fn drop(&mut self) {
        {
            let mut desk = DESK.lock();
            let key = (self.0, self.1.clone());
            let left = desk.trying.entry(key.clone()).or_default();
            *left = left.saturating_sub(1);
            if *left == 0 {
                desk.trying.remove(&key);
            }
        }
        changed();
    }
}

/// What another connect of this connection leaves for one that would ask the
/// same.
pub(super) enum Before {
    /// The secret it was given, which worked, or what the server said of one
    /// it refused.
    Known(Result<SshSecret, String>),
    /// One is on its way to the server.
    OnItsWay,
}

/// `None`: ask.
pub(super) fn typed_before(question: &SshQuestion, server_key: Option<&str>) -> Option<Before> {
    let key = (profile(), secret_for(question, server_key)?);
    if key.0.is_nil() || quiet() {
        return None;
    }
    let started = scope().started;
    let desk = DESK.lock();
    if let Some((_, _, _, words)) = desk.refused.iter().find(|(p, what, upto, _)| *p == key.0 && *what == key.1 && started <= *upto) {
        return Some(Before::Known(Err(words.clone())));
    }
    if let Some(secret) = desk.worked.get(&key) {
        return Some(Before::Known(Ok(secret.clone())));
    }
    (desk.trying.contains_key(&key) && by_person_here()).then_some(Before::OnItsWay)
}

/// Waits while one is on its way, with no connection open. `None`: ask.
pub(super) async fn typed_outcome(question: &SshQuestion, server_key: Option<&str>) -> Option<Result<SshSecret, String>> {
    let mut changes = ssh_waiting_changes();
    loop {
        match typed_before(question, server_key)? {
            Before::Known(known) => return Some(known),
            Before::OnItsWay => {}
        }
        if off_the_clock(changes.changed()).await.is_err() {
            return None;
        }
    }
}

static DESK: LazyLock<Mutex<Desk>> = LazyLock::new(Default::default);
static CHANGES: LazyLock<watch::Sender<u64>> = LazyLock::new(|| watch::channel(0).0);

fn changed() {
    CHANGES.send_modify(|n| *n += 1);
}

/// Every question that waits, oldest first.
pub fn ssh_waiting() -> Vec<SshWaiting> {
    DESK.lock().waiting.iter().map(|e| e.info.clone()).collect()
}

/// Fires whenever [`ssh_waiting`] would say something else.
pub fn ssh_waiting_changes() -> watch::Receiver<u64> {
    CHANGES.subscribe()
}

/// The person's answer to question `id`.
pub fn answer_ssh(id: u64, answer: SshAnswer) -> Result<SshAnswered, SshAnswerError> {
    let (entry, others) = {
        let mut desk = DESK.lock();
        let at = desk.waiting.iter().position(|e| e.info.id == id).ok_or(SshAnswerError::Gone)?;
        let entry = desk.waiting.remove(at);
        // Cancel settles it for every connect under way, those still on their
        // way to the question too.
        if answer == SshAnswer::Cancel && !entry.replies.is_empty() && shared(&entry.info.question) {
            let upto = desk.next;
            desk.cancelled.push((entry.info.profile, entry.info.question.clone(), upto));
        }
        // A key that is trusted is trusted for every connection that waits
        // to hear about it.
        let mut others = Vec::new();
        if matches!(answer, SshAnswer::Trust | SshAnswer::Once)
            && let Some(key) = server_key(&entry.info.question)
        {
            while let Some(at) = desk.waiting.iter().position(|e| !e.info.stopped && server_key(&e.info.question) == Some(key)) {
                others.push(desk.waiting.remove(at));
            }
        }
        (entry, others)
    };
    changed();
    // Those are told "once": one answer writes the key once.
    for other in others {
        Entry::send(other.replies, &SshAnswer::Once);
    }
    if !entry.replies.is_empty() {
        return Entry::send(entry.replies, &answer).then_some(SshAnswered::Sent).ok_or(SshAnswerError::Gone);
    }
    if answer != SshAnswer::Cancel
        && let Some(keep) = entry.keep
    {
        keep(&answer).map_err(SshAnswerError::Failed)?;
    }
    Ok(SshAnswered::ConnectAgain)
}

/// Takes question `id` away (the card closed on a parked one).
pub fn dismiss_ssh(id: u64) {
    DESK.lock().waiting.retain(|e| e.info.id != id);
    changed();
}

/// The connection of `profile` got through: nothing of it waits any more.
pub(crate) fn settled(profile: Uuid) {
    let mut desk = DESK.lock();
    let before = desk.waiting.len();
    desk.waiting.retain(|e| e.info.profile != profile || !e.replies.is_empty());
    if desk.waiting.len() != before {
        drop(desk);
        changed();
    }
}

/// Who started what runs now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// A person pressed for it: ask them.
    Person,
    /// Jnana or an agent: the question waits.
    Itself,
    /// Looking around (discovery): neither ask nor wait.
    Quiet,
}

#[derive(Clone)]
struct Scope {
    mode: Mode,
    profile: (Uuid, String),
    /// How many questions this attempt is waiting on a person for.
    asking: Arc<AtomicUsize>,
    /// The connect's number among those under way ([`UnderWay`]).
    started: u64,
}

tokio::task_local! {
    static SCOPE: Scope;
}

fn scope() -> Scope {
    SCOPE.try_with(Clone::clone).unwrap_or_else(|_| Scope { mode: Mode::Itself, profile: Default::default(), asking: Arc::default(), started: 0 })
}

/// Runs what a person pressed for (Connect, Reconnect, Try again, Test, Test
/// tunnel): its SSH questions are asked of them, and its limits stand still
/// while they answer. Wrap the future handed to the runtime.
pub async fn by_person<F: Future>(f: F) -> F::Output {
    SCOPE.scope(Scope { mode: Mode::Person, ..scope() }, f).await
}

/// Runs what may neither ask nor leave a question (discovery).
pub(crate) async fn quietly<F: Future>(f: F) -> F::Output {
    SCOPE.scope(Scope { mode: Mode::Quiet, ..scope() }, f).await
}

/// Names the connection that what `f` asks belongs to.
pub(crate) async fn for_profile<F: Future>(id: Uuid, name: String, f: F) -> F::Output {
    let under_way = UnderWay::new(id);
    SCOPE.scope(Scope { profile: (id, name), started: under_way.1, ..scope() }, f).await
}

/// The connection what runs here belongs to; nil where none is named.
pub(super) fn profile() -> Uuid {
    scope().profile.0
}

/// Whether what runs here is what a person pressed for.
pub(super) fn by_person_here() -> bool {
    scope().mode == Mode::Person
}

/// Whether what runs here is discovery, which takes and runs nothing.
pub(super) fn quiet() -> bool {
    scope().mode == Mode::Quiet
}

/// Ends once a person is being asked about `profile` by an attempt under way:
/// what another open of it would wait behind without a limit.
pub(crate) async fn waits_for_person(profile: Uuid) -> String {
    let mut changes = ssh_waiting_changes();
    loop {
        let asked = DESK.lock().waiting.iter().find(|e| e.info.profile == profile && e.info.live).map(|e| e.info.words());
        if let Some(words) = asked {
            return words;
        }
        if changes.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

/// `free`, unless a person is being asked about `profile`: then what is
/// asked, so that who nobody pressed for is told rather than kept waiting.
/// What a person pressed for waits.
pub(crate) async fn unless_person_asked<F: Future>(profile: Uuid, free: F) -> Result<F::Output, String> {
    if scope().mode == Mode::Person {
        return Ok(free.await);
    }
    tokio::select! {
        biased;
        got = free => Ok(got),
        words = waits_for_person(profile) => Err(words),
    }
}

/// Whether a person is being asked something for what runs here.
pub(crate) fn asking() -> bool {
    SCOPE.try_with(|s| s.asking.load(Ordering::SeqCst) > 0).unwrap_or(false)
}

tokio::task_local! {
    /// The time limits around what runs here, each set once it has passed.
    static LIMITS: Vec<Arc<AtomicBool>>;
    /// How much of this computer's own slow work goes on inside them.
    static WORKING: Arc<AtomicUsize>;
}

/// Counts down when the work ends or is dropped.
struct Working(Option<Arc<AtomicUsize>>);

impl Drop for Working {
    fn drop(&mut self) {
        if let Some(count) = &self.0 {
            count.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// `f`, which is work of this computer's (unlocking a key), not the server's:
/// the limits around it stand still meanwhile.
pub(super) async fn off_the_clock<F: Future>(f: F) -> F::Output {
    let working = Working(WORKING.try_with(Clone::clone).ok());
    if let Some(count) = &working.0 {
        count.fetch_add(1, Ordering::SeqCst);
    }
    f.await
}

/// The limits around the caller, to ask later whether one ended the wait.
pub(crate) fn limits() -> Vec<Arc<AtomicBool>> {
    LIMITS.try_with(Clone::clone).unwrap_or_default()
}

/// Whether one of `limits` has passed.
pub(crate) fn ended_by_a_limit(limits: &[Arc<AtomicBool>]) -> bool {
    limits.iter().any(|passed| passed.load(Ordering::SeqCst))
}

/// A caller's own time limit on a connect: unlike a Stop, what was signing in
/// is still heard out, so that a late refusal is remembered. `None`: it
/// passed.
pub async fn within_limit<F: Future>(limit: Duration, f: F) -> Option<F::Output> {
    within(limit, f).await.ok()
}

/// How often a limit that stands still for a person looks again.
const TICK: Duration = Duration::from_millis(100);

/// `f` within `limit`, not counting the time a person is being asked.
/// Where this ends the wait, what it was waiting for is heard out
/// ([`ended_by_a_limit`]); any other drop is someone stopping it.
pub(crate) async fn within<F: Future>(limit: Duration, f: F) -> Result<F::Output, ()> {
    let passed = Arc::new(AtomicBool::new(false));
    let mut limits = limits();
    limits.push(passed.clone());
    let working = WORKING.try_with(Clone::clone).unwrap_or_default();
    let f = WORKING.scope(working.clone(), LIMITS.scope(limits, f));
    tokio::pin!(f);
    let mut left = limit;
    loop {
        let step = left.min(TICK);
        let started = tokio::time::Instant::now();
        match tokio::time::timeout(step, &mut f).await {
            Ok(out) => return Ok(out),
            Err(_) if asking() || working.load(Ordering::SeqCst) > 0 => {}
            Err(_) => {
                left = left.saturating_sub(started.elapsed().max(step));
                if left.is_zero() {
                    passed.store(true, Ordering::SeqCst);
                    return Err(());
                }
            }
        }
    }
}

/// What came of asking.
pub(super) enum Reply {
    Answered(SshAnswer),
    /// Nobody to ask now: the question waits (or, quietly, is dropped).
    Waits,
    /// The server hung up before the answer came.
    HungUp,
}

/// Takes a waiting connect (question, waiter) off the desk when its attempt
/// is dropped, and the question with the last of them.
struct Withdraw(u64, u64);

impl Drop for Withdraw {
    fn drop(&mut self) {
        let mut desk = DESK.lock();
        let Some(at) = desk.waiting.iter().position(|e| e.info.id == self.0) else { return };
        let entry = &mut desk.waiting[at];
        entry.replies.retain(|(waiter, _)| *waiter != self.1);
        // One marked `stopped` stays to say so.
        if entry.replies.is_empty() && !entry.info.stopped {
            desk.waiting.remove(at);
            drop(desk);
            changed();
        }
    }
}

/// Puts `question` on the desk, or joins the connection's same one; the
/// question's id, and `reply`'s number on it.
fn add(question: SshQuestion, scope: &Scope, reply: Option<oneshot::Sender<SshAnswer>>, keep: Option<Keep>) -> (u64, u64) {
    let ids = {
        let mut desk = DESK.lock();
        let (profile, connection) = scope.profile.clone();
        desk.next += 1;
        let waiter = desk.next;
        // The same question already there: a second connect waits for the one
        // answer, and one that may not ask leaves the card as it is (a parked
        // one keeps its id, so that an open card stays good).
        let same = desk.waiting.iter_mut().find(|e| {
            let live = !e.replies.is_empty();
            !e.info.stopped
                && e.info.profile == profile
                && e.info.question == question
                && (live && shared(&question) || !live && reply.is_none())
        });
        if let Some(same) = same {
            match reply {
                Some(reply) => same.replies.push((waiter, reply)),
                None if same.replies.is_empty() => same.keep = keep,
                None => {}
            }
            return (same.info.id, waiter);
        }
        // One parked question a connection and server at a time.
        desk.waiting.retain(|e| {
            !e.replies.is_empty() || e.info.profile != profile || e.info.question.server().named() != question.server().named()
        });
        let id = waiter;
        let live = reply.is_some();
        let replies = reply.map(|reply| (waiter, reply)).into_iter().collect();
        desk.waiting.push(Entry { info: SshWaiting { id, profile, connection, question, live, stopped: false }, replies, keep });
        (id, waiter)
    };
    changed();
    ids
}

/// Asks `question`. `hung_up` ends when the server stops waiting.
pub(super) async fn ask(question: SshQuestion, keep: Option<Keep>, hung_up: impl Future<Output = ()>) -> Reply {
    let scope = scope();
    match scope.mode {
        Mode::Quiet => Reply::Waits,
        Mode::Itself => {
            add(question, &scope, None, keep);
            Reply::Waits
        }
        Mode::Person => {
            let cancelled = DESK
                .lock()
                .cancelled
                .iter()
                .any(|(p, asked, upto)| *p == scope.profile.0 && !p.is_nil() && *asked == question && scope.started <= *upto);
            if cancelled {
                return Reply::Answered(SshAnswer::Cancel);
            }
            let (send, answer) = oneshot::channel();
            let (id, waiter) = add(question, &scope, Some(send), keep);
            let _withdraw = Withdraw(id, waiter);
            scope.asking.fetch_add(1, Ordering::SeqCst);
            // No turn at the server is held while the person thinks.
            let reply = super::slots::without_turn(async move {
                tokio::select! {
                    answer = answer => Reply::Answered(answer.unwrap_or(SshAnswer::Cancel)),
                    () = hung_up => {
                        // This one's server: others may still hold theirs open.
                        if let Some(entry) = DESK.lock().waiting.iter_mut().find(|e| e.info.id == id) {
                            entry.replies.retain(|(w, _)| *w != waiter);
                            if entry.replies.is_empty() {
                                entry.info.stopped = true;
                                entry.info.live = false;
                            }
                        }
                        changed();
                        Reply::HungUp
                    }
                }
            })
            .await;
            scope.asking.fetch_sub(1, Ordering::SeqCst);
            reply
        }
    }
}

/// Characters that turn text around or take no room: what is read would not
/// be what is there.
pub(super) fn unseen(c: char) -> bool {
    matches!(c, '\u{061c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

/// Text from outside as it may be shown: newlines and tabs kept, other control
/// characters gone, unseen ones spelled out, at most `most` characters.
pub(super) fn shown(text: &str, most: usize) -> String {
    let mut out = String::new();
    for c in text.chars().filter(|c| matches!(c, '\n' | '\t') || !c.is_control()).take(most) {
        if unseen(c) {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}
