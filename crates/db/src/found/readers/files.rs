//! The user's own files: shell history (hosts, users and databases from
//! psql, mysql, sqlplus and usql commands; never passwords), project folders
//! (`.env`, `docker-compose.yml`, `database.yml`) and environment variables.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::gui::from_string;
use super::util::{folder_of, hit, project_dirs, read_tail, read_text, unquote};
use super::{Hit, Read};
use crate::{ConnectionProfile, Engine, Environment, OracleConnectBy};

// ---------------------------------------------------------------------------
// Shell history
// ---------------------------------------------------------------------------

/// Only the recent end of a history is read.
const HISTORY_TAIL: u64 = 4 * 1024 * 1024;

pub(crate) fn history_files(home: &Path) -> Vec<(PathBuf, &'static str)> {
    vec![
        (home.join(".bash_history"), "bash"),
        (home.join(".zsh_history"), "zsh"),
        (home.join(".histfile"), "zsh"),
        (home.join(".local/share/fish/fish_history"), "fish"),
    ]
}

pub(crate) fn shell_history(home: &Path) -> Read {
    let mut hits = Vec::new();
    let mut any = false;
    for (path, shell) in history_files(home) {
        let Some(text) = read_tail(&path, HISTORY_TAIL) else { continue };
        any = true;
        hits.extend(history_parse(&text, shell));
    }
    let note = if !any { Some("No history".into()) } else { None };
    Read { hits, found: None, note }
}

const CLIENTS: &[&str] = &["psql", "pgcli", "mysql", "mariadb", "mycli", "sqlplus", "sql", "sqlcl", "usql"];

/// The connections the database commands of one history opened, one per
/// database, with how often. Passwords on the command line are dropped.
pub(crate) fn history_parse(text: &str, shell: &str) -> Vec<Hit> {
    let mut seen: HashMap<String, (ConnectionProfile, usize)> = HashMap::new();
    let mut order = Vec::new();
    for raw in text.lines() {
        // zsh extended: ": 1700000000:0;psql …"; fish: "- cmd: psql …".
        let line = match raw.strip_prefix(": ").and_then(|r| r.split_once(';')) {
            Some((_, cmd)) => cmd,
            None => raw.strip_prefix("- cmd: ").unwrap_or(raw),
        };
        let Some(p) = history_command(line) else { continue };
        let key = crate::found::key(&p);
        match seen.get_mut(&key) {
            Some((_, n)) => *n += 1,
            None => {
                order.push(key.clone());
                seen.insert(key, (p, 1));
            }
        }
    }
    let label = format!("Shell history ({shell})");
    order
        .into_iter()
        .filter_map(|k| seen.remove(&k))
        .map(|(p, n)| {
            let mut h = hit("shell_history", label.clone(), Some(format!("used {n} {}", if n == 1 { "time" } else { "times" })), p);
            h.history = n;
            h
        })
        .collect()
}

/// One history line as a connection, when it runs a database client with
/// something to connect to. Never keeps a password.
pub(crate) fn history_command(line: &str) -> Option<ConnectionProfile> {
    let line = line.trim();
    // The first command of a pipeline or list.
    let line = line.split(['|', ';']).next()?.split("&&").next()?.trim();
    let line = line.strip_prefix("sudo ").unwrap_or(line).trim();
    let words: Vec<&str> = line.split_whitespace().collect();
    let cmd_at = words.iter().position(|w| !(w.contains('=') && !w.starts_with('-')))?;
    let cmd = words[cmd_at].rsplit('/').next()?;
    if !CLIENTS.contains(&cmd) || words.len() <= cmd_at + 1 {
        return None;
    }
    // Only the command itself: no `PGPASSWORD=` in front.
    let command = words[cmd_at..].join(" ");
    let url = words[cmd_at + 1..].iter().map(|w| unquote(w)).find(|w| w.contains("://"));
    let mut p = if cmd == "usql" {
        let url = words[cmd_at + 1..].iter().find(|w| !w.starts_with('-'))?;
        super::cli::usql_url(unquote(url))?
    } else if let Some(url) = url {
        from_string(url)?
    } else {
        let parsed = crate::parse::connection_string(&command).ok()?;
        let mut p = parsed.to_profile();
        // `sqlplus scott@ORCL`: a bare word after @ is a TNS alias.
        if p.engine == Engine::Oracle
            && let Some(target) = command.rsplit_once('@').map(|(_, t)| t.split_whitespace().next().unwrap_or(""))
            && !target.is_empty()
            && !target.contains(['/', ':', '.', '('])
        {
            p.engine_settings.oracle.connect_by = OracleConnectBy::Tns(target.to_string());
            p.database.clear();
            p.host = "localhost".into();
        }
        p
    };
    p.password.clear();
    Some(p)
}

