//! The public scan over one made-up home folder put together from the
//! fixtures under `tests/fixtures/clients/` (files the tools wrote, official
//! templates and published layouts; see the README there).
//!
//! Not here: each reader's own layouts (`src/found/fixtures.rs`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use jnana_db::found::{Candidate, Origin, ScanEvent, ScanOptions, SignIn, SignInKind, scan, try_sign_in};
use jnana_db::{ConnectionProfile, Engine, Environment, OracleConnectAs, OracleConnectBy, SshAuth, TlsMode};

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
    opts.variables = Some(Default::default());
    scanned_as(opts)
}

fn scanned_as(opts: ScanOptions) -> (BTreeMap<String, Candidate>, Notes) {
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
        ("mysql://root@game.example.net:2022~ssh:42069/levels?via=game.example.net:2022", &["jetbrains"]),
        ("postgres://orders_ro@orders-db.example.com:5433/orders?via=bastion.example.com:2222", &["pgadmin"]),
        ("postgres://postgres@localhost:5432/postgres", &["pgadmin", "usql"]),
        ("mysql://root@localhost:3306/", &["mysql", "usql", "workbench"]),
        ("mysql://scoresuser@scores-copy.cluster-example.us-east-1.rds.amazonaws.com:3306/scores", &["workbench"]),
        ("mysql://reader@reports.cluster-ro-example.us-east-1.rds.amazonaws.com:3306/", &["workbench"]),
        ("oracle://system@localhost:1521/orcl", &["sqldeveloper"]),
        ("postgres://postgres@localhost:50000/AutoServiceDb", &["vscode"]),
        ("mysql://booker@localhost:3306/Booker", &["vscode"]),
        ("postgres://booker@db-booker.example.cloud:26257/booker", &["vscode"]),
        ("postgres://app@10.0.0.5:5432/app?via=bastion.example.com:2222", &["vscode"]),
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
        ("postgres://postgres@db.internal.example.com:5432/postgres?via=jump.example.com:22,bastion.example.com:2222", &["ssh"]),
        // The alias `bastion`, as the host and port the config gives it.
        ("mysql://root@bastion.example.com:2222~ssh:3306/?via=jump.example.com:22,bastion.example.com:2222", &["ssh"]),
        ("postgres://postgres@warehouse.internal.example.com:5433/postgres?via=analytics-gw.example.com:22", &["ssh"]),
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
    // unpublished compose service.
    let extra: Vec<&String> = got.keys().filter(|k| !expected.iter().any(|(e, _)| e == k)).collect();
    assert!(extra.is_empty(), "{extra:?}");

    let c = |key: &str| &found[key];
    let p = |key: &str| &found[key].profile;

    // DBeaver: user and password from its encrypted credentials file.
    let shop = c("postgres://shop_ro@db.example.com:5433/shop");
    assert_eq!(shop.profile.password, "fixture-pw");
    assert_eq!(shop.history, 6, "twice in each of three shells");
    // pgAdmin: group, TLS and tunnel.
    let orders = p("postgres://orders_ro@orders-db.example.com:5433/orders?via=bastion.example.com:2222");
    assert_eq!((orders.name.as_str(), orders.group.as_deref(), orders.tls_mode), ("orders (eu)", Some("Clients-EU"), TlsMode::VerifyFull));
    let t = orders.ssh.as_ref().unwrap();
    assert_eq!((t.host.as_str(), t.port, t.user.as_str()), ("bastion.example.com", 2222, "ops"));
    assert_eq!(t.auth, SshAuth::KeyFile("/home/someone/.ssh/id_ed25519".into()));
    // DataGrip: the IDE's SSH configuration.
    let game = p("mysql://root@game.example.net:2022~ssh:42069/levels?via=game.example.net:2022");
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
    // SSH forwards, the included file's too: the name the config declares and
    // nothing set, so how it is reached stays the config's to say at connect.
    let pg = p("postgres://postgres@db.internal.example.com:5432/postgres?via=jump.example.com:22,bastion.example.com:2222").ssh.as_ref().unwrap().clone();
    assert_eq!((pg.host.as_str(), pg.port_given, pg.user.as_str()), ("bastion", Some(false), ""));
    assert_eq!(pg.auth, SshAuth::Agent);
    assert!(pg.jumps.is_empty());
    assert_eq!(p("postgres://postgres@warehouse.internal.example.com:5433/postgres?via=analytics-gw.example.com:22").ssh.as_ref().unwrap().host, "analytics");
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

/// A container published on a network address only is reached there, not on
/// `localhost`, so it is not contacted by itself; one published on every
/// address or on loopback is `localhost`'s.
#[cfg(unix)]
#[test]
fn a_container_is_found_at_the_address_it_is_published_on() {
    let home = Home::new();
    let docker = local_docker(
        "printf 'lan\\tpostgres:16\\t192.0.2.7:5471->5432/tcp\\nall\\tpostgres:16\\t0.0.0.0:5472->5432/tcp\\nown\\tpostgres:16\\t[::1]:5473->5432/tcp\\n'",
        "true",
    );
    let (found, _) = scanned_with(&home, stand_in(&home, &docker));
    let mut at: Vec<(&str, u16)> = found.values().map(|c| (c.profile.host.as_str(), c.profile.port)).collect();
    at.sort_by_key(|(_, port)| *port);
    assert_eq!(at, [("192.0.2.7", 5471), ("localhost", 5472), ("localhost", 5473)]);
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

#[test]
fn a_value_that_is_not_a_plain_one_makes_no_connection_and_a_broken_file_is_said() {
    let f = folders();
    let home = Home::new();
    home.write("code/bad/config/database.yml", b"development:\n  adapter: postgresql\n  database: [c_bad_yaml\n");
    home.write(
        "code/odd/config/database.yml",
        b"development:\n  adapter: postgresql\n  database: {name: a}\ntest:\n  adapter: postgresql\n  database: |\n    b\nstaging:\n  adapter: postgresql\n  database: c\n  host: <%= Rails.application.credentials.host %>\nproduction:\n  adapter: postgresql\n  database: ok\n  host: <%= ENV.fetch(\"DB_HOST\") { \"127.0.0.1\" } %>\n  username: app\n",
    );
    home.write("code/env/.env", b"DB_CONNECTION=pgsql\nDB_HOST=localhost\nDB_DATABASE=[c_bad\nPGHOST=\"localhost\nMYSQL_HOST=$(hostname)\n");
    home.write("code/stack/compose.yaml", b"services:\n  db:\n    image: postgres:17\n    ports: [\"5440:5432\"]\n    environment: [POSTGRES_DB=a]\n");
    home.write(&format!("{}/system24/o.jdeveloper.db.connection/connections.json", f.sqldeveloper), b"{\"connections\":[");
    home.write(&format!("{}/connections.xml", f.workbench), b"<?xml version=\"1.0\"?>\n<data><value>");
    let (found, notes) = scanned_with(&home, Vec::new());
    assert_eq!(found.keys().collect::<Vec<_>>(), ["postgres://app@localhost:5432/ok"]);
    let note = |place: &str| notes.get(place).map(String::as_str).unwrap_or_default();
    assert_eq!(note("projects"), "couldn't read ~/code/bad/config/database.yml");
    assert!(note("sqldeveloper").starts_with("couldn't read ~/") && note("sqldeveloper").ends_with("connections.json"), "{}", note("sqldeveloper"));
    assert!(note("workbench").starts_with("couldn't read ~/") && note("workbench").ends_with("connections.xml"), "{}", note("workbench"));
}

#[test]
fn the_small_files_the_tools_read_are_read_too() {
    let f = folders();
    let home = Home::new();
    // A byte-order mark with CRLF, and UTF-16 as Windows editors write it.
    home.write("code/bom/.env", b"\xEF\xBB\xBFDATABASE_URL=postgres://app@localhost:5432/bom\r\n");
    let utf16: Vec<u8> = [0xFF, 0xFE].into_iter().chain("DATABASE_URL=postgres://app@localhost:5432/wide\r\n".encode_utf16().flat_map(u16::to_le_bytes)).collect();
    home.write("code/wide/.env", &utf16);
    // The same database in two files: production wins.
    home.write("code/live/.env", b"DATABASE_URL=postgres://app@localhost:5432/live\n");
    home.write("code/live/.env.production", b"DATABASE_URL=postgres://app@localhost:5432/live\n");
    home.write("code/shell/.envrc", b"use nix\nexport DATABASE_URL=postgres://app@localhost:5432/direnv\nexport PGHOST=$HOST\nDB_HOST=not-exported\n");
    // The groups a plain client reads, with what is included; no suffixed one.
    let extra = home.0.join("mycnf.d");
    home.write("mycnf.d/shop.cnf", b"[client]\ndatabase=included\n");
    home.write("mycnf.d/shop.txt", b"[client]\ndatabase=not-cnf\n");
    home.write(".my.cnf", format!("[client]\nuser=cnf\n!includedir {}\nhost=db.example.com\n[client_other]\nhost=suffix.example.com\n", extra.display()).as_bytes());
    for editor in ["Code - Insiders", "Windsurf"] {
        let settings = format!("{{\"sqltools.connections\": [{{\"driver\": \"PostgreSQL\", \"server\": \"localhost\", \"database\": \"{}\", \"username\": \"ed\"}}]}}", editor.len());
        home.write(&format!("{}/{editor}/User/settings.json", f.config), settings.as_bytes());
    }
    // Where the variables say.
    home.write("elsewhere/pass", b"localhost:5432:passfile:pg:fixture-pw\n");
    home.write("elsewhere/services", b"[reports]\nhost=localhost\ndbname=service\nuser=pg\n");
    home.write("mysqlhome/my.cnf", b"[client]\nport=3399\n");
    let mut opts = ScanOptions::new(home.0.clone());
    opts.container_clients = Some(Vec::new());
    let path = |p: &str| home.0.join(p).display().to_string();
    opts.variables = Some(
        [("PGPASSFILE", path("elsewhere/pass")), ("PGSERVICEFILE", path("elsewhere/services")), ("MYSQL_HOME", path("mysqlhome"))]
            .map(|(k, v)| (k.to_string(), v))
            .into_iter()
            .collect(),
    );
    let (found, _) = scanned_as(opts);
    let mut keys: Vec<&str> = found.keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "mysql://cnf@db.example.com:3399/included",
            "postgres://app@localhost:5432/bom",
            "postgres://app@localhost:5432/direnv",
            "postgres://app@localhost:5432/live",
            "postgres://app@localhost:5432/wide",
            "postgres://ed@localhost:5432/15",
            "postgres://ed@localhost:5432/8",
            "postgres://pg@localhost:5432/passfile",
            "postgres://pg@localhost:5432/service",
        ]
    );
    assert_eq!(found["postgres://app@localhost:5432/live"].profile.environment, Some(Environment::Production));
}

