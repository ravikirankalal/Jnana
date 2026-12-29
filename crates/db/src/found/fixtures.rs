//! Each reader on real-world settings files: copies of files people
//! published (sanitized, see the README next to each client's fixtures
//! under `tests/fixtures/clients/`), in every layout found. Unlike
//! `tests.rs`, whose inputs were written for the reader, these pin down what
//! the tools themselves write.

use std::path::{Path, PathBuf};

use super::readers::{Hit, cli, gui, util};
use crate::{Engine, SshAuth, TlsMode};

/// The folder of one client's fixtures.
fn dir(client: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/clients").join(client)
}

fn text(client: &str, rel: &str) -> String {
    let p = dir(client).join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// A fresh folder under the temp dir standing in for the home folder,
/// removed on drop.
struct Home(PathBuf);

impl Home {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!("jnana-fixtures-{tag}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&p).unwrap();
        Home(p)
    }

    /// Copies a fixture folder (recursively) to `rel` under the home.
    fn copy(&self, from: &Path, rel: impl AsRef<Path>) -> PathBuf {
        fn walk(from: &Path, to: &Path) {
            std::fs::create_dir_all(to).unwrap();
            for e in std::fs::read_dir(from).unwrap().flatten() {
                let target = to.join(e.file_name());
                if e.path().is_dir() {
                    walk(&e.path(), &target);
                } else {
                    std::fs::copy(e.path(), &target).unwrap();
                }
            }
        }
        let to = self.0.join(rel);
        walk(from, &to);
        to
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn named<'a>(hits: &'a [Hit], name: &str) -> &'a Hit {
    hits.iter().find(|h| h.profile.name == name).unwrap_or_else(|| panic!("no {name:?} in {:?}", hits.iter().map(|h| &h.profile.name).collect::<Vec<_>>()))
}

/// (engine, host, port, database, user) of a hit.
fn target(h: &Hit) -> (Engine, &str, u16, &str, &str) {
    let p = &h.profile;
    (p.engine, p.host.as_str(), p.port, p.database.as_str(), p.user.as_str())
}

/// (host, port, user, auth) of a hit's tunnel.
fn tunnel(h: &Hit) -> Option<(&str, u16, &str, SshAuth)> {
    h.profile.ssh.as_ref().map(|t| (t.host.as_str(), t.port, t.user.as_str(), t.auth.clone()))
}

// ---------------------------------------------------------------------------
// DataGrip and the JetBrains IDEs
// ---------------------------------------------------------------------------

/// One `.idea` (or `options`) folder of the DataGrip fixtures, read as the
/// reader reads a folder.
fn jetbrains(case: &str, sub: &str, home: &Path, project: Option<&Path>, ssh: &str) -> Vec<Hit> {
    let base = dir("datagrip").join(case).join(sub);
    let read = |f: &str| std::fs::read_to_string(base.join(f)).unwrap_or_default();
    gui::jetbrains_sources(home, project, &read("dataSources.xml"), &read("dataSources.local.xml"), ssh, "DataGrip")
}

#[test]
fn jetbrains_2013_keeps_everything_in_one_file() {
    let home = Home::new("jb2013");
    let hits = jetbrains("idea-2013-inline", ".idea", &home.0, None, "");
    assert_eq!(hits.len(), 2);
    let blog = named(&hits, "MySQL - shared-blog");
    // No database in the URL: the one default schema stands in.
    assert_eq!(target(blog), (Engine::MySql, "mysql.shared.example.net", 3306, "blog_site", "blog_user"));
    // The scrambled password reads back, and counts as saved.
    assert_eq!(blog.profile.password, "fixture-db-pw");
    assert!(blog.source.has_password);
    assert_eq!(tunnel(blog), Some(("shell.example.net", 22, "deploy", SshAuth::Password)));
    assert_eq!(blog.profile.ssh.as_ref().unwrap().secret, "fixture-ssh-pw");
    assert_eq!(blog.source.detail.as_deref(), Some("SSH through shell.example.net"));
    let local = named(&hits, "MySQL - @localhost");
    assert_eq!(target(local), (Engine::MySql, "localhost", 3306, "", "root"));
    assert_eq!(local.profile.password, "abstract");
    assert!(local.profile.ssh.is_none());
}

#[test]
fn jetbrains_2014_without_driver_ref_and_a_disabled_tunnel() {
    let home = Home::new("jb2014");
    let hits = jetbrains("idea-2014-product", ".idea", &home.0, None, "");
    // Derby is not one of Jnana's databases.
    assert_eq!(hits.len(), 1);
    assert_eq!(target(&hits[0]), (Engine::MySql, "localhost", 3306, "books_development", "root"));
    assert!(hits[0].profile.ssh.is_none(), "<enabled>false</enabled>");
    assert!(hits[0].profile.password.is_empty());
}

#[test]
fn jetbrains_2019_inline_ssh_in_the_local_file() {
    let home = Home::new("jb2019");
    let project = home.0.join("code/wiki");
    let hits = jetbrains("idea-2019-inline-ssh", ".idea", &home.0, Some(&project), "");
    assert_eq!(hits.len(), 2);
    let wiki = named(&hits, "MariaDB - @vagrant");
    assert_eq!(target(wiki), (Engine::MySql, "127.0.0.1", 3306, "wiki", "root"));
    // `$PROJECT_DIR$` is the folder holding `.idea`.
    assert_eq!(tunnel(wiki), Some(("localhost", 2222, "vagrant", SshAuth::KeyFile(project.join("support/vagrant.ppk")))));
    let face = named(&hits, "face");
    assert_eq!(target(face), (Engine::Postgres, "10.0.5.20", 5432, "faces", "faces"));
    assert_eq!(tunnel(face), Some(("gate.example.org", 8888, "researcher", SshAuth::Password)));
    assert!(face.profile.ssh.as_ref().unwrap().secret.is_empty(), "kept in the keyring");
}

#[test]
fn jetbrains_2021_user_and_schema_in_the_local_file() {
    let home = Home::new("jb2021");
    let hits = jetbrains("idea-2021-multifile", ".idea", &home.0, None, "");
    assert_eq!(hits.len(), 1);
    assert_eq!(target(&hits[0]), (Engine::MySql, "localhost", 3306, "oauth2", "auth-server"));
    assert!(!hits[0].source.has_password);
}

#[test]
fn jetbrains_2024_ssl_and_scopes_that_name_no_schema() {
    let home = Home::new("jb2024");
    let hits = jetbrains("idea-2024-ssl", ".idea", &home.0, None, "");
    assert_eq!(hits.len(), 2);
    // `@` is "the current schema", not a schema called "@".
    let local = named(&hits, "clinic@localhost");
    assert_eq!(target(local), (Engine::MySql, "localhost", 3306, "", "root"));
    assert_eq!(local.profile.tls_mode, crate::ConnectionProfile::new(Engine::MySql).tls_mode);
    let cloud = named(&hits, "clinic@db.example.com");
    assert_eq!(target(cloud), (Engine::MySql, "db.example.com", 25060, "clinic", "dbadmin"));
    assert_eq!(cloud.profile.tls_mode, TlsMode::Require);
    assert_eq!(cloud.profile.ca_cert, Some(PathBuf::from(r"C:\Users\someone\Downloads\ca-certificate.crt")));
}

#[test]
fn jetbrains_2025_projects_use_the_ides_ssh_configs() {
    let home = Home::new("jb2025");
    // The SSH configurations live in the IDE's settings, the data sources in
    // the project: the whole reader, as it finds them.
    let settings = util::config_dir(&home.0).join("JetBrains/DataGrip2025.3/options");
    home.copy(&dir("datagrip").join("options-ssh/options"), settings.strip_prefix(&home.0).unwrap());
    home.copy(&dir("datagrip").join("datagrip-2025"), "DataGripProjects/pi");
    let project = home.copy(&dir("datagrip").join("idea-2025-mariadb"), "code/game");
    let read = gui::jetbrains(&home.0, &[home.0.join("code")]);
    assert_eq!(read.hits.len(), 3);
    let master = named(&read.hits, "[MASTER]Pi");
    assert_eq!(target(master), (Engine::Postgres, "pi.example.net", 5432, "postgres", "master"));
    assert_eq!(master.source.label, "DataGrip project pi");
    // OPEN_SSH: whatever ~/.ssh/config and the agent say.
    assert_eq!(tunnel(master), Some(("pi.example.net", 22, "pi", SshAuth::Agent)));
    let rw = named(&read.hits, "Pi");
    assert_eq!(target(rw), (Engine::Postgres, "192.168.1.7", 5432, "postgres", "rw"));
    assert!(rw.profile.ssh.is_none());
    let game = named(&read.hits, "game-db");
    assert_eq!(target(game), (Engine::MySql, "localhost", 42069, "levels", "root"));
    assert_eq!(game.source.label, ".idea in ~/code/game");
    // No authType but a key: a key file, `$USER_HOME$` filled in.
    assert_eq!(tunnel(game), Some(("game.example.net", 2022, "ec2-user", SshAuth::KeyFile(home.0.join(".ssh/id_rsa")))));
    assert!(project.join(".idea/dataSources.xml").is_file());
    assert_eq!(read.note.as_deref(), Some("passwords stay in DataGrip; type them once"));
}

#[test]
fn jetbrains_ssh_configs_of_every_kind() {
    let home = Home::new("jbssh");
    let ssh = text("datagrip", "options-ssh/options/sshConfigs.xml");
    let main = r#"<project version="4"><component name="DataSourceManagerImpl" format="xml" multifile-model="true">
      <data-source source="LOCAL" name="pw" uuid="u1"><driver-ref>postgresql</driver-ref><jdbc-url>jdbc:postgresql://db:5432/app</jdbc-url></data-source>
      <data-source source="LOCAL" name="win" uuid="u2"><driver-ref>postgresql</driver-ref><jdbc-url>jdbc:postgresql://db:5432/app</jdbc-url></data-source>
    </component></project>"#;
    let local = r#"<project version="4"><component name="dataSourceStorageLocal">
      <data-source name="pw" uuid="u1"><ssh-properties><enabled>true</enabled><ssh-config-id>5e1f0c3d-0000-4000-8000-0000000000a0</ssh-config-id></ssh-properties></data-source>
      <data-source name="win" uuid="u2"><ssh-properties><enabled>true</enabled><ssh-config-id>5e1f0c3d-0000-4000-8000-0000000000a2</ssh-config-id></ssh-properties></data-source>
    </component></project>"#;
    let hits = gui::jetbrains_sources(&home.0, None, main, local, &ssh, "DataGrip");
    assert_eq!(tunnel(named(&hits, "pw")), Some(("203.0.113.10", 22, "tester", SshAuth::Password)));
    // A Windows key path is kept as written.
    assert_eq!(tunnel(named(&hits, "win")), Some(("192.168.10.10", 22, "vagrant", SshAuth::KeyFile(PathBuf::from(r"C:\Users\someone\.ssh\id_rsa")))));
}

#[test]
fn jetbrains_global_list_skips_other_databases() {
    let home = Home::new("jbglobal");
    let hits = jetbrains("options-global", "options", &home.0, None, "");
    let names: Vec<&str> = hits.iter().map(|h| h.profile.name.as_str()).collect();
    assert_eq!(names, ["localhost", "campus (production)", "campus (staging)", "dev.example.io"], "SQL Server is skipped");
    assert_eq!(target(named(&hits, "campus (production)")), (Engine::MySql, "198.51.100.32", 3306, "", "root"), "no user saved: MySQL's default");
}

#[test]
fn jetbrains_folders_become_groups() {
    // DataGrip's folders: `group-name` on the data source. Seen only in other
    // importers' fixtures so far, so this one is written for the reader.
    let home = Home::new("jbgroup");
    let main = r#"<project version="4"><component name="DataSourceManagerImpl" format="xml" multifile-model="true">
      <data-source source="LOCAL" name="orders" group-name="Production" uuid="g1"><driver-ref>postgresql</driver-ref><jdbc-url>jdbc:postgresql://db:5432/orders</jdbc-url></data-source>
      <data-source source="LOCAL" name="orders" group-name="Production" uuid="g1"><driver-ref>postgresql</driver-ref><jdbc-url>jdbc:postgresql://db:5432/orders</jdbc-url></data-source>
    </component></project>"#;
    let hits = gui::jetbrains_sources(&home.0, None, main, "", "", "DataGrip");
    assert_eq!(hits.len(), 1, "a duplicated uuid counts once");
    assert_eq!(hits[0].profile.group.as_deref(), Some("Production"));
    assert_eq!(hits[0].source.detail.as_deref(), Some("Production"));
}

#[test]
fn jetbrains_unscrambles_old_passwords_only() {
    assert_eq!(gui::jetbrains_unscramble("dfcbdfc8dfd9dfdedfd8dfcbdfc9dfde").as_deref(), Some("abstract"));
    assert_eq!(gui::jetbrains_unscramble(""), None);
    assert_eq!(gui::jetbrains_unscramble("master_key"), None);
    assert_eq!(gui::jetbrains_unscramble("abc"), None);
}

// ---------------------------------------------------------------------------
// MySQL Workbench
// ---------------------------------------------------------------------------

fn workbench(case: &str, home: &Path) -> Vec<Hit> {
    gui::workbench_parse(home, &text("mysql-workbench", &format!("{case}/connections.xml")))
}

#[test]
fn workbench_minimal_6_3() {
    let home = Home::new("wb63");
    let hits = workbench("linux-6.3-minimal", &home.0);
    assert_eq!(hits.len(), 1);
    assert_eq!(target(&hits[0]), (Engine::MySql, "localhost", 3306, "", "root"));
    assert_eq!(hits[0].profile.name, "Local instance 3306");
    // server_instances.xml links to a connection; it is not one.
    assert!(gui::workbench_parse(&home.0, &text("mysql-workbench", "linux-6.3-minimal/server_instances.xml")).is_empty());
}

#[test]
fn workbench_linux_and_macos_8_0() {
    let home = Home::new("wb80");
    let hits = workbench("linux-8.0", &home.0);
    assert_eq!(hits.len(), 2);
    assert_eq!(target(named(&hits, "lab")), (Engine::MySql, "127.0.0.1", 3306, "", "lab"));
    let hits = workbench("macos-8.0", &home.0);
    assert_eq!(hits.len(), 3);
    let copy = named(&hits, "scores prod copy");
    assert_eq!(target(copy), (Engine::MySql, "scores-copy.cluster-example.us-east-1.rds.amazonaws.com", 3306, "scores", "scoresuser"));
    // Only the default schema counts, not the last one used in the editor.
    assert_eq!(named(&hits, "reports (read only)").profile.database, "");
    // useSSL 1, "if available", is Jnana's default.
    assert_eq!(copy.profile.tls_mode, crate::ConnectionProfile::new(Engine::MySql).tls_mode);
    assert!(hits.iter().all(|h| h.profile.password.is_empty() && h.profile.ssh.is_none() && h.profile.ca_cert.is_none()));
}

#[test]
fn workbench_file_committed_mid_merge() {
    let home = Home::new("wbmerge");
    let hits = workbench("merge-conflict", &home.0);
    let names: Vec<&str> = hits.iter().map(|h| h.profile.name.as_str()).collect();
    assert_eq!(names, ["new connection", "new connection 1"], "both sides of the conflict, each connection once");
    assert_eq!(target(&hits[0]), (Engine::MySql, "mysql-container", 3306, "", "root"));
}

#[test]
fn workbench_ssh_ssl_and_socket() {
    let home = Home::new("wbssh");
    let hits = workbench("ssh-ssl", &home.0);
    assert_eq!(hits.len(), 3);
    let shop = named(&hits, "shop via bastion");
    assert_eq!(target(shop), (Engine::MySql, "127.0.0.1", 3306, "shop", "app"));
    assert_eq!(tunnel(shop), Some(("bastion.example.com", 2222, "ops", SshAuth::KeyFile(home.0.join(".ssh/id_ed25519")))));
    // An SSH host left over from an earlier method is not a tunnel.
    let billing = named(&hits, "billing (verify CA)");
    assert!(billing.profile.ssh.is_none());
    assert_eq!(billing.profile.tls_mode, TlsMode::VerifyCa);
    assert_eq!(billing.profile.ca_cert, Some(PathBuf::from("/etc/ssl/certs/db-ca.pem")));
    let socket = named(&hits, "local socket");
    assert_eq!(target(socket), (Engine::MySql, "localhost", 3306, "", "root"));
    assert_eq!(socket.profile.tls_mode, TlsMode::Off);
}

// ---------------------------------------------------------------------------
// Oracle SQL Developer
// ---------------------------------------------------------------------------

#[test]
fn sql_developer_basic_service_and_sid() {
    let (hits, saved) = gui::sqldeveloper_parse(&text("sql-developer", "connections-24.3.json"));
    assert_eq!(saved, 0, "SavePassword false");
    assert_eq!(target(&hits[0]), (Engine::Oracle, "localhost", 1521, "orcl", "system"));
    assert_eq!(hits[0].profile.name, "exmdb");
    let (hits, saved) = gui::sqldeveloper_parse(&text("sql-developer", "connections-23.1-sid.json"));
    assert_eq!((hits.len(), saved), (2, 1));
    let demo = named(&hits, "DB ACCESS DEMO");
    assert_eq!(target(demo), (Engine::Oracle, "demo.example.com", 1521, "ACCDEMO", "coreaccess"));
    assert_eq!(demo.profile.engine_settings.oracle.connect_by, crate::OracleConnectBy::Sid);
    assert!(demo.profile.password.is_empty(), "encrypted by SQL Developer; not read");
    assert_eq!(named(&hits, "DB Learning env").profile.engine_settings.oracle.connect_as, crate::OracleConnectAs::Sysdba);
}

#[test]
fn sql_developer_advanced_tns_and_folders() {
    let (hits, _) = gui::sqldeveloper_parse(&text("sql-developer", "connections-folders.json"));
    assert_eq!(hits.len(), 4, "ADVANCED and TNS connections are kept");
    // ADVANCED: the whole descriptor in customUrl; the first address counts.
    let adv = named(&hits, "N01 ISS011N - system");
    assert_eq!(target(adv), (Engine::Oracle, "ora-n01a.example.com", 1525, "ISS011N_RW", "system"));
    assert_eq!(adv.profile.group.as_deref(), Some("N01/SYSTEM"));
    // TNS: the alias in customUrl.
    let tns = named(&hits, "N01 FUL011N - HP_DIAG");
    assert_eq!(tns.profile.engine_settings.oracle.connect_by, crate::OracleConnectBy::Tns("FUL011N".into()));
    assert_eq!(tns.profile.user, "hp_diag");
    // A folder name with a slash in it (form-encoded) stays one level.
    assert_eq!(named(&hits, "V01 CCS011V - System").profile.group.as_deref(), Some("Dev - Test/V01"));
    assert_eq!(named(&hits, "N01 DMG011N - dataProv").profile.engine_settings.oracle.connect_by, crate::OracleConnectBy::Sid);
}

#[test]
fn sql_developer_4_connections_xml() {
    let home = Home::new("sqldev4");
    let conn = home.copy(&dir("sql-developer"), ".sqldeveloper/system4.1.5.21.78/o.jdeveloper.db.connection.12.2.1.0.42.151201.541");
    std::fs::rename(conn.join("connections-4.x.xml"), conn.join("connections.xml")).unwrap();
    for f in ["connections-24.3.json", "connections-23.1-sid.json", "connections-folders.json"] {
        std::fs::remove_file(conn.join(f)).unwrap();
    }
    let read = gui::sqldeveloper(&home.0);
    assert_eq!(read.hits.len(), 2);
    assert_eq!(target(named(&read.hits, "system")), (Engine::Oracle, "localhost", 1521, "orcl", "system"));
    let iaps = named(&read.hits, "IAPS as NPS");
    assert_eq!(target(iaps), (Engine::Oracle, "iaps-db.example.com", 1521, "IAPS", "nps"));
    assert_eq!(read.note.as_deref(), Some("passwords encrypted by SQL Developer"));
}

// ---------------------------------------------------------------------------
// DbVisualizer, SQuirreL, Beekeeper Studio
// ---------------------------------------------------------------------------

#[test]
fn dbvisualizer_old_and_new_settings() {
    let hits = gui::dbvis_parse(&text("dbvisualizer", "config70/dbvis.xml"));
    let names: Vec<&str> = hits.iter().map(|h| h.profile.name.as_str()).collect();
    assert_eq!(names, ["billing", "stage"], "Solr is skipped, and <Objects> lists no new ones");
    assert_eq!(target(&hits[0]), (Engine::Postgres, "localhost", 5432, "billing", "analyst"));
    assert_eq!(target(&hits[1]), (Engine::Postgres, "stage-db.corp.example", 5432, "release-0013.example.local", "analyst"));
    assert!(hits.iter().all(|h| h.profile.ssh.is_none() && h.profile.password.is_empty()));
    // DbVisualizer 23 keeps its settings in config232; the newest wins.
    let home = Home::new("dbvis");
    home.copy(&dir("dbvisualizer"), ".dbvis");
    assert_eq!(gui::dbvis_path(&home.0), home.0.join(".dbvis/config232/dbvis.xml"));
    let read = gui::others(&home.0);
    assert_eq!(read.hits.len(), 1);
    assert_eq!(target(&read.hits[0]), (Engine::Postgres, "localhost", 5432, "postgres", "pepper"));
}

#[test]
fn squirrel_aliases() {
    let hits = gui::squirrel_parse(&text("squirrel", "SQLAliases23.xml"));
    // SQLite is not one of Jnana's databases.
    assert_eq!(hits.len(), 2);
    let admin = named(&hits, "policy admin");
    assert_eq!(target(admin), (Engine::Postgres, "db", 5432, "policy", "admin"));
    assert_eq!(admin.profile.password, "fixture-pw");
    let reports = named(&hits, "reports");
    assert_eq!(target(reports), (Engine::MySql, "reports.example.com", 3306, "reports", "reader"));
    assert!(reports.profile.password.is_empty(), "an encrypted password is not the password");
}

#[test]
fn beekeeper_saved_connections() {
    let home = Home::new("beekeeper");
    let path = util::config_dir(&home.0).join("beekeeper-studio/app.db");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    rusqlite::Connection::open(&path).unwrap().execute_batch(&text("beekeeper", "app-db.sql")).unwrap();
    let read = gui::others(&home.0);
    let names: Vec<&str> = read.hits.iter().map(|h| h.profile.name.as_str()).collect();
    assert_eq!(names, ["Shop", "Blog", "Ledger", "Warehouse"], "SQLite is skipped");
    let shop = named(&read.hits, "Shop");
    assert_eq!(target(shop), (Engine::Postgres, "db.example.com", 5432, "shop", "app"));
    assert_eq!(shop.profile.group.as_deref(), Some("Production"));
    assert!(shop.profile.password.is_empty(), "encrypted by Beekeeper; not read");
    let blog = named(&read.hits, "Blog");
    assert_eq!(blog.profile.mark(), crate::EngineMark::MariaDb);
    assert_eq!((blog.profile.tls_mode, blog.profile.ca_cert.clone()), (TlsMode::VerifyFull, Some(PathBuf::from("/etc/ssl/blog-ca.pem"))));
    let ledger = named(&read.hits, "Ledger");
    assert_eq!(tunnel(ledger), Some(("inner.example.com", 22, "ops", SshAuth::KeyFile("/home/someone/.ssh/id_ed25519".into()))));
    let jump = &ledger.profile.ssh.as_ref().unwrap().jumps;
    assert_eq!(jump.iter().map(|j| (j.host.as_str(), j.port, j.user.as_str(), j.auth.clone())).collect::<Vec<_>>(), [("outer.example.com", 2200, "jump", SshAuth::Agent)]);
    assert_eq!(target(named(&read.hits, "Warehouse")).0, Engine::Postgres, "Redshift speaks PostgreSQL");
}

// ---------------------------------------------------------------------------
// pgAdmin 4
// ---------------------------------------------------------------------------

fn pgadmin(sql: &str) -> (Home, super::readers::Read) {
    let home = Home::new("pgadmin");
    let path = gui::pgadmin_path(&home.0);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    rusqlite::Connection::open(&path).unwrap().execute_batch(&text("pgadmin", sql)).unwrap();
    let read = gui::pgadmin(&home.0);
    (home, read)
}

#[test]
fn pgadmin_4_columns_and_groups() {
    let (_home, read) = pgadmin("pgadmin4-v4.sql");
    // A server set up by pg_service name has no host to show.
    assert_eq!(read.hits.len(), 2);
    let local = named(&read.hits, "local");
    assert_eq!(target(local), (Engine::Postgres, "localhost", 5432, "postgres", "postgres"));
    assert_eq!(local.profile.group, None, "the default group is no group");
    let orders = named(&read.hits, "orders");
    assert_eq!(target(orders), (Engine::Postgres, "orders-db.internal", 5433, "orders", "orders_ro"));
    assert_eq!(orders.profile.tls_mode, TlsMode::VerifyFull);
    assert_eq!(orders.profile.group.as_deref(), Some("Clients-EU"));
    assert_eq!(tunnel(orders), Some(("bastion.example.com", 2222, "ops", SshAuth::KeyFile("/home/someone/.ssh/id_rsa".into()))));
    assert_eq!(read.note.as_deref(), Some("passwords stay in pgAdmin; type them once"));
}

#[test]
fn pgadmin_8_connection_params() {
    let (_home, read) = pgadmin("pgadmin4-v8.sql");
    assert_eq!(read.hits.len(), 2);
    assert_eq!(named(&read.hits, "orderdb").profile.tls_mode, TlsMode::Prefer);
    let pay = named(&read.hits, "paymentdb");
    assert_eq!(pay.profile.tls_mode, TlsMode::Require);
    assert_eq!(tunnel(pay), Some(("jump.example.com", 22, "deploy", SshAuth::Password)));
    assert_eq!(read.note.as_deref(), Some("no passwords saved"));
}

// ---------------------------------------------------------------------------
// VS Code (SQLTools, Microsoft's PostgreSQL extension), Azure Data Studio
// ---------------------------------------------------------------------------

#[test]
fn sqltools_in_a_project() {
    let home = Home::new("sqltools");
    home.copy(&dir("vscode/project"), "code/booker");
    let read = gui::vscode(&home.0, &[home.0.join("code")]);
    let names: Vec<&str> = read.hits.iter().map(|h| h.profile.name.as_str()).collect();
    assert_eq!(names, ["Szakdoga", "dev", "prod", "behind bastion"], "SQLite is skipped");
    assert_eq!(read.hits[0].source.label, ".vscode in ~/code/booker (SQLTools)");
    assert_eq!(target(&read.hits[0]), (Engine::Postgres, "localhost", 50000, "AutoServiceDb", "postgres"));
    let dev = named(&read.hits, "dev");
    assert_eq!(target(dev), (Engine::MySql, "localhost", 3306, "Booker", "booker"));
    assert_eq!((dev.profile.password.as_str(), dev.profile.group.as_deref()), ("fixture-pw", Some("Library")));
    let prod = named(&read.hits, "prod");
    assert_eq!(target(prod), (Engine::Postgres, "db-booker.example.cloud", 26257, "booker", "booker"));
    assert_eq!(prod.profile.tls_mode, TlsMode::VerifyFull);
    let ssh = named(&read.hits, "behind bastion");
    assert_eq!(tunnel(ssh), Some(("bastion.example.com", 2222, "ops", SshAuth::KeyFile("/home/someone/.ssh/id_ed25519".into()))));
    // "ssh": "Disabled" with a leftover port is no tunnel.
    assert!(read.hits[0].profile.ssh.is_none());
}

#[test]
fn microsoft_postgresql_extension() {
    let hits = gui::vscode_parse(&text("vscode", "pgsql-extension/settings.json"), "VS Code").unwrap();
    assert_eq!(hits.len(), 2, "the extension's placeholder entry is skipped");
    let totem = named(&hits, "TotemDB");
    assert_eq!(target(totem), (Engine::Postgres, "127.0.0.1", 5432, "postgres", "postgres"));
    assert_eq!((totem.profile.group.clone(), totem.source.label.as_str()), (None, "VS Code (PostgreSQL)"));
    let hosted = named(&hits, "pg.example.host:1673, <default> (panel)");
    assert_eq!(target(hosted), (Engine::Postgres, "pg.example.host", 1673, "postgres", "panel"));
    assert_eq!((hosted.profile.tls_mode, hosted.profile.group.as_deref()), (TlsMode::Off, Some("Hosted DB")));
}

#[test]
fn azure_data_studio_groups() {
    let hits = gui::vscode_parse(&text("azure-data-studio", "settings.json"), "Azure Data Studio").unwrap();
    assert_eq!(hits.len(), 1, "SQL Server is skipped");
    assert_eq!(target(&hits[0]), (Engine::Postgres, "localhost", 4566, "dev", "root"));
    assert_eq!((hits[0].profile.name.as_str(), hits[0].profile.group.as_deref()), ("risingwave", Some("Data Hub")));
}

// ---------------------------------------------------------------------------
// DBeaver (data-sources.json as recent versions write it)
// ---------------------------------------------------------------------------

#[test]
fn dbeaver_project_files() {
    let creds = crate::import::dbeaver::credentials::Credentials::default();
    let (ok, no) = crate::import::dbeaver::connections::parse(&text("dbeaver", "project-24/.dbeaver/data-sources.json"), &creds).unwrap();
    assert_eq!(no.len(), 1, "SAP HANA");
    let olingo = ok.iter().find(|c| c.profile.name == "Olingo" && c.profile.engine == Engine::Postgres).unwrap();
    assert_eq!((olingo.profile.host.as_str(), olingo.profile.port, olingo.profile.database.as_str()), ("localhost", 5432, "Olingo"));
    assert!(ok.iter().any(|c| c.profile.engine == Engine::MySql));
    let (ok, _) = crate::import::dbeaver::connections::parse(&text("dbeaver", "mariadb-23/.dbeaver/data-sources.json"), &creds).unwrap();
    assert_eq!(ok.len(), 1);
    // DBeaver's driver id is "mariaDB", in that case.
    assert_eq!(ok[0].profile.mark(), crate::EngineMark::MariaDb);
    assert_eq!((ok[0].profile.host.as_str(), ok[0].profile.port), ("localhost", 3306));
}

// ---------------------------------------------------------------------------
// psql, pgcli, mysql, mycli, Oracle, usql
// ---------------------------------------------------------------------------

#[test]
fn pgpass_files() {
    assert!(cli::pgpass_parse("~/.pgpass", &text("libpq", "pgpass-commented")).is_empty(), "a line for any host names no server");
    let hits = cli::pgpass_parse("~/.pgpass", &text("libpq", "pgpass-hosts"));
    assert_eq!(hits.len(), 3);
    assert_eq!(target(&hits[0]), (Engine::Postgres, "db", 5432, "postgres", "postgres"));
    assert_eq!(hits[0].profile.password, "example");
    assert_eq!(target(&hits[1]), (Engine::Postgres, "reports.example.com", 6432, "reports", "reader"));
    assert_eq!(hits[1].profile.password, r"pa:ss\word");
    assert_eq!(hits[1].source.detail.as_deref(), Some("line 3"));
}

#[test]
fn pg_service_files() {
    assert!(cli::pg_service_parse(&text("libpq", "pg_service.conf.sample")).is_empty());
    let hits = cli::pg_service_parse(&text("libpq", "pg_service.conf"));
    let names: Vec<&str> = hits.iter().map(|h| h.profile.name.as_str()).collect();
    assert_eq!(names, ["meta", "pg-test", "pg-ha"], "the unrendered template is skipped");
    assert_eq!(target(&hits[0]), (Engine::Postgres, "127.0.0.1", 5432, "meta", "dbuser_dba"));
    assert_eq!(hits[1].profile.tls_mode, TlsMode::Require);
    assert_eq!((hits[2].profile.host.as_str(), hits[2].profile.port), ("10.0.0.11", 5432), "the first of several hosts");
}

#[test]
fn pgcli_aliases() {
    let hits = cli::pgcli_parse(&text("pgcli", "config"));
    assert_eq!(hits.len(), 2);
    assert_eq!(target(named(&hits, "local")), (Engine::Postgres, "localhost", 5432, "shop", "jnana"));
    let w = named(&hits, "warehouse");
    assert_eq!(target(w), (Engine::Postgres, "dw.example.com", 5439, "warehouse", "analyst"));
    assert_eq!((w.profile.password.as_str(), w.profile.tls_mode), ("fixture-pw", TlsMode::Require));
}

#[test]
fn my_cnf_files() {
    let one = |f: &str| {
        let hits = cli::my_cnf_parse("~/.my.cnf", &text("mysql", f), false);
        assert_eq!(hits.len(), 1, "{f}");
        hits.into_iter().next().unwrap()
    };
    let docker = one("my.cnf-docker");
    assert_eq!(target(&docker), (Engine::MySql, "mariadb", 3306, "", "root"));
    assert_eq!((docker.profile.password.as_str(), docker.profile.tls_mode), ("fixture-pw", TlsMode::Off));
    assert_eq!(target(&one("my.cnf-spaces")), (Engine::MySql, "db", 3306, "", "webapp"));
    assert_eq!(one("my.cnf-commented").profile.password, "fixture-pw");
    let quoted = one("my.cnf-quoted");
    assert_eq!((quoted.profile.host.as_str(), quoted.profile.password.as_str()), ("localhost", "fixture-pw"));
}

#[test]
fn mycli_aliases() {
    let home = Home::new("mycli");
    std::fs::copy(dir("mycli").join("myclirc"), home.0.join(".myclirc")).unwrap();
    let read = cli::mysql(&home.0, &Default::default());
    assert_eq!(read.hits.len(), 1);
    let s = &read.hits[0];
    assert_eq!(target(s), (Engine::MySql, "staging-db.example.com", 3307, "shop", "app"));
    assert_eq!((s.profile.name.as_str(), s.profile.password.as_str()), ("staging", "fixture@pw"));
}

#[test]
fn tnsnames_files() {
    let aliases = |f: &str| crate::tns::aliases(Some(&dir("oracle").join("tns").join(f)));
    let home = Home::new("tns");
    let xe = aliases("tnsnames-comments.ora");
    assert_eq!(xe.len(), 1);
    let h = cli::tns_hit(&home.0, &xe[0]);
    assert_eq!(target(&h), (Engine::Oracle, "127.0.0.1", 1521, "XE", ""));
    let cloud = aliases("tnsnames-cloud.ora");
    assert_eq!(cloud.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["db2019_high", "db2019_low"]);
    let h = cli::tns_hit(&home.0, &cloud[0]);
    assert_eq!((h.profile.host.as_str(), h.profile.port, h.profile.tls_mode), ("adb.eu-frankfurt-1.oraclecloud.com", 1522, TlsMode::Require));
    assert_eq!(h.profile.database, "abc123_db2019_high.adwc.oraclecloud.com");
    assert_eq!(aliases("tnsnames-two.ora").len(), 2);
}

#[test]
fn sqlcl_saved_alias() {
    let d = dir("oracle").join("sqlcl/GtwIzFBsHl9cs-kA1_BFug");
    let hits = cli::sqlcl_parse(&d, &std::fs::read_to_string(d.join("dbtools.properties")).unwrap());
    assert_eq!(hits.len(), 1);
    let p = &hits[0].profile;
    assert_eq!(p.engine_settings.oracle.connect_by, crate::OracleConnectBy::Tns("DAMPN01.EXAMPLE.NET".into()));
    assert_eq!((p.user.as_str(), p.name.as_str()), ("amp", "DAMPN01"));
}

#[test]
fn usql_files() {
    let hits = cli::usqlpass_parse(&text("usql", "usqlpass"));
    assert_eq!(hits.len(), 1, "only the line that names a host");
    assert_eq!(target(&hits[0]), (Engine::Postgres, "db.example.com", 5432, "postgres", "app"), "no database: the default");
    let hits = cli::usql_config_parse(&text("usql", "config.yaml"));
    let names: Vec<&str> = hits.iter().map(|h| h.profile.name.as_str()).collect();
    assert_eq!(names, ["ora", "ora-prod", "mym", "ore", "pgs", "pgx"]);
    assert_eq!(target(named(&hits, "ora")), (Engine::Oracle, "localhost", 1521, "free", "system"));
    assert!(named(&hits, "ora-prod").profile.password.is_empty(), "password_command is not run");
    assert_eq!(target(named(&hits, "ore")), (Engine::Oracle, "localhost", 1522, "db1", "system"));
}
