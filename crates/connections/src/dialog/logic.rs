//! The dialog's words and decisions, without UI: suggested names, the
//! environment guess, Advanced summaries, error copy, the Changes list.
//! Copy follows the approved canvas "Jnana v2 phase 3: connections".

use jnana_db::{ConnectionProfile, Engine, Environment, OracleConnectBy, PasswordSource, SshAuth, TabColor, TlsMode};

use crate::core_api::{ConnectError, ConnectErrorKind, Fix, Stage};

/// "PostgreSQL", "MySQL or MariaDB", "Oracle": the engine as the dialog names it.
pub fn engine_title(engine: Engine) -> &'static str {
    match engine {
        Engine::Postgres => "PostgreSQL",
        Engine::MySql => "MySQL or MariaDB",
        Engine::Oracle => "Oracle",
    }
}

/// The two-letter glyph on engine rows: PG, My, Or.
pub fn engine_glyph(engine: Engine) -> &'static str {
    match engine {
        Engine::Postgres => "PG",
        Engine::MySql => "My",
        Engine::Oracle => "Or",
    }
}

/// The example shown in an empty connection-string preview.
pub fn preview_placeholder(engine: Engine) -> &'static str {
    match engine {
        Engine::Postgres => "postgres://user@host:5432/database",
        Engine::MySql => "mysql://user@host:3306/database",
        Engine::Oracle => "oracle://user@host:1521/service",
    }
}

fn tns_alias(p: &ConnectionProfile) -> Option<&str> {
    match &p.engine_settings.oracle.connect_by {
        OracleConnectBy::Tns(alias) if p.engine == Engine::Oracle => Some(alias.as_str()),
        _ => None,
    }
}

/// The live connection string: the password as `••••`.
pub fn preview(p: &ConnectionProfile) -> String {
    if let Some(alias) = tns_alias(p) {
        let user = if p.password.is_empty() { p.user.clone() } else { format!("{}:••••", p.user) };
        return format!("oracle://{user}@{alias}");
    }
    p.masked_url()
}

/// The connection string for the clipboard: the password left out.
pub fn copy_string(p: &ConnectionProfile) -> String {
    if let Some(alias) = tns_alias(p) {
        return format!("oracle://{}@{alias}", p.user);
    }
    p.to_url(false)
}

/// `shop on db.prod.internal`; the host alone without a database; the TNS
/// alias in lower case.
pub fn suggested_name(p: &ConnectionProfile) -> String {
    if let Some(alias) = tns_alias(p) {
        return alias.to_ascii_lowercase();
    }
    let host = if p.host.trim().is_empty() { "localhost" } else { p.host.trim() };
    if p.database.trim().is_empty() { host.to_string() } else { format!("{} on {host}", p.database.trim()) }
}

/// The environment the Save step starts on. The dialog offers None,
/// Development, Staging and Production; a loopback host reads as Development.
pub fn guess_environment(host: &str) -> Option<Environment> {
    match Environment::guess(host) {
        Some(Environment::Local) => Some(Environment::Development),
        other => other,
    }
}

/// The environments the dialog offers, in order.
pub const ENVIRONMENTS: [Option<Environment>; 4] =
    [None, Some(Environment::Development), Some(Environment::Staging), Some(Environment::Production)];

pub fn environment_label(env: Option<Environment>) -> &'static str {
    env.map_or("None", |e| e.label())
}

/// Tab colours in swatch order, `None` first ("No colour").
pub const COLORS: [Option<TabColor>; 5] =
    [None, Some(TabColor::Blue), Some(TabColor::Green), Some(TabColor::Amber), Some(TabColor::Red)];

pub fn color_label(color: Option<TabColor>) -> &'static str {
    color.map_or("No colour", |c| c.label())
}

/// `bastion` from `bastion.nfs.internal` (an IP stays whole).
fn short_host(host: &str) -> &str {
    if host.parse::<std::net::IpAddr>().is_ok() {
        return host;
    }
    host.split('.').next().filter(|h| !h.is_empty()).unwrap_or(host)
}

fn tls_short(mode: TlsMode) -> &'static str {
    match mode {
        TlsMode::Off => "TLS off",
        TlsMode::Prefer => "TLS preferred",
        TlsMode::Require => "TLS required",
        TlsMode::VerifyCa => "TLS verify CA",
        TlsMode::VerifyFull => "TLS full",
    }
}