/// A PostgreSQL that turns every sign-in away with `code` and `message`
/// (the protocol's ErrorResponse), on a port of its own.
fn refusing_postgres(code: &'static str, message: &'static str) -> u16 {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                loop {
                    let mut length = [0u8; 4];
                    if stream.read_exact(&mut length).is_err() {
                        return;
                    }
                    let mut body = vec![0u8; (u32::from_be_bytes(length) as usize).saturating_sub(4).min(4096)];
                    if stream.read_exact(&mut body).is_err() {
                        return;
                    }
                    // An SSLRequest: no TLS here, then the start-up message.
                    if body == [0x04, 0xD2, 0x16, 0x2F] {
                        let _ = stream.write_all(b"N");
                        continue;
                    }
                    let fields = format!("SFATAL\0VFATAL\0C{code}\0M{message}\0\0");
                    let mut reply = vec![b'E'];
                    reply.extend((fields.len() as u32 + 4).to_be_bytes());
                    reply.extend(fields.as_bytes());
                    let _ = stream.write_all(&reply);
                    return;
                }
            });
        }
    });
    port
}

#[test]
fn only_a_refused_password_is_refused_and_the_rest_says_what_it_is() {
    let try_one = |code, message| {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.host = "127.0.0.1".into();
        p.port = refusing_postgres(code, message);
        p.database = "c_root_projects".into();
        p.user = "app".into();
        p.password = "fixture-pw".into();
        let result = jnana_db::runtime().block_on(try_sign_in(&p));
        // What is kept of it says the same next time.
        assert_eq!(SignInKind::of(&result).to_sign_in(&p).kind(), result.kind());
        // (A refusal of no known kind keeps only that it failed.)
        if let SignIn::NeedsYou { what } = &result
            && !what.starts_with("Sign-in failed")
        {
            assert_eq!(SignInKind::of(&result).to_sign_in(&p), result);
        }
        result
    };
    let needs = |what: &str| SignIn::NeedsYou { what: what.into() };
    // The messages are PostgreSQL 17's.
    assert_eq!(try_one("3D000", "database \"c_root_projects\" does not exist"), needs("There’s no database “c_root_projects” on this server"));
    assert_eq!(try_one("42501", "permission denied for database \"c_root_projects\""), needs("app may not use “c_root_projects”"));
    assert_eq!(try_one("53300", "too many connections for role \"app\""), needs("The server has too many connections"));
    assert_eq!(try_one("28000", "role \"app\" does not exist"), needs("There’s no user “app” on this server"));
    assert_eq!(try_one("28000", "role \"app\" is not permitted to log in"), needs("The server doesn’t let app sign in from this computer"));
    assert!(matches!(try_one("28P01", "password authentication failed for user \"app\""), SignIn::Refused { .. }));
    let other = try_one("57P03", "the database system is starting up");
    assert!(matches!(&other, SignIn::NeedsYou { what } if what.starts_with("Sign-in failed") && what.contains("starting up")), "{other:?}");
}

