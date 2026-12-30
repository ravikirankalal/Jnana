//! Staged connect: `Reach → Tunnel (per hop) → TLS → Sign in → Open`, each
//! stage reported with its timing, and failures classified into a
//! [`ConnectError`] with plain-language copy and a suggested fix.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use tokio::net::TcpStream;

use super::{ConnectionProfile, Engine, OracleConnectBy, ServerInfo, SshTunnel, TlsMode, tls::CertInfo};

/// Limit for reaching the host (TCP connect).
pub const REACH_TIMEOUT: Duration = Duration::from_secs(5);
/// Limit for signing in and opening the database.
pub const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(30);
/// Limit for the TLS step.
pub(crate) const TLS_TIMEOUT: Duration = Duration::from_secs(15);
/// A name lookup that took this long is said beside the Reach step.
const SLOW_LOOKUP: Duration = Duration::from_secs(1);

/// Where a backend connects: the database's own host and port (kept for
/// TLS), and the local end of an SSH tunnel to dial instead, if any.
#[derive(Debug, Clone)]
pub(crate) struct Endpoint {
    pub host: String,
    pub port: u16,
    pub dial: Option<SocketAddr>,
    /// With a tunnel: its way to the other addresses an Oracle listener may
    /// send a connection on to.
    pub onward: Option<crate::ssh::Onward>,
}

impl Endpoint {
    pub(crate) fn direct(p: &ConnectionProfile) -> Self {
        Self { host: p.host.clone(), port: p.port, dial: None, onward: None }
    }

    fn dial_addr(&self) -> String {
        match self.dial {
            Some(d) => d.to_string(),
            None => host_port(&self.host, self.port),
        }
    }
}

const SOCKET_TITLE: &str = "Jnana can’t use a socket yet.";

/// Whether the host field holds a Unix socket's path (`/var/run/postgresql`).
pub(crate) fn is_socket_path(host: &str) -> bool {
    host.trim_start().starts_with('/')
}

/// What a connection with a socket for its host is told.
pub(crate) fn socket_words(port: u16) -> String {
    format!("{SOCKET_TITLE} Try localhost:{port}.")
}

pub(crate) fn host_port(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') { format!("[{host}]:{port}") } else { format!("{host}:{port}") }
}

/// A host field that also carries a port ("10.0.0.5:1521", "db.internal:5433",
/// "[::1]:5432"), split into the host and that port. `None` when the field is
/// a plain host or an unbracketed IPv6 address ("::1", "fe80::1"), whose
/// colons are not a port. DBeaver keeps whatever was typed in its Host box, and
/// a port typed there made the profile dial "[10.0.0.5:1521]:1521".
pub fn split_port_from_host(host: &str) -> Option<(String, u16)> {
    let host = host.trim();
    if let Some(rest) = host.strip_prefix('[') {
        let (addr, tail) = rest.split_once(']')?;
        let port = tail.strip_prefix(':')?.parse().ok()?;
        return Some((addr.to_string(), port));
    }
    let (name, port) = host.split_once(':')?;
    // A second colon means IPv6, never host:port.
    if name.is_empty() || port.contains(':') {
        return None;
    }
    Some((name.to_string(), port.parse().ok()?))
}

/// One step of the connect checklist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stage {
    /// TCP to the first host: the database, or the first SSH hop.
    Reach { host: String, port: u16 },
    /// SSH hop `hop` (0-based; jumps first, then the tunnel host), and last
    /// (`forward`) the forward from the tunnel host to the database.
    Tunnel { hop: usize, label: String, forward: bool },
    /// The `ProxyCommand` that opens the way to the first SSH hop, named
    /// ("cloudflared"): a step of its own before it.
    Program { name: String },
    Tls,
    SignIn { user: String },
    /// Select the database (or service). `target` is empty for "no database".
    Open { target: String },
}

impl Stage {
    /// The checklist label: "Reach db.prod.internal:5432", "SSH jump.corp:22",
    /// "TLS", "Sign in as jnana", "Open shop" (MySQL: "Select shop").
    pub fn label(&self, engine: Engine) -> String {
        match self {
            Stage::Reach { host, port } => format!("Reach {}", host_port(host, *port)),
            Stage::Tunnel { label, forward: true, .. } => format!("Tunnel to {label}"),
            Stage::Tunnel { label, .. } => format!("SSH {label}"),
            Stage::Program { name } => format!("Run {name}"),
            Stage::Tls => "TLS".into(),
            Stage::SignIn { user } => format!("Sign in as {user}"),
            Stage::Open { target } if target.is_empty() => "Open the server".into(),
            Stage::Open { target } if engine.selects_database() => format!("Select {target}"),
            Stage::Open { target } => format!("Open {target}"),
        }
    }

    /// The tunnel's steps to `host:port`: every SSH host, then the forward.
    pub fn tunnel_steps(ssh: &SshTunnel, host: &str, port: u16) -> Vec<Stage> {
        let mut steps: Vec<Stage> = super::ssh::step_labels(ssh)
            .into_iter()
            .enumerate()
            .map(|(hop, label)| Stage::Tunnel { hop, label, forward: false })
            .collect();
        steps.push(Stage::Tunnel { hop: steps.len(), label: host_port(host, port), forward: true });
        if let Some(name) = super::ssh::program_step(ssh) {
            steps.insert(0, Stage::Program { name });
        }
        steps
    }

    /// How long Jnana waits for this step before giving up on it (`None`: it
    /// has no limit of its own).
    pub fn limit(&self) -> Option<Duration> {
        match self {
            Stage::Reach { .. } => Some(REACH_TIMEOUT),
            Stage::Tunnel { .. } => Some(super::ssh::HOP_TIMEOUT),
            // A program may have the person sign in on a page first.
            Stage::Program { .. } => Some(super::ssh::PERSON_TIMEOUT),
            Stage::Tls => Some(TLS_TIMEOUT),
            Stage::SignIn { .. } => Some(SIGN_IN_TIMEOUT),
            Stage::Open { .. } => None,
        }
    }
}

/// A stage's progress, reported through `connect_staged`'s callback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StageState {
    Running,
    /// `detail`: "Verified", "Encrypted", "Not encrypted", "PostgreSQL 16.4"…
    /// `elapsed` is zero for a step that could not be timed by itself (the
    /// sign-in that happened in the same call as a failed open).
    Done { elapsed: Duration, detail: String },
    /// `detail` is short ("No answer", "Password refused"); the
    /// [`ConnectError`] has the rest.
    Failed { elapsed: Duration, detail: String },
    /// Under way, but waiting its turn behind other sign-ins; `said` says
    /// for what. [`StageState::Running`] again once it goes on.
    Queued { said: String },
    /// Not part of this connection: TLS is off.
    Off,
    /// Not reached after a failure.
    Skipped,
}

