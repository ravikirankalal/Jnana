//! "Paste anything": turns a connection string of any common form into
//! connection fields, detecting the engine.
//!
//! Accepted forms:
//! - URLs: `postgres://`, `postgresql://`, `mysql://`, `mariadb://`, `oracle://`, `tcps://`,
//!   and drivers' spellings of them (`postgresql+psycopg2://`, `mysql2://`)
//! - an address with no scheme, `[user[:password]@]host:port[/name]`: the port
//!   says which database (5432, 5433, 6543 PostgreSQL; 3306, 3307 MySQL; 1521,
//!   1522, 2484 or none, Oracle)
//! - JDBC: `jdbc:postgresql://…`, `jdbc:mysql://…`, `jdbc:mariadb://…`,
//!   `jdbc:oracle:thin:@host:port:SID`, `…@//host:port/service`, `…@(DESCRIPTION=…)`
//! - a `psql` command line (`-h -p -U -d`, long options, a conninfo string or
//!   URL as the database, `PGPASSWORD=… psql …`), or a bare conninfo string
//!   (`host=… dbname=…`)
//! - a `mysql` / `mariadb` command line (`-h -P -u -p<pw> -D`, long options, `--ssl-mode`)
//! - a `.env` line: `DATABASE_URL=…`, `export X="…"`
//! - Oracle EZConnect (`user/pass@host:port/service`, `host:port:SID`,
//!   `sqlplus user/pass@//host/service`) and connect descriptors.
//!
//! The password is returned to fill the form but never logged; the `Debug`
//! output of [`ParsedConnection`] masks it.

use anyhow::{Result, anyhow, bail};

use super::{ConnectionProfile, Engine, OracleConnectBy, TlsMode, url};

/// What kind of text was recognised.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    Url,
    Jdbc,
    Psql,
    MySqlCli,
    EnvLine,
    /// A libpq `key=value` conninfo string.
    Conninfo,
    EzConnect,
    /// An Oracle `(DESCRIPTION=…)`.
    Descriptor,
}

/// Fields read from a connection string. Missing parts keep the engine's
/// defaults (see [`ConnectionProfile::new`]); `password` is empty when the
/// string had none (`has_password`).
#[derive(Clone, PartialEq)]
pub struct ParsedConnection {
    pub engine: Engine,
    pub source: SourceKind,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub password: String,
    pub tls_mode: TlsMode,
    /// Oracle: service name or SID.
    pub oracle_connect_by: OracleConnectBy,
    /// What the user should know, in plain words: "TLS required", "Password
    /// not in the string", "From DATABASE_URL", "Ignored: application_name".
    pub notes: Vec<String>,
}

impl std::fmt::Debug for ParsedConnection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ParsedConnection")
            .field("engine", &self.engine)
            .field("source", &self.source)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("database", &self.database)
            .field("user", &self.user)
            .field("password", &if self.password.is_empty() { "" } else { "••••" })
            .field("tls_mode", &self.tls_mode)
            .field("oracle_connect_by", &self.oracle_connect_by)
            .field("notes", &self.notes)
            .finish()
    }
}

impl ParsedConnection {
    fn from_profile(p: ConnectionProfile, source: SourceKind) -> Self {
        Self {
            engine: p.engine,
            source,
            host: p.host,
            port: p.port,
            database: p.database,
            user: p.user,
            password: p.password,
            tls_mode: p.tls_mode,
            oracle_connect_by: OracleConnectBy::Service,
            notes: Vec::new(),
        }
    }

    fn base(engine: Engine, source: SourceKind) -> Self {
        Self::from_profile(ConnectionProfile::new(engine), source)
    }

    pub fn has_password(&self) -> bool {
        !self.password.is_empty()
    }

    /// Writes the parsed fields into `p` (engine included); everything else
    /// in `p` (name, SSH, safety…) stays. An empty password leaves `p`'s.
    pub fn apply_to(&self, p: &mut ConnectionProfile) {
        p.engine = self.engine;
        p.host = self.host.clone();
        p.port = self.port;
        p.database = self.database.clone();
        p.user = self.user.clone();
        if self.has_password() {
            p.password = self.password.clone();
        }
        p.tls_mode = self.tls_mode;
        if self.engine == Engine::Oracle {
            p.engine_settings.oracle.connect_by = self.oracle_connect_by.clone();
        }
    }

    /// A new profile with these fields.
    pub fn to_profile(&self) -> ConnectionProfile {
        let mut p = ConnectionProfile::new(self.engine);
        self.apply_to(&mut p);
        p
    }

    fn finish(mut self) -> Self {
        if self.tls_mode.requires_tls() {
            let note = match self.tls_mode {
                TlsMode::VerifyFull => "TLS required, certificate checked for the host",
                TlsMode::VerifyCa => "TLS required, certificate checked",
                _ => "TLS required",
            };
            self.notes.insert(0, note.into());
        } else if self.tls_mode == TlsMode::Off && self.engine != Engine::Oracle {
            self.notes.insert(0, "TLS off".into());
        }
        if !self.has_password() {
            self.notes.push("Password not in the string".into());
        }
        if self.engine == Engine::Oracle && self.oracle_connect_by == OracleConnectBy::Sid {
            self.notes.push("Oracle SID (the older way to name the database)".into());
        }
        self
    }
}

const NOT_RECOGNISED: &str = "Jnana didn’t recognise this. Paste a URL (postgres://…, mysql://…, oracle://…), a JDBC \
                              string, a psql or mysql command, a DATABASE_URL line or an Oracle EZConnect string.";