/// The summary beside "Advanced options": what differs from the defaults.
/// `None` when nothing does (PostgreSQL), "Session defaults" (Oracle).
pub fn advanced_summary(p: &ConnectionProfile) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(ssh) = &p.ssh {
        parts.push(format!("SSH via {}", short_host(&ssh.host)));
    }
    match p.engine {
        Engine::MySql => {
            parts.push(tls_short(p.tls_mode).into());
            let charset = &p.engine_settings.mysql.charset;
            parts.push(if charset.is_empty() { "utf8mb4".into() } else { charset.clone() });
        }
        _ if p.tls_mode != TlsMode::default_for(p.engine) => parts.push(tls_short(p.tls_mode).into()),
        _ => {}
    }
    if p.read_only {
        parts.push("Read-only".into());
    }
    if p.confirm_commits {
        parts.push("Confirm commits".into());
    }
    if parts.is_empty() {
        return if p.engine == Engine::Oracle { "Session defaults".into() } else { "None".into() };
    }
    parts.join(" · ")
}

/// The Advanced sections of an engine, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SectionKey {
    Ssh,
    Tls,
    Safety,
    PgSettings,
    SessionSql,
    PasswordSource,
    MyCharset,
    MyTimeZone,
    MySqlMode,
    OraWallet,
    OraTns,
    OraNls,
}

impl SectionKey {
    pub fn for_engine(engine: Engine) -> &'static [SectionKey] {
        use SectionKey::*;
        match engine {
            Engine::Postgres => &[Ssh, Tls, Safety, PgSettings, SessionSql, PasswordSource],
            Engine::MySql => &[Ssh, Tls, Safety, MyCharset, MyTimeZone, MySqlMode],
            Engine::Oracle => &[Ssh, Tls, Safety, OraWallet, OraTns, OraNls],
        }
    }

    pub fn title(self) -> &'static str {
        use SectionKey::*;
        match self {
            Ssh => "SSH tunnel",
            Tls => "TLS",
            Safety => "Safety",
            PgSettings => "PostgreSQL settings",
            SessionSql => "Session setup SQL",
            PasswordSource => "Password source",
            MyCharset => "Character set and collation",
            MyTimeZone => "Time zone",
            MySqlMode => "sql_mode: how strict MySQL is",
            OraWallet => "Wallet: stored credentials and certificates",
            OraTns => "Import tnsnames.ora",
            OraNls => "NLS: date and number formats",
        }
    }

    /// A stable id fragment.
    pub fn id(self) -> &'static str {
        use SectionKey::*;
        match self {
            Ssh => "ssh",
            Tls => "tls",
            Safety => "safety",
            PgSettings => "pg",
            SessionSql => "session-sql",
            PasswordSource => "password-source",
            MyCharset => "charset",
            MyTimeZone => "time-zone",
            MySqlMode => "sql-mode",
            OraWallet => "wallet",
            OraTns => "tnsnames",
            OraNls => "nls",
        }
    }
}

/// "10,000".
pub fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// "30 s", "2 min", "500 ms".
pub fn timeout_label(d: std::time::Duration) -> String {
    let ms = d.as_millis();
    if ms % 60_000 == 0 && ms >= 60_000 {
        format!("{} min", ms / 60_000)
    } else if ms % 1000 == 0 {
        format!("{} s", ms / 1000)
    } else {
        format!("{ms} ms")
    }
}

/// Reads "30 s", "30", "1 min", "500 ms" (empty is none).
pub fn parse_timeout(text: &str) -> Result<Option<std::time::Duration>, String> {
    let t = text.trim().to_ascii_lowercase();
    if t.is_empty() {
        return Ok(None);
    }
    let digits: String = t.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    let unit = t[digits.len()..].trim();
    let n: f64 = digits.parse().map_err(|_| format!("“{text}” isn’t a duration. Use 30 s, 2 min or 500 ms."))?;
    let secs = match unit {
        "" | "s" | "sec" | "secs" | "second" | "seconds" => n,
        "ms" => n / 1000.0,
        "m" | "min" | "mins" | "minute" | "minutes" => n * 60.0,
        "h" | "hour" | "hours" => n * 3600.0,
        _ => return Err(format!("“{text}” isn’t a duration. Use 30 s, 2 min or 500 ms.")),
    };
    Ok((secs > 0.0).then(|| std::time::Duration::from_secs_f64(secs)))
}

