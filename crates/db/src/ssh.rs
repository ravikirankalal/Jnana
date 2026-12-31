//! SSH tunnels in pure Rust (`russh`): connect to each hop in turn (jump
//! hosts are reached through the previous hop, like `ssh -J`), then forward a
//! local port on 127.0.0.1 to the database's host and port from the last hop.
//! Its parts: [`route`] (the hops, as `~/.ssh/config` resolves them),
//! [`config`] (that file), [`known_hosts`] (host keys), [`auth`] (signing
//! in), [`agent`] (the agent's keys and ssh's own), [`keys`] (key files),
//! [`tokens`] (paths as the config writes them), [`reason`] (a failure in a
//! few words), [`watched`] (seeing a server close while it isn't read), and
//! `fake` (a stand-in host for tests elsewhere).
//! Not here: what the dialog shows of any of it (`jnana-connections`).

mod agent;
pub(crate) mod ask;
mod auth;
#[cfg(any(test, feature = "test-support"))]
mod fake;
#[cfg(any(test, feature = "test-support"))]
pub use fake::fake_ssh;
mod program;
mod steps;
mod trust;
mod watched;
pub(crate) mod config;
mod keys;
mod known_hosts;
mod reason;
mod route;
mod slots;
#[cfg(test)]
mod tests;
mod tokens;

use std::borrow::Cow;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use russh::client::{self, Handle};
use russh::keys::{Algorithm, PublicKeyOrCertificate};
use tokio::net::TcpListener;

use super::{SshAuth, SshHop, SshTunnel};
use known_hosts::{KnownHosts, Verdict};
pub use reason::{ssh_own_words, ssh_reason};
pub(crate) use reason::{Why, tunnel_trouble};
use crate::refused::Sent;
use reason::{COULD_NOT_REACH, server_said};
use route::Hop;

/// Limit for reaching and signing in to one hop.
pub(crate) const HOP_TIMEOUT: Duration = Duration::from_secs(15);

pub use ask::{
    SshAnswer, SshAnswerError, SshAnswered, SshPrompt, SshQuestion, SshSecret, SshServer, SshWaiting, SshWorked, answer_ssh,
    by_person, dismiss_ssh, keep_ssh_secret, ssh_waiting, ssh_waiting_changes, take_ssh_worked, within_limit,
};
pub use program::{AllowedProgram, allowed_programs, end_ssh_programs, forget_program, ssh_program_said};
pub use steps::{SshStep, SshStepState, test_tunnel_live};
pub use trust::{SshChangedKey, ssh_changed_key};

/// What of this computer signing in reads.
#[derive(Clone, Default)]
pub(crate) struct Env {
    pub home: Option<PathBuf>,
    /// `SSH_AUTH_SOCK`.
    pub auth_sock: Option<PathBuf>,
    pub system_known_hosts: Vec<PathBuf>,
    pub user: String,
    /// Jnana's own settings folder: the allowed programs.
    pub settings: Option<PathBuf>,
    /// Tests of other things: an unrecorded key is taken without a question.
    pub trusting: bool,
    /// Tests: how often an open tunnel asks its last hop ([`ASK_EVERY`]).
    pub ask_every: Option<Duration>,
    /// Where a running program's words are heard, for who watches the steps.
    pub heard: Arc<Mutex<Option<program::Heard>>>,
    /// Told when the first host has taken the tunnel's connection.
    pub reached: Arc<Reached>,
}

/// What a connect shows of its tunnel as it goes: that the first host has
/// taken its connection, and that it queues for a turn at a server.
pub(crate) struct Reached {
    yes: AtomicBool,
    said: tokio::sync::Notify,
    pub(crate) queued: tokio::sync::watch::Sender<Option<String>>,
    /// The secrets the person said to keep that signed in here.
    kept: Mutex<Vec<SshWorked>>,
}

impl Default for Reached {
    fn default() -> Self {
        let queued = tokio::sync::watch::channel(None).0;
        Self { yes: Default::default(), said: Default::default(), queued, kept: Default::default() }
    }
}

impl Reached {
    fn mark(&self) {
        if !self.yes.swap(true, Ordering::SeqCst) {
            self.said.notify_one();
        }
    }

    pub(crate) fn yet(&self) -> bool {
        self.yes.load(Ordering::SeqCst)
    }

    pub(crate) async fn wait(&self) {
        self.said.notified().await;
    }
}

/// What a connection ended before the server's first words says: nothing was
/// sent, so it is tried again.
const CUT_OFF: &str = "was cut off before the server said anything";
/// The same of one dropped during the key exchange: nothing secret goes before
/// it ends.
const CUT_IN_KEX: &str = "was cut off during the key exchange, with nothing sent";
/// What a sign-in says that closed its connection to wait for another's
/// outcome: it opens a new one when it goes on. Never shown.
const LATER: &str = "waits for another sign-in before it goes on";

impl Env {
    pub(crate) fn of_this_computer() -> Self {
        Self {
            home: dirs::home_dir(),
            auth_sock: std::env::var_os("SSH_AUTH_SOCK").map(PathBuf::from),
            system_known_hosts: ["/etc/ssh/ssh_known_hosts", "/etc/ssh/ssh_known_hosts2"].map(PathBuf::from).into(),
            user: std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_default(),
            settings: crate::Store::default_dir().ok(),
            trusting: false,
            ask_every: None,
            heard: Arc::default(),
            reached: Arc::default(),
        }
    }
}

/// The result of one hop of [`test_tunnel`]: the hops in order, then the
/// forward to the database when a target was given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HopResult {
    /// `user@host:port` for a hop, `host:port` for the forward.
    pub label: String,
    pub ok: bool,
    /// Time to reach and sign in to the hop (or open the forward).
    pub ms: Option<u64>,
    /// What went wrong, in plain words, then the SSH library's message.
    pub error: Option<String>,
    /// The fingerprint (`SHA256:…`) of a host key that no known_hosts file
    /// records, and that was accepted.
    pub new_host_key: Option<String>,
}

struct Client {
    /// The connection this is for: the handshake runs in the library's own
    /// task, which knows no connection.
    profile: uuid::Uuid,
    /// The name and port the key is recorded under.
    name: String,
    port: u16,
    shown: String,
    known: KnownHosts,
    /// What an unrecorded key is refused with, where it is.
    unrecorded: Option<String>,
    /// An unrecorded key is taken and written down as ssh does
    /// (`StrictHostKeyChecking accept-new` or `no`).
    takes_new: Option<(PathBuf, bool)>,
    trusting: bool,
    /// The unrecorded key to ask the person about.
    ask_about: Arc<Mutex<Option<russh::keys::PublicKey>>>,
    /// Why the host key was refused, if it was.
    refused: Arc<Mutex<Option<String>>>,
    unknown: Arc<Mutex<Option<String>>>,
    /// What the server said as it ended the connection.
    parting: Arc<Mutex<Option<String>>>,
    /// The server's banner says the password has to be changed.
    expired: Arc<AtomicBool>,
    /// The fingerprint of the key it showed.
    seen: Arc<Mutex<Option<String>>>,
}

/// Whether a banner says the password can no longer be used, and not only
/// that it soon will.
fn says_expired(banner: &str) -> bool {
    let b = banner.to_lowercase();
    b.contains("password has expired") || b.contains("password change required") || b.contains("password expired")
}

impl client::Handler for Client {
    type Error = russh::Error;

    async fn auth_banner(&mut self, banner: &str, _: &mut client::Session) -> Result<(), Self::Error> {
        if says_expired(banner) {
            self.expired.store(true, Ordering::SeqCst);
        }
        Ok(())
    }