/// `SignInKind` as alpha.24 and before have it: these seven and no more.
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
#[allow(dead_code)]
enum OldSignInKind {
    Untried,
    Trying,
    Ok,
    NoPassword,
    Refused,
    Unreachable,
    NeedsYou,
}

/// A saved connection whose last sign-in was `kind`, as the file holds it.
fn saved_after(kind: SignInKind) -> serde_json::Value {
    let mut p = ConnectionProfile::new(Engine::Postgres);
    p.user = "app".into();
    p.database = "shop".into();
    p.origin = Some(Origin {
        key: "k".into(),
        sources: Vec::new(),
        imported_at: std::time::UNIX_EPOCH,
        last_sign_in: Some((kind, std::time::UNIX_EPOCH)),
        scripts: 0,
        history: 0,
    });
    serde_json::to_value(p).unwrap()
}

/// Older builds read the same `connections.json`, the whole list at once.
#[test]
fn every_kind_of_sign_in_is_saved_so_an_older_build_reads_it_and_comes_back_after_a_restart() {
    use SignInKind::*;
    for kind in [
        Untried, Trying, Ok, NoPassword, Refused, Unreachable, NeedsYou, NoDatabase, NoUser, NoPermission, NotAllowed, Locked, Expired, TooMany,
        NeedsEncryption, NoTls, BadCertificate, Failed,
    ] {
        let file = saved_after(kind);
        let word = file["origin"]["last_sign_in"][0].clone();
        serde_json::from_value::<OldSignInKind>(word.clone()).unwrap_or_else(|e| panic!("{kind:?} writes {word}: {e}"));
        let back: ConnectionProfile = serde_json::from_value(file).unwrap();
        assert_eq!(back.origin.as_ref().and_then(|o| o.last_sign_in).map(|(k, _)| k), Some(kind));
    }
    let back: ConnectionProfile = serde_json::from_value(saved_after(NoDatabase)).unwrap();
    let (kind, _) = back.origin.as_ref().unwrap().last_sign_in.unwrap();
    assert_eq!(kind.to_sign_in(&back), SignIn::NeedsYou { what: "There’s no database “shop” on this server".into() });
}

