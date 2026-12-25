//! The public scan over one made-up home folder put together from the
//! fixtures under `tests/fixtures/clients/` (files the tools wrote, official
//! templates and published layouts; see the README there).
//!
//! Not here: each reader's own layouts (`src/found/fixtures.rs`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use jnana_db::found::{Candidate, ScanEvent, ScanOptions, scan};
use jnana_db::{OracleConnectAs, OracleConnectBy, SshAuth, TlsMode};

/// A fresh folder under the temp dir standing in for the home folder,
/// removed on drop.
struct Home(PathBuf);

impl Home {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!("jnana-home-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&p).unwrap();
        Home(p)
    }

    fn write(&self, rel: &str, bytes: &[u8]) {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }

    /// Puts the fixture (a file or a folder) at `rel`.
    fn put(&self, fixture: &str, rel: &str) {
        fn walk(from: &Path, to: &Path) {
            if from.is_dir() {
                std::fs::create_dir_all(to).unwrap();
                for e in std::fs::read_dir(from).unwrap().flatten() {
                    walk(&e.path(), &to.join(e.file_name()));
                }
            } else {
                std::fs::create_dir_all(to.parent().unwrap()).unwrap();
                std::fs::copy(from, to).unwrap_or_else(|e| panic!("{}: {e}", from.display()));
            }
        }
        walk(&fixtures().join(fixture), &self.0.join(rel));
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/clients")
}

/// Binary files are kept as base64 text.
fn base64(fixture: &str) -> Vec<u8> {
    let text = std::fs::read_to_string(fixtures().join(fixture)).unwrap();
    let (mut out, mut bits, mut n) = (Vec::new(), 0u32, 0);
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        bits = (bits << 6) | u32::from(v);
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
        }
    }
    out
}

/// Where each tool keeps its files, on the platform the test runs on.
struct Folders {
    config: &'static str,
    dbeaver: &'static str,
    pgpass: &'static str,
    pgcli: &'static str,
    pgadmin: &'static str,
    workbench: &'static str,
    sqldeveloper: &'static str,
}

fn folders() -> Folders {
    if cfg!(target_os = "macos") {
        Folders {
            config: "Library/Application Support",
            dbeaver: "Library/DBeaverData",
            pgpass: ".pgpass",
            pgcli: ".config/pgcli/config",
            pgadmin: ".pgadmin/pgadmin4.db",
            workbench: "Library/Application Support/MySQL/Workbench",
            sqldeveloper: ".sqldeveloper",
        }
    } else if cfg!(windows) {
        Folders {
            config: "AppData/Roaming",
            dbeaver: "AppData/Roaming/DBeaverData",
            pgpass: "AppData/Roaming/postgresql/pgpass.conf",
            pgcli: "AppData/Local/dbcli/pgcli/config",
            pgadmin: "AppData/Roaming/pgAdmin/pgadmin4.db",
            workbench: "AppData/Roaming/MySQL/Workbench",
            sqldeveloper: "AppData/Roaming/SQL Developer",
        }
    } else {
        Folders {
            config: ".config",
            dbeaver: ".local/share/DBeaverData",
            pgpass: ".pgpass",
            pgcli: ".config/pgcli/config",
            pgadmin: ".pgadmin/pgadmin4.db",
            workbench: ".mysql/workbench",
            sqldeveloper: ".sqldeveloper",
        }
    }
}

