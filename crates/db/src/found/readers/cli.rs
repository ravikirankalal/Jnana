//! Command-line clients' own files: `~/.pgpass`, `pg_service.conf`, pgcli,
//! `~/.my.cnf`, `~/.mylogin.cnf`, mycli, `tnsnames.ora`, SQLcl and usql.

use std::path::{Path, PathBuf};

use super::gui::from_string;
use super::util::{config_dir, damaged, get, hit, ini, read_text, tilde, yaml_broken};
use super::{Hit, Read, Vars, variable};
use crate::{ConnectionProfile, Engine, OracleConnectBy, TlsMode};

/// Reads each of `files` that exists with `parse`; "Not installed" when
/// none does, read errors as the note.
fn read_files(home: &Path, files: &[PathBuf], parse: impl Fn(&Path, &str) -> Vec<Hit>, empty: &str) -> Read {
    let mut any = false;
    let mut hits = Vec::new();
    let mut errors = Vec::new();
    for f in files {
        match read_text(f) {
            Ok(Some(text)) => {
                any = true;
                let found = parse(f, &text);
                if f.extension().is_some_and(|e| e == "yaml") && yaml_broken(&text) {
                    errors.push(damaged(home, f, !found.is_empty()));
                }
                hits.extend(found);
            }
            Ok(None) => {}
            Err(e) => {
                any = true;
                errors.push(e.replace(&home.display().to_string(), "~"));
            }
        }
    }
    let note = if !errors.is_empty() {
        Some(errors.join("; "))
    } else if !any {
        Some("Not installed".into())
    } else if hits.is_empty() {
        Some(empty.into())
    } else {
        let with = hits.iter().filter(|h| h.source.has_password).count();
        (with > 0).then(|| format!("{with} with passwords"))
    };
    Read { hits, found: None, note }
}

// ---------------------------------------------------------------------------
// psql and pgcli
// ---------------------------------------------------------------------------

pub(crate) fn pgpass_path(home: &Path) -> PathBuf {
    if cfg!(windows) { home.join("AppData/Roaming/postgresql/pgpass.conf") } else { home.join(".pgpass") }
}

/// pgcli uses `~/.config` on macOS too (its `config_location`); Windows has
/// its own folder.
fn pgcli_path(home: &Path) -> PathBuf {
    home.join(if cfg!(windows) { "AppData/Local/dbcli/pgcli/config" } else { ".config/pgcli/config" })
}

/// The password file and the user's service file, where `PGPASSFILE` and
/// `PGSERVICEFILE` say when they are set.
fn pg_files(home: &Path, vars: &Vars) -> (PathBuf, PathBuf) {
    (
        variable(vars, "PGPASSFILE").map(PathBuf::from).unwrap_or_else(|| pgpass_path(home)),
        variable(vars, "PGSERVICEFILE").map(PathBuf::from).unwrap_or_else(|| home.join(".pg_service.conf")),
    )
}

pub(crate) fn pg_paths(home: &Path, vars: &Vars) -> Vec<PathBuf> {
    let (pgpass, services) = pg_files(home, vars);
    let mut out = vec![pgpass, services, pgcli_path(home)];
    if cfg!(target_os = "linux") {
        out.push(PathBuf::from("/etc/postgresql-common/pg_service.conf"));
    }
    out
}

pub(crate) fn pg(home: &Path, vars: &Vars) -> Read {
    let services = pg_files(home, vars).1;
    read_files(
        home,
        &pg_paths(home, vars),
        |path, text| {
            if path == pgcli_path(home) {
                pgcli_parse(text)
            } else if path == services || path.file_name().is_some_and(|n| n == "pg_service.conf") {
                pg_service_parse(text)
            } else {
                pgpass_parse(&tilde(home, path), text)
            }
        },
        "None saved",
    )
}

