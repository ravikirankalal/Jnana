//! SSH tunnels in pure Rust (`russh`): sign in to each hop in turn (jump
//! hosts are reached through the previous hop, like `ssh -J`), then forward a
//! local port on 127.0.0.1 to the database's host and port from the last hop.
//!
//! Host keys are checked against `~/.ssh/known_hosts`: a key that differs
//! from the recorded one is refused; an unknown host is accepted (and not
//! recorded), as the dialog shows the route it took.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use russh::client::{self, Handle};
use russh::keys::{PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use tokio::net::TcpListener;

use super::{SshAuth, SshHop, SshTunnel};

/// Limit for reaching and signing in to one hop.
pub(crate) const HOP_TIMEOUT: Duration = Duration::from_secs(15);

/// What a hop says when the next one is out of its reach; [`ssh_reason`]
/// reads it back.
const COULD_NOT_REACH: &str = "couldn’t reach";

/// A hop's failure in a few words, read from what this module (or, for the
/// first host, the system) said about it.
pub fn ssh_reason(message: &str) -> &'static str {
    let has = |words: &str| message.contains(words);
    if has("known_hosts line") {
        "Host key changed"
    } else if has("refused the password") {
        "Password refused"
    } else if has("refused the key") || has("refused every key") {
        "Key refused"
    } else if has("needs its passphrase") {
        "Key needs a passphrase"
    } else if has("use the key") {
        "Key can’t be read"
    } else if has("SSH agent") {
        "SSH agent can’t be used"
    } else if has("did not answer within") || has("No answer within") || (has(COULD_NOT_REACH) && has(" within ")) {
        "No answer"
    } else if has("Nothing answers") || has("Connection refused") {
        "Nothing listening"
    } else if has("There is no host") || has("lookup") {
        "No such host"
    } else if has(COULD_NOT_REACH) {
        "Not reachable"
    } else if has("handshake") {
        "Handshake failed"
    } else {
        "Failed"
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
}

struct Client {
    host: String,
    port: u16,
    /// Why the host key was refused, if it was.
    refused: Arc<Mutex<Option<String>>>,
}

impl client::Handler for Client {
    type Error = russh::Error;

    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let PublicKeyOrCertificate::PublicKey { key, .. } = key else { return Ok(true) };
        match russh::keys::check_known_hosts(&self.host, self.port, key) {
            Ok(_) => Ok(true),
            Err(russh::keys::Error::KeyChanged { line }) => {
                *self.refused.lock() = Some(format!(
                    "The host key of {} changed (known_hosts line {line}). If that was expected, remove the old key from ~/.ssh/known_hosts.",
                    self.host
                ));
                Ok(false)
            }
            // No known_hosts file, or it cannot be read: nothing to compare with.
            Err(_) => Ok(true),
        }
    }
}