/// Why connecting failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectErrorKind {
    /// The host does not resolve or answer at all.
    Unreachable,
    /// The host answers, but nothing listens on the port. `suggest_port`:
    /// a port on the same host where this engine does answer.
    PortClosed { suggest_port: Option<u16> },
    /// The server only accepts encrypted connections, and TLS is off.
    TlsRequired,
    /// TLS is required, but the server does not offer it.
    TlsUnavailable,
    /// The server certificate failed the check.
    TlsVerify,
    AuthFailed,
    /// No such database, service or SID.
    UnknownDatabase,
    /// SSH hop `hop` failed (index as in [`Stage::Tunnel`]).
    TunnelFailed { hop: usize },
    /// A stage took too long.
    Timeout,
    /// The SSH tunnel needs a person ([`crate::ssh_waiting`]) and none was
    /// asked: nothing ran.
    WaitingForUser,
    /// A reconnect refused: a change is open on the session, and nobody said
    /// to give it up.
    ChangeOpen,
    Other,
}

/// The one-click fix the dialog offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fix {
    UsePort(u16),
    EnableTls,
    EditSsh,
}

/// A failed connect. `title` and `hint` are the plain-language copy;
/// `message` is what the server or library said, verbatim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectError {
    pub stage: Stage,
    pub kind: ConnectErrorKind,
    pub title: String,
    pub hint: String,
    pub message: String,
    pub fix: Option<Fix>,
    /// Whose words `message` (and a quoting row) carries, said where the
    /// error is made.
    pub by: Speaker,
}

/// Who speaks in an error's words. A row that quotes it names them by this,
/// never by what the words hold.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Speaker {
    /// Jnana's own sentence.
    Jnana,
    /// The SSH tunnel: its own words for what an SSH host did.
    Ssh,
    /// The database driver, the network or the operating system, where
    /// which of them can't be told.
    #[default]
    Driver,
    /// The database server answered and said no.
    Server,
}

impl Speaker {
    /// Who speaks in `e`: a connect's error says; anything else is the
    /// driver's.
    pub fn of(e: &anyhow::Error) -> Speaker {
        ConnectError::from_anyhow(e).map_or(Speaker::Driver, |c| c.by)
    }
}

impl std::fmt::Display for ConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Words that already begin with the title say it once.
        let said = self.title.trim_end_matches('.');
        if !said.is_empty() && self.message.starts_with(said) {
            return write!(f, "{}\n{}", self.message, self.hint);
        }
        write!(f, "{} {}", self.title, self.hint)?;
        // A closed connection's driver words are details, not news.
        if !self.message.is_empty() && !self.title.contains(&self.message) && self.title != crate::error::SERVER_CLOSED {
            write!(f, "\n{}", self.message)?;
        }
        Ok(())
    }
}

impl std::error::Error for ConnectError {}

impl ConnectError {
    pub(crate) fn new(stage: Stage, kind: ConnectErrorKind, title: impl Into<String>, hint: impl Into<String>, message: impl Into<String>) -> Self {
        let fix = match &kind {
            ConnectErrorKind::PortClosed { suggest_port: Some(p) } => Some(Fix::UsePort(*p)),
            ConnectErrorKind::TlsRequired => Some(Fix::EnableTls),
            ConnectErrorKind::TunnelFailed { .. } => Some(Fix::EditSsh),
            _ => None,
        };
        // A sign-in the server refused is its own words; a tunnel's are the
        // SSH layer's; what only Jnana can find out is Jnana's.
        let by = match &kind {
            ConnectErrorKind::AuthFailed => Speaker::Server,
            ConnectErrorKind::TunnelFailed { .. } => Speaker::Ssh,
            ConnectErrorKind::WaitingForUser | ConnectErrorKind::ChangeOpen => Speaker::Jnana,
            _ if matches!(stage, Stage::Tunnel { .. } | Stage::Program { .. }) => Speaker::Ssh,
            _ => Speaker::Driver,
        };
        Self { stage, kind, title: title.into(), hint: hint.into(), message: plain_os_error(&message.into()), fix, by }
    }

    /// The same error in `by`'s words, where its kind doesn't say.
    pub(crate) fn said_by(mut self, by: Speaker) -> Self {
        self.by = by;
        self
    }

    /// Whether the SSH tunnel failed (offer "Edit SSH…").
    pub fn is_tunnel(&self) -> bool {
        matches!(self.kind, ConnectErrorKind::TunnelFailed { .. }) || matches!(self.stage, Stage::Tunnel { .. })
    }

    /// The `ConnectError` inside an error from [`crate::Connection::open`] or
    /// [`crate::Connection::reconnect`] (they wrap it in `anyhow`).
    pub fn from_anyhow(e: &anyhow::Error) -> Option<&ConnectError> {
        e.downcast_ref::<ConnectError>()
    }

    /// The short failure note for the step.
    pub fn short(&self) -> &'static str {
        match self.kind {
            ConnectErrorKind::Unreachable if self.title.starts_with(NO_HOST) => "No such host",
            ConnectErrorKind::Unreachable => "No answer",
            ConnectErrorKind::PortClosed { .. } => "Nothing listening",
            ConnectErrorKind::TlsRequired => "Encryption required",
            ConnectErrorKind::TlsUnavailable => "Not offered",
            ConnectErrorKind::TlsVerify => "Certificate not trusted",
            ConnectErrorKind::AuthFailed if self.title.starts_with("The account ") => "Account locked",
            ConnectErrorKind::AuthFailed if self.title.starts_with("The password of ") => "Password expired",
            ConnectErrorKind::AuthFailed => "Password refused",
            ConnectErrorKind::UnknownDatabase => "Not found",
            ConnectErrorKind::TunnelFailed { .. } => super::ssh::ssh_reason(&self.message),
            ConnectErrorKind::Timeout => "Timed out",
            ConnectErrorKind::WaitingForUser => "Waits for you",
            ConnectErrorKind::ChangeOpen => "Change open",
            ConnectErrorKind::Other => "Failed",
        }
    }

    /// The error with the profile's secrets taken out of its words, should a
    /// server or a library have echoed one.
    pub fn without_secrets(mut self, p: &ConnectionProfile) -> Self {
        for words in [&mut self.title, &mut self.hint, &mut self.message] {
            *words = without_secrets(words, p);
        }
        self
    }

    /// "Copy details": the connection (no password), stage and messages.
    pub fn details(&self, p: &ConnectionProfile) -> String {
        let mut out = connection_report(p);
        let e = self.clone().without_secrets(p);
        out.push_str(&format!("Failed at: {}\n{}\n{}\n", e.stage.label(p.engine), e.title, e.hint));
        if !e.message.is_empty() {
            out.push_str(&format!("Server said: {}\n", e.message));
        }
        out
    }
}