/// `host:port:database:user:password` lines; `\:` and `\\` escape. A line
/// with `*` for the host or user names no one connection and is skipped;
/// `*` for the port or database means the default.
pub(crate) fn pgpass_parse(label: &str, text: &str) -> Vec<Hit> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let mut fields = Vec::new();
        let mut cur = String::new();
        let mut chars = line.chars();
        while let Some(c) = chars.next() {
            match c {
                '\\' => {
                    if let Some(n) = chars.next() {
                        cur.push(n);
                    }
                }
                ':' if fields.len() < 4 => fields.push(std::mem::take(&mut cur)),
                c => cur.push(c),
            }
        }
        fields.push(cur);
        let [host, port, db, user, password] = <[String; 5]>::try_from(fields).unwrap_or_default();
        if host.is_empty() || host == "*" || user.is_empty() || user == "*" {
            continue;
        }
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.host = host;
        if port != "*" {
            p.port = port.parse().unwrap_or(5432);
        }
        if db != "*" && !db.is_empty() {
            p.database = db;
        }
        p.user = user;
        p.password = password;
        out.push(hit("pg", label, Some(format!("line {}", n + 1)), p));
    }
    out
}

/// `[service]` sections with libpq keys.
pub(crate) fn pg_service_parse(text: &str) -> Vec<Hit> {
    let mut out = Vec::new();
    for (name, kv) in ini(text) {
        // A template (Jinja, ERB) checked in as the file is not a service.
        if name.is_empty() || name.contains("{{") || name.contains("<%") || kv.iter().any(|(_, v)| v.contains("{{") || v.contains("<%")) {
            continue;
        }
        let mut p = ConnectionProfile::new(Engine::Postgres);
        if let Some(h) = get(&kv, "host").or_else(|| get(&kv, "hostaddr")) {
            p.host = h.split(',').next().unwrap_or(h).to_string();
        }
        if let Some(port) = get(&kv, "port").and_then(|v| v.split(',').next()?.parse().ok()) {
            p.port = port;
        }
        if let Some(db) = get(&kv, "dbname") {
            p.database = db.to_string();
        }
        if let Some(u) = get(&kv, "user") {
            p.user = u.to_string();
        }
        if let Some(pw) = get(&kv, "password") {
            p.password = pw.to_string();
        }
        if let Some(mode) = get(&kv, "sslmode") {
            p.tls_mode = pg_tls(mode);
        }
        p.name = name.clone();
        out.push(hit("pg", "pg_service.conf", Some(format!("service {name}")), p));
    }
    out
}

pub(crate) fn pg_tls(mode: &str) -> TlsMode {
    match mode {
        "disable" => TlsMode::Off,
        "require" => TlsMode::Require,
        "verify-ca" => TlsMode::VerifyCa,
        "verify-full" => TlsMode::VerifyFull,
        _ => TlsMode::Prefer,
    }
}

/// `[alias_dsn]` of pgcli's config: `name = postgresql://…`.
pub(crate) fn pgcli_parse(text: &str) -> Vec<Hit> {
    alias_dsn(text, "pg", "pgcli")
}

fn alias_dsn(text: &str, place: &'static str, label: &str) -> Vec<Hit> {
    let mut out = Vec::new();
    for (section, kv) in ini(text) {
        if section != "alias_dsn" {
            continue;
        }
        for (name, dsn) in kv {
            let Some(mut p) = from_string(&dsn) else { continue };
            p.name = name.clone();
            out.push(hit(place, label, Some(format!("alias {name}")), p));
        }
    }
    out
}

// ---------------------------------------------------------------------------
// mysql, mariadb and mycli
// ---------------------------------------------------------------------------

/// The option files of a plain client, in the order mysql reads them:
/// `$MYSQL_HOME/my.cnf`, then `~/.my.cnf`.
fn option_files(home: &Path, vars: &Vars) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = variable(vars, "MYSQL_HOME").map(|d| Path::new(d).join("my.cnf")).into_iter().collect();
    out.push(home.join(".my.cnf"));
    out
}