/// A forwarded local port, open as long as this value lives.
pub(crate) struct Tunnel {
    pub local: SocketAddr,
    handles: Vec<Arc<Handle<Client>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Tunnel {
    /// False once the last hop's session closed.
    pub fn is_alive(&self) -> bool {
        self.handles.last().is_some_and(|h| !h.is_closed()) && !self.task.is_finished()
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn config() -> Arc<client::Config> {
    Arc::new(client::Config {
        inactivity_timeout: None,
        // A dead hop is noticed within ~30-40 s (3 unanswered keep-alives
        // 10 s apart), as a direct link is by TCP keep-alive.
        keepalive_interval: Some(Duration::from_secs(10)),
        keepalive_max: 3,
        nodelay: true,
        ..Default::default()
    })
}

/// Signs in to `hop` over `stream` (a TCP connection, or a channel through
/// the previous hop).
async fn sign_in<S>(hop: &SshHop, stream: S) -> Result<Handle<Client>, String>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let refused = Arc::new(Mutex::new(None));
    let client = Client { host: hop.host.clone(), port: hop.port, refused: refused.clone() };
    let mut handle = match client::connect_stream(config(), stream, client).await {
        Ok(h) => h,
        Err(e) => {
            return Err(refused.lock().take().unwrap_or_else(|| format!("The SSH handshake with {} failed: {e}", hop.host)));
        }
    };
    let user = if hop.user.is_empty() { whoami() } else { hop.user.clone() };
    let denied = |what: &str| format!("{} refused {what} for {user}.", hop.host);
    let ok = match &hop.auth {
        SshAuth::Password => handle
            .authenticate_password(user.clone(), hop.secret.clone())
            .await
            .map_err(|e| e.to_string())?
            .success()
            .then_some(())
            .ok_or_else(|| denied("the password")),
        SshAuth::KeyFile(path) => {
            let path = expand_home(path);
            let passphrase = (!hop.secret.is_empty()).then_some(hop.secret.as_str());
            let key = russh::keys::load_secret_key(&path, passphrase).map_err(|e| match e {
                russh::keys::Error::KeyIsEncrypted => format!("The key {} needs its passphrase.", path.display()),
                e => format!("Can’t use the key {}: {e}", path.display()),
            })?;
            let hash = handle.best_supported_rsa_hash().await.map_err(|e| e.to_string())?.flatten();
            handle
                .authenticate_publickey(user.clone(), PrivateKeyWithHashAlg::new(Arc::new(key), hash))
                .await
                .map_err(|e| e.to_string())?
                .success()
                .then_some(())
                .ok_or_else(|| denied("the key"))
        }
        SshAuth::Agent => agent_sign_in(&mut handle, &user).await.and_then(|ok| ok.then_some(()).ok_or_else(|| denied("every key in the SSH agent"))),
    };
    ok.map(|()| handle)
}

#[cfg(unix)]
async fn agent_sign_in(handle: &mut Handle<Client>, user: &str) -> Result<bool, String> {
    let mut agent = russh::keys::agent::client::AgentClient::connect_env()
        .await
        .map_err(|_| "No SSH agent is running (SSH_AUTH_SOCK is not set or not reachable). Choose a key file instead.".to_string())?;
    let identities = agent.request_identities().await.map_err(|e| format!("The SSH agent did not answer: {e}"))?;
    if identities.is_empty() {
        return Err("The SSH agent holds no keys. Add one with ssh-add, or choose a key file.".into());
    }
    let hash = handle.best_supported_rsa_hash().await.map_err(|e| e.to_string())?.flatten();
    for id in identities {
        let key = id.public_key().into_owned();
        match handle.authenticate_publickey_with(user, key, hash, &mut agent).await {
            Ok(r) if r.success() => return Ok(true),
            Ok(_) => continue,
            Err(e) => return Err(format!("The SSH agent couldn’t sign: {e}")),
        }
    }
    Ok(false)
}

#[cfg(not(unix))]
async fn agent_sign_in(_: &mut Handle<Client>, _: &str) -> Result<bool, String> {
    Err("Signing in with the SSH agent is not supported on this system yet. Choose a key file.".into())
}

fn whoami() -> String {
    std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_default()
}

fn expand_home(path: &std::path::Path) -> std::path::PathBuf {
    match path.strip_prefix("~") {
        Ok(rest) => dirs::home_dir().map(|h| h.join(rest)).unwrap_or_else(|| path.to_path_buf()),
        Err(_) => path.to_path_buf(),
    }
}

/// Reaches hop `i` (directly, or through `prev`) and signs in.
async fn connect_hop(hop: &SshHop, prev: Option<&Handle<Client>>) -> Result<Handle<Client>, String> {
    let work = async {
        match prev {
            None => {
                let addr = format!("{}:{}", hop.host, hop.port);
                let tcp = tokio::net::TcpStream::connect(&addr).await.map_err(|e| reach_error(&addr, &e))?;
                let _ = tcp.set_nodelay(true);
                sign_in(hop, tcp).await
            }
            Some(prev) => {
                let channel = prev
                    .channel_open_direct_tcpip(hop.host.clone(), hop.port as u32, "127.0.0.1", 0)
                    .await
                    .map_err(|e| format!("The previous hop {COULD_NOT_REACH} {}:{}: {e}", hop.host, hop.port))?;
                sign_in(hop, channel.into_stream()).await
            }
        }
    };
    tokio::time::timeout(HOP_TIMEOUT, work)
        .await
        .unwrap_or_else(|_| Err(format!("{}:{} did not answer within {} s.", hop.host, hop.port, HOP_TIMEOUT.as_secs())))
}

fn reach_error(addr: &str, e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::ConnectionRefused => format!("Nothing answers on {addr}. Is SSH running there?"),
        _ if e.to_string().contains("lookup") || e.to_string().contains("resolve") => {
            format!("There is no host {}.", addr.rsplit_once(':').map(|(h, _)| h).unwrap_or(addr))
        }
        _ => format!("Can’t reach {addr}: {e}"),
    }
}

/// Opens the tunnel: every hop in order, then a check that the last hop can
/// reach `target`, then the local forward. `on_hop(i, label, result)` reports
/// each hop as it finishes (the last index is the forward to `target`). On
/// failure, returns the index of the hop that failed and why.
pub(crate) async fn open(
    ssh: &SshTunnel,
    target: (&str, u16),
    mut on_hop: impl FnMut(usize, &str, Result<Duration, &str>),
) -> Result<Tunnel, (usize, String)> {
    let hops = ssh.hops();
    let mut handles: Vec<Arc<Handle<Client>>> = Vec::with_capacity(hops.len());
    for (i, hop) in hops.iter().enumerate() {
        let started = Instant::now();
        let label = hop.label();
        match connect_hop(hop, handles.last().map(|h| h.as_ref())).await {
            Ok(h) => {
                on_hop(i, &label, Ok(started.elapsed()));
                handles.push(Arc::new(h));
            }
            Err(e) => {
                on_hop(i, &label, Err(&e));
                return Err((i, e));
            }
        }
    }
    // The forward: can the last hop reach the database?
    let i = hops.len();
    let label = format!("{}:{}", target.0, target.1);
    let last = handles.last().cloned().expect("at least one hop");
    let started = Instant::now();
    let check = tokio::time::timeout(HOP_TIMEOUT, last.channel_open_direct_tcpip(target.0, target.1 as u32, "127.0.0.1", 0)).await;
    match check {
        Ok(Ok(ch)) => {
            let _ = ch.close().await;
            on_hop(i, &label, Ok(started.elapsed()));
        }
        Ok(Err(e)) => {
            let msg = format!("{} {COULD_NOT_REACH} {label}: {e}", hops[i - 1].host);
            on_hop(i, &label, Err(&msg));
            return Err((i, msg));
        }
        Err(_) => {
            let msg = format!("{} {COULD_NOT_REACH} {label} within {} s.", hops[i - 1].host, HOP_TIMEOUT.as_secs());
            on_hop(i, &label, Err(&msg));
            return Err((i, msg));
        }
    }
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.map_err(|e| (i, format!("Can’t open a local port: {e}")))?;
    let local = listener.local_addr().map_err(|e| (i, e.to_string()))?;
    let (host, port) = (target.0.to_string(), target.1);
    let task = tokio::spawn(async move {
        loop {
            let Ok((mut socket, peer)) = listener.accept().await else { break };
            if last.is_closed() {
                break;
            }
            let last = last.clone();
            let host = host.clone();
            tokio::spawn(async move {
                let _ = socket.set_nodelay(true);
                let channel = match last.channel_open_direct_tcpip(host, port as u32, peer.ip().to_string(), peer.port() as u32).await {
                    Ok(c) => c,
                    Err(e) => {
                        log::warn!(target: "jnana::ssh", "forward failed: {e}");
                        return;
                    }
                };
                let mut stream = channel.into_stream();
                let _ = tokio::io::copy_bidirectional(&mut socket, &mut stream).await;
            });
        }
    });
    Ok(Tunnel { local, handles, task })
}

/// Tries every hop of `ssh` in turn and reports each, stopping at the first
/// failure (later hops are reported as not tried: `ok: false`, no error).
pub async fn test_tunnel(ssh: &SshTunnel) -> Vec<HopResult> {
    test(ssh, None).await
}

/// [`test_tunnel`], then whether the last hop can reach `host:port` (the database).
pub async fn test_tunnel_to(ssh: &SshTunnel, host: &str, port: u16) -> Vec<HopResult> {
    test(ssh, Some((host, port))).await
}

async fn test(ssh: &SshTunnel, target: Option<(&str, u16)>) -> Vec<HopResult> {
    let hops = ssh.hops();
    let mut results: Vec<HopResult> =
        hops.iter().map(|h| HopResult { label: h.label(), ok: false, ms: None, error: None }).collect();
    if let Some((h, p)) = target {
        results.push(HopResult { label: format!("{h}:{p}"), ok: false, ms: None, error: None });
    }
    let record = |results: &mut Vec<HopResult>, i: usize, r: Result<Duration, &str>| {
        if let Some(slot) = results.get_mut(i) {
            match r {
                Ok(d) => {
                    slot.ok = true;
                    slot.ms = Some(d.as_millis() as u64);
                }
                Err(e) => slot.error = Some(e.to_string()),
            }
        }
    };
    match target {
        Some(t) => {
            let mut collected = Vec::new();
            let _ = open(ssh, t, |i, _, r| collected.push((i, r.map_err(str::to_string)))).await;
            for (i, r) in collected {
                match &r {
                    Ok(d) => record(&mut results, i, Ok(*d)),
                    Err(e) => record(&mut results, i, Err(e.as_str())),
                }
            }
        }
        None => {
            // Every handle stays open until the end: later hops run through them.
            let mut open_hops: Vec<Handle<Client>> = Vec::new();
            for (i, hop) in hops.iter().enumerate() {
                let started = Instant::now();
                match connect_hop(hop, open_hops.last()).await {
                    Ok(h) => {
                        record(&mut results, i, Ok(started.elapsed()));
                        open_hops.push(h);
                    }
                    Err(e) => {
                        record(&mut results, i, Err(&e));
                        break;
                    }
                }
            }
        }
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a hop says of the next one is read back as its kind of failure.
    #[test]
    fn an_unreachable_hop_is_named_so() {
        assert_eq!(ssh_reason("bastion couldn’t reach db:5432: refused by the server"), "Not reachable");
        assert_eq!(ssh_reason("bastion couldn’t reach db:5432 within 15 s."), "No answer");
    }

    /// A tiny SSH server: password `pw` for anyone, and direct-tcpip forwards.
    #[derive(Clone)]
    struct TestServer;

    impl russh::server::Handler for TestServer {
        type Error = russh::Error;

        async fn auth_password(&mut self, _user: &str, password: &str) -> Result<russh::server::Auth, Self::Error> {
            Ok(if password == "pw" { russh::server::Auth::Accept } else { russh::server::Auth::reject() })
        }

        async fn channel_open_direct_tcpip(
            &mut self,
            channel: russh::Channel<russh::server::Msg>,
            host: &str,
            port: u32,
            _originator: &str,
            _originator_port: u32,
            reply: russh::server::ChannelOpenHandle,
            _session: &mut russh::server::Session,
        ) -> Result<(), Self::Error> {
            match tokio::net::TcpStream::connect((host, port as u16)).await {
                Ok(mut tcp) => {
                    reply.accept().await;
                    tokio::spawn(async move {
                        let mut stream = channel.into_stream();
                        let _ = tokio::io::copy_bidirectional(&mut tcp, &mut stream).await;
                    });
                }
                Err(_) => reply.reject(russh::ChannelOpenFailure::ConnectFailed).await,
            }
            Ok(())
        }
    }

    /// Starts an SSH server on a free local port.
    async fn ssh_server() -> u16 {
        let config = Arc::new(russh::server::Config {
            keys: vec![russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519).unwrap()],
            auth_rejection_time: Duration::from_millis(10),
            auth_rejection_time_initial: Some(Duration::ZERO),
            ..Default::default()
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let config = config.clone();
                tokio::spawn(async move {
                    if let Ok(session) = russh::server::run_stream(config, socket, TestServer).await {
                        let _ = session.await;
                    }
                });
            }
        });
        port
    }

