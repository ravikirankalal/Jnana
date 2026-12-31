//! Connection profiles: what is saved per connection in `connections.json`.
//!
//! Every field added after the first release is `#[serde(default)]`, so older
//! files keep loading. The one renamed field, the old `tls: bool`, is migrated
//! on load: `true` becomes [`TlsMode::Require`], `false` the engine's default
//! ([`TlsMode::Prefer`] for PostgreSQL and MySQL, [`TlsMode::Off`] for Oracle,
//! which is what those connections did before).

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::Engine;

/// Auto-rollback default for an open transaction (see [`ConnectionProfile::auto_rollback`]).
pub const DEFAULT_AUTO_ROLLBACK: Duration = Duration::from_secs(5 * 60);
/// Keep-alive ping default (see [`ConnectionProfile::keep_alive`]).
pub const DEFAULT_KEEP_ALIVE: Duration = Duration::from_secs(60);
/// Query connections a connection's pool may hold by default (see
/// [`ConnectionProfile::max_sessions`]).
pub const DEFAULT_MAX_SESSIONS: u8 = 4;
/// The values [`ConnectionProfile::max_sessions`] may take.
pub const MAX_SESSIONS_RANGE: std::ops::RangeInclusive<u8> = 1..=16;

/// `Debug` leaves the password out (see the impl below).
#[derive(Clone, Serialize, PartialEq)]
pub struct ConnectionProfile {
    pub id: uuid::Uuid,
    pub name: String,
    pub engine: Engine,
    pub host: String,
    pub port: u16,
    /// PostgreSQL / MySQL database; Oracle service name or SID (see
    /// [`OracleSettings::connect_by`]). For a TNS alias the alias is in
    /// `connect_by` and host, port and service come from `tnsnames.ora`.
    pub database: String,
    pub user: String,
    /// Empty in the file when the password lives in the keychain, and always
    /// empty for [`PasswordSource::AskEachTime`].
    pub password: String,
    /// What the database is for; production and staging are marked in the UI
    /// so a statement is never run on the wrong one by accident.
    pub environment: Option<Environment>,

    /// Connect through an SSH tunnel.
    pub ssh: Option<SshTunnel>,
    pub tls_mode: TlsMode,
    /// PEM file with the CA certificate(s) to verify the server with
    /// (VerifyCa / VerifyFull); none means the system's roots.
    pub ca_cert: Option<PathBuf>,
    /// PEM client certificate and key, for servers that want one.
    pub client_cert: Option<PathBuf>,
    pub client_key: Option<PathBuf>,

    /// Refuse statements that write, and open the session read-only where the
    /// engine supports it.
    pub read_only: bool,
    /// Runs with writes stay in a transaction until Commit or Roll back:
    /// an older setting, kept so saved files round-trip. It no longer
    /// changes anything: every connection confirms commits
    /// ([`ConnectionProfile::confirms_commits`]).
    pub confirm_commits: bool,
    /// Per-connection row limit; `None` uses the app preference.
    pub row_limit: Option<usize>,
    /// Per-statement time limit, applied on the server where the engine has one.
    #[serde(with = "opt_millis")]
    pub statement_timeout: Option<Duration>,
    /// An open transaction rolls back after this long without a statement;
    /// `None` never does.
    #[serde(with = "opt_millis")]
    pub auto_rollback: Option<Duration>,
    /// Ping interval while the connection is idle; `None` never pings.
    #[serde(with = "opt_millis")]
    pub keep_alive: Option<Duration>,

    pub password_source: PasswordSource,
    pub engine_settings: EngineSettings,
    /// Statements run after every connect and reconnect, in the engine's
    /// script syntax.
    pub session_sql: String,
    /// Tab colour.
    pub color: Option<TabColor>,
    /// Whether a lost session reconnects by itself on its next use, or
    /// waits for Reconnect. Manual by default for Production (decision D9).
    pub reconnect: ReconnectMode,
    /// The most query connections the connection's pool holds at a time
    /// (phase 5a: every connection, whatever its safety settings; the UI
    /// connection and the cancel connection are not counted). A change
    /// applies to an open connection at once. Within [`MAX_SESSIONS_RANGE`];
    /// the name stays `max_sessions` for saved files.
    pub max_sessions: u8,
    /// The Keep results switch of phase 7 (History kept this connection's
    /// read results). Nothing reads it since phase 23, when History stopped
    /// keeping results; it is still loaded and saved so a file read by an
    /// older build keeps the user's choice.
    pub keep_results: bool,
    /// Where Jnana found this connection on the computer (phase 11b); none
    /// for one the user made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<crate::found::Origin>,
    /// Where else a connection the user made was found (phase 15a); a
    /// found one keeps its places in `origin`. Absent in older files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub also_in: Option<crate::found::AlsoIn>,
    /// When Jnana last connected with it (phase 11d): saved connections are
    /// listed last used first. Set by [`ConnectionProfile::touch`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used: Option<std::time::SystemTime>,
    /// The group it is listed in (phase 11f): "Shop", "prod/finance" (a
    /// `/` nests); none at the top level.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// The schema a session opens in (phase 11f): first in PostgreSQL's
    /// `search_path`, Oracle's `CURRENT_SCHEMA`; MySQL ignores it (the
    /// database is the schema). See [`ConnectionProfile::opens_in`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opens_in: Option<String>,
    /// Which server of the MySQL family it is, once known (phase 11f,
    /// database marks): from the server version on connect, DBeaver's
    /// driver, or the port check's greeting. Only shown (the mark); it
    /// changes nothing about how Jnana connects.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_flavor: Option<Flavor>,
}