    async fn disconnected(&mut self, reason: client::DisconnectReason<Self::Error>) -> Result<(), Self::Error> {
        match reason {
            client::DisconnectReason::ReceivedDisconnect(info) => {
                *self.parting.lock() = Some(info.message);
                Ok(())
            }
            client::DisconnectReason::Error(e) => Err(e),
        }
    }

    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let checked = match key {
            PublicKeyOrCertificate::PublicKey { key, .. } => self.check_key(key),
            PublicKeyOrCertificate::Certificate(certificate) => {
                if self.known.revokes(&self.name, self.port, certificate) {
                    Err(format!("The host key of {} is revoked: its certificate, or the authority that signed it.", self.shown))
                } else {
                    match self.known.trusts(&self.name, self.port, certificate) {
                        Ok(()) => Ok(()),
                        // As ssh: the key inside it, by itself.
                        Err(why) => {
                            let key = russh::keys::PublicKey::new(certificate.public_key().clone(), "");
                            match self.known.check(&self.name, self.port, &key) {
                                Verdict::Known => Ok(()),
                                _ => Err(format!("The host certificate of {} isn’t trusted: {why}.", self.shown)),
                            }
                        }
                    }
                }
            }
        };
        *self.seen.lock() = Some(match key {
            PublicKeyOrCertificate::PublicKey { key, .. } => trust::fingerprint(key),
            PublicKeyOrCertificate::Certificate(certificate) => {
                trust::fingerprint(&russh::keys::PublicKey::new(certificate.public_key().clone(), ""))
            }
        });
        match checked {
            Ok(()) => Ok(true),
            Err(refusal) => {
                *self.refused.lock() = Some(refusal);
                Ok(false)
            }
        }
    }
}

impl Client {
    fn check_key(&self, key: &russh::keys::PublicKey) -> Result<(), String> {
        let shown = &self.shown;
        match self.known.check(&self.name, self.port, key) {
            Verdict::Known => Ok(()),
            // One connected to once with another key is a changed one, not
            // a new server: no card, and nothing goes to it.
            Verdict::Unknown => match (trust::changed_since_once(&self.name, self.port, key), &self.unrecorded) {
                (Some(recorded), _) => {
                    let now = trust::fingerprint(key);
                    let changed = SshChangedKey { host: shown.clone(), file: PathBuf::new(), line: 0, recorded: recorded.clone(), shown: now.clone() };
                    trust::note_changed(self.profile, Some(changed));
                    Err(format!(
                        "The host key of {shown} changed since you connected once: it was {recorded}, and is now {now}. Nothing was sent. If that was expected, quit Jnana to forget the key, then connect again."
                    ))
                }
                (None, Some(why)) => Err(why.clone()),
                (None, None) => {
                    let written = self.takes_new.as_ref();
                    if let Some((file, hashed)) = written
                        && let Err(e) = trust::remember(file, &self.name, self.port, key, *hashed)
                    {
                        log::warn!(target: "jnana::ssh", "{e}");
                    }
                    if written.is_some() || self.trusting || trust::agreed_once(&self.name, self.port, key) {
                        *self.unknown.lock() = Some(trust::fingerprint(key));
                        Ok(())
                    } else {
                        // Nothing more goes to it: the person is asked first.
                        *self.ask_about.lock() = Some(key.clone());
                        Err(format!("{shown} has a host key that known_hosts doesn’t record."))
                    }
                }
            },
            Verdict::Changed { file, line } => {
                let recorded = self.known.fingerprint_at(&file, line).unwrap_or_default();
                trust::note_changed(
                    self.profile,
                    Some(SshChangedKey {
                        host: shown.clone(),
                        file: file.clone(),
                        line,
                        recorded,
                        shown: trust::fingerprint(key),
                    }),
                );
                Err(format!(
                    "The host key of {shown} changed ({} line {line}). If that was expected, remove the old key from that file.",
                    file.display()
                ))
            }
            Verdict::Revoked { file, line } => Err(format!("The host key of {shown} is revoked ({} line {line}).", file.display())),
            Verdict::Unvouched { file, line } => Err(format!(
                "The host certificate of {shown} isn’t trusted: it showed only a bare key, and {} line {line} names it under a certificate authority.",
                file.display()
            )),
        }
    }
}

/// A forwarded local port, open as long as this value lives.
pub(crate) struct Tunnel {
    pub local: SocketAddr,
    handles: Vec<Arc<Handle<Client>>>,
    task: tokio::task::JoinHandle<()>,
    /// The tunnel's own host, as the profile names it.
    from: String,
    /// How many connections are being forwarded.
    carried: Arc<AtomicUsize>,
    /// Dropped with the tunnel: every forwarded connection then closes, also
    /// one stuck on a hop that no longer answers.
    open: Arc<tokio::sync::watch::Sender<()>>,
    state: Arc<TunnelState>,
    watching_last: tokio::task::JoinHandle<()>,
    /// What was typed to be kept and signed this tunnel in: the connection
    /// reconnects with it, since the profile it was opened with has it not.
    pub(crate) kept: Vec<SshWorked>,
}

/// What watching an open tunnel's last hop has found.
#[derive(Default)]
struct TunnelState {
    /// It has closed, or the person had it closed.
    dead: AtomicBool,
    /// It says nothing. Only shown: nothing is closed for it.
    silent: AtomicBool,
}

/// The tunnel a session goes by: the newest of its connection, or an older
/// one kept for those on it. It keeps nothing of the tunnel open.
#[derive(Clone)]
pub(crate) struct TunnelWay {
    state: Arc<TunnelState>,
    last: std::sync::Weak<Handle<Client>>,
    open: std::sync::Weak<tokio::sync::watch::Sender<()>>,
    forwarding: tokio::task::AbortHandle,
}

impl TunnelWay {
    /// The tunnel has closed, or is gone.
    pub(crate) fn is_closed(&self) -> bool {
        self.state.dead.load(Ordering::SeqCst) || self.last.upgrade().is_none_or(|h| h.is_closed())
    }

    /// Whether the far end has said nothing for a while.
    pub(crate) fn is_silent(&self) -> bool {
        !self.is_closed() && self.state.silent.load(Ordering::SeqCst)
    }

    /// The person's Reconnect of a tunnel that says nothing: it is closed.
    pub(crate) fn close(&self) {
        let Some(open) = self.open.upgrade() else { return };
        close_tunnel(&self.state, &open, &self.forwarding);
        if let Some(last) = self.last.upgrade() {
            crate::runtime().spawn(async move {
                let _ = tokio::time::timeout(PROBE_TIMEOUT, last.disconnect(russh::Disconnect::ByApplication, "", "en")).await;
            });
        }
    }
}

/// How often an open tunnel's last hop is asked whether it is there, how long
/// an answer may take, and after how many silences running it is said not to
/// answer.
const ASK_EVERY: Duration = Duration::from_secs(10);
const MOST_UNANSWERED: u32 = 3;

static TUNNELS: std::sync::LazyLock<tokio::sync::watch::Sender<u64>> = std::sync::LazyLock::new(|| tokio::sync::watch::channel(0).0);

fn tunnels_changed() {
    TUNNELS.send_modify(|n| *n += 1);
}

/// Fires whenever a tunnel stops answering, answers again or closes.
pub fn ssh_tunnel_changes() -> tokio::sync::watch::Receiver<u64> {
    TUNNELS.subscribe()
}

/// Watches the tunnel's last hop. A real close (the server's end, a reset, a
/// disconnect) ends the tunnel: every connection through it closes, so that
/// each session on it finds itself lost. Silence ends nothing, since a gap in
/// the network, a VPN reconnecting or a sleeping computer is what TCP carries
/// through: the tunnel is only said not to answer, until it does.
async fn watch_last_hop(
    last: Arc<Handle<Client>>,
    arrived: watched::Arrived,
    every: Duration,
    state: Arc<TunnelState>,
    open: Arc<tokio::sync::watch::Sender<()>>,
    forwarding: tokio::task::AbortHandle,
) {
    let look = (every / 10).max(Duration::from_millis(10));
    let answer_within = PROBE_TIMEOUT.min(every);
    let mut unanswered = 0;
    // What had come before the last ping.
    let mut seen = arrived.load(Ordering::SeqCst);
    loop {
        let asked = Instant::now();
        while asked.elapsed() < every && !last.is_closed() {
            // Silent, anything at all from the far end ends it at once.
            let silent = state.silent.load(Ordering::SeqCst);
            tokio::time::sleep(if silent { look.min(Duration::from_millis(100)) } else { look }).await;
            if silent && arrived.load(Ordering::SeqCst) != seen {
                unanswered = 0;
                state.silent.store(false, Ordering::SeqCst);
                tunnels_changed();
            }
        }
        if last.is_closed() {
            break;
        }
        seen = arrived.load(Ordering::SeqCst);
        let answered = matches!(tokio::time::timeout(answer_within, last.send_ping()).await, Ok(Ok(())));
        unanswered = if answered || arrived.load(Ordering::SeqCst) != seen { 0 } else { unanswered + 1 };
        let silent = unanswered >= MOST_UNANSWERED;
        if state.silent.swap(silent, Ordering::SeqCst) != silent {
            tunnels_changed();
        }
    }
    close_tunnel(&state, &open, &forwarding);
}