    /// An echo server standing in for the database.
    async fn echo_server() -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let (mut r, mut w) = s.split();
                    let _ = tokio::io::copy(&mut r, &mut w).await;
                });
            }
        });
        port
    }

    fn hop(port: u16, password: &str) -> SshHop {
        SshHop { host: "127.0.0.1".into(), port, user: "me".into(), auth: SshAuth::Password, secret: password.into() }
    }

    #[test]
    fn tunnels_through_a_jump_host() {
        crate::runtime().block_on(async {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let (jump, bastion, db) = (ssh_server().await, ssh_server().await, echo_server().await);
            let mut ssh = SshTunnel::new("127.0.0.1", "me");
            ssh.port = bastion;
            ssh.auth = SshAuth::Password;
            ssh.secret = "pw".into();
            ssh.jumps.push(hop(jump, "pw"));

            let mut seen = Vec::new();
            let tunnel = open(&ssh, ("127.0.0.1", db), |i, label, r| seen.push((i, label.to_string(), r.is_ok()))).await.expect("tunnel");
            assert_eq!(seen.iter().map(|s| (s.0, s.2)).collect::<Vec<_>>(), [(0, true), (1, true), (2, true)]);
            assert_eq!(seen[2].1, format!("127.0.0.1:{db}"));
            assert!(tunnel.is_alive());
            let mut c = tokio::net::TcpStream::connect(tunnel.local).await.unwrap();
            c.write_all(b"SELECT 1").await.unwrap();
            let mut buf = [0u8; 8];
            tokio::time::timeout(Duration::from_secs(5), c.read_exact(&mut buf)).await.unwrap().unwrap();
            assert_eq!(&buf, b"SELECT 1");

            let results = test_tunnel_to(&ssh, "127.0.0.1", db).await;
            assert!(results.iter().all(|r| r.ok && r.ms.is_some()), "{results:?}");
            assert_eq!(test_tunnel(&ssh).await.len(), 2);

            // A wrong password on the second hop: that hop fails, the first is fine.
            ssh.secret = "nope".into();
            let results = test_tunnel_to(&ssh, "127.0.0.1", db).await;
            assert!(results[0].ok && !results[1].ok, "{results:?}");
            assert!(results[1].error.as_deref().unwrap().contains("refused the password"), "{results:?}");
            assert!(!format!("{results:?}").contains("nope"));
            // The bastion cannot reach the database port.
            ssh.secret = "pw".into();
            let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
            let err = open(&ssh, ("127.0.0.1", closed), |_, _, _| {}).await.err().expect("forward fails");
            assert_eq!(err.0, 2);
        });
    }

    /// What the steps of a connect say of a hop that refuses.
    #[test]
    fn a_refused_hop_is_said_by_its_reason() {
        let (seen, short, message) = crate::runtime().block_on(async {
            let (jump, bastion) = (ssh_server().await, ssh_server().await);
            let mut p = crate::ConnectionProfile::new(crate::Engine::Postgres);
            let mut ssh = SshTunnel::new("127.0.0.1", "me");
            ssh.port = bastion;
            ssh.auth = SshAuth::Password;
            ssh.secret = "nope".into();
            ssh.jumps.push(hop(jump, "pw"));
            p.ssh = Some(ssh);
            let seen = Arc::new(Mutex::new(Vec::new()));
            let sink = seen.clone();
            let error = crate::Connection::connect_staged(p, crate::ActivityLog::default(), move |s, st| sink.lock().push((s, st)))
                .await
                .err()
                .expect("the second hop refuses");
            let seen = seen.lock().clone();
            (seen, error.short(), error.message)
        });
        assert_eq!(short, "Password refused");
        assert!(!message.contains("nope"));
        let failed = seen.iter().find_map(|(s, st)| match st {
            crate::StageState::Failed { detail, .. } => Some((s.label(crate::Engine::Postgres), detail.clone())),
            _ => None,
        });
        let (label, detail) = failed.expect("a failed step");
        assert!(label.starts_with("SSH me@127.0.0.1:") && detail == "Password refused", "{label} {detail}");
    }

    #[test]
    fn refused_port_is_reported_per_hop() {
        // Bind and drop a listener to get a port nothing listens on.
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut ssh = SshTunnel::new("127.0.0.1", "me");
        ssh.port = port;
        ssh.jumps.push(SshHop { host: "127.0.0.1".into(), port, user: "j".into(), auth: SshAuth::Agent, secret: String::new() });
        let r = crate::runtime().block_on(test_tunnel_to(&ssh, "db.internal", 5432));
        assert_eq!(r.len(), 3);
        assert_eq!(r[0].label, format!("j@127.0.0.1:{port}"));
        assert!(!r[0].ok && r[0].error.as_deref().unwrap().contains("Nothing answers"), "{r:?}");
        assert!(r[1].error.is_none() && r[2].error.is_none() && !r[2].ok, "later hops not tried: {r:?}");
        assert_eq!(r[2].label, "db.internal:5432");
    }
}
