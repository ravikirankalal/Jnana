//! Adapter for the phase 3 `jnana-db` APIs the dialog needs and the core owner
//! is still building: `parse::connection_string`, `discover::local`,
//! `tns::aliases`, `Connection::connect_staged` (with `Stage`, `ConnectError`,
//! `Fix`), `list_databases` / `list_schemas` and `test_tunnel`.
//!
//! Each item mirrors the contract in `docs/PHASE3.md` by name and shape, so
//! swapping one for the real API is a re-export here and nothing else in the
//! crate changes. Until then these are small, honest stand-ins: a text parser,
//! a TCP probe of the default ports plus `docker ps`, a `tnsnames.ora` reader,
//! and a connect that times the TCP reach itself and classifies the driver's
//! error. None of them logs a password.

use std::net::{SocketAddr, TcpStream, ToSocketAddrs as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use jnana_db::{ActivityLog, Connection, ConnectionProfile, Engine, OracleConnectBy, Outcome, SshTunnel, TlsMode};

// ---------------------------------------------------------------------------
// parse::connection_string
// ---------------------------------------------------------------------------

/// What a pasted connection string said. Fields it did not mention are empty
/// (`port` is `None`), so the form keeps its own values for them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParsedConnection {
    pub engine: Option<Engine>,
    pub host: String,
    pub port: Option<u16>,
    /// Database (PostgreSQL, MySQL) or Oracle service name / SID.
    pub database: String,
    pub user: String,
    pub password: String,
    pub tls_mode: Option<TlsMode>,
    /// Oracle: `database` is a SID (`host:port:SID`).
    pub oracle_sid: bool,
    /// Short facts worth showing, e.g. "TLS required".
    pub notes: Vec<String>,
}

impl ParsedConnection {
    /// Writes what the string said into `profile`, leaving the rest alone.
    pub fn apply(&self, profile: &mut ConnectionProfile) {
        if let Some(engine) = self.engine {
            profile.engine = engine;
        }
        if !self.host.is_empty() {
            profile.host = self.host.clone();
        }
        profile.port = self.port.unwrap_or(profile.engine.default_port());
        profile.database = self.database.clone();
        if !self.user.is_empty() {
            profile.user = self.user.clone();
        }
        profile.password = self.password.clone();
        profile.tls_mode = self.tls_mode.unwrap_or(TlsMode::default_for(profile.engine));
        if profile.engine == Engine::Oracle {
            profile.engine_settings.oracle.connect_by =
                if self.oracle_sid { OracleConnectBy::Sid } else { OracleConnectBy::Service };
        }
    }
}

/// Reads a URL (postgres, mysql, mariadb, oracle), a JDBC string, a `psql` or
/// `mysql` command line, a `.env` line (`DATABASE_URL=…`) or Oracle EZConnect.
/// The error is a sentence for the user.
pub fn connection_string(text: &str) -> Result<ParsedConnection, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("Paste a connection string.".into());
    }
    // A `.env` line: KEY=value, optionally `export`ed and quoted.
    if let Some(value) = env_value(text) {
        return connection_string(value);
    }
    let lower = text.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("jdbc:") {
        return jdbc(&text[5..], rest);
    }
    if text.contains("://") {
        return url(text);
    }
    let words = shell_words(text);
    if let Some(first) = words.iter().position(|w| !w.contains('=')) {
        let program = Path::new(&words[first]).file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let env: Vec<&String> = words[..first].iter().collect();
        match program {
            "psql" | "pg_dump" | "pgcli" => return psql(&words[first + 1..], &env),
            "mysql" | "mariadb" | "mysqldump" | "mycli" => return mysql(&words[first + 1..], &env, program == "mariadb"),
            "sqlplus" | "sql" => {
                if let Some(target) = words.get(first + 1) {
                    return ezconnect(target);
                }
            }
            _ => {}
        }
    }
    if !text.contains(char::is_whitespace) && text.contains('/') {
        return ezconnect(text);
    }
    Err("Jnana couldn’t read this. Paste a URL such as postgres://user@host:5432/db, a JDBC string, a psql or mysql command, or a .env line.".into())
}

fn env_value(text: &str) -> Option<&str> {
    let line = text.strip_prefix("export ").unwrap_or(text).trim();
    let (key, value) = line.split_once('=')?;
    let key = key.trim();
    if key.is_empty() || !key.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') {
        return None;
    }
    let value = value.trim();
    let value = value
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
        .unwrap_or(value);
    Some(value)
}

fn note_tls(p: &mut ParsedConnection) {
    if p.tls_mode.is_some_and(|m| m.requires_tls()) {
        p.notes.push("TLS required".into());
    }
}

fn url(text: &str) -> Result<ParsedConnection, String> {
    let profile = ConnectionProfile::from_url(text).map_err(|e| format!("{e:#}"))?;
    let explicit_port = explicit_port(text);
    let query = text.split_once('?').map(|(_, q)| q).unwrap_or("");
    let mut p = ParsedConnection {
        engine: Some(profile.engine),
        host: profile.host.clone(),
        port: explicit_port.or(Some(profile.port)),
        database: profile.database.clone(),
        user: profile.user.clone(),
        password: profile.password.clone(),
        tls_mode: tls_param(profile.engine, query).or_else(|| profile.tls_mode.requires_tls().then_some(profile.tls_mode)),
        ..Default::default()
    };
    // JDBC-style credentials in the query.
    for (k, v) in query_pairs(query) {
        match k.as_str() {
            "user" if p.user.is_empty() => p.user = v,
            "password" if p.password.is_empty() => p.password = v,
            _ => {}
        }
    }
    note_tls(&mut p);
    Ok(p)
}

/// The port written in a URL's authority, if any.
fn explicit_port(text: &str) -> Option<u16> {
    let rest = text.split_once("://")?.1;
    let authority = rest.split(['/', '?']).next()?;
    let hostport = authority.rsplit_once('@').map(|(_, h)| h).unwrap_or(authority);
    let port = if let Some(end) = hostport.find(']') { hostport[end + 1..].strip_prefix(':')? } else { hostport.rsplit_once(':')?.1 };
    port.parse().ok()
}