const SERVER_ONLY: &str = "This is only a server’s address. Choose New connection… and put it in Host.";
const WEB_ADDRESS: &str = "This looks like a web address, not a database. Paste a connection string, or choose New connection… and fill it in.";
const SAY_WHICH: &str = "Start the address with postgres://, mysql:// or oracle://, so Jnana knows which database it is.";
const SPACE_INSIDE: &str = "There is a space inside this address. Remove it and paste again.";

/// `text` without what people copy along with it: a shell prompt, quotes,
/// a closing semicolon or slash.
fn tidied(text: &str) -> &str {
    let t = text.trim();
    let mut t = unquote(t.strip_prefix("$ ").unwrap_or(t));
    let url = t.contains("://");
    // A query's last value may be a password, which keeps what it ends in;
    // so does a conninfo string's.
    if t.contains('?') || (!url && t.contains('=')) {
        return t;
    }
    t = unquote(t.trim_end_matches(';').trim_end());
    if !t.contains(char::is_whitespace) && !t.ends_with("://") {
        // One quote left over from a copy.
        if url {
            t = t.trim_matches(['"', '\'']);
        }
        t = t.trim_end_matches('/');
    }
    t
}

/// The engine a URL's scheme names, drivers' spellings included
/// ("postgresql+psycopg2", "mysql2"), and the engine's own scheme.
fn scheme_engine(scheme: &str) -> Option<(Engine, &'static str)> {
    let scheme = scheme.to_ascii_lowercase();
    Some(match scheme.split('+').next().unwrap_or_default() {
        "postgres" | "postgresql" | "pgsql" | "postgre" | "postgress" => (Engine::Postgres, "postgres"),
        "mysql" | "mysql2" | "mysqlx" | "mariadb" => (Engine::MySql, "mysql"),
        "oracle" | "tcp" => (Engine::Oracle, "oracle"),
        "tcps" => (Engine::Oracle, "tcps"),
        _ => return None,
    })
}

/// "postgres:user@host": a URL whose "//" was left out. The scheme, when so.
fn missing_slashes(t: &str) -> Option<&str> {
    let (scheme, rest) = t.split_once(':')?;
    scheme_engine(scheme)?;
    // "postgres:5432/shop" is a server named postgres and its port.
    let first = rest.split('/').next().unwrap_or_default();
    let port = !first.is_empty() && first.chars().all(|c| c.is_ascii_digit());
    (!rest.starts_with("//") && !port).then_some(scheme)
}

/// Whether an address without a port is a web page's.
fn web_address(target: &str) -> bool {
    let (host, path) = target.split_once('/').map_or((target, ""), |(h, p)| (h, p));
    if host.contains(':') || !host.contains('.') {
        return false;
    }
    let page = [".html", ".htm", ".php", ".aspx"].iter().any(|end| path.ends_with(end));
    host.starts_with("www.") || page || path.contains(['/', '?', '#'])
}

/// An address with no scheme: `[user[:password]@]host[:port][/name]`, or one
/// of Oracle's connect strings. `None` when it is neither.
fn address(t: &str) -> Result<Option<ParsedConnection>> {
    let (user, after) = match t.rsplit_once('@') {
        Some((u, h)) => (Some(u), h),
        None => (None, t),
    };
    let target = after.strip_prefix("//").unwrap_or(after);
    if target.starts_with('(') || target.starts_with("tcps://") {
        return ezconnect(t).map(Some);
    }
    if target.contains("://") || target.starts_with('/') {
        return Ok(None);
    }
    if web_address(target) {
        bail!(WEB_ADDRESS);
    }
    let (hostport, name) = match target.split_once('/') {
        Some((h, n)) => (h, Some(n)),
        None => (target, None),
    };
    let (_, port, sid) = split_host_port_sid(hostport)?;
    let scheme = match port {
        _ if sid.is_some() => return ezconnect(t).map(Some),
        Some(5432 | 5433 | 6543) => "postgres",
        Some(3306 | 3307) => "mysql",
        Some(1521 | 1522 | 2484) | None if name.is_some() => return ezconnect(t).map(Some),
        Some(1521 | 1522 | 2484) => return Ok(None),
        Some(port) => bail!("Port {port} doesn’t say which database this is: start the address with postgres://, mysql:// or oracle://."),
        // A bare word is no server's name (and "user@ALIAS" is Oracle's).
        None if hostport != "localhost" && !hostport.contains('.') => return Ok(None),
        None if user.is_some() => bail!(SAY_WHICH),
        None => bail!(SERVER_ONLY),
    };
    url_form(&format!("{scheme}://{}", t.strip_prefix("//").unwrap_or(t)), SourceKind::Url).map(Some)
}

