use std::path::{Path, PathBuf};

use aes::cipher::{BlockEncryptMut, KeyIvInit, block_padding::Pkcs7};

use super::credentials::KEY;
use super::*;
use crate::{Engine, Environment, OracleConnectBy, SshAuth, TlsMode};

/// A fresh folder under the temp dir, removed on drop.
struct Dir(PathBuf);

impl Dir {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!("jnana-dbeaver-{tag}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&p).unwrap();
        Dir(p)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn encrypt(plain: &str) -> Vec<u8> {
    let iv = [7u8; 16];
    let mut buf = plain.as_bytes().to_vec();
    let len = buf.len();
    buf.resize(len + 16, 0);
    let ct = cbc::Encryptor::<aes::Aes128>::new_from_slices(&KEY, &iv).unwrap().encrypt_padded_mut::<Pkcs7>(&mut buf, len).unwrap().to_vec();
    [iv.to_vec(), ct].concat()
}

const DATA_SOURCES: &str = r#"{
  "folders": {"Shop": {}, "Billing": {}},
  "connection-types": {
    "prod": {"name": "Production", "auto-commit": false, "confirm-execute": true},
    "qa-env": {"name": "QA", "auto-commit": true}
  },
  "connections": {
    "postgres-jdbc-1": {
      "provider": "postgresql", "driver": "postgres-jdbc", "name": "shop-prod", "folder": "Shop",
      "save-password": true, "read-only": true,
      "configuration": {
        "host": "db1.shop.internal", "port": "5432", "database": "shop", "type": "prod",
        "auth-model": "native",
        "bootstrap": {"autocommit": false, "defaultCatalog": "shop", "defaultSchema": "public",
                      "query": ["SET statement_timeout = '30s'", "set search_path to public;"]},
        "handlers": {
          "ssh_tunnel": {"type": "TUNNEL", "enabled": true, "save-password": true,
            "properties": {"host": "bastion.example.net", "port": 2222, "authType": "PASSWORD",
                           "jumpServer.count": "1", "jumpServer0.host": "jump.example.net", "jumpServer0.port": "22",
                           "jumpServer0.user": "ops", "jumpServer0.authType": "AGENT"}},
          "postgre_ssl": {"type": "CONFIG", "enabled": true, "properties": {"ssl.sslMode": "verify-full", "ssl.ca.cert": "/etc/ca.pem"}}
        }
      }
    },
    "mariaDB-2": {
      "provider": "mysql", "driver": "mariaDB", "name": "shop-staging", "folder": "Shop",
      "configuration": {"configurationType": "URL", "url": "jdbc:mariadb://db-staging:3307/shop", "type": "qa-env",
                        "auth-properties": {"userName": "jnana"}}
    },
    "oracle-3": {
      "provider": "oracle", "driver": "oracle_thin", "name": "billing-ora", "folder": "Billing",
      "configuration": {"host": "ora-bill", "port": "1521", "database": "BILL", "type": "prod",
                        "provider-properties": {"@dbeaver-sid-service@": "SID"}}
    },
    "postgres-jdbc-4": {
      "provider": "postgresql", "driver": "postgres-jdbc", "name": "billing-aws",
      "configuration": {"host": "billing.rds.amazonaws.com", "port": "5432", "database": "billing", "auth-model": "postgres_iam_simple",
        "handlers": {"k8s_proxy": {"type": "TUNNEL", "enabled": true, "properties": {}}}}
    },
    "sqlite-5": {
      "provider": "sqlite", "driver": "sqlite_jdbc", "name": "events.db",
      "configuration": {"database": "/home/u/data/events.db"}
    }
  }
}"#;

const CREDS: &str = r##"{
  "postgres-jdbc-1": {"#connection": {"user": "shop_ro", "password": "s3cret"}, "network/ssh_tunnel": {"user": "ravi", "password": "sshpw"}},
  "mariaDB-2": {"#connection": {"user": "", "password": "mpw"}}
}"##;