fn tls_param(engine: Engine, query: &str) -> Option<TlsMode> {
    for (k, v) in query_pairs(query) {
        let v = v.to_ascii_lowercase();
        let mode = match (k.as_str(), v.as_str()) {
            ("sslmode", "disable") | ("ssl-mode", "disabled") | ("ssl", "false") => Some(TlsMode::Off),
            ("sslmode", "allow" | "prefer") | ("ssl-mode", "preferred") => Some(TlsMode::Prefer),
            ("sslmode", "require") | ("ssl-mode", "required") | ("ssl", "true") | ("usessl", "true") => Some(TlsMode::Require),
            ("sslmode", "verify-ca") | ("ssl-mode", "verify_ca") => Some(TlsMode::VerifyCa),
            ("sslmode", "verify-full") | ("ssl-mode", "verify_identity") => Some(TlsMode::VerifyFull),
            _ => None,
        };
        if mode.is_some() {
            return mode;
        }
    }
    let _ = engine;
    None
}

fn query_pairs(query: &str) -> Vec<(String, String)> {
    query
        .split(['&', ';'])
        .filter_map(|pair| {
            let (k, v) = pair.split_once('=')?;
            Some((k.trim().to_ascii_lowercase(), percent_decode(v.trim())))
        })
        .collect()
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(b) = u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or(""), 16)
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `jdbc:postgresql://…`, `jdbc:mysql://…`, `jdbc:mariadb://…`,
/// `jdbc:oracle:thin:[user/pass]@host:port/service` (or `:SID`, or `@//host…`).
fn jdbc(original: &str, lower: &str) -> Result<ParsedConnection, String> {
    if let Some(rest) = lower.strip_prefix("oracle:thin:") {
        let rest = &original[original.len() - rest.len()..];
        return ezconnect(rest);
    }
    if lower.starts_with("postgresql://") || lower.starts_with("mysql://") || lower.starts_with("mariadb://") {
        return url(original);
    }
    Err("Jnana reads JDBC strings for PostgreSQL, MySQL, MariaDB and Oracle thin.".into())
}

/// Oracle EZConnect: `[user[/password]@][//]host[:port]/service` or `host:port:SID`.
fn ezconnect(text: &str) -> Result<ParsedConnection, String> {
    let mut p = ParsedConnection { engine: Some(Engine::Oracle), ..Default::default() };
    let mut rest = text.trim();
    if let Some((creds, target)) = rest.rsplit_once('@') {
        let (user, pass) = creds.split_once('/').unwrap_or((creds, ""));
        p.user = user.to_string();
        p.password = pass.to_string();
        rest = target;
    }
    let rest = rest.strip_prefix("//").unwrap_or(rest);
    let (hostport, service) = match rest.split_once('/') {
        Some((hp, svc)) => (hp, svc.split(['/', '?']).next().unwrap_or(svc).to_string()),
        None => {
            // host:port:SID
            let parts: Vec<&str> = rest.split(':').collect();
            match parts.as_slice() {
                [host, port, sid] if port.parse::<u16>().is_ok() => {
                    p.oracle_sid = true;
                    p.host = host.to_string();
                    p.port = port.parse().ok();
                    p.database = sid.to_string();
                    return Ok(p);
                }
                _ => return Err("Use host:port/service, or user@host:port/service.".into()),
            }
        }
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, port)) => (h, Some(port.parse::<u16>().map_err(|_| format!("“{port}” isn’t a port number."))?)),
        None => (hostport, None),
    };
    if host.is_empty() {
        return Err("The connection string has no host.".into());
    }
    p.host = host.trim_matches(['[', ']']).to_string();
    p.port = port;
    p.database = service;
    Ok(p)
}

/// `psql -h host -p port -U user -d db`, long forms, `PGPASSWORD=…` before it,
/// a URL argument, or positional `dbname [user]`.
fn psql(args: &[String], env: &[&String]) -> Result<ParsedConnection, String> {
    let mut p = ParsedConnection { engine: Some(Engine::Postgres), ..Default::default() };
    for e in env {
        if let Some(v) = e.strip_prefix("PGPASSWORD=") {
            p.password = v.to_string();
        } else if let Some(v) = e.strip_prefix("PGSSLMODE=") {
            p.tls_mode = tls_param(Engine::Postgres, &format!("sslmode={v}"));
        }
    }
    let mut positional = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        let mut take = |short: &str, long: &str| -> Option<String> {
            if a == short || a == long {
                i += 1;
                return args.get(i).cloned();
            }
            if let Some(v) = a.strip_prefix(&format!("{long}=")) {
                return Some(v.to_string());
            }
            if short.len() == 2 && a.starts_with(short) && a.len() > 2 && !a.starts_with("--") {
                return Some(a[2..].to_string());
            }
            None
        };
        if let Some(v) = take("-h", "--host") {
            p.host = v;
        } else if let Some(v) = take("-p", "--port") {
            p.port = Some(v.parse().map_err(|_| format!("“{v}” isn’t a port number."))?);
        } else if let Some(v) = take("-U", "--username") {
            p.user = v;
        } else if let Some(v) = take("-d", "--dbname") {
            if v.contains("://") || v.contains('=') {
                merge(&mut p, conninfo(&v)?);
            } else {
                p.database = v;
            }
        } else if a.starts_with('-') {
            // Flags without a value (-w, -W, -X, …) are ignored.
        } else {
            positional.push(a.clone());
        }
        i += 1;
    }
    let mut positional = positional.into_iter();
    if let Some(first) = positional.next() {
        if first.contains("://") || first.contains('=') {
            merge(&mut p, conninfo(&first)?);
        } else if p.database.is_empty() {
            p.database = first;
        }
    }
    if let Some(user) = positional.next()
        && p.user.is_empty()
    {
        p.user = user;
    }
    if p.host.is_empty() && p.database.is_empty() && p.user.is_empty() {
        return Err("This psql command names no host, database or user.".into());
    }
    note_tls(&mut p);
    Ok(p)
}

