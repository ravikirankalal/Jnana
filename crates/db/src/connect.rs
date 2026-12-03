//! Staged connect: `Reach → Tunnel (per hop) → TLS → Sign in → Open`, each
//! stage reported with its timing, and failures classified into a
//! [`ConnectError`] with plain-language copy and a suggested fix.

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use tokio::net::TcpStream;

use super::{ConnectionProfile, Engine, OracleConnectBy, ServerInfo, TlsMode, tls::CertInfo};

/// Limit for reaching the host (TCP connect).
pub const REACH_TIMEOUT: Duration = Duration::from_secs(5);
/// Limit for signing in and opening the database.
pub const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(30);

/// Where a backend connects: the database's own host and port (kept for
/// TLS), and the local end of an SSH tunnel to dial instead, if any.
#[derive(Debug, Clone)]
pub(crate) struct Endpoint {
    pub host: String,
    pub port: u16,
    pub dial: Option<SocketAddr>,
}

impl Endpoint {
    pub(crate) fn direct(p: &ConnectionProfile) -> Self {
        Self { host: p.host.clone(), port: p.port, dial: None }
    }

    fn dial_addr(&self) -> String {
        match self.dial {
            Some(d) => d.to_string(),
            None => host_port(&self.host, self.port),
        }
    }
}

fn host_port(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') { format!("[{host}]:{port}") } else { format!("{host}:{port}") }
}

/// One step of the connect checklist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stage {
    /// TCP to the first host: the database, or the first SSH hop.
    Reach { host: String, port: u16 },
    /// SSH hop `hop` (0-based; jumps first, then the tunnel host), and last
    /// the forward from the tunnel host to the database.
    Tunnel { hop: usize, label: String },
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
            Stage::Tunnel { label, .. } => format!("SSH {label}"),
            Stage::Tls => "TLS".into(),
            Stage::SignIn { user } => format!("Sign in as {user}"),
            Stage::Open { target } if target.is_empty() => "Open the server".into(),
            Stage::Open { target } if engine == Engine::MySql => format!("Select {target}"),
            Stage::Open { target } => format!("Open {target}"),
        }
    }
}

/// A stage's progress, reported through `connect_staged`'s callback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StageState {
    Running,
    /// `detail`: "Verified", "Encrypted", "Not encrypted", "PostgreSQL 16.4"…
    Done { elapsed: Duration, detail: String },
    /// `detail` is short ("No answer", "Password rejected"); the
    /// [`ConnectError`] has the rest.
    Failed { elapsed: Duration, detail: String },
    /// Not needed (TLS off) or not reached after a failure.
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
}

impl std::fmt::Display for ConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.title, self.hint)?;
        if !self.message.is_empty() && !self.title.contains(&self.message) {
            write!(f, "\n{}", self.message)?;
        }
        Ok(())
    }
}

impl std::error::Error for ConnectError {}

impl ConnectError {
    fn new(stage: Stage, kind: ConnectErrorKind, title: impl Into<String>, hint: impl Into<String>, message: impl Into<String>) -> Self {
        let fix = match &kind {
            ConnectErrorKind::PortClosed { suggest_port: Some(p) } => Some(Fix::UsePort(*p)),
            ConnectErrorKind::TlsRequired => Some(Fix::EnableTls),
            ConnectErrorKind::TunnelFailed { .. } => Some(Fix::EditSsh),
            _ => None,
        };
        Self { stage, kind, title: title.into(), hint: hint.into(), message: message.into(), fix }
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

    /// The short failure note for the checklist row.
    pub fn short(&self) -> &'static str {
        match self.kind {
            ConnectErrorKind::Unreachable => "No answer",
            ConnectErrorKind::PortClosed { .. } => "Nothing listening",
            ConnectErrorKind::TlsRequired => "Encryption required",
            ConnectErrorKind::TlsUnavailable => "Not offered",
            ConnectErrorKind::TlsVerify => "Certificate not trusted",
            ConnectErrorKind::AuthFailed => "Password rejected",
            ConnectErrorKind::UnknownDatabase => "Not found",
            ConnectErrorKind::TunnelFailed { .. } => "Failed",
            ConnectErrorKind::Timeout => "Timed out",
            ConnectErrorKind::Other => "Failed",
        }
    }