/// DBeaverData/workspace6/General with connections, credentials and scripts.
fn workspace(dir: &Path, creds: Option<Vec<u8>>) -> PathBuf {
    let data = dir.join("DBeaverData");
    let general = data.join("workspace6/General");
    let meta = general.join(".dbeaver");
    std::fs::create_dir_all(&meta).unwrap();
    std::fs::write(meta.join("data-sources.json"), DATA_SOURCES).unwrap();
    if let Some(c) = creds {
        std::fs::write(meta.join("credentials-config.json"), c).unwrap();
    }
    std::fs::write(
        meta.join("project-metadata.json"),
        r#"{"resources": {"Scripts/monthly_close.sql": {"default-datasource": "postgres-jdbc-1"}}}"#,
    )
    .unwrap();
    std::fs::create_dir_all(general.join("Scripts/reports")).unwrap();
    std::fs::write(general.join("Scripts/monthly_close.sql"), "select * from orders;").unwrap();
    std::fs::write(general.join("Scripts/reports/refunds.sql"), "select * from refunds;").unwrap();
    std::fs::write(general.join("Scripts/notes.txt"), "not sql").unwrap();
    data
}

fn by_name<'a>(found: &'a Found, name: &str) -> &'a Imported {
    found.connections.iter().find(|c| c.profile.name == name).unwrap_or_else(|| panic!("no {name}"))
}

#[test]
fn credentials_round_trip_with_the_shared_key() {
    let text = credentials::decrypt(&encrypt(CREDS)).unwrap();
    assert_eq!(text, CREDS);
    assert_eq!(credentials::decrypt(b"short"), None);
    assert_eq!(credentials::decrypt(&[1u8; 48]), None);
}