/// A libpq connection string: a URL or `key=value` pairs.
fn conninfo(text: &str) -> Result<ParsedConnection, String> {
    if text.contains("://") {
        return url(text);
    }
    let mut p = ParsedConnection { engine: Some(Engine::Postgres), ..Default::default() };
    for word in shell_words(text) {
        let Some((k, v)) = word.split_once('=') else { continue };
        match k {
            "host" | "hostaddr" => p.host = v.to_string(),
            "port" => p.port = v.parse().ok(),
            "dbname" => p.database = v.to_string(),
            "user" => p.user = v.to_string(),
            "password" => p.password = v.to_string(),
            "sslmode" => p.tls_mode = tls_param(Engine::Postgres, &format!("sslmode={v}")),
            _ => {}
        }
    }
    Ok(p)
}

fn merge(into: &mut ParsedConnection, from: ParsedConnection) {
    if from.engine.is_some() {
        into.engine = from.engine;
    }
    for (a, b) in [
        (&mut into.host, from.host),
        (&mut into.database, from.database),
        (&mut into.user, from.user),
        (&mut into.password, from.password),
    ] {
        if !b.is_empty() {
            *a = b;
        }
    }
    into.port = from.port.or(into.port);
    into.tls_mode = from.tls_mode.or(into.tls_mode);
}

/// `mysql -h host -P port -u user -pSECRET db`, long forms, `MYSQL_PWD=…`.
/// A bare `-p` asks for the password, so none is taken.
fn mysql(args: &[String], env: &[&String], mariadb: bool) -> Result<ParsedConnection, String> {
    let _ = mariadb;
    let mut p = ParsedConnection { engine: Some(Engine::MySql), ..Default::default() };
    for e in env {
        if let Some(v) = e.strip_prefix("MYSQL_PWD=") {
            p.password = v.to_string();
        }
    }
    let mut positional = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let next = |i: &mut usize| -> Option<String> {
            *i += 1;
            args.get(*i).cloned()
        };
        if a == "-h" || a == "--host" {
            p.host = next(&mut i).unwrap_or_default();
        } else if let Some(v) = a.strip_prefix("--host=") {
            p.host = v.into();
        } else if let Some(v) = a.strip_prefix("-h").filter(|v| !v.is_empty() && !a.starts_with("--")) {
            p.host = v.into();
        } else if a == "-P" || a == "--port" {
            let v = next(&mut i).unwrap_or_default();
            p.port = Some(v.parse().map_err(|_| format!("“{v}” isn’t a port number."))?);
        } else if let Some(v) = a.strip_prefix("--port=").or_else(|| a.strip_prefix("-P").filter(|v| !v.is_empty())) {
            p.port = Some(v.parse().map_err(|_| format!("“{v}” isn’t a port number."))?);
        } else if a == "-u" || a == "--user" {
            p.user = next(&mut i).unwrap_or_default();
        } else if let Some(v) = a.strip_prefix("--user=").or_else(|| a.strip_prefix("-u").filter(|v| !v.is_empty() && !a.starts_with("--"))) {
            p.user = v.into();
        } else if let Some(v) = a.strip_prefix("--password=") {
            p.password = v.into();
        } else if let Some(v) = a.strip_prefix("-p").filter(|v| !v.is_empty() && !a.starts_with("--")) {
            p.password = v.into();
        } else if a == "-D" || a == "--database" {
            p.database = next(&mut i).unwrap_or_default();
        } else if let Some(v) = a.strip_prefix("--database=") {
            p.database = v.into();
        } else if let Some(v) = a.strip_prefix("--ssl-mode=") {
            p.tls_mode = tls_param(Engine::MySql, &format!("ssl-mode={v}"));
        } else if a.starts_with('-') {
            // -p alone (prompt), --protocol, … carry nothing the form needs.
        } else {
            positional.push(a.to_string());
        }
        i += 1;
    }
    if p.database.is_empty()
        && let Some(db) = positional.into_iter().next()
    {
        p.database = db;
    }
    if p.host.is_empty() && p.database.is_empty() && p.user.is_empty() {
        return Err("This mysql command names no host, database or user.".into());
    }
    note_tls(&mut p);
    Ok(p)
}

/// Splits like a POSIX shell: whitespace separates, quotes group, `\` escapes.
fn shell_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let mut chars = text.chars();
    let mut quote: Option<char> = None;
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('"'), '\\') => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            (Some(_), c) => cur.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                in_word = true;
            }
            (None, '\\') => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                    in_word = true;
                }
            }
            (None, c) if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            (None, c) => {
                cur.push(c);
                in_word = true;
            }
        }
    }
    if in_word {
        words.push(cur);
    }
    words
}

// ---------------------------------------------------------------------------
// discover::local
// ---------------------------------------------------------------------------

/// A database found on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub engine: Engine,
    /// "PostgreSQL", "MySQL", "MariaDB", "Oracle Free".
    pub product: String,
    pub version: Option<String>,
    pub host: String,
    pub port: u16,
    /// A database or service to start with (`FREEPDB1`), when known.
    pub database: Option<String>,
    /// The Docker container it runs in.
    pub container: Option<String>,
}

/// The ports [`local`] probes, in the order shown.
pub const LOCAL_PORTS: [(Engine, u16); 3] = [(Engine::Postgres, 5432), (Engine::MySql, 3306), (Engine::Oracle, 1521)];

/// Probes localhost on the default ports and, when the docker CLI exists,
/// `docker ps` (each with a short timeout). Blocking: run it off the UI thread.
pub fn local() -> Vec<Found> {
    let mut found: Vec<Found> = Vec::new();
    for (engine, port) in LOCAL_PORTS {
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(400)) else { continue };
        let (product, version) = match engine {
            Engine::MySql => mysql_greeting(&mut stream).unwrap_or_else(|| ("MySQL".into(), None)),
            Engine::Postgres => ("PostgreSQL".into(), None),
            Engine::Oracle => ("Oracle".into(), None),
        };
        found.push(Found { engine, product, version, host: "localhost".into(), port, database: None, container: None });
    }
    for c in docker_containers() {
        match found.iter_mut().find(|f| f.port == c.port) {
            Some(f) => {
                f.container = c.container.clone();
                if f.version.is_none() {
                    f.version = c.version.clone();
                }
                if c.engine == Engine::Oracle || f.product == "MySQL" {
                    f.product = c.product.clone();
                }
                f.database = f.database.take().or(c.database.clone());
            }
            None => found.push(c),
        }
    }
    found
}