/// The server behind a MySQL-protocol connection: they speak alike, but the
/// user knows them apart (the sea lion, not the dolphin).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Flavor {
    MySql,
    MariaDb,
}

impl Flavor {
    /// The flavor a server version names: MariaDB says so in it
    /// (`10.11.6-MariaDB-1:10.11.6+maria~ubu2204`, or `5.5.5-10.6.12-MariaDB`
    /// through the MySQL handshake); any other version is MySQL. None for an
    /// empty version.
    pub fn from_server_version(version: &str) -> Option<Flavor> {
        let v = version.trim();
        if v.is_empty() {
            None
        } else if v.to_ascii_lowercase().contains("mariadb") {
            Some(Flavor::MariaDb)
        } else {
            Some(Flavor::MySql)
        }
    }
}

/// The mark a connection is shown with (phase 11f, database marks).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EngineMark {
    Postgres,
    MySql,
    MariaDb,
    Oracle,
}

/// What happens after the session of a connection is lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReconnectMode {
    /// Jnana opens a fresh session on the next use (the statement that
    /// found the loss is never re-run).
    #[default]
    Automatic,
    /// The connection stays lost until the user reconnects.
    Manual,
}

impl ReconnectMode {
    pub const ALL: [ReconnectMode; 2] = [ReconnectMode::Automatic, ReconnectMode::Manual];

    pub fn label(self) -> &'static str {
        match self {
            ReconnectMode::Automatic => "Automatic",
            ReconnectMode::Manual => "Manual",
        }
    }

    /// The default for a profile in `environment` (decision D9).
    pub fn default_for(environment: Option<Environment>) -> Self {
        if environment == Some(Environment::Production) { ReconnectMode::Manual } else { ReconnectMode::Automatic }
    }
}

/// The role of a database, chosen by the user per connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Environment {
    Production,
    Staging,
    Development,
    Local,
}

impl Environment {
    pub const ALL: [Environment; 4] =
        [Environment::Production, Environment::Staging, Environment::Development, Environment::Local];

    pub fn label(self) -> &'static str {
        match self {
            Environment::Production => "Production",
            Environment::Staging => "Staging",
            Environment::Development => "Development",
            Environment::Local => "Local",
        }
    }

    /// Production and staging carry a visible marker; the others stay quiet.
    pub fn is_marked(self) -> bool {
        matches!(self, Environment::Production | Environment::Staging)
    }

    /// A guess from the host name (and connection name), for the user to
    /// confirm: `prod` → Production, `stag`/`stg`/`uat`/`preprod` → Staging,
    /// `dev`/`test`/`qa` → Development, loopback → Local. `None` when nothing
    /// in the name says.
    pub fn guess(host: &str) -> Option<Environment> {
        let h = host.trim().to_ascii_lowercase();
        if h.is_empty() {
            return None;
        }
        if matches!(h.as_str(), "localhost" | "127.0.0.1" | "::1" | "[::1]" | "host.docker.internal")
            || h.starts_with("127.")
            || h.ends_with(".localhost")
        {
            return Some(Environment::Local);
        }
        let words: Vec<&str> = h.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect();
        let has = |pred: &dyn Fn(&str) -> bool| words.iter().any(|w| pred(w));
        // Staging first: "preprod" contains "prod".
        if has(&|w| w.starts_with("stag") || w == "stg" || w == "uat" || w == "preprod" || w == "preproduction") {
            Some(Environment::Staging)
        } else if has(&|w| w == "prod" || w == "prd" || w.starts_with("production") || w.starts_with("prod") && w.len() <= 6 || w.ends_with("prod")) {
            Some(Environment::Production)
        } else if has(&|w| w.starts_with("dev") || w == "test" || w == "tst" || w == "qa" || w == "sandbox") {
            Some(Environment::Development)
        } else {
            None
        }
    }
}

/// How the connection's traffic is protected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TlsMode {
    /// Plain TCP.
    Off,
    /// TLS when the server offers it, plain otherwise; not verified.
    /// (Oracle has no negotiation: Prefer is plain TCP there.)
    #[default]
    Prefer,
    /// TLS or fail; the certificate is not verified.
    Require,
    /// TLS, and the certificate chain must lead to a trusted CA.
    VerifyCa,
    /// VerifyCa, and the certificate must be issued for the host.
    VerifyFull,
}

impl TlsMode {
    pub const ALL: [TlsMode; 5] = [TlsMode::Off, TlsMode::Prefer, TlsMode::Require, TlsMode::VerifyCa, TlsMode::VerifyFull];

    pub fn label(self) -> &'static str {
        match self {
            TlsMode::Off => "Off",
            TlsMode::Prefer => "Preferred",
            TlsMode::Require => "Required",
            TlsMode::VerifyCa => "Required · verify CA",
            TlsMode::VerifyFull => "Required · verify full",
        }
    }

    /// Whether the connection fails without TLS.
    pub fn requires_tls(self) -> bool {
        matches!(self, TlsMode::Require | TlsMode::VerifyCa | TlsMode::VerifyFull)
    }

    /// Whether the server certificate is checked.
    pub fn verifies(self) -> bool {
        matches!(self, TlsMode::VerifyCa | TlsMode::VerifyFull)
    }

    /// The mode a new profile of `engine` starts with.
    pub fn default_for(engine: Engine) -> TlsMode {
        match engine {
            Engine::Oracle => TlsMode::Off,
            _ => TlsMode::Prefer,
        }
    }
}