pub(crate) fn mysql_paths(home: &Path, vars: &Vars) -> Vec<PathBuf> {
    let mut out = option_files(home, vars);
    // mycli's XDG file is under `~/.config` on macOS too.
    out.extend([home.join(".mylogin.cnf"), home.join(".myclirc"), home.join(".config/mycli/myclirc")]);
    out
}

/// How deep `!include` and `!includedir` are followed, and how many files.
const INCLUDES: usize = 4;
const INCLUDED: usize = 32;

type Sections = Vec<(String, Vec<(String, String)>)>;

/// The sections of an option file, with what `!include` and `!includedir`
/// bring in at their place (only `.cnf` files, and `.ini` on Windows, of a
/// folder, as mysql does).
fn option_sections(path: &Path, text: &str, depth: usize, errors: &mut Vec<String>) -> Sections {
    let mut out = Vec::new();
    let mut part = String::new();
    let mut header = "";
    for line in text.lines() {
        let Some(include) = line.trim().strip_prefix("!include") else {
            if line.trim().starts_with('[') {
                header = line.trim();
            }
            part.push_str(line);
            part.push('\n');
            continue;
        };
        out.extend(ini(&part));
        // What follows belongs to the group open before the include.
        part = format!("{header}\n");
        let files: Vec<PathBuf> = match include.strip_prefix("dir") {
            Some(dir) => {
                let mut files: Vec<PathBuf> = std::fs::read_dir(dir.trim())
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.extension().is_some_and(|e| e == "cnf" || cfg!(windows) && e == "ini"))
                    .take(INCLUDED)
                    .collect();
                files.sort();
                files
            }
            None => vec![PathBuf::from(include.trim())],
        };
        // A relative path would be read against wherever mysql was started.
        for file in files.into_iter().filter(|f| f.is_absolute() && f != path && depth < INCLUDES) {
            match read_text(&file) {
                Ok(Some(text)) => out.extend(option_sections(&file, &text, depth + 1, errors)),
                Ok(None) => {}
                Err(e) => errors.push(e),
            }
        }
    }
    out.extend(ini(&part));
    out
}

pub(crate) fn mysql(home: &Path, vars: &Vars) -> Read {
    let mut any = false;
    let mut hits = Vec::new();
    let mut errors = Vec::new();

    // One connection from the option files together, the later winning.
    let mut sections = Sections::new();
    let mut label = String::new();
    for path in option_files(home, vars) {
        match read_text(&path) {
            Ok(Some(text)) => {
                any = true;
                label = tilde(home, &path);
                sections.extend(option_sections(&path, &text, 0, &mut errors));
            }
            Ok(None) => {}
            Err(e) => {
                any = true;
                errors.push(e);
            }
        }
    }
    hits.extend(my_cnf_hits(&label, sections, false));

    for path in [home.join(".mylogin.cnf"), home.join(".myclirc"), home.join(".config/mycli/myclirc")] {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if name == ".mylogin.cnf" {
            match std::fs::read(&path) {
                Ok(bytes) if bytes.len() as u64 <= super::util::MAX_FILE => {
                    any = true;
                    match mylogin_decrypt(&bytes) {
                        Some(text) => hits.extend(my_cnf_parse("~/.mylogin.cnf", &text, true)),
                        None => errors.push("~/.mylogin.cnf couldn't be read".to_string()),
                    }
                }
                Ok(_) => errors.push("~/.mylogin.cnf is too large to read".into()),
                Err(_) => {}
            }
            continue;
        }
        match read_text(&path) {
            Ok(Some(text)) => {
                any = true;
                hits.extend(alias_dsn(&text, "mysql", "mycli"));
            }
            Ok(None) => {}
            Err(e) => {
                any = true;
                errors.push(e);
            }
        }
    }
    let note = if !errors.is_empty() {
        Some(errors.join("; "))
    } else if !any {
        Some("Not installed".into())
    } else if hits.is_empty() {
        Some("None saved".into())
    } else {
        None
    };
    Read { hits, found: None, note }
}

