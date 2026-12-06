//! "Find local databases": probes localhost on the engines' usual ports and
//! asks Docker (when its CLI is installed) for running database containers.

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use super::{ConnectionProfile, Engine, Environment};

/// The ports probed on localhost.
pub const PORTS: [u16; 6] = [5432, 5433, 3306, 3307, 1521, 1522];
const PROBE_TIMEOUT: Duration = Duration::from_millis(400);
const DOCKER_TIMEOUT: Duration = Duration::from_secs(3);

/// A database found on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub engine: Engine,
    /// "PostgreSQL", "MySQL", "MariaDB", "Oracle Free"…
    pub product: String,
    /// "16.4", "11.4", "23ai" — where it can be read (MySQL greeting, image tag).
    pub version: Option<String>,
    pub host: String,
    pub port: u16,
    /// Database (or Oracle service) to open, when known.
    pub database: Option<String>,
    /// User to sign in as, when the container says (never a password).
    pub user: Option<String>,
    /// The Docker container's name, when it came from Docker.
    pub container: Option<String>,
}

impl Found {
    /// Where it is, for the list: "localhost:5432 · shop" or
    /// "Docker “oracle” · 1521 / FREEPDB1".
    pub fn location(&self) -> String {
        match &self.container {
            Some(name) => match &self.database {
                Some(db) => format!("Docker “{name}” · {} / {db}", self.port),
                None => format!("Docker “{name}” · {}", self.port),
            },
            None => match &self.database {
                Some(db) => format!("{}:{} · {db}", self.host, self.port),
                None => format!("{}:{}", self.host, self.port),
            },
        }
    }

    /// A new profile filled in from what was found (no password).
    pub fn to_profile(&self) -> ConnectionProfile {
        let mut p = ConnectionProfile::new(self.engine);
        p.host = self.host.clone();
        p.port = self.port;
        if let Some(db) = &self.database {
            p.database = db.clone();
        }
        if let Some(u) = &self.user {
            p.user = u.clone();
        }
        p.environment = Some(Environment::Local);
        // The greeting (or the container's image) tells MariaDB from MySQL.
        if self.engine == Engine::MySql {
            p.server_flavor = match self.product.as_str() {
                "MariaDB" => Some(crate::Flavor::MariaDb),
                "MySQL" if self.version.is_some() => Some(crate::Flavor::MySql),
                _ => None,
            };
        }
        p.name = p.suggested_name();
        p
    }
}

/// Probes localhost and Docker at the same time; every probe has a short
/// limit, so this returns within a few seconds even when nothing answers.
pub async fn local() -> Vec<Found> {
    let probes = futures::future::join_all(PORTS.iter().map(|&port| probe_port("127.0.0.1", port)));
    let docker = tokio::task::spawn_blocking(docker_containers);
    let (ports, docker) = tokio::join!(probes, docker);
    let containers = docker.unwrap_or_default();
    merge(ports.into_iter().flatten().collect(), containers)
}

/// Combines port probes and containers: a container publishing a probed
/// port enriches that entry; one whose port was not probed is added.
fn merge(mut found: Vec<Found>, containers: Vec<Found>) -> Vec<Found> {
    for c in containers {
        match found.iter_mut().find(|f| f.port == c.port) {
            Some(f) => {
                if f.engine == c.engine || f.version.is_none() {
                    f.engine = c.engine;
                    f.container = c.container;
                    if c.product != f.product && f.version.is_none() {
                        f.product = c.product;
                    }
                    f.version = f.version.take().or(c.version);
                    f.database = f.database.take().or(c.database);
                    f.user = f.user.take().or(c.user);
                }
            }
            None => found.push(c),
        }
    }
    found.sort_by_key(|f| (Engine::ALL.iter().position(|e| *e == f.engine), f.port));
    found
}