/// The head of "Copy details": what was connected to, with no secret.
pub fn connection_report(p: &ConnectionProfile) -> String {
    let mut out = format!(
        "Jnana {}\nConnection: {} ({})\nTarget: {}\nUser: {}\nTLS: {}\n",
        env!("CARGO_PKG_VERSION"),
        p.display_name(),
        p.engine.label(),
        p.target(),
        p.user,
        p.tls_mode.label()
    );
    if let Some(ssh) = &p.ssh {
        out.push_str(&format!("SSH: {}\n", ssh.hops().iter().map(|h| h.label()).collect::<Vec<_>>().join(" → ")));
    }
    out
}

/// `message` without the operating system's error number: "Connection
/// refused (os error 111)" reads "Connection refused" (phase 11f).
pub(crate) fn plain_os_error(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut rest = message;
    while let Some(i) = rest.find(" (os error ") {
        let after = &rest[i + " (os error ".len()..];
        let digits = after.chars().take_while(|c| c.is_ascii_digit()).count();
        if digits > 0 && after[digits..].starts_with(')') {
            out.push_str(&rest[..i]);
            rest = &after[digits + 1..];
        } else {
            out.push_str(&rest[..i + 1]);
            rest = &rest[i + 1..];
        }
    }
    out.push_str(rest);
    out
}

/// `message` with the password and every SSH secret replaced by dots. A secret
/// of one or two characters is replaced only where it stands alone, so the
/// rest of the words survive.
pub fn without_secrets(message: &str, p: &ConnectionProfile) -> String {
    let mut secrets = vec![p.password.clone()];
    if let Some(ssh) = &p.ssh {
        secrets.extend(ssh.hops().into_iter().map(|h| h.secret));
    }
    // Longest first, so one secret inside another leaves no tail.
    secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
    let mut out = message.to_string();
    for secret in secrets.iter().filter(|s| !s.is_empty()) {
        out = if secret.chars().count() >= 3 { out.replace(secret.as_str(), "••••") } else { replace_alone(&out, secret) };
    }
    out
}

fn replace_alone(message: &str, secret: &str) -> String {
    let (mut out, mut done) = (String::with_capacity(message.len()), 0);
    for (at, found) in message.match_indices(secret) {
        let before = message[..at].chars().next_back();
        let after = message[at + found.len()..].chars().next();
        if !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric) {
            out.push_str(&message[done..at]);
            out.push_str("••••");
            done = at + found.len();
        }
    }
    out.push_str(&message[done..]);
    out
}

/// How the title of a name that doesn't resolve starts.
const NO_HOST: &str = "There is no host named";

/// What reaching the server established: shared by every lane and
/// session of a connection.
pub(crate) struct Transport {
    /// The profile with its TNS alias resolved.
    pub resolved: ConnectionProfile,
    pub endpoint: Endpoint,
    /// Kept open while the connection lives.
    pub tunnel: Option<super::ssh::Tunnel>,
    pub cert: Option<CertInfo>,
    /// Time to reach the host.
    pub reach: Duration,
}

/// Where a new session of a connection dials (a copy of the transport's
/// target, without the tunnel itself).
#[derive(Clone)]
pub(crate) struct Dial {
    pub resolved: ConnectionProfile,
    pub endpoint: Endpoint,
    pub reach: Duration,
    /// The tunnel what is opened here goes by.
    pub way: Option<super::ssh::TunnelWay>,
}

impl Transport {
    pub(crate) fn dial(&self) -> Dial {
        let way = self.tunnel.as_ref().map(|t| t.way());
        Dial { resolved: self.resolved.clone(), endpoint: self.endpoint.clone(), reach: self.reach, way }
    }

    /// Whether the transport still carries sessions (a direct connection
    /// always does; a tunnel while its SSH session lives).
    pub(crate) fn alive(&self) -> bool {
        self.tunnel.as_ref().is_none_or(|t| t.is_alive())
    }
}

/// Fills in host, port and service from the TNS alias, if the profile uses one.
pub(crate) fn resolve(p: &ConnectionProfile) -> Result<ConnectionProfile, ConnectError> {
    let mut r = p.clone();
    if !p.engine.uses_tns() {
        return Ok(r);
    }
    if let OracleConnectBy::Tns(alias) = &p.engine_settings.oracle.connect_by {
        let found = super::tns::find(alias, None).ok_or_else(|| {
            ConnectError::new(
                Stage::Reach { host: alias.clone(), port: 0 },
                ConnectErrorKind::Other,
                format!("“{alias}” is not in tnsnames.ora."),
                match super::tns::default_path() {
                    Some(path) => format!("Jnana read {}. Check the alias, or connect by host and service.", path.display()),
                    None => "Jnana found no tnsnames.ora ($TNS_ADMIN or ~/oracle/network/admin).".into(),
                },
                String::new(),
            )
            .said_by(Speaker::Jnana)
        })?;
        r.host = found.host;
        r.port = found.port;
        match (found.service, found.sid) {
            (Some(s), _) => {
                r.database = s;
                r.engine_settings.oracle.connect_by = OracleConnectBy::Service;
            }
            (None, Some(sid)) => {
                r.database = sid;
                r.engine_settings.oracle.connect_by = OracleConnectBy::Sid;
            }
            (None, None) => r.engine_settings.oracle.connect_by = OracleConnectBy::Service,
        }
        if found.tls && !r.tls_mode.requires_tls() {
            r.tls_mode = TlsMode::Require;
        }
    }
    Ok(r)
}

/// Other ports this engine is commonly found on.
fn alternate_ports(engine: Engine) -> &'static [u16] {
    engine.alternate_ports()
}

/// A port on `host` (other than `port`) where something answers, from the
/// engine's usual ones, tried at once with a short limit.
async fn suggest_port(host: &str, port: u16, engine: Engine) -> Option<u16> {
    let tries = alternate_ports(engine).iter().copied().filter(|p| *p != port).map(|p| {
        let addr = host_port(host, p);
        async move {
            matches!(tokio::time::timeout(Duration::from_millis(400), TcpStream::connect(addr)).await, Ok(Ok(_))).then_some(p)
        }
    });
    futures::future::join_all(tries).await.into_iter().flatten().next()
}