/// [`my_cnf_hits`] of one file's text.
pub(crate) fn my_cnf_parse(label: &str, text: &str, login_paths: bool) -> Vec<Hit> {
    my_cnf_hits(label, ini(text), login_paths)
}

/// The client sections of option files. Plain files give one connection from
/// the groups a plain client reads (`[client]`, `[mysql]`, MariaDB's own),
/// not the suffixed ones (`[client_x]`, read only with
/// `--defaults-group-suffix`); `.mylogin.cnf` (`login_paths`) gives one per
/// section.
fn my_cnf_hits(label: &str, sections: Sections, login_paths: bool) -> Vec<Hit> {
    let build = |kv: &[(String, String)]| -> Option<ConnectionProfile> {
        let host = get(kv, "host");
        let user = get(kv, "user");
        if host.is_none() && user.is_none() {
            return None;
        }
        let mut p = ConnectionProfile::new(Engine::MySql);
        p.host = host.unwrap_or("localhost").to_string();
        if let Some(port) = get(kv, "port").and_then(|v| v.parse().ok()) {
            p.port = port;
        }
        if let Some(u) = user {
            p.user = u.to_string();
        }
        if let Some(pw) = get(kv, "password") {
            p.password = pw.to_string();
        }
        if let Some(db) = get(kv, "database") {
            p.database = db.to_string();
        }
        match get(kv, "ssl-mode").map(str::to_ascii_uppercase).as_deref() {
            Some("DISABLED") => p.tls_mode = TlsMode::Off,
            Some("REQUIRED") => p.tls_mode = TlsMode::Require,
            Some("VERIFY_CA") => p.tls_mode = TlsMode::VerifyCa,
            Some("VERIFY_IDENTITY") => p.tls_mode = TlsMode::VerifyFull,
            _ => {}
        }
        // The older switches, still common: `skip-ssl` (bare or `=true`), `ssl=0`.
        let on = |v: &str| v.is_empty() || matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "on");
        if kv.iter().any(|(k, v)| (k == "skip-ssl" && on(v)) || (k == "ssl" && matches!(v.as_str(), "0" | "false" | "off"))) {
            p.tls_mode = TlsMode::Off;
        }
        Some(p)
    };
    if login_paths {
        return sections
            .iter()
            .filter(|(name, _)| !name.is_empty())
            .filter_map(|(name, kv)| {
                let mut p = build(kv)?;
                if name != "client" {
                    p.name = name.clone();
                }
                Some(hit("mysql", label, Some(format!("login path {name}")), p))
            })
            .collect();
    }
    let merged: Vec<(String, String)> = sections
        .into_iter()
        .filter(|(name, _)| matches!(name.as_str(), "client" | "mysql" | "mariadb" | "client-mariadb" | "mariadb-client" | "client-server"))
        .flat_map(|(_, kv)| kv)
        .collect();
    build(&merged).map(|p| vec![hit("mysql", label, None, p)]).unwrap_or_default()
}

/// `.mylogin.cnf` ("obfuscated" by `mysql_config_editor`): 4 unused bytes,
/// a 20-byte key folded into an AES-128 key, then chunks of a 4-byte length
/// and AES-128-ECB ciphertext, each padded PKCS#7.
pub(crate) fn mylogin_decrypt(bytes: &[u8]) -> Option<String> {
    use aes::cipher::{BlockDecrypt, KeyInit, generic_array::GenericArray};
    if bytes.len() < 24 {
        return None;
    }
    let mut key = [0u8; 16];
    for (i, b) in bytes[4..24].iter().enumerate() {
        key[i % 16] ^= b;
    }
    let cipher = aes::Aes128::new_from_slice(&key).ok()?;
    let mut out = Vec::new();
    let mut pos = 24;
    while pos + 4 <= bytes.len() {
        let len = u32::from_le_bytes(bytes[pos..pos + 4].try_into().ok()?) as usize;
        pos += 4;
        if len == 0 || len % 16 != 0 || pos + len > bytes.len() {
            return None;
        }
        let mut chunk = bytes[pos..pos + len].to_vec();
        for block in chunk.chunks_exact_mut(16) {
            cipher.decrypt_block(GenericArray::from_mut_slice(block));
        }
        let pad = *chunk.last()? as usize;
        if pad == 0 || pad > 16 || pad > chunk.len() {
            return None;
        }
        chunk.truncate(chunk.len() - pad);
        out.extend_from_slice(&chunk);
        pos += len;
    }
    String::from_utf8(out).ok()
}

