//! Connection URLs: `postgres://`, `mysql://`, `oracle://` / `tcps://`, and
//! Oracle EZConnect (`host:port/service`) when the engine is known.

use anyhow::{Result, anyhow, bail};

use super::{ConnectionProfile, Engine, TlsMode};

const SCHEMES_HINT: &str = "Use postgres://, mysql:// or oracle://";

impl ConnectionProfile {
    /// Parses a connection URL; the scheme picks the engine.
    ///
    /// - `postgres://` or `postgresql://`; `?sslmode=` sets the [`TlsMode`]
    ///   (`disable`, `allow`/`prefer`, `require`, `verify-ca`, `verify-full`).
    /// - `mysql://` or `mariadb://`; `?ssl-mode=` (`DISABLED`, `PREFERRED`,
    ///   `REQUIRED`, `VERIFY_CA`, `VERIFY_IDENTITY`) or `?ssl=true|false` sets
    ///   it. The database may be empty.
    /// - `oracle://user:pass@host:port/SERVICE`; `tcps://…` is Oracle over TLS.
    ///
    /// User, password and database are percent-decoded, IPv6 hosts go in
    /// brackets (`[::1]`), and an omitted port is the engine's default.
    /// Unknown query parameters are ignored.
    pub fn from_url(url: &str) -> Result<ConnectionProfile> {
        let url = url.trim();
        let Some((scheme, rest)) = url.split_once("://") else {
            bail!("“{url}” has no scheme. {SCHEMES_HINT}, or choose the engine and enter host:port/database.");
        };
        let (engine, tls) = match scheme.to_ascii_lowercase().as_str() {
            "postgres" | "postgresql" => (Engine::Postgres, false),
            "mysql" | "mariadb" => (Engine::MySql, false),
            "oracle" | "tcp" => (Engine::Oracle, false),
            "tcps" => (Engine::Oracle, true),
            other => bail!("Unknown scheme “{other}”. {SCHEMES_HINT}."),
        };
        parse(engine, rest, tls)
    }

    /// Like [`ConnectionProfile::from_url`] for a known engine, also accepting a
    /// string without a scheme (Oracle EZConnect `host:port/service`, or the
    /// same form for the other engines). A scheme for another engine is an error.
    pub fn from_url_for(engine: Engine, s: &str) -> Result<ConnectionProfile> {
        let s = s.trim();
        if s.contains("://") {
            let p = Self::from_url(s)?;
            if p.engine != engine {
                bail!("This is a {} URL, but the connection is {}.", p.engine.label(), engine.label());
            }
            return Ok(p);
        }
        let s = s.strip_prefix("//").unwrap_or(s);
        parse(engine, s, false)
    }

    /// The profile as a URL. With `include_password == false` the password is
    /// left out entirely (no placeholder).
    pub fn to_url(&self, include_password: bool) -> String {
        let scheme = match self.engine {
            Engine::Postgres => "postgres",
            Engine::MySql => "mysql",
            Engine::Oracle if self.tls_mode.requires_tls() => "tcps",
            Engine::Oracle => "oracle",
        };
        let mut out = format!("{scheme}://");
        if !self.user.is_empty() || (include_password && !self.password.is_empty()) {
            out.push_str(&encode(&self.user));
            if include_password && !self.password.is_empty() {
                out.push(':');
                out.push_str(&encode(&self.password));
            }
            out.push('@');
        }
        if self.host.contains(':') {
            out.push_str(&format!("[{}]", self.host));
        } else {
            out.push_str(&self.host);
        }
        out.push_str(&format!(":{}", self.port));
        if !self.database.is_empty() {
            out.push('/');
            out.push_str(&encode(&self.database));
        }
        let mode = match (self.engine, self.tls_mode) {
            (Engine::Oracle, _) | (_, TlsMode::Prefer) => None,
            (Engine::Postgres, TlsMode::Off) => Some("?sslmode=disable"),
            (Engine::Postgres, TlsMode::Require) => Some("?sslmode=require"),
            (Engine::Postgres, TlsMode::VerifyCa) => Some("?sslmode=verify-ca"),
            (Engine::Postgres, TlsMode::VerifyFull) => Some("?sslmode=verify-full"),
            (Engine::MySql, TlsMode::Off) => Some("?ssl-mode=DISABLED"),
            (Engine::MySql, TlsMode::Require) => Some("?ssl-mode=REQUIRED"),
            (Engine::MySql, TlsMode::VerifyCa) => Some("?ssl-mode=VERIFY_CA"),
            (Engine::MySql, TlsMode::VerifyFull) => Some("?ssl-mode=VERIFY_IDENTITY"),
        };
        if let Some(mode) = mode {
            out.push_str(mode);
        }
        out
    }
}