/// Reads "10,000" or "10000" (empty is none).
pub fn parse_row_limit(text: &str) -> Result<Option<usize>, String> {
    let t: String = text.chars().filter(|c| !matches!(c, ',' | '_' | ' ')).collect();
    if t.is_empty() {
        return Ok(None);
    }
    t.parse::<usize>().map(|n| (n > 0).then_some(n)).map_err(|_| format!("“{text}” isn’t a number of rows."))
}

/// The collapsed summary of an Advanced section.
pub fn section_summary(key: SectionKey, p: &ConnectionProfile, tns_count: usize) -> String {
    use SectionKey::*;
    let or = |s: &str, d: &str| if s.trim().is_empty() { d.to_string() } else { s.trim().to_string() };
    match key {
        Ssh => match &p.ssh {
            Some(ssh) => format!("Via {}", ssh.host),
            None => "Off".into(),
        },
        Tls => p.tls_mode.label().into(),
        Safety => {
            let mut parts: Vec<String> = Vec::new();
            if p.read_only {
                parts.push("Read-only".into());
            }
            if p.confirm_commits {
                parts.push("Confirm commits".into());
            }
            if let Some(n) = p.row_limit {
                parts.push(format!("{} rows", thousands(n)));
            }
            if let Some(t) = p.statement_timeout {
                parts.push(format!("{} timeout", timeout_label(t)));
            }
            if parts.is_empty() { "Defaults".into() } else { parts.join(" · ") }
        }
        PgSettings => {
            let pg = &p.engine_settings.postgres;
            let mut parts = Vec::new();
            if !pg.search_path.trim().is_empty() {
                parts.push(format!("search_path {}", pg.search_path.trim()));
            }
            if !pg.application_name.trim().is_empty() {
                parts.push(pg.application_name.trim().to_string());
            }
            if parts.is_empty() { "Default".into() } else { parts.join(" · ") }
        }
        SessionSql => {
            let n = p.session_sql.split(';').filter(|s| !s.trim().is_empty()).count();
            match n {
                0 => "None".into(),
                1 => "1 statement".into(),
                n => format!("{n} statements"),
            }
        }
        PasswordSource => match p.password_source {
            jnana_db::PasswordSource::Keychain => "Keychain".into(),
            jnana_db::PasswordSource::AskEachTime => "Ask each time".into(),
        },
        MyCharset => {
            let my = &p.engine_settings.mysql;
            format!("{} · {}", or(&my.charset, "utf8mb4"), or(&my.collation, "utf8mb4_0900_ai_ci"))
        }
        MyTimeZone => or(&p.engine_settings.mysql.time_zone, "Server’s"),
        MySqlMode => or(&p.engine_settings.mysql.sql_mode, "Server default"),
        OraWallet => p.engine_settings.oracle.wallet.as_ref().map_or("None".into(), |w| crate::core_api::tilde(w)),
        OraTns => match tns_count {
            0 => "Not imported".into(),
            1 => "1 alias".into(),
            n => format!("{n} aliases"),
        },
        OraNls => match p.engine_settings.oracle.nls.iter().filter(|(_, v)| !v.trim().is_empty()).count() {
            0 => "Session defaults".into(),
            1 => "1 setting".into(),
            n => format!("{n} settings"),
        },
    }
}