/// Looks `addr` up and connects to it; the time the lookup alone took.
async fn look_up_and_connect(addr: String) -> std::io::Result<(TcpStream, Duration)> {
    let started = Instant::now();
    let found: Vec<SocketAddr> = tokio::net::lookup_host(addr).await?.collect();
    let looked = started.elapsed();
    Ok((TcpStream::connect(&found[..]).await?, looked))
}

/// TCP to `host:port`, classified on failure; the name lookup's own time.
async fn reach(host: &str, port: u16, engine: Option<Engine>) -> Result<(TcpStream, Duration), (ConnectErrorKind, String, String, String)> {
    let addr = host_port(host, port);
    let shown = addr.clone();
    match tokio::time::timeout(REACH_TIMEOUT, look_up_and_connect(addr)).await {
        Ok(Ok((s, looked))) => {
            let _ = s.set_nodelay(true);
            Ok((s, looked))
        }
        Err(_) => Err((
            ConnectErrorKind::Unreachable,
            format!("Can’t reach {shown}."),
            "Are you on the VPN, and is the server running? Your details are kept.".into(),
            format!("No answer within {} s.", REACH_TIMEOUT.as_secs()),
        )),
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::ConnectionRefused => {
            let suggest = match engine {
                Some(engine) => suggest_port(host, port, engine).await,
                None => None,
            };
            let hint = match (engine, suggest) {
                (Some(engine), Some(p)) => format!("Is the server running? {} answers on port {p}.", engine.label()),
                (Some(engine), None) => {
                    format!("Is the server running? {} usually listens on {}.", engine.label(), engine.default_port())
                }
                (None, _) => "Is the server running?".into(),
            };
            Err((ConnectErrorKind::PortClosed { suggest_port: suggest }, format!("Nothing answers on {shown}."), hint, e.to_string()))
        }
        Ok(Err(e)) => {
            let msg = e.to_string();
            let unknown_host = msg.contains("lookup") || msg.contains("resolve") || msg.contains("Name or service") || msg.contains("nodename");
            let title = if unknown_host { format!("{NO_HOST} {host}.") } else { format!("Can’t reach {shown}.") };
            let hint = if unknown_host {
                "Check the spelling, or whether the name only resolves on the VPN.".to_string()
            } else {
                "Are you on the VPN, and is the server running? Your details are kept.".to_string()
            };
            Err((ConnectErrorKind::Unreachable, title, hint, msg))
        }
    }
}

/// What an engine's connect classification reads: the message and the
/// stage errors it builds (see `engine::<name>::classify_connect_error`).
pub(crate) struct Classify<'a> {
    pub p: &'a ConnectionProfile,
    pub msg: &'a str,
    lower: String,
}

impl<'a> Classify<'a> {
    pub(crate) fn new(p: &'a ConnectionProfile, msg: &'a str) -> Self {
        Self { p, msg, lower: msg.to_ascii_lowercase() }
    }

    pub(crate) fn has(&self, s: &str) -> bool {
        self.lower.contains(s)
    }

    /// Rejected at sign-in; `extra` replaces the default hint.
    pub(crate) fn auth(&self, extra: &str) -> ConnectError {
        let user = &self.p.user;
        ConnectError::new(
            Stage::SignIn { user: user.clone() },
            ConnectErrorKind::AuthFailed,
            format!("Rejected for user {user}."),
            if extra.is_empty() {
                format!("Check the password. If it’s right, the server may not let {user} sign in from this computer.")
            } else {
                extra.to_string()
            },
            self.msg,
        )
    }

}

/// What the title of a refusal for want of a free connection starts with.
pub(crate) const NO_FREE_CONNECTION: &str = "The server has no free connection for";

/// Classifies a driver error from signing in and opening the database.
pub(crate) fn classify(p: &ConnectionProfile, msg: &str) -> ConnectError {
    let lower = msg.to_ascii_lowercase();
    let sign_in = Stage::SignIn { user: p.user.clone() };
    let has = |s: &str| lower.contains(s);
    // TLS first: certificate problems surface inside other wording.
    if has("invalid peer certificate") || has("unknownissuer") || has("notvalidforname") || has("certificate verify") || has("bad certificate") {
        let hint = if has("notvalidforname") || has("not valid for name") {
            "It was issued for another host name. Use the name on the certificate, or verify the CA only."
        } else {
            "Choose the CA certificate in Advanced › TLS, or verify less strictly."
        };
        return ConnectError::new(Stage::Tls, ConnectErrorKind::TlsVerify, "The server’s certificate isn’t trusted.", hint, msg);
    }
    if has("no encryption") || has("insecure transport") || has("require_secure_transport") || has("error 3159") || has("ssl connection is required") || has("sslmode")  && has("require") {
        return ConnectError::new(
            Stage::Tls,
            ConnectErrorKind::TlsRequired,
            "The server only accepts encrypted connections.",
            "Turn on TLS and Jnana connects again.",
            msg,
        );
    }
    if has("server does not support tls") || has("server does not support ssl") || has("does not support ssl") || has("not support tls") {
        return ConnectError::new(
            Stage::Tls,
            ConnectErrorKind::TlsUnavailable,
            "The server doesn’t offer TLS.",
            "Set TLS to Preferred or Off, or turn on TLS on the server.",
            msg,
        );
    }
    // An Oracle listener that sent the connection on: the words name where.
    if msg.starts_with("The listener ") {
        let title = msg.split(". ").next().unwrap_or(msg).trim_end_matches('.');
        let hint = msg.split_once(". ").map_or("", |(_, rest)| rest);
        return ConnectError::new(Stage::Reach { host: p.host.clone(), port: p.port }, ConnectErrorKind::Unreachable, format!("{title}."), hint, msg);
    }
    let user = &p.user;
    let account =|title: String, hint: &str| ConnectError::new(sign_in.clone(), ConnectErrorKind::AuthFailed, title, hint, msg);
    if has("ora-28000") || has("error 3118") || has("account is locked") {
        return account(format!("The account {user} is locked."), "Ask the administrator to unlock it.");
    }
    if has("ora-28001") || has("error 1862") || has("error 1820") || has("password has expired") {
        return account(format!("The password of {user} has expired."), "Change it, then connect again.");
    }
    if [
        "53300", "too many clients", "too many connections", "remaining connection slots", "error 1040", "error 1203",
        "max_user_connections", "ora-00018", "ora-00020", "ora-02391", "ora-12516", "ora-12519", "ora-12520",
    ]
    .iter()
    .any(|sign| has(sign))
    {
        return ConnectError::new(
            sign_in,
            ConnectErrorKind::Other,
            format!("{NO_FREE_CONNECTION} {user}."),
            "Close other programs’ connections, or raise its limit; then Try again.",
            msg,
        );
    }
    if let Some(e) = crate::engine::classify_connect_error(p, msg) {
        return e;
    }
    if crate::error::is_closed_connection(msg) {
        return ConnectError::new(sign_in, ConnectErrorKind::Other, crate::error::SERVER_CLOSED, "Try again.", msg);
    }
    if has("timed out") || has("timeout") {
        return ConnectError::new(
            sign_in,
            ConnectErrorKind::Timeout,
            "The server didn’t finish signing in.",
            "It may be overloaded, or a firewall drops the connection after it opens.",
            msg,
        );
    }
    ConnectError::new(sign_in, ConnectErrorKind::Other, "Couldn’t connect.", "The server’s message is below.", msg)
}