// ---------------------------------------------------------------------------
// Project folders
// ---------------------------------------------------------------------------

const ENV_FILES: &[&str] = &[".env", ".env.local", ".env.development", ".env.development.local", ".env.dev"];
const COMPOSE_FILES: &[&str] = &["docker-compose.yml", "docker-compose.yaml", "compose.yml", "compose.yaml"];

pub(crate) fn projects(home: &Path, roots: &[PathBuf]) -> Read {
    let roots: Vec<PathBuf> = roots.iter().filter(|r| r.is_dir()).cloned().collect();
    if roots.is_empty() {
        return Read::note("No project folders");
    }
    let mut hits = Vec::new();
    let mut errors = Vec::new();
    for dir in project_dirs(&roots) {
        let mut files: Vec<PathBuf> = ENV_FILES.iter().chain(COMPOSE_FILES).map(|f| dir.join(f)).collect();
        files.push(dir.join("config/database.yml"));
        for f in files {
            let text = match read_text(&f) {
                Ok(Some(t)) => t,
                Ok(None) => continue,
                Err(e) => {
                    errors.push(e.replace(&home.display().to_string(), "~"));
                    continue;
                }
            };
            let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let label = format!("{name} in {}", folder_of(home, if name == "database.yml" { f.parent().unwrap_or(&f) } else { &f }));
            if ENV_FILES.contains(&name.as_str()) {
                hits.extend(env_file_parse(&text, &label));
            } else if name == "database.yml" {
                hits.extend(database_yml_parse(&text, &label));
            } else {
                hits.extend(compose_parse(&text, &label));
            }
        }
    }
    let note = (!errors.is_empty()).then(|| errors.join("; "));
    Read { hits, found: None, note }
}

/// `KEY=value` lines of a `.env` file (comments, `export` and quotes
/// handled), with their line numbers.
fn env_lines(text: &str) -> Vec<(usize, String, String)> {
    text.lines()
        .enumerate()
        .filter_map(|(n, l)| {
            let l = l.trim();
            if l.starts_with('#') {
                return None;
            }
            let l = l.strip_prefix("export ").unwrap_or(l);
            let (k, v) = l.split_once('=')?;
            let k = k.trim();
            if k.is_empty() || !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return None;
            }
            let v = v.trim();
            // An unquoted value ends at a comment.
            let v = if v.starts_with(['"', '\'']) { unquote(v) } else { v.split(" #").next().unwrap_or(v).trim() };
            Some((n + 1, k.to_string(), v.to_string()))
        })
        .collect()
}

pub(crate) fn env_file_parse(text: &str, label: &str) -> Vec<Hit> {
    vars_to_hits("projects", label, &env_lines(text), true)
}

