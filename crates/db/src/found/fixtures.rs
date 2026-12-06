//! Each reader on real-world settings files: copies of files people
//! published (sanitized, see the README next to each client's fixtures
//! under `tests/fixtures/clients/`), in every layout found. Unlike
//! `tests.rs`, whose inputs were written for the reader, these pin down what
//! the tools themselves write.

use std::path::{Path, PathBuf};

use super::readers::{Hit, cli, gui, util};
use super::*;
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

    fn write(&self, rel: &str, text: &str) -> PathBuf {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
        p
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
    assert_eq!(read.note.as_deref(), Some("passwords in keyring"));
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
    assert_eq!(target(named(&hits, "campus (production)")), (Engine::MySql, "198.51.100.32", 3306, "", ""));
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