pub(crate) async fn probe_port(host: &str, port: u16) -> Option<Found> {
    let addr = format!("{host}:{port}");
    let mut s = tokio::time::timeout(PROBE_TIMEOUT, TcpStream::connect(&addr)).await.ok()?.ok()?;
    let base = |engine: Engine, product: &str, version: Option<String>| Found {
        engine,
        product: product.into(),
        version,
        host: "localhost".into(),
        port,
        database: None,
        user: None,
        container: None,
    };
    // MySQL talks first.
    let mut head = [0u8; 4];
    if let Ok(Ok(_)) = tokio::time::timeout(PROBE_TIMEOUT, s.read_exact(&mut head)).await {
        let len = u32::from_le_bytes([head[0], head[1], head[2], 0]) as usize;
        if (1..=1024).contains(&len) {
            let mut body = vec![0u8; len];
            if let Ok(Ok(_)) = tokio::time::timeout(PROBE_TIMEOUT, s.read_exact(&mut body)).await
                && let Ok(g) = super::tls::parse_mysql_greeting(&body)
            {
                let (product, version) = mysql_product(&g.version);
                return Some(base(Engine::MySql, product, Some(version)));
            }
        }
        return None;
    }
    // PostgreSQL answers an SSLRequest with one byte.
    if let Ok(Ok(mut s)) = tokio::time::timeout(PROBE_TIMEOUT, TcpStream::connect(&addr)).await {
        let _ = s.write_all(&[0, 0, 0, 8, 0x04, 0xd2, 0x16, 0x2f]).await;
        let mut b = [0u8; 1];
        if let Ok(Ok(_)) = tokio::time::timeout(PROBE_TIMEOUT, s.read_exact(&mut b)).await
            && matches!(b[0], b'S' | b'N')
        {
            return Some(base(Engine::Postgres, "PostgreSQL", None));
        }
    }
    // An Oracle listener says nothing to either; trust its usual ports.
    matches!(port, 1521 | 1522).then(|| base(Engine::Oracle, "Oracle", None))
}

/// "11.4.2-MariaDB-ubu2404" → ("MariaDB", "11.4"); "8.4.0" → ("MySQL", "8.4").
fn mysql_product(version: &str) -> (&'static str, String) {
    let product = if version.to_ascii_lowercase().contains("mariadb") { "MariaDB" } else { "MySQL" };
    // MariaDB 10 used to report "5.5.5-10.x.y-MariaDB".
    let v = version.strip_prefix("5.5.5-").unwrap_or(version);
    let num: Vec<&str> = v.split(|c: char| !c.is_ascii_digit() && c != '.').next().unwrap_or(v).split('.').take(2).collect();
    (product, num.join("."))
}

/// Runs `docker` with `args`, killing it after [`DOCKER_TIMEOUT`]. `None`
/// when the CLI is missing, fails or is too slow.
fn docker(args: &[&str]) -> Option<String> {
    cli("docker", args)
}

/// Runs `program` (docker or podman) with `args`, like [`docker`].
fn cli(program: &str, args: &[&str]) -> Option<String> {
    let mut child = std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let started = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) | Err(_) => return None,
            Ok(None) if started.elapsed() > DOCKER_TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
        }
    }
    let mut out = String::new();
    std::io::Read::read_to_string(&mut child.stdout.take()?, &mut out).ok()?;
    Some(out)
}

/// The running containers of `program` (docker or podman) with the
/// databases they publish, each with the container's environment (one
/// `KEY=value` per line) and image. `None` when the CLI is missing or not
/// running.
pub(crate) fn containers_of(program: &str) -> Option<Vec<(Found, String, String)>> {
    let list = cli(program, &["ps", "--format", "{{.Names}}\t{{.Image}}\t{{.Ports}}"])?;
    let mut out = Vec::new();
    for line in list.lines() {
        let mut cols = line.split('\t');
        let (Some(name), Some(image), Some(ports)) = (cols.next(), cols.next(), cols.next()) else { continue };
        let entries = container_entries(name, image, ports, "");
        if entries.is_empty() {
            continue;
        }
        let env = cli(program, &["inspect", "--format", "{{range .Config.Env}}{{println .}}{{end}}", name]).unwrap_or_default();
        for f in container_entries(name, image, ports, &env) {
            out.push((f, env.clone(), image.to_string()));
        }
    }
    Some(out)
}

