//! SQL clients with a window: DBeaver, DataGrip and the JetBrains IDEs,
//! pgAdmin 4, MySQL Workbench, SQL Developer, Beekeeper Studio, DbVisualizer,
//! SQuirreL, VS Code's SQLTools and Azure Data Studio.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::util::{El, config_dir, damaged, data_dir, expand, hit, keep, read_text, sqlite_copy, strip_jsonc, subdirs, tilde, xml_broken, xml_elements};
use super::{Hit, Read};
use crate::import::dbeaver;
use crate::{ConnectionProfile, Engine, OracleConnectBy, SshAuth, SshTunnel, TlsMode};

/// A connection string (URL, JDBC, EZConnect) as a profile.
pub(crate) fn from_string(s: &str) -> Option<ConnectionProfile> {
    crate::parse::connection_string(s).ok().map(|p| p.to_profile())
}

/// The engine a driver or provider name means ("postgresql", "com.mysql.jdbc.Driver", "OracleDB").
pub(crate) fn engine_named(s: &str) -> Option<Engine> {
    let s = s.to_ascii_lowercase();
    if s.contains("postgres") || s.contains("pgsql") || s == "pg" || s.contains("redshift") || s.contains("cockroach") {
        Some(Engine::Postgres)
    } else if s.contains("mysql") || s.contains("mariadb") {
        Some(Engine::MySql)
    } else if s.contains("oracle") {
        Some(Engine::Oracle)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// DBeaver
// ---------------------------------------------------------------------------

/// Where DBeaver keeps its data: `chosen` alone when given
/// ([`super::super::ScanOptions::dbeaver_data`]), else the platform's places.
pub(crate) fn dbeaver_places(home: &Path, chosen: Option<&Path>) -> Vec<dbeaver::Place> {
    match chosen {
        Some(path) => vec![dbeaver::Place { path: path.to_path_buf(), label: "Chosen folder" }],
        None => dbeaver::locate::places(home, Some(&data_dir(home))),
    }
}

/// DBeaver's connections through `import::dbeaver`, with their scripts
/// counted and passwords filled where DBeaver could give them.
#[cfg(test)]
pub(crate) fn dbeaver(home: &Path) -> Read {
    dbeaver_in(&dbeaver_places(home, None))
}

/// [`dbeaver`] from the given places.
pub(crate) fn dbeaver_in(places: &[dbeaver::Place]) -> Read {
    let (ws, _) = dbeaver::locate::find(places);
    let Some(ws) = ws else { return Read::note("Not installed") };
    let found = dbeaver::read(&ws);
    let mut hits = Vec::new();
    for c in &found.connections {
        let detail = match &c.profile.ssh {
            Some(ssh) => Some(format!("SSH through {}", ssh.host)),
            None => c.folder.clone(),
        };
        let mut h = hit("dbeaver", "DBeaver", detail, c.profile.clone());
        h.needs_you = c.needs_you.clone();
        h.scripts = found.scripts.iter().filter(|s| s.connection.as_deref() == Some(c.dbeaver_id.as_str())).count();
        hits.push(h);
    }
    let mut notes = Vec::new();
    let with = found.with_password();
    if with > 0 {
        notes.push(format!("{with} with passwords"));
    }
    if !found.unsupported.is_empty() {
        notes.push(format!("{} for other databases", found.unsupported.len()));
    }
    notes.extend(found.notes.iter().cloned());
    Read { hits, found: None, note: (!notes.is_empty()).then(|| notes.join(" · ")) }
}

// ---------------------------------------------------------------------------
// DataGrip and the JetBrains IDEs
// ---------------------------------------------------------------------------

/// The JetBrains settings folders (`~/.config/JetBrains/DataGrip2024.2`, …).
fn jetbrains_configs(home: &Path) -> Vec<PathBuf> {
    subdirs(&config_dir(home).join("JetBrains"))
}

pub(crate) fn jetbrains_paths(home: &Path) -> Vec<PathBuf> {
    vec![config_dir(home).join("JetBrains"), home.join("DataGripProjects")]
}

/// Global data sources (`options/dataSources.xml`), DataGrip projects, and
/// `.idea` folders in the project folders. Passwords are in the system
/// keyring, which Jnana does not open; only very old IDEs (before 2016)
/// kept them in the file, lightly scrambled.
pub(crate) fn jetbrains(home: &Path, project_dirs: &[PathBuf]) -> Read {
    // (settings folder, the project folder its `$PROJECT_DIR$` means, label)
    let mut sources: Vec<(PathBuf, Option<PathBuf>, String)> = Vec::new();
    // SSH configurations are kept per IDE, not per project, so a project's
    // data sources look theirs up in every IDE's list.
    let mut global_ssh = String::new();
    for cfg in jetbrains_configs(home) {
        let product = cfg.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let product: String = product.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.').to_string();
        let label = match product.as_str() {
            "DataGrip" => "DataGrip".to_string(),
            "IntelliJIdea" | "IdeaIC" => "IntelliJ IDEA".to_string(),
            "PyCharm" | "PyCharmCE" => "PyCharm".to_string(),
            "" => "JetBrains".to_string(),
            other => other.to_string(),
        };
        if let Ok(Some(t)) = read_text(&cfg.join("options/sshConfigs.xml")) {
            global_ssh.push_str(&t);
        }
        sources.push((cfg.join("options"), None, label));
    }
    for project in subdirs(&home.join("DataGripProjects")) {
        let label = format!("DataGrip project {}", project.file_name().unwrap_or_default().to_string_lossy());
        sources.push((project.join(".idea"), Some(project), label));
    }
    for dir in super::util::project_dirs(home, project_dirs) {
        let idea = dir.join(".idea");
        if idea.join("dataSources.xml").is_file() {
            let label = format!(".idea in {}", tilde(home, &dir));
            sources.push((idea, Some(dir), label));
        }
    }
    if sources.is_empty() {
        return Read::note("Not installed");
    }
    let mut hits = Vec::new();
    let mut errors = Vec::new();
    for (dir, project, label) in sources {
        let main = match read_text(&dir.join("dataSources.xml")) {
            Ok(Some(t)) => t,
            Ok(None) => continue,
            Err(e) => {
                errors.push(e);
                continue;
            }
        };
        let local = read_text(&dir.join("dataSources.local.xml")).ok().flatten().unwrap_or_default();
        // A project may keep its own SSH configurations too.
        let mut ssh = read_text(&dir.join("sshConfigs.xml")).ok().flatten().unwrap_or_default();
        ssh.push_str(&global_ssh);
        let found = jetbrains_sources(home, project.as_deref(), &main, &local, &ssh, &label);
        if xml_broken(&main) {
            errors.push(damaged(home, &dir.join("dataSources.xml"), !found.is_empty()));
        }
        hits.extend(found);
        keep(&hits);
    }
    let with = hits.iter().filter(|h| h.source.has_password).count();
    let note = if hits.is_empty() && errors.is_empty() {
        Some("None saved".into())
    } else if !errors.is_empty() {
        Some(errors.join("; "))
    } else if with > 0 {
        Some(format!("{with} with passwords · the others stay in DataGrip; type them once"))
    } else {
        Some("passwords stay in DataGrip; type them once".into())
    };
    Read { hits, found: None, note }
}

/// The data sources of one `dataSources.xml`, merged with
/// `dataSources.local.xml` (by uuid) and the SSH configurations in
/// `sshConfigs.xml`. Covers both layouts seen in real files:
///
/// - IDEs from 2016 on: the URL and driver in `dataSources.xml`; the user,
///   SSH and SSL settings in `dataSources.local.xml`; SSH as a reference
///   (`ssh-config-id`) into `sshConfigs.xml` since 2020.
/// - Older IDEs: everything in `dataSources.xml`, SSH inline
///   (`proxy-host`, `user`, `private-key-path`) and the passwords scrambled
///   in `user-password`.
///
/// `project` is the folder `$PROJECT_DIR$` stands for (none for the global
/// list).
pub(crate) fn jetbrains_sources(home: &Path, project: Option<&Path>, main: &str, local: &str, ssh_configs: &str, label: &str) -> Vec<Hit> {
    let locals = xml_elements(local, "data-source");
    let sshes = xml_elements(ssh_configs, "sshConfig");
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for ds in xml_elements(main, "data-source") {
        let uuid = ds.attr("uuid").unwrap_or_default();
        // The same data source copied twice (a merge gone wrong) counts once.
        if !uuid.is_empty() && !seen.insert(uuid.clone()) {
            continue;
        }
        let name = ds.attr("name").unwrap_or_default();
        let Some(url) = ds.child("jdbc-url") else { continue };
        let Some(mut p) = from_string(&url) else { continue };
        let driver = ds.child("driver-ref").or_else(|| ds.child("jdbc-driver")).unwrap_or_default();
        if engine_named(&driver).is_some_and(|e| e != p.engine) {
            continue;
        }
        let local = locals.iter().find(|l| !uuid.is_empty() && l.attr("uuid").as_deref() == Some(uuid.as_str()));
        // A setting in the local file wins over one in the shared file.
        let pick = |tag: &str| local.and_then(|l| l.child(tag)).or_else(|| ds.child(tag));
        if let Some(user) = pick("user-name") {
            p.user = user;
        }
        if let Some(pw) = pick("user-password").and_then(|s| jetbrains_unscramble(&s)) {
            p.password = pw;
        }
        // MySQL URLs often name no database; the schema the data source is
        // scoped to stands in for it.
        if p.engine == Engine::MySql && p.database.is_empty() {
            p.database = local.and_then(jetbrains_scope).or_else(|| jetbrains_scope(&ds)).unwrap_or_default();
        }
        let props = local.and_then(|l| first(l, "ssh-properties")).or_else(|| first(&ds, "ssh-properties"));
        if let Some(props) = props.filter(|s| s.child("enabled").as_deref() == Some("true")) {
            p.ssh = match props.child("ssh-config-id") {
                Some(id) => sshes.iter().find(|c| c.attr("id").as_deref() == Some(id.as_str())).map(|c| jetbrains_ssh(home, project, c)),
                None => jetbrains_inline_ssh(home, project, &props),
            };
        }
        let ssl = local.and_then(|l| first(l, "ssl-config")).or_else(|| first(&ds, "ssl-config"));
        if let Some(ssl) = ssl.filter(|s| s.child("enabled").as_deref() == Some("true")) {
            p.tls_mode = match ssl.child("mode").as_deref() {
                Some("VERIFY_CA") => TlsMode::VerifyCa,
                Some("VERIFY_FULL") => TlsMode::VerifyFull,
                // REQUIRE, and SSL turned on with no mode (IDEs before 2020).
                _ => TlsMode::Require,
            };
            let path = |tag: &str| ssl.child(tag).map(|s| jetbrains_path(home, project, &s));
            p.ca_cert = path("ca-cert");
            p.client_cert = path("client-cert");
            p.client_key = path("client-key");
        }
        // The MariaDB driver, or the server the IDE last saw (`dbms="MARIADB"`).
        let dbms = local.and_then(|l| first(l, "database-info")).and_then(|i| i.attr("dbms")).unwrap_or_default();
        if p.engine == Engine::MySql {
            if driver.to_ascii_lowercase().contains("mariadb") || dbms.eq_ignore_ascii_case("mariadb") {
                p.server_flavor = Some(crate::Flavor::MariaDb);
            } else if dbms.eq_ignore_ascii_case("mysql") {
                p.server_flavor = Some(crate::Flavor::MySql);
            }
        }
        if let Some(group) = ds.attr("group-name").filter(|g| !g.trim().is_empty()) {
            p.group = Some(group);
        }
        p.name = name;
        let detail = p.ssh.as_ref().map(|s| format!("SSH through {}", s.host)).or_else(|| p.group.clone());
        out.push(hit("jetbrains", label, detail, p));
    }
    out
}

fn first<'a>(el: &El<'a>, tag: &str) -> Option<El<'a>> {
    xml_elements(el.inner, tag).into_iter().next()
}