/// Parses `text` (see the module docs).
pub fn connection_string(text: &str) -> Result<ParsedConnection> {
    let t = tidied(text);
    if t.is_empty() {
        bail!("Nothing to read: paste a connection string.");
    }
    // A pasted multi-line .env: use the first line that parses.
    if t.contains('\n') {
        let mut first_err = None;
        for line in t.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            match connection_string(line) {
                Ok(p) => return Ok(p),
                Err(e) => {
                    first_err.get_or_insert(e);
                }
            }
        }
        return Err(first_err.unwrap_or_else(|| anyhow!(NOT_RECOGNISED)));
    }
    if let Some(p) = env_line(t)? {
        return Ok(p);
    }
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("jdbc:") {
        return jdbc(t).map(ParsedConnection::finish);
    }
    if let Some(scheme) = missing_slashes(t) {
        bail!("Write // after “{scheme}:” and paste it again.");
    }
    if t.contains("://") && !t.contains(char::is_whitespace) {
        return url_form(t, SourceKind::Url).map(ParsedConnection::finish);
    }
    if t.starts_with('(') {
        return descriptor(t).map(ParsedConnection::finish);
    }
    let words = shell_words(t);
    let cmd_at = words.iter().position(|w| !is_env_assignment(w));
    if let Some(i) = cmd_at {
        let cmd = words[i].rsplit('/').next().unwrap_or("").to_ascii_lowercase();
        let env: Vec<&str> = words[..i].iter().map(String::as_str).collect();
        match cmd.as_str() {
            "psql" | "pg_dump" | "pgcli" => return psql(&env, &words[i + 1..]).map(ParsedConnection::finish),
            "mysql" | "mariadb" | "mysqldump" | "mycli" => {
                return mysql_cli(&env, &words[i + 1..]).map(ParsedConnection::finish);
            }
            "sqlplus" | "sql" | "sqlcl" => {
                let arg = words[i + 1..].iter().find(|w| !w.starts_with('-')).ok_or_else(|| anyhow!(NOT_RECOGNISED))?;
                return ezconnect(arg).map(ParsedConnection::finish);
            }
            _ => {}
        }
    }
    if is_conninfo(&words) {
        return conninfo(&words, ParsedConnection::base(Engine::Postgres, SourceKind::Conninfo)).map(ParsedConnection::finish);
    }
    if !t.contains(char::is_whitespace)
        && let Some(p) = address(t)?
    {
        return Ok(p.finish());
    }
    if t.contains("://") {
        bail!(SPACE_INSIDE);
    }
    bail!(NOT_RECOGNISED)
}

fn unquote(s: &str) -> &str {
    let s = s.trim();
    for (open, close) in [('"', '"'), ('\'', '\''), ('`', '`'), ('“', '”'), ('‘', '’')] {
        if let Some(inner) = s.strip_prefix(open).and_then(|s| s.strip_suffix(close)) {
            return inner.trim();
        }
    }
    s
}

fn is_env_assignment(w: &str) -> bool {
    match w.split_once('=') {
        Some((k, _)) => !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !k.starts_with(|c: char| c.is_ascii_digit()),
        None => false,
    }
}

/// `[export ]NAME=value` (or `NAME_URL: value`) with a value that parses on
/// its own.
fn env_line(t: &str) -> Result<Option<ParsedConnection>> {
    let line = t.strip_prefix("export ").map(str::trim_start).unwrap_or(t);
    let named = |key: &str| {
        let key = key.to_ascii_lowercase();
        ["url", "uri", "dsn"].iter().any(|end| key.ends_with(end))
    };
    let Some((key, value)) = line.split_once('=').or_else(|| line.split_once(": ").filter(|(k, v)| named(k) && v.contains("://"))) else {
        return Ok(None);
    };
    let key = key.trim();
    if !is_env_assignment(&format!("{key}=")) || !(named(key) || key.chars().any(|c| c.is_ascii_uppercase())) {
        return Ok(None);
    }
    // `PGPASSWORD=x psql …` is a command line, not a .env line.
    let value = unquote(value.trim());
    if value.contains(char::is_whitespace) && !value.contains("://") {
        return Ok(None);
    }
    if value.is_empty() {
        bail!("{key} is empty.");
    }
    let mut p = connection_string(value)?;
    p.source = SourceKind::EnvLine;
    p.notes.push(format!("From {key}"));
    Ok(Some(p))
}

/// Splits like a POSIX shell: whitespace separates, quotes group, `\` escapes.
fn shell_words(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                in_word = true;
                for c in chars.by_ref() {
                    if c == '\'' {
                        break;
                    }
                    cur.push(c);
                }
            }
            '"' => {
                in_word = true;
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' if matches!(chars.peek(), Some('"' | '\\' | '$' | '`')) => cur.push(chars.next().unwrap()),
                        c => cur.push(c),
                    }
                }
            }
            '\\' => {
                in_word = true;
                if let Some(n) = chars.next() {
                    if n != '\n' {
                        cur.push(n);
                    }
                }
            }
            c if c.is_whitespace() => {
                if in_word {
                    out.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            c => {
                in_word = true;
                cur.push(c);
            }
        }
    }
    if in_word {
        out.push(cur);
    }
    out
}

/// A URL, with libpq-style `user` / `password` / `ssl` query parameters too.
fn url_form(t: &str, source: SourceKind) -> Result<ParsedConnection> {
    let (scheme, _) = t.split_once("://").unwrap_or_default();
    let scheme = scheme.to_ascii_lowercase();
    let Some((engine, own)) = scheme_engine(&scheme) else {
        bail!("“{scheme}://” is not a database Jnana connects to. Use PostgreSQL, MySQL, MariaDB or Oracle.");
    };
    // Query parameters the URL parser does not know.
    let rest = &t[scheme.len() + 3..];
    let (before, query) = url::split_query(rest)?;
    // Under the engine's own scheme, which the URL reader knows.
    let base = format!("{own}://{before}");
    // A "&" typed raw in `password=` would cut it in pieces.
    let pairs = || query.split('&').filter(|s| !s.is_empty());
    if pairs().any(|p| p.to_ascii_lowercase().starts_with("password=")) && pairs().any(|p| !p.contains('=')) {
        bail!(url::UNREADABLE);
    }
    let mut kept = Vec::new();
    let mut extra_user = None;
    let mut extra_password = None;
    let mut extra_tls = None;
    let mut ignored = Vec::new();
    for pair in query.split('&').filter(|s| !s.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let key = k.to_ascii_lowercase();
        match key.as_str() {
            "user" | "username" => extra_user = Some(url::decode(v, "user name")?),
            "password" => extra_password = Some(url::decode(v, "password")?),
            "ssl" if engine == Engine::Postgres => {
                extra_tls = Some(if matches!(v, "true" | "1" | "require") { TlsMode::Require } else { TlsMode::Prefer })
            }
            "sslmode" | "ssl-mode" | "ssl_mode" | "ssl" => kept.push(pair),
            "sslrootcert" | "sslcert" | "sslkey" | "ssl-ca" | "ssl-cert" | "ssl-key" => ignored.push(key),
            _ => ignored.push(key),
        }
    }
    let rebuilt = if kept.is_empty() { base } else { format!("{base}?{}", kept.join("&")) };
    let profile = ConnectionProfile::from_url(&rebuilt)?;
    let mut p = ParsedConnection::from_profile(profile, source);
    p.engine = engine;
    if let Some(u) = extra_user.filter(|u| !u.is_empty()) {
        p.user = u;
    }
    if let Some(pw) = extra_password.filter(|p| !p.is_empty()) {
        p.password = pw;
    }
    if let Some(mode) = extra_tls {
        p.tls_mode = mode;
    }
    ignored.dedup();
    if !ignored.is_empty() {
        p.notes.push(format!("Ignored: {}", ignored.join(", ")));
    }
    Ok(p)
}