#[test]
fn a_word_from_a_newer_build_leaves_the_list_readable() {
    let mut newer = saved_after(SignInKind::Refused);
    newer["origin"]["last_sign_in"][0] = "from_the_future".into();
    let mut finer = saved_after(SignInKind::Locked);
    finer["origin"]["last_sign_in_about"] = "from_the_future".into();
    let list: Vec<ConnectionProfile> = serde_json::from_value(serde_json::Value::Array(vec![newer, finer, saved_after(SignInKind::Ok)])).unwrap();
    let kinds: Vec<SignInKind> = list.iter().filter_map(|p| p.origin.as_ref()?.last_sign_in.map(|(k, _)| k)).collect();
    assert_eq!(kinds, [SignInKind::Untried, SignInKind::NeedsYou, SignInKind::Ok]);
}

// ---------------------------------------------------------------------------
// First starts: what a file or a client can do to the scan.
// ---------------------------------------------------------------------------

fn alias(name: &str, host: &str) -> String {
    format!("{name}=(DESCRIPTION=(ADDRESS=(HOST={host})(PORT=1521))(CONNECT_DATA=(SERVICE_NAME=s)))\n")
}

#[test]
fn a_tnsnames_with_a_letter_that_is_not_utf8_is_read_and_so_is_every_file() {
    let home = Home::new();
    let mut latin = b"# caf\xe9\n".to_vec();
    latin.extend_from_slice(alias("latin", "ora-latin.example").as_bytes());
    home.write("oracle/network/admin/tnsnames.ora", &latin);
    home.write(".oracle/tnsnames.ora", alias("second", "ora-second.example").as_bytes());
    let (found, _) = scanned_with(&home, Vec::new());
    for key in ["oracle://@ora-latin.example:1521/s", "oracle://@ora-second.example:1521/s"] {
        assert!(found.contains_key(key), "{key} in {:?}", found.keys());
    }
}