/// Every connection through the tunnel closes, and no new one is carried.
fn close_tunnel(state: &TunnelState, open: &tokio::sync::watch::Sender<()>, forwarding: &tokio::task::AbortHandle) {
    state.dead.store(true, Ordering::SeqCst);
    state.silent.store(false, Ordering::SeqCst);
    forwarding.abort();
    open.send_replace(());
    tunnels_changed();
}

/// The tunnel's way to an address other than the one it forwards to: what an
/// Oracle listener's redirect names. It keeps nothing open by itself.
#[derive(Clone)]
pub(crate) struct Onward {
    last: std::sync::Weak<Handle<Client>>,
    from: String,
    carried: Arc<AtomicUsize>,
    closed: tokio::sync::watch::Receiver<()>,
}

impl std::fmt::Debug for Onward {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Onward through {}", self.from)
    }
}

impl Onward {
    /// A local address that leads to `host:port` as the last hop resolves and
    /// reaches it, for one connection, which ends with it.
    pub(crate) async fn forward(self, host: String, port: u16) -> Result<SocketAddr, String> {
        let at = host_port(&host, port);
        let from = &self.from;
        let last = self.last.upgrade().ok_or_else(|| format!("The tunnel through {from} is closed."))?;
        let name = host.trim_start_matches('[').trim_end_matches(']');
        let opening = last.channel_open_direct_tcpip(name, port as u32, "127.0.0.1", 0);
        let channel = match tokio::time::timeout(HOP_TIMEOUT, opening).await {
            Ok(Ok(channel)) => channel,
            Ok(Err(e)) => return Err(forward_error(from, &at, e)),
            Err(_) => return Err(format!("{from} {COULD_NOT_REACH} {at} within {} s.", HOP_TIMEOUT.as_secs())),
        };
        let cant = |e: std::io::Error| format!("Can’t open a local port: {e}");
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.map_err(cant)?;
        let local = listener.local_addr().map_err(cant)?;
        let one = Carried::new(&self.carried);
        let mut closed = self.closed.clone();
        tokio::spawn(async move {
            let (_one, _last) = (one, last);
            let forward = async {
                let Ok(Ok((mut socket, _))) = tokio::time::timeout(HOP_TIMEOUT, listener.accept()).await else { return };
                drop(listener);
                let _ = socket.set_nodelay(true);
                let _ = tokio::io::copy_bidirectional(&mut socket, &mut channel.into_stream()).await;
            };
            tokio::select! {
                _ = forward => {}
                _ = closed.changed() => {}
            }
        });
        Ok(local)
    }
}

/// One forwarded connection, counted for as long as it lives.
struct Carried(Arc<AtomicUsize>);

impl Carried {
    fn new(count: &Arc<AtomicUsize>) -> Self {
        count.fetch_add(1, Ordering::SeqCst);
        Self(count.clone())
    }
}

impl Drop for Carried {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Tunnel {
    pub(crate) fn onward(&self) -> Option<Onward> {
        let last = self.handles.last()?;
        Some(Onward {
            last: Arc::downgrade(last),
            from: self.from.clone(),
            carried: self.carried.clone(),
            closed: self.open.subscribe(),
        })
    }

    /// False once the last hop's session closed.
    pub fn is_alive(&self) -> bool {
        !self.state.dead.load(Ordering::SeqCst) && self.handles.last().is_some_and(|h| !h.is_closed()) && !self.task.is_finished()
    }

    /// Whether the far end has said nothing for a while.
    #[cfg(test)]
    pub(crate) fn is_silent(&self) -> bool {
        self.state.silent.load(Ordering::SeqCst)
    }

    /// What a session opened through this tunnel holds of it.
    pub(crate) fn way(&self) -> TunnelWay {
        TunnelWay {
            state: self.state.clone(),
            last: self.handles.last().map(Arc::downgrade).unwrap_or_default(),
            open: Arc::downgrade(&self.open),
            forwarding: self.task.abort_handle(),
        }
    }

    /// Whether the last hop answers a request of its own within
    /// [`PROBE_TIMEOUT`]. The SSH server answers it by itself, so a slow
    /// database behind it doesn't count; a frozen or unreachable hop does,
    /// which its keep-alives take half a minute to tell.
    pub(crate) fn answers(&self) -> impl Future<Output = bool> + Send + use<> {
        let last = self.handles.last().cloned();
        async move {
            let Some(last) = last else { return false };
            matches!(tokio::time::timeout(PROBE_TIMEOUT, last.send_ping()).await, Ok(Ok(()))) && !last.is_closed()
        }
    }