    /// "Copy details": the connection (no password), stage and messages.
    pub fn details(&self, p: &ConnectionProfile) -> String {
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
        out.push_str(&format!("Failed at: {}\n{}\n{}\n", self.stage.label(p.engine), self.title, self.hint));
        if !self.message.is_empty() {
            out.push_str(&format!("Server said: {}\n", redact(&self.message, &p.password)));
        }
        out
    }
}

/// The message with the password removed, should a library echo it.
fn redact(message: &str, password: &str) -> String {
    if password.len() >= 3 { message.replace(password, "••••") } else { message.to_string() }
}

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
}

impl Transport {
    pub(crate) fn dial(&self) -> Dial {
        Dial { resolved: self.resolved.clone(), endpoint: self.endpoint.clone(), reach: self.reach }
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
    if p.engine != Engine::Oracle {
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
    match engine {
        Engine::Postgres => &[5432, 5433, 5434, 5435],
        Engine::MySql => &[3306, 3307, 3308, 33060],
        Engine::Oracle => &[1521, 1522, 1523, 2484],
    }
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

/// TCP to `host:port`, classified on failure.
async fn reach(host: &str, port: u16, engine: Option<Engine>) -> Result<TcpStream, (ConnectErrorKind, String, String, String)> {
    let addr = host_port(host, port);
    let shown = addr.clone();
    match tokio::time::timeout(REACH_TIMEOUT, TcpStream::connect(addr)).await {
        Ok(Ok(s)) => {
            let _ = s.set_nodelay(true);
            Ok(s)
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
            let title = if unknown_host { format!("There is no host named {host}.") } else { format!("Can’t reach {shown}.") };
            let hint = if unknown_host {
                "Check the spelling, or whether the name only resolves on the VPN.".to_string()
            } else {
                "Are you on the VPN, and is the server running? Your details are kept.".to_string()
            };
            Err((ConnectErrorKind::Unreachable, title, hint, msg))
        }
    }
}

/// Classifies a driver error from signing in and opening the database.
pub(crate) fn classify(p: &ConnectionProfile, msg: &str) -> ConnectError {
    let lower = msg.to_ascii_lowercase();
    let sign_in = Stage::SignIn { user: p.user.clone() };
    let open = Stage::Open { target: p.database.clone() };
    let has = |s: &str| lower.contains(s);
    let user = &p.user;
    let auth = |extra: &str| {
        ConnectError::new(
            sign_in.clone(),
            ConnectErrorKind::AuthFailed,
            format!("Rejected for user {user}."),
            if extra.is_empty() {
                format!("Check the password. If it’s right, the server may not let {user} sign in from this computer.")
            } else {
                extra.to_string()
            },
            msg,
        )
    };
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
    match p.engine {
        Engine::Postgres => {
            if has("28p01") || has("password authentication failed") || has("authentication failed") {
                return auth("");
            }
            if has("28000") {
                return auth(&format!("The server’s rules (pg_hba.conf) don’t let {user} sign in from here, or the role can’t log in."));
            }
            if has("3d000") || (has("database") && has("does not exist")) {
                return ConnectError::new(
                    open,
                    ConnectErrorKind::UnknownDatabase,
                    format!("There’s no database “{}” on this server.", p.database),
                    "Check the name, or leave it empty and pick one after connecting.",
                    msg,
                );
            }
        }
        Engine::MySql => {
            // 1044 (also what MySQL says for a database that does not exist
            // when the user has no global privileges) before 1045: both say
            // "Access denied for user".
            if has("error 1044") {
                return ConnectError::new(
                    open,
                    ConnectErrorKind::UnknownDatabase,
                    format!("“{}” doesn’t exist, or {user} may not use it.", p.database),
                    "Check the name, or leave it empty and pick one after connecting.",
                    msg,
                );
            }
            if has("error 1045") || has("access denied for user") {
                return auth("");
            }
            if has("error 1049") || has("unknown database") {
                return ConnectError::new(
                    open,
                    ConnectErrorKind::UnknownDatabase,
                    format!("There’s no database “{}” on this server.", p.database),
                    "Check the name, or leave it empty and pick one after connecting.",
                    msg,
                );
            }
            if has("error 1130") || has("is not allowed to connect") {
                return auth(&format!("The server doesn’t let {user} connect from this computer."));
            }
        }
        Engine::Oracle => {
            if has("ora-01017") || has("ora-01005") || has("ora-01004") {
                return auth("");
            }
            if has("ora-28000") {
                return auth(&format!("The account {user} is locked. Ask the administrator to unlock it."));
            }
            if has("ora-28001") {
                return auth(&format!("The password of {user} has expired. Change it, then connect again."));
            }
            if has("ora-12514") || has("ora-12505") {
                let what = if p.engine_settings.oracle.connect_by == OracleConnectBy::Sid { "SID" } else { "service" };
                return ConnectError::new(
                    open,
                    ConnectErrorKind::UnknownDatabase,
                    format!("The listener doesn’t know the {what} “{}”.", p.database),
                    if what == "SID" {
                        "Check the SID, or connect by service name."
                    } else {
                        "Check the service name (such as ORCLPDB1 or FREEPDB1). An older database may need a SID."
                    },
                    msg,
                );
            }
            if has("ora-12541") {
                return ConnectError::new(
                    Stage::Reach { host: p.host.clone(), port: p.port },
                    ConnectErrorKind::PortClosed { suggest_port: None },
                    format!("No Oracle listener on {}.", host_port(&p.host, p.port)),
                    "Is the database running? Oracle usually listens on 1521.",
                    msg,
                );
            }
        }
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

/// Runs the Reach, Tunnel and TLS stages. A failure reports the later
/// stages (Sign in, Open) as skipped. `progress` sees each stage start and end.
pub(crate) async fn establish_transport(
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
            match reach(&p.host, p.port, Some(p.engine)).await {
                Ok(s) => {
                    reach_elapsed = t.elapsed();
                    reached = Some(s);
                    progress(stage, StageState::Done { elapsed: reach_elapsed, detail: ms(reach_elapsed) });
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
            let stage = Stage::Reach { host: first.host.clone(), port: first.port };
            progress(stage.clone(), StageState::Running);
            let t = Instant::now();
            match reach(&first.host, first.port, None).await {
                Ok(s) => {
                    reach_elapsed = t.elapsed();
                    drop(s);
                    progress(stage, StageState::Done { elapsed: reach_elapsed, detail: ms(reach_elapsed) });
                }
                Err((kind, title, _, msg)) => {
                    let kind = match kind {
                        ConnectErrorKind::PortClosed { .. } | ConnectErrorKind::Unreachable => ConnectErrorKind::TunnelFailed { hop: 0 },
                        k => k,
                    };
                    let e = ConnectError::new(stage.clone(), kind, title, "Check the SSH host and port, and whether you’re on the VPN.", msg);
                    fail(stage, t, &e);
                    skip_rest(true);
                    return Err(e);
                }
            }
            let labels: Vec<String> = hops.iter().map(|h| h.label()).chain([host_port(&p.host, p.port)]).collect();
            if let Some(l) = labels.first() {
                progress(Stage::Tunnel { hop: 0, label: l.clone() }, StageState::Running);
            }
            let last_ok = std::sync::Mutex::new(Instant::now());
            let opened = super::ssh::open(ssh, (&p.host, p.port), |i, label, r| {
                let mut since = last_ok.lock().unwrap();
                let stage = Stage::Tunnel { hop: i, label: label.to_string() };
                match r {
                    Ok(d) => {
                        progress(stage, StageState::Done { elapsed: d, detail: ms(d) });
                        if let Some(next) = labels.get(i + 1) {
                            progress(Stage::Tunnel { hop: i + 1, label: next.clone() }, StageState::Running);
                        }
                    }
                    Err(_) => progress(stage, StageState::Failed { elapsed: since.elapsed(), detail: "Failed".into() }),
                }
                *since = Instant::now();
            })
            .await;
            match opened {
                Ok(t) => {
                    endpoint = Endpoint { host: p.host.clone(), port: p.port, dial: Some(t.local) };
                    tunnel = Some(t);
                }
                Err((hop, msg)) => {
                    let host = labels.get(hop).cloned().unwrap_or_default();
                    let host = host.rsplit_once('@').map(|(_, h)| h.to_string()).unwrap_or(host);
                    let host = host.rsplit_once(':').map(|(h, _)| h.to_string()).unwrap_or(host);
                    let is_forward = hop + 1 == labels.len();
                    let title = if is_forward {
                        format!("The tunnel can’t reach {}.", host_port(&p.host, p.port))
                    } else {
                        format!("The tunnel couldn’t reach {host}.")
                    };
                    let hint = if is_forward {
                        "The SSH host is fine; check the database host and port as the SSH host sees them."
                    } else {
                        "Check the SSH host and your key."
                    };
                    for (i, l) in labels.iter().enumerate().skip(hop + 1) {
                        progress(Stage::Tunnel { hop: i, label: l.clone() }, StageState::Skipped);
                    }
                    skip_rest(true);
                    return Err(ConnectError::new(
                        Stage::Tunnel { hop, label: labels.get(hop).cloned().unwrap_or_default() },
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
    let tls_off = p.tls_mode == TlsMode::Off || (p.engine == Engine::Oracle && !p.tls_mode.requires_tls() && p.engine_settings.oracle.wallet.is_none());
    let mut cert = None;
    if tls_off {
        drop(reached.take());
        progress(Stage::Tls, StageState::Skipped);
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
        let outcome = match tokio::time::timeout(Duration::from_secs(15), probe).await {
            Ok(r) => r,
            Err(_) => Err("The TLS step did not finish within 15 s.".into()),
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
/// `label`.
pub(crate) async fn open_session(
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
    let opened = tokio::time::timeout(SIGN_IN_TIMEOUT, super::open_backend_at(p, endpoint, tracer, label)).await;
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
                    progress(sign_in_stage.clone(), StageState::Done { elapsed: t.elapsed(), detail: String::new() });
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
            );
            fail(sign_in_stage.clone(), t, &e);
            progress(open_stage.clone(), StageState::Skipped);
            return Err(e);
        }
    };
    progress(sign_in_stage, StageState::Done { elapsed: t.elapsed(), detail: String::new() });

    progress(open_stage.clone(), StageState::Running);
    let t = Instant::now();
    if let Err(setup) = super::run_setup(&backend, p, &info, tracer).await {
        let e = ConnectError::new(
            open_stage.clone(),
            ConnectErrorKind::Other,
            "The session setup failed.",
            setup.hint,
            setup.message,
        );
        fail(open_stage, t, &e);
        backend.close().await;
        return Err(e);
    }
    progress(open_stage, StageState::Done { elapsed: t.elapsed(), detail: info.version.clone() });
    log::debug!(target: "jnana::db", "opened a session of {} in {:?}", p.display_name(), started_all.elapsed());
    Ok((backend, info))
}

fn ms(d: Duration) -> String {
    format!("{} ms", d.as_millis().max(1))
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
    fn classifies_driver_errors() {
        let p = pg();
        let e = classify(&p, "FATAL 28P01: password authentication failed for user \"jnana\"");
        assert_eq!((e.kind.clone(), e.stage.clone()), (ConnectErrorKind::AuthFailed, Stage::SignIn { user: "jnana".into() }));
        assert_eq!(e.title, "Rejected for user jnana.");
        assert_eq!(e.short(), "Password rejected");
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
