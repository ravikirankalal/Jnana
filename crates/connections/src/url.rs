//! Connection URLs (`postgres://user:pass@host:5432/db`).
//!
//! Local stand-in for `ConnectionProfile::from_url` / `to_url` (D13 in the db
//! crate); call sites go through these two functions so the switch is local.

use jnana_db::{ConnectionProfile, Engine};

/// Parses a connection URL into a new profile. The error text is shown verbatim.
pub fn from_url(url: &str) -> Result<ConnectionProfile, String> {
    let url = url.trim();
    let Some((scheme, rest)) = url.split_once("://") else {
        return Err("Missing scheme: start with postgres://, mysql:// or oracle://".into());
    };
    let engine = match scheme.to_ascii_lowercase().as_str() {
        "postgres" | "postgresql" => Engine::Postgres,
        "mysql" | "mariadb" => Engine::MySql,
        "oracle" => Engine::Oracle,
        other => return Err(format!("Unknown scheme “{other}”: use postgres, mysql or oracle")),
    };
    let mut p = ConnectionProfile::new(engine);
    let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (auth, hostpart) = match rest.rsplit_once('@') {
        Some((a, h)) => (a, h),
        None => ("", rest),
    };
    if !auth.is_empty() {
        let (user, pass) = auth.split_once(':').unwrap_or((auth, ""));
        p.user = user.into();
        p.password = pass.into();
    }
    let (hostport, db) = hostpart.split_once('/').unwrap_or((hostpart, ""));
    let (host, port) = if let Some(stripped) = hostport.strip_prefix('[') {
        let (h, after) = stripped.split_once(']').ok_or("Unclosed “[” in the host")?;
        (h, after.strip_prefix(':').unwrap_or(""))
    } else {
        hostport.split_once(':').unwrap_or((hostport, ""))
    };
    if host.is_empty() {
        return Err("Missing host after “://”".into());
    }
    p.host = host.into();
    if !port.is_empty() {
        p.port = port.parse().map_err(|_| format!("Invalid port “{port}”: use a number from 1 to 65535"))?;
    }
    p.database = db.into();
    p.tls = query.split('&').any(|kv| matches!(kv, "sslmode=require" | "ssl=true" | "tls=true"));
    Ok(p)
}

/// Formats a profile as a URL; the password only when asked for.
pub fn to_url(p: &ConnectionProfile, include_password: bool) -> String {
    let scheme = match p.engine {
        Engine::Postgres => "postgres",
        Engine::MySql => "mysql",
        Engine::Oracle => "oracle",
    };
    let auth = match (p.user.is_empty(), include_password && !p.password.is_empty()) {
        (true, _) => String::new(),
        (false, true) => format!("{}:{}@", p.user, p.password),
        (false, false) => format!("{}@", p.user),
    };
    let host = if p.host.contains(':') { format!("[{}]", p.host) } else { p.host.clone() };
    let db = if p.database.is_empty() { String::new() } else { format!("/{}", p.database) };
    format!("{scheme}://{auth}{host}:{}{db}", p.port)
}

/// Example URL for an engine, used as the placeholder.
pub fn example(engine: Engine) -> &'static str {
    match engine {
        Engine::Postgres => "postgres://user@localhost:5432/shop",
        Engine::MySql => "mysql://root@localhost:3306/shop",
        Engine::Oracle => "oracle://system@localhost:1521/FREEPDB1",
    }
}