/// Whether a tunnel's failure says its first host was never reached.
fn never_reached(why: &str) -> bool {
    matches!(super::ssh::ssh_reason(why), "No answer" | "Nothing listening" | "No such host" | "Not reachable")
}

/// Whether a tunnel's failure is its program's own: it didn't open the way,
/// or it waits to be allowed.
fn of_program(why: &str) -> bool {
    why.contains("The program ") || why.contains("which only the user can allow")
}

/// Runs the Reach, Tunnel and TLS stages. A failure reports the later
/// stages (Sign in, Open) as skipped. `progress` sees each stage start and end.
/// No secret is left in the error.
pub(crate) async fn establish_transport(
    profile: &ConnectionProfile,
    progress: &(dyn Fn(Stage, StageState) + Send + Sync),
) -> Result<Transport, ConnectError> {
    transport(profile, progress).await.map_err(|e| e.without_secrets(profile))
}

async fn transport(
    profile: &ConnectionProfile,
    progress: &(dyn Fn(Stage, StageState) + Send + Sync),
) -> Result<Transport, ConnectError> {
    let p = resolve(profile)?;
    let open_stage = Stage::Open { target: p.database.clone() };
    let sign_in_stage = Stage::SignIn { user: p.user.clone() };
    let skip_rest = |from_tls: bool| {
        if from_tls {
            progress(Stage::Tls, StageState::Skipped);
        }
        progress(sign_in_stage.clone(), StageState::Skipped);
        progress(open_stage.clone(), StageState::Skipped);
    };
    let fail = |stage: Stage, started: Instant, e: &ConnectError| {
        progress(stage, StageState::Failed { elapsed: started.elapsed(), detail: e.short().into() });
    };

    // Reach (and Tunnel). A direct connection's socket is reused by the TLS step.
    let mut tunnel = None;
    let mut reached: Option<TcpStream> = None;
    let reach_elapsed;
    let endpoint;
    match &p.ssh {
        None => {
            let stage = Stage::Reach { host: p.host.clone(), port: p.port };
            progress(stage.clone(), StageState::Running);
            let t = Instant::now();
            // A socket's path is not a host name: never dialled.
            if is_socket_path(&p.host) {
                let words = socket_words(p.port);
                let e = ConnectError::new(stage.clone(), ConnectErrorKind::Other, SOCKET_TITLE, format!("Try localhost:{}.", p.port), words).said_by(Speaker::Jnana);
                fail(stage, t, &e);
                skip_rest(true);
                return Err(e);
            }
            match reach(&p.host, p.port, Some(p.engine)).await {
                Ok((s, looked)) => {
                    reach_elapsed = t.elapsed();
                    reached = Some(s);
                    progress(stage, StageState::Done { elapsed: reach_elapsed, detail: looked_up(looked) });
                }
                Err((kind, title, hint, msg)) => {
                    let e = ConnectError::new(stage.clone(), kind, title, hint, msg);
                    fail(stage, t, &e);
                    skip_rest(true);
                    return Err(e);
                }
            }
            endpoint = Endpoint::direct(&p);
        }
        Some(ssh) => {
            let hops = ssh.hops();
            let first = &hops[0];
            // The step is named as the profile says it; what is dialled is
            // where the SSH config leads.
            let stage = Stage::Reach { host: first.host.clone(), port: first.port };
            progress(stage.clone(), StageState::Running);
            let t = Instant::now();
            let steps = Stage::tunnel_steps(ssh, &p.host, p.port);
            let way = super::ssh::way_in(ssh);
            // The Reach step ends once, when the first host has taken the
            // tunnel's own connection: nothing is opened beside it just to
            // look, since a server counts every connection that hasn't signed
            // in (sshd's MaxStartups).
            let reached: Arc<super::ssh::Reached> = Arc::default();
            let shown = AtomicBool::new(false);
            let took = std::sync::Mutex::new(Duration::ZERO);
            // The step under way.
            let at = AtomicUsize::new(0);
            let arrive = |state: StageState| {
                if !shown.swap(true, Ordering::SeqCst) {
                    *took.lock().unwrap() = t.elapsed();
                    progress(stage.clone(), state);
                    if let Some(first) = steps.first() {
                        progress(first.clone(), StageState::Running);
                    }
                }
            };
            let done = || arrive(StageState::Done { elapsed: t.elapsed(), detail: String::new() });
            // A ProxyCommand opens the way: its own step says what happens.
            if way.is_some_and(|w| w.proxied) {
                arrive(StageState::Skipped);
            }
            let last_ok = std::sync::Mutex::new(Instant::now());
            // A program that opens the way is a step before the hop it leads to.
            let extra = usize::from(matches!(steps.first(), Some(Stage::Program { .. })));
            let at_step = |hop: usize, why: &str| if extra == 1 && hop == 0 && of_program(why) { 0 } else { hop + extra };
            let tunnelled = super::ssh::open(ssh, (&p.host, p.port), reached.clone(), |i, _, r| {
                if reached.yet() {
                    done();
                }
                match &r {
                    Ok(_) => done(),
                    // Not reached: the Reach step's failure, told below.
                    Err(why) if !shown.load(Ordering::SeqCst) && i == 0 && never_reached(why) => return,
                    Err(_) => arrive(StageState::Skipped),
                }
                let mut since = last_ok.lock().unwrap();
                match r {
                    Ok((d, detail)) => {
                        if extra == 1 && i == 0 {
                            progress(steps[0].clone(), StageState::Done { elapsed: d, detail: String::new() });
                        }
                        if let Some(stage) = steps.get(i + extra) {
                            progress(stage.clone(), StageState::Done { elapsed: d, detail });
                        }
                        at.store(i + extra + 1, Ordering::SeqCst);
                        if let Some(next) = steps.get(i + extra + 1) {
                            progress(next.clone(), StageState::Running);
                        }
                    }
                    Err(why) => {
                        if let Some(stage) = steps.get(at_step(i, why)) {
                            let failed = StageState::Failed { elapsed: since.elapsed(), detail: super::ssh::ssh_reason(why).into() };
                            progress(stage.clone(), failed);
                        }
                    }
                }
                *since = Instant::now();
            });
            // What the tunnel asks is asked of this connection.
            let opening = super::ssh::ask::for_profile(p.id, p.display_name().to_string(), tunnelled);
            tokio::pin!(opening);
            let mut queued = reached.queued.subscribe();
            let mut awaiting_reach = true;
            let opened = loop {
                tokio::select! {
                    biased;
                    opened = &mut opening => break opened,
                    () = reached.wait(), if awaiting_reach => {
                        awaiting_reach = false;
                        done();
                    }
                    // The step under way says that it queues for its turn.
                    _ = queued.changed() => {
                        let said = queued.borrow_and_update().clone();
                        let under_way = if shown.load(Ordering::SeqCst) { steps.get(at.load(Ordering::SeqCst)) } else { Some(&stage) };
                        if let Some(step) = under_way {
                            progress(step.clone(), said.map_or(StageState::Running, |said| StageState::Queued { said }));
                        }
                    }
                }
            };
            reach_elapsed = *took.lock().unwrap();
            if let Err((hop, msg)) = &opened
                && !shown.load(Ordering::SeqCst)
            {
                let host = hops.get(*hop).map_or_else(|| ssh.host.clone(), |h| h.host.clone());
                let (title, hint) = super::ssh::tunnel_trouble(msg, &host, None);
                let e = ConnectError::new(stage.clone(), ConnectErrorKind::TunnelFailed { hop: 0 }, title, hint, msg.clone());
                fail(stage.clone(), t, &e);
                for step in &steps {
                    progress(step.clone(), StageState::Skipped);
                }
                skip_rest(true);
                return Err(e);
            }
            match opened {
                Ok(t) => {
                    endpoint = Endpoint { host: p.host.clone(), port: p.port, dial: Some(t.local), onward: t.onward() };
                    tunnel = Some(t);
                }
                Err((hop, msg)) => {
                    let host = hops.get(hop).map_or_else(|| ssh.host.clone(), |h| h.host.clone());
                    let database = (hop == hops.len()).then(|| host_port(&p.host, p.port));
                    let at = at_step(hop, &msg);
                    for step in steps.iter().skip(at + 1) {
                        progress(step.clone(), StageState::Skipped);
                    }
                    skip_rest(true);
                    let failed = steps.get(at).cloned().unwrap_or(Stage::Tls);
                    // Not a failure of the tunnel: it waits for a person.
                    if super::ssh::ssh_reason(&msg) == "Waits for you" {
                        let waits = super::ssh::ssh_waiting().into_iter().find(|w| w.profile == p.id);
                        // With no question on the desk, the tunnel's own words,
                        // less what the hint says of them.
                        let own = || msg.trim_end_matches(" Nothing ran. Connect again once they have answered.").to_string();
                        let what = waits.map_or_else(own, |w| format!("{}.", w.words()));
                        // Words that say where the answer is given aren't
                        // followed by the same again.
                        let hint = if what.contains("in Jnana") { "Nothing ran." } else { "It waits for an answer in Jnana. Nothing ran." };
                        // One sentence, true for whoever reads it: the person
                        // in the window, or an agent told why it didn't open.
                        return Err(ConnectError::new(
                            failed,
                            ConnectErrorKind::WaitingForUser,
                            what,
                            hint,
                            "",
                        ));
                    }
                    let (title, hint) = super::ssh::tunnel_trouble(&msg, &host, database.as_deref());
                    return Err(ConnectError::new(
                        failed,
                        ConnectErrorKind::TunnelFailed { hop },
                        title,
                        hint,
                        msg,
                    ));
                }
            }
        }
    }

    // TLS.
    let tls_off = p.tls_mode == TlsMode::Off || (p.engine.uses_tns() && !p.tls_mode.requires_tls() && p.engine_settings.oracle.wallet.is_none());
    let mut cert = None;
    if tls_off {
        drop(reached.take());
        progress(Stage::Tls, StageState::Off);
    } else {
        progress(Stage::Tls, StageState::Running);
        let t = Instant::now();
        let reused = reached.take();
        let probe = async {
            let stream = match reused {
                Some(s) => s,
                None => TcpStream::connect(endpoint.dial_addr()).await.map_err(|e| e.to_string())?,
            };
            super::tls::probe(stream, &p, &endpoint.host).await
        };
        let outcome = match tokio::time::timeout(TLS_TIMEOUT, probe).await {
            Ok(r) => r,
            Err(_) => Err(format!("The TLS step did not finish within {} s.", TLS_TIMEOUT.as_secs())),
        };
        let e = match outcome {
            Ok(super::tls::Probe::Secured(c)) => {
                let detail = if p.tls_mode.verifies() { "Verified" } else { "Encrypted" };
                progress(Stage::Tls, StageState::Done { elapsed: t.elapsed(), detail: detail.into() });
                cert = Some(c);
                None
            }
            Ok(super::tls::Probe::NotOffered) if !p.tls_mode.requires_tls() => {
                progress(Stage::Tls, StageState::Done { elapsed: t.elapsed(), detail: "Not encrypted".into() });
                None
            }
            Ok(super::tls::Probe::NotOffered) => Some(ConnectError::new(
                Stage::Tls,
                ConnectErrorKind::TlsUnavailable,
                "The server doesn’t offer TLS.",
                "Set TLS to Preferred or Off, or turn on TLS on the server.",
                "",
            )),
            Ok(super::tls::Probe::VerifyFailed(msg, c)) => {
                cert = c;
                let mut e = classify(&p, &format!("invalid peer certificate: {msg}"));
                e.message = msg;
                Some(e)
            }
            // The probe could not decide (an old server, a proxy): let the driver try.
            Err(msg) => {
                log::debug!(target: "jnana::db", "TLS probe inconclusive: {msg}");
                progress(Stage::Tls, StageState::Done { elapsed: t.elapsed(), detail: String::new() });
                None
            }
        };
        if let Some(e) = e {
            fail(Stage::Tls, t, &e);
            skip_rest(false);
            return Err(e);
        }
    }

    Ok(Transport { resolved: p, endpoint, tunnel, cert, reach: reach_elapsed })
}