fn jdbc(t: &str) -> Result<ParsedConnection> {
    let rest = &t[5..];
    let lower = rest.to_ascii_lowercase();
    if lower.starts_with("oracle:") {
        // jdbc:oracle:thin:[user/pass]@target
        let after = rest.splitn(3, ':').nth(2).unwrap_or("");
        let at = after.rfind('@').ok_or_else(|| anyhow!("This Oracle JDBC string has no “@host”."))?;
        let (creds, target) = (&after[..at], &after[at + 1..]);
        let mut p = if target.starts_with('(') { descriptor(target)? } else { ezconnect(target)? };
        if let Some((u, pw)) = creds.split_once('/') {
            p.user = u.to_string();
            p.password = pw.to_string();
        } else if !creds.is_empty() {
            p.user = creds.to_string();
        }
        p.source = SourceKind::Jdbc;
        return Ok(p);
    }
    let mut p = url_form(rest, SourceKind::Jdbc)?;
    // JDBC drivers spell TLS their own ways.
    for pair in url::split_query(rest.split_once("://").map_or(rest, |(_, r)| r))?.1.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        match (k.to_ascii_lowercase().as_str(), v.to_ascii_lowercase().as_str()) {
            ("usessl", "true") | ("requiressl", "true") | ("sslmode", "required") => p.tls_mode = TlsMode::Require,
            ("sslmode", "verify_ca") => p.tls_mode = TlsMode::VerifyCa,
            ("sslmode", "verify_identity") => p.tls_mode = TlsMode::VerifyFull,
            ("sslmode", "disabled") | ("usessl", "false") => p.tls_mode = TlsMode::Off,
            _ => {}
        }
    }
    p.notes.retain(|n| !n.starts_with("Ignored:"));
    Ok(p)
}

/// Oracle EZConnect: `[user[/pass]@][//]host[:port][/service][:server]` or `host:port:SID`.
fn ezconnect(t: &str) -> Result<ParsedConnection> {
    let mut p = ParsedConnection::base(Engine::Oracle, SourceKind::EzConnect);
    let (creds, target) = match t.rfind('@') {
        Some(i) => (Some(&t[..i]), &t[i + 1..]),
        None => (None, t),
    };
    if let Some(creds) = creds {
        match creds.split_once('/') {
            Some((u, pw)) => {
                p.user = u.to_string();
                p.password = pw.to_string();
            }
            None => p.user = creds.to_string(),
        }
        // A URL whose "//" was forgotten ("postgres:kavi:secret@db"), or
        // "user:password@db": what stands before the "@" is no user's name,
        // and part of it is a password.
        if p.user.contains([':', '@']) {
            bail!(url::UNREADABLE);
        }
    }
    if target.starts_with('(') {
        let mut d = descriptor(target)?;
        d.user = p.user;
        d.password = p.password;
        return Ok(d);
    }
    let target = target.strip_prefix("//").unwrap_or(target);
    let (target, tls) = match target.strip_prefix("tcps://") {
        Some(t) => (t, true),
        None => (target, false),
    };
    if target.is_empty() {
        bail!("This Oracle connect string has no host.");
    }
    let (hostport, service) = match target.split_once('/') {
        Some((h, s)) => (h, Some(s.split(':').next().unwrap_or(s))),
        None => (target, None),
    };
    let (host, port, sid) = split_host_port_sid(hostport)?;
    p.host = host;
    if let Some(port) = port {
        p.port = port;
    }
    if let Some(service) = service.filter(|s| !s.is_empty()) {
        p.database = service.to_string();
    } else if let Some(sid) = sid {
        p.database = sid;
        p.oracle_connect_by = OracleConnectBy::Sid;
    }
    if tls {
        p.tls_mode = TlsMode::Require;
    }
    Ok(p)
}

fn split_host_port_sid(s: &str) -> Result<(String, Option<u16>, Option<String>)> {
    if let Some(after) = s.strip_prefix('[') {
        let (host, tail) = after.split_once(']').ok_or_else(|| anyhow!("Missing “]” after the IPv6 address."))?;
        let mut parts = tail.trim_start_matches(':').splitn(2, ':');
        let port = parts.next().filter(|p| !p.is_empty()).map(parse_port).transpose()?;
        return Ok((host.to_string(), port, parts.next().map(str::to_string)));
    }
    let mut parts = s.splitn(3, ':');
    let host = parts.next().unwrap_or_default().to_string();
    let port = parts.next().filter(|p| !p.is_empty()).map(parse_port).transpose()?;
    Ok((host, port, parts.next().filter(|s| !s.is_empty()).map(str::to_string)))
}

fn parse_port(p: &str) -> Result<u16> {
    match p.parse::<u16>() {
        Ok(n) if n > 0 => Ok(n),
        // Only a number is quoted back: anything else may be part of a password.
        _ if p.chars().all(|c| c.is_ascii_digit()) => bail!("Invalid port “{p}”: expected a number from 1 to 65535."),
        _ => bail!("Invalid port: expected a number from 1 to 65535."),
    }
}