// ---------------------------------------------------------------------------
// sqlplus and SQLcl
// ---------------------------------------------------------------------------

/// Where `tnsnames.ora` can be: `$TNS_ADMIN`, `~/oracle/network/admin`,
/// `$ORACLE_HOME/network/admin`, `~/.oracle`.
fn tns_paths(home: &Path, vars: &Vars) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(dir) = variable(vars, "TNS_ADMIN") {
        out.push(PathBuf::from(dir).join("tnsnames.ora"));
    }
    out.push(home.join("oracle/network/admin/tnsnames.ora"));
    if let Some(dir) = variable(vars, "ORACLE_HOME") {
        out.push(PathBuf::from(dir).join("network/admin/tnsnames.ora"));
    }
    out.push(home.join(".oracle/tnsnames.ora"));
    out
}

pub(crate) fn oracle_paths(home: &Path, vars: &Vars) -> Vec<PathBuf> {
    let mut out = tns_paths(home, vars);
    out.push(home.join(".dbtools/connections"));
    out
}

pub(crate) fn oracle(home: &Path, vars: &Vars) -> Read {
    let mut hits: Vec<Hit> = Vec::new();
    let mut any = false;
    let mut aliases = 0;
    for path in tns_paths(home, vars) {
        if !path.is_file() {
            continue;
        }
        any = true;
        for a in crate::tns::aliases(Some(&path)) {
            if hits.iter().any(|h| matches!(&h.profile.engine_settings.oracle.connect_by, OracleConnectBy::Tns(n) if n.eq_ignore_ascii_case(&a.name))) {
                continue;
            }
            aliases += 1;
            hits.push(tns_hit(home, &a));
        }
    }
    let saved = home.join(".dbtools/connections");
    if saved.is_dir() {
        any = true;
        for dir in super::util::subdirs(&saved) {
            if let Ok(Some(text)) = read_text(&dir.join("dbtools.properties")) {
                hits.extend(sqlcl_parse(&dir, &text));
            }
        }
    }
    let note = if !any {
        Some("Not installed".into())
    } else if aliases > 0 {
        Some(format!("{aliases} {}", if aliases == 1 { "alias" } else { "aliases" }))
    } else if hits.is_empty() {
        Some("None saved".into())
    } else {
        None
    };
    Read { hits, found: None, note }
}

/// A `tnsnames.ora` alias as a profile that connects by the alias, with its
/// host, port and service filled so it merges with the same database found
/// elsewhere. The user is unknown (empty).
pub(crate) fn tns_hit(home: &Path, a: &crate::tns::TnsAlias) -> Hit {
    let mut p = ConnectionProfile::new(Engine::Oracle);
    p.host = a.host.clone();
    p.port = a.port;
    p.database = a.service.clone().or_else(|| a.sid.clone()).unwrap_or_default();
    p.user.clear();
    p.engine_settings.oracle.connect_by = OracleConnectBy::Tns(a.name.clone());
    if a.tls {
        p.tls_mode = TlsMode::Require;
    }
    p.name = a.name.to_ascii_lowercase();
    let mut h = hit("oracle", "tnsnames.ora", Some(format!("alias {} in {}", a.name, tilde(home, &a.file))), p);
    h.needs_you.push("Enter the user name".into());
    h
}

