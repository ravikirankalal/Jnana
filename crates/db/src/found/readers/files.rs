//! The user's own files: shell history (hosts, users and databases from
//! psql, mysql, sqlplus and usql commands; never passwords), project folders
//! (`.env`, `docker-compose.yml`, `database.yml`) and environment variables.

use std::cell::OnceCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::docker::{self, Container, State};
use super::gui::from_string;
use super::util::{behind_a_prompt, damaged, folder_of, hit, keep, project_dirs, read_tail, read_text, unquote, yaml_broken};
use super::{Hit, Read, Vars};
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
        keep(&hits);
    }
    let note = if !any { Some("No history".into()) } else { None };
    Read { hits, found: None, note }
}

const CLIENTS: &[&str] = &["psql", "pgcli", "mysql", "mariadb", "mycli", "sqlplus", "sql", "sqlcl", "usql"];

/// The commands of a history file, one each: zsh's `: time:0;` and fish's
/// `- cmd: ` taken off, and a command typed over several lines joined (zsh
/// ends each of its lines with `\`; fish keeps one line with `\n` in it).
fn history_commands(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut open = String::new();
    for raw in text.lines() {
        let line = match raw.strip_prefix("- cmd: ") {
            Some(cmd) => fish_unescape(cmd).replace("\\\n", " "),
            None => raw.strip_prefix(": ").and_then(|r| r.split_once(';')).map_or(raw, |(_, cmd)| cmd).to_string(),
        };
        match line.strip_suffix('\\') {
            Some(head) => {
                open.push_str(head.trim_end_matches('\\'));
                open.push(' ');
            }
            None => {
                open.push_str(&line);
                out.push(std::mem::take(&mut open));
            }
        }
    }
    out
}

/// fish writes a backslash as `\\` and a newline as `\n`.
fn fish_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('n') => out.push('\n'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            },
            c => out.push(c),
        }
    }
    out
}

/// The connections the database commands of one history opened, one per
/// database, with how often. Passwords on the command line are dropped.
pub(crate) fn history_parse(text: &str, shell: &str) -> Vec<Hit> {
    let mut seen: HashMap<String, (ConnectionProfile, usize)> = HashMap::new();
    let mut order = Vec::new();
    for line in history_commands(text) {
        let Some(p) = history_command(&line) else { continue };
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

const ENV_FILES: &[&str] = &[".env", ".env.local", ".env.development", ".env.development.local", ".env.dev", ".env.production", ".envrc"];

/// The environment a `.env` file's name says.
fn named_environment(file: &str) -> Option<Environment> {
    match file {
        ".env.production" => Some(Environment::Production),
        ".env.development" | ".env.development.local" | ".env.dev" => Some(Environment::Development),
        _ => None,
    }
}

/// direnv's `.envrc` is a shell script: only its plain `export` lines are read.
fn plain_exports(text: &str) -> String {
    text.lines()
        .map(|l| if l.trim_start().starts_with("export ") && !l.contains('$') && !l.contains('`') { l } else { "" })
        .collect::<Vec<_>>()
        .join("\n")
}
const COMPOSE_FILES: &[&str] = &["docker-compose.yml", "docker-compose.yaml", "compose.yml", "compose.yaml"];
/// What compose lays over them by itself.
const OVERRIDE_FILES: &[&str] = &["docker-compose.override.yml", "docker-compose.override.yaml", "compose.override.yml", "compose.override.yaml"];

/// How long asking for the running containers may take, once a compose
/// project needs them.
const CONTAINERS_LIMIT: Duration = Duration::from_secs(4);
/// How many unreachable services a note names.
const NAMED_UNPUBLISHED: usize = 3;

/// The running containers, asked for only when a project names a service
/// that publishes no port of its own.
struct Running<'a> {
    home: &'a Path,
    clients: &'a [PathBuf],
    containers: OnceCell<Vec<Container>>,
}

impl Running<'_> {
    /// The port on this computer of the container compose started for
    /// `service` of the project in `dir`.
    fn port(&self, dir: &Path, service: &str, engine: Engine) -> Option<u16> {
        let containers = self.containers.get_or_init(|| {
            let until = Instant::now() + CONTAINERS_LIMIT;
            let ask = |program| match docker::list(program, self.home, self.clients, until) {
                State::Running(c) => c,
                _ => Vec::new(),
            };
            let mut all = ask("docker");
            all.extend(ask("podman"));
            all
        });
        let same = |a: &Path| a == dir || std::fs::canonicalize(a).ok().is_some_and(|a| std::fs::canonicalize(dir).is_ok_and(|d| a == d));
        containers
            .iter()
            .find(|c| c.found.engine == engine && c.service.as_deref() == Some(service) && c.dir.as_deref().is_some_and(same))
            .map(|c| c.found.port)
    }
}