    /// Another tunnel takes the new sessions: this one stays for those on it,
    /// until the last has left or it closes.
    pub(crate) fn retire(self) {
        tokio::spawn(async move {
            while self.carried.load(Ordering::SeqCst) > 0 && self.is_alive() {
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        });
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        self.task.abort();
        self.watching_last.abort();
    }
}

/// The library's own preferences, with: the kinds of key the host is recorded
/// with asked for first (so that an honest server shows the recorded one), a
/// certificate asked for where an authority is recorded, and the SHA-2 key
/// exchanges and cipher that older servers have.
fn preferred(recorded: &[Algorithm], certificates: bool) -> russh::Preferred {
    let default = russh::Preferred::DEFAULT;
    let mut key = default.key.to_vec();
    key.sort_by_key(|a| !recorded.iter().any(|r| r == a || (r.clone().is_rsa() && a.clone().is_rsa())));
    let mut kex = default.kex.to_vec();
    let at = kex.iter().position(|k| *k == russh::kex::DH_GEX_SHA256).unwrap_or(kex.len());
    kex.splice(at..at, [russh::kex::ECDH_SHA2_NISTP256, russh::kex::ECDH_SHA2_NISTP384, russh::kex::ECDH_SHA2_NISTP521]);
    let mut cipher = default.cipher.to_vec();
    cipher.push(russh::cipher::AES_128_GCM);
    russh::Preferred {
        host_key_certificates: if certificates { Cow::Owned(key.clone()) } else { Cow::Borrowed(&[]) },
        key: Cow::Owned(key),
        kex: Cow::Owned(kex),
        cipher: Cow::Owned(cipher),
        ..default
    }
}

fn config(preferred: russh::Preferred) -> Arc<client::Config> {
    Arc::new(client::Config {
        preferred,
        inactivity_timeout: None,
        // Keep-alives hold the way open and let TCP find out, and none left
        // unanswered ends the connection (as ssh by default): a silent hop is
        // only said not to answer (`watch_last_hop`).
        keepalive_interval: Some(Duration::from_secs(10)),
        keepalive_max: 0,
        nodelay: true,
        ..Default::default()
    })
}

fn handshake_error(shown: &str, e: russh::Error) -> String {
    match e {
        russh::Error::NoCommonAlgo { kind, theirs, .. } => {
            let kind = match kind {
                russh::AlgorithmKind::Kex => "key exchange",
                russh::AlgorithmKind::Key => "host key",
                russh::AlgorithmKind::Cipher => "cipher",
                russh::AlgorithmKind::Mac => "MAC",
                russh::AlgorithmKind::Compression => "compression",
            };
            // The protocol's own markers are no algorithms.
            let theirs: Vec<&str> =
                theirs.iter().map(String::as_str).filter(|n| !n.starts_with("ext-info") && !n.starts_with("kex-strict")).collect();
            // The names are the server's: quoted, with nothing read from them.
            // Before anything secret went to it.
            format!("The SSH handshake failed: {shown} and Jnana share no {kind} algorithm. It offers:{}", server_said(&theirs.join(", "), &[], 1000))
        }
        e => format!("The SSH handshake with {shown} failed: {e}"),
    }
}

/// Signs in to `hop` over `stream` (a TCP connection, or a channel through
/// the previous hop). With the handle, the fingerprint of an unrecorded key.
/// An unrecorded key to ask about is left in `ask_about`, with nothing sent.
async fn sign_in<S>(
    hop: &Hop,
    env: &Env,
    stream: S,
    waiting: &AtomicBool,
    ask_about: &Arc<Mutex<Option<russh::keys::PublicKey>>>,
    typed: &Mutex<auth::Typed>,
) -> Result<SignedIn, String>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let mut known = KnownHosts::load(&hop.known_hosts)?;
    if let Some(file) = &hop.revoked_keys {
        known.revoke_listed(file)?;
    }
    // A kind trusted once is asked for again, as a recorded one is.
    let mut recorded = known.algorithms(&hop.known_as, hop.known_port);
    recorded.extend(trust::once_kinds(&hop.known_as, hop.known_port));
    let preferred = preferred(&recorded, !known.authorities(&hop.known_as, hop.known_port).is_empty());
    let seen: Arc<Mutex<Option<String>>> = Arc::default();
    let shown = &hop.shown;
    let unrecorded = if hop.known_hosts_command {
        Some(format!(
            "{shown} has a host key that no known_hosts file records; ~/.ssh/config gets it from a KnownHostsCommand, which Jnana doesn’t run."
        ))
    } else {
        hop.strict.then(|| {
            format!("{shown} has a host key that known_hosts doesn’t record, and ~/.ssh/config says StrictHostKeyChecking yes.")
        })
    };
    let (refused, unknown) = (Arc::new(Mutex::new(None)), Arc::new(Mutex::new(None)));
    let parting: Arc<Mutex<Option<String>>> = Arc::default();
    let expired: Arc<AtomicBool> = Arc::default();
    // Discovery takes no key, whatever the config says of new ones.
    let takes_new = hop.takes_new && !ask::quiet();
    let client = Client {
        profile: ask::profile(),
        expired: expired.clone(),
        parting: parting.clone(),
        name: hop.known_as.clone(),
        port: hop.known_port,
        unrecorded,
        takes_new: takes_new.then(|| hop.record_to.clone()).flatten().map(|file| (file, hop.hash_known)),
        // `accept-new` without a file to write is still taken, as ssh does.
        trusting: (env.trusting && !ask::quiet()) || takes_new,
        ask_about: ask_about.clone(),
        shown: hop.shown.clone(),
        known,
        refused: refused.clone(),
        unknown: unknown.clone(),
        seen: seen.clone(),
    };
    let (stream, watch) = watched::watch(stream);
    let mut handle = match client::connect_stream(config(preferred), stream, client).await {
        Ok(h) => h,
        Err(e) => {
            use russh::Error::{Disconnect, HUP, IO};
            return Err(refused.lock().take().unwrap_or_else(|| {
                // Nothing secret can have gone yet: one that was cut off may
                // be tried again.
                let cut = !watch.heard() || matches!(e, Disconnect | HUP | IO(_));
                typed.lock().cut = cut;
                if !watch.heard() {
                    format!("The SSH handshake with {} failed: the connection {CUT_OFF}.", hop.shown)
                } else if cut {
                    format!("The SSH handshake with {} failed: the connection {CUT_IN_KEX}.", hop.shown)
                } else {
                    handshake_error(&hop.shown, e)
                }
            }));
        }
    };
    {
        let key = seen.lock().clone();
        let mut typed = typed.lock();
        // What was typed for one server's key never goes to another's.
        if typed.typed_for.as_ref().is_some_and(|for_key| Some(for_key) != key.as_ref()) {
            return Err(format!(
                "The host key of {} changed since you typed what signs in to it, so that wasn’t sent. Connect again.",
                hop.shown
            ));
        }
        typed.server_key = key;
    }
    if let Err(e) = auth::sign_in(&mut handle, hop, waiting, typed, &watch).await {
        // A server that ends the connection says why, just after.
        for _ in 0..20 {
            if parting.lock().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let said = parting.lock().take();
        return Err(said.map_or(e, |said| {
            let keys = !matches!(hop.auth, SshAuth::Password);
            let mut typed = typed.lock();
            // A reason already known stands, and a connection given up (to
            // wait, or by a server that stopped waiting with nothing sent)
            // has none.
            if typed.why.is_none() && typed.wait.is_none() && (typed.password_sent || !typed.hung_up) {
                typed.why = if typed.password_sent {
                    // It may be the password: in doubt, and those who wait
                    // hear it (sshd at MaxAuthTries ends instead of refusing).
                    Some(Why::CodeRefused)
                } else {
                    keys.then_some(Why::TooManyKeys)
                };
            }
            // A server may repeat what it was just sent.
            let entered = typed.secret.iter().map(|s| s.expose().to_string());
            let secrets: Vec<String> =
                [hop.secret.clone()].into_iter().chain(entered).chain(typed.mask.lock().iter().cloned()).collect();
            if typed.password_sent {
                typed.hung_up = false;
            }
            ended(&hop.shown, &said, &secrets, keys)
        }));
    }
    // Let in only to be told to change it: nothing would be forwarded.
    if matches!(hop.auth, SshAuth::Password) && expired.load(Ordering::SeqCst) {
        typed.lock().why = Some(Why::PasswordExpired);
        return Err(auth::expired(&hop.shown));
    }
    let new_key = unknown.lock().take();
    Ok((handle, new_key, watch.arrived()))
}

/// A hop signed in to: its handle, the fingerprint of a key no file records,
/// and the count of what comes from it.
type SignedIn = (Handle<Client>, Option<String>, watched::Arrived);

/// How long [`identity`] goes by the config it read last.
const CONFIG_KEPT: Duration = Duration::from_secs(2);

/// The host and port the SSH config in `home` leads the tunnel's own host
/// to: what tells two profiles' tunnels apart, however each names it. Nothing
/// saved changes. Asked for many profiles at a time, so the file is read at
/// most every [`CONFIG_KEPT`]; a config that can't be read says nothing.
pub(crate) fn identity(ssh: &SshTunnel, home: Option<&std::path::Path>) -> (String, u16) {
    let hop = ssh.hops().pop().expect("the tunnel's own host");
    let (address, _) = route::address(&hop, &config_kept(home));
    (address.host, address.port)
}

/// Every host on the way there, as `user@host:port` in order: what makes two
/// tunnels two ways to two places, though the address at the far end reads the
/// same.
pub(crate) fn way(ssh: &SshTunnel, home: Option<&std::path::Path>) -> String {
    let user = std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_default();
    route::way(ssh, &config_kept(home), &user).join(",")
}

/// The SSH config of `home`, read at most every [`CONFIG_KEPT`].
fn config_kept(home: Option<&std::path::Path>) -> Arc<config::SshConfig> {
    type Kept = (PathBuf, Instant, Arc<config::SshConfig>);
    static LAST: Mutex<Option<Kept>> = Mutex::new(None);
    let config = home.map(|home| {
        let mut last = LAST.lock();
        match last.as_ref() {
            Some((read_in, at, config)) if read_in == home && at.elapsed() < CONFIG_KEPT => config.clone(),
            _ => {
                let config = Arc::new(config::SshConfig::load(home).ok().flatten().unwrap_or_default());
                *last = Some((home.to_path_buf(), Instant::now(), config.clone()));
                config
            }
        }
    });
    config.unwrap_or_default()
}

/// The server ended the connection while signing in, saying `why`.
fn ended(shown: &str, why: &str, secrets: &[String], keys_offered: bool) -> String {
    // What Jnana knows of its own side; the server's words only follow it.
    let tries = if keys_offered {
        " It may allow only so many tries (MaxAuthTries): name the right key in ~/.ssh/config (IdentityFile), or choose a key file."
    } else {
        ""
    };
    format!("{shown} ended the connection.{tries}{}", server_said(why, secrets, 300))
}

/// How long a tunnel's last hop has to answer before new sessions go another.
pub(crate) const PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// `host:port`, an IPv6 address in brackets.
fn host_port(host: &str, port: u16) -> String {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") }
}

/// Why `from` opened no channel to `target`.
fn forward_error(from: &str, target: &str, e: russh::Error) -> String {
    match e {
        russh::Error::ChannelOpenFailure(russh::ChannelOpenFailure::AdministrativelyProhibited) => {
            format!("{from} forbids forwarding to {target} (AllowTcpForwarding, PermitOpen or DisableForwarding in its sshd_config).")
        }
        e => format!("{from} {COULD_NOT_REACH} {target}: {e}"),
    }
}

/// Where a tunnel's first connection goes, as [`route`] resolves it.
pub(crate) struct WayIn {
    pub host: String,
    pub port: u16,
    /// The config reaches it through a `ProxyCommand`: that the address
    /// doesn't answer says nothing about the server.
    pub proxied: bool,
    /// The config's first jump, tried when the address above doesn't answer.
    pub otherwise: Option<(String, u16)>,
}

/// `None` without a host to try.
pub(crate) fn way_in(ssh: &SshTunnel) -> Option<WayIn> {
    way_in_with(ssh, &Env::of_this_computer())
}

fn way_in_with(ssh: &SshTunnel, env: &Env) -> Option<WayIn> {
    let first = match route::route(ssh, env) {
        Ok(route) => {
            let otherwise = route.otherwise.and_then(|way| way.into_iter().next()).map(|h| (h.host, h.port));
            route.hops.into_iter().next().map(|h| WayIn { host: h.host, port: h.port, proxied: h.proxy.is_some(), otherwise })
        }
        // A config that can't be read says so when connecting.
        Err(_) => ssh.hops().into_iter().next().map(|h| WayIn {
            host: h.host.trim().to_string(),
            port: h.port,
            proxied: false,
            otherwise: None,
        }),
    };
    first.filter(|w| !w.host.is_empty())
}

/// The most of a command shown.
const MOST_COMMAND: usize = 4000;

/// How long the direct way is tried for a host that has a `ProxyCommand`.
const DIRECT_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a hop waits while a person may have to act: approve a key in the
/// agent, or answer the server's question.
pub(crate) const PERSON_TIMEOUT: Duration = Duration::from_secs(120);

/// The name of the program that opens the way to `ssh`'s first hop, when
/// reaching it runs one: a step of its own.
pub(crate) fn program_step(ssh: &SshTunnel) -> Option<String> {
    program_of(ssh, &Env::of_this_computer())
}

fn program_of(ssh: &SshTunnel, env: &Env) -> Option<String> {
    let first = route::route(ssh, env).ok()?.hops.into_iter().next()?;
    // One reached directly while it can be has no such step.
    first.proxy.filter(|p| !p.direct_first).map(|p| program::name(&p.line))
}

/// What a sign-in to `hop` sends, for [`crate::refused`]: the secret, and the
/// keys that go or could go, so that another key (`ssh-add`, a new file) is
/// another try.
async fn sent_to(hop: &Hop) -> Sent {
    let named = match &hop.auth {
        SshAuth::KeyFile(path) => std::slice::from_ref(path),
        _ => hop.identity_files.as_slice(),
    };
    let files: Vec<Option<Vec<u8>>> = named.iter().map(|path| std::fs::read(path).ok()).collect();
    let how = (std::mem::discriminant(&hop.auth), files, agent::held(hop).await);
    Sent::new(format!("ssh {}@{}", hop.user, host_port(&hop.host, hop.port)), how, &hop.secret)
}

/// The right to send `sent` ([`Sent::turn`]): one connect sends an unproven
/// secret at a time, and the others send it only once it has signed in. The
/// wait ends with the other's attempt; one nobody pressed for is told instead
/// when a person is being asked. Only for one with no connection open: a
/// server counts those while they wait ([`turn_now`] for one that has).
async fn turn_to_send(sent: &Sent) -> Result<Option<crate::refused::Turn>, String> {
    let person = ask::by_person_here();
    let waiting = sent.turn((!person).then(ask::profile), move |why| !(person && why.is_some_and(Why::unanswered)));
    if person {
        // The other one has limits of its own.
        return ask::off_the_clock(waiting).await;
    }
    ask::unless_person_asked(ask::profile(), waiting)
        .await
        .unwrap_or_else(|words| Err(format!("{words}. Nothing ran. Connect again once they have answered.")))
}

/// [`turn_to_send`] without the wait. `Ok(None)`: another has the turn.
fn turn_now(sent: &Sent) -> Result<Option<Option<crate::refused::Turn>>, String> {
    sent.turn_now((!ask::by_person_here()).then(ask::profile))
}

/// [`sign_in`] as one attempt: not made for what was refused, heard out even
/// when this hop's limit passes first. `turn`: the right to send a secret it
/// already has; one that has a secret to ask for takes it once it has that
/// ([`auth`]): others join the question meanwhile.
#[allow(clippy::too_many_arguments)]
async fn signed<S>(
    hop: &Hop,
    env: &Env,
    stream: S,
    waiting: &Arc<AtomicBool>,
    sent: &Sent,
    ask_about: &Arc<Mutex<Option<russh::keys::PublicKey>>>,
    typed: &Arc<Mutex<auth::Typed>>,
    turn: Option<crate::refused::Turn>,
) -> Result<SignedIn, String>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let asks = auth::needs_secret(hop);
    let (hop, env, waiting, told, ask_about) = (hop.clone(), env.clone(), waiting.clone(), sent.clone(), ask_about.clone());
    let typed = typed.clone();
    let (profile, person) = (ask::profile(), ask::by_person_here());
    let attempt = Box::pin(async move {
        let signed = sign_in(&hop, &env, stream, &waiting, &ask_about, &typed).await;
        let entered = typed.lock().secret.clone();
        let why = if signed.is_err() { typed.lock().why } else { None };
        let went = entered.is_some() || !hop.secret.is_empty() || !matches!(hop.auth, SshAuth::Password);
        let password_went = matches!(hop.auth, SshAuth::Password) && went;
        let told = match entered {
            Some(secret) => {
                let mut with = hop;
                with.secret = secret.expose().to_string();
                sent_to(&with).await
            }
            None => told,
        };
        match &signed {
            Ok(_) => told.accepted(),
            // One that asked and was given nothing has sent nothing.
            Err(e) if why.is_some_and(Why::wrong_secret) && went => told.refused(e),
            // The password or what was asked besides it: not known which.
            Err(_) if password_went && why == Some(Why::CodeRefused) => {
                told.doubt();
                told.stands_no_more();
            }
            // No answer came: it may have been taken, or not.
            Err(_) if password_went && why == Some(Why::Broke) && typed.lock().password_sent => {
                told.unanswered();
                told.stands_no_more();
            }
            // It went, and the server now asks what only a person answers.
            Err(e) if password_went && why == Some(Why::Waits) => told.stands(profile, e),
            Err(_) if person && why == Some(Why::Cancelled) => told.stands_no_more(),
            Err(_) => {}
        }
        // A typed secret the server refused ends the connects that would
        // have been given it too.
        if let Err(e) = &signed
            && why.is_some_and(Why::wrong_secret)
            && let Some((trying, _)) = &typed.lock().trying
        {
            trying.refused(e);
        }
        // A typed password the server took serves the connects that wait.
        {
            let typed = typed.lock();
            if signed.is_ok() && typed.accepted {
                if let Some((trying, secret)) = &typed.trying {
                    trying.worked(secret);
                }
            }
        }
        // A reason at all is one that holds for those who wait too.
        if let Err(e) = &signed
            && why.is_some()
        {
            told.tell(why, e);
        }
        // The next one may go, now that the outcome is noted.
        let turn = typed.lock().turn.take();
        drop(turn);
        signed
    });
    if asks {
        return attempt.await;
    }
    crate::refused::heard_out(turn, attempt).await
}

/// The server a question about `hop` names.
pub(super) fn asked_of(hop: &Hop) -> SshServer {
    SshServer { host: hop.shown.clone(), port: hop.port, reached: hop.reached.clone(), hop: hop.declared }
}

/// What to hand out for saving once `hop`, whose secret was typed, has signed
/// in: `None` for a hop the profile doesn't write.
fn worked_of(hop: &Hop) -> Option<SshWorked> {
    hop.written.as_ref().map(|(host, port, user)| SshWorked {
        profile: ask::profile(),
        hop: hop.declared,
        host: host.clone(),
        port: *port,
        user: user.clone(),
        secret: SshSecret::new(hop.secret.clone()),
    })
}

/// The command to run for `hop`, once it is allowed.
async fn allowed_command(hop: &Hop, env: &Env) -> Result<Option<String>, String> {
    let Some(proxy) = &hop.proxy else { return Ok(None) };
    // Discovery runs no program, allowed or not.
    if ask::quiet() {
        return Err(format!(
            "Reaching {} runs a program, which only the user can allow. Nothing ran. Connect again once they have answered.",
            hop.shown
        ));
    }
    // A host typed in full whose key is on record is reached directly while
    // it can be.
    if proxy.direct_first && reached_directly(hop).await {
        return Ok(None);
    }
    let expand = |line: &str| {
        program::expand(line, &hop.host, hop.port, &hop.user, &hop.shown)
            .map_err(|part| format!("The ProxyCommand of {} in ~/.ssh/config has {part}, which Jnana can’t expand.", hop.shown))
    };
    if program::takes_user(&proxy.line) && !route::safe_name(&hop.user) {
        let file = match &env.home {
            Some(home) if proxy.file == home.join(".ssh/config") => "~/.ssh/config".to_string(),
            _ => proxy.file.display().to_string(),
        };
        return Err(format!(
            "The user name “{}” can’t be passed to the program in {file}, line {}, so nothing ran.",
            ask::shown(&hop.user, 80),
            proxy.at
        ));
    }
    let command = expand(&proxy.line)?;
    // What the card can't show whole is not run.
    if command.chars().count() > MOST_COMMAND {
        return Err(format!(
            "The program line for {} in {}, line {}, is longer than {MOST_COMMAND} characters, so it can’t be shown whole and nothing ran. Shorten it.",
            hop.shown,
            proxy.file.display(),
            proxy.at
        ));
    }
    let before = program::allowed(env.settings.as_deref(), &hop.host, hop.port);
    // Allowed is the line and what it runs: another user or host in its
    // tokens is another command.
    if before.as_ref().is_some_and(|p| p.command == proxy.line && p.runs == command) {
        return Ok(Some(command));
    }
    let question = SshQuestion::Program {
        server: asked_of(hop),
        command: ask::shown(&command, MOST_COMMAND),
        program: ask::shown(&program::name(&command), MOST_COMMAND),
        file: proxy.file.clone(),
        line: proxy.at,
        before: before.map(|p| ask::shown(&p.runs, MOST_COMMAND)),
    };
    let told = question.told();
    let allowed = AllowedProgram { host: hop.host.clone(), port: hop.port, command: proxy.line.clone(), runs: command.clone() };
    let settings = env.settings.clone();
    let allow = move |answer: &SshAnswer| match answer {
        SshAnswer::Allow => program::allow(settings.as_deref(), allowed.clone()),
        _ => Ok(()),
    };
    let keep = allow.clone();
    match ask::ask(question, Some(Box::new(keep)), std::future::pending()).await {
        ask::Reply::Answered(answer @ SshAnswer::Allow) => allow(&answer).map(|()| Some(command)),
        ask::Reply::Waits => Err(told),
        _ => Err(format!("The program for {} was not allowed, so nothing ran.", hop.shown)),
    }
}

/// Asks whether to take `key`, shown by `hop` and recorded nowhere. `Ok`:
/// the hop is to be tried again; `true` when the key was written down.
async fn agree_to_key(hop: &Hop, key: russh::keys::PublicKey) -> Result<bool, String> {
    let question = SshQuestion::NewServer {
        server: asked_of(hop),
        key_type: trust::kind_words(&key),
        fingerprint: trust::fingerprint(&key),
        // Empty: nothing would be written.
        known_hosts: hop.record_to.clone().unwrap_or_default(),
    };
    let told = question.told();
    let (file, name, port, hashed) = (hop.record_to.clone(), hop.known_as.clone(), hop.known_port, hop.hash_known);
    let agree = move |answer: &SshAnswer| match answer {
        SshAnswer::Trust | SshAnswer::Once => {
            // Also where it is written: `UserKnownHostsFile /dev/null` keeps
            // nothing, and the key was agreed to all the same.
            trust::once(&name, port, &key, *answer == SshAnswer::Once);
            match &file {
                Some(file) if *answer == SshAnswer::Trust => trust::remember(file, &name, port, &key, hashed),
                _ => Ok(()),
            }
        }
        _ => Ok(()),
    };
    let keep = agree.clone();
    match ask::ask(question, Some(Box::new(keep)), std::future::pending()).await {
        ask::Reply::Answered(answer @ (SshAnswer::Trust | SshAnswer::Once)) => {
            agree(&answer).map(|()| answer == SshAnswer::Trust && hop.record_to.is_some())
        }
        ask::Reply::Waits => Err(told),
        _ => Err(format!("{} was not trusted. Nothing secret was sent to it.", hop.shown)),
    }
}

/// Reaches `hop` (directly, through its program, or through `prev`) and signs
/// in, asking the person for what only they can give.
async fn connect_hop(hop: &Hop, env: &Env, prev: Option<(&Handle<Client>, &str)>) -> Result<SignedIn, String> {
    if let Some(why) = &hop.refused {
        return Err(why.clone());
    }
    let mut hop = hop.clone();
    // A jump's way is the hop before it; only the first can have a program.
    let command = match prev {
        None => allowed_command(&hop, env).await?,
        Some(_) => None,
    };
    if let Some(command) = &command {
        hop.reached = format!("through the program {}", ask::shown(&program::name(command), MOST_COMMAND));
    }
    // At most: agree to the key, sign in, and once more for a server that
    // stopped waiting while the person typed.
    let (mut remembered, mut keep, mut again, mut accepted) = (false, false, false, false);
    let mut cuts = 0;
    // A typed secret still on its way, carried to the next connection.
    let mut carried = None;
    // The server key a typed secret was typed for.
    let mut typed_for = None;
    for _ in 0..8 {
        let sent = sent_to(&hop).await;
        if let Some(words) = sent.refused_before() {
            return Err(words);
        }
        // A password in doubt could lock the account: only the person's own
        // Connect or Try again sends it.
        if matches!(hop.auth, SshAuth::Password)
            && !hop.secret.is_empty()
            && !ask::by_person_here()
            && let Some(broke) = sent.doubted()
        {
            let last = if broke { "broke the connection while Jnana was signing in" } else { "didn’t accept the password or the code" };
            return Err(format!(
                "{} {last} last time, so Jnana hasn’t sent the saved password by itself. Only the user’s own Connect sends it. Nothing ran. Connect again once they have answered.",
                hop.shown
            ));
        }
        let ask_about: Arc<Mutex<Option<russh::keys::PublicKey>>> = Arc::default();
        let typed: Arc<Mutex<auth::Typed>> = Arc::default();
        {
            let mut typed = typed.lock();
            (typed.trying, typed.typed_for) = (carried.take(), typed_for.clone());
        }
        let outcome = try_hop(&hop, env, prev, command.as_deref(), &sent, &ask_about, &typed).await;
        let typed = std::mem::take(&mut *typed.lock());
        if let Some(secret) = typed.secret {
            hop.secret = secret.expose().to_string();
            keep = typed.keep;
            typed_for.clone_from(&typed.server_key);
        }
        hop.unlocked.extend(typed.unlocked);
        accepted |= typed.accepted;
        // Its connection is closed: it waits with none open, then opens
        // another.
        match typed.wait {
            Some(auth::Wait::Turn) => {
                carried = typed.trying;
                continue;
            }
            Some(auth::Wait::Secret(question)) => {
                typed_for.clone_from(&typed.server_key);
                match ask::typed_outcome(&question, typed.server_key.as_deref()).await {
                    Some(Ok(secret)) => match &question {
                        // A key the config names, not the hop's own secret.
                        SshQuestion::Passphrase { key_file, .. }
                            if !matches!(&hop.auth, SshAuth::KeyFile(path) if path == key_file) =>
                        {
                            hop.unlocked.push((key_file.clone(), secret));
                        }
                        _ => hop.secret = secret.expose().to_string(),
                    },
                    Some(Err(words)) => return Err(words),
                    None => {}
                }
                continue;
            }
            None => {}
        }
        if typed.hung_up && !again && outcome.is_err() {
            again = true;
            continue;
        }
        // Dropped before anything was sent (a busy sshd does that): it goes
        // once or twice more, after a pause that grows and isn't the others'.
        // Never a program: it was allowed to run, not to run again.
        if cuts < 2 && typed.cut && outcome.is_err() && command.is_none() {
            cuts += 1;
            let apart = (uuid::Uuid::new_v4().as_u128() % 300) as u64;
            tokio::time::sleep(Duration::from_millis(400) * cuts + Duration::from_millis(apart)).await;
            continue;
        }
        let key = ask_about.lock().take();
        match key {
            Some(key) => remembered = agree_to_key(&hop, key).await?,
            None => {
                if outcome.is_ok()
                    && keep
                    && accepted
                    && let Some(worked) = worked_of(&hop)
                {
                    env.reached.kept.lock().push(worked.clone());
                    ask::worked(worked);
                }
                return outcome.map(|(handle, new, arrived)| (handle, new.or_else(|| remembered.then(String::new)), arrived));
            }
        }
    }
    Err(format!("{} shows a different key each time.", hop.shown))
}

/// One try at `hop`, within its limit.
async fn try_hop(
    hop: &Hop,
    env: &Env,
    prev: Option<(&Handle<Client>, &str)>,
    command: Option<&str>,
    sent: &Sent,
    ask_about: &Arc<Mutex<Option<russh::keys::PublicKey>>>,
    typed: &Arc<Mutex<auth::Typed>>,
) -> Result<SignedIn, String> {
    let at = host_port(&hop.host, hop.port);
    let waiting = Arc::new(AtomicBool::new(false));
    // Its turn with the secret comes before there is a connection: a server
    // counts every one that is open and not signed in.
    let turn = if auth::needs_secret(hop) { None } else { turn_to_send(sent).await? };
    // Its places at this server, until it has signed in or given up.
    let slot = match command {
        Some(_) => None,
        None => {
            let slot = slots::Slot::new(&hop.host, hop.port, env.reached.clone());
            if ask::by_person_here() {
                slot.take(false).await;
            } else {
                // One nobody pressed for is told when a person is being asked.
                ask::unless_person_asked(ask::profile(), slot.take(false))
                    .await
                    .map_err(|words| format!("{words}. Nothing ran. Connect again once they have answered."))?;
            }
            Some(slot)
        }
    };
    let work = async {
        match (prev, command) {
            (None, Some(command)) => {
                let (through, mut heard) = program::run(command)?;
                // Its words never give back the hop's secret, saved or typed.
                heard.hide(typed.lock().mask.clone(), &hop.secret);
                env.reached.mark();
                *env.heard.lock() = Some(heard.clone());
                // Stopped, or failed: the program ends with this try.
                let mut ends = program::EndOnDrop::new(heard.clone());
                match signed(hop, env, through, &waiting, sent, ask_about, typed, turn).await {
                    // No connection came through it: the program ended or was
                    // never a way; its words are kept apart.
                    Err(e) if e.starts_with("The SSH handshake") && ask_about.lock().is_none() => {
                        let failed = heard.failure(command).await;
                        program::note_said(ask::profile(), heard.said());
                        Err(failed)
                    }
                    other => {
                        if other.is_ok() {
                            ends.keep();
                        }
                        other
                    }
                }
            }
            (None, None) => {
                let connect = tokio::net::TcpStream::connect((hop.host.as_str(), hop.port));
                let tcp = connect.await.map_err(|e| reach_error(&hop.host, &at, &e))?;
                let _ = tcp.set_nodelay(true);
                env.reached.mark();
                signed(hop, env, tcp, &waiting, sent, ask_about, typed, turn).await
            }
            (Some((prev, from)), _) => {
                let channel = prev
                    .channel_open_direct_tcpip(hop.host.clone(), hop.port as u32, "127.0.0.1", 0)
                    .await
                    .map_err(|e| forward_error(from, &at, e))?;
                signed(hop, env, channel.into_stream(), &waiting, sent, ask_about, typed, turn).await
            }
        }
    };
    let work = slots::under(slot.clone(), work);
    tokio::pin!(work);
    // A program may have the person sign in on a page first.
    let limit = if command.is_some() { PERSON_TIMEOUT } else { HOP_TIMEOUT };
    // The limits stand still while the person is being asked.
    match ask::within(limit, &mut work).await {
        Ok(signed) => signed,
        Err(()) if waiting.load(Ordering::SeqCst) => ask::within(PERSON_TIMEOUT.saturating_sub(limit), &mut work).await.unwrap_or_else(|()| {
            Err(format!(
                "Signing in to {} waited {} s for someone to approve the key in the SSH agent, or to answer.",
                hop.shown,
                PERSON_TIMEOUT.as_secs()
            ))
        }),
        Err(()) => Err(format!("{at} did not answer within {} s.", limit.as_secs())),
    }
}

fn reach_error(host: &str, addr: &str, e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::ConnectionRefused => format!("Nothing answers on {addr}. Is SSH running there?"),
        _ if e.to_string().contains("lookup") || e.to_string().contains("resolve") => format!("There is no host {host}."),
        _ => format!("Can’t reach {addr}: {e}"),
    }
}