/// SQLcl's saved connections (`conn -save`, `connmgr import`, and the Oracle
/// extension for VS Code): `dbtools.properties` in
/// `~/.dbtools/connections/<id>`, with either a `connectionString` or (type
/// `ORACLE_BASIC`) `host`, `port` and `serviceName` or `sid`; a SYSDBA role
/// is in `ojdbc.properties` beside it. The password stays in the
/// connection's wallet.
pub(crate) fn sqlcl_parse(dir: &Path, text: &str) -> Vec<Hit> {
    let mut kv = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') || line.starts_with('!') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=').or_else(|| line.split_once(':')) {
            kv.push((k.trim().to_ascii_lowercase(), v.trim().replace("\\:", ":").replace("\\=", "=")));
        }
    }
    let val = |keys: &[&str]| kv.iter().find(|(k, v)| keys.contains(&k.as_str()) && !v.is_empty()).map(|(_, v)| v.clone());
    let url = val(&["url", "customurl", "connectionurl", "connectionstring", "connectstring"]);
    let mut p = match url {
        // `connectionString` is a URL, an EZConnect `host:port/service`, a
        // descriptor, or (as SQLcl writes for an alias) a bare TNS alias such
        // as `SALES.EXAMPLE.COM`.
        Some(url) if !url.contains(':') && !url.contains('/') && !url.contains('(') && !url.contains('@') => {
            let mut p = ConnectionProfile::new(Engine::Oracle);
            p.engine_settings.oracle.connect_by = OracleConnectBy::Tns(url);
            p.database.clear();
            p
        }
        Some(url) => {
            let url = if url.contains("://") || url.to_ascii_lowercase().starts_with("jdbc:") { url } else { format!("jdbc:oracle:thin:@{url}") };
            let Some(p) = from_string(&url) else { return Vec::new() };
            p
        }
        // `ORACLE_BASIC`: the parts, no connection string.
        None => {
            let Some(host) = val(&["host", "hostname"]) else { return Vec::new() };
            let mut p = ConnectionProfile::new(Engine::Oracle);
            p.host = host;
            if let Some(port) = val(&["port"]).and_then(|v| v.parse().ok()) {
                p.port = port;
            }
            if let Some(service) = val(&["servicename"]) {
                p.database = service;
            } else if let Some(sid) = val(&["sid"]) {
                p.database = sid;
                p.engine_settings.oracle.connect_by = OracleConnectBy::Sid;
            }
            p
        }
    };
    if let Some(u) = val(&["user", "username"]) {
        p.user = u;
    }
    if let Ok(Some(more)) = read_text(&dir.join("ojdbc.properties"))
        && more.lines().any(|l| l.trim().eq_ignore_ascii_case("internal_logon=sysdba"))
    {
        p.engine_settings.oracle.connect_as = crate::OracleConnectAs::Sysdba;
    }
    p.password.clear();
    p.name = val(&["name"]).unwrap_or_else(|| dir.file_name().unwrap_or_default().to_string_lossy().into_owned());
    vec![hit("oracle", "SQLcl", Some(format!("saved connection {}", p.name)), p)]
}

// ---------------------------------------------------------------------------
// usql
// ---------------------------------------------------------------------------

pub(crate) fn usql_paths(home: &Path) -> Vec<PathBuf> {
    vec![config_dir(home).join("usql/config.yaml"), home.join(".usqlpass")]
}

pub(crate) fn usql(home: &Path) -> Read {
    let files = usql_paths(home);
    read_files(
        home,
        &files,
        |path, text| if path.extension().is_some_and(|e| e == "yaml") { usql_config_parse(text) } else { usqlpass_parse(text) },
        "None saved",
    )
}