/// The hint under "Keep the password".
pub fn keep_hint(source: PasswordSource) -> &'static str {
    match source {
        PasswordSource::Keychain => "Saved in your system keychain. Jnana reads it without asking for your login password.",
        PasswordSource::AskEachTime => "Nothing is saved. Jnana asks for it each time it connects.",
    }
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Where an error is shown: under the field it is about, or under the checklist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorPlace {
    Host,
    Database,
    Password,
    Checklist,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorCopy {
    pub place: ErrorPlace,
    pub title: String,
    pub body: String,
    /// The fix-and-retry button, with its label.
    pub fix: Option<(Fix, String)>,
    /// Unreachable: offer "Save without connecting".
    pub offer_save: bool,
    /// The checklist detail of the failed stage.
    pub detail: String,
}

/// The copy for a failed connect: what happened and what to do next.
pub fn error_copy(e: &ConnectError, p: &ConnectionProfile) -> ErrorCopy {
    let target = match &e.stage {
        Stage::Reach(t) => t.clone(),
        _ => format!("{}:{}", p.host, p.port),
    };
    let fix = e.fix.map(|f| {
        let label = match f {
            Fix::UsePort(port) => format!("Use port {port} and retry"),
            Fix::EnableTls => "Turn on TLS and retry".into(),
            Fix::EditSsh => "Edit SSH and retry".into(),
        };
        (f, label)
    });
    let copy = |place, title: String, body: &str, detail: &str| ErrorCopy {
        place,
        title,
        body: body.to_string(),
        fix: fix.clone(),
        offer_save: false,
        detail: detail.to_string(),
    };
    match &e.kind {
        ConnectErrorKind::Unreachable => ErrorCopy {
            offer_save: true,
            ..copy(
                ErrorPlace::Host,
                format!("Can’t reach {target}."),
                "Are you on the VPN, and is the server running? Your details are kept.",
                "No answer",
            )
        },
        ConnectErrorKind::Timeout => ErrorCopy {
            offer_save: true,
            ..copy(
                ErrorPlace::Host,
                format!("{target} didn’t answer in time."),
                "Are you on the VPN, and is the server running? Your details are kept.",
                "Timed out",
            )
        },
        ConnectErrorKind::PortClosed { .. } => copy(
            ErrorPlace::Host,
            format!("Nothing answers on {target}."),
            &format!(
                "Is the server running? {} usually listens on {}.",
                engine_product(p.engine),
                p.engine.default_port()
            ),
            "Refused",
        ),
        ConnectErrorKind::TlsRequired => copy(
            ErrorPlace::Checklist,
            "The server only accepts encrypted connections.".into(),
            "Turn on TLS and Jnana connects again.",
            "Required",
        ),
        ConnectErrorKind::TlsVerify => copy(
            ErrorPlace::Checklist,
            "The server’s certificate couldn’t be verified.".into(),
            "Check the CA certificate under Advanced options, TLS.",
            "Not verified",
        ),
        ConnectErrorKind::AuthFailed => copy(
            ErrorPlace::Password,
            format!("Rejected for user {}.", p.user),
            &format!(
                "Check the password. If it’s right, the server may not let {} sign in from this computer.",
                p.user
            ),
            "Password rejected",
        ),
        ConnectErrorKind::UnknownDatabase => copy(
            if p.engine == Engine::Oracle { ErrorPlace::Checklist } else { ErrorPlace::Database },
            match p.engine {
                Engine::Oracle => format!("The listener doesn’t know “{}”.", p.database),
                _ => format!("There’s no database “{}” on this server.", p.database),
            },
            match p.engine {
                Engine::Oracle => "Check the service name, or try it as a SID.",
                _ => "Check the name, or leave it empty to choose after connecting.",
            },
            "Not found",
        ),
        ConnectErrorKind::TunnelFailed { hop } => copy(
            ErrorPlace::Checklist,
            format!("The tunnel couldn’t reach {hop}."),
            "Check the SSH host and your key.",
            "Failed",
        ),
        ConnectErrorKind::Other => copy(
            ErrorPlace::Checklist,
            e.message.lines().next().unwrap_or("Connecting failed.").to_string(),
            "",
            "Failed",
        ),
    }
}

/// PostgreSQL, MySQL, Oracle (for sentences).
fn engine_product(engine: Engine) -> &'static str {
    engine.label()
}

/// What "Copy details" puts on the clipboard: enough to report the problem,
/// with the server's message verbatim and no password.
pub fn error_details(e: &ConnectError, p: &ConnectionProfile) -> String {
    let stage = match &e.stage {
        Stage::Reach(t) => format!("Reach {t}"),
        Stage::Tunnel(h) => format!("Tunnel via {h}"),
        Stage::Tls => "TLS".into(),
        Stage::SignIn(u) => format!("Sign in as {u}"),
        Stage::Open(d) => format!("Open {d}"),
    };
    let mut out = format!(
        "Jnana {}\nEngine: {}\nTarget: {}\nUser: {}\nTLS: {}\nStep: {stage}\nError: {:?}\n",
        env!("CARGO_PKG_VERSION"),
        p.engine.label(),
        p.target(),
        p.user,
        p.tls_mode.label(),
        e.kind,
    );
    if let Some(ssh) = &p.ssh {
        out.push_str(&format!("SSH: {}\n", ssh.hops().iter().map(|h| h.label()).collect::<Vec<_>>().join(" → ")));
    }
    out.push_str(&format!("Message: {}\n", e.message));
    if !p.password.is_empty() {
        out = out.replace(&p.password, "••••");
    }
    out
}