pub(crate) fn parse(engine: Engine, rest: &str, scheme_tls: bool) -> Result<ConnectionProfile> {
    let mut p = ConnectionProfile::new(engine);
    if scheme_tls {
        p.tls_mode = TlsMode::Require;
    }
    let (main, query) = match rest.split_once('?') {
        Some((m, q)) => (m, Some(q)),
        None => (rest, None),
    };
    let (authority, path) = match main.find('/') {
        Some(i) => (&main[..i], Some(&main[i + 1..])),
        None => (main, None),
    };
    // rsplit: a raw '@' in an unencoded password still parses.
    let (userinfo, hostport) = match authority.rsplit_once('@') {
        Some((u, h)) => (Some(u), h),
        None => (None, authority),
    };
    if let Some(userinfo) = userinfo {
        let (user, password) = match userinfo.split_once(':') {
            Some((u, pw)) => (u, Some(pw)),
            None => (userinfo, None),
        };
        let user = decode(user, "user name")?;
        if !user.is_empty() {
            p.user = user;
        }
        if let Some(pw) = password {
            p.password = decode(pw, "password")?;
        }
    }

    let (host, port) = if let Some(after) = hostport.strip_prefix('[') {
        let (host, tail) = after.split_once(']').ok_or_else(|| anyhow!("Missing “]” after the IPv6 address “[{after}”."))?;
        match tail {
            "" => (host, None),
            t => match t.strip_prefix(':') {
                Some(port) => (host, Some(port)),
                None => bail!("Unexpected “{t}” after the IPv6 address [{host}]."),
            },
        }
    } else {
        match hostport.rsplit_once(':') {
            Some((h, port)) => (h, Some(port)),
            None => (hostport, None),
        }
    };
    if !host.is_empty() {
        p.host = decode(host, "host")?;
    }
    if let Some(port) = port.filter(|s| !s.is_empty()) {
        p.port = port.parse().map_err(|_| anyhow!("Invalid port “{port}”: expected a number from 1 to 65535."))?;
        if p.port == 0 {
            bail!("Invalid port “0”: expected a number from 1 to 65535.");
        }
    }
    if let Some(path) = path {
        let db = decode(path.trim_end_matches('/'), "database")?;
        if !db.is_empty() || engine == Engine::MySql {
            p.database = db;
        }
    }

    for pair in query.unwrap_or_default().split('&').filter(|s| !s.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let key = decode(k, "parameter")?.to_ascii_lowercase();
        let value = decode(v, "parameter")?;
        match (engine, key.as_str()) {
            (Engine::Postgres, "sslmode") => {
                p.tls_mode = match value.to_ascii_lowercase().as_str() {
                    "disable" => TlsMode::Off,
                    "allow" | "prefer" => TlsMode::Prefer,
                    "require" => TlsMode::Require,
                    "verify-ca" => TlsMode::VerifyCa,
                    "verify-full" => TlsMode::VerifyFull,
                    other => bail!("Unknown sslmode “{other}”. Use disable, prefer, require, verify-ca or verify-full."),
                }
            }
            (Engine::MySql, "ssl-mode" | "sslmode" | "ssl_mode") => {
                p.tls_mode = match value.to_ascii_uppercase().as_str() {
                    "DISABLED" => TlsMode::Off,
                    "PREFERRED" => TlsMode::Prefer,
                    "REQUIRED" => TlsMode::Require,
                    "VERIFY_CA" => TlsMode::VerifyCa,
                    "VERIFY_IDENTITY" => TlsMode::VerifyFull,
                    other => bail!(
                        "Unknown ssl-mode “{other}”. Use DISABLED, PREFERRED, REQUIRED, VERIFY_CA or VERIFY_IDENTITY."
                    ),
                }
            }
            (Engine::MySql, "ssl") => {
                p.tls_mode = match value.to_ascii_lowercase().as_str() {
                    "true" | "1" | "yes" => TlsMode::Require,
                    "false" | "0" | "no" => TlsMode::Off,
                    other => bail!("Unknown ssl value “{other}”. Use true or false."),
                }
            }
            _ => {}
        }
    }
    Ok(p)
}