fn home() -> Home {
    let f = folders();
    let h = Home::new();

    // SQL clients.
    let dbeaver = format!("{}/workspace6/General/.dbeaver", f.dbeaver);
    h.put("dbeaver/desktop-26/data-sources.json", &format!("{dbeaver}/data-sources.json"));
    h.write(&format!("{dbeaver}/credentials-config.json"), &base64("dbeaver/desktop-26/credentials-config.json.b64"));
    h.put("datagrip/options-ssh/options", &format!("{}/JetBrains/DataGrip2025.3/options", f.config));
    h.put("datagrip/idea-2025-mariadb/.idea", "code/game/.idea");
    let db = h.0.join(f.pgadmin);
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    let sql = std::fs::read_to_string(fixtures().join("pgadmin/pgadmin4-v9.sql")).unwrap();
    rusqlite::Connection::open(&db).unwrap().execute_batch(&sql).unwrap();
    h.put("mysql-workbench/macos-8.0/connections.xml", &format!("{}/connections.xml", f.workbench));
    h.put("sql-developer/connections-24.3.json", &format!("{}/system24.3.1.347.1826/o.jdeveloper.db.connection/connections.json", f.sqldeveloper));
    h.put("vscode/project/.vscode", "code/booker/.vscode");

    // Command-line clients.
    h.put("libpq/pgpass-hosts", f.pgpass);
    h.put("libpq/pg_service.conf", ".pg_service.conf");
    h.put("pgcli/config-first-start", f.pgcli);
    h.put("mycli/myclirc-first-start", ".myclirc");
    h.write(".mylogin.cnf", &base64("mysql/mylogin.cnf.b64"));
    h.put("oracle/sqlcl-26", ".dbtools/connections");
    h.put("oracle/tns/ifile", "oracle/network/admin");
    h.put("usql/config.yaml", &format!("{}/usql/config.yaml", f.config));
    h.put("usql/usqlpass", ".usqlpass");

    // The user's own files.
    h.put("shell-history/bash_history", ".bash_history");
    h.put("shell-history/zsh_history", ".zsh_history");
    h.put("shell-history/fish_history", ".local/share/fish/fish_history");
    h.put("project-files/laravel.env", "code/shop/.env");
    h.put("project-files/laravel.env.example", "code/shop/.env.example");
    h.put("project-files/laravel.env.example", "code/fresh/.env");
    h.put("project-files/sail.env", "code/sail/.env");
    h.put("project-files/sail-compose.yaml", "code/sail/compose.yaml");
    h.put("project-files/petclinic-compose.yml", "code/petclinic/docker-compose.yml");
    h.put("project-files/awesome-compose.yaml", "code/awesome/compose.yaml");
    h.put("project-files/rails-database.yml", "code/rails/config/database.yml");
    h.put("project-files/prisma.env", "code/prisma/.env");
    h.put("ssh", ".ssh");
    h
}

type Notes = BTreeMap<&'static str, String>;

/// Every connection the scan of `home` ends with, by key, and each place's
/// note, without what this computer itself adds (open ports, environment).
/// Docker and Podman are only the clients in `clients`.
fn scanned_with(home: &Home, clients: Vec<PathBuf>) -> (BTreeMap<String, Candidate>, Notes) {
    let mut opts = ScanOptions::new(home.0.clone());
    opts.container_clients = Some(clients);
    let mut rx = scan(opts);
    let (mut found, mut notes) = (BTreeMap::new(), Notes::new());
    loop {
        match rx.blocking_recv().expect("the scan ends with Finished") {
            ScanEvent::Found(c) => {
                found.insert(c.key.clone(), c);
            }
            ScanEvent::PlaceDone { place, note: Some(note), .. } => {
                notes.insert(place, note);
            }
            ScanEvent::Finished => break,
            _ => {}
        }
    }
    for c in found.values_mut() {
        c.sources.retain(|s| !matches!(s.place, "ports" | "env"));
    }
    found.retain(|_, c| !c.sources.is_empty());
    (found, notes)
}