/// The names this computer's hosts file gives an address: what it knows
/// without asking a name server.
fn hosts_file_names() -> Vec<String> {
    let path = if cfg!(windows) { r"C:\Windows\System32\drivers\etc\hosts" } else { "/etc/hosts" };
    let text = read_text(Path::new(path)).ok().flatten().unwrap_or_default();
    let lines = text.lines().filter_map(|l| l.split('#').next());
    lines.flat_map(|l| l.split_whitespace().skip(1)).map(str::to_ascii_lowercase).collect()
}

/// Whether `host` can be meant from this computer: a name with a dot, an
/// address, `localhost`, or one the hosts file has.
fn known_here(host: &str, names: &[String]) -> bool {
    host.is_empty()
        || host.contains(['.', ':', '/'])
        || host.eq_ignore_ascii_case("localhost")
        || names.iter().any(|n| n.eq_ignore_ascii_case(host))
}

pub(crate) fn projects(home: &Path, roots: &[PathBuf], clients: &[PathBuf]) -> Read {
    let roots: Vec<PathBuf> = roots.iter().filter(|r| !behind_a_prompt(home, r) && r.is_dir()).cloned().collect();
    if roots.is_empty() {
        return Read::note("No project folders");
    }
    let running = Running { home, clients, containers: OnceCell::new() };
    let mut hits = Vec::new();
    let mut errors = Vec::new();
    let mut unpublished: Vec<String> = Vec::new();
    let mut broken: Vec<String> = Vec::new();
    let mut unknown: Vec<String> = Vec::new();
    let names_here = hosts_file_names();
    for dir in project_dirs(home, &roots) {
        // A project's file, unless it is a link into a folder macOS guards.
        let mut read = |f: &Path| {
            if f.is_symlink() && behind_a_prompt(home, f) {
                return None;
            }
            read_text(f).unwrap_or_else(|e| {
                errors.push(e.replace(&home.display().to_string(), "~"));
                None
            })
        };
        let label = |name: &str, at: &Path| format!("{name} in {}", folder_of(home, at));

        // The compose files and their overrides, as one set of services.
        let mut services: Vec<(String, Service)> = Vec::new();
        let mut env = None;
        for name in COMPOSE_FILES.iter().chain(OVERRIDE_FILES) {
            let f = dir.join(name);
            let Some(text) = read(&f) else { continue };
            // Compose fills `${VAR}` from the `.env` beside the file.
            let env = env.get_or_insert_with(|| read(&dir.join(".env")).map(|t| env_lines(&t)).unwrap_or_default());
            let found = compose_services(&interpolate(&text, env));
            if yaml_broken(&text) {
                broken.push(damaged(home, &f, found.iter().any(|s| !service_hits(s, name).is_empty())));
            }
            for s in found {
                match services.iter_mut().find(|(_, x)| x.name == s.name) {
                    Some((_, x)) => x.add(s),
                    None => services.push((label(name, &f), s)),
                }
            }
        }

        let mut named = Vec::new();
        for name in ENV_FILES {
            let f = dir.join(name);
            if let Some(mut text) = read(&f) {
                if *name == ".envrc" {
                    text = plain_exports(&text);
                }
                let mut found = env_file_parse(&text, &label(name, &f));
                for h in &mut found {
                    h.profile.environment = named_environment(name);
                }
                named.extend(found);
            }
        }
        let yml = dir.join("config/database.yml");
        if let Some(text) = read(&yml) {
            let found = database_yml_parse(&text, &label("database.yml", yml.parent().unwrap_or(&yml)));
            if yaml_broken(&text) {
                broken.push(damaged(home, &yml, !found.is_empty()));
            }
            named.extend(found);
        }

        // A host that is a compose service's name only means something inside
        // compose's network: the connection is the port it publishes here.
        for mut h in named {
            let host = h.profile.host.clone();
            let Some((_, s)) = services.iter().find(|(_, s)| s.name.eq_ignore_ascii_case(&host)) else {
                // With no compose file, a bare name the hosts file doesn't
                // have may be one only a container knows, or one a company's
                // network resolves: listed, and said.
                if services.is_empty() && !known_here(&host, &names_here) && !unknown.contains(&host) {
                    unknown.push(host);
                }
                hits.push(h);
                continue;
            };
            match s.published(h.profile.port).or_else(|| running.port(&dir, &s.name, h.profile.engine)) {
                Some(port) => {
                    let suggested = h.profile.name == h.profile.suggested_name();
                    h.profile.host = "localhost".into();
                    h.profile.port = port;
                    if suggested {
                        h.profile.name = h.profile.suggested_name();
                    }
                    h.source.detail = Some(match h.source.detail.take() {
                        Some(d) => format!("{d}, service {}", s.name),
                        None => format!("service {}", s.name),
                    });
                    hits.push(h);
                }
                None => {
                    let what = format!("{} in {}", s.name, folder_of(home, &dir.join(".env")));
                    if !unpublished.contains(&what) {
                        unpublished.push(what);
                    }
                }
            }
        }
        for (label, s) in &services {
            hits.extend(service_hits(s, label));
        }
        keep(&hits);
    }
    let mut notes = errors;
    notes.append(&mut broken);
    if !unknown.is_empty() {
        let more = unknown.len().saturating_sub(NAMED_UNPUBLISHED);
        unknown.truncate(NAMED_UNPUBLISHED);
        let mut what = unknown.join(", ");
        if more > 0 {
            what.push_str(&format!(" and {more} more"));
        }
        let are = if unknown.len() + more == 1 { "isn’t" } else { "aren’t" };
        notes.push(format!("{what} {are} in this computer’s hosts file"));
    }
    if !unpublished.is_empty() {
        let more = unpublished.len().saturating_sub(NAMED_UNPUBLISHED);
        unpublished.truncate(NAMED_UNPUBLISHED);
        let mut what = unpublished.join(", ");
        if more > 0 {
            what.push_str(&format!(" and {more} more"));
        }
        notes.push(format!("no published port: {what}"));
    }
    Read { hits, found: None, note: (!notes.is_empty()).then(|| notes.join("; ")) }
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
            let v = match v.chars().next() {
                // A quote left open (or a value of several lines) is no value.
                Some(q @ ('"' | '\'')) => &v[1..1 + closing_quote(&v[1..], q)?],
                // An unquoted value ends at a comment.
                _ => v.split(" #").next().unwrap_or(v).trim(),
            };
            Some((n + 1, k.to_string(), v.to_string()))
        })
        .collect()
}