#[test]
fn opens_dbeaver_data_and_its_newest_workspace() {
    let d = Dir::new("open");
    let data = workspace(&d.0, Some(encrypt(CREDS)));
    let ws = locate::open(&data).unwrap();
    assert_eq!(ws.projects.len(), 1);
    assert_eq!(ws.projects[0].name, "General");
    // The workspace, the project, .dbeaver and the file itself open too.
    for p in [data.join("workspace6"), data.join("workspace6/General"), data.join("workspace6/General/.dbeaver"), data.join("workspace6/General/.dbeaver/data-sources.json")] {
        let ws = locate::open(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        assert!(ws.projects[0].dir.ends_with("General"), "{}", p.display());
    }
    assert!(locate::open(&d.0.join("nothing")).is_err());
    assert!(locate::open(&d.0).is_err());
}

#[test]
fn find_reports_where_it_looked() {
    let d = Dir::new("find");
    let data = workspace(&d.0, None);
    let places = vec![
        Place { path: d.0.join("missing/DBeaverData"), label: "Installed from a package" },
        Place { path: data.clone(), label: "Flatpak" },
    ];
    let (ws, looked) = locate::find(&places);
    assert_eq!(ws.unwrap().root, data);
    assert_eq!(looked.iter().map(|l| l.found).collect::<Vec<_>>(), [false, true]);
}

#[test]
fn reads_connections_as_profiles() {
    let d = Dir::new("read");
    let ws = locate::open(&workspace(&d.0, Some(encrypt(CREDS)))).unwrap();
    let found = read(&ws);
    assert!(found.passwords_readable);
    assert_eq!(found.connections.len(), 4);
    assert_eq!(found.with_password(), 2);

    let prod = by_name(&found, "shop-prod");
    let p = &prod.profile;
    assert_eq!((p.engine, p.host.as_str(), p.port, p.database.as_str()), (Engine::Postgres, "db1.shop.internal", 5432, "shop"));
    assert_eq!((p.user.as_str(), p.password.as_str()), ("shop_ro", "s3cret"));
    assert_eq!(p.environment, Some(Environment::Production));
    assert!(p.confirm_commits && p.read_only);
    assert_eq!(p.session_sql, "SET statement_timeout = '30s';\nset search_path to public;");
    assert_eq!(prod.open_in, Some(("shop".into(), Some("public".into()))));
    assert_eq!(prod.folder.as_deref(), Some("Shop"));
    assert_eq!(prod.project, "General");
    // Phase 11f: the folder is the group, the default schema is Opens in.
    assert_eq!((p.group.as_deref(), p.opens_in.as_deref()), (Some("Shop"), Some("public")));
    assert_eq!(p.password_source, crate::PasswordSource::Keychain);
    assert_eq!(p.tls_mode, TlsMode::VerifyFull);
    assert_eq!(p.ca_cert.as_deref(), Some(Path::new("/etc/ca.pem")));
    let ssh = p.ssh.as_ref().unwrap();
    assert_eq!((ssh.host.as_str(), ssh.port, ssh.user.as_str()), ("bastion.example.net", 2222, "ravi"));
    assert_eq!((&ssh.auth, ssh.secret.as_str()), (&SshAuth::Password, "sshpw"));
    assert_eq!(ssh.jumps.len(), 1);
    assert_eq!((ssh.jumps[0].host.as_str(), ssh.jumps[0].user.as_str()), ("jump.example.net", "ops"));
    assert!(prod.brings.contains(&"SSH") && prod.brings.contains(&"Setup SQL"));
    assert!(prod.needs_you.is_empty());

    let maria = by_name(&found, "shop-staging");
    let m = &maria.profile;
    assert_eq!((m.engine, m.host.as_str(), m.port, m.database.as_str()), (Engine::MySql, "db-staging", 3307, "shop"));
    assert_eq!((m.user.as_str(), m.password.as_str()), ("jnana", "mpw"));
    assert_eq!(m.environment, Some(Environment::Staging));
    assert!(!m.confirm_commits);

    let ora = by_name(&found, "billing-ora");
    assert_eq!(ora.profile.engine_settings.oracle.connect_by, OracleConnectBy::Sid);
    assert_eq!(ora.profile.database, "BILL");
    assert!(ora.profile.password.is_empty());
    assert_eq!(ora.profile.password_source, crate::PasswordSource::AskEachTime, "no password: Jnana asks");

    let aws = by_name(&found, "billing-aws");
    assert_eq!(aws.needs_you.len(), 2, "{:?}", aws.needs_you);
    assert!(aws.needs_you[0].contains("AWS IAM"));
    assert!(aws.needs_you[1].contains("Kubernetes"));
    // dev by default.
    assert_eq!(aws.profile.environment, Some(Environment::Development));

    assert_eq!(found.unsupported.len(), 1);
    assert_eq!((found.unsupported[0].kind.as_str(), found.unsupported[0].location.as_str()), ("SQLite", "/home/u/data/events.db"));
}

#[test]
fn master_password_keeps_the_import_without_passwords() {
    let d = Dir::new("master");
    let ws = locate::open(&workspace(&d.0, Some(vec![9u8; 64]))).unwrap();
    let found = read(&ws);
    assert!(!found.passwords_readable);
    assert_eq!(found.connections.len(), 4);
    assert_eq!(found.with_password(), 0);
    assert!(found.notes.iter().any(|n| n.contains("master password")), "{:?}", found.notes);
}

#[test]
fn scripts_come_with_their_connection() {
    let d = Dir::new("scripts");
    let ws = locate::open(&workspace(&d.0, None)).unwrap();
    let found = read(&ws);
    let names: Vec<_> = found.scripts.iter().map(|s| (s.relative.to_string_lossy().replace('\\', "/"), s.connection.clone())).collect();
    assert_eq!(
        names,
        [("monthly_close.sql".to_string(), Some("postgres-jdbc-1".to_string())), ("reports/refunds.sql".to_string(), None)]
    );
}

#[test]
fn custom_connection_types_map_by_name() {
    let env = connections::environment_for_tests;
    assert_eq!(env("prod", None), Some(Environment::Production));
    assert_eq!(env("test", None), Some(Environment::Staging));
    assert_eq!(env("dev", None), Some(Environment::Development));
    assert_eq!(env("custom-1", Some("UAT")), Some(Environment::Staging));
    assert_eq!(env("custom-2", Some("Live reporting")), Some(Environment::Production));
    assert_eq!(env("custom-3", Some("Local box")), Some(Environment::Local));
    assert_eq!(env("custom-4", Some("Analytics")), None);
}

// ---------------------------------------------------------------------------
// The import plan (phase 11d)
// ---------------------------------------------------------------------------

fn imported_conn(id: &str, host: &str, env: Option<Environment>) -> Imported {
    let mut p = crate::ConnectionProfile::new(Engine::Postgres);
    p.host = host.into();
    p.database = "shop".into();
    p.user = "app".into();
    p.environment = env;
    Imported {
        project: "General".into(),
        dbeaver_id: id.into(),
        folder: None,
        description: String::new(),
        profile: p,
        open_in: None,
        brings: Vec::new(),
        needs_you: Vec::new(),
    }
}

#[test]
fn statements_keep_their_lines() {
    let dir = Dir::new("statements");
    let path = dir.0.join("report.sql");
    std::fs::write(&path, "-- monthly\nselect 1;\n\nselect *\n  from orders;\n").unwrap();
    let script = Script { path: path.clone(), relative: "report.sql".into(), connection: None, modified: None, bytes: 0 };
    let s = statements_as(&script, Engine::Postgres);
    assert_eq!(s.iter().map(|(_, l)| *l).collect::<Vec<_>>(), [2, 4], "{s:?}");
    assert!(s[1].0.starts_with("select *"));
    assert_eq!(statements(&script).len(), 2);
    let missing = Script { path: dir.0.join("gone.sql"), ..script };
    assert!(statements(&missing).is_empty());
}

#[test]
fn plan_marks_what_jnana_has_and_maps_environments() {
    let dir = Dir::new("plan");
    let path = dir.0.join("a.sql");
    std::fs::write(&path, "select 1;\nselect 2;\n").unwrap();
    let found = Found {
        connections: vec![
            imported_conn("pg-1", "db1.internal", Some(Environment::Staging)),
            imported_conn("pg-2", "db2.internal", None),
            imported_conn("pg-3", "localhost", None),
        ],
        scripts: vec![Script { path, relative: "a.sql".into(), connection: Some("pg-1".into()), modified: None, bytes: 20 }],
        ..Found::default()
    };
    let mut mine = found.connections[1].profile.clone();
    mine.id = uuid::Uuid::new_v4();
    mine.host = "DB2.internal".into();
    let rows = plan(&found, std::slice::from_ref(&mine));
    assert_eq!((rows[0].scripts, rows[0].statements, rows[0].environment, rows[0].existing), (1, 2, Environment::Staging, None));
    assert_eq!(rows[1].existing, Some(mine.id), "same key: already in Jnana");
    assert_eq!(rows[1].environment, Environment::Development);
    assert_eq!(rows[2].environment, Environment::Local);
    assert_eq!(rows[0].key, crate::found::key(&found.connections[0].profile));
}

#[test]
fn a_port_typed_into_the_host_box_is_split_off() {
    // As DBeaver saves it when the port was typed into Host too: its URL then
    // reads @//10.13.225.3:1521:1521/podimpl and the driver uses the first port.
    let text = r#"{"connections": {
        "oracle_thin-1": {"provider": "oracle", "driver": "oracle_thin", "name": "PODIMPL",
            "configuration": {"host": "10.13.225.3:1522", "port": "1521", "database": "podimpl",
                "url": "jdbc:oracle:thin:@//10.13.225.3:1522:1521/podimpl", "configurationType": "MANUAL"}},
        "postgres-jdbc-1": {"provider": "postgresql", "driver": "postgres-jdbc", "name": "v6",
            "configuration": {"host": "fe80::1", "port": "5432", "database": "shop", "configurationType": "MANUAL"}}
    }}"#;
    let (ok, _) = connections::parse(text, &super::credentials::Credentials::default()).unwrap();
    let ora = ok.iter().find(|i| i.profile.name == "PODIMPL").unwrap();
    assert_eq!((ora.profile.host.as_str(), ora.profile.port, ora.profile.database.as_str()), ("10.13.225.3", 1522, "podimpl"));
    let v6 = ok.iter().find(|i| i.profile.name == "v6").unwrap();
    assert_eq!((v6.profile.host.as_str(), v6.profile.port), ("fe80::1", 5432), "an IPv6 address keeps its colons");
}
