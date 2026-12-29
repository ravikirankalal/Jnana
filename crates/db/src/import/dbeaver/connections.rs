//! DBeaver connections (`.dbeaver/data-sources*.json`) as Jnana profiles:
//! host or JDBC URL, sign-in, connection type as environment, read only and
//! confirm settings, session setup SQL, where the first tab opens, SSH
//! tunnel and TLS. What Jnana can't do (other engines, Kubernetes or SSM
//! tunnels, IAM or Kerberos sign-in) is named, never dropped silently.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::credentials::{Credentials, SignIn};
use crate::{ConnectionProfile, Engine, Environment, OracleConnectBy, SshAuth, SshHop, SshTunnel, TlsMode};

/// One DBeaver connection Jnana can use.
#[derive(Debug, Clone)]
pub struct Imported {
    /// The DBeaver project it came from ("General").
    pub project: String,
    /// DBeaver's id ("postgres-jdbc-18c4…"), which scripts refer to.
    pub dbeaver_id: String,
    /// DBeaver's folder path ("Shop", "prod/finance").
    pub folder: Option<String>,
    pub description: String,
    /// The profile to save; `password` holds DBeaver's saved password, if any.
    pub profile: ConnectionProfile,
    /// Where its first tab opens: DBeaver's default database and schema.
    pub open_in: Option<(String, Option<String>)>,
    /// What came along, for "Comes with": "SSH", "Setup SQL", "TNS alias".
    pub brings: Vec<&'static str>,
    /// What the user must do after the import, in plain words.
    pub needs_you: Vec<String>,
}

/// A DBeaver connection to an engine Jnana doesn't talk to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsupported {
    pub name: String,
    /// "SQLite", "SQL Server".
    pub kind: String,
    pub folder: Option<String>,
    /// Host or file, as DBeaver shows it.
    pub location: String,
}

/// Whether `path` is a `data-sources*.json` file.
pub fn is_data_sources(path: &Path) -> bool {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).is_some_and(|n| n.starts_with("data-sources") && n.ends_with(".json"))
}

/// Whether the `.dbeaver` folder `meta` holds any `data-sources*.json`.
pub fn has_data_sources(meta: &Path) -> bool {
    !data_source_files(meta).is_empty()
}

fn data_source_files(meta: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> =
        std::fs::read_dir(meta).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file() && is_data_sources(p)).collect();
    files.sort_by_key(|p| (p.file_name().is_none_or(|n| n != "data-sources.json"), p.clone()));
    files
}

/// Reads every `data-sources*.json` in `meta`, with the sign-ins in `creds`.
pub fn read_project(meta: &Path, creds: &Credentials) -> Result<(Vec<Imported>, Vec<Unsupported>), String> {
    let files = data_source_files(meta);
    if files.is_empty() {
        return Err("no data-sources.json".into());
    }
    let (mut ok, mut no) = (Vec::new(), Vec::new());
    for file in files {
        let text = std::fs::read_to_string(&file).map_err(|e| format!("couldn't read {} ({e})", file.display()))?;
        let (mut a, mut b) = parse(&text, creds)?;
        ok.append(&mut a);
        no.append(&mut b);
    }
    Ok((ok, no))
}