/// The password a database container was started with, for `user` (the
/// container's own user, `None` for the engine's admin): `POSTGRES_PASSWORD`,
/// `MYSQL_PASSWORD` / `MYSQL_ROOT_PASSWORD` (and the `MARIADB_` ones),
/// `APP_USER_PASSWORD` / `ORACLE_PASSWORD`. Only found connections use it;
/// "Find local databases" never reads passwords.
pub(crate) fn container_password(engine: Engine, user: Option<&str>, env: &str) -> Option<String> {
    let var = |k: &str| env.lines().find_map(|l| l.strip_prefix(k).and_then(|r| r.strip_prefix('='))).map(str::to_string).filter(|v| !v.is_empty());
    let admin = user.is_none() || matches!(user, Some("root" | "system" | "postgres"));
    match engine {
        Engine::Postgres => var("POSTGRES_PASSWORD"),
        Engine::MySql if admin => var("MYSQL_ROOT_PASSWORD").or_else(|| var("MARIADB_ROOT_PASSWORD")),
        Engine::MySql => var("MYSQL_PASSWORD").or_else(|| var("MARIADB_PASSWORD")),
        Engine::Oracle if admin => var("ORACLE_PASSWORD"),
        Engine::Oracle => var("APP_USER_PASSWORD"),
    }
}

fn docker_containers() -> Vec<Found> {
    let Some(list) = docker(&["ps", "--format", "{{.Names}}\t{{.Image}}\t{{.Ports}}"]) else { return Vec::new() };
    let mut found = Vec::new();
    for line in list.lines() {
        let mut cols = line.split('\t');
        let (Some(name), Some(image), Some(ports)) = (cols.next(), cols.next(), cols.next()) else { continue };
        let env = docker(&["inspect", "--format", "{{range .Config.Env}}{{println .}}{{end}}", name]).unwrap_or_default();
        found.extend(container_entries(name, image, ports, &env));
    }
    found
}