#[test]
fn a_place_that_gives_more_than_the_list_takes_says_so() {
    let home = Home::new();
    let many: String = (0..2005).map(|i| alias(&format!("a{i}"), &format!("h{i}.example"))).collect();
    home.write(".oracle/tnsnames.ora", many.as_bytes());
    let (_, notes) = scanned_with(&home, Vec::new());
    assert!(notes.get("oracle").is_some_and(|n| n.ends_with("2000 of 2005")), "{:?}", notes.get("oracle"));
}

#[cfg(unix)]
#[test]
fn a_place_that_is_too_slow_keeps_what_it_gave() {
    let home = Home::new();
    let docker = local_docker("printf 'kept\\tpostgres:16\\t0.0.0.0:5499->5432/tcp\\n'", "true");
    let clients = stand_in(&home, &docker);
    home.write("bin/podman", b"#!/bin/sh\nsleep 30\n");
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(home.0.join("bin/podman"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut opts = ScanOptions::new(home.0.clone());
    opts.container_clients = Some(clients);
    opts.variables = Some(Default::default());
    opts.place_limit = Some(std::time::Duration::from_secs(2));
    let mut rx = scan(opts);
    let (mut ports, mut slow, mut note) = (Vec::new(), Vec::new(), None);
    loop {
        match rx.blocking_recv().expect("the scan ends with Finished") {
            ScanEvent::Found(c) => ports.push(c.profile.port),
            // Said as a state, not only in words.
            ScanEvent::PlaceTimedOut { place } => slow.push(place),
            ScanEvent::PlaceDone { place: "docker", note: said, .. } => note = said,
            ScanEvent::Finished => break,
            _ => {}
        }
    }
    assert!(ports.contains(&5499), "{ports:?}");
    assert_eq!(note.as_deref(), Some("stopped after 2 s"));
    assert!(slow.contains(&"docker"), "{slow:?}");
}

/// Every file beside `dir`'s, with its size and time.
fn listing(dir: &Path) -> Vec<(String, u64, std::time::SystemTime)> {
    let mut out: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| {
            let m = e.metadata().unwrap();
            (e.file_name().to_string_lossy().into_owned(), m.len(), m.modified().unwrap())
        })
        .collect();
    out.sort();
    out
}

#[cfg(not(windows))]
#[test]
fn a_database_in_use_is_read_and_nothing_beside_it_is_touched() {
    let home = Home::new();
    let folder = home.0.join(".pgadmin");
    std::fs::create_dir_all(&folder).unwrap();
    let writer = rusqlite::Connection::open(folder.join("pgadmin4.db")).unwrap();
    writer
        .execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE server (name TEXT, host TEXT, port INTEGER, username TEXT, maintenance_db TEXT);
             INSERT INTO server VALUES ('held', 'pgadmin.example', 5432, 'u', 'd');",
        )
        .unwrap();
    let before = listing(&folder);
    let (found, _) = scanned_with(&home, Vec::new());
    assert!(found.contains_key("postgres://u@pgadmin.example:5432/d"), "{:?}", found.keys());
    assert_eq!(listing(&folder), before);
}