/// Opens one user session on `t`: the Sign in and Open stages (sign in,
/// select the database, run the session setup and its checks), logged with
/// `label`. No secret is left in the error.
pub(crate) async fn open_session(
    t: &Dial,
    tracer: &super::Tracer,
    label: &str,
    progress: &(dyn Fn(Stage, StageState) + Send + Sync),
) -> Result<(super::SessionBackend, ServerInfo), ConnectError> {
    session(t, tracer, label, progress).await.map_err(|e| e.without_secrets(&t.resolved))
}

async fn session(
    t: &Dial,
    tracer: &super::Tracer,
    label: &str,
    progress: &(dyn Fn(Stage, StageState) + Send + Sync),
) -> Result<(super::SessionBackend, ServerInfo), ConnectError> {
    let started_all = Instant::now();
    let p = &t.resolved;
    let endpoint = &t.endpoint;
    let open_stage = Stage::Open { target: p.database.clone() };
    let sign_in_stage = Stage::SignIn { user: p.user.clone() };
    let fail = |stage: Stage, started: Instant, e: &ConnectError| {
        progress(stage, StageState::Failed { elapsed: started.elapsed(), detail: e.short().into() });
    };
    // Sign in and open.
    progress(sign_in_stage.clone(), StageState::Running);
    let t = Instant::now();
    let opened = super::ssh::ask::within(SIGN_IN_TIMEOUT, super::open_backend_at(p, endpoint, tracer, label)).await;
    let (backend, info) = match opened {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => {
            let e = classify(p, &format!("{e:#}"));
            match &e.stage {
                Stage::SignIn { .. } => {
                    fail(e.stage.clone(), t, &e);
                    progress(open_stage.clone(), StageState::Skipped);
                }
                Stage::Open { .. } => {
                    // One call signed in and opened: its time is Open's alone.
                    progress(sign_in_stage.clone(), StageState::Done { elapsed: Duration::ZERO, detail: String::new() });
                    fail(e.stage.clone(), t, &e);
                }
                other => {
                    fail(other.clone(), t, &e);
                    progress(sign_in_stage.clone(), StageState::Skipped);
                    progress(open_stage.clone(), StageState::Skipped);
                }
            }
            return Err(e);
        }
        Err(_) => {
            let e = ConnectError::new(
                sign_in_stage.clone(),
                ConnectErrorKind::Timeout,
                "The server didn’t finish signing in.",
                format!("Nothing came back within {} s. It may be overloaded.", SIGN_IN_TIMEOUT.as_secs()),
                "",
            )
            .said_by(Speaker::Jnana);
            fail(sign_in_stage.clone(), t, &e);
            progress(open_stage.clone(), StageState::Skipped);
            return Err(e);
        }
    };
    progress(sign_in_stage, StageState::Done { elapsed: t.elapsed(), detail: String::new() });

    progress(open_stage.clone(), StageState::Running);
    let t = Instant::now();
    if let Err(setup) = super::as_own(super::OwnKind::RestoreSettings, super::run_setup(&backend, p, &info, tracer)).await {
        let (kind, title) = if setup.timed_out {
            (ConnectErrorKind::Timeout, "The session setup didn’t finish.")
        } else {
            (ConnectErrorKind::Other, "The session setup failed.")
        };
        let e = ConnectError::new(open_stage.clone(), kind, title, setup.hint, setup.message);
        fail(open_stage, t, &e);
        let _ = tokio::time::timeout(super::limits::CLOSE_ROLLBACK.get(), backend.close()).await;
        return Err(e);
    }
    progress(open_stage, StageState::Done { elapsed: t.elapsed(), detail: info.version.clone() });
    log::debug!(target: "jnana::db", "opened a session of {} in {:?}", p.display_name(), started_all.elapsed());
    Ok((backend, info))
}