/// Parses one `data-sources.json`.
pub fn parse(text: &str, creds: &Credentials) -> Result<(Vec<Imported>, Vec<Unsupported>), String> {
    let root: Value = serde_json::from_str(text).map_err(|e| format!("data-sources.json isn't valid JSON ({e})"))?;
    let types = root.get("connection-types").cloned().unwrap_or(Value::Null);
    let (mut ok, mut no) = (Vec::new(), Vec::new());
    let Some(conns) = root.get("connections").and_then(Value::as_object) else { return Ok((ok, no)) };
    for (id, c) in conns {
        let cfg = c.get("configuration").cloned().unwrap_or(Value::Null);
        let name = str_at(c, "name").unwrap_or_default();
        let folder = str_at(c, "folder").filter(|f| !f.is_empty());
        let provider = str_at(c, "provider").unwrap_or_default().to_lowercase();
        let driver = str_at(c, "driver").unwrap_or_default().to_lowercase();
        let Some(engine) = engine_of(&provider, &driver) else {
            let location = str_at(&cfg, "url").or_else(|| str_at(&cfg, "database")).or_else(|| str_at(&cfg, "host")).unwrap_or_default();
            no.push(Unsupported { name, kind: kind_name(&provider, &driver), folder, location });
            continue;
        };
        let mut imported = convert(id, c, &cfg, engine, name, folder, &types, creds);
        // DBeaver's MariaDB driver says which server it is; its MySQL driver
        // says nothing (it connects to MariaDB too).
        if engine == Engine::MySql && (driver.contains("mariadb") || provider.contains("mariadb")) {
            imported.profile.server_flavor = Some(crate::Flavor::MariaDb);
        }
        ok.push(imported);
    }
    ok.sort_by(|a, b| (&a.folder, &a.profile.name).cmp(&(&b.folder, &b.profile.name)));
    no.sort_by(|a, b| a.name.cmp(&b.name));
    Ok((ok, no))
}