/// The label of a checklist row.
pub fn stage_label(stage: &Stage, engine: Engine) -> String {
    match stage {
        Stage::Reach(t) => format!("Reach {t}"),
        Stage::Tunnel(h) => format!("Tunnel via {h}"),
        Stage::Tls => "TLS".into(),
        Stage::SignIn(u) => format!("Sign in as {u}"),
        Stage::Open(d) => match engine {
            Engine::MySql => format!("Select {d}"),
            _ => format!("Open {d}"),
        },
    }
}

// ---------------------------------------------------------------------------
// Edit: the Changes list
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub label: &'static str,
    pub old: String,
    pub new: String,
}

fn opt(s: &Option<std::path::PathBuf>) -> String {
    s.as_ref().map(|p| p.display().to_string()).unwrap_or_default()
}

fn auth_label(a: &SshAuth) -> String {
    match a {
        SshAuth::KeyFile(p) => format!("Key file {}", p.display()),
        SshAuth::Agent => "Agent".into(),
        SshAuth::Password => "Password".into(),
    }
}

/// What an edit changes, old → new, in form order. Passwords show as `••••`.
pub fn changes(old: &ConnectionProfile, new: &ConnectionProfile) -> Vec<Change> {
    let mut out = Vec::new();
    let mut push = |label: &'static str, a: String, b: String| {
        if a != b {
            out.push(Change { label, old: a, new: b });
        }
    };
    push("Name", old.name.clone(), new.name.clone());
    push("Environment", environment_label(old.environment).into(), environment_label(new.environment).into());
    push("Host", old.host.clone(), new.host.clone());
    push("Port", old.port.to_string(), new.port.to_string());
    push(if new.engine == Engine::Oracle { "Service" } else { "Database" }, old.database.clone(), new.database.clone());
    push("User", old.user.clone(), new.user.clone());
    if old.password != new.password {
        out.push(Change { label: "Password", old: "••••".into(), new: if new.password.is_empty() { "None".into() } else { "New".into() } });
    }
    let mut push = |label: &'static str, a: String, b: String| {
        if a != b {
            out.push(Change { label, old: a, new: b });
        }
    };
    let ssh = |p: &ConnectionProfile| p.ssh.clone();
    match (ssh(old), ssh(new)) {
        (None, None) => {}
        (None, Some(s)) => push("SSH tunnel", "Off".into(), s.host),
        (Some(s), None) => push("SSH tunnel", s.host, "Off".into()),
        (Some(a), Some(b)) => {
            push("SSH host", a.host.clone(), b.host.clone());
            push("SSH port", a.port.to_string(), b.port.to_string());
            push("SSH user", a.user.clone(), b.user.clone());
            push("SSH sign-in", auth_label(&a.auth), auth_label(&b.auth));
            let hops = |s: &jnana_db::SshTunnel| s.jumps.iter().map(|h| h.label()).collect::<Vec<_>>().join(", ");
            push("Jump hosts", hops(&a), hops(&b));
        }
    }
    push("TLS", old.tls_mode.label().into(), new.tls_mode.label().into());
    push("CA certificate", opt(&old.ca_cert), opt(&new.ca_cert));
    push("Client cert", opt(&old.client_cert), opt(&new.client_cert));
    push("Client key", opt(&old.client_key), opt(&new.client_key));
    let on = |b: bool| if b { "On".to_string() } else { "Off".to_string() };
    push("Read-only", on(old.read_only), on(new.read_only));
    push("Confirm commits", on(old.confirm_commits), on(new.confirm_commits));
    let rows = |n: Option<usize>| n.map(thousands).unwrap_or_else(|| "Default".into());
    push("Row limit", rows(old.row_limit), rows(new.row_limit));
    let t = |d: Option<std::time::Duration>| d.map(timeout_label).unwrap_or_else(|| "None".into());
    push("Timeout", t(old.statement_timeout), t(new.statement_timeout));
    push("Session SQL", old.session_sql.trim().into(), new.session_sql.trim().into());
    push(
        "Password from",
        section_summary(SectionKey::PasswordSource, old, 0),
        section_summary(SectionKey::PasswordSource, new, 0),
    );
    let (a, b) = (&old.engine_settings, &new.engine_settings);
    push("search_path", a.postgres.search_path.clone(), b.postgres.search_path.clone());
    push("App name", a.postgres.application_name.clone(), b.postgres.application_name.clone());
    push("Charset", a.mysql.charset.clone(), b.mysql.charset.clone());
    push("Collation", a.mysql.collation.clone(), b.mysql.collation.clone());
    push("Time zone", a.mysql.time_zone.clone(), b.mysql.time_zone.clone());
    push("sql_mode", a.mysql.sql_mode.clone(), b.mysql.sql_mode.clone());
    let by = |c: &OracleConnectBy| match c {
        OracleConnectBy::Service => "Service name".to_string(),
        OracleConnectBy::Sid => "SID".into(),
        OracleConnectBy::Tns(a) => format!("TNS {a}"),
    };
    push("Connect by", by(&a.oracle.connect_by), by(&b.oracle.connect_by));
    push("Connect as", format!("{:?}", a.oracle.connect_as), format!("{:?}", b.oracle.connect_as));
    push("Wallet", opt(&a.oracle.wallet), opt(&b.oracle.wallet));
    let nls = |n: &Vec<(String, String)>| n.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(", ");
    push("NLS", nls(&a.oracle.nls), nls(&b.oracle.nls));
    push("Tab colour", color_label(old.color).into(), color_label(new.color).into());
    for c in &mut out {
        if c.old.is_empty() {
            c.old = "None".into();
        }
        if c.new.is_empty() {
            c.new = "None".into();
        }
    }
    out
}