fn descriptor(t: &str) -> Result<ParsedConnection> {
    let d = crate::tns::parse_descriptor(t).ok_or_else(|| anyhow!("This connect descriptor has no HOST."))?;
    let mut p = ParsedConnection::base(Engine::Oracle, SourceKind::Descriptor);
    p.host = d.host;
    p.port = d.port;
    match (d.service, d.sid) {
        (Some(s), _) => p.database = s,
        (None, Some(sid)) => {
            p.database = sid;
            p.oracle_connect_by = OracleConnectBy::Sid;
        }
        (None, None) => {}
    }
    if d.tls {
        p.tls_mode = TlsMode::Require;
    }
    Ok(p)
}

fn is_conninfo(words: &[String]) -> bool {
    !words.is_empty()
        && words.iter().all(|w| w.contains('='))
        && words.iter().any(|w| {
            matches!(w.split('=').next().unwrap_or("").to_ascii_lowercase().as_str(), "host" | "dbname" | "user" | "port" | "hostaddr")
        })
}

/// libpq `key=value` pairs into `p`.
fn conninfo(words: &[String], mut p: ParsedConnection) -> Result<ParsedConnection> {
    for w in words {
        let (k, v) = w.split_once('=').unwrap_or((w, ""));
        match k.to_ascii_lowercase().as_str() {
            "host" | "hostaddr" => p.host = v.split(',').next().unwrap_or(v).to_string(),
            "port" => p.port = parse_port(v.split(',').next().unwrap_or(v))?,
            "dbname" => p.database = v.to_string(),
            "user" => p.user = v.to_string(),
            "password" => p.password = v.to_string(),
            "sslmode" => p.tls_mode = pg_sslmode(v)?,
            other => p.notes.push(format!("Ignored: {other}")),
        }
    }
    Ok(p)
}

fn pg_sslmode(v: &str) -> Result<TlsMode> {
    Ok(match v.to_ascii_lowercase().as_str() {
        "disable" => TlsMode::Off,
        "allow" | "prefer" => TlsMode::Prefer,
        "require" => TlsMode::Require,
        "verify-ca" => TlsMode::VerifyCa,
        "verify-full" => TlsMode::VerifyFull,
        other => bail!("Unknown sslmode “{other}”. Use disable, prefer, require, verify-ca or verify-full."),
    })
}

/// Splits `--name=value`, `--name value`, `-xvalue` and `-x value`.
struct Args<'a> {
    words: &'a [String],
    i: usize,
}

enum Arg<'a> {
    Opt(String, Option<String>),
    Positional(&'a str),
}

impl<'a> Args<'a> {
    fn new(words: &'a [String]) -> Self {
        Self { words, i: 0 }
    }

    /// The next argument; `takes_value(name)` says whether an option needs a
    /// value (taken from the next word when not attached). `attached_only`
    /// options (mysql's `-p`) only take an attached value.
    fn next(&mut self, takes_value: impl Fn(&str) -> bool, attached_only: impl Fn(&str) -> bool) -> Option<Arg<'a>> {
        let w = self.words.get(self.i)?;
        self.i += 1;
        if let Some(long) = w.strip_prefix("--") {
            let (name, value) = match long.split_once('=') {
                Some((n, v)) => (n.to_string(), Some(v.to_string())),
                None => (long.to_string(), None),
            };
            let value = match value {
                Some(v) => Some(v),
                None if takes_value(&name) && !attached_only(&name) => {
                    self.i += 1;
                    self.words.get(self.i - 1).cloned()
                }
                None => None,
            };
            return Some(Arg::Opt(name, value));
        }
        if let Some(short) = w.strip_prefix('-').filter(|s| !s.is_empty()) {
            let name = short[..short.chars().next().map(char::len_utf8).unwrap_or(1)].to_string();
            let attached = &short[name.len()..];
            let value = if !attached.is_empty() {
                Some(attached.to_string())
            } else if takes_value(&name) && !attached_only(&name) {
                self.i += 1;
                self.words.get(self.i - 1).cloned()
            } else {
                None
            };
            return Some(Arg::Opt(name, value));
        }
        Some(Arg::Positional(w))
    }
}

fn psql(env: &[&str], args: &[String]) -> Result<ParsedConnection> {
    let mut p = ParsedConnection::base(Engine::Postgres, SourceKind::Psql);
    for e in env {
        let (k, v) = e.split_once('=').unwrap_or((e, ""));
        match k {
            "PGPASSWORD" => p.password = v.to_string(),
            "PGHOST" => p.host = v.to_string(),
            "PGPORT" => p.port = parse_port(v)?,
            "PGUSER" => p.user = v.to_string(),
            "PGDATABASE" => p.database = v.to_string(),
            "PGSSLMODE" => p.tls_mode = pg_sslmode(v)?,
            _ => {}
        }
    }
    let takes = |n: &str| matches!(n, "h" | "host" | "p" | "port" | "U" | "username" | "d" | "dbname" | "c" | "command" | "f" | "file" | "v" | "set" | "o" | "output" | "F" | "R" | "P" | "L" | "T");
    let mut args = Args::new(args);
    let mut positional = Vec::new();
    while let Some(a) = args.next(takes, |_| false) {
        match a {
            Arg::Opt(n, Some(v)) => match n.as_str() {
                "h" | "host" => p.host = v,
                "p" | "port" => p.port = parse_port(&v)?,
                "U" | "username" => p.user = v,
                "d" | "dbname" => apply_pg_dbname(&mut p, &v)?,
                _ => {}
            },
            Arg::Opt(..) => {}
            Arg::Positional(w) => positional.push(w),
        }
    }
    if let Some(db) = positional.first() {
        apply_pg_dbname(&mut p, db)?;
    }
    if let Some(user) = positional.get(1) {
        p.user = user.to_string();
    }
    Ok(p)
}