/// Where the quote `q` closes; in double quotes `\` escapes it.
fn closing_quote(rest: &str, q: char) -> Option<usize> {
    let mut escaped = false;
    rest.char_indices()
        .find(|&(_, c)| {
            let found = c == q && !escaped;
            escaped = q == '"' && c == '\\' && !escaped;
            found
        })
        .map(|(i, _)| i)
}

/// Whether `v` can be a host, port, database or user name, not a list, a
/// template or something a shell or compose would expand.
fn plain(v: &str) -> bool {
    let ipv6 = v.ends_with(']') && v.contains(':');
    !(v.starts_with(['{', '<', '$', '|', '>', '*', '&']) || v.starts_with('[') && !ipv6 || ["${", "$(", "`", "{{", "<%"].iter().any(|m| v.contains(m)))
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
        if !(ku.ends_with("_URL") || ku.ends_with("_URI") || ku.ends_with("_DSN") || ku == "DATABASE_URL") || ["${", "$(", "`", "{{", "<%"].iter().any(|m| v.contains(m)) {
            continue;
        }
        if !v.contains("://") && !v.to_ascii_lowercase().starts_with("jdbc:") {
            continue;
        }
        let Some(p) = from_string(v) else { continue };
        out.push(hit(place, label, detail(*line, k), p));
    }
    let get = |name: &str| vars.iter().find(|(_, k, v)| k == name && !v.is_empty()).map(|(l, _, v)| (*l, v.clone()));
    let groups: [(Option<Engine>, &str, &str, &str, &str, &str); 4] = [
        (Some(Engine::Postgres), "PGHOST", "PGPORT", "PGDATABASE", "PGUSER", "PGPASSWORD"),
        (None, "DB_HOST", "DB_PORT", "DB_DATABASE", "DB_USERNAME", "DB_PASSWORD"),
        (Some(Engine::Postgres), "POSTGRES_HOST", "POSTGRES_PORT", "POSTGRES_DB", "POSTGRES_USER", "POSTGRES_PASSWORD"),
        (Some(Engine::MySql), "MYSQL_HOST", "MYSQL_PORT", "MYSQL_DATABASE", "MYSQL_USER", "MYSQL_PASSWORD"),
    ];
    for (engine, host, port, db, user, pw) in groups {
        let Some((line, h)) = get(host) else { continue };
        // Where it connects must be readable, or it is no connection.
        if [host, port, db, user].iter().any(|k| get(k).is_some_and(|(_, v)| !plain(&v))) {
            continue;
        }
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
        if let Some((_, pw)) = get(pw).filter(|(_, v)| !v.contains("${") && !v.contains("$(")) {
            p.password = pw;
        }
        out.push(hit(place, label, detail(line, host), p));
    }
    out
}