/// An SSH tunnel: the last hop forwards a local port to the database's host
/// and port; `jumps` come before it, in order (like `ssh -J`).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshTunnel {
    pub host: String,
    #[serde(default = "ssh_port")]
    pub port: u16,
    /// Whether the person set the port: `Some(false)`, left empty in the
    /// form; `None`, saved before this was kept, or imported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port_given: Option<bool>,
    pub user: String,
    #[serde(default)]
    pub auth: SshAuth,
    /// The SSH password ([`SshAuth::Password`]) or the key file's passphrase.
    /// Kept like the database password: in the keychain item, not the file.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub secret: String,
    #[serde(default)]
    pub jumps: Vec<SshHop>,
}

/// One jump host on the way to the tunnel's host.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshHop {
    pub host: String,
    #[serde(default = "ssh_port")]
    pub port: u16,
    /// As [`SshTunnel::port_given`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port_given: Option<bool>,
    pub user: String,
    #[serde(default)]
    pub auth: SshAuth,
    /// As [`SshTunnel::secret`].
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub secret: String,
}

fn redacted(s: &str) -> &'static str {
    if s.is_empty() { "" } else { "••••" }
}

impl std::fmt::Debug for SshTunnel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SshTunnel")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("user", &self.user)
            .field("auth", &self.auth)
            .field("secret", &redacted(&self.secret))
            .field("jumps", &self.jumps)
            .finish()
    }
}

impl std::fmt::Debug for SshHop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SshHop")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("user", &self.user)
            .field("auth", &self.auth)
            .field("secret", &redacted(&self.secret))
            .finish()
    }
}

impl std::fmt::Debug for ConnectionProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectionProfile")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("engine", &self.engine)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("database", &self.database)
            .field("user", &self.user)
            .field("password", &redacted(&self.password))
            .field("environment", &self.environment)
            .field("ssh", &self.ssh)
            .field("tls_mode", &self.tls_mode)
            .field("ca_cert", &self.ca_cert)
            .field("client_cert", &self.client_cert)
            .field("client_key", &self.client_key)
            .field("read_only", &self.read_only)
            .field("confirm_commits", &self.confirm_commits)
            .field("row_limit", &self.row_limit)
            .field("statement_timeout", &self.statement_timeout)
            .field("auto_rollback", &self.auto_rollback)
            .field("keep_alive", &self.keep_alive)
            .field("password_source", &self.password_source)
            .field("engine_settings", &self.engine_settings)
            .field("session_sql", &self.session_sql)
            .field("color", &self.color)
            .field("reconnect", &self.reconnect)
            .field("max_sessions", &self.max_sessions)
            .field("keep_results", &self.keep_results)
            .field("origin", &self.origin)
            .field("also_in", &self.also_in)
            .field("last_used", &self.last_used)
            .field("group", &self.group)
            .field("opens_in", &self.opens_in)
            .field("server_flavor", &self.server_flavor)
            .finish()
    }
}

fn ssh_port() -> u16 {
    22
}

impl SshTunnel {
    pub fn new(host: impl Into<String>, user: impl Into<String>) -> Self {
        let (port, port_given) = (22, None);
        Self { host: host.into(), port, port_given, user: user.into(), auth: SshAuth::Agent, secret: String::new(), jumps: Vec::new() }
    }

    /// Every hop in connection order: the jumps, then the tunnel host itself.
    pub fn hops(&self) -> Vec<SshHop> {
        let mut hops = self.jumps.clone();
        hops.push(SshHop {
            host: self.host.clone(),
            port: self.port,
            port_given: self.port_given,
            user: self.user.clone(),
            auth: self.auth.clone(),
            secret: self.secret.clone(),
        });
        hops
    }

    /// Takes the secrets of the hops `from` also has, and nothing else of it.
    pub fn take_secrets(&mut self, from: &SshTunnel) {
        let mut from = from.clone();
        let theirs: Vec<(String, String)> = from.secrets_mut().into_iter().map(|(hop, secret)| (hop, secret.clone())).collect();
        for (hop, secret) in self.secrets_mut() {
            if let Some((_, taken)) = theirs.iter().find(|(key, _)| *key == hop) {
                secret.clone_from(taken);
            }
        }
    }

    /// The secrets of every hop, mutably, with a stable key per hop
    /// (`user@host:port`), for moving them to and from the keychain.
    pub(crate) fn secrets_mut(&mut self) -> Vec<(String, &mut String)> {
        let mut out: Vec<(String, &mut String)> = Vec::new();
        let own = self.hops().pop().expect("the tunnel's own host").secret_key();
        for hop in &mut self.jumps {
            out.push((hop.secret_key(), &mut hop.secret));
        }
        out.push((own, &mut self.secret));
        out
    }
}

impl SshHop {
    /// `user@host:port`, as shown: an IPv6 address in brackets.
    pub fn label(&self) -> String {
        let at = crate::connect::host_port(&self.host, self.port);
        if self.user.is_empty() { at } else { format!("{}@{at}", self.user) }
    }

    /// What this hop's secret is kept under. Never changes its form, or saved
    /// secrets are not found.
    pub fn secret_key(&self) -> String {
        if self.user.is_empty() { format!("{}:{}", self.host, self.port) } else { format!("{}@{}:{}", self.user, self.host, self.port) }
    }
}

/// How Jnana signs in to an SSH hop.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SshAuth {
    /// A private key file (OpenSSH or PEM). An encrypted key needs its
    /// passphrase, kept like the database password (see
    /// [`crate::store::Store::ssh_secret`]).
    KeyFile(PathBuf),
    /// The running SSH agent (`SSH_AUTH_SOCK`).
    #[default]
    Agent,
    /// A password, kept like the database password.
    Password,
}