/// A hop of the profile signed in to, with whatever jumps led there.
struct Signed {
    took: Duration,
    new_host_key: Option<String>,
    /// The config's jumps that led there.
    through: Option<String>,
}

impl Signed {
    /// What the connect step says besides its time.
    fn detail(&self) -> String {
        let through = self.through.as_ref().map(|jumps| format!("through {jumps}"));
        // Without a fingerprint: the person had it remembered just now.
        let first = self.new_host_key.as_deref().map(|key| {
            if key.is_empty() || key.ends_with(' ') { "New server, now remembered".to_string() } else { first_time_words(key) }
        });
        through.into_iter().chain(first).collect::<Vec<_>>().join(" · ")
    }
}

/// Whether something accepts a connection at `hop`'s address. Only the
/// network: nothing a server then says sends Jnana another way.
async fn reached_directly(hop: &Hop) -> bool {
    let connect = tokio::net::TcpStream::connect((hop.host.as_str(), hop.port));
    matches!(tokio::time::timeout(DIRECT_TIMEOUT, connect).await, Ok(Ok(_)))
}

/// Signs in to every hop in order. `on_hop(i, …)` reports each of the
/// profile's hops as it finishes: a jump the config adds is part of the one
/// it leads to.
async fn climb(
    ssh: &SshTunnel,
    env: &Env,
    on_hop: &mut impl FnMut(usize, Result<Signed, &str>),
) -> Result<(Vec<Arc<Handle<Client>>>, watched::Arrived), (usize, String)> {
    let mut arrived = watched::Arrived::default();
    let route = match route::route(ssh, env) {
        Ok(route) => route,
        Err((i, e)) => {
            on_hop(i, Err(&e));
            return Err((i, e));
        }
    };
    let hops = match route.otherwise {
        Some(otherwise) if !reached_directly(&route.hops[0]).await => otherwise,
        _ => route.hops,
    };
    let mut handles: Vec<Arc<Handle<Client>>> = Vec::with_capacity(hops.len());
    let mut started = Instant::now();
    let mut new_keys: Vec<String> = Vec::new();
    let mut jumps: Vec<&str> = Vec::new();
    for (at, hop) in hops.iter().enumerate() {
        let prev = handles.last().map(|h| (h.as_ref(), hops[at - 1].shown.as_str()));
        let mut hop_as_asked = hop.clone();
        hop_as_asked.reached = match (at, hops.len()) {
            (0, _) => "directly".to_string(),
            (at, of) => format!("through {} ({} of {of})", hops[at - 1].shown, at + 1),
        };
        match connect_hop(&hop_as_asked, env, prev).await {
            Ok((handle, new_key, from_it)) => {
                arrived = from_it;
                handles.push(Arc::new(handle));
                new_keys.extend(new_key.map(|k| if hop.added { format!("{} {k}", hop.label) } else { k }));
                if hop.added {
                    jumps.push(&hop.label);
                }
                if hops.get(at + 1).is_none_or(|next| next.declared != hop.declared) {
                    let new_host_key = (!new_keys.is_empty()).then(|| std::mem::take(&mut new_keys).join(", "));
                    let through = (!jumps.is_empty()).then(|| std::mem::take(&mut jumps).join(", "));
                    on_hop(hop.declared, Ok(Signed { took: started.elapsed(), new_host_key, through }));
                    started = Instant::now();
                }
            }
            Err(e) => {
                let e = if hop.added { format!("Through {}: {e}", hop.label) } else { e };
                on_hop(hop.declared, Err(&e));
                return Err((hop.declared, e));
            }
        }
    }
    Ok((handles, arrived))
}