/// Splits what was typed in Host: `db:5433`, `[::1]:5432`, `::1`, `db`.
pub fn split_host_port(text: &str) -> Result<(String, Option<u16>), String> {
    let t = text.trim();
    let bad_port = |p: &str| format!("“{p}” isn’t a port. Use a number from 1 to 65535.");
    if let Some(rest) = t.strip_prefix('[') {
        let (host, tail) = rest.split_once(']').ok_or_else(|| "Close the IPv6 address with ].".to_string())?;
        let port = match tail.strip_prefix(':') {
            Some(p) => Some(p.parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(|| bad_port(p))?),
            None => None,
        };
        return Ok((host.to_string(), port));
    }
    if t.matches(':').count() > 1 {
        // A bare IPv6 address.
        return Ok((t.to_string(), None));
    }
    match t.split_once(':') {
        Some((host, p)) => Ok((host.to_string(), Some(p.parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(|| bad_port(p))?))),
        None => Ok((t.to_string(), None)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pg() -> ConnectionProfile {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.host = "db.prod.internal".into();
        p.database = "shop".into();
        p.user = "jnana".into();
        p
    }

    #[test]
    fn names_and_environment() {
        assert_eq!(suggested_name(&pg()), "shop on db.prod.internal");
        let mut p = pg();
        p.database.clear();
        assert_eq!(suggested_name(&p), "db.prod.internal");
        assert_eq!(guess_environment("db.prod.internal"), Some(Environment::Production));
        assert_eq!(guess_environment("localhost"), Some(Environment::Development));
        assert_eq!(guess_environment("db.internal"), None);
    }

    #[test]
    fn previews_mask_the_password() {
        let mut p = pg();
        p.password = "secretpw".into();
        p.tls_mode = TlsMode::Require;
        assert_eq!(preview(&p), "postgres://jnana:••••@db.prod.internal:5432/shop?sslmode=require");
        assert_eq!(copy_string(&p), "postgres://jnana@db.prod.internal:5432/shop?sslmode=require");
        let mut o = ConnectionProfile::new(Engine::Oracle);
        o.user = "jnana".into();
        o.password = "x".into();
        o.engine_settings.oracle.connect_by = OracleConnectBy::Tns("NFSPROD".into());
        assert_eq!(preview(&o), "oracle://jnana:••••@NFSPROD");
    }

    #[test]
    fn summarises_advanced_options() {
        let mut p = pg();
        assert_eq!(advanced_summary(&p), "None");
        p.tls_mode = TlsMode::Require;
        assert_eq!(advanced_summary(&p), "TLS required");
        p.ssh = Some(jnana_db::SshTunnel::new("bastion.nfs.internal", "deploy"));
        p.tls_mode = TlsMode::VerifyFull;
        p.read_only = true;
        assert_eq!(advanced_summary(&p), "SSH via bastion · TLS full · Read-only");
        assert_eq!(advanced_summary(&ConnectionProfile::new(Engine::MySql)), "TLS preferred · utf8mb4");
        assert_eq!(advanced_summary(&ConnectionProfile::new(Engine::Oracle)), "Session defaults");
        p.row_limit = Some(10_000);
        assert_eq!(section_summary(SectionKey::Safety, &p, 0), "Read-only · 10,000 rows");
        assert_eq!(section_summary(SectionKey::Tls, &p, 0), "Required · verify full");
        assert_eq!(section_summary(SectionKey::Ssh, &p, 0), "Via bastion.nfs.internal");
    }

    #[test]
    fn explains_errors_where_they_belong() {
        let p = pg();
        let e = ConnectError {
            stage: Stage::Reach("db.prod.internal:5432".into()),
            kind: ConnectErrorKind::Unreachable,
            message: "timed out".into(),
            fix: None,
        };
        let c = error_copy(&e, &p);
        assert_eq!((c.place, c.title.as_str(), c.offer_save), (ErrorPlace::Host, "Can’t reach db.prod.internal:5432.", true));
        let mut local = pg();
        local.host = "localhost".into();
        local.port = 5433;
        let e = ConnectError {
            stage: Stage::Reach("localhost:5433".into()),
            kind: ConnectErrorKind::PortClosed { suggest_port: Some(5432) },
            message: "refused".into(),
            fix: Some(Fix::UsePort(5432)),
        };
        let c = error_copy(&e, &local);
        assert_eq!(c.title, "Nothing answers on localhost:5433.");
        assert_eq!(c.body, "Is the server running? PostgreSQL usually listens on 5432.");
        assert_eq!(c.fix.map(|f| f.1).as_deref(), Some("Use port 5432 and retry"));
        let e = ConnectError { stage: Stage::SignIn("jnana".into()), kind: ConnectErrorKind::AuthFailed, message: String::new(), fix: None };
        assert_eq!(error_copy(&e, &p).title, "Rejected for user jnana.");
    }

    #[test]
    fn details_never_hold_the_password() {
        let mut p = pg();
        p.password = "hunter2".into();
        let e = ConnectError { stage: Stage::SignIn("jnana".into()), kind: ConnectErrorKind::Other, message: "bad hunter2".into(), fix: None };
        let d = error_details(&e, &p);
        assert!(!d.contains("hunter2"), "{d}");
        assert!(d.contains("Message: bad ••••"));
    }

    #[test]
    fn lists_changes() {
        let mut old = pg();
        old.ssh = Some(jnana_db::SshTunnel::new("bastion.nfs.internal", "deploy"));
        let mut new = old.clone();
        new.ssh.as_mut().unwrap().host = "bastion-2.nfs.internal".into();
        assert_eq!(
            changes(&old, &new),
            vec![Change { label: "SSH host", old: "bastion.nfs.internal".into(), new: "bastion-2.nfs.internal".into() }]
        );
        assert!(changes(&old, &old).is_empty());
    }

    #[test]
    fn reads_hosts_rows_and_timeouts() {
        assert_eq!(split_host_port("db:5433").unwrap(), ("db".into(), Some(5433)));
        assert_eq!(split_host_port("[::1]:5432").unwrap(), ("::1".into(), Some(5432)));
        assert_eq!(split_host_port("::1").unwrap(), ("::1".into(), None));
        assert!(split_host_port("db:x").is_err());
        assert_eq!(parse_row_limit("10,000").unwrap(), Some(10_000));
        assert_eq!(parse_timeout("30 s").unwrap(), Some(std::time::Duration::from_secs(30)));
        assert_eq!(parse_timeout("2 min").unwrap(), Some(std::time::Duration::from_secs(120)));
        assert_eq!(timeout_label(std::time::Duration::from_secs(30)), "30 s");
        assert!(parse_timeout("soon").is_err());
    }
}