/// Where the database password comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PasswordSource {
    /// Saved in Jnana's single keychain item (or the settings file without a keychain).
    #[default]
    Keychain,
    /// Nothing is saved; the UI asks on every connect.
    AskEachTime,
}

/// A tab colour, beyond the amber Production marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TabColor {
    Blue,
    Green,
    Amber,
    Red,
}

impl TabColor {
    pub const ALL: [TabColor; 4] = [TabColor::Blue, TabColor::Green, TabColor::Amber, TabColor::Red];

    pub fn label(self) -> &'static str {
        match self {
            TabColor::Blue => "Blue",
            TabColor::Green => "Green",
            TabColor::Amber => "Amber",
            TabColor::Red => "Red",
        }
    }
}

/// Settings that only one engine has. All of them are kept whatever the
/// profile's engine, so switching engines in the dialog loses nothing.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct EngineSettings {
    pub postgres: PgSettings,
    pub mysql: MySqlSettings,
    pub oracle: OracleSettings,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PgSettings {
    /// `search_path` set on connect; empty keeps the server's.
    pub search_path: String,
    /// `application_name`; empty means "jnana".
    pub application_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MySqlSettings {
    /// Connection character set; empty means utf8mb4.
    pub charset: String,
    /// Empty uses the character set's default collation.
    pub collation: String,
    /// Session `time_zone` (`+00:00`, `Europe/Oslo`, `SYSTEM`); empty keeps the server's.
    pub time_zone: String,
    /// Session `sql_mode`; empty keeps the server's.
    pub sql_mode: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct OracleSettings {
    pub connect_by: OracleConnectBy,
    pub connect_as: OracleConnectAs,
    /// `ALTER SESSION SET <name> = '<value>'` on connect, e.g.
    /// `NLS_DATE_FORMAT` → `YYYY-MM-DD HH24:MI:SS`. Names are checked to be
    /// plain identifiers.
    pub nls: Vec<(String, String)>,
    /// Wallet directory (`ewallet.pem`), for TLS with a wallet.
    pub wallet: Option<PathBuf>,
}

/// How the Oracle database is named.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OracleConnectBy {
    /// `database` is a service name (the usual way).
    #[default]
    Service,
    /// `database` is a SID (the older way).
    Sid,
    /// A `tnsnames.ora` alias; host, port and service are read from it.
    Tns(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OracleConnectAs {
    #[default]
    Normal,
    Sysdba,
}

impl ConnectionProfile {
    /// Whether `other` connects exactly as this one does: everything but
    /// the name and colour (and where it came from, is listed and was last
    /// used), so editing those does not ask for a reconnect. The environment
    /// counts: an open session keeps the rules it was opened under.
    pub fn connect_settings_eq(&self, other: &ConnectionProfile) -> bool {
        // By value: `Debug` redacts the password, so a changed password
        // would compare equal.
        let strip = |p: &ConnectionProfile| {
            let mut p = p.clone();
            p.name.clear();
            p.color = None;
            p.origin = None;
            p.also_in = None;
            p.last_used = None;
            p.group = None;
            p.server_flavor = None;
            p
        };
        strip(self) == strip(other)
    }

    pub fn new(engine: Engine) -> Self {
        Self {
            id: uuid::Uuid::new_v4(),
            name: String::new(),
            engine,
            host: "localhost".into(),
            port: engine.default_port(),
            database: engine.default_database().into(),
            user: engine.default_user().into(),
            password: String::new(),
            environment: None,
            ssh: None,
            tls_mode: TlsMode::default_for(engine),
            ca_cert: None,
            client_cert: None,
            client_key: None,
            read_only: false,
            confirm_commits: false,
            row_limit: None,
            statement_timeout: None,
            auto_rollback: Some(DEFAULT_AUTO_ROLLBACK),
            keep_alive: Some(DEFAULT_KEEP_ALIVE),
            password_source: PasswordSource::Keychain,
            engine_settings: EngineSettings::default(),
            session_sql: String::new(),
            color: None,
            reconnect: ReconnectMode::Automatic,
            max_sessions: DEFAULT_MAX_SESSIONS,
            keep_results: true,
            origin: None,
            also_in: None,
            last_used: None,
            group: None,
            opens_in: None,
            server_flavor: None,
        }
    }

    /// The mark to show: MariaDB's only once the server is known to be
    /// MariaDB; until then a MySQL-family connection shows MySQL's.
    pub fn mark(&self) -> EngineMark {
        match self.engine {
            Engine::Postgres => EngineMark::Postgres,
            Engine::Oracle => EngineMark::Oracle,
            Engine::MySql if self.server_flavor == Some(Flavor::MariaDb) => EngineMark::MariaDb,
            Engine::MySql => EngineMark::MySql,
        }
    }

    /// The schema to open in, when set and the engine has schemas apart
    /// from the database (not MySQL/MariaDB).
    pub fn opens_in(&self) -> Option<&str> {
        if self.engine == Engine::MySql {
            return None;
        }
        self.opens_in.as_deref().map(str::trim).filter(|s| !s.is_empty())
    }

    /// Marks it used now (on connect).
    pub fn touch(&mut self) {
        self.last_used = Some(std::time::SystemTime::now());
    }

    pub fn display_name(&self) -> String {
        if self.name.trim().is_empty() {
            format!("{}@{}", self.user, self.host)
        } else {
            self.name.clone()
        }
    }

    /// Connection target without credentials, for display.
    pub fn target(&self) -> String {
        if let OracleConnectBy::Tns(alias) = &self.engine_settings.oracle.connect_by
            && self.engine == Engine::Oracle
        {
            return alias.clone();
        }
        let db = if self.database.is_empty() { String::new() } else { format!("/{}", self.database) };
        format!("{}:{}{}", self.host_label(), self.port, db)
    }

    fn host_label(&self) -> String {
        if self.host.contains(':') { format!("[{}]", self.host) } else { self.host.clone() }
    }

    /// Whether runs with writes wait for Commit: always, on every
    /// connection, for users and agents (the user's rule: an edit is not
    /// saved until COMMIT). The saved [`Self::confirm_commits`] is ignored.
    pub fn confirms_commits(&self) -> bool {
        true
    }

    /// Query connections this connection's pool may hold: `max_sessions`,
    /// clamped to [`MAX_SESSIONS_RANGE`], for every connection.
    pub fn session_limit(&self) -> u8 {
        clamp_sessions(self.max_sessions)
    }

    /// A name to suggest for a new connection: `shop on localhost`, or the
    /// host alone when there is no database.
    pub fn suggested_name(&self) -> String {
        let host = if self.host.is_empty() { "localhost" } else { self.host.as_str() };
        let host = host.split('.').next().filter(|h| !h.is_empty() && h.parse::<u8>().is_err()).unwrap_or(host);
        if let OracleConnectBy::Tns(alias) = &self.engine_settings.oracle.connect_by
            && self.engine == Engine::Oracle
        {
            return alias.to_ascii_lowercase();
        }
        if self.database.is_empty() { host.to_string() } else { format!("{} on {host}", self.database) }
    }

    /// The connection as a URL for display, with the password (if any) shown
    /// as `••••`: `postgres://jnana:••••@db:5432/shop?sslmode=require`.
    pub fn masked_url(&self) -> String {
        let mut p = self.clone();
        let had_password = !p.password.is_empty();
        p.password.clear();
        let url = p.to_url(false);
        if !had_password {
            return url;
        }
        let (scheme, rest) = url.split_once("://").unwrap_or(("", &url));
        match rest.split_once('@') {
            Some((user, tail)) => format!("{scheme}://{user}:••••@{tail}"),
            None => format!("{scheme}://:••••@{rest}"),
        }
    }

    /// The Oracle connection as EZConnect, `host:port/service` (`host:port:SID`
    /// for a SID), or the TNS alias.
    pub fn ezconnect(&self) -> String {
        match &self.engine_settings.oracle.connect_by {
            OracleConnectBy::Tns(alias) => alias.clone(),
            OracleConnectBy::Sid => format!("{}:{}:{}", self.host_label(), self.port, self.database),
            OracleConnectBy::Service => format!("{}:{}/{}", self.host_label(), self.port, self.database),
        }
    }
}

/// The file form of a profile: every field optional, plus the legacy `tls`.
#[derive(Deserialize)]
struct ProfileFile {
    id: uuid::Uuid,
    #[serde(default)]
    name: String,
    engine: Engine,
    #[serde(default)]
    host: String,
    port: Option<u16>,
    #[serde(default)]
    database: String,
    #[serde(default)]
    user: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    environment: Option<Environment>,
    /// Before phase 3: "Require TLS".
    #[serde(default)]
    tls: Option<bool>,
    #[serde(default)]
    ssh: Option<SshTunnel>,
    #[serde(default)]
    tls_mode: Option<TlsMode>,
    #[serde(default)]
    ca_cert: Option<PathBuf>,
    #[serde(default)]
    client_cert: Option<PathBuf>,
    #[serde(default)]
    client_key: Option<PathBuf>,
    #[serde(default)]
    read_only: bool,
    #[serde(default)]
    confirm_commits: bool,
    #[serde(default)]
    row_limit: Option<usize>,
    #[serde(default, with = "opt_millis")]
    statement_timeout: Option<Duration>,
    #[serde(default = "default_auto_rollback", with = "opt_millis")]
    auto_rollback: Option<Duration>,
    #[serde(default = "default_keep_alive", with = "opt_millis")]
    keep_alive: Option<Duration>,
    #[serde(default)]
    password_source: PasswordSource,
    #[serde(default)]
    engine_settings: EngineSettings,
    #[serde(default)]
    session_sql: String,
    #[serde(default)]
    color: Option<TabColor>,
    /// Before phase 4: none; derived from the environment (D9).
    #[serde(default)]
    reconnect: Option<ReconnectMode>,
    /// Before phase 4 batch B: none (4).
    #[serde(default = "default_max_sessions")]
    max_sessions: u8,
    /// Before phase 7: none (on).
    #[serde(default = "default_keep_results")]
    keep_results: bool,
    /// Before phase 11b: none.
    #[serde(default)]
    origin: Option<crate::found::Origin>,
    /// Before phase 15a: none.
    #[serde(default)]
    also_in: Option<crate::found::AlsoIn>,
    /// Before phase 11d: none.
    #[serde(default)]
    last_used: Option<std::time::SystemTime>,
    /// Before phase 11f: none.
    #[serde(default)]
    group: Option<String>,
    #[serde(default)]
    opens_in: Option<String>,
    /// Before the database marks: none.
    #[serde(default)]
    server_flavor: Option<Flavor>,
}

fn default_max_sessions() -> u8 {
    DEFAULT_MAX_SESSIONS
}

fn default_keep_results() -> bool {
    true
}

/// `n` moved into [`MAX_SESSIONS_RANGE`].
pub fn clamp_sessions(n: u8) -> u8 {
    n.clamp(*MAX_SESSIONS_RANGE.start(), *MAX_SESSIONS_RANGE.end())
}

fn default_auto_rollback() -> Option<Duration> {
    Some(DEFAULT_AUTO_ROLLBACK)
}

fn default_keep_alive() -> Option<Duration> {
    Some(DEFAULT_KEEP_ALIVE)
}

impl From<ProfileFile> for ConnectionProfile {
    fn from(f: ProfileFile) -> Self {
        let tls_mode = match (f.tls_mode, f.tls) {
            (Some(mode), _) => mode,
            (None, Some(true)) => TlsMode::Require,
            (None, _) => TlsMode::default_for(f.engine),
        };
        let mut p = Self {
            id: f.id,
            name: f.name,
            engine: f.engine,
            host: if f.host.is_empty() { "localhost".into() } else { f.host },
            port: f.port.unwrap_or(f.engine.default_port()),
            database: f.database,
            user: f.user,
            password: f.password,
            environment: f.environment,
            ssh: f.ssh,
            tls_mode,
            ca_cert: f.ca_cert,
            client_cert: f.client_cert,
            client_key: f.client_key,
            read_only: f.read_only,
            confirm_commits: f.confirm_commits,
            row_limit: f.row_limit,
            statement_timeout: f.statement_timeout,
            auto_rollback: f.auto_rollback,
            keep_alive: f.keep_alive,
            password_source: f.password_source,
            engine_settings: f.engine_settings,
            session_sql: f.session_sql,
            color: f.color,
            reconnect: f.reconnect.unwrap_or(ReconnectMode::default_for(f.environment)),
            max_sessions: clamp_sessions(f.max_sessions),
            keep_results: f.keep_results,
            origin: f.origin,
            also_in: f.also_in.filter(|a| *a != crate::found::AlsoIn::default()),
            last_used: f.last_used,
            group: f.group.filter(|g| !g.trim().is_empty()),
            opens_in: f.opens_in.filter(|s| !s.trim().is_empty()),
            server_flavor: f.server_flavor,
        };
        // Phase 15a, decision 15: a found profile's key was written by the
        // rule of its day (everything lower-cased); it is recomputed from the
        // profile as it is now, so a scan still meets it, an edited host
        // included. Idempotent: it runs on every load.
        let key = crate::found::key(&p);
        if let Some(origin) = &mut p.origin {
            origin.key = key;
        }
        p
    }
}

impl<'de> Deserialize<'de> for ConnectionProfile {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        ProfileFile::deserialize(d).map(Into::into)
    }
}

/// `Option<Duration>` as whole milliseconds (`null` for none).
mod opt_millis {
    use std::time::Duration;

    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &Option<Duration>, s: S) -> Result<S::Ok, S::Error> {
        match v {
            Some(d) => s.serialize_some(&(d.as_millis().min(u64::MAX as u128) as u64)),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Duration>, D::Error> {
        Ok(Option::<u64>::deserialize(d)?.map(Duration::from_millis))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every connection holds writes for COMMIT, whatever was saved.
    #[test]
    fn every_connection_confirms_commits() {
        for engine in [Engine::Postgres, Engine::MySql, Engine::Oracle] {
            assert!(ConnectionProfile::new(engine).confirms_commits(), "{engine:?}");
        }
        let old: ConnectionProfile = serde_json::from_str(r#"{"id":"6f1c3b1e-1111-4a3c-9d9f-0123456789ab","engine":"MySql","confirm_commits":false}"#).unwrap();
        assert!(old.confirms_commits(), "an old autocommit profile too");
    }

    #[test]
    fn max_sessions_defaults_and_clamps() {
        let p: ConnectionProfile = serde_json::from_str(OLD).unwrap();
        assert_eq!(p.max_sessions, DEFAULT_MAX_SESSIONS, "a missing max_sessions loads as 4");
        let with = |n: i64| OLD.replacen("\"name\":\"shop\"", &format!("\"name\":\"shop\",\"max_sessions\":{n}"), 1);
        let p: ConnectionProfile = serde_json::from_str(&with(0)).unwrap();
        assert_eq!(p.max_sessions, 1);
        let p: ConnectionProfile = serde_json::from_str(&with(200)).unwrap();
        assert_eq!(p.max_sessions, 16);
        let p: ConnectionProfile = serde_json::from_str(&with(7)).unwrap();
        assert_eq!(p.max_sessions, 7);
    }

    #[test]
    fn keep_results_is_on_by_default_and_saved() {
        let p: ConnectionProfile = serde_json::from_str(OLD).unwrap();
        assert!(p.keep_results, "a profile from before phase 7 keeps results, Production too");
        assert!(ConnectionProfile::new(Engine::Oracle).keep_results);
        let mut p = p;
        p.keep_results = false;
        let back: ConnectionProfile = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert!(!back.keep_results);
    }

    #[test]
    fn session_limit_applies_to_every_connection() {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        assert_eq!(p.session_limit(), DEFAULT_MAX_SESSIONS, "the pool is for every connection");
        p.max_sessions = 6;
        assert_eq!(p.session_limit(), 6, "without confirm commits too");
        p.confirm_commits = true;
        assert_eq!(p.session_limit(), 6);
        p.max_sessions = 40;
        assert_eq!(p.session_limit(), 16);
        p.max_sessions = 0;
        assert_eq!(p.session_limit(), 1);
    }

    const OLD: &str = r#"{"id":"6f1c3b1e-1111-4a3c-9d9f-0123456789ab","name":"shop","engine":"Postgres",
        "host":"localhost","port":5432,"database":"shop","user":"postgres","password":"","tls":true,"environment":"production"}"#;

    #[test]
    fn profiles_without_environment_still_load() {
        let json = r#"{"id":"6f1c3b1e-1111-4a3c-9d9f-0123456789ab","name":"shop","engine":"Postgres",
            "host":"localhost","port":5432,"database":"shop","user":"postgres"}"#;
        let p: ConnectionProfile = serde_json::from_str(json).unwrap();
        assert_eq!(p.environment, None);
        assert_eq!(p.tls_mode, TlsMode::Prefer);
        assert_eq!(p.auto_rollback, Some(DEFAULT_AUTO_ROLLBACK));
        assert_eq!(p.keep_alive, Some(DEFAULT_KEEP_ALIVE));
        assert_eq!(p.password_source, PasswordSource::Keychain);
        assert!(p.ssh.is_none() && !p.read_only && p.session_sql.is_empty());
    }

    #[test]
    fn legacy_tls_maps_to_require() {
        let p: ConnectionProfile = serde_json::from_str(OLD).unwrap();
        assert_eq!(p.tls_mode, TlsMode::Require);
        assert!(p.confirms_commits(), "production always confirms");
        // Written back without the old field, and read the same.
        let json = serde_json::to_string(&p).unwrap();
        assert!(!json.contains("\"tls\":") && json.contains("\"tls_mode\":\"require\""), "{json}");
        let back: ConnectionProfile = serde_json::from_str(&json).unwrap();
        assert_eq!(back, p);
        // An Oracle profile without TLS stays on plain TCP; with it, tcps.
        let ora = OLD.replace("Postgres", "Oracle").replace("\"tls\":true", "\"tls\":false");
        assert_eq!(serde_json::from_str::<ConnectionProfile>(&ora).unwrap().tls_mode, TlsMode::Off);
        let ora_tls = OLD.replace("Postgres", "Oracle");
        assert_eq!(serde_json::from_str::<ConnectionProfile>(&ora_tls).unwrap().tls_mode, TlsMode::Require);
        // A new field wins over the legacy one.
        let both = OLD.replace("\"tls\":true", "\"tls\":true,\"tls_mode\":\"verify_full\"");
        assert_eq!(serde_json::from_str::<ConnectionProfile>(&both).unwrap().tls_mode, TlsMode::VerifyFull);
    }

    #[test]
    fn reconnect_mode_defaults_from_the_environment() {
        // Saved before phase 4: Production waits for Reconnect (D9).
        let p: ConnectionProfile = serde_json::from_str(OLD).unwrap();
        assert_eq!(p.reconnect, ReconnectMode::Manual);
        let dev = OLD.replace("production", "development");
        assert_eq!(serde_json::from_str::<ConnectionProfile>(&dev).unwrap().reconnect, ReconnectMode::Automatic);
        // A saved choice wins.
        let mut p = p;
        p.reconnect = ReconnectMode::Automatic;
        let json = serde_json::to_string(&p).unwrap();
        assert!(json.contains("\"reconnect\":\"automatic\""), "{json}");
        assert_eq!(serde_json::from_str::<ConnectionProfile>(&json).unwrap().reconnect, ReconnectMode::Automatic);
        assert_eq!(ConnectionProfile::new(Engine::Postgres).reconnect, ReconnectMode::Automatic);
        assert_eq!(ReconnectMode::default_for(Some(Environment::Production)), ReconnectMode::Manual);
    }

    #[test]
    fn environment_round_trips_in_lowercase() {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.environment = Some(Environment::Production);
        let json = serde_json::to_string(&p).unwrap();
        assert!(json.contains(r#""environment":"production""#), "{json}");
        let back: ConnectionProfile = serde_json::from_str(&json).unwrap();
        assert_eq!(back.environment, Some(Environment::Production));
        assert!(Environment::Production.is_marked() && !Environment::Local.is_marked());
    }

    #[test]
    fn full_profile_round_trips() {
        let mut p = ConnectionProfile::new(Engine::Oracle);
        p.ssh = Some(SshTunnel {
            host: "bastion.nfs.internal".into(),
            port: 2222,
            port_given: Some(true),
            user: "deploy".into(),
            auth: SshAuth::KeyFile("/home/me/.ssh/id_ed25519".into()),
            secret: String::new(),
            jumps: vec![SshHop {
                host: "jump.corp.example".into(),
                port: 22,
                port_given: None,
                user: "me".into(),
                auth: SshAuth::Agent,
                secret: String::new(),
            }],
        });
        p.tls_mode = TlsMode::VerifyCa;
        p.ca_cert = Some("/etc/ssl/ca.pem".into());
        p.read_only = true;
        p.row_limit = Some(500);
        p.statement_timeout = Some(Duration::from_millis(1500));
        p.auto_rollback = None;
        p.keep_alive = Some(Duration::from_secs(30));
        p.password_source = PasswordSource::AskEachTime;
        p.engine_settings.oracle = OracleSettings {
            connect_by: OracleConnectBy::Tns("NFSPROD".into()),
            connect_as: OracleConnectAs::Sysdba,
            nls: vec![("NLS_DATE_FORMAT".into(), "YYYY-MM-DD".into())],
            wallet: Some("/w".into()),
        };
        p.engine_settings.postgres.search_path = "app, public".into();
        p.session_sql = "ALTER SESSION SET CURRENT_SCHEMA = APP".into();
        p.color = Some(TabColor::Green);
        let json = serde_json::to_string_pretty(&p).unwrap();
        assert!(json.contains("\"statement_timeout\": 1500") && json.contains("\"auto_rollback\": null"), "{json}");
        assert!(json.contains("\"tns\": \"NFSPROD\"") && json.contains("\"key_file\""), "{json}");
        let back: ConnectionProfile = serde_json::from_str(&json).unwrap();
        assert_eq!(back, p);
        assert_eq!(p.target(), "NFSPROD");
        assert_eq!(p.ssh.as_ref().unwrap().hops().iter().map(SshHop::label).collect::<Vec<_>>(), [
            "me@jump.corp.example:22",
            "deploy@bastion.nfs.internal:2222"
        ]);
    }

    #[test]
    fn debug_never_shows_secrets() {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.password = "hunter2".into();
        let mut ssh = SshTunnel::new("bastion", "me");
        ssh.secret = "sshpw".into();
        ssh.jumps.push(SshHop { host: "j".into(), port: 22, port_given: None, user: "u".into(), auth: SshAuth::Password, secret: "jpw".into() });
        p.ssh = Some(ssh);
        let dbg = format!("{p:?}");
        assert!(!dbg.contains("hunter2") && !dbg.contains("sshpw") && !dbg.contains("jpw"), "{dbg}");
        let json = serde_json::to_string(&p).unwrap();
        // Serialization keeps secrets: the store strips them before writing.
        assert!(json.contains("sshpw"));
    }

    #[test]
    fn guesses_environment_from_host() {
        let g = Environment::guess;
        assert_eq!(g("localhost"), Some(Environment::Local));
        assert_eq!(g("127.0.0.1"), Some(Environment::Local));
        assert_eq!(g("db.prod.internal"), Some(Environment::Production));
        assert_eq!(g("nfs-prod-db1"), Some(Environment::Production));
        assert_eq!(g("orders-production.rds.amazonaws.com"), Some(Environment::Production));
        assert_eq!(g("db.staging.internal"), Some(Environment::Staging));
        assert_eq!(g("preprod-db"), Some(Environment::Staging));
        assert_eq!(g("uat.example.com"), Some(Environment::Staging));
        assert_eq!(g("dev-db.example.com"), Some(Environment::Development));
        assert_eq!(g("db.internal"), None);
        assert_eq!(g("product-catalog.example.com"), None, "a word that only starts with prod");
        assert_eq!(g(""), None);
    }

    #[test]
    fn a_changed_environment_is_a_connect_setting() {
        let before = ConnectionProfile::new(Engine::Postgres);
        let mut after = before.clone();
        after.environment = Some(Environment::Production);
        assert!(!after.connect_settings_eq(&before));
    }

    #[test]
    fn flavor_and_mark() {
        assert_eq!(Flavor::from_server_version("10.11.6-MariaDB-1:10.11.6+maria~ubu2204"), Some(Flavor::MariaDb));
        assert_eq!(Flavor::from_server_version("5.5.5-10.6.12-MariaDB"), Some(Flavor::MariaDb));
        assert_eq!(Flavor::from_server_version("8.4.0"), Some(Flavor::MySql));
        assert_eq!(Flavor::from_server_version(" "), None);
        let mut p = ConnectionProfile::new(Engine::MySql);
        assert_eq!(p.mark(), EngineMark::MySql, "the dolphin until the server is known");
        let before = p.clone();
        p.server_flavor = Some(Flavor::MariaDb);
        assert_eq!(p.mark(), EngineMark::MariaDb);
        assert!(p.connect_settings_eq(&before), "the flavor is not a connect setting");
        // Saved and loaded; left out when unknown.
        let json = serde_json::to_string(&p).unwrap();
        assert!(json.contains("\"server_flavor\":\"mariadb\""));
        let back: ConnectionProfile = serde_json::from_str(&json).unwrap();
        assert_eq!(back.server_flavor, Some(Flavor::MariaDb));
        assert!(!serde_json::to_string(&before).unwrap().contains("server_flavor"));
        let old: ConnectionProfile = serde_json::from_str(OLD).unwrap();
        assert_eq!(old.server_flavor, None);
        assert_eq!(ConnectionProfile::new(Engine::Postgres).mark(), EngineMark::Postgres);
        assert_eq!(ConnectionProfile::new(Engine::Oracle).mark(), EngineMark::Oracle);
    }

    #[test]
    fn suggested_name_and_masked_url() {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.database = "shop".into();
        assert_eq!(p.suggested_name(), "shop on localhost");
        p.host = "db.prod.internal".into();
        assert_eq!(p.suggested_name(), "shop on db");
        p.host = "10.0.4.12".into();
        assert_eq!(p.suggested_name(), "shop on 10.0.4.12");
        p.host = "db.prod.internal".into();
        p.user = "jnana".into();
        p.password = "secretpw".into();
        p.tls_mode = TlsMode::Require;
        let url = p.masked_url();
        assert_eq!(url, "postgres://jnana:••••@db.prod.internal:5432/shop?sslmode=require");
        assert!(!url.contains("secretpw"));
        p.password.clear();
        assert_eq!(p.masked_url(), "postgres://jnana@db.prod.internal:5432/shop?sslmode=require");
        let mut o = ConnectionProfile::new(Engine::Oracle);
        o.host = "db".into();
        assert_eq!(o.ezconnect(), "db:1521/FREEPDB1");
        o.engine_settings.oracle.connect_by = OracleConnectBy::Sid;
        assert_eq!(o.ezconnect(), "db:1521:FREEPDB1");
    }
}