/// What the Reach step says of the name lookup: nothing unless it was slow.
fn looked_up(took: Duration) -> String {
    if took < SLOW_LOOKUP { String::new() } else { format!("looking up the name took {}", super::fmt::duration(took)) }
}

/// A database the "pick database" step offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatabaseInfo {
    pub name: String,
    /// On disk, where the server says.
    pub size_bytes: Option<i64>,
    /// The one this connection opened.
    pub current: bool,
}

/// A schema of a database, for the "pick schema" step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaInfo {
    pub name: String,
    pub tables: u64,
    pub views: u64,
    /// The session's current schema.
    pub current: bool,
}

impl SchemaInfo {
    /// "5 tables", "1 view", "3 tables, 2 views", "empty".
    pub fn summary(&self) -> String {
        let n = |k: u64, one: &str, many: &str| format!("{k} {}", if k == 1 { one } else { many });
        match (self.tables, self.views) {
            (0, 0) => "empty".into(),
            (t, 0) => n(t, "table", "tables"),
            (0, v) => n(v, "view", "views"),
            (t, v) => format!("{}, {}", n(t, "table", "tables"), n(v, "view", "views")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pg() -> ConnectionProfile {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.user = "jnana".into();
        p.database = "shop".into();
        p.password = "hunter22".into();
        p
    }

    #[test]
    fn a_port_in_the_host_field_is_split_off() {
        let split = |h: &str| split_port_from_host(h);
        assert_eq!(split("10.13.225.3:1521"), Some(("10.13.225.3".into(), 1521)));
        assert_eq!(split(" db.internal:5433 "), Some(("db.internal".into(), 5433)));
        assert_eq!(split("[::1]:5432"), Some(("::1".into(), 5432)));
        for plain in ["10.13.225.3", "db.internal", "::1", "fe80::1", "[::1]", "host:", "host:port", ":5432", "h:99999"] {
            assert_eq!(split(plain), None, "{plain}");
        }
    }

    #[test]
    fn classifies_driver_errors() {
        let p = pg();
        let e = classify(&p, "FATAL 28P01: password authentication failed for user \"jnana\"");
        assert_eq!((e.kind.clone(), e.stage.clone()), (ConnectErrorKind::AuthFailed, Stage::SignIn { user: "jnana".into() }));
        assert_eq!(e.title, "Rejected for user jnana.");
        assert_eq!(e.short(), "Password refused");
        let e = classify(&p, "FATAL 3D000: database \"shopp\" does not exist");
        assert_eq!(e.kind, ConnectErrorKind::UnknownDatabase);
        assert!(matches!(e.stage, Stage::Open { .. }));
        let e = classify(&p, "FATAL 28000: no pg_hba.conf entry for host \"10.0.0.1\", user \"jnana\", database \"shop\", no encryption");
        assert_eq!((e.kind.clone(), e.fix), (ConnectErrorKind::TlsRequired, Some(Fix::EnableTls)));
        let e = classify(&p, "error communicating with database: invalid peer certificate: UnknownIssuer");
        assert_eq!((e.kind.clone(), e.stage.clone()), (ConnectErrorKind::TlsVerify, Stage::Tls));
        let mut m = pg();
        m.engine = Engine::MySql;
        assert_eq!(classify(&m, "ERROR 1045 (28000): Access denied for user 'jnana'@'x'").kind, ConnectErrorKind::AuthFailed);
        assert_eq!(classify(&m, "ERROR 1049 (42000): Unknown database 'x'").kind, ConnectErrorKind::UnknownDatabase);
        assert_eq!(
            classify(&m, "ERROR 1044 (42000): Access denied for user 'jnana'@'%' to database 'nope'").kind,
            ConnectErrorKind::UnknownDatabase
        );
        assert_eq!(
            classify(&m, "ERROR 3159 (HY000): Connections using insecure transport are prohibited while --require_secure_transport=ON.").kind,
            ConnectErrorKind::TlsRequired
        );
        let mut o = pg();
        o.engine = Engine::Oracle;
        o.database = "NOPE".into();
        assert_eq!(classify(&o, "ORA-01017: invalid credential or not authorized; logon denied").kind, ConnectErrorKind::AuthFailed);
        let e = classify(&o, "ORA-12514: the listener does not know the service \"NOPE\".");
        assert_eq!(e.kind, ConnectErrorKind::UnknownDatabase);
        assert!(e.title.contains("service “NOPE”"));
        assert_eq!(classify(&o, "something odd").kind, ConnectErrorKind::Other);
        // Survives the anyhow wrapping of Connection::open, stage and kind intact.
        let wrapped = anyhow::anyhow!(classify(&p, "FATAL 28P01: password authentication failed"));
        let back = ConnectError::from_anyhow(&wrapped).expect("downcast").clone();
        assert_eq!(back.kind, ConnectErrorKind::AuthFailed);
        assert!(!back.is_tunnel());
    }

    #[test]
    fn details_hide_the_password() {
        let p = pg();
        let e = classify(&p, "FATAL: password hunter22 rejected");
        let d = e.details(&p);
        assert!(!d.contains("hunter22") && d.contains("Failed at: Sign in as jnana"), "{d}");
        // A short password goes where it stands alone, not out of every word.
        let mut p = pg();
        p.password = "an".into();
        assert_eq!(without_secrets("an answer: 'an' was refused", &p), "•••• answer: '••••' was refused");
    }

    /// Runs a connect against this computer and keeps what each step reported.
    async fn staged(p: ConnectionProfile) -> (Vec<(Stage, StageState)>, ConnectError) {
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = seen.clone();
        let error = crate::Connection::connect_staged(p, crate::ActivityLog::default(), move |s, st| sink.lock().unwrap().push((s, st)))
            .await
            .err()
            .expect("nothing there answers as a server");
        let seen = seen.lock().unwrap().clone();
        (seen, error)
    }

    #[test]
    fn tls_off_is_said_apart_from_not_reached() {
        let (seen, _) = crate::runtime().block_on(async {
            // Answers, then hangs up: reached, and sign-in fails.
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let mut p = pg();
            p.host = "127.0.0.1".into();
            p.port = listener.local_addr().unwrap().port();
            p.tls_mode = TlsMode::Off;
            tokio::spawn(async move { while listener.accept().await.is_ok() {} });
            staged(p).await
        });
        assert!(seen.iter().any(|(s, st)| *s == Stage::Tls && *st == StageState::Off), "{seen:?}");
    }

    #[test]
    fn an_ssh_host_that_is_not_there_has_its_reason_and_the_rest_is_skipped() {
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut p = pg();
        let mut ssh = SshTunnel::new("127.0.0.1", "me");
        ssh.port = closed;
        p.ssh = Some(ssh);
        let steps = Stage::tunnel_steps(p.ssh.as_ref().unwrap(), "localhost", p.port);
        assert_eq!(steps[1].label(Engine::Postgres), "Tunnel to localhost:5432");
        let (seen, error) = crate::runtime().block_on(staged(p));
        assert_eq!(error.short(), "Nothing listening");
        for step in steps.iter().chain([&Stage::Tls]) {
            assert!(seen.iter().any(|(s, st)| s == step && *st == StageState::Skipped), "{step:?}: {seen:?}");
        }
    }

    #[test]
    fn a_connect_error_says_its_sentence_once() {
        let title = "The host key of bastion changed.";
        let message = "The host key of bastion changed: it shows SHA256:a.";
        let e = ConnectError::new(Stage::Tls, ConnectErrorKind::Other, title, "Make sure.", message);
        assert_eq!(e.to_string(), format!("{message}\nMake sure."));
        let waits = ConnectError::new(
            Stage::Tls,
            ConnectErrorKind::WaitingForUser,
            "bastion asks for a password.",
            "It waits for an answer in Jnana. Nothing ran.",
            "",
        );
        assert_eq!(waits.to_string(), "bastion asks for a password. It waits for an answer in Jnana. Nothing ran.");
    }

    #[test]
    fn labels() {
        assert_eq!(Stage::Reach { host: "db".into(), port: 5432 }.label(Engine::Postgres), "Reach db:5432");
        assert_eq!(Stage::Open { target: "shop".into() }.label(Engine::MySql), "Select shop");
        assert_eq!(Stage::Open { target: "FREEPDB1".into() }.label(Engine::Oracle), "Open FREEPDB1");
        assert_eq!(Stage::Reach { host: "::1".into(), port: 1 }.label(Engine::Oracle), "Reach [::1]:1");
        assert_eq!(SchemaInfo { name: "a".into(), tables: 5, views: 0, current: false }.summary(), "5 tables");
        assert_eq!(SchemaInfo { name: "a".into(), tables: 1, views: 1, current: false }.summary(), "1 table, 1 view");
    }

    #[test]
    fn closed_port_suggests_the_open_one() {
        crate::runtime().block_on(async {
            // Something listening on a port, and a closed one next to nothing.
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let open = listener.local_addr().unwrap().port();
            let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
            let err = reach("127.0.0.1", closed, None).await.unwrap_err();
            assert!(matches!(err.0, ConnectErrorKind::PortClosed { suggest_port: None }));
            assert!(err.1.contains(&format!("127.0.0.1:{closed}")));
            assert!(reach("127.0.0.1", open, None).await.is_ok());
        });
    }
}