#[allow(clippy::too_many_arguments)]
fn convert(id: &str, c: &Value, cfg: &Value, engine: Engine, name: String, folder: Option<String>, types: &Value, creds: &Credentials) -> Imported {
    let mut p = ConnectionProfile::new(engine);
    let mut brings = Vec::new();
    let mut needs_you = Vec::new();

    // Where: host fields, or the JDBC URL when DBeaver was given one.
    let url = str_at(cfg, "url").filter(|u| !u.is_empty());
    let host = str_at(cfg, "host").filter(|h| !h.is_empty());
    let by_url = str_at(cfg, "configurationType").is_some_and(|t| t.eq_ignore_ascii_case("URL")) || host.is_none();
    if let (true, Some(url)) = (by_url, url.as_deref()) {
        match crate::parse::connection_string(url) {
            Ok(parsed) if parsed.engine == engine => {
                p.host = parsed.host;
                p.port = parsed.port;
                p.database = parsed.database;
                p.tls_mode = parsed.tls_mode;
                p.engine_settings.oracle.connect_by = parsed.oracle_connect_by;
                if !parsed.user.is_empty() {
                    p.user = parsed.user;
                }
            }
            _ => needs_you.push(format!("Check the host: Jnana couldn't read DBeaver's URL {url}.")),
        }
    } else {
        if let Some(port) = cfg.get("port").and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))) {
            p.port = u16::try_from(port).unwrap_or(p.port);
        }
        if let Some(h) = host {
            // DBeaver keeps a port typed into its Host box ("10.0.0.5:1521");
            // its Oracle driver reads the first host:port of the URL it builds,
            // so that port wins over the Port box.
            match crate::connect::split_port_from_host(&h) {
                Some((name, port)) => {
                    p.host = name;
                    p.port = port;
                }
                None => p.host = h,
            }
        }
        if let Some(db) = str_at(cfg, "database").filter(|d| !d.is_empty()) {
            p.database = db;
        }
    }
    if engine == Engine::Oracle {
        oracle_target(c, cfg, &mut p, &mut brings);
    }

    // Sign-in: the saved one, else what the file itself carries.
    let auth = cfg.get("auth-properties");
    let saved = creds.connection.get(id).cloned().unwrap_or_default();
    let user = [Some(saved.user.clone()), str_at(cfg, "user"), auth.and_then(|a| str_at(a, "userName"))]
        .into_iter()
        .flatten()
        .find(|u| !u.is_empty());
    if let Some(u) = user {
        p.user = u;
    }
    p.password = [Some(saved.password), auth.and_then(|a| str_at(a, "userPassword")), str_at(cfg, "password")]
        .into_iter()
        .flatten()
        .find(|s| !s.is_empty())
        .unwrap_or_default();
    if let Some(model) = str_at(cfg, "auth-model").filter(|m| !m.is_empty()) {
        match model.as_str() {
            "native" | "oracle_native" | "mysql_native" | "postgres_native" => {}
            "postgres_pgpass" => needs_you.push("DBeaver read the password from .pgpass; Jnana asks for it the first time you connect.".into()),
            other => needs_you.push(format!(
                "DBeaver signs in with {}, which Jnana doesn't do yet. Set a password in Edit connection.",
                auth_name(other)
            )),
        }
    }

    // Connection type: environment and confirm settings.
    let type_id = str_at(cfg, "type").unwrap_or_else(|| "dev".into());
    let ty = types.get(&type_id);
    p.environment = environment_of(&type_id, ty.and_then(|t| str_at(t, "name")).as_deref());
    let type_confirms = ty.is_some_and(|t| bool_at(t, "confirm-execute") == Some(true) || bool_at(t, "auto-commit") == Some(false));
    let boot = cfg.get("bootstrap");
    let manual_commit = boot.and_then(|b| bool_at(b, "autocommit")) == Some(false);
    p.confirm_commits = type_confirms || manual_commit || p.environment == Some(Environment::Production);
    p.read_only = bool_at(c, "read-only").unwrap_or(false);

    // Session setup and where the first tab opens.
    if let Some(queries) = boot.and_then(|b| b.get("query")).and_then(Value::as_array) {
        let sql: Vec<String> = queries
            .iter()
            .filter_map(Value::as_str)
            .map(|q| q.trim().trim_end_matches(';').to_string())
            .filter(|q| !q.is_empty())
            .map(|q| format!("{q};"))
            .collect();
        if !sql.is_empty() {
            p.session_sql = sql.join("\n");
            brings.push("Setup SQL");
        }
    }
    let catalog = boot.and_then(|b| str_at(b, "defaultCatalog")).filter(|s| !s.is_empty());
    let schema = boot.and_then(|b| str_at(b, "defaultSchema")).filter(|s| !s.is_empty());
    let open_in = match (catalog, schema) {
        (Some(c), s) => Some((c, s)),
        (None, Some(s)) => Some((p.database.clone(), Some(s))),
        _ => None,
    };
    // Phase 11f: the folder becomes the group, and where DBeaver opens
    // becomes the database and Opens in.
    p.group = folder.clone();
    if let Some((catalog, schema)) = &open_in {
        match engine {
            Engine::Postgres => {
                if !catalog.is_empty() {
                    p.database = catalog.clone();
                }
                p.opens_in = schema.clone();
            }
            // A MySQL database is its schema.
            Engine::MySql => {
                if let Some(db) = Some(catalog).filter(|c| !c.is_empty()).or(schema.as_ref()) {
                    p.database = db.clone();
                }
            }
            Engine::Oracle => p.opens_in = schema.clone(),
        }
    }

    // Driver properties that matter.
    if let Some(mode) = cfg.get("properties").and_then(|pr| str_at(pr, "sslmode")) {
        if let Some(t) = tls_of(&mode) {
            p.tls_mode = t;
        }
    }
    handlers(id, cfg, creds, &mut p, &mut brings, &mut needs_you);

    p.name = if name.trim().is_empty() { p.host.clone() } else { name.trim().to_string() };
    // No saved password: Jnana asks on connect rather than trying none.
    if p.password.is_empty() {
        p.password_source = crate::PasswordSource::AskEachTime;
    }
    Imported {
        project: String::new(),
        dbeaver_id: id.to_string(),
        folder,
        description: str_at(c, "description").unwrap_or_default(),
        profile: p,
        open_in,
        brings,
        needs_you,
    }
}

fn handlers(id: &str, cfg: &Value, creds: &Credentials, p: &mut ConnectionProfile, brings: &mut Vec<&'static str>, needs_you: &mut Vec<String>) {
    let Some(hs) = cfg.get("handlers").and_then(Value::as_object) else { return };
    for (hid, h) in hs {
        if bool_at(h, "enabled") != Some(true) {
            continue;
        }
        let props = h.get("properties").cloned().unwrap_or(Value::Null);
        let kind = str_at(h, "type").unwrap_or_default().to_uppercase();
        if hid == "ssh_tunnel" {
            let saved = creds.ssh.get(id).cloned().unwrap_or_default();
            p.ssh = Some(ssh_of(&props, &saved));
            brings.push("SSH");
        } else if hid.ends_with("_ssl") || hid == "ssl" || props.get("ssl.sslMode").is_some() {
            tls_handler(&props, p);
        } else if kind == "TUNNEL" || kind == "PROXY" {
            let what = match hid.as_str() {
                "k8s_proxy" => "Kubernetes port forwarding",
                "aws_ssm" => "AWS Systems Manager",
                "dynamic_proxy" | "socks_proxy" => "a SOCKS proxy",
                _ => "a network handler",
            };
            needs_you.push(format!("DBeaver reaches the server through {what}, which Jnana doesn't do yet."));
        }
    }
}