/// The one schema a MySQL data source is scoped to: `<node kind="schema"
/// qname="shop"/>` in the introspection scope (2020 on), or the old
/// `<default-schemas>shop.*</default-schemas>`. `@` means "the current
/// one", and a list of several says nothing about a default.
fn jetbrains_scope(ds: &El) -> Option<String> {
    let scope = first(ds, "introspection-scope");
    if let Some(scope) = scope {
        let names: Vec<String> = xml_elements(scope.inner, "node")
            .iter()
            .filter(|n| n.attr("kind").as_deref() == Some("schema") && n.attr("negative").is_none())
            .filter_map(|n| n.attr("qname"))
            .filter(|q| q != "@" && q != "*" && !q.contains(','))
            .collect();
        return (names.len() == 1).then(|| names[0].clone());
    }
    let schemas = ds.child("default-schemas")?;
    let names: Vec<&str> = schemas.split_whitespace().filter_map(|s| s.strip_suffix(".*")).filter(|s| !s.is_empty() && *s != "*").collect();
    (names.len() == 1).then(|| names[0].to_string())
}

/// Old IDEs' `user-password`: each character as four hex digits, XORed
/// with 0xDFAA. Not encryption, only scrambling, so it reads back as is.
pub(crate) fn jetbrains_unscramble(s: &str) -> Option<String> {
    let s = s.trim();
    if s.is_empty() || s.len() % 4 != 0 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let units: Vec<u16> = (0..s.len()).step_by(4).filter_map(|i| u16::from_str_radix(&s[i..i + 4], 16).ok()).map(|u| u ^ 0xdfaa).collect();
    String::from_utf16(&units).ok().filter(|p| !p.is_empty() && !p.chars().any(char::is_control))
}