pub(crate) fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub(crate) fn decode(s: &str, what: &str) -> Result<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = s.get(i + 1..i + 3).filter(|h| h.len() == 2);
            let byte = hex.and_then(|h| u8::from_str_radix(h, 16).ok());
            match byte {
                Some(b) => out.push(b),
                None => bail!(
                    "Invalid percent-encoding in the {what} near “{}”.",
                    s.get(i..s.len().min(i + 3)).unwrap_or("%")
                ),
            }
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| anyhow!("The {what} is not valid UTF-8 after percent-decoding."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(p: &ConnectionProfile) {
        let url = p.to_url(true);
        let q = ConnectionProfile::from_url(&url).unwrap_or_else(|e| panic!("{url}: {e}"));
        assert_eq!(
            (q.engine, &q.host, q.port, &q.database, &q.user, &q.password, q.tls_mode),
            (p.engine, &p.host, p.port, &p.database, &p.user, &p.password, p.tls_mode),
            "{url}"
        );
    }

    #[test]
    fn postgres() {
        let p = ConnectionProfile::from_url("postgresql://app:s%40cr%3At@db.example.com:6543/shop?sslmode=verify-full&application_name=x").unwrap();
        assert_eq!(p.engine, Engine::Postgres);
        assert_eq!((p.user.as_str(), p.password.as_str()), ("app", "s@cr:t"));
        assert_eq!((p.host.as_str(), p.port, p.database.as_str(), p.tls_mode), ("db.example.com", 6543, "shop", TlsMode::VerifyFull));
        let d = ConnectionProfile::from_url("postgres://localhost").unwrap();
        assert_eq!((d.port, d.user.as_str(), d.database.as_str()), (5432, "postgres", "postgres"));
        roundtrip(&p);
    }

    #[test]
    fn mysql() {
        let p = ConnectionProfile::from_url("mariadb://jnana:jnana@127.0.0.1/?ssl=true").unwrap();
        assert_eq!((p.engine, p.port, p.database.as_str(), p.tls_mode), (Engine::MySql, 3306, "", TlsMode::Require));
        let q = ConnectionProfile::from_url("mysql://u@h:3307/shop?ssl-mode=VERIFY_IDENTITY").unwrap();
        assert_eq!(q.tls_mode, TlsMode::VerifyFull);
        assert_eq!(q.password, "");
        roundtrip(&p);
        roundtrip(&q);
    }

    #[test]
    fn oracle() {
        let p = ConnectionProfile::from_url("oracle://jnana:jnana@localhost:1521/FREEPDB1").unwrap();
        assert_eq!((p.engine, p.database.as_str(), p.tls_mode), (Engine::Oracle, "FREEPDB1", TlsMode::Off));
        let t = ConnectionProfile::from_url("tcps://scott@db:2484/ORCL").unwrap();
        assert_eq!(t.tls_mode, TlsMode::Require);
        assert_eq!(t.to_url(false), "tcps://scott@db:2484/ORCL");
        let ez = ConnectionProfile::from_url_for(Engine::Oracle, "dbhost:1522/SALES.example.com").unwrap();
        assert_eq!((ez.host.as_str(), ez.port, ez.database.as_str()), ("dbhost", 1522, "SALES.example.com"));
        assert!(ConnectionProfile::from_url_for(Engine::Oracle, "postgres://x/y").is_err());
        roundtrip(&p);
        roundtrip(&t);
    }

    /// Oracle proxy authentication is written in the user: `proxy[target]`.
    #[test]
    fn oracle_proxy_user() {
        let p = ConnectionProfile::from_url("oracle://app_proxy[app_owner]:secret@db:1521/SVC").unwrap();
        assert_eq!((p.user.as_str(), p.password.as_str(), p.host.as_str()), ("app_proxy[app_owner]", "secret", "db"));
        roundtrip(&p);
    }

    #[test]
    fn ipv6_and_special_passwords() {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.host = "::1".into();
        p.password = "p@ss:w/rd?#%&= ünï".into();
        p.user = "us er".into();
        p.database = "my db".into();
        let url = p.to_url(true);
        assert!(url.contains("[::1]:5432"), "{url}");
        roundtrip(&p);
        let q = ConnectionProfile::from_url("mysql://root@[fe80::1]/").unwrap();
        assert_eq!((q.host.as_str(), q.port), ("fe80::1", 3306));
    }

    #[test]
    fn password_left_out() {
        let p = ConnectionProfile::from_url("postgres://a:secret@h/db").unwrap();
        let url = p.to_url(false);
        assert_eq!(url, "postgres://a@h:5432/db");
        assert!(!url.contains("secret") && !url.contains('*'));
    }

    #[test]
    fn errors_name_the_problem() {
        let e = ConnectionProfile::from_url("mongodb://x").unwrap_err().to_string();
        assert!(e.contains("Unknown scheme “mongodb”") && e.contains("postgres://"), "{e}");
        let e = ConnectionProfile::from_url("localhost:5432/db").unwrap_err().to_string();
        assert!(e.contains("no scheme"), "{e}");
        let e = ConnectionProfile::from_url("postgres://h:99999/db").unwrap_err().to_string();
        assert!(e.contains("Invalid port “99999”"), "{e}");
        let e = ConnectionProfile::from_url("postgres://h/db?sslmode=sometimes").unwrap_err().to_string();
        assert!(e.contains("sslmode"), "{e}");
        let e = ConnectionProfile::from_url("postgres://a:%zz@h/db").unwrap_err().to_string();
        assert!(e.contains("percent-encoding in the password"), "{e}");
    }
}