fn ssh_of(props: &Value, saved: &SignIn) -> SshTunnel {
    let host = str_at(props, "host").unwrap_or_default();
    let user = [Some(saved.user.clone()), str_at(props, "user"), str_at(props, "userName")].into_iter().flatten().find(|u| !u.is_empty()).unwrap_or_default();
    let mut t = SshTunnel::new(host, user);
    if let Some(port) = num_at(props, "port") {
        t.port = port;
    }
    let (auth, secret) = ssh_auth(str_at(props, "authType").as_deref(), str_at(props, "keyPath"), &saved.password);
    t.auth = auth;
    t.secret = secret;
    let count = num_at(props, "jumpServer.count").unwrap_or(0);
    for n in 0..count.min(8) {
        let key = |k: &str| format!("jumpServer{n}.{k}");
        if str_at(props, &key("enabled")).as_deref() == Some("false") || bool_at(props, &key("enabled")) == Some(false) {
            continue;
        }
        let Some(host) = str_at(props, &key("host")).filter(|h| !h.is_empty()) else { continue };
        let user = str_at(props, &key("user")).or_else(|| str_at(props, &key("name"))).unwrap_or_default();
        let (auth, secret) = ssh_auth(str_at(props, &key("authType")).as_deref(), str_at(props, &key("keyPath")), "");
        t.jumps.push(SshHop { host, port: num_at(props, &key("port")).unwrap_or(22), port_given: None, user, auth, secret });
    }
    t
}

fn ssh_auth(kind: Option<&str>, key_path: Option<String>, password: &str) -> (SshAuth, String) {
    match kind.map(str::to_uppercase).as_deref() {
        Some("PASSWORD") => (SshAuth::Password, password.to_string()),
        Some("PUBLIC_KEY") => match key_path.filter(|k| !k.is_empty()) {
            Some(k) => (SshAuth::KeyFile(expand_home(&k)), password.to_string()),
            None => (SshAuth::Agent, String::new()),
        },
        _ => (SshAuth::Agent, String::new()),
    }
}

fn tls_handler(props: &Value, p: &mut ConnectionProfile) {
    let mode = str_at(props, "ssl.sslMode").or_else(|| str_at(props, "sslMode"));
    if let Some(t) = mode.as_deref().and_then(tls_of) {
        p.tls_mode = t;
    } else if bool_at(props, "ssl.verify.server") == Some(true) {
        p.tls_mode = TlsMode::VerifyFull;
    } else if bool_at(props, "ssl.require") == Some(true) {
        p.tls_mode = TlsMode::Require;
    } else if p.tls_mode == TlsMode::Off {
        p.tls_mode = TlsMode::Require;
    }
    let path = |k: &str| str_at(props, k).filter(|s| !s.is_empty()).map(|s| expand_home(&s));
    p.ca_cert = path("ssl.ca.cert").or(p.ca_cert.take());
    p.client_cert = path("ssl.client.cert").or(p.client_cert.take());
    p.client_key = path("ssl.client.key").or(p.client_key.take());
}

/// Oracle: SID or service name, or a TNS alias, from DBeaver's provider properties.
fn oracle_target(c: &Value, cfg: &Value, p: &mut ConnectionProfile, brings: &mut Vec<&'static str>) {
    let props = cfg.get("provider-properties").or_else(|| c.get("provider-properties"));
    let Some(props) = props.and_then(Value::as_object) else { return };
    for (k, v) in props {
        let (k, v) = (k.to_lowercase(), v.as_str().unwrap_or_default().trim().to_string());
        if k.contains("sid-service") && v.eq_ignore_ascii_case("SID") {
            p.engine_settings.oracle.connect_by = OracleConnectBy::Sid;
        }
        if k.contains("tns") && k.contains("name") && !v.is_empty() {
            p.engine_settings.oracle.connect_by = OracleConnectBy::Tns(v.clone());
            brings.push("TNS alias");
        }
    }
}