#[cfg(not(windows))]
#[test]
fn a_damaged_database_is_said() {
    let home = Home::new();
    home.write(".pgadmin/pgadmin4.db", b"not a database, but long enough to be taken for one: 0123456789012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789");
    let (_, notes) = scanned_with(&home, Vec::new());
    assert!(notes.get("pgadmin").is_some_and(|n| n.contains("couldn't read")), "{:?}", notes.get("pgadmin"));
}

/// A FIFO where a settings file belongs would hold a reader for ever.
#[cfg(unix)]
#[test]
fn a_fifo_is_never_opened() {
    let home = Home::new();
    for rel in [".bash_history", ".oracle/tnsnames.ora", ".mylogin.cnf", ".pgpass"] {
        let path = home.0.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        assert!(std::process::Command::new("mkfifo").arg(&path).status().unwrap().success());
    }
    // It ends.
    let _ = scanned_with(&home, Vec::new());
}

#[test]
fn a_short_host_the_hosts_file_lacks_is_listed_and_said() {
    let home = Home::new();
    home.write("code/app/.env", b"DATABASE_URL=postgres://u:made-up@jnana-no-such-host:5432/x\nOTHER_URL=postgres://u@localhost:5432/kept\n");
    let (found, notes) = scanned_with(&home, Vec::new());
    assert!(found.contains_key("postgres://u@localhost:5432/kept"), "{:?}", found.keys());
    assert!(found.keys().any(|k| k.contains("jnana-no-such-host")), "{:?}", found.keys());
    let note = notes.get("projects").map(String::as_str).unwrap_or_default();
    assert!(note.contains("jnana-no-such-host isn’t in this computer’s hosts file"), "{note}");
}

#[test]
fn a_socket_is_said_and_never_dialled() {
    let home = Home::new();
    home.write(".pg_service.conf", b"[local]\nhost=/var/run/postgresql\nuser=u\ndbname=d\n");
    let (found, _) = scanned_with(&home, Vec::new());
    let c = found.values().find(|c| c.profile.host.starts_with('/')).expect("found");
    assert!(c.needs_you.contains(&"Jnana can’t use a socket yet. Try localhost:5432.".to_string()), "{:?}", c.needs_you);
    assert_eq!(c.profile.reach_target(), None);
}

#[cfg(target_os = "macos")]
#[test]
fn a_client_jnana_cant_read_is_named() {
    let home = Home::new();
    std::fs::create_dir_all(home.0.join("Applications/TablePlus.app")).unwrap();
    let (_, notes) = scanned_with(&home, Vec::new());
    let note = notes.get("native_clients").expect("listed");
    assert!(note.starts_with("Jnana can’t read TablePlus"), "{note}");
}

#[test]
fn the_url_schemes_a_paste_takes_are_the_ones_a_url_takes() {
    for url in ["pgsql://u@db.example/d", "mysqlx://u@db.example/d"] {
        assert!(ConnectionProfile::from_url(url).is_ok(), "{url}");
    }
}

/// The same sentences for what only the other engines say.
#[test]
fn a_kept_sign_in_reads_back_in_each_engines_words() {
    let mut p = ConnectionProfile::new(Engine::Oracle);
    p.user = "app".into();
    p.database = "FREEPDB1".into();
    for (kind, what) in [
        (SignInKind::NoDatabase, "The listener doesn’t know the service “FREEPDB1”"),
        (SignInKind::Locked, "The account app is locked"),
        (SignInKind::Expired, "The password of app has expired"),
        (SignInKind::NoPermission, "app may not sign in (no CREATE SESSION)"),
        (SignInKind::NeedsEncryption, "The server requires encryption"),
    ] {
        let back = kind.to_sign_in(&p);
        assert_eq!(back, SignIn::NeedsYou { what: what.into() });
        assert_eq!(SignInKind::of(&back), kind);
    }
}