/// A path with the IDE's macros filled in: `$USER_HOME$` is the home
/// folder, `$PROJECT_DIR$` and `$ProjectFileDir$` the project folder.
fn jetbrains_path(home: &Path, project: Option<&Path>, s: &str) -> PathBuf {
    let mut s = s.trim().replace("$USER_HOME$", "~");
    if let Some(dir) = project {
        for m in ["$PROJECT_DIR$", "$ProjectFileDir$"] {
            s = s.replace(m, &dir.to_string_lossy());
        }
    }
    expand(home, &s)
}

/// An entry of `sshConfigs.xml` (2020 on). `authType` is left out for a key
/// file in most versions, and `OPEN_SSH` means "as ~/.ssh/config and the
/// agent say".
fn jetbrains_ssh(home: &Path, project: Option<&Path>, cfg: &El) -> SshTunnel {
    let mut t = SshTunnel::new(cfg.attr("host").unwrap_or_default(), cfg.attr("username").unwrap_or_default());
    if let Some(port) = cfg.attr("port").and_then(|p| p.parse().ok()) {
        t.port = port;
    }
    let key = cfg.attr("keyPath").filter(|k| !k.trim().is_empty()).map(|k| SshAuth::KeyFile(jetbrains_path(home, project, &k)));
    t.auth = match cfg.attr("authType").as_deref() {
        Some("PASSWORD") => SshAuth::Password,
        Some("OPEN_SSH") => SshAuth::Agent,
        _ => key.unwrap_or(SshAuth::Agent),
    };
    t
}

/// SSH written inside the data source (IDEs before 2020): `proxy-host`,
/// `proxy-port`, `user`, then `use-password` or `auth-type`, and
/// `private-key-path`. The old files keep the SSH password scrambled like
/// the database one.
fn jetbrains_inline_ssh(home: &Path, project: Option<&Path>, props: &El) -> Option<SshTunnel> {
    let host = props.child("proxy-host")?;
    let mut t = SshTunnel::new(host, props.child("user").unwrap_or_default());
    if let Some(port) = props.child("proxy-port").and_then(|p| p.parse().ok()) {
        t.port = port;
    }
    let key = props.child("private-key-path").or_else(|| props.child("private-key-file")).map(|k| SshAuth::KeyFile(jetbrains_path(home, project, &k)));
    let use_password = props.child("use-password").as_deref() == Some("true");
    t.auth = match props.child("auth-type").as_deref() {
        Some("PASSWORD") => SshAuth::Password,
        Some("OPEN_SSH" | "AGENT") => SshAuth::Agent,
        Some("KEY_PAIR") => key.unwrap_or(SshAuth::Agent),
        _ if use_password => SshAuth::Password,
        _ => key.unwrap_or(SshAuth::Agent),
    };
    if t.auth == SshAuth::Password
        && let Some(pw) = props.child("password").and_then(|s| jetbrains_unscramble(&s))
    {
        t.secret = pw;
    }
    Some(t)
}

// ---------------------------------------------------------------------------
// pgAdmin 4
// ---------------------------------------------------------------------------

pub(crate) fn pgadmin_path(home: &Path) -> PathBuf {
    if cfg!(windows) { home.join("AppData/Roaming/pgAdmin/pgadmin4.db") } else { home.join(".pgadmin/pgadmin4.db") }
}

/// The `server` table of pgAdmin's SQLite file, opened read only. Saved
/// passwords are encrypted with pgAdmin's master password and stay there.
pub(crate) fn pgadmin(home: &Path) -> Read {
    let path = pgadmin_path(home);
    if !path.is_file() {
        return Read::note("Not installed");
    }
    match pgadmin_read(&path) {
        Ok((hits, locked, whole)) => {
            let note = if !whole {
                damaged(home, &path, !hits.is_empty())
            } else if hits.is_empty() {
                "None saved".into()
            } else if locked {
                "passwords stay in pgAdmin; type them once".into()
            } else {
                "no passwords saved".into()
            };
            Read { hits, found: None, note: Some(note) }
        }
        Err(e) => Read::note(e),
    }
}

/// The connections, whether any has a saved password, and whether all of the
/// file could be read.
fn pgadmin_read(path: &Path) -> Result<(Vec<Hit>, bool, bool), String> {
    use rusqlite::types::Value as V;
    let copy = sqlite_copy(path, "pgAdmin's settings")?;
    let conn = &copy.conn;
    let mut whole = copy.sound;
    // Server groups; "Servers" is the one every install starts with.
    let groups: std::collections::HashMap<i64, String> = conn
        .prepare("SELECT id, name FROM servergroup")
        .and_then(|mut st| st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?.collect())
        .unwrap_or_default();
    let mut stmt = conn.prepare("SELECT * FROM server").map_err(|e| format!("couldn't read pgAdmin's servers ({e})"))?;
    let names: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
    let mut rows = stmt.query([]).map_err(|e| format!("couldn't read pgAdmin's servers ({e})"))?;
    let mut hits = Vec::new();
    let mut locked = false;
    loop {
        let row = match rows.next() {
            Ok(Some(row)) => row,
            Ok(None) => break,
            Err(_) => {
                whole = false;
                break;
            }
        };
        let col = |name: &str| -> Option<String> {
            let i = names.iter().position(|n| n == name)?;
            match row.get::<_, V>(i).ok()? {
                V::Text(s) if !s.is_empty() => Some(s),
                V::Integer(n) => Some(n.to_string()),
                _ => None,
            }
        };
        if col("password").is_some() {
            locked = true;
        }
        let mut p = ConnectionProfile::new(Engine::Postgres);
        let Some(host) = col("host").or_else(|| col("hostaddr")) else { continue };
        p.host = host;
        if let Some(port) = col("port").and_then(|v| v.parse().ok()) {
            p.port = port;
        }
        if let Some(db) = col("maintenance_db") {
            p.database = db;
        }
        if let Some(u) = col("username") {
            p.user = u;
        }
        let ssl = col("ssl_mode").or_else(|| {
            col("connection_params").and_then(|j| serde_json::from_str::<Value>(&j).ok()).and_then(|v| v.get("sslmode").and_then(Value::as_str).map(str::to_string))
        });
        if let Some(mode) = ssl {
            p.tls_mode = match mode.as_str() {
                "disable" => TlsMode::Off,
                "require" => TlsMode::Require,
                "verify-ca" => TlsMode::VerifyCa,
                "verify-full" => TlsMode::VerifyFull,
                _ => TlsMode::Prefer,
            };
        }
        if col("use_ssh_tunnel").as_deref() == Some("1")
            && let Some(th) = col("tunnel_host")
        {
            let mut t = SshTunnel::new(th, col("tunnel_username").unwrap_or_default());
            if let Some(port) = col("tunnel_port").and_then(|v| v.parse().ok()) {
                t.port = port;
            }
            // pgAdmin: 0 = password, 1 = identity file.
            t.auth = match (col("tunnel_authentication").as_deref(), col("tunnel_identity_file")) {
                (Some("1"), Some(f)) => SshAuth::KeyFile(PathBuf::from(f)),
                (Some("0"), _) => SshAuth::Password,
                _ => SshAuth::Agent,
            };
            p.ssh = Some(t);
        }
        p.group = col("servergroup_id").and_then(|id| id.parse::<i64>().ok()).and_then(|id| groups.get(&id).cloned()).filter(|g| g != "Servers").map(|g| g.replace('/', "-"));
        p.name = col("name").unwrap_or_default();
        let detail = p.ssh.as_ref().map(|s| format!("SSH through {}", s.host)).or_else(|| p.group.clone());
        hits.push(hit("pgadmin", "pgAdmin 4", detail, p));
    }
    Ok((hits, locked, whole))
}