/// The channel to the database from the last hop, opened once to see that it
/// can be.
async fn check_forward(last: &Handle<Client>, from: &str, target: (&str, u16)) -> Result<(), String> {
    let at = host_port(target.0, target.1);
    let host = target.0.trim_start_matches('[').trim_end_matches(']');
    match tokio::time::timeout(HOP_TIMEOUT, last.channel_open_direct_tcpip(host, target.1 as u32, "127.0.0.1", 0)).await {
        Ok(Ok(channel)) => {
            let _ = channel.close().await;
            Ok(())
        }
        Ok(Err(e)) => Err(forward_error(from, &at, e)),
        Err(_) => Err(format!("{from} {COULD_NOT_REACH} {at} within {} s.", HOP_TIMEOUT.as_secs())),
    }
}

/// Opens the tunnel: every hop in order, then a check that the last hop can
/// reach `target`, then the local forward. `on_hop(i, label, result)` reports
/// each hop as it finishes (the last index is the forward to `target`), with
/// the jumps the SSH config added on the way there. On failure, returns the
/// index of the hop that failed and why.
pub(crate) async fn open(
    ssh: &SshTunnel,
    target: (&str, u16),
    reached: Arc<Reached>,
    mut on_hop: impl FnMut(usize, &str, Result<(Duration, String), &str>),
) -> Result<Tunnel, (usize, String)> {
    let labels: Vec<String> = ssh.hops().iter().map(SshHop::label).collect();
    let env = Env { reached, ..Env::of_this_computer() };
    let opened = open_in(ssh, &env, target, &mut |i, r| {
        let label = labels.get(i).cloned().unwrap_or_else(|| host_port(target.0, target.1));
        on_hop(i, &label, r.map(|s| (s.took, s.detail())));
    })
    .await;
    if opened.is_ok() {
        // Nothing of this connection waits any more, nor has a changed key.
        ask::settled(ask::profile());
        trust::note_changed(ask::profile(), None);
    }
    opened
}