/// Connections in a set of variables: any `…_URL`/`…_URI`/`…_DSN` holding a
/// database URL, and the usual groups (`PG*`, `DB_*` as Laravel writes it,
/// `POSTGRES_*`, `MYSQL_*`). Values that refer to other variables are skipped.
pub(crate) fn vars_to_hits(place: &'static str, label: &str, vars: &[(usize, String, String)], with_lines: bool) -> Vec<Hit> {
    let mut out = Vec::new();
    let detail = |line: usize, key: &str| if with_lines { Some(format!("line {line}")) } else { Some(key.to_string()) };
    for (line, k, v) in vars {
        let ku = k.to_ascii_uppercase();
        if !(ku.ends_with("_URL") || ku.ends_with("_URI") || ku.ends_with("_DSN") || ku == "DATABASE_URL") || v.contains("${") {
            continue;
        }
        if !v.contains("://") && !v.to_ascii_lowercase().starts_with("jdbc:") {
            continue;
        }
        let Some(p) = from_string(v) else { continue };
        out.push(hit(place, label, detail(*line, k), p));
    }
    let get = |name: &str| vars.iter().find(|(_, k, v)| k == name && !v.is_empty() && !v.contains("${")).map(|(l, _, v)| (*l, v.clone()));
    let groups: [(Option<Engine>, &str, &str, &str, &str, &str); 4] = [
        (Some(Engine::Postgres), "PGHOST", "PGPORT", "PGDATABASE", "PGUSER", "PGPASSWORD"),
        (None, "DB_HOST", "DB_PORT", "DB_DATABASE", "DB_USERNAME", "DB_PASSWORD"),
        (Some(Engine::Postgres), "POSTGRES_HOST", "POSTGRES_PORT", "POSTGRES_DB", "POSTGRES_USER", "POSTGRES_PASSWORD"),
        (Some(Engine::MySql), "MYSQL_HOST", "MYSQL_PORT", "MYSQL_DATABASE", "MYSQL_USER", "MYSQL_PASSWORD"),
    ];
    for (engine, host, port, db, user, pw) in groups {
        let Some((line, h)) = get(host) else { continue };
        let engine = match engine {
            Some(e) => e,
            // Laravel names the engine in DB_CONNECTION.
            None => match get("DB_CONNECTION").map(|(_, v)| v.to_ascii_lowercase()).as_deref() {
                Some("pgsql" | "postgres" | "postgresql") => Engine::Postgres,
                Some("mysql" | "mariadb") => Engine::MySql,
                Some("oracle") => Engine::Oracle,
                _ => continue,
            },
        };
        let mut p = ConnectionProfile::new(engine);
        p.host = h;
        if let Some(port) = get(port).and_then(|(_, v)| v.parse().ok()) {
            p.port = port;
        }
        if let Some((_, d)) = get(db) {
            p.database = d;
        }
        if let Some((_, u)) = get(user) {
            p.user = u;
        }
        if let Some((_, pw)) = get(pw) {
            p.password = pw;
        }
        out.push(hit(place, label, detail(line, host), p));
    }
    out
}

/// A Rails `config/database.yml`: one connection per environment section
/// (`development:`, `production:` …), `<<: *default` merged, ERB values skipped.
pub(crate) fn database_yml_parse(text: &str, label: &str) -> Vec<Hit> {
    let mut sections: Vec<(String, Option<String>, Vec<(String, String)>)> = Vec::new(); // name, anchor, keys
    for line in text.lines() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        let t = line.trim();
        let Some((k, v)) = t.split_once(':') else { continue };
        let (k, v) = (k.trim(), v.trim());
        if indent == 0 {
            let anchor = v.strip_prefix('&').map(|a| a.trim().to_string());
            sections.push((k.to_string(), anchor, Vec::new()));
        } else if let Some(last) = sections.last_mut() {
            if k == "<<" {
                last.2.push(("<<".into(), v.trim_start_matches('*').trim().to_string()));
            } else if !v.contains("<%") {
                last.2.push((k.to_string(), unquote(v).to_string()));
            }
        }
    }
    let resolve = |kv: &[(String, String)]| -> Vec<(String, String)> {
        let mut out = Vec::new();
        for (k, v) in kv {
            if k == "<<" {
                if let Some((_, _, base)) = sections.iter().find(|(_, a, _)| a.as_deref() == Some(v.as_str())) {
                    out.extend(base.iter().filter(|(k, _)| k != "<<").cloned());
                }
            } else {
                out.push((k.clone(), v.clone()));
            }
        }
        out
    };
    let mut out = Vec::new();
    for (name, anchor, kv) in &sections {
        // A pure anchor ("default: &default") is not an environment.
        if anchor.is_some() && name == "default" {
            continue;
        }
        let kv = resolve(kv);
        let g = |k: &str| kv.iter().rev().find(|(key, _)| key == k).map(|(_, v)| v.clone()).filter(|v| !v.is_empty());
        let mut p = if let Some(url) = g("url").and_then(|u| from_string(&u)) {
            url
        } else {
            let engine = match g("adapter").as_deref() {
                Some("postgresql" | "postgis" | "postgres") => Engine::Postgres,
                Some("mysql2" | "trilogy" | "mysql") => Engine::MySql,
                Some("oracle_enhanced") => Engine::Oracle,
                _ => continue,
            };
            let mut p = ConnectionProfile::new(engine);
            let Some(db) = g("database") else { continue };
            p.database = db;
            if let Some(h) = g("host") {
                p.host = h;
            }
            if let Some(port) = g("port").and_then(|v| v.parse().ok()) {
                p.port = port;
            }
            if let Some(u) = g("username") {
                p.user = u;
            }
            if let Some(pw) = g("password") {
                p.password = pw;
            }
            p
        };
        p.environment = match name.as_str() {
            "production" => Some(Environment::Production),
            "staging" => Some(Environment::Staging),
            "development" | "test" => Some(Environment::Development),
            _ => None,
        };
        out.push(hit("projects", label, Some(name.clone()), p));
    }
    out
}