// ---------------------------------------------------------------------------
// MySQL Workbench
// ---------------------------------------------------------------------------

pub(crate) fn workbench_path(home: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/MySQL/Workbench/connections.xml")
    } else if cfg!(windows) {
        home.join("AppData/Roaming/MySQL/Workbench/connections.xml")
    } else {
        home.join(".mysql/workbench/connections.xml")
    }
}

pub(crate) fn workbench(home: &Path) -> Read {
    match read_text(&workbench_path(home)) {
        Ok(None) => Read::note("Not installed"),
        Err(e) => Read::note(e),
        Ok(Some(text)) => {
            let hits = workbench_parse(home, &text);
            let note = if xml_broken(&text) {
                damaged(home, &workbench_path(home), !hits.is_empty())
            } else if hits.is_empty() {
                "None saved".into()
            } else {
                "passwords stay in MySQL Workbench; type them once".into()
            };
            Read { hits, found: None, note: Some(note) }
        }
    }
}

/// Workbench's GRT XML: one `db.mgmt.Connection` object per connection, its
/// settings as `<value key="hostName">…</value>` inside.
///
/// Real files show three quirks this handles: settings kept from an
/// earlier connection method (an `sshHost` left on a plain TCP connection),
/// a file committed mid-merge with both sides of a conflict (the same
/// connection twice), and empty `key=""` entries.
pub(crate) fn workbench_parse(home: &Path, text: &str) -> Vec<Hit> {
    // The object itself, not a `<link>` to one or the list's
    // `content-struct-name`.
    let marker = "<value type=\"object\" struct-name=\"db.mgmt.Connection\"";
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for part in text.split(marker).skip(1) {
        let id = part.split('>').next().and_then(|head| super::util::xml_attr(head, "id")).unwrap_or_default();
        if !id.is_empty() && !seen.insert(id.to_ascii_lowercase()) {
            continue;
        }
        let value = |key: &str| -> Option<String> {
            let needle = format!("key=\"{key}\"");
            let i = part.find(&needle)?;
            let rest = &part[i + needle.len()..];
            let gt = rest.find('>')?;
            if rest[..gt].ends_with('/') {
                return None;
            }
            let body = &rest[gt + 1..];
            let end = body.find('<')?;
            Some(super::util::xml_unescape(body[..end].trim())).filter(|s| !s.is_empty())
        };
        let driver = value("driver").unwrap_or_default();
        let mut p = ConnectionProfile::new(Engine::MySql);
        // A socket connection (`native_socket`) has no host: it is this machine.
        p.host = value("hostName").unwrap_or_else(|| "localhost".into());
        if let Some(port) = value("port").and_then(|v| v.parse().ok()) {
            p.port = port;
        }
        if let Some(u) = value("userName") {
            p.user = u;
        }
        p.database = value("schema").unwrap_or_default();
        // Workbench's "Use SSL": 0 no, 1 if available, 2 require,
        // 3 require and verify CA, 4 require and verify identity.
        p.tls_mode = match value("useSSL").as_deref() {
            Some("0") => TlsMode::Off,
            Some("2") => TlsMode::Require,
            Some("3") => TlsMode::VerifyCa,
            Some("4") => TlsMode::VerifyFull,
            _ => p.tls_mode,
        };
        let file = |key: &str| value(key).map(|f| expand(home, &f));
        p.ca_cert = file("sslCA");
        p.client_cert = file("sslCert");
        p.client_key = file("sslKey");
        // Only the "TCP/IP over SSH" method tunnels; the SSH settings stay
        // in the file after switching back to plain TCP.
        if driver.ends_with("_sshtun")
            && let Some(ssh_host) = value("sshHost")
        {
            let (h, port) = match ssh_host.rsplit_once(':') {
                Some((h, port)) if port.parse::<u16>().is_ok() => (h.to_string(), port.parse().unwrap_or(22)),
                _ => (ssh_host.clone(), 22),
            };
            let mut t = SshTunnel::new(h, value("sshUserName").unwrap_or_default());
            t.port = port;
            t.auth = match value("sshKeyFile") {
                Some(key) => SshAuth::KeyFile(expand(home, &key)),
                // Workbench asks for the SSH password when there is no key.
                None => SshAuth::Password,
            };
            p.ssh = Some(t);
        }
        // The connection's own name comes after its parameters.
        p.name = value("name").unwrap_or_default();
        let detail = p.ssh.as_ref().map(|s| format!("SSH through {}", s.host));
        out.push(hit("workbench", "MySQL Workbench", detail, p));
    }
    out
}

// ---------------------------------------------------------------------------
// Oracle SQL Developer
// ---------------------------------------------------------------------------

pub(crate) fn sqldeveloper_root(home: &Path) -> PathBuf {
    if cfg!(windows) { home.join("AppData/Roaming/SQL Developer") } else { home.join(".sqldeveloper") }
}