/// MySQL and MariaDB greet before any sign-in: protocol 10, then the version.
fn mysql_greeting(stream: &mut TcpStream) -> Option<(String, Option<String>)> {
    use std::io::Read as _;
    stream.set_read_timeout(Some(Duration::from_millis(400))).ok()?;
    let mut buf = [0u8; 128];
    let n = stream.read(&mut buf).ok()?;
    if n < 6 || buf[4] != 10 {
        return None;
    }
    let end = buf[5..n].iter().position(|b| *b == 0)? + 5;
    let raw = std::str::from_utf8(&buf[5..end]).ok()?;
    let mariadb = raw.to_ascii_lowercase().contains("mariadb");
    let raw = raw.trim_start_matches("5.5.5-");
    let version: String = raw.split(['-', '+']).next().unwrap_or(raw).to_string();
    Some((if mariadb { "MariaDB".into() } else { "MySQL".into() }, Some(short_version(&version))))
}

/// `16.4.2` → `16.4`.
fn short_version(v: &str) -> String {
    v.split('.').take(2).collect::<Vec<_>>().join(".")
}

fn docker_containers() -> Vec<Found> {
    let Some(out) = run_with_timeout(
        "docker",
        &["ps", "--format", "{{.Names}}\t{{.Image}}\t{{.Ports}}"],
        Duration::from_secs(2),
    ) else {
        return Vec::new();
    };
    out.lines().filter_map(docker_line).collect()
}

fn docker_line(line: &str) -> Option<Found> {
    let mut cols = line.split('\t');
    let (name, image, ports) = (cols.next()?, cols.next()?, cols.next().unwrap_or(""));
    let img = image.to_ascii_lowercase();
    let (engine, product, inner) = if img.contains("postgres") || img.contains("postgis") || img.contains("timescale") {
        (Engine::Postgres, "PostgreSQL", 5432)
    } else if img.contains("mariadb") {
        (Engine::MySql, "MariaDB", 3306)
    } else if img.contains("mysql") || img.contains("percona") {
        (Engine::MySql, "MySQL", 3306)
    } else if img.contains("oracle") {
        (Engine::Oracle, if img.contains("free") { "Oracle Free" } else { "Oracle" }, 1521)
    } else {
        return None;
    };
    // "0.0.0.0:1521->1521/tcp, :::1521->1521/tcp"
    let port = ports.split(',').find_map(|p| {
        let (outer, to) = p.trim().split_once("->")?;
        (to.split('/').next()?.parse::<u16>().ok()? == inner).then(|| outer.rsplit(':').next()?.parse::<u16>().ok())?
    })?;
    let tag = image.rsplit_once(':').map(|(_, t)| t).filter(|t| t.chars().next().is_some_and(|c| c.is_ascii_digit()));
    Some(Found {
        engine,
        product: product.into(),
        version: tag.map(|t| t.split('-').next().unwrap_or(t).to_string()),
        host: "localhost".into(),
        port,
        database: (engine == Engine::Oracle && img.contains("free")).then(|| "FREEPDB1".into()),
        container: Some(name.to_string()),
    })
}

/// Runs a program and returns its stdout, or `None` if it is missing, fails or
/// takes longer than `timeout` (then it is killed).
fn run_with_timeout(program: &str, args: &[&str], timeout: Duration) -> Option<String> {
    use std::process::{Command, Stdio};
    let mut child = Command::new(program).args(args).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let started = Instant::now();
    loop {
        match child.try_wait().ok()? {
            Some(status) if status.success() => break,
            Some(_) => return None,
            None if started.elapsed() > timeout => {
                let _ = child.kill();
                return None;
            }
            None => std::thread::sleep(Duration::from_millis(25)),
        }
    }
    let mut out = String::new();
    use std::io::Read as _;
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    Some(out)
}

// ---------------------------------------------------------------------------
// tns::aliases
// ---------------------------------------------------------------------------

/// One alias of `tnsnames.ora`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TnsAlias {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub service: String,
}

impl TnsAlias {
    /// `host:port/service`.
    pub fn address(&self) -> String {
        format!("{}:{}/{}", self.host, self.port, self.service)
    }
}

/// The `tnsnames.ora` Jnana reads: `path`, else `$TNS_ADMIN/tnsnames.ora`,
/// else `~/oracle/network/admin/tnsnames.ora`.
pub fn tnsnames_path(path: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = path {
        return Some(p.to_path_buf());
    }
    if let Some(dir) = std::env::var_os("TNS_ADMIN").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir).join("tnsnames.ora"));
    }
    dirs_home().map(|h| h.join("oracle/network/admin/tnsnames.ora"))
}

fn dirs_home() -> Option<PathBuf> {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from)
}

/// `~/…` for a path under the home folder, for display.
pub fn tilde(path: &Path) -> String {
    match dirs_home().and_then(|h| path.strip_prefix(&h).ok().map(Path::to_path_buf)) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// The aliases in `tnsnames.ora` (see [`tnsnames_path`]); empty when there is none.
pub fn aliases(path: Option<&Path>) -> Vec<TnsAlias> {
    let Some(path) = tnsnames_path(path) else { return Vec::new() };
    std::fs::read_to_string(path).map(|text| parse_tnsnames(&text)).unwrap_or_default()
}

pub fn parse_tnsnames(text: &str) -> Vec<TnsAlias> {
    let text: String = text.lines().map(|l| l.split('#').next().unwrap_or("")).collect::<Vec<_>>().join("\n");
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        // Names up to '=' at depth 0.
        let Some(eq) = text[i..].find('=').map(|e| e + i) else { break };
        let names: Vec<String> = text[i..eq]
            .split(',')
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty() && !n.contains(['(', ')']))
            .collect();
        let Some(open) = text[eq..].find('(').map(|o| o + eq) else { break };
        let mut depth = 0usize;
        let mut end = open;
        for (j, b) in bytes.iter().enumerate().skip(open) {
            match b {
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = j;
                        break;
                    }
                }
                _ => {}
            }
        }
        if end == open {
            break;
        }
        let body = &text[open..=end];
        let get = |key: &str| -> Option<String> {
            let upper = body.to_ascii_uppercase();
            let at = upper.find(&format!("({key}"))?;
            let rest = &body[at + key.len() + 1..];
            let rest = rest.trim_start().strip_prefix('=')?;
            Some(rest.split(')').next()?.trim().to_string())
        };
        if let (Some(host), Some(service)) = (get("HOST"), get("SERVICE_NAME").or_else(|| get("SID"))) {
            let port = get("PORT").and_then(|p| p.parse().ok()).unwrap_or(1521);
            for name in names {
                out.push(TnsAlias { name, host: host.clone(), port, service: service.clone() });
            }
        }
        i = end + 1;
    }
    out
}