/// usql's short schemes as the ones Jnana's parser knows.
pub(crate) fn usql_url(url: &str) -> Option<ConnectionProfile> {
    let (scheme, rest) = url.split_once(':')?;
    let scheme = match scheme.to_ascii_lowercase().as_str() {
        // usql's names for each driver, the alternative drivers included
        // (pgx, mymysql, godror), as its own sample files use them.
        "pg" | "pgsql" | "postgres" | "postgresql" | "pq" | "pgx" | "px" => "postgres",
        "my" | "mysql" | "maria" | "mariadb" | "aurora" | "mymysql" | "zm" => "mysql",
        "or" | "ora" | "oracle" | "oci" | "oci8" | "godror" | "gr" => "oracle",
        _ => return None,
    };
    let rest = rest.trim_start_matches('/');
    from_string(&format!("{scheme}://{rest}"))
}

/// `connections:` in usql's `config.yaml`: `name: url`, or a map of
/// `protocol`, `hostname`, `port`, `database`, `username`, `password`.
pub(crate) fn usql_config_parse(text: &str) -> Vec<Hit> {
    let mut out = Vec::new();
    let mut in_conns = false;
    let mut base: Option<usize> = None;
    let mut current: Option<(String, Vec<(String, String)>)> = None;
    let flush = |cur: Option<(String, Vec<(String, String)>)>, out: &mut Vec<Hit>| {
        let Some((name, kv)) = cur else { return };
        let g = |k: &str| kv.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone()).filter(|v| !v.is_empty());
        let Some(proto) = g("protocol").or_else(|| g("proto")) else { return };
        let host = g("hostname").or_else(|| g("host")).unwrap_or_else(|| "localhost".into());
        let port = g("port").map(|p| format!(":{p}")).unwrap_or_default();
        let db = g("database").map(|d| format!("/{d}")).unwrap_or_default();
        let creds = match (g("username").or_else(|| g("user")), g("password")) {
            (Some(u), Some(pw)) => format!("{u}:{pw}@"),
            (Some(u), None) => format!("{u}@"),
            _ => String::new(),
        };
        if let Some(mut p) = usql_url(&format!("{proto}://{creds}{host}{port}{db}")) {
            p.name = name.clone();
            out.push(hit("usql", "usql", Some(format!("connection {name}")), p));
        }
    };
    for line in text.lines() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        let t = line.trim();
        if indent == 0 {
            flush(current.take(), &mut out);
            in_conns = t == "connections:";
            base = None;
            continue;
        }
        if !in_conns {
            continue;
        }
        let Some((k, v)) = t.split_once(':') else { continue };
        let (k, v) = (k.trim().to_string(), super::util::unquote(v.trim()).to_string());
        let base_indent = *base.get_or_insert(indent);
        if indent == base_indent {
            flush(current.take(), &mut out);
            if v.is_empty() {
                current = Some((k, Vec::new()));
            } else if let Some(mut p) = usql_url(&v) {
                p.name = k.clone();
                out.push(hit("usql", "usql", Some(format!("connection {k}")), p));
            }
        } else if let Some((_, kv)) = current.as_mut() {
            kv.push((k.to_ascii_lowercase(), v));
        }
    }
    flush(current.take(), &mut out);
    out
}

/// `~/.usqlpass`: `protocol:host:port:dbname:user:password`.
pub(crate) fn usqlpass_parse(text: &str) -> Vec<Hit> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let f: Vec<&str> = line.trim().splitn(6, ':').collect();
        if f.len() != 6 || f.iter().take(2).any(|s| s.is_empty() || *s == "*") || f[4] == "*" {
            continue;
        }
        let port = if f[2] == "*" { String::new() } else { format!(":{}", f[2]) };
        let db = if f[3] == "*" { String::new() } else { format!("/{}", f[3]) };
        let Some(mut p) = usql_url(&format!("{}://{}@{}{port}{db}", f[0], f[4], f[1])) else { continue };
        p.password = f[5].to_string();
        out.push(hit("usql", "~/.usqlpass", Some(format!("line {}", n + 1)), p));
    }
    out
}