/// Every `connections.json` (and the older `connections.xml`, SQL Developer
/// 4 and before) under `~/.sqldeveloper/system*/o.jdeveloper.db.connection*`.
/// Saved passwords are encrypted with a key of the install; Jnana does not
/// read them.
pub(crate) fn sqldeveloper(home: &Path) -> Read {
    let root = sqldeveloper_root(home);
    if !root.is_dir() {
        return Read::note("Not installed");
    }
    let mut files = Vec::new();
    for system in subdirs(&root).into_iter().filter(|d| d.file_name().is_some_and(|n| n.to_string_lossy().starts_with("system"))) {
        for conn in subdirs(&system).into_iter().filter(|d| d.file_name().is_some_and(|n| n.to_string_lossy().starts_with("o.jdeveloper.db.connection"))) {
            files.push(conn.join("connections.json"));
            files.push(conn.join("connections.xml"));
        }
    }
    let mut hits: Vec<Hit> = Vec::new();
    let mut saved = 0;
    let mut errors = Vec::new();
    for f in files {
        match read_text(&f) {
            Ok(Some(text)) => {
                let xml = f.extension().is_some_and(|e| e == "xml");
                let (h, s) = if xml { sqldeveloper_xml_parse(&text) } else { sqldeveloper_parse(&text) };
                if if xml { xml_broken(&text) } else { serde_json::from_str::<Value>(&text).is_err() } {
                    errors.push(damaged(home, &f, !h.is_empty()));
                }
                saved += s;
                hits.extend(h);
                keep(&hits);
            }
            Ok(None) => {}
            Err(e) => errors.push(e),
        }
    }
    let note = if !errors.is_empty() {
        Some(errors.join("; "))
    } else if saved > 0 {
        Some("passwords encrypted by SQL Developer".into())
    } else if hits.is_empty() {
        Some("None saved".into())
    } else {
        None
    };
    Read { hits, found: None, note }
}

/// The connections of one `connections.json`, and how many had a saved password.
pub(crate) fn sqldeveloper_parse(text: &str) -> (Vec<Hit>, usize) {
    let Ok(root) = serde_json::from_str::<Value>(text) else { return (Vec::new(), 0) };
    let entries = root.get("connections").and_then(Value::as_array).into_iter().flatten().map(|c| {
        let info: Vec<(String, String)> = c
            .get("info")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string())))
            .collect();
        (c.get("name").and_then(Value::as_str).unwrap_or_default().to_string(), info)
    });
    sqldeveloper_entries(entries)
}

/// The older `connections.xml`: one `<Reference name="…">` per connection,
/// the same settings as the JSON's `info` written as
/// `<StringRefAddr addrType="hostname"><Contents>…</Contents>`.
pub(crate) fn sqldeveloper_xml_parse(text: &str) -> (Vec<Hit>, usize) {
    let entries = xml_elements(text, "Reference").into_iter().map(|r| {
        let info: Vec<(String, String)> = xml_elements(r.inner, "StringRefAddr").iter().filter_map(|a| Some((a.attr("addrType")?, a.child("Contents").unwrap_or_default()))).collect();
        (r.attr("name").unwrap_or_default(), info)
    });
    sqldeveloper_entries(entries)
}

/// SQL Developer's connection settings (name, then `info`) as hits. Seen in
/// real files: `OracleConnectionType` BASIC (host, port, `serviceName` or
/// `sid`), TNS (the alias in `customUrl`), ADVANCED (a JDBC URL in
/// `customUrl`, often a whole `DESCRIPTION`), and the folder in `NAV_FOLDER`.
fn sqldeveloper_entries(entries: impl Iterator<Item = (String, Vec<(String, String)>)>) -> (Vec<Hit>, usize) {
    let mut out = Vec::new();
    let mut saved = 0;
    for (name, info) in entries {
        let s = |k: &str| info.iter().find(|(key, _)| key == k).map(|(_, v)| v.trim().to_string()).filter(|v| !v.is_empty());
        if s("password").is_some() {
            saved += 1;
        }
        let kind = s("OracleConnectionType").unwrap_or_else(|| "BASIC".into());
        let driver = s("driver").unwrap_or_default();
        let oracle = driver.is_empty() || driver.to_ascii_lowercase().contains("oracle");
        let mut p = if !oracle || kind == "ADVANCED" || kind == "CUSTOM_URL" {
            if engine_named(&driver).is_none() && !oracle {
                continue;
            }
            match s("customUrl").and_then(|url| from_string(&url)) {
                Some(p) => p,
                None => continue,
            }
        } else {
            let mut p = ConnectionProfile::new(Engine::Oracle);
            if kind == "TNS" {
                // The alias is kept in `customUrl`; older builds used `TnsAlias`.
                let Some(alias) = s("TnsAlias").or_else(|| s("tnsAlias")).or_else(|| s("customUrl").filter(|u| !u.contains(':') && !u.contains('/'))) else { continue };
                p.engine_settings.oracle.connect_by = OracleConnectBy::Tns(alias);
                p.database.clear();
            } else {
                p.host = s("hostname").unwrap_or_else(|| "localhost".into());
                if let Some(port) = s("port").and_then(|v| v.parse().ok()) {
                    p.port = port;
                }
                match (s("serviceName"), s("sid")) {
                    (Some(svc), _) => p.database = svc,
                    (None, Some(sid)) => {
                        p.database = sid;
                        p.engine_settings.oracle.connect_by = OracleConnectBy::Sid;
                    }
                    _ => {}
                }
            }
            p
        };
        if let Some(u) = s("user") {
            p.user = u;
        }
        if s("role").is_some_and(|r| r.eq_ignore_ascii_case("sysdba")) {
            p.engine_settings.oracle.connect_as = crate::OracleConnectAs::Sysdba;
        }
        p.group = s("NAV_FOLDER").map(|f| sqldeveloper_folder(&f)).filter(|g| !g.is_empty());
        p.name = if name.is_empty() { s("ConnName").unwrap_or_default() } else { name };
        let detail = p.group.clone();
        out.push(hit("sqldeveloper", "Oracle SQL Developer", detail, p));
    }
    (out, saved)
}

/// `NAV_FOLDER` is the folder path with each name form-encoded
/// (`Dev+%2F+Test/V01`). A `/` inside a name would read as nesting in
/// Jnana's groups, so it becomes `-`.
fn sqldeveloper_folder(s: &str) -> String {
    s.split('/')
        .map(|part| {
            let bytes = part.as_bytes();
            let mut out = Vec::with_capacity(bytes.len());
            let mut i = 0;
            while i < bytes.len() {
                let hex = bytes.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
                match (bytes[i], hex) {
                    (b'+', _) => out.push(b' '),
                    (b'%', Some(b)) => {
                        out.push(b);
                        i += 2;
                    }
                    (b, _) => out.push(b),
                }
                i += 1;
            }
            String::from_utf8_lossy(&out).replace('/', "-").trim().to_string()
        })
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("/")
}

// ---------------------------------------------------------------------------
// Beekeeper Studio, DbVisualizer, SQuirreL (best effort)
// ---------------------------------------------------------------------------

pub(crate) fn others_paths(home: &Path) -> Vec<PathBuf> {
    vec![config_dir(home).join("beekeeper-studio/app.db"), dbvis_path(home), home.join(".squirrel-sql/SQLAliases23.xml")]
}