// ---------------------------------------------------------------------------
// Connection::connect_staged
// ---------------------------------------------------------------------------

/// One step of connecting, in order: reach the host, each tunnel hop, TLS,
/// sign in, open the database.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Stage {
    Reach(String),
    Tunnel(String),
    Tls,
    SignIn(String),
    Open(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StageState {
    Running,
    /// Done, with a short detail ("8 ms", "Verified").
    Done(String),
    Failed(String),
    Skipped(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectErrorKind {
    Unreachable,
    PortClosed { suggest_port: Option<u16> },
    TlsRequired,
    TlsVerify,
    AuthFailed,
    UnknownDatabase,
    TunnelFailed { hop: String },
    Timeout,
    Other,
}

/// A fix the dialog can apply and retry with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fix {
    UsePort(u16),
    EnableTls,
    EditSsh,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectError {
    pub stage: Stage,
    pub kind: ConnectErrorKind,
    /// The server's or the network's message, verbatim (never a password).
    pub message: String,
    pub fix: Option<Fix>,
}

/// The stages `profile` goes through, in order, for the checklist.
pub fn stages(profile: &ConnectionProfile) -> Vec<Stage> {
    let mut out = Vec::new();
    if let Some(ssh) = &profile.ssh {
        for hop in ssh.hops() {
            out.push(Stage::Tunnel(format!("{}:{}", hop.host, hop.port)));
        }
    }
    out.push(Stage::Reach(reach_target(profile)));
    out.push(Stage::Tls);
    out.push(Stage::SignIn(profile.user.clone()));
    if let Some(open) = open_target(profile) {
        out.push(Stage::Open(open));
    }
    out
}

fn reach_target(profile: &ConnectionProfile) -> String {
    match &profile.engine_settings.oracle.connect_by {
        OracleConnectBy::Tns(alias) if profile.engine == Engine::Oracle => alias.clone(),
        _ => format!("{}:{}", host_label(&profile.host), profile.port),
    }
}

fn host_label(host: &str) -> String {
    if host.contains(':') { format!("[{host}]") } else { host.to_string() }
}

/// What the last stage opens: the database, or nothing to open (MySQL
/// without a database picks one after connecting).
fn open_target(profile: &ConnectionProfile) -> Option<String> {
    match profile.engine {
        Engine::Postgres => Some(if profile.database.is_empty() { "postgres".into() } else { profile.database.clone() }),
        Engine::MySql => (!profile.database.is_empty()).then(|| profile.database.clone()),
        Engine::Oracle => match &profile.engine_settings.oracle.connect_by {
            OracleConnectBy::Tns(alias) => Some(alias.clone()),
            _ => Some(profile.database.clone()),
        },
    }
}

/// Connects step by step, reporting each stage to `progress`. A PostgreSQL
/// profile without a database opens `postgres`, so the databases can be listed.
pub async fn connect_staged(
    mut profile: ConnectionProfile,
    log: ActivityLog,
    progress: impl Fn(Stage, StageState) + Send + Sync + 'static,
) -> Result<Arc<Connection>, ConnectError> {
    let plan = stages(&profile);
    let tls_stage = |profile: &ConnectionProfile| match profile.tls_mode {
        TlsMode::VerifyCa | TlsMode::VerifyFull => "Verified",
        TlsMode::Require => "Encrypted",
        TlsMode::Prefer => "Preferred",
        TlsMode::Off => "Off",
    };
    // Tunnel hops: each must answer on its SSH port.
    if let Some(ssh) = profile.ssh.clone() {
        for hop in ssh.hops() {
            let stage = Stage::Tunnel(format!("{}:{}", hop.host, hop.port));
            progress(stage.clone(), StageState::Running);
            match reach(&hop.host, hop.port).await {
                Ok(ms) => progress(stage, StageState::Done(ms)),
                Err((_, detail, message)) => {
                    progress(stage.clone(), StageState::Failed(detail));
                    return Err(ConnectError {
                        stage,
                        kind: ConnectErrorKind::TunnelFailed { hop: hop.host.clone() },
                        message,
                        fix: Some(Fix::EditSsh),
                    });
                }
            }
        }
        progress(Stage::Reach(reach_target(&profile)), StageState::Skipped("Through the tunnel".into()));
    } else if !matches!(profile.engine_settings.oracle.connect_by, OracleConnectBy::Tns(_)) || profile.engine != Engine::Oracle {
        let stage = Stage::Reach(reach_target(&profile));
        progress(stage.clone(), StageState::Running);
        match reach(&profile.host, profile.port).await {
            Ok(ms) => progress(stage, StageState::Done(ms)),
            Err((kind, detail, message)) => {
                progress(stage.clone(), StageState::Failed(detail));
                // A closed port that isn't the engine's default: offer the default.
                let default = profile.engine.default_port();
                let kind = match kind {
                    ConnectErrorKind::PortClosed { .. } => {
                        ConnectErrorKind::PortClosed { suggest_port: (profile.port != default).then_some(default) }
                    }
                    k => k,
                };
                let fix = match &kind {
                    ConnectErrorKind::PortClosed { suggest_port: Some(p) } => Some(Fix::UsePort(*p)),
                    _ => None,
                };
                return Err(ConnectError { stage, kind, message, fix });
            }
        }
    }
    let tls_off = profile.tls_mode == TlsMode::Off;
    if tls_off {
        progress(Stage::Tls, StageState::Skipped("Off".into()));
    }
    let sign_in = Stage::SignIn(profile.user.clone());
    progress(sign_in.clone(), StageState::Running);
    if profile.engine == Engine::Postgres && profile.database.is_empty() {
        profile.database = "postgres".into();
    }
    let started = Instant::now();
    let opened = Connection::open(profile.clone(), log).await;
    let elapsed = started.elapsed();
    match opened {
        Ok(conn) => {
            if !tls_off {
                progress(Stage::Tls, StageState::Done(tls_stage(&profile).into()));
            }
            progress(sign_in, StageState::Done(jnana_db::fmt::duration(elapsed)));
            if let Some(Stage::Open(target)) = plan.last().cloned().filter(|s| matches!(s, Stage::Open(_))) {
                progress(Stage::Open(target), StageState::Done(String::new()));
            }
            Ok(conn)
        }
        Err(e) => {
            let message = format!("{e:#}");
            let kind = classify(&message, &profile);
            let (stage, detail) = match &kind {
                ConnectErrorKind::TlsRequired | ConnectErrorKind::TlsVerify => (Stage::Tls, "Failed"),
                ConnectErrorKind::AuthFailed => (sign_in.clone(), "Password rejected"),
                ConnectErrorKind::UnknownDatabase => {
                    (plan.iter().rev().find(|s| matches!(s, Stage::Open(_))).cloned().unwrap_or(sign_in.clone()), "Not found")
                }
                ConnectErrorKind::TunnelFailed { hop } => (Stage::Tunnel(hop.clone()), "Failed"),
                ConnectErrorKind::Timeout => (sign_in.clone(), "Timed out"),
                _ => (sign_in.clone(), "Failed"),
            };
            if !matches!(kind, ConnectErrorKind::TlsRequired | ConnectErrorKind::TlsVerify) && !tls_off {
                progress(Stage::Tls, StageState::Done(tls_stage(&profile).into()));
            }
            if matches!(stage, Stage::Open(_)) {
                progress(sign_in.clone(), StageState::Done(jnana_db::fmt::duration(elapsed)));
            } else if stage != sign_in {
                progress(sign_in.clone(), StageState::Skipped(String::new()));
            }
            progress(stage.clone(), StageState::Failed(detail.into()));
            let fix = match &kind {
                ConnectErrorKind::TlsRequired => Some(Fix::EnableTls),
                ConnectErrorKind::TunnelFailed { .. } => Some(Fix::EditSsh),
                _ => None,
            };
            Err(ConnectError { stage, kind, message, fix })
        }
    }
}

/// Opens a TCP connection to `host:port` and reports how long it took.
async fn reach(host: &str, port: u16) -> Result<String, (ConnectErrorKind, String, String)> {
    let target = format!("{}:{port}", host_label(host));
    let host = host.to_string();
    let started = Instant::now();
    let joined = jnana_db::runtime()
        .spawn_blocking(move || -> std::io::Result<()> {
            let addrs: Vec<SocketAddr> = (host.as_str(), port).to_socket_addrs()?.collect();
            let mut last = std::io::Error::new(std::io::ErrorKind::NotFound, "no address");
            for addr in addrs {
                match TcpStream::connect_timeout(&addr, Duration::from_secs(5)) {
                    Ok(_) => return Ok(()),
                    Err(e) => last = e,
                }
            }
            Err(last)
        })
        .await;
    let result = joined.unwrap_or_else(|e| Err(std::io::Error::other(e.to_string())));
    match result {
        Ok(()) => Ok(jnana_db::fmt::duration(started.elapsed())),
        Err(e) => {
            let message = format!("{target}: {e}");
            Err(match e.kind() {
                std::io::ErrorKind::ConnectionRefused => (ConnectErrorKind::PortClosed { suggest_port: None }, "Refused".into(), message),
                std::io::ErrorKind::TimedOut => (ConnectErrorKind::Unreachable, "No answer".into(), message),
                _ => (ConnectErrorKind::Unreachable, "No answer".into(), message),
            })
        }
    }
}

/// Sorts a driver error into what the dialog can explain.
pub fn classify(message: &str, profile: &ConnectionProfile) -> ConnectErrorKind {
    let m = message.to_ascii_lowercase();
    let any = |words: &[&str]| words.iter().any(|w| m.contains(w));
    if profile.ssh.is_some() && any(&["ssh", "tunnel", "handshake with the bastion"]) {
        let hop = profile.ssh.as_ref().map(|s| s.host.clone()).unwrap_or_default();
        return ConnectErrorKind::TunnelFailed { hop };
    }
    if any(&[
        "password authentication failed",
        "access denied for user",
        "ora-01017",
        "28p01",
        "28000",
        "invalid username/password",
        "authentication failed",
        "no password supplied",
    ]) {
        ConnectErrorKind::AuthFailed
    } else if any(&["unknown database", "ora-12514", "ora-12505", "3d000", "1049"])
        || (m.contains("database") && m.contains("does not exist"))
    {
        ConnectErrorKind::UnknownDatabase
    } else if any(&[
        "ssl off",
        "requires ssl",
        "ssl connection is required",
        "secure transport",
        "require_secure_transport",
        "ssl required",
    ]) {
        ConnectErrorKind::TlsRequired
    } else if any(&["certificate", "unknownissuer", "self signed", "self-signed", "invalid peer"]) {
        ConnectErrorKind::TlsVerify
    } else if any(&["timed out", "timeout"]) {
        ConnectErrorKind::Timeout
    } else if any(&["connection refused"]) {
        ConnectErrorKind::PortClosed { suggest_port: None }
    } else if any(&["no route to host", "network is unreachable", "failed to lookup address", "name or service not known", "nodename nor servname"]) {
        ConnectErrorKind::Unreachable
    } else {
        ConnectErrorKind::Other
    }
}

// ---------------------------------------------------------------------------
// list_databases / list_schemas
// ---------------------------------------------------------------------------

/// A database or schema to pick, with a short size or count ("31 MB", "5 tables").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub name: String,
    pub meta: String,
}

async fn rows(conn: &Connection, sql: &str) -> Result<Vec<Vec<String>>, String> {
    let results = conn.run_script_unrecorded(sql, 10_000).await;
    let Some(last) = results.into_iter().last() else { return Ok(Vec::new()) };
    match last.outcome {
        Outcome::Rows(rs) => Ok((0..rs.row_count())
            .map(|r| (0..rs.columns.len()).map(|c| rs.cell(r, c).unwrap_or("").to_string()).collect())
            .collect()),
        Outcome::Affected(_) => Ok(Vec::new()),
        Outcome::Error(e) => Err(e),
    }
}

/// The databases on the server (PostgreSQL, MySQL); empty for Oracle.
pub async fn list_databases(conn: &Connection) -> Result<Vec<Listed>, String> {
    let sql = match conn.engine() {
        Engine::Postgres => {
            "SELECT datname, CASE WHEN has_database_privilege(datname, 'CONNECT') THEN pg_database_size(datname)::text END \
             FROM pg_database WHERE NOT datistemplate AND datallowconn ORDER BY datname"
        }
        Engine::MySql => {
            "SELECT s.schema_name, CAST(COALESCE(SUM(t.data_length + t.index_length), 0) AS CHAR) \
             FROM information_schema.schemata s LEFT JOIN information_schema.tables t ON t.table_schema = s.schema_name \
             WHERE s.schema_name NOT IN ('information_schema', 'performance_schema', 'mysql', 'sys') \
             GROUP BY s.schema_name ORDER BY s.schema_name"
        }
        Engine::Oracle => return Ok(Vec::new()),
    };
    Ok(rows(conn, sql)
        .await?
        .into_iter()
        .map(|r| Listed { name: r[0].clone(), meta: r.get(1).and_then(|b| b.parse::<u64>().ok()).map(size).unwrap_or_default() })
        .collect())
}

/// The schemas of `database` (PostgreSQL), or the users with objects
/// (Oracle); empty for MySQL, where the database is the schema.
pub async fn list_schemas(conn: &Connection, database: &str) -> Result<Vec<Listed>, String> {
    match conn.engine() {
        Engine::MySql => Ok(Vec::new()),
        Engine::Postgres => {
            let sql = "SELECT n.nspname, \
                 COUNT(c.oid) FILTER (WHERE c.relkind IN ('r', 'p'))::text, \
                 COUNT(c.oid) FILTER (WHERE c.relkind IN ('v', 'm'))::text \
                 FROM pg_namespace n LEFT JOIN pg_class c ON c.relnamespace = n.oid \
                 WHERE n.nspname NOT LIKE 'pg\\_%' AND n.nspname <> 'information_schema' \
                 GROUP BY n.nspname ORDER BY n.nspname";
            let current = conn.server_info().current_database;
            let rows = if database.is_empty() || database == current {
                rows(conn, sql).await?
            } else {
                // Schemas belong to one database: look through a short session.
                let mut profile = conn.profile.clone();
                profile.database = database.to_string();
                let other = Connection::open(profile, conn.tracer.log.clone()).await.map_err(|e| format!("{e:#}"))?;
                let r = rows(&other, sql).await;
                other.close().await;
                r?
            };
            Ok(rows.into_iter().map(|r| Listed { name: r[0].clone(), meta: object_count(&r[1], &r[2]) }).collect())
        }
        Engine::Oracle => {
            let sql = "SELECT u.username, (SELECT COUNT(*) FROM all_tables t WHERE t.owner = u.username), \
                 (SELECT COUNT(*) FROM all_views v WHERE v.owner = u.username) \
                 FROM all_users u WHERE u.oracle_maintained = 'N' ORDER BY u.username";
            Ok(rows(conn, sql)
                .await?
                .into_iter()
                .map(|r| Listed { name: r[0].clone(), meta: object_count(&r[1], &r[2]) })
                .collect())
        }
    }
}

/// "5 tables", "1 view", "7 tables, 2 views", "Empty".
pub fn object_count(tables: &str, views: &str) -> String {
    let t: u64 = tables.parse().unwrap_or(0);
    let v: u64 = views.parse().unwrap_or(0);
    let part = |n: u64, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    match (t, v) {
        (0, 0) => "Empty".into(),
        (t, 0) => part(t, "table", "tables"),
        (0, v) => part(v, "view", "views"),
        (t, v) => format!("{}, {}", part(t, "table", "tables"), part(v, "view", "views")),
    }
}

/// Bytes as "8 MB", "1.2 GB".
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "kB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 || value >= 10.0 { format!("{value:.0} {}", UNITS[unit]) } else { format!("{value:.1} {}", UNITS[unit]) }
}

// ---------------------------------------------------------------------------
// test_tunnel
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HopResult {
    /// `host:port`.
    pub hop: String,
    pub ok: bool,
    pub ms: Option<String>,
    pub error: Option<String>,
}

/// Checks each hop of the tunnel (jumps, then the SSH host), and then the
/// database's host and port, in order. Stops at the first that fails.
pub async fn test_tunnel(ssh: SshTunnel, db_host: String, db_port: u16) -> Vec<HopResult> {
    let mut out = Vec::new();
    let mut targets: Vec<(String, u16)> = ssh.hops().into_iter().map(|h| (h.host, h.port)).collect();
    targets.push((db_host, db_port));
    for (i, (host, port)) in targets.into_iter().enumerate() {
        let hop = format!("{}:{port}", host_label(&host));
        // Only the first hop is reachable from here before the tunnel exists;
        // the stand-in checks the hops this computer can reach directly.
        let _ = i;
        match reach(&host, port).await {
            Ok(ms) => out.push(HopResult { hop, ok: true, ms: Some(ms), error: None }),
            Err((_, detail, _)) => {
                out.push(HopResult { hop, ok: false, ms: None, error: Some(detail) });
                break;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(text: &str) -> ParsedConnection {
        connection_string(text).unwrap_or_else(|e| panic!("{text}: {e}"))
    }

    #[test]
    fn reads_urls_with_tls() {
        let p = ok("postgres://jnana:secretpw@db.prod.internal:5432/shop?sslmode=require");
        assert_eq!(p.engine, Some(Engine::Postgres));
        assert_eq!((p.host.as_str(), p.port, p.database.as_str()), ("db.prod.internal", Some(5432), "shop"));
        assert_eq!((p.user.as_str(), p.password.as_str()), ("jnana", "secretpw"));
        assert_eq!(p.tls_mode, Some(TlsMode::Require));
        assert_eq!(p.notes, vec!["TLS required".to_string()]);
        let m = ok("mariadb://root@localhost/shop");
        assert_eq!((m.engine, m.port), (Some(Engine::MySql), Some(3306)));
    }

    #[test]
    fn reads_env_lines_and_jdbc() {
        let p = ok("export DATABASE_URL=\"postgresql://u@h:6543/d\"");
        assert_eq!((p.host.as_str(), p.port, p.user.as_str()), ("h", Some(6543), "u"));
        let j = ok("jdbc:postgresql://db:5432/shop?user=jnana&password=s%40cret&ssl=true");
        assert_eq!((j.user.as_str(), j.password.as_str()), ("jnana", "s@cret"));
        assert_eq!(j.tls_mode, Some(TlsMode::Require));
        let o = ok("jdbc:oracle:thin:@//db.prod.internal:1521/FREEPDB1");
        assert_eq!((o.engine, o.host.as_str(), o.port, o.database.as_str()), (Some(Engine::Oracle), "db.prod.internal", Some(1521), "FREEPDB1"));
        let sid = ok("jdbc:oracle:thin:scott/tiger@db:1521:ORCL");
        assert!(sid.oracle_sid);
        assert_eq!((sid.user.as_str(), sid.password.as_str(), sid.database.as_str()), ("scott", "tiger", "ORCL"));
    }

    #[test]
    fn reads_command_lines() {
        let p = ok("PGPASSWORD=pw psql -h db.internal -p 5433 -U nfs_ops -d shop");
        assert_eq!((p.host.as_str(), p.port, p.user.as_str(), p.password.as_str(), p.database.as_str()), ("db.internal", Some(5433), "nfs_ops", "pw", "shop"));
        let p = ok("psql 'postgresql://a@b/c'");
        assert_eq!((p.host.as_str(), p.user.as_str(), p.database.as_str()), ("b", "a", "c"));
        let m = ok("mysql -h 10.0.4.12 -P 3307 -u legacy -psecret crm");
        assert_eq!((m.engine, m.host.as_str(), m.port, m.user.as_str(), m.password.as_str(), m.database.as_str()), (Some(Engine::MySql), "10.0.4.12", Some(3307), "legacy", "secret", "crm"));
        let m = ok("mysql --host=db --user=root -p shop");
        assert_eq!((m.password.as_str(), m.database.as_str()), ("", "shop"));
    }

    #[test]
    fn reads_ezconnect_and_rejects_prose() {
        let o = ok("jnana@localhost:1521/FREEPDB1");
        assert_eq!((o.engine, o.user.as_str(), o.database.as_str()), (Some(Engine::Oracle), "jnana", "FREEPDB1"));
        assert!(connection_string("hello there").is_err());
        assert!(connection_string("").is_err());
    }

    #[test]
    fn reads_tnsnames() {
        let text = "# comment\nNFSPROD =\n  (DESCRIPTION =\n    (ADDRESS = (PROTOCOL = TCP)(HOST = db.prod.internal)(PORT = 1521))\n    (CONNECT_DATA = (SERVICE_NAME = NFSPROD)))\n\nREPORTS, RPT = (DESCRIPTION=(ADDRESS=(HOST=rpt.internal)(PORT=1522))(CONNECT_DATA=(SID=RPT)))\n";
        let aliases = parse_tnsnames(text);
        assert_eq!(aliases.len(), 3);
        assert_eq!(aliases[0].address(), "db.prod.internal:1521/NFSPROD");
        assert_eq!((aliases[1].name.as_str(), aliases[1].address()), ("REPORTS", "rpt.internal:1522/RPT".to_string()));
        assert_eq!(aliases[2].name, "RPT");
    }

    #[test]
    fn reads_docker_rows() {
        let f = docker_line("oracle\tgvenzl/oracle-free:23-slim\t0.0.0.0:1521->1521/tcp, :::1521->1521/tcp").unwrap();
        assert_eq!((f.engine, f.product.as_str(), f.port, f.version.as_deref(), f.database.as_deref()), (Engine::Oracle, "Oracle Free", 1521, Some("23"), Some("FREEPDB1")));
        assert!(docker_line("web\tnginx:1\t0.0.0.0:80->80/tcp").is_none());
    }

    #[test]
    fn classifies_driver_errors() {
        let p = ConnectionProfile::new(Engine::Postgres);
        assert_eq!(classify("error returned from database: password authentication failed for user \"jnana\"", &p), ConnectErrorKind::AuthFailed);
        assert_eq!(classify("database \"nope\" does not exist", &p), ConnectErrorKind::UnknownDatabase);
        assert_eq!(classify("no pg_hba.conf entry for host, SSL off", &p), ConnectErrorKind::TlsRequired);
        assert_eq!(classify("ORA-01017: invalid username/password", &p), ConnectErrorKind::AuthFailed);
    }

    #[test]
    fn formats_sizes_and_counts() {
        assert_eq!(size(31 * 1024 * 1024), "31 MB");
        assert_eq!(size(1_288_490_189), "1.2 GB");
        assert_eq!(object_count("5", "0"), "5 tables");
        assert_eq!(object_count("0", "1"), "1 view");
    }

    #[test]
    fn plans_stages() {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.host = "db.prod.internal".into();
        p.user = "jnana".into();
        p.database = "shop".into();
        assert_eq!(
            stages(&p),
            vec![Stage::Reach("db.prod.internal:5432".into()), Stage::Tls, Stage::SignIn("jnana".into()), Stage::Open("shop".into())]
        );
        let mut m = ConnectionProfile::new(Engine::MySql);
        m.database.clear();
        assert!(!stages(&m).iter().any(|s| matches!(s, Stage::Open(_))));
    }
}