fn engine_of(provider: &str, driver: &str) -> Option<Engine> {
    let any = |s: &str| provider.contains(s) || driver.contains(s);
    if any("postgres") {
        Some(Engine::Postgres)
    } else if any("mysql") || any("mariadb") {
        Some(Engine::MySql)
    } else if any("oracle") {
        Some(Engine::Oracle)
    } else {
        None
    }
}

fn kind_name(provider: &str, driver: &str) -> String {
    let any = |s: &str| provider.contains(s) || driver.contains(s);
    let known = [
        ("sqlite", "SQLite"),
        ("mssql", "SQL Server"),
        ("sqlserver", "SQL Server"),
        ("db2", "Db2"),
        ("clickhouse", "ClickHouse"),
        ("snowflake", "Snowflake"),
        ("redshift", "Redshift"),
        ("h2", "H2"),
        ("duckdb", "DuckDB"),
        ("mongo", "MongoDB"),
        ("cassandra", "Cassandra"),
        ("bigquery", "BigQuery"),
    ];
    known.iter().find(|(k, _)| any(k)).map(|(_, n)| n.to_string()).unwrap_or_else(|| {
        let p = if provider.is_empty() { driver } else { provider };
        let mut s = p.to_string();
        if let Some(f) = s.get_mut(0..1) {
            f.make_ascii_uppercase();
        }
        s
    })
}

fn auth_name(model: &str) -> String {
    let m = model.to_lowercase();
    if m.contains("iam") || m.contains("aws") {
        "AWS IAM".into()
    } else if m.contains("krb") || m.contains("kerberos") {
        "Kerberos".into()
    } else if m.contains("entra") || m.contains("azure") {
        "Microsoft Entra ID".into()
    } else if m.contains("gcp") || m.contains("google") {
        "Google Cloud IAM".into()
    } else if m.contains("ldap") {
        "LDAP".into()
    } else {
        format!("“{model}”")
    }
}

/// DBeaver's built-in types are dev, test and prod; a custom type is matched by its name.
fn environment_of(type_id: &str, type_name: Option<&str>) -> Option<Environment> {
    let words = format!("{type_id} {}", type_name.unwrap_or_default()).to_lowercase();
    let has = |w: &str| words.split(|c: char| !c.is_alphanumeric()).any(|x| x.starts_with(w));
    if has("prod") || has("live") {
        Some(Environment::Production)
    } else if has("stag") || has("test") || has("qa") || has("uat") || has("preprod") {
        Some(Environment::Staging)
    } else if has("dev") {
        Some(Environment::Development)
    } else if has("local") {
        Some(Environment::Local)
    } else {
        None
    }
}

fn tls_of(mode: &str) -> Option<TlsMode> {
    Some(match mode.to_lowercase().replace('_', "-").as_str() {
        "disable" | "disabled" => TlsMode::Off,
        "allow" | "prefer" | "preferred" => TlsMode::Prefer,
        "require" | "required" => TlsMode::Require,
        "verify-ca" => TlsMode::VerifyCa,
        "verify-full" | "verify-identity" => TlsMode::VerifyFull,
        _ => return None,
    })
}

fn expand_home(path: &str) -> PathBuf {
    match (path.strip_prefix("~/"), dirs::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(path),
    }
}

fn str_at(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(|x| match x {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    })
}

fn bool_at(v: &Value, key: &str) -> Option<bool> {
    v.get(key).and_then(|x| x.as_bool().or_else(|| x.as_str().and_then(|s| s.parse().ok())))
}

fn num_at(v: &Value, key: &str) -> Option<u16> {
    v.get(key).and_then(|x| x.as_u64().or_else(|| x.as_str().and_then(|s| s.trim().parse().ok()))).and_then(|n| u16::try_from(n).ok())
}

#[cfg(test)]
pub(super) fn environment_for_tests(type_id: &str, name: Option<&str>) -> Option<Environment> {
    environment_of(type_id, name)
}