/// What a connect step says of a key no known_hosts file records.
pub fn first_time_words(fingerprint: &str) -> String {
    format!("First time here: key {fingerprint}, not in known_hosts")
}

/// Each of the profile's hops as the steps name it: with the host and port
/// really used where the SSH config changes them ("prod-db (10.0.0.5:2222)").
pub(crate) fn step_labels(ssh: &SshTunnel) -> Vec<String> {
    step_labels_with(ssh, &Env::of_this_computer())
}

fn step_labels_with(ssh: &SshTunnel, env: &Env) -> Vec<String> {
    let mut labels: Vec<String> = ssh.hops().iter().map(SshHop::label).collect();
    let Ok(route) = route::route(ssh, env) else { return labels };
    for hop in route.hops.iter().filter(|h| !h.added) {
        let Some(written) = ssh.hops().into_iter().nth(hop.declared) else { continue };
        if !hop.host.eq_ignore_ascii_case(&hop.shown) || hop.port != written.port {
            let user = if hop.user == env.user && written.user.is_empty() { String::new() } else { format!("{}@", hop.user) };
            labels[hop.declared] = format!("{user}{} ({})", hop.shown, host_port(&hop.host, hop.port));
        }
    }
    labels
}

async fn open_in(
    ssh: &SshTunnel,
    env: &Env,
    target: (&str, u16),
    on_hop: &mut impl FnMut(usize, Result<Signed, &str>),
) -> Result<Tunnel, (usize, String)> {
    let (handles, arrived) = climb(ssh, env, on_hop).await?;
    // The forward: can the last hop reach the database?
    let i = ssh.hops().len();
    let from = ssh.host.clone();
    let last = handles.last().cloned().expect("at least one hop");
    let started = Instant::now();
    if let Err(mut e) = check_forward(&last, &from, target).await {
        // A server says the same of an expired password it let in.
        if matches!(ssh.auth, SshAuth::Password) && ssh_reason(&e) == "Forwarding forbidden" {
            e.push_str(" It says the same where the password needs changing: sign in once with ssh to see.");
        }
        on_hop(i, Err(&e));
        return Err((i, e));
    }
    on_hop(i, Ok(Signed { took: started.elapsed(), new_host_key: None, through: None }));
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.map_err(|e| (i, format!("Can’t open a local port: {e}")))?;
    let local = listener.local_addr().map_err(|e| (i, e.to_string()))?;
    let (host, port) = (target.0.trim_start_matches('[').trim_end_matches(']').to_string(), target.1);
    let (open, watching) = tokio::sync::watch::channel(());
    let carried: Arc<AtomicUsize> = Arc::default();
    let count = carried.clone();
    let probed = last.clone();
    let task = tokio::spawn(async move {
        loop {
            let Ok((mut socket, peer)) = listener.accept().await else { break };
            if last.is_closed() {
                break;
            }
            let last = last.clone();
            let host = host.clone();
            let mut watching = watching.clone();
            let one = Carried::new(&count);
            tokio::spawn(async move {
                let _one = one;
                let _ = socket.set_nodelay(true);
                let forward = async {
                    let channel = match last.channel_open_direct_tcpip(host, port as u32, peer.ip().to_string(), peer.port() as u32).await
                    {
                        Ok(c) => c,
                        Err(e) => {
                            log::warn!(target: "jnana::ssh", "forward failed: {e}");
                            return;
                        }
                    };
                    let mut stream = channel.into_stream();
                    let _ = tokio::io::copy_bidirectional(&mut socket, &mut stream).await;
                };
                // Nothing is ever sent: it ends when the tunnel is dropped.
                tokio::select! {
                    _ = forward => {}
                    _ = watching.changed() => {}
                }
            });
        }
    });
    let (open, state): (Arc<_>, Arc<TunnelState>) = (Arc::new(open), Arc::default());
    let every = env.ask_every.unwrap_or(ASK_EVERY);
    let watching_last = tokio::spawn(watch_last_hop(probed, arrived, every, state.clone(), open.clone(), task.abort_handle()));
    let kept = std::mem::take(&mut *env.reached.kept.lock());
    Ok(Tunnel { local, handles, task, from: ssh.host.clone(), carried, open, state, watching_last, kept })
}