/// DbVisualizer's settings: `~/.dbvis/config70/dbvis.xml` up to version 10,
/// then one folder per settings format (`config230`, `config232`, …); the
/// newest that has the file.
pub(crate) fn dbvis_path(home: &Path) -> PathBuf {
    let root = home.join(".dbvis");
    let mut dirs: Vec<(u32, PathBuf)> = subdirs(&root)
        .into_iter()
        .filter_map(|d| {
            let n = d.file_name()?.to_string_lossy().strip_prefix("config")?.parse().ok()?;
            d.join("dbvis.xml").is_file().then_some((n, d))
        })
        .collect();
    dirs.sort();
    dirs.pop().map(|(_, d)| d.join("dbvis.xml")).unwrap_or_else(|| root.join("config70/dbvis.xml"))
}

pub(crate) fn others(home: &Path) -> Read {
    let [beekeeper, dbvis, squirrel] = <[PathBuf; 3]>::try_from(others_paths(home)).unwrap_or_else(|_| unreachable!());
    if !beekeeper.is_file() && !dbvis.is_file() && !squirrel.is_file() {
        return Read::note("Not installed");
    }
    let mut hits = Vec::new();
    let mut errors = Vec::new();
    if beekeeper.is_file() {
        match beekeeper_read(&beekeeper) {
            Ok((h, whole)) => {
                if !whole {
                    errors.push(damaged(home, &beekeeper, !h.is_empty()));
                }
                hits.extend(h);
                keep(&hits);
            }
            Err(e) => errors.push(e),
        }
    }
    for (file, parse) in [(&dbvis, dbvis_parse as fn(&str) -> Vec<Hit>), (&squirrel, squirrel_parse)] {
        match read_text(file) {
            Ok(Some(t)) => {
                let found = parse(&t);
                if xml_broken(&t) {
                    errors.push(damaged(home, file, !found.is_empty()));
                }
                hits.extend(found);
            }
            Ok(None) => {}
            Err(e) => errors.push(e),
        }
    }
    let note = (!errors.is_empty()).then(|| errors.join("; ")).or_else(|| hits.is_empty().then(|| "None saved".into()));
    Read { hits, found: None, note }
}