/// Compose's `$VAR`, `${VAR}`, `${VAR:-default}` and `${VAR-default}`, with
/// `vars` from the project's `.env`; `$$` is a `$`. What is not set and has no
/// default becomes empty, as compose does.
fn interpolate(text: &str, vars: &[(usize, String, String)]) -> String {
    let get = |name: &str| vars.iter().rev().find(|(_, k, _)| k == name).map(|(_, _, v)| v.as_str());
    let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('$') {
        out.push_str(&rest[..i]);
        rest = &rest[i + 1..];
        if let Some(after) = rest.strip_prefix('$') {
            out.push('$');
            rest = after;
        } else if let Some((inner, after)) = rest.strip_prefix('{').and_then(|r| r.split_once('}')) {
            let end = inner.find(|c| !is_name(c)).unwrap_or(inner.len());
            let (name, op) = inner.split_at(end);
            let value = match (op.strip_prefix(":-"), op.strip_prefix('-')) {
                (Some(d), _) => get(name).filter(|v| !v.is_empty()).unwrap_or(d),
                (None, Some(d)) => get(name).unwrap_or(d),
                _ => get(name).unwrap_or(""),
            };
            out.push_str(value);
            rest = after;
        } else {
            let end = rest.find(|c| !is_name(c)).unwrap_or(rest.len());
            if end == 0 {
                out.push('$');
            } else {
                out.push_str(get(&rest[..end]).unwrap_or(""));
                rest = &rest[end..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// One mapping of a `database.yml`: an environment (`production:`), or a
/// database inside one (`primary:` under it).
struct YmlSection {
    /// The environment.
    name: String,
    /// The database's name inside the environment.
    sub: Option<String>,
    anchor: Option<String>,
    /// `None`: a value that can't be read.
    keys: Vec<(String, Option<String>)>,
}

/// A YAML value that is one plain or quoted scalar; `None` for a list, a
/// map, a block, an anchor or alias alone, a quote left open or a template.
/// An ERB value counts only as the file's own literal fallback
/// (`<%= ENV.fetch("DB_HOST") { "127.0.0.1" } %>`).
fn scalar(v: &str) -> Option<String> {
    let v = v.trim();
    if let Some(ruby) = v.strip_prefix("<%=").and_then(|r| r.split_once("%>")).map(|(r, _)| r.trim()) {
        return erb_fallback(ruby);
    }
    let v = match v.chars().next() {
        Some(q @ ('"' | '\'')) => {
            let end = closing_quote(&v[1..], q)?;
            let after = v[end + 2..].trim_start();
            (after.is_empty() || after.starts_with('#')).then_some(&v[1..1 + end])?
        }
        Some('#') => "",
        Some('[' | '{' | '|' | '>' | '&' | '*' | '!') => return None,
        _ => v.split(" #").next().unwrap_or(v).trim_end(),
    };
    (!v.contains("<%") && !v.contains("{{")).then(|| v.to_string())
}

/// The literal `ENV…` falls back to: `|| "x"`, `{ "x" }`, `, "x")`.
fn erb_fallback(ruby: &str) -> Option<String> {
    let rest = ruby.strip_prefix("ENV")?;
    let tail = ["||", "{", ","].iter().find_map(|s| rest.split_once(s))?.1;
    let tail = tail.trim().trim_end_matches(['}', ')']).trim();
    if !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()) {
        return Some(tail.to_string());
    }
    let q = tail.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let text = tail.strip_prefix(q)?.strip_suffix(q)?;
    (!text.contains([q, '#'])).then(|| text.to_string())
}

/// A Rails `config/database.yml`: one connection per environment section
/// (`development:`, `production:` …) or per database inside one (Rails 6 on;
/// Rails 8's own `cache`, `queue` and `cable` databases are left out),
/// `<<: *default` merged. One whose adapter, host, port, database or user
/// can't be read ([`scalar`]) is no connection.
pub(crate) fn database_yml_parse(text: &str, label: &str) -> Vec<Hit> {
    let lines: Vec<(usize, &str, &str)> = text
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
        .filter_map(|l| {
            let (k, v) = l.trim().split_once(':')?;
            Some((l.len() - l.trim_start().len(), k.trim(), v.trim()))
        })
        .collect();
    let mut sections: Vec<YmlSection> = Vec::new();
    // The open environment, its keys' indent, and the open database in it.
    let (mut env, mut key_indent, mut sub) = (0, None, None);
    for (i, &(indent, k, v)) in lines.iter().enumerate() {
        let anchor = v.strip_prefix('&').map(|a| a.trim().to_string());
        if indent == 0 {
            env = sections.len();
            (key_indent, sub) = (None, None);
            sections.push(YmlSection { name: k.to_string(), sub: None, anchor, keys: Vec::new() });
            continue;
        }
        if sections.is_empty() {
            continue;
        }
        let base = *key_indent.get_or_insert(indent);
        if indent <= base {
            sub = None;
            // A key with deeper lines under it is a mapping of its own.
            if (v.is_empty() || anchor.is_some()) && k != "<<" && lines.get(i + 1).is_some_and(|n| n.0 > indent) {
                sub = Some(sections.len());
                let name = sections[env].name.clone();
                sections.push(YmlSection { name, sub: Some(k.to_string()), anchor, keys: Vec::new() });
                continue;
            }
        }
        let keys = &mut sections[sub.unwrap_or(env)].keys;
        if k == "<<" {
            keys.push(("<<".into(), Some(v.trim_start_matches('*').trim().to_string())));
        } else {
            keys.push((k.to_string(), scalar(v)));
        }
    }
    /// The keys with what they merge in, a few levels up.
    fn resolve(sections: &[YmlSection], keys: &[(String, Option<String>)], depth: usize) -> Vec<(String, Option<String>)> {
        let mut out = Vec::new();
        for (k, v) in keys {
            if k != "<<" {
                out.push((k.clone(), v.clone()));
            } else if depth < 4
                && let Some(base) = sections.iter().find(|s| s.anchor.is_some() && s.anchor == *v)
            {
                out.extend(resolve(sections, &base.keys, depth + 1));
            }
        }
        out
    }
    let is_database = |s: &YmlSection| resolve(&sections, &s.keys, 0).iter().any(|(k, _)| k == "database" || k == "url");
    let mut out = Vec::new();
    for section in &sections {
        let name = &section.name;
        // A pure anchor ("default: &default") is not an environment.
        if section.anchor.is_some() && name == "default" {
            continue;
        }
        match &section.sub {
            Some(s) if matches!(s.as_str(), "cache" | "queue" | "cable") => continue,
            // An environment that only holds databases is not one.
            None if sections.iter().any(|s| s.name == *name && s.sub.is_some() && is_database(s)) => continue,
            _ => {}
        }
        let kv = resolve(&sections, &section.keys, 0);
        let last = |k: &str| kv.iter().rev().find(|(key, _)| key == k).map(|(_, v)| v.clone());
        if ["adapter", "url", "host", "port", "database", "username"].iter().any(|k| last(k) == Some(None)) {
            continue;
        }
        let g = |k: &str| last(k).flatten().filter(|v| !v.is_empty());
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
        let detail = match section.sub.as_deref() {
            Some(s) if s != "primary" => format!("{name} ({s})"),
            _ => name.clone(),
        };
        out.push(hit("projects", label, Some(detail), p));
    }
    out
}

/// One service of a compose file.
struct Service {
    name: String,
    image: String,
    ports: Vec<String>,
    env: Vec<String>,
    /// `network_mode: host`: its own ports are this computer's.
    host_network: bool,
    /// Its database or user names can't be read: no connection of its own.
    unreadable: bool,
}

impl Service {
    /// An override file's version of the same service.
    fn add(&mut self, more: Service) {
        self.unreadable |= more.unreadable;
        if !more.image.is_empty() {
            self.image = more.image;
        }
        self.ports.extend(more.ports);
        self.env.extend(more.env);
        self.host_network |= more.host_network;
    }

    /// `(published, inside)` of each port given a number here: "5434:5432",
    /// "127.0.0.1:5434:5432", "5432:5432/tcp" and the long `target` /
    /// `published` form. A port Docker picks has no number in the file.
    fn mappings(&self) -> Vec<(u16, u16, &str)> {
        self.ports
            .iter()
            .filter_map(|p| {
                if p.starts_with("target:") || p.starts_with("published:") || p.starts_with("mode:") || p.starts_with("protocol:") {
                    let get = |k: &str| -> Option<u16> { p.split(';').find_map(|kv| unquote(kv.trim().strip_prefix(k)?.trim()).parse().ok()) };
                    return Some((get("published:")?, get("target:")?, "tcp"));
                }
                let (spec, proto) = p.split_once('/').unwrap_or((p, "tcp"));
                let parts: Vec<&str> = spec.split(':').collect();
                let (host, inner) = match parts.as_slice() {
                    [h, i] => (*h, *i),
                    [_, h, i] => (*h, *i),
                    _ => return None,
                };
                Some((host.parse().ok()?, inner.parse().ok()?, proto))
            })
            .collect()
    }

    /// The port on this computer that reaches `inside`.
    fn published(&self, inside: u16) -> Option<u16> {
        if self.host_network {
            return Some(inside);
        }
        self.mappings().into_iter().find(|(_, i, _)| *i == inside).map(|(h, _, _)| h)
    }
}

/// The database services of a compose file: image, published ports and
/// environment, read the way `docker ps` output is (see `discover`).
#[cfg(test)]
pub(crate) fn compose_parse(text: &str, label: &str) -> Vec<Hit> {
    compose_services(text).iter().flat_map(|s| service_hits(s, label)).collect()
}

/// The connections one service gives.
fn service_hits(s: &Service, label: &str) -> Vec<Hit> {
    let ports: Vec<String> = s.mappings().into_iter().map(|(h, i, proto)| format!("0.0.0.0:{h}->{i}/{proto}")).collect();
    if s.unreadable {
        return Vec::new();
    }
    let env = s.env.join("\n");
    crate::discover::container_entries(&s.name, &s.image, &ports.join(", "), &env)
        .into_iter()
        .map(|found| {
            let mut p = found.to_profile();
            if let Some(pw) = crate::discover::container_password(found.engine, found.user.as_deref(), &env) {
                p.password = pw;
            }
            hit("projects", label, Some(format!("service {}", s.name)), p)
        })
        .collect()
}

fn compose_services(text: &str) -> Vec<Service> {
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
            // "db:", "db: &db", "db: # the database".
            if let Some((name, rest)) = t.split_once(':')
                && (rest.trim().is_empty() || rest.trim().starts_with(['&', '#']))
            {
                services.push(Service { name: name.trim().to_string(), image: String::new(), ports: Vec::new(), env: Vec::new(), host_network: false, unreadable: false });
            }
            list = None;
            continue;
        }
        let Some(svc) = services.last_mut() else { continue };
        // A list's "-" may sit at its key's own indent.
        if let Some(kind) = list
            && (indent > list_indent || indent == list_indent && t.starts_with("- "))
        {
            let entry = t.strip_prefix("- ");
            let item = entry.unwrap_or(t);
            let item = unquote(if kind == "ports" { item.split(" #").next().unwrap_or(item) } else { item }).to_string();
            match kind {
                // The long form's further lines belong to the entry above.
                "ports" => match svc.ports.last_mut() {
                    Some(last) if entry.is_none() => {
                        last.push(';');
                        last.push_str(&item);
                    }
                    _ => svc.ports.push(item),
                },
                _ => {
                    // `- KEY=value` or `KEY: value`.
                    let kv = match item.split_once('=') {
                        Some((k, v)) if !k.contains(':') => format!("{}={}", k.trim(), unquote(v)),
                        _ => match item.split_once(':') {
                            Some((k, v)) => format!("{}={}", k.trim(), unquote(v.trim())),
                            None => continue,
                        },
                    };
                    const NAMES: [&str; 7] = ["POSTGRES_DB", "POSTGRES_USER", "MYSQL_DATABASE", "MYSQL_USER", "MARIADB_DATABASE", "MARIADB_USER", "APP_USER"];
                    svc.unreadable |= kv.split_once('=').is_some_and(|(k, v)| NAMES.contains(&k) && !plain(v));
                    svc.env.push(kv);
                }
            }
            continue;
        }
        list = None;
        if let Some(v) = t.strip_prefix("image:") {
            svc.image = unquote(v.split(" #").next().unwrap_or(v)).to_string();
        } else if let Some(v) = t.strip_prefix("network_mode:") {
            svc.host_network = unquote(v.trim()) == "host";
        } else if let Some(v) = t.strip_prefix("ports:") {
            let v = v.trim();
            match v.strip_prefix('[').and_then(|v| v.split_once(']')) {
                Some((inline, _)) => svc.ports.extend(inline.split(',').map(|p| unquote(p).to_string()).filter(|p| !p.is_empty())),
                None => {
                    list = Some("ports");
                    list_indent = indent;
                }
            }
        } else if let Some(v) = t.strip_prefix("environment:") {
            let v = v.trim();
            if v.is_empty() || v.starts_with(['&', '#']) {
                list = Some("environment");
                list_indent = indent;
            } else {
                // A flow list or map, or an alias: what it sets is unknown.
                svc.unreadable = true;
            }
        }
    }
    services
}

// ---------------------------------------------------------------------------
// Environment
// ---------------------------------------------------------------------------

pub(crate) fn environment(vars: &Vars) -> Read {
    let vars: Vec<(usize, String, String)> = vars.iter().map(|(k, v)| (0, k.clone(), v.clone())).collect();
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