/// The databases a container publishes on the host. `env` is its
/// environment, one `KEY=value` per line (only names and users are read).
pub(crate) fn container_entries(name: &str, image: &str, ports: &str, env: &str) -> Vec<Found> {
    let img = image.to_ascii_lowercase();
    let by_image = if img.contains("postgres") || img.contains("postgis") || img.contains("timescale") {
        Some(Engine::Postgres)
    } else if img.contains("mysql") || img.contains("mariadb") || img.contains("percona") {
        Some(Engine::MySql)
    } else if img.contains("oracle") || img.contains("gvenzl") {
        Some(Engine::Oracle)
    } else {
        None
    };
    let var = |k: &str| {
        env.lines().find_map(|l| l.strip_prefix(k).and_then(|r| r.strip_prefix('='))).map(str::to_string).filter(|v| !v.is_empty())
    };
    let tag = image.rsplit_once(':').map(|(_, t)| t.to_string()).filter(|t| t != "latest" && !t.contains('/'));
    let mut out = Vec::new();
    // "0.0.0.0:5432->5432/tcp, :::5432->5432/tcp"
    for mapping in ports.split(',').map(str::trim) {
        let Some((host_side, container_side)) = mapping.split_once("->") else { continue };
        let Some(host_port) = host_side.rsplit(':').next().and_then(|p| p.parse::<u16>().ok()) else { continue };
        let Some(inner) = container_side.split('/').next().and_then(|p| p.parse::<u16>().ok()) else { continue };
        let engine = match (by_image, inner) {
            (Some(e), p) if p == e.default_port() => e,
            (None, 5432) => Engine::Postgres,
            (None, 3306) => Engine::MySql,
            (None, 1521) => Engine::Oracle,
            _ => continue,
        };
        if out.iter().any(|f: &Found| f.port == host_port) {
            continue;
        }
        let (product, database, user) = match engine {
            Engine::Postgres => ("PostgreSQL", var("POSTGRES_DB").or_else(|| var("POSTGRES_USER")), var("POSTGRES_USER").or(Some("postgres".into()))),
            Engine::MySql => (
                if img.contains("mariadb") { "MariaDB" } else { "MySQL" },
                var("MYSQL_DATABASE").or_else(|| var("MARIADB_DATABASE")),
                var("MYSQL_USER").or_else(|| var("MARIADB_USER")),
            ),
            Engine::Oracle => (
                if img.contains("free") { "Oracle Free" } else if img.contains("-xe") || img.contains("/xe") { "Oracle XE" } else { "Oracle" },
                Some(if img.contains("free") { "FREEPDB1".to_string() } else if img.contains("xe") { "XEPDB1".to_string() } else { "ORCLPDB1".to_string() }),
                var("APP_USER"),
            ),
        };
        let version = match (engine, &tag) {
            (Engine::Oracle, Some(t)) if t.starts_with("23") => Some("23ai".to_string()),
            (_, Some(t)) => Some(t.split('-').next().unwrap_or(t).to_string()),
            (_, None) => None,
        };
        out.push(Found {
            engine,
            product: product.into(),
            version,
            host: "localhost".into(),
            port: host_port,
            database,
            user,
            container: Some(name.to_string()),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_containers() {
        let env = "POSTGRES_PASSWORD=jnana\nPOSTGRES_DB=shop\nPATH=/usr/bin\n";
        let pg = container_entries("pg", "postgres:16.4", "0.0.0.0:5432->5432/tcp, :::5432->5432/tcp", env);
        assert_eq!(pg.len(), 1);
        assert_eq!((pg[0].engine, pg[0].port, pg[0].version.as_deref(), pg[0].database.as_deref()), (Engine::Postgres, 5432, Some("16.4"), Some("shop")));
        assert!(!format!("{pg:?}").contains("jnana"), "never the password");
        let ora = container_entries("oracle", "gvenzl/oracle-free:23-slim", "0.0.0.0:1521->1521/tcp", "APP_USER=jnana\n");
        assert_eq!((ora[0].product.as_str(), ora[0].version.as_deref(), ora[0].database.as_deref()), ("Oracle Free", Some("23ai"), Some("FREEPDB1")));
        assert_eq!(ora[0].location(), "Docker “oracle” · 1521 / FREEPDB1");
        let my = container_entries("db", "mariadb:11.4", "127.0.0.1:3307->3306/tcp", "MARIADB_DATABASE=crm\nMARIADB_USER=app");
        assert_eq!((my[0].product.as_str(), my[0].port, my[0].user.as_deref()), ("MariaDB", 3307, Some("app")));
        assert!(container_entries("web", "nginx:1", "0.0.0.0:80->80/tcp", "").is_empty());
        assert!(container_entries("x", "redis", "6379/tcp", "").is_empty());
    }

    #[test]
    fn versions_and_merge() {
        assert_eq!(mysql_product("11.4.2-MariaDB-ubu2404"), ("MariaDB", "11.4".to_string()));
        assert_eq!(mysql_product("5.5.5-10.6.12-MariaDB"), ("MariaDB", "10.6".to_string()));
        assert_eq!(mysql_product("8.4.0"), ("MySQL", "8.4".to_string()));
        let port = Found {
            engine: Engine::Postgres,
            product: "PostgreSQL".into(),
            version: None,
            host: "localhost".into(),
            port: 5432,
            database: None,
            user: None,
            container: None,
        };
        let docker = container_entries("pg", "postgres:16.4", "0.0.0.0:5432->5432/tcp", "POSTGRES_DB=shop");
        let merged = merge(vec![port], docker);
        assert_eq!(merged.len(), 1);
        assert_eq!((merged[0].version.as_deref(), merged[0].container.as_deref()), (Some("16.4"), Some("pg")));
        let p = merged[0].to_profile();
        assert_eq!((p.database.as_str(), p.name.as_str(), p.environment), ("shop", "shop on localhost", Some(Environment::Local)));
    }

    #[test]
    fn finds_the_local_servers() {
        if std::env::var("JNANA_LIVE_TESTS").is_ok_and(|v| v == "1") {
            let found = crate::runtime().block_on(local());
            assert!(found.iter().any(|f| f.engine == Engine::Postgres && f.port == 5432), "{found:?}");
            assert!(found.iter().any(|f| f.engine == Engine::MySql && f.version.is_some()), "{found:?}");
        }
    }
}