/// Beekeeper Studio's `app.db`: the `saved_connection` table (columns as
/// its migrations name them), folders in `connection_folder`. Passwords are
/// encrypted with Beekeeper's key; not read.
fn beekeeper_read(path: &Path) -> Result<(Vec<Hit>, bool), String> {
    use rusqlite::types::Value as V;
    let copy = sqlite_copy(path, "Beekeeper Studio's settings")?;
    let conn = &copy.conn;
    let mut whole = copy.sound;
    // Folders came later (2022); an older file has no such table.
    let folders: std::collections::HashMap<i64, String> = conn
        .prepare("SELECT id, name FROM connection_folder")
        .and_then(|mut st| st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?.collect())
        .unwrap_or_default();
    let mut stmt = conn.prepare("SELECT * FROM saved_connection").map_err(|e| format!("couldn't read Beekeeper Studio's connections ({e})"))?;
    let names: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
    let mut rows = stmt.query([]).map_err(|e| format!("couldn't read Beekeeper Studio's connections ({e})"))?;
    let mut out = Vec::new();
    loop {
        let row = match rows.next() {
            Ok(Some(row)) => row,
            Ok(None) => break,
            Err(_) => {
                whole = false;
                break;
            }
        };
        let col = |name: &str| -> Option<String> {
            let i = names.iter().position(|n| n == name)?;
            match row.get::<_, V>(i).ok()? {
                V::Text(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
                V::Integer(n) => Some(n.to_string()),
                _ => None,
            }
        };
        let kind = col("connectionType").unwrap_or_default();
        let Some(engine) = engine_named(&kind) else { continue };
        let mut p = ConnectionProfile::new(engine);
        if kind.eq_ignore_ascii_case("mariadb") {
            p.server_flavor = Some(crate::Flavor::MariaDb);
        }
        p.host = col("host").unwrap_or_else(|| "localhost".into());
        if let Some(port) = col("port").and_then(|v| v.parse().ok()) {
            p.port = port;
        }
        if let Some(u) = col("username") {
            p.user = u;
        }
        if let Some(db) = col("defaultDatabase") {
            p.database = db;
        }
        if col("ssl").as_deref() == Some("1") {
            p.tls_mode = if col("sslRejectUnauthorized").as_deref() == Some("1") { TlsMode::VerifyFull } else { TlsMode::Require };
            p.ca_cert = col("sslCaFile").map(PathBuf::from);
            p.client_cert = col("sslCertFile").map(PathBuf::from);
            p.client_key = col("sslKeyFile").map(PathBuf::from);
        }
        // sshMode: "agent", "keyfile" or "userpass".
        let auth = |mode: Option<String>, key: Option<String>| match (mode.as_deref(), key) {
            (Some("userpass"), _) => SshAuth::Password,
            (Some("keyfile") | None, Some(k)) => SshAuth::KeyFile(PathBuf::from(k)),
            _ => SshAuth::Agent,
        };
        if col("sshEnabled").as_deref() == Some("1")
            && let Some(h) = col("sshHost")
        {
            let mut t = SshTunnel::new(h, col("sshUsername").unwrap_or_default());
            if let Some(port) = col("sshPort").and_then(|v| v.parse().ok()) {
                t.port = port;
            }
            t.auth = auth(col("sshMode"), col("sshKeyfile"));
            if let Some(b) = col("sshBastionHost") {
                t.jumps.push(crate::SshHop {
                    host: b,
                    port: col("sshBastionHostPort").and_then(|v| v.parse().ok()).unwrap_or(22),
                    port_given: None,
                    user: col("sshBastionUsername").unwrap_or_default(),
                    auth: auth(col("sshBastionMode"), col("sshBastionKeyfile")),
                    secret: String::new(),
                });
            }
            p.ssh = Some(t);
        }
        p.group = col("connectionFolderId").and_then(|id| id.parse::<i64>().ok()).and_then(|id| folders.get(&id).cloned()).map(|g| g.replace('/', "-"));
        p.name = col("name").unwrap_or_default();
        let detail = p.ssh.as_ref().map(|s| format!("SSH through {}", s.host)).or_else(|| p.group.clone());
        out.push(hit("gui_others", "Beekeeper Studio", detail, p));
    }
    Ok((out, whole))
}

/// DbVisualizer's `dbvis.xml`: `<Database>` entries under `<Databases>`
/// with `<Alias>`, a `<Url>` or (more often) `<UrlVariables>`, `<Userid>`,
/// and `<SshSettings>`. The same tag lists the connections again under
/// `<Objects>` (empty, by id), and `<Driver>` is both the driver's name and
/// the wrapper of the URL variables. Passwords are encrypted; not read.
pub(crate) fn dbvis_parse(text: &str) -> Vec<Hit> {
    let mut out = Vec::new();
    let section = xml_elements(text, "Databases").into_iter().next().map(|e| e.inner).unwrap_or(text);
    for db in xml_elements(section, "Database") {
        // `<Type>postgresql</Type>` names the database; `<Driver>` the driver
        // it was set up with, which can be a custom one.
        let engine = db.child("Type").and_then(|t| engine_named(&t)).or_else(|| db.child("Driver").and_then(|d| engine_named(d.lines().next().unwrap_or_default())));
        let mut p = match db.child("Url").and_then(|u| from_string(&u)) {
            Some(p) => p,
            None => {
                let Some(engine) = engine else { continue };
                let mut p = ConnectionProfile::new(engine);
                for v in xml_elements(db.inner, "UrlVariable") {
                    let val = v.text();
                    match v.attr("UrlVariableName").as_deref() {
                        Some("Server") if !val.is_empty() => p.host = val,
                        Some("Port") => p.port = val.parse().unwrap_or(p.port),
                        Some("Database") | Some("Service") | Some("SID") if !val.is_empty() => p.database = val,
                        _ => {}
                    }
                }
                if p.engine == Engine::Oracle && xml_elements(db.inner, "UrlVariable").iter().any(|v| v.attr("UrlVariableName").as_deref() == Some("SID")) {
                    p.engine_settings.oracle.connect_by = OracleConnectBy::Sid;
                }
                p
            }
        };
        if let Some(u) = db.child("Userid") {
            p.user = u;
        }
        if let Some(ssh) = xml_elements(db.inner, "SshSettings").first().filter(|s| s.child("SshEnabled").as_deref() == Some("true"))
            && let Some(host) = ssh.child("SshHost")
        {
            let mut t = SshTunnel::new(host, ssh.child("SshUserid").unwrap_or_default());
            if let Some(port) = ssh.child("SshPort").and_then(|v| v.parse().ok()) {
                t.port = port;
            }
            t.auth = match ssh.child("SshPrivateKeyFile") {
                Some(k) => SshAuth::KeyFile(PathBuf::from(k)),
                None => SshAuth::Password,
            };
            p.ssh = Some(t);
        }
        p.name = db.child("Alias").unwrap_or_default();
        let detail = p.ssh.as_ref().map(|s| format!("SSH through {}", s.host));
        out.push(hit("gui_others", "DbVisualizer", detail, p));
    }
    out
}

/// SQuirreL's `SQLAliases23.xml`: one bean per alias with `<url>`,
/// `<userName>` and, when the user saved it, `<password>` in plain text
/// (unless `encryptPassword` is on).
pub(crate) fn squirrel_parse(text: &str) -> Vec<Hit> {
    let mut out = Vec::new();
    for bean in xml_elements(text, "Bean").into_iter().filter(|b| b.attr("Class").is_some_and(|c| c.ends_with("SQLAlias"))) {
        let Some(mut p) = bean.child("url").and_then(|u| from_string(&u)) else { continue };
        if let Some(u) = bean.child("userName") {
            p.user = u;
        }
        // SQuirreL 4 can encrypt it (`encryptPassword`); then it is not the password.
        if bean.child("encryptPassword").as_deref() != Some("true")
            && let Some(pw) = bean.child("password")
        {
            p.password = pw;
        }
        p.name = bean.child("name").unwrap_or_default();
        out.push(hit("gui_others", "SQuirreL", None, p));
    }
    out
}

// ---------------------------------------------------------------------------
// VS Code (SQLTools) and Azure Data Studio
// ---------------------------------------------------------------------------

/// User settings of VS Code and its forks, and of Azure Data Studio.
pub(crate) fn vscode_files(home: &Path) -> Vec<(PathBuf, &'static str)> {
    let c = config_dir(home);
    vec![
        (c.join("Code/User/settings.json"), "VS Code"),
        (c.join("Code - Insiders/User/settings.json"), "VS Code Insiders"),
        (c.join("Code - OSS/User/settings.json"), "VS Code"),
        (c.join("VSCodium/User/settings.json"), "VSCodium"),
        (c.join("Cursor/User/settings.json"), "Cursor"),
        (c.join("Windsurf/User/settings.json"), "Windsurf"),
        (c.join("azuredatastudio/User/settings.json"), "Azure Data Studio"),
    ]
}

/// The user settings, then `.vscode/settings.json` in the project folders
/// (SQLTools connections are often kept with the project).
pub(crate) fn vscode(home: &Path, project_dirs: &[PathBuf]) -> Read {
    let mut files: Vec<(PathBuf, String)> = vscode_files(home).into_iter().filter(|(p, _)| p.is_file()).map(|(p, app)| (p, app.to_string())).collect();
    let user_settings = files.len();
    for dir in super::util::project_dirs(home, project_dirs) {
        let f = dir.join(".vscode/settings.json");
        if f.is_file() {
            files.push((f, format!(".vscode in {}", tilde(home, &dir))));
        }
    }
    if files.is_empty() {
        return Read::note("Not installed");
    }
    let mut hits = Vec::new();
    let mut errors = Vec::new();
    for (i, (path, app)) in files.into_iter().enumerate() {
        match read_text(&path) {
            Ok(Some(t)) => match vscode_parse(&t, &app) {
                Ok(h) => hits.extend(h),
                // A project's settings that don't parse matter only when
                // they keep connections.
                Err(e) if i < user_settings || ["sqltools.connections", "pgsql.connections", "datasource.connections"].iter().any(|k| t.contains(k)) => {
                    errors.push(format!("{}: {e}", tilde(home, &path)))
                }
                Err(_) => {}
            },
            Ok(None) => {}
            Err(e) => errors.push(e),
        }
    }
    let note = (!errors.is_empty()).then(|| errors.join("; ")).or_else(|| hits.is_empty().then(|| "None saved".into()));
    Read { hits, found: None, note }
}

/// A JSON value as text: strings as they are, numbers written out.
fn json_text(v: &Value, k: &str) -> Option<String> {
    let v = v.get(k)?;
    v.as_str().map(str::to_string).or_else(|| v.as_u64().map(|n| n.to_string())).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// The names of a settings file's connection groups by id, nested ones as
/// `parent/child`; the root group (Azure Data Studio's "ROOT", the
/// PostgreSQL extension's default "Servers") is no group.
fn vscode_groups(list: Option<&Value>) -> std::collections::HashMap<String, String> {
    let groups: Vec<&Value> = list.and_then(Value::as_array).into_iter().flatten().collect();
    let is_root = |g: &Value| json_text(g, "name").as_deref() == Some("ROOT") || g.get("isDefault").and_then(Value::as_bool) == Some(true);
    let mut out = std::collections::HashMap::new();
    for g in &groups {
        let Some(id) = json_text(g, "id") else { continue };
        let mut names = Vec::new();
        let mut cur = Some(*g);
        // Bounded: a loop of parents in a hand-edited file ends here.
        for _ in 0..16 {
            let Some(c) = cur.filter(|c| !is_root(c)) else { break };
            names.push(json_text(c, "name").unwrap_or_default().replace('/', "-"));
            let parent = json_text(c, "parentId");
            cur = parent.and_then(|p| groups.iter().copied().find(|x| json_text(x, "id").as_deref() == Some(p.as_str())));
        }
        names.reverse();
        let name = names.into_iter().filter(|n| !n.is_empty()).collect::<Vec<_>>().join("/");
        if !name.is_empty() {
            out.insert(id, name);
        }
    }
    out
}

/// libpq's `sslmode` as a TLS mode.
fn sslmode(mode: &str) -> Option<TlsMode> {
    Some(match mode.to_ascii_lowercase().as_str() {
        "disable" => TlsMode::Off,
        "allow" | "prefer" => TlsMode::Prefer,
        "require" => TlsMode::Require,
        "verify-ca" => TlsMode::VerifyCa,
        "verify-full" => TlsMode::VerifyFull,
        _ => return None,
    })
}

/// The connections in one `settings.json`:
///
/// - `sqltools.connections` (SQLTools): `driver`, `server`, `port`,
///   `database`, `username`, `password` or `askForPassword`, or a
///   `connectString`; `group`; SSH as `"ssh": "Enabled"` plus `sshOptions`.
/// - `pgsql.connections` (Microsoft's PostgreSQL extension): `server`,
///   `port` (as text, often left out), `database`, `user`, `sslmode`,
///   `profileName`, and a `groupId` into `pgsql.serverGroups`.
/// - `datasource.connections` (Azure Data Studio): `providerName` and an
///   `options` object (`host` or `server`, `dbname` or `database`, `user`,
///   `sslmode`), a `groupId` into `datasource.connectionGroups`.
pub(crate) fn vscode_parse(text: &str, app: &str) -> Result<Vec<Hit>, String> {
    let root: Value = serde_json::from_str(&strip_jsonc(text)).map_err(|e| format!("settings.json isn't valid JSON ({e})"))?;
    let mut out = Vec::new();
    for c in root.get("sqltools.connections").and_then(Value::as_array).into_iter().flatten() {
        let s = |k: &str| json_text(c, k);
        let Some(engine) = s("driver").and_then(|d| engine_named(&d)) else { continue };
        let mut p = match s("connectString").and_then(|u| from_string(&u)) {
            Some(p) => p,
            None => {
                let mut p = ConnectionProfile::new(engine);
                p.host = s("server").or_else(|| s("host")).unwrap_or_else(|| "localhost".into());
                if let Some(port) = s("port").and_then(|v| v.parse().ok()) {
                    p.port = port;
                }
                if let Some(db) = s("database") {
                    p.database = db;
                }
                p
            }
        };
        if let Some(u) = s("username").or_else(|| s("user")) {
            p.user = u;
        }
        if let Some(pw) = s("password").filter(|_| c.get("askForPassword").and_then(Value::as_bool) != Some(true)) {
            p.password = pw;
        }
        if s("ssh").as_deref() == Some("Enabled")
            && let Some(o) = c.get("sshOptions")
            && let Some(host) = json_text(o, "host")
        {
            let mut t = SshTunnel::new(host, json_text(o, "username").unwrap_or_default());
            if let Some(port) = json_text(o, "port").and_then(|v| v.parse().ok()) {
                t.port = port;
            }
            t.auth = match json_text(o, "privateKeyPath") {
                Some(k) => SshAuth::KeyFile(PathBuf::from(k)),
                None if json_text(o, "password").is_some() => SshAuth::Password,
                None => SshAuth::Agent,
            };
            p.ssh = Some(t);
        }
        p.group = s("group").map(|g| g.replace('/', "-"));
        p.name = s("name").unwrap_or_default();
        let detail = p.ssh.as_ref().map(|s| format!("SSH through {}", s.host)).or_else(|| p.group.clone());
        out.push(hit("vscode", format!("{app} (SQLTools)"), detail, p));
    }
    let pg_groups = vscode_groups(root.get("pgsql.serverGroups"));
    for c in root.get("pgsql.connections").and_then(Value::as_array).into_iter().flatten() {
        let s = |k: &str| json_text(c, k);
        // The extension's own template, `{{put-server-name-here}}`, is no server.
        let Some(server) = s("server").filter(|v| !v.contains("{{")) else { continue };
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.host = server;
        if let Some(port) = s("port").and_then(|v| v.parse().ok()) {
            p.port = port;
        }
        if let Some(db) = s("database") {
            p.database = db;
        }
        if let Some(u) = s("user") {
            p.user = u;
        }
        if let Some(mode) = s("sslmode").and_then(|m| sslmode(&m)) {
            p.tls_mode = mode;
        }
        p.group = s("groupId").and_then(|g| pg_groups.get(&g).cloned());
        p.name = s("profileName").unwrap_or_default();
        let detail = p.group.clone();
        out.push(hit("vscode", format!("{app} (PostgreSQL)"), detail, p));
    }
    let ads_groups = vscode_groups(root.get("datasource.connectionGroups"));
    for c in root.get("datasource.connections").and_then(Value::as_array).into_iter().flatten() {
        let provider = c.get("providerName").and_then(Value::as_str).unwrap_or_default();
        let Some(engine) = engine_named(provider) else { continue };
        let o = c.get("options").cloned().unwrap_or(Value::Null);
        let s = |k: &str| json_text(&o, k);
        let mut p = ConnectionProfile::new(engine);
        let Some(server) = s("server").or_else(|| s("host")) else { continue };
        p.host = server;
        if let Some(port) = s("port").and_then(|v| v.parse().ok()) {
            p.port = port;
        }
        if let Some(db) = s("database").or_else(|| s("dbname")) {
            p.database = db;
        }
        if let Some(u) = s("user") {
            p.user = u;
        }
        if let Some(mode) = s("sslmode").and_then(|m| sslmode(&m)) {
            p.tls_mode = mode;
        }
        p.group = json_text(c, "groupId").or_else(|| s("groupId")).and_then(|g| ads_groups.get(&g).cloned());
        p.name = s("connectionName").unwrap_or_default();
        let detail = p.group.clone();
        out.push(hit("vscode", app, detail, p));
    }
    Ok(out)
}