/// psql's database argument may itself be a URL or a conninfo string.
fn apply_pg_dbname(p: &mut ParsedConnection, v: &str) -> Result<()> {
    if v.contains("://") {
        let u = url_form(v, SourceKind::Psql)?;
        let password = std::mem::take(&mut p.password);
        *p = ParsedConnection { password: if u.password.is_empty() { password } else { u.password.clone() }, ..u };
    } else if v.contains('=') {
        let words = shell_words(v);
        *p = conninfo(&words, p.clone())?;
    } else {
        p.database = v.to_string();
    }
    Ok(())
}

fn mysql_cli(env: &[&str], args: &[String]) -> Result<ParsedConnection> {
    let mut p = ParsedConnection::base(Engine::MySql, SourceKind::MySqlCli);
    for e in env {
        let (k, v) = e.split_once('=').unwrap_or((e, ""));
        match k {
            "MYSQL_PWD" => p.password = v.to_string(),
            "MYSQL_HOST" => p.host = v.to_string(),
            "MYSQL_TCP_PORT" => p.port = parse_port(v)?,
            _ => {}
        }
    }
    let takes = |n: &str| {
        matches!(n, "h" | "host" | "P" | "port" | "u" | "user" | "D" | "database" | "e" | "execute" | "S" | "socket" | "ssl-mode" | "ssl-ca" | "ssl-cert" | "ssl-key" | "default-character-set" | "protocol" | "p" | "password")
    };
    // -p and --password take only an attached value; alone they prompt.
    let attached_only = |n: &str| matches!(n, "p" | "password");
    let mut args = Args::new(args);
    let mut prompts = false;
    while let Some(a) = args.next(takes, attached_only) {
        match a {
            Arg::Opt(n, v) => match (n.as_str(), v) {
                ("h" | "host", Some(v)) => p.host = v,
                ("P" | "port", Some(v)) => p.port = parse_port(&v)?,
                ("u" | "user", Some(v)) => p.user = v,
                ("p" | "password", Some(v)) => p.password = v,
                ("p" | "password", None) => prompts = true,
                ("D" | "database", Some(v)) => p.database = v,
                ("ssl-mode", Some(v)) => {
                    p.tls_mode = match v.to_ascii_uppercase().as_str() {
                        "DISABLED" => TlsMode::Off,
                        "PREFERRED" => TlsMode::Prefer,
                        "REQUIRED" => TlsMode::Require,
                        "VERIFY_CA" => TlsMode::VerifyCa,
                        "VERIFY_IDENTITY" => TlsMode::VerifyFull,
                        other => bail!("Unknown --ssl-mode “{other}”."),
                    }
                }
                ("ssl", None) => p.tls_mode = TlsMode::Require,
                ("skip-ssl", None) => p.tls_mode = TlsMode::Off,
                _ => {}
            },
            Arg::Positional(w) => p.database = w.to_string(),
        }
    }
    if prompts && p.password.is_empty() {
        p.notes.push("The command asks for the password".into());
    }
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> ParsedConnection {
        connection_string(s).unwrap_or_else(|e| panic!("{s}: {e}"))
    }

    fn fields(p: &ParsedConnection) -> (Engine, &str, u16, &str, &str, &str) {
        (p.engine, p.host.as_str(), p.port, p.database.as_str(), p.user.as_str(), p.password.as_str())
    }

    #[test]
    fn urls() {
        let p = parse("postgres://jnana:secretpw@db.prod.internal:5432/shop?sslmode=require");
        assert_eq!(fields(&p), (Engine::Postgres, "db.prod.internal", 5432, "shop", "jnana", "secretpw"));
        assert_eq!((p.source, p.tls_mode), (SourceKind::Url, TlsMode::Require));
        assert_eq!(p.notes, ["TLS required"]);
        let p = parse("postgresql://db/shop?user=app&password=p%40ss&application_name=x");
        assert_eq!(fields(&p), (Engine::Postgres, "db", 5432, "shop", "app", "p@ss"));
        assert!(p.notes.contains(&"Ignored: application_name".to_string()), "{:?}", p.notes);
        let p = parse("mariadb://jnana:jnana@127.0.0.1:3306/shop");
        assert_eq!(fields(&p), (Engine::MySql, "127.0.0.1", 3306, "shop", "jnana", "jnana"));
        let p = parse("mysql://root@localhost/?ssl-mode=VERIFY_IDENTITY");
        assert_eq!((p.tls_mode, p.has_password()), (TlsMode::VerifyFull, false));
        assert!(p.notes.contains(&"Password not in the string".to_string()));
        let p = parse("oracle://jnana:jnana@localhost:1521/FREEPDB1");
        assert_eq!(fields(&p), (Engine::Oracle, "localhost", 1521, "FREEPDB1", "jnana", "jnana"));
        let p = parse("tcps://scott:tiger@db:2484/ORCL");
        assert_eq!((p.engine, p.tls_mode), (Engine::Oracle, TlsMode::Require));
        let p = parse("  'postgres://u@[::1]:6543/x'  ");
        assert_eq!((p.host.as_str(), p.port), ("::1", 6543));
        assert!(connection_string("mongodb://x/y").unwrap_err().to_string().contains("mongodb"));
    }

    #[test]
    fn a_raw_password_in_any_form_reads_whole() {
        for s in [
            "postgres://kavi:/s3?c#r@db:5432/shop",
            "DATABASE_URL=postgres://kavi:/s3?c#r@db:5432/shop",
            "jdbc:postgresql://kavi:/s3?c#r@db:5432/shop",
            "psql postgres://kavi:/s3?c#r@db:5432/shop",
        ] {
            let p = parse(s);
            assert_eq!(fields(&p), (Engine::Postgres, "db", 5432, "shop", "kavi", "/s3?c#r"), "{s}");
            assert!(!p.notes.iter().any(|n| n.contains("s3")), "{s}: {:?}", p.notes);
        }
        let p = parse("kavi/s3/c@r@db:1521/FREEPDB1");
        assert_eq!(fields(&p), (Engine::Oracle, "db", 1521, "FREEPDB1", "kavi", "s3/c@r"));
        // Unreadable, and said without quoting any of it.
        for s in [
            "postgres://db/shop?password=s3&cret",
            "postgres:kavi:s3cret@db:1521/shop",
            "postgres:kavi:s3@cret@db:1521/shop",
            "postgres:kavi:s3/cret@db:1521/shop",
            "postgres:/kavi:s3cret@db:1521/shop",
            "kavi:s3cret@db:1521/shop",
        ] {
            let e = connection_string(s).expect_err(s).to_string();
            assert!(!e.contains("s3") && !e.contains("cret"), "{s}: {e}");
        }
    }

    #[test]
    fn jdbc_strings() {
        let p = parse("jdbc:postgresql://db.internal:5433/shop?user=nfs_ops&password=pw&ssl=true");
        assert_eq!(fields(&p), (Engine::Postgres, "db.internal", 5433, "shop", "nfs_ops", "pw"));
        assert_eq!((p.source, p.tls_mode), (SourceKind::Jdbc, TlsMode::Require));
        let p = parse("jdbc:mysql://10.0.4.12:3306/legacy?useSSL=true&serverTimezone=UTC");
        assert_eq!((p.engine, p.host.as_str(), p.database.as_str(), p.tls_mode), (Engine::MySql, "10.0.4.12", "legacy", TlsMode::Require));
        let p = parse("jdbc:mariadb://h/shop?sslMode=verify_identity");
        assert_eq!(p.tls_mode, TlsMode::VerifyFull);
        let p = parse("jdbc:oracle:thin:@db.prod.internal:1521:ORCL");
        assert_eq!((p.engine, p.host.as_str(), p.port, p.database.as_str()), (Engine::Oracle, "db.prod.internal", 1521, "ORCL"));
        assert_eq!(p.oracle_connect_by, OracleConnectBy::Sid);
        let p = parse("jdbc:oracle:thin:@//db:1522/sales.example.com");
        assert_eq!((p.port, p.database.as_str(), &p.oracle_connect_by), (1522, "sales.example.com", &OracleConnectBy::Service));
        let p = parse("jdbc:oracle:thin:scott/tiger@db:1521/FREEPDB1");
        assert_eq!((p.user.as_str(), p.password.as_str(), p.source), ("scott", "tiger", SourceKind::Jdbc));
        let p = parse("jdbc:oracle:thin:@(DESCRIPTION=(ADDRESS=(PROTOCOL=TCPS)(HOST=h)(PORT=2484))(CONNECT_DATA=(SERVICE_NAME=S)))");
        assert_eq!((p.host.as_str(), p.port, p.database.as_str(), p.tls_mode), ("h", 2484, "S", TlsMode::Require));
    }

    #[test]
    fn psql_command_lines() {
        let p = parse("psql -h db.prod.internal -p 5433 -U jnana -d shop");
        assert_eq!(fields(&p), (Engine::Postgres, "db.prod.internal", 5433, "shop", "jnana", ""));
        assert_eq!(p.source, SourceKind::Psql);
        let p = parse("PGPASSWORD='s3cr et' psql --host=db --port 6000 --username app shop");
        assert_eq!(fields(&p), (Engine::Postgres, "db", 6000, "shop", "app", "s3cr et"));
        let p = parse("psql shop jnana");
        assert_eq!((p.database.as_str(), p.user.as_str()), ("shop", "jnana"));
        let p = parse("psql \"host=db port=5434 dbname=shop user=me sslmode=verify-full\"");
        assert_eq!((p.host.as_str(), p.port, p.database.as_str(), p.user.as_str(), p.tls_mode), ("db", 5434, "shop", "me", TlsMode::VerifyFull));
        let p = parse("psql postgres://me:pw@db/shop -c 'select 1'");
        assert_eq!(fields(&p), (Engine::Postgres, "db", 5432, "shop", "me", "pw"));
        let p = parse("/usr/local/bin/psql -hlocalhost -Upostgres");
        assert_eq!((p.host.as_str(), p.user.as_str()), ("localhost", "postgres"));
        let p = parse("host=localhost port=5432 dbname=shop user=postgres");
        assert_eq!((p.source, p.database.as_str()), (SourceKind::Conninfo, "shop"));
    }

    #[test]
    fn mysql_command_lines() {
        let p = parse("mysql -h 10.0.4.12 -P 3307 -u jnana -pjnana shop");
        assert_eq!(fields(&p), (Engine::MySql, "10.0.4.12", 3307, "shop", "jnana", "jnana"));
        assert_eq!(p.source, SourceKind::MySqlCli);
        let p = parse("mysql -h db -u root -p -D shop");
        assert_eq!((p.database.as_str(), p.password.as_str()), ("shop", ""));
        assert!(p.notes.contains(&"The command asks for the password".to_string()));
        let p = parse("mariadb --host=db --port=3310 --user=app --password=pw --ssl-mode=REQUIRED --database=crm");
        assert_eq!(fields(&p), (Engine::MySql, "db", 3310, "crm", "app", "pw"));
        assert_eq!(p.tls_mode, TlsMode::Require);
        let p = parse("MYSQL_PWD=pw mysql -uroot -hlocalhost");
        assert_eq!((p.user.as_str(), p.password.as_str(), p.host.as_str()), ("root", "pw", "localhost"));
    }

    #[test]
    fn env_lines() {
        let p = parse("DATABASE_URL=postgres://u:p@db:5432/app");
        assert_eq!((p.source, p.database.as_str()), (SourceKind::EnvLine, "app"));
        assert!(p.notes.contains(&"From DATABASE_URL".to_string()));
        let p = parse("export DATABASE_URL=\"mysql://u@h/shop\"");
        assert_eq!((p.engine, p.source), (Engine::MySql, SourceKind::EnvLine));
        let p = parse("# app settings\nDEBUG=1\nDB_URL='oracle://a:b@h:1521/S'\n");
        assert_eq!((p.engine, p.database.as_str()), (Engine::Oracle, "S"));
        assert!(connection_string("DATABASE_URL=").is_err());
    }

    #[test]
    fn ezconnect_forms() {
        let p = parse("db.prod.internal:1521/FREEPDB1");
        assert_eq!((p.engine, p.source, p.database.as_str()), (Engine::Oracle, SourceKind::EzConnect, "FREEPDB1"));
        let p = parse("jnana/jnana@localhost:1521/FREEPDB1");
        assert_eq!(fields(&p), (Engine::Oracle, "localhost", 1521, "FREEPDB1", "jnana", "jnana"));
        let p = parse("scott@db:1521:ORCL");
        assert_eq!((p.user.as_str(), p.database.as_str(), &p.oracle_connect_by), ("scott", "ORCL", &OracleConnectBy::Sid));
        let p = parse("sqlplus system/oracle@//db:1522/XEPDB1");
        assert_eq!(fields(&p), (Engine::Oracle, "db", 1522, "XEPDB1", "system", "oracle"));
        let p = parse("(DESCRIPTION=(ADDRESS=(HOST=x)(PORT=1600))(CONNECT_DATA=(SID=Z)))");
        assert_eq!((p.source, p.port, p.database.as_str()), (SourceKind::Descriptor, 1600, "Z"));
    }

    /// An address with no scheme: the port says which database.
    #[test]
    fn an_address_without_a_scheme_goes_by_its_port() {
        for (s, engine, port) in [
            ("db:5432/shop", Engine::Postgres, 5432),
            ("db:5433/shop", Engine::Postgres, 5433),
            ("db:6543/shop", Engine::Postgres, 6543),
            ("localhost:5432", Engine::Postgres, 5432),
            ("db:3306/shop", Engine::MySql, 3306),
            ("db:3307/shop", Engine::MySql, 3307),
            ("db:1522/sales", Engine::Oracle, 1522),
            ("db:2484/sales", Engine::Oracle, 2484),
            ("db/sales.example.com", Engine::Oracle, 1521),
        ] {
            let p = parse(s);
            assert_eq!((p.engine, p.port), (engine, port), "{s}");
        }
        assert_eq!(fields(&parse("me:pw@db:5432/shop")), (Engine::Postgres, "db", 5432, "shop", "me", "pw"));
        let said = |s: &str| connection_string(s).expect_err(s).to_string();
        assert!(said("db:6000/shop").starts_with("Port 6000 doesn’t say which database"));
        assert_eq!(said("db.example.com"), SERVER_ONLY);
        assert_eq!(said("app@db.example.com"), SAY_WHICH);
        assert_eq!(said("www.example.com/shop"), WEB_ADDRESS);
        assert_eq!(said("example.com/docs/connect"), WEB_ADDRESS);
    }

    /// What is copied along with a string, and the usual slips.
    #[test]
    fn a_slip_is_read_right_or_answered_in_one_sentence() {
        for s in [
            "“postgres://me@db/shop”",
            "postgres://me@db/shop;",
            "postgres://me@db/shop/",
            "$ psql postgres://me@db/shop",
            "postgresql+psycopg2://me@db/shop",
            "postgres://me@db/shop'",
            "database_url=postgres://me@db/shop",
            "DATABASE_URL: postgres://me@db/shop",
            "export DATABASE_URL=\"postgres://me@db/shop\";",
        ] {
            assert_eq!(fields(&parse(s)), (Engine::Postgres, "db", 5432, "shop", "me", ""), "{s}");
        }
        for s in ["mysql+pymysql://me@db/shop", "mysql2://me@db/shop", "mysqlx://me@db:3306/shop"] {
            assert_eq!(parse(s).engine, Engine::MySql, "{s}");
        }
        assert_eq!(parse("pgsql://me@db/shop").engine, Engine::Postgres);
        let said = |s: &str| connection_string(s).expect_err(s).to_string();
        assert_eq!(said("postgres:me@db/shop"), "Write // after “postgres:” and paste it again.");
        assert_eq!(said("postgres://me@db /shop"), SPACE_INSIDE);
    }

    #[test]
    fn rejects_noise_and_hides_passwords() {
        for junk in ["", "hello world", "SELECT * FROM t", "localhost"] {
            assert!(connection_string(junk).is_err(), "{junk:?}");
        }
        let p = parse("postgres://u:topsecret@h/db");
        assert!(!format!("{p:?}").contains("topsecret"));
        let prof = p.to_profile();
        assert_eq!((prof.password.as_str(), prof.database.as_str()), ("topsecret", "db"));
        let mut existing = ConnectionProfile::new(Engine::MySql);
        existing.name = "keep me".into();
        existing.password = "old".into();
        parse("postgres://u@h/db").apply_to(&mut existing);
        assert_eq!((existing.engine, existing.name.as_str(), existing.password.as_str()), (Engine::Postgres, "keep me", "old"));
    }
}