/// Tries every hop of `ssh` in turn and reports each, stopping at the first
/// failure (later hops are reported as not tried: `ok: false`, no error).
pub async fn test_tunnel(ssh: &SshTunnel) -> Vec<HopResult> {
    test(ssh, &Env::of_this_computer(), None).await
}

/// [`test_tunnel`], then whether the last hop can reach `host:port` (the database).
pub async fn test_tunnel_to(ssh: &SshTunnel, host: &str, port: u16) -> Vec<HopResult> {
    test(ssh, &Env::of_this_computer(), Some((host, port))).await
}

async fn test(ssh: &SshTunnel, env: &Env, target: Option<(&str, u16)>) -> Vec<HopResult> {
    let untried = |label: String| HopResult { label, ok: false, ms: None, error: None, new_host_key: None };
    let mut results: Vec<HopResult> = step_labels_with(ssh, env).into_iter().map(untried).collect();
    if let Some((h, p)) = target {
        results.push(untried(host_port(h, p)));
    }
    let mut record = |i: usize, r: Result<Signed, &str>| {
        if let Some(slot) = results.get_mut(i) {
            match r {
                Ok(signed) => {
                    slot.ok = true;
                    slot.ms = Some(signed.took.as_millis() as u64);
                    slot.new_host_key = signed.new_host_key;
                    if let Some(through) = signed.through {
                        slot.label = format!("{} through {through}", slot.label);
                    }
                }
                Err(e) => slot.error = Some(e.to_string()),
            }
        }
    };
    match target {
        Some(t) => {
            let _ = open_in(ssh, env, t, &mut record).await;
        }
        None => {
            let _ = climb(ssh, env, &mut record).await;
        }
    }
    results
}