/// The database services of a compose file: image, published ports and
/// environment, read the way `docker ps` output is (see `discover`).
pub(crate) fn compose_parse(text: &str, label: &str) -> Vec<Hit> {
    struct Service {
        name: String,
        image: String,
        ports: Vec<String>,
        env: Vec<String>,
    }
    let mut services: Vec<Service> = Vec::new();
    let mut in_services = false;
    let mut svc_indent = None;
    let mut list: Option<&'static str> = None;
    let mut list_indent = 0;
    for line in text.lines() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        let t = line.trim();
        if indent == 0 {
            in_services = t == "services:";
            svc_indent = None;
            list = None;
            continue;
        }
        if !in_services {
            continue;
        }
        let si = *svc_indent.get_or_insert(indent);
        if indent == si {
            if let Some(name) = t.strip_suffix(':') {
                services.push(Service { name: name.trim().to_string(), image: String::new(), ports: Vec::new(), env: Vec::new() });
            }
            list = None;
            continue;
        }
        let Some(svc) = services.last_mut() else { continue };
        if let Some(kind) = list
            && indent > list_indent
        {
            let item = t.strip_prefix("- ").unwrap_or(t);
            let item = unquote(item).to_string();
            match kind {
                "ports" => svc.ports.push(item),
                _ => {
                    // `- KEY=value` or `KEY: value`.
                    let kv = match item.split_once('=') {
                        Some((k, v)) if !k.contains(':') => format!("{}={}", k.trim(), unquote(v)),
                        _ => match item.split_once(':') {
                            Some((k, v)) => format!("{}={}", k.trim(), unquote(v.trim())),
                            None => continue,
                        },
                    };
                    svc.env.push(kv);
                }
            }
            continue;
        }
        list = None;
        if let Some(v) = t.strip_prefix("image:") {
            svc.image = unquote(v).to_string();
        } else if t == "ports:" {
            list = Some("ports");
            list_indent = indent;
        } else if t == "environment:" {
            list = Some("environment");
            list_indent = indent;
        }
    }
    let mut out = Vec::new();
    for s in services {
        // "5434:5432", "127.0.0.1:5434:5432", "5432:5432/tcp" → docker ps form.
        let ports: Vec<String> = s
            .ports
            .iter()
            .filter_map(|p| {
                let (spec, proto) = p.split_once('/').unwrap_or((p, "tcp"));
                let parts: Vec<&str> = spec.split(':').collect();
                let (host, inner) = match parts.as_slice() {
                    [h, i] => (*h, *i),
                    [_, h, i] => (*h, *i),
                    _ => return None,
                };
                Some(format!("0.0.0.0:{host}->{inner}/{proto}"))
            })
            .collect();
        let env = s.env.join("\n");
        for found in crate::discover::container_entries(&s.name, &s.image, &ports.join(", "), &env) {
            let mut p = found.to_profile();
            if let Some(pw) = crate::discover::container_password(found.engine, found.user.as_deref(), &env) {
                p.password = pw;
            }
            out.push(hit("projects", label, Some(format!("service {}", s.name)), p));
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Environment
// ---------------------------------------------------------------------------

pub(crate) fn environment() -> Read {
    let vars: Vec<(usize, String, String)> = std::env::vars().map(|(k, v)| (0, k, v)).collect();
    let hits = env_vars_parse(&vars);
    let note = hits.is_empty().then(|| "None set".to_string());
    Read { hits, found: None, note }
}

pub(crate) fn env_vars_parse(vars: &[(usize, String, String)]) -> Vec<Hit> {
    let mut hits = vars_to_hits("env", "Environment", vars, false);
    for h in &mut hits {
        if let Some(var) = &h.source.detail {
            h.source.label = format!("Environment variable {var}");
            h.source.detail = None;
        }
    }
    hits
}