#[test]
fn one_home_gives_each_database_once_with_where_it_was_found() {
    let home = home();
    let (found, notes) = scanned_with(&home, Vec::new());
    assert_eq!(notes.get("docker").map(String::as_str), Some("Not installed"));

    // Key (engine://user@host:port/database) and the places that know it.
    let expected: &[(&str, &[&str])] = &[
        ("mysql://app@localhost:3307/crm", &["dbeaver"]),
        ("mysql://blog@maria.example.com:3306/blog", &["dbeaver"]),
        ("oracle://sales@ora.example.com:1521/sales", &["dbeaver"]),
        ("postgres://shop_ro@db.example.com:5433/shop", &["dbeaver", "shell_history"]),
        ("mysql://root@game.example.net~ssh:42069/levels", &["jetbrains"]),
        ("postgres://orders_ro@orders-db.example.com:5433/orders", &["pgadmin"]),
        ("postgres://postgres@localhost:5432/postgres", &["pgadmin", "usql"]),
        ("mysql://root@localhost:3306/", &["mysql", "usql", "workbench"]),
        ("mysql://scoresuser@scores-copy.cluster-example.us-east-1.rds.amazonaws.com:3306/scores", &["workbench"]),
        ("mysql://reader@reports.cluster-ro-example.us-east-1.rds.amazonaws.com:3306/", &["workbench"]),
        ("oracle://system@localhost:1521/orcl", &["sqldeveloper"]),
        ("postgres://postgres@localhost:50000/AutoServiceDb", &["vscode"]),
        ("mysql://booker@localhost:3306/Booker", &["vscode"]),
        ("postgres://booker@db-booker.example.cloud:26257/booker", &["vscode"]),
        ("postgres://app@10.0.0.5:5432/app", &["vscode"]),
        ("postgres://postgres@db:5432/postgres", &["pg"]),
        ("postgres://reader@reports.example.com:6432/reports", &["pg"]),
        ("postgres://jnana@localhost:5432/shop", &["pg"]),
        ("postgres://dbuser_dba@localhost:5432/meta", &["pg"]),
        ("postgres://dbuser_dba@pg-test.example.internal:5433/test", &["pg"]),
        ("postgres://app@10.0.0.11:5432/app", &["pg"]),
        ("postgres://billing_ro@billing-db.example.com:5432/billing", &["pg"]),
        ("mysql://inv@inventory-db.example.com:3306/inventory", &["mysql"]),
        ("mysql://app@db-staging.example.com:3307/", &["mysql"]),
        ("mysql://reader@reports.example.com:3306/", &["mysql"]),
        ("mysql://local@localhost:3306/", &["mysql"]),
        ("oracle://ops@ora-rac.example.com:1525/racdb", &["oracle"]),
        ("oracle://sys@ora-old.example.com:1522/orcl", &["oracle"]),
        ("oracle://hr@ora-hr.example.com:1521/hrpdb", &["oracle"]),
        ("oracle://sales@localhost:1521/tns:sales.example.com", &["oracle"]),
        ("oracle://@ora-fin.example.com:1521/finpdb", &["oracle"]),
        ("oracle://@ora-dw.example.com:1521/dw", &["oracle"]),
        ("oracle://system@localhost:1521/free", &["usql"]),
        ("oracle://system@ora-prod.example.com:1521/free", &["usql"]),
        ("oracle://system@localhost:1522/db1", &["usql"]),
        ("postgres://app@db.example.com:5432/postgres", &["usql"]),
        ("postgres://me@localhost:5434/shop_dev", &["shell_history"]),
        ("mysql://crm@crm-db.example.com:3307/crm", &["shell_history"]),
        ("mysql://reader@reports.example.com:3306/reports", &["shell_history"]),
        ("oracle://hr@ora-hr.example.com:1521/hr", &["shell_history"]),
        ("oracle://scott@localhost:1521/tns:orcl", &["shell_history"]),
        ("postgres://multi@multi.example.com:5432/lines", &["shell_history"]),
        ("mysql://root@localhost:3310/laravel", &["projects"]),
        // Sail's `.env` names the compose service; with its compose file it
        // is one connection, at the published port.
        ("postgres://sail@localhost:5436/laravel", &["projects"]),
        ("mysql://petclinic@localhost:3306/petclinic", &["projects"]),
        ("postgres://petclinic@localhost:5432/petclinic", &["projects"]),
        ("postgres://postgres@localhost:5432/shop_development", &["projects"]),
        ("postgres://postgres@localhost:5432/shop_test", &["projects"]),
        ("postgres://shop@localhost:5432/shop_production", &["projects"]),
        ("postgres://postgres@db.internal.example.com:5432/postgres", &["ssh"]),
        ("mysql://root@bastion.example.com~ssh:3306/", &["ssh"]),
        ("postgres://postgres@warehouse.internal.example.com:5433/postgres", &["ssh"]),
    ];
    let got: BTreeMap<String, Vec<&str>> = found
        .iter()
        .map(|(k, c)| (k.clone(), c.sources.iter().map(|s| s.place).collect::<BTreeSet<_>>().into_iter().collect()))
        .collect();
    let mut missing = Vec::new();
    for (key, places) in expected {
        match got.get(*key) {
            Some(p) if p.as_slice() == *places => {}
            other => missing.push(format!("{key}: expected {places:?}, got {other:?}")),
        }
    }
    assert!(missing.is_empty(), "{}", missing.join("\n"));
    // Nothing else: no placeholder, commented line, `.env.example`, SQLite or
    // unpublished compose service. (A `TNS_ADMIN` or `ORACLE_HOME` of this
    // computer may add its own aliases.)
    if std::env::var_os("TNS_ADMIN").is_none() && std::env::var_os("ORACLE_HOME").is_none() {
        let extra: Vec<&String> = got.keys().filter(|k| !expected.iter().any(|(e, _)| e == k)).collect();
        assert!(extra.is_empty(), "{extra:?}");
    }

    let c = |key: &str| &found[key];
    let p = |key: &str| &found[key].profile;

    // DBeaver: user and password from its encrypted credentials file.
    let shop = c("postgres://shop_ro@db.example.com:5433/shop");
    assert_eq!(shop.profile.password, "fixture-pw");
    assert_eq!(shop.history, 6, "twice in each of three shells");
    // pgAdmin: group, TLS and tunnel.
    let orders = p("postgres://orders_ro@orders-db.example.com:5433/orders");
    assert_eq!((orders.name.as_str(), orders.group.as_deref(), orders.tls_mode), ("orders (eu)", Some("Clients-EU"), TlsMode::VerifyFull));
    let t = orders.ssh.as_ref().unwrap();
    assert_eq!((t.host.as_str(), t.port, t.user.as_str()), ("bastion.example.com", 2222, "ops"));
    assert_eq!(t.auth, SshAuth::KeyFile("/home/someone/.ssh/id_ed25519".into()));
    // DataGrip: the IDE's SSH configuration.
    let game = p("mysql://root@game.example.net~ssh:42069/levels");
    assert_eq!((game.name.as_str(), game.ssh.as_ref().unwrap().port), ("game-db", 2022));
    // mysql_config_editor's file, quoted password with a space and a `#`.
    assert_eq!(p("mysql://app@db-staging.example.com:3307/").password, "fixture#pw with space");
    assert_eq!(p("mysql://app@db-staging.example.com:3307/").name, "staging");
    assert_eq!(p("mysql://inv@inventory-db.example.com:3306/inventory").name, "inventory");
    assert_eq!(p("postgres://billing_ro@billing-db.example.com:5432/billing").name, "billing");
    assert_eq!(p("postgres://reader@reports.example.com:6432/reports").password, r"pa:ss\word");
    // SQLcl's store: basic connections have no connection string.
    let old = p("oracle://sys@ora-old.example.com:1522/orcl");
    assert_eq!((old.name.as_str(), &old.engine_settings.oracle.connect_by), ("old sid", &OracleConnectBy::Sid));
    assert_eq!(old.engine_settings.oracle.connect_as, OracleConnectAs::Sysdba);
    assert_eq!(p("oracle://hr@ora-hr.example.com:1521/hrpdb").name, "HR dev");
    // Included tnsnames file.
    assert!(matches!(&p("oracle://@ora-dw.example.com:1521/dw").engine_settings.oracle.connect_by, OracleConnectBy::Tns(a) if a.starts_with("WAREHOUSE")));
    // Projects.
    assert_eq!(p("postgres://sail@localhost:5436/laravel").password, "password");
    let mut sail: Vec<(&str, &str)> = c("postgres://sail@localhost:5436/laravel").sources.iter().map(|s| (s.label.as_str(), s.detail.as_deref().unwrap_or_default())).collect();
    sail.sort();
    assert_eq!(sail, [(".env in ~/code/sail", "line 6, service pgsql"), ("compose.yaml in ~/code/sail", "service pgsql")]);
    assert_eq!(p("mysql://root@localhost:3310/laravel").password, "fixture-pw");
    assert_eq!(c("postgres://shop@localhost:5432/shop_production").sources[0].detail.as_deref(), Some("production"));
    assert!(p("postgres://shop@localhost:5432/shop_production").password.is_empty(), "ERB is not evaluated");
    // SSH forwards, the included file's too.
    let pg = p("postgres://postgres@db.internal.example.com:5432/postgres").ssh.as_ref().unwrap().clone();
    assert_eq!((pg.host.as_str(), pg.port, pg.user.as_str()), ("bastion.example.com", 2222, "deploy"));
    assert_eq!(pg.auth, SshAuth::KeyFile(home.0.join(".ssh/prod_ed25519")));
    assert_eq!((pg.jumps[0].host.as_str(), pg.jumps[0].user.as_str()), ("jump.example.com", "ops"));
    assert_eq!(p("postgres://postgres@warehouse.internal.example.com:5433/postgres").ssh.as_ref().unwrap().host, "analytics-gw.example.com");
    // A password typed on a command line is never kept.
    for key in ["postgres://me@localhost:5434/shop_dev", "mysql://crm@crm-db.example.com:3307/crm", "oracle://hr@ora-hr.example.com:1521/hr"] {
        assert!(p(key).password.is_empty(), "{key}");
    }
}

#[test]
fn projects_are_found_where_people_and_ides_keep_them_and_never_behind_a_prompt() {
    let home = Home::new();
    let env = |name: &str| format!("DATABASE_URL=postgres://app@localhost:5432/{name}\n");
    for (dir, name) in [
        ("Developer/a", "developer"),
        ("go/src/example.com/b", "go"),
        ("IdeaProjects/c", "idea"),
        ("source/repos/d", "vs"),
        ("Herd/e", "herd"),
        // On a disk that ignores case this is `~/Projects` too: read once.
        ("projects/f", "once"),
        ("Documents/g", "documents"),
        ("Desktop/h", "desktop"),
        ("Downloads/i", "downloads"),
        ("Documents/work/j", "linked"),
    ] {
        home.write(&format!("{dir}/.env"), env(name).as_bytes());
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(home.0.join("Documents/work"), home.0.join("work")).unwrap();
    let (found, _) = scanned_with(&home, Vec::new());
    let mut databases: Vec<&str> = found.values().filter(|c| c.sources.iter().any(|s| s.place == "projects")).map(|c| c.profile.database.as_str()).collect();
    databases.sort();
    let mut expected = vec!["developer", "go", "herd", "idea", "once", "vs"];
    // Only macOS guards `Documents`; elsewhere the link is a folder like any.
    if cfg!(all(unix, not(target_os = "macos"))) {
        expected.push("linked");
        expected.sort();
    }
    assert_eq!(databases, expected);
    assert_eq!(found["postgres://app@localhost:5432/once"].sources.len(), 1);
}

/// A `docker` of its own in `home`: a shell script answering `body`.
#[cfg(unix)]
fn stand_in(home: &Home, body: &str) -> Vec<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    home.write("bin/docker", format!("#!/bin/sh\n{body}\n").as_bytes());
    let bin = home.0.join("bin");
    for p in [bin.join("docker"), bin.clone()] {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    vec![bin]
}

/// A stand-in whose engine is on this computer and answers `ps` with `ps`.
#[cfg(unix)]
fn local_docker(ps: &str, inspect: &str) -> String {
    format!("case \"$1\" in\ncontext) echo 'unix:///var/run/docker.sock' ;;\nps) {ps} ;;\ninspect) {inspect} ;;\nesac")
}

#[cfg(unix)]
#[test]
fn a_service_with_no_published_port_is_joined_to_its_running_container() {
    let home = Home::new();
    home.put("project-files/awesome-compose.yaml", "code/app/compose.yaml");
    home.write("code/app/.env", b"DATABASE_URL=postgres://postgres:fixture-pw@db:5432/example\n");

    // Nothing publishes it: no connection, and the place says why.
    let (found, notes) = scanned_with(&home, Vec::new());
    assert!(found.is_empty(), "{:?}", found.keys());
    assert_eq!(notes.get("projects").map(String::as_str), Some("no published port: db in ~/code/app"));

    // Its container does, on a port compose was given when it started.
    let inspect = format!("echo db; echo '{}'; echo POSTGRES_DB=example; echo POSTGRES_PASSWORD=fixture-pw", home.0.join("code/app").display());
    let docker = local_docker("printf 'app-db-1\\tpostgres:alpine\\t0.0.0.0:5499->5432/tcp\\n'", &inspect);
    let (found, notes) = scanned_with(&home, stand_in(&home, &docker));
    assert_eq!(found.keys().collect::<Vec<_>>(), ["postgres://postgres@localhost:5499/example"]);
    let c = &found["postgres://postgres@localhost:5499/example"];
    let mut places: Vec<&str> = c.sources.iter().map(|s| s.place).collect();
    places.sort();
    assert_eq!(places, ["docker", "projects"]);
    assert_eq!(c.profile.password, "fixture-pw");
    assert_eq!(notes.get("docker").map(String::as_str), Some("password from the container"));
    assert_eq!(notes.get("projects"), None);
}

#[cfg(unix)]
#[test]
fn docker_says_what_state_it_is_in_and_is_not_followed_to_another_computer() {
    let note = |body: String| {
        let home = Home::new();
        let clients = stand_in(&home, &body);
        let (found, notes) = scanned_with(&home, clients);
        assert!(found.is_empty(), "{:?}", found.keys());
        notes.get("docker").cloned().unwrap_or_default()
    };
    let refuses = |message: &str| note(local_docker(&format!("echo '{message}' >&2; exit 1"), "exit 1"));
    assert_eq!(note(local_docker("true", "true")), "Running, no databases");
    assert_eq!(refuses("Cannot connect to the Docker daemon at unix:///var/run/docker.sock. Is the docker daemon running?"), "Docker not running");
    assert_eq!(refuses("permission denied while trying to connect to the Docker daemon socket"), "no permission to use Docker");

    // The current context is another computer's: never asked for containers.
    let home = Home::new();
    let marker = home.0.join("asked");
    let remote = format!("case \"$1\" in\ncontext) echo 'ssh://admin@db.example.com' ;;\n*) : > '{}' ;;\nesac", marker.display());
    let (found, notes) = scanned_with(&home, stand_in(&home, &remote));
    assert!(found.is_empty() && !marker.exists());
    assert_eq!(notes.get("docker").map(String::as_str), Some("Docker points to another computer (ssh://db.example.com); not read"));

    // A client anyone could replace is not run.
    let home = Home::new();
    let clients = stand_in(&home, &local_docker("true", "true"));
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&clients[0], std::fs::Permissions::from_mode(0o777)).unwrap();
    assert_eq!(scanned_with(&home, clients).1.get("docker").map(String::as_str), Some("Not installed"));
}
