//! Each reader from a fixture under a temp folder standing in for the home
//! folder; nothing here touches the real home, Docker or the network.

use std::path::{Path, PathBuf};

use super::readers::{Hit, cli, files, gui, local, util};
use super::scan::Merge;
use super::*;
use crate::connect::{ConnectError, ConnectErrorKind, Stage};
use crate::{Engine, Environment, OracleConnectBy, SshAuth, SshTunnel, TlsMode};

/// A fresh folder under the temp dir, removed on drop.
struct Home(PathBuf);

impl Home {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!("jnana-found-{tag}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&p).unwrap();
        Home(p)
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

fn targets(hits: &[Hit]) -> Vec<String> {
    hits.iter().map(|h| key(&h.profile)).collect()
}

// ---------------------------------------------------------------------------
// Keys, places, saved origins
// ---------------------------------------------------------------------------

#[test]
fn keys_treat_loopback_alike_and_keep_case_where_the_engine_does() {
    let mut a = ConnectionProfile::new(Engine::Postgres);
    a.host = "LocalHost".into();
    a.database = "shop".into();
    a.user = "jnana".into();
    let mut b = a.clone();
    b.host = "127.0.0.1".into();
    assert_eq!(key(&a), key(&b));
    assert_eq!(key(&a), "postgres://jnana@localhost:5432/shop");
    // PostgreSQL names keep their case (phase 15a).
    let mut upper = a.clone();
    upper.database = "Shop".into();
    upper.user = "Jnana".into();
    assert_eq!(key(&upper), "postgres://Jnana@localhost:5432/Shop");
    let mut c = b.clone();
    c.port = 5433;
    assert_ne!(key(&b), key(&c));
    // Through a tunnel, localhost is the bastion's own.
    let mut d = b.clone();
    d.ssh = Some(SshTunnel::new("bastion.example.net", "ops"));
    assert_ne!(key(&b), key(&d));
    assert!(key(&d).contains("bastion.example.net"));
    // A TNS alias without a service keys by the alias.
    let mut t = ConnectionProfile::new(Engine::Oracle);
    t.database.clear();
    t.engine_settings.oracle.connect_by = OracleConnectBy::Tns("BILL".into());
    assert!(key(&t).ends_with("/tns:bill"), "{}", key(&t));
}

fn at(engine: Engine, host: &str, user: &str, database: &str) -> ConnectionProfile {
    let mut p = ConnectionProfile::new(engine);
    p.host = host.into();
    p.user = user.into();
    p.database = database.into();
    p
}

#[test]
fn same_target_loopback_and_host_case() {
    let pg = Engine::Postgres;
    let base = at(pg, "localhost", "jnana", "shop");
    for host in ["127.0.0.1", "::1", "[::1]", "0.0.0.0", "host.docker.internal", "LocalHost", "127.0.1.1", ""] {
        assert!(same_target(&base, &at(pg, host, "jnana", "shop")), "{host}");
    }
    assert!(same_target(&at(pg, "DB.Example.COM", "jnana", "shop"), &at(pg, "db.example.com", "jnana", "shop")));
    assert!(!same_target(&base, &at(pg, "db.example.com", "jnana", "shop")));
}

#[test]
fn same_target_case_follows_the_engine() {
    // Oracle ignores case in unquoted users and services; a quoted one keeps it.
    let o = Engine::Oracle;
    assert!(same_target(&at(o, "localhost", "APP", "FREEPDB1"), &at(o, "localhost", "app", "freepdb1")));
    assert!(case_only_match(&at(o, "localhost", "APP", "FREEPDB1"), &at(o, "localhost", "app", "FREEPDB1")));
    assert!(!case_only_match(&at(o, "localhost", "app", "FREEPDB1"), &at(o, "127.0.0.1", "app", "FREEPDB1")), "the host, not case");
    assert!(!same_target(&at(o, "localhost", "\"App\"", "FREEPDB1"), &at(o, "localhost", "\"APP\"", "FREEPDB1")));
    // PostgreSQL and MySQL compare exactly.
    let pg = Engine::Postgres;
    assert!(!same_target(&at(pg, "localhost", "App", "shop"), &at(pg, "localhost", "app", "shop")));
    assert!(!case_only_match(&at(pg, "localhost", "App", "shop"), &at(pg, "localhost", "app", "shop")));
    let my = Engine::MySql;
    assert!(!same_target(&at(my, "localhost", "jnana", "Shop"), &at(my, "localhost", "jnana", "shop")));
    // A proxy user is not the user it proxies through.
    assert!(!same_target(&at(o, "localhost", "A[B]", "FREEPDB1"), &at(o, "localhost", "A", "FREEPDB1")));
    assert!(same_target(&at(o, "localhost", "A[B]", "FREEPDB1"), &at(o, "localhost", "a[b]", "FREEPDB1")));
}

#[test]
fn same_target_ssh_tns_and_what_does_not_count() {
    let pg = Engine::Postgres;
    let direct = at(pg, "localhost", "jnana", "shop");
    let mut tunnel = direct.clone();
    tunnel.ssh = Some(SshTunnel::new("bastion.example.net", "ops"));
    assert!(!same_target(&direct, &tunnel), "localhost on a bastion is not this computer");
    // A TNS alias with its host, port and service filled is that target;
    // without them, only the alias.
    let o = Engine::Oracle;
    let service = at(o, "ora-bill", "bill", "BILL");
    let mut resolved = service.clone();
    resolved.engine_settings.oracle.connect_by = OracleConnectBy::Tns("BILL".into());
    assert!(same_target(&service, &resolved));
    let mut alias_only = at(o, "", "bill", "");
    alias_only.engine_settings.oracle.connect_by = OracleConnectBy::Tns("bill".into());
    assert!(!same_target(&service, &alias_only));
    let mut alias_upper = alias_only.clone();
    alias_upper.engine_settings.oracle.connect_by = OracleConnectBy::Tns("BILL".into());
    assert!(same_target(&alias_only, &alias_upper));
    // The password and the name don't matter; engine, port and user do.
    let mut other = direct.clone();
    other.password = "secret".into();
    other.name = "Local shop".into();
    other.id = uuid::Uuid::new_v4();
    assert!(same_target(&direct, &other));
    let mut port = direct.clone();
    port.port = 5433;
    assert!(!same_target(&direct, &port));
    assert!(!same_target(&direct, &at(pg, "localhost", "postgres", "shop")));
    let mut my = at(Engine::MySql, "localhost", "jnana", "shop");
    my.port = direct.port;
    assert!(!same_target(&direct, &my));
}

/// A private address behind one jump host is another server behind another:
/// every hop's host and port is part of the target, who signs in is not.
#[test]
fn the_way_there_is_part_of_the_target() {
    let through = |jump: &str, port: u16, user: &str, last: &str| {
        let mut p = at(Engine::Postgres, "10.0.0.5", "jnana", "shop");
        let mut tunnel = SshTunnel::new("gate.internal.example", last);
        let hop = crate::SshHop { host: jump.into(), port, port_given: None, user: user.into(), auth: SshAuth::Agent, secret: String::new() };
        tunnel.jumps.push(hop);
        p.ssh = Some(tunnel);
        p
    };
    let one = through("jump-a.example.net", 22, "ann", "ops");
    assert!(same_target(&one, &through("JUMP-A.example.net", 22, "ann", "ops")));
    // ops and root on one bastion are one.
    assert!(same_target(&one, &through("jump-a.example.net", 22, "bob", "root")));
    for other in [through("jump-b.example.net", 22, "ann", "ops"), through("jump-a.example.net", 2222, "ann", "ops")] {
        assert!(!same_target(&one, &other), "{}", key(&other));
    }
    let direct = at(Engine::Postgres, "10.0.0.5", "jnana", "shop");
    assert!(!same_target(&one, &direct), "through a jump host isn't directly");
}

/// A ProxyCommand may hold a secret: only the program's name and the host it
/// reaches are part of the way.
#[test]
fn a_programs_arguments_are_no_part_of_the_way() {
    let way = |command: &str, host: &str| {
        let home = Home::new("way-program");
        home.write(".ssh/config", &format!("Host gate\n  HostName {host}\n  ProxyCommand {command}\n"));
        let mut p = at(Engine::Postgres, "10.0.0.5", "jnana", "shop");
        p.ssh = Some(SshTunnel::new("gate", "ops"));
        super::key_in(&p, Some(&home.0))
    };
    let one = way("/usr/bin/sshpass -p first ssh -W %h:%p hop", "gate.example.net");
    assert_eq!(one, way("sshpass -p second ssh -W %h:%p hop", "gate.example.net"));
    assert_ne!(one, way("sshpass -p first ssh -W %h:%p hop", "other.example.net"));
    assert_ne!(one, way("connect-proxy %h %p", "gate.example.net"));
    // The bastion of `ssh -W` is: another one is another way.
    assert_ne!(one, way("sshpass -p first ssh -W %h:%p other-hop", "gate.example.net"));
    assert_eq!(one, way("sshpass -p first ssh -p 2200 -W %h:%p ann@HOP", "gate.example.net"));
    // Options standing together, or with their value on them.
    assert_eq!(one, way("sshpass -p first ssh -qW %h:%p hop", "gate.example.net"));
    assert_eq!(one, way("sshpass -p first ssh -p2200 -W%h:%p -q hop", "gate.example.net"));
}

#[test]
fn tls_is_not_identity_but_differs() {
    let pg = Engine::Postgres;
    let a = at(pg, "db.example.com", "jnana", "shop");
    let mut b = a.clone();
    b.tls_mode = TlsMode::VerifyFull;
    assert!(same_target(&a, &b));
    assert!(tls_differs(&a, &b), "mode");
    let mut c = a.clone();
    c.ca_cert = Some("/etc/ssl/ca.pem".into());
    assert!(tls_differs(&a, &c), "CA");
    let mut d = a.clone();
    d.client_cert = Some("/etc/ssl/me.pem".into());
    d.client_key = Some("/etc/ssl/me.key".into());
    assert!(tls_differs(&a, &d), "client certificate");
    assert!(!tls_differs(&a, &a.clone()));
    // Oracle's Prefer is plain TCP, as Off.
    let mut o1 = at(Engine::Oracle, "ora", "app", "FREEPDB1");
    o1.tls_mode = TlsMode::Prefer;
    let mut o2 = o1.clone();
    o2.tls_mode = TlsMode::Off;
    assert!(!tls_differs(&o1, &o2));
}

#[test]
fn a_stored_old_key_is_recomputed_on_load() {
    // Saved before phase 15a: everything lower-cased, and the host edited
    // since (E5).
    let id = uuid::Uuid::new_v4();
    let json = format!(
        r#"{{"id": "{id}", "engine": "Postgres", "host": "pg2.example.com", "port": 5432, "database": "Shop", "user": "App",
            "origin": {{"key": "postgres://app@pg1.example.com:5432/shop", "imported_at": {{"secs_since_epoch": 0, "nanos_since_epoch": 0}}}}}}"#
    );
    let p: ConnectionProfile = serde_json::from_str(&json).unwrap();
    let candidate = at(Engine::Postgres, "PG2.example.com", "App", "Shop");
    assert_eq!(p.origin.as_ref().unwrap().key, key(&candidate));
    assert!(same_target(&p, &candidate));
    assert!(p.also_in.is_none(), "old files have no also_in");
    // A user's own profile with places found elsewhere round-trips.
    let mut mine = at(Engine::Postgres, "localhost", "jnana", "shop");
    mine.also_in = Some(AlsoIn {
        sources: vec![SourceRef { place: "other", label: "SQL Developer".into(), detail: None, has_password: false }],
        scripts: 2,
        history: 5,
    });
    let back: ConnectionProfile = serde_json::from_str(&serde_json::to_string(&mine).unwrap()).unwrap();
    assert_eq!(back.also_in, mine.also_in);
    assert!(back.origin.is_none());
}

#[test]
fn places_follow_the_board() {
    let opts = ScanOptions::new(PathBuf::from("/home/someone"));
    let ps = places(&opts);
    if cfg!(target_os = "linux") {
        let ids: Vec<&str> = ps.iter().map(|p| p.id).collect();
        assert_eq!(
            ids,
            [
                "dbeaver", "jetbrains", "pgadmin", "workbench", "sqldeveloper", "gui_others", "vscode", "pg", "mysql", "oracle", "usql",
                "shell_history", "projects", "env", "docker", "ports", "ssh"
            ]
        );
    }
    // Groups never go back.
    let groups: Vec<PlaceGroup> = ps.iter().map(|p| p.group).collect();
    let rank = |g: &PlaceGroup| [PlaceGroup::SqlClients, PlaceGroup::CommandLine, PlaceGroup::YourFiles, PlaceGroup::RunningHere].iter().position(|x| x == g);
    assert!(groups.windows(2).all(|w| rank(&w[0]) <= rank(&w[1])));
    let switchable: Vec<&str> = ps.iter().filter(|p| p.switchable).map(|p| p.id).collect();
    assert_eq!(switchable, ["shell_history", "projects"]);
    assert_eq!(opts.project_dirs, default_project_dirs(Path::new("/home/someone")));
    assert!(ps.iter().find(|p| p.id == "pg").unwrap().paths.contains(&PathBuf::from("/home/someone/.pgpass")) || !cfg!(unix));
}

#[test]
fn profiles_keep_their_origin_and_old_ones_load() {
    let old = r#"{"id":"6f1c3b1e-1111-4a3c-9d9f-0123456789ab","name":"shop","engine":"Postgres","host":"localhost"}"#;
    let p: ConnectionProfile = serde_json::from_str(old).unwrap();
    assert!(p.origin.is_none());
    assert!(!serde_json::to_string(&p).unwrap().contains("origin"), "no origin, nothing written");
    let mut p = p;
    let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_000);
    p.origin = Some(Origin {
        key: key(&p),
        sources: vec![SourceRef { place: "dbeaver", label: "DBeaver".into(), detail: Some("SSH through bastion".into()), has_password: true }],
        imported_at: at,
        last_sign_in: Some((SignInKind::Refused, at)),
        scripts: 3,
        history: 12,
    });
    let json = serde_json::to_string(&p).unwrap();
    let back: ConnectionProfile = serde_json::from_str(&json).unwrap();
    assert_eq!(back.origin, p.origin);
    // An origin changes nothing about how it connects.
    let mut bare = p.clone();
    bare.origin = None;
    assert!(p.connect_settings_eq(&bare));
    // A place that no longer exists reads as "other".
    let s: SourceRef = serde_json::from_str(r#"{"place":"gone","label":"Gone"}"#).unwrap();
    assert_eq!((s.place, s.has_password, s.detail), ("other", false, None));
}

#[test]
fn sign_in_kinds_round_trip() {
    let p = ConnectionProfile::new(Engine::MySql);
    for s in [
        SignIn::Untried,
        SignIn::Ok { user: "root".into(), server: "MySQL 8.4".into() },
        SignIn::NoPassword,
        SignIn::Refused { message: "Access denied".into(), server: None },
        SignIn::Unreachable { message: "x".into() },
        SignIn::NeedsYou { what: "y".into() },
    ] {
        assert_eq!(s.kind().to_sign_in(&p).kind(), s.kind());
    }
    assert_eq!(serde_json::to_string(&SignInKind::NoPassword).unwrap(), "\"no_password\"");
}

#[test]
fn sign_in_errors_map_to_states() {
    let mut p = ConnectionProfile::new(Engine::Postgres);
    let err = |kind, msg: &str| ConnectError::new(Stage::SignIn { user: "u".into() }, kind, "Title.", "", msg);
    let refused = err(ConnectErrorKind::AuthFailed, "password authentication failed for user \"u\"");
    assert_eq!(signin::from_error(&p, &refused, None), SignIn::NoPassword, "no password and the server wants one");
    p.password = "x".into();
    assert_eq!(
        signin::from_error(&p, &refused, Some("PostgreSQL 16".into())),
        SignIn::Refused { message: "password authentication failed for user \"u\"".into(), server: Some("PostgreSQL 16".into()) }
    );
    for kind in [ConnectErrorKind::Unreachable, ConnectErrorKind::PortClosed { suggest_port: None }, ConnectErrorKind::Timeout, ConnectErrorKind::TunnelFailed { hop: 0 }] {
        assert!(matches!(signin::from_error(&p, &err(kind, "e"), None), SignIn::Unreachable { .. }));
    }
}

#[test]
fn sign_in_without_a_user_asks_for_one() {
    let mut p = ConnectionProfile::new(Engine::Oracle);
    p.user.clear();
    let s = crate::runtime().block_on(try_sign_in(&p));
    assert!(matches!(s, SignIn::NeedsYou { .. }));
}

// ---------------------------------------------------------------------------
// Merging
// ---------------------------------------------------------------------------

fn pg_hit(place: &'static str, password: &str) -> Hit {
    let mut p = ConnectionProfile::new(Engine::Postgres);
    p.database = "shop".into();
    p.password = password.into();
    util::hit(place, place, None, p)
}

#[test]
fn merging_by_key_keeps_every_source_and_the_first_password() {
    let mut m = Merge::new(Default::default(), None);
    let a = m.add(pg_hit("projects", ""), false).unwrap();
    assert_eq!((a.sources.len(), a.profile.password.as_str()), (1, ""));
    assert_eq!(a.profile.password_source, crate::PasswordSource::AskEachTime, "no password yet: asks");
    let b = m.add(pg_hit("pg", "secret"), false).unwrap();
    assert_eq!(b.profile.password_source, crate::PasswordSource::Keychain);
    assert_eq!(b.key, a.key);
    assert_eq!((b.sources.len(), b.profile.password.as_str()), (2, "secret"));
    let c = m.add(pg_hit("dbeaver", "other"), false).unwrap();
    assert_eq!(c.profile.password, "secret", "a later password never overwrites");
    assert_eq!(c.profile.environment, Some(Environment::Local));
    // The same source twice is listed once.
    assert_eq!(m.add(pg_hit("pg", "secret"), false).unwrap().sources.len(), 3);
    let origin = c.profile.origin.clone().unwrap();
    assert_eq!((origin.key, origin.sources.len()), (c.key.clone(), 3));
    // An open port joins the database on it instead of standing alone.
    let mut port = ConnectionProfile::new(Engine::Postgres);
    port.database = "postgres".into();
    let joined = m.add(util::hit("ports", "Port 5432", None, port), true).unwrap();
    assert_eq!(joined.key, c.key);
    // Forgotten keys never come back.
    let mut m = Merge::new([c.key.clone()].into_iter().collect(), None);
    assert!(m.add(pg_hit("pg", "x"), false).is_none());
}

/// Older versions remembered a deleted connection by a key without the way
/// there (and, older still, without the tunnel's port): it stays deleted.
#[test]
fn a_tunnelled_connection_deleted_before_the_way_counted_stays_deleted() {
    let hit = |host: &str, tunnel: &str, port: u16| {
        let mut p = at(Engine::Postgres, host, "jnana", "shop");
        let mut ssh = SshTunnel::new(tunnel, "ops");
        ssh.port = port;
        p.ssh = Some(ssh);
        util::hit("dbeaver", "DBeaver", None, p)
    };
    let remembered = [
        // A private address: the key never named the tunnel.
        "postgres://jnana@10.0.0.5:5432/shop",
        // The tunnel host's own loopback, with its port and before the port.
        "postgres://jnana@gate.example.net:2222~ssh:5432/shop",
        "postgres://jnana@old.example.net~ssh:5432/shop",
    ];
    let mut m = Merge::new(remembered.iter().map(|k| k.to_string()).collect(), None);
    assert!(m.add(hit("10.0.0.5", "gate.example.net", 22), false).is_none());
    assert!(m.add(hit("localhost", "gate.example.net", 2222), false).is_none());
    assert!(m.add(hit("localhost", "old.example.net", 2200), false).is_none());
    assert!(m.add(hit("10.0.0.6", "gate.example.net", 22), false).is_some(), "another server is found");
    // Deleted from now on: it stays deleted though the way reads differently
    // (~/.ssh/config gained a ProxyJump).
    let gone = m.add(hit("10.0.0.7", "a.example.net", 22), false).expect("found").key;
    assert!(gone.contains("?via="), "{gone}");
    let mut m = Merge::new([gone].into_iter().collect(), None);
    assert!(m.add(hit("10.0.0.7", "a.example.net", 22), false).is_none());
    let mut jumped = hit("10.0.0.7", "a.example.net", 22);
    let hop = crate::SshHop { host: "jump.example.net".into(), port: 22, port_given: None, user: "ops".into(), auth: SshAuth::Agent, secret: String::new() };
    jumped.profile.ssh.as_mut().expect("tunnelled").jumps.push(hop);
    assert!(m.add(jumped, false).is_none(), "a jump gained");
    assert!(m.add(hit("10.0.0.7", "b.example.net", 22), false).is_some(), "another bastion's server");
    // Where both forms name jumps and they differ, it is another server too.
    let through = |jump: Option<&str>| {
        let mut h = hit("10.0.0.8", "a.example.net", 22);
        let hop = |host: &str| crate::SshHop { host: host.into(), port: 22, port_given: None, user: "ops".into(), auth: SshAuth::Agent, secret: String::new() };
        h.profile.ssh.as_mut().expect("tunnelled").jumps.extend(jump.map(hop));
        h
    };
    let note = deletion_note(&through(Some("jump-a.example.net")).profile);
    let mut m = Merge::new([note].into_iter().collect(), None);
    assert!(m.add(through(Some("jump-a.example.net")), false).is_none());
    assert!(m.add(through(None), false).is_none(), "no jump named: it could be the one deleted");
    assert!(m.add(through(Some("jump-b.example.net")), false).is_some());
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

#[test]
fn jsonc_and_xml_helpers() {
    let j = util::strip_jsonc("{\n // c\n \"a\": \"x // not a comment\", /* b */ \"b\": [1,2,],\n}");
    let v: serde_json::Value = serde_json::from_str(&j).unwrap();
    assert_eq!(v["a"], "x // not a comment");
    assert_eq!(v["b"].as_array().unwrap().len(), 2);
    let xml = r#"<a><value key="x"><value key="y">1</value></value><value key="z"/><values>no</values></a>"#;
    let els = util::xml_elements(xml, "value");
    assert_eq!(els.len(), 2, "outer elements only");
    assert_eq!(els[0].attr("key").as_deref(), Some("x"));
    assert_eq!(util::xml_elements(els[0].inner, "value")[0].text(), "1");
    let ini = util::ini("top=1\n[client]\nuser = \"me\"\n# c\nssl_mode=REQUIRED\n");
    assert_eq!(ini[0].1[0], ("top".into(), "1".into()));
    assert_eq!(util::get(&ini[1].1, "ssl-mode"), Some("REQUIRED"));
    assert_eq!(util::get(&ini[1].1, "user"), Some("me"));
}

// ---------------------------------------------------------------------------
// SQL clients
// ---------------------------------------------------------------------------

#[test]
fn reads_dbeaver_through_the_importer() {
    let home = Home::new("dbeaver");
    let data = if cfg!(target_os = "macos") { "Library/DBeaverData" } else { ".local/share/DBeaverData" };
    home.write(
        &format!("{data}/workspace6/General/.dbeaver/data-sources.json"),
        r#"{"connections": {"postgres-jdbc-1": {"provider": "postgresql", "driver": "postgres-jdbc", "name": "shop-prod",
            "configuration": {"host": "db1.shop.internal", "port": "5432", "database": "shop", "user": "shop_ro"}},
          "sqlite-1": {"provider": "sqlite", "driver": "sqlite", "name": "local file", "configuration": {"database": "/tmp/x.db"}}}}"#,
    );
    home.write(&format!("{data}/workspace6/General/Scripts/a.sql"), "select 1;");
    let read = gui::dbeaver(&home.0);
    assert_eq!(read.hits.len(), 1);
    assert_eq!(read.hits[0].profile.name, "shop-prod");
    assert_eq!(read.hits[0].source.label, "DBeaver");
    assert!(read.note.unwrap().contains("1 for other databases"));
    assert_eq!(gui::dbeaver(&Home::new("none").0).note.as_deref(), Some("Not installed"));
    // A chosen DBeaverData folder is the only place read.
    let chosen = Home::new("dbeaver-chosen");
    chosen.write("DBeaverData/workspace6/General/.dbeaver/data-sources.json", r#"{"connections": {"m": {"provider": "mysql", "driver": "mysql8", "name": "chosen-one",
        "configuration": {"host": "db2", "port": "3306", "database": "shop", "user": "me"}}}}"#);
    let only = gui::dbeaver_places(&home.0, Some(&chosen.0.join("DBeaverData")));
    assert_eq!(only.len(), 1);
    let read = gui::dbeaver_in(&only);
    assert_eq!(read.hits.iter().map(|h| h.profile.name.as_str()).collect::<Vec<_>>(), ["chosen-one"]);
    assert!(ScanOptions::new(home.0.clone()).dbeaver_data.is_none());
}

#[test]
fn reads_jetbrains_data_sources() {
    let home = Home::new("jetbrains");
    let main = r#"<?xml version="1.0" encoding="UTF-8"?>
<project version="4">
  <component name="DataSourceManagerImpl" format="xml" multifile-model="true">
    <data-source source="LOCAL" name="shop@localhost" uuid="c1">
      <driver-ref>postgresql</driver-ref>
      <jdbc-url>jdbc:postgresql://localhost:5434/shop_dev</jdbc-url>
    </data-source>
    <data-source source="LOCAL" name="billing" uuid="c2">
      <driver-ref>sqlserver.ms</driver-ref>
      <jdbc-url>jdbc:sqlserver://x:1433</jdbc-url>
    </data-source>
  </component>
</project>"#;
    let local = r#"<project version="4"><component name="dataSourceStorageLocal">
    <data-source name="shop@localhost" uuid="c1"><user-name>app</user-name>
      <ssh-properties><enabled>true</enabled><ssh-config-id>s1</ssh-config-id></ssh-properties></data-source>
    </component></project>"#;
    let ssh = r#"<application><component name="SshConfigs"><configs>
      <sshConfig authType="KEY_PAIR" host="bastion" id="s1" keyPath="$USER_HOME$/.ssh/id_ed25519" port="2222" username="ops" />
    </configs></component></application>"#;
    let hits = gui::jetbrains_sources(&home.0, None, main, local, ssh, "DataGrip");
    assert_eq!(hits.len(), 1, "SQL Server is skipped");
    let p = &hits[0].profile;
    assert_eq!((p.port, p.database.as_str(), p.user.as_str(), p.name.as_str()), (5434, "shop_dev", "app", "shop@localhost"));
    let t = p.ssh.as_ref().unwrap();
    assert_eq!((t.host.as_str(), t.port, t.user.as_str()), ("bastion", 2222, "ops"));
    assert_eq!(t.auth, SshAuth::KeyFile(home.0.join(".ssh/id_ed25519")));
    assert_eq!(hits[0].source.detail.as_deref(), Some("SSH through bastion"));

    // A project's .idea folder found by the walk.
    home.write("code/shop-api/.idea/dataSources.xml", main);
    let read = gui::jetbrains(&home.0, &[home.0.join("code")]);
    assert_eq!(read.hits.len(), 1);
    assert_eq!(read.hits[0].source.label, ".idea in ~/code/shop-api");
}

#[test]
fn reads_pgadmin_servers() {
    let home = Home::new("pgadmin");
    let path = gui::pgadmin_path(&home.0);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(
        "CREATE TABLE server (id INTEGER, name TEXT, host TEXT, port INTEGER, maintenance_db TEXT, username TEXT, password TEXT,
           use_ssh_tunnel INTEGER, tunnel_host TEXT, tunnel_port TEXT, tunnel_username TEXT, tunnel_authentication INTEGER,
           tunnel_identity_file TEXT, connection_params TEXT);
         INSERT INTO server VALUES (1, 'reports', 'db.internal', 5433, 'reports', 'rep', NULL, 1, 'bastion', '22', 'ops', 1, '/k', '{\"sslmode\":\"require\"}');
         INSERT INTO server VALUES (2, 'no host', NULL, 5432, 'postgres', 'x', 'enc', 0, NULL, NULL, NULL, 0, NULL, NULL);",
    )
    .unwrap();
    drop(db);
    let read = gui::pgadmin(&home.0);
    assert_eq!(read.hits.len(), 1);
    let p = &read.hits[0].profile;
    assert_eq!((p.host.as_str(), p.port, p.database.as_str(), p.user.as_str(), p.tls_mode), ("db.internal", 5433, "reports", "rep", TlsMode::Require));
    assert_eq!(p.ssh.as_ref().unwrap().auth, SshAuth::KeyFile("/k".into()));
    assert_eq!(read.note.as_deref(), Some("passwords stay in pgAdmin; type them once"));
}

#[test]
fn reads_workbench_connections() {
    let home = Home::new("workbench");
    let xml = r#"<?xml version="1.0"?>
<data grt_format="2.0">
  <value _ptr_="0x1" type="list" content-type="object" content-struct-name="db.mgmt.Connection">
    <value type="object" struct-name="db.mgmt.Connection" id="a">
      <link type="object" struct-name="db.mgmt.Driver" key="driver">com.mysql.rdbms.mysql.driver.native_sshtun</link>
      <value _ptr_="0x2" type="dict" key="parameterValues">
        <value type="string" key="hostName">db-staging</value>
        <value type="int" key="port">3307</value>
        <value type="string" key="schema">shop</value>
        <value type="string" key="sshHost">bastion:2222</value>
        <value type="string" key="sshUserName">ops</value>
        <value type="string" key="userName">app</value>
        <value type="int" key="useSSL">2</value>
      </value>
      <value type="string" key="hostIdentifier">Mysql@db-staging:3307</value>
      <value type="string" key="name">shop-staging</value>
    </value>
  </value>
</data>"#;
    let hits = gui::workbench_parse(&home.0, xml);
    assert_eq!(hits.len(), 1);
    let p = &hits[0].profile;
    assert_eq!((p.host.as_str(), p.port, p.database.as_str(), p.user.as_str(), p.name.as_str()), ("db-staging", 3307, "shop", "app", "shop-staging"));
    assert_eq!(p.tls_mode, TlsMode::Require);
    assert_eq!(p.ssh.as_ref().map(|t| (t.host.as_str(), t.port)), Some(("bastion", 2222)));
}

#[test]
fn reads_sql_developer_connections() {
    let json = r#"{"connections":[
      {"name":"bill","type":"jdbc","info":{"hostname":"ora-bill","port":"1521","serviceName":"BILL","user":"billing","password":"Base64Enc","OracleConnectionType":"BASIC","driver":"oracle.jdbc.OracleDriver"}},
      {"name":"old","type":"jdbc","info":{"hostname":"ora-old","port":"1522","sid":"ORCL","user":"scott","OracleConnectionType":"BASIC"}},
      {"name":"alias","type":"jdbc","info":{"OracleConnectionType":"TNS","TnsAlias":"FINANCE","user":"fin"}},
      {"name":"my","type":"jdbc","info":{"driver":"com.mysql.jdbc.Driver","customUrl":"jdbc:mysql://my:3306/crm","user":"crm"}}]}"#;
    let (hits, saved) = gui::sqldeveloper_parse(json);
    assert_eq!(saved, 1);
    assert_eq!(hits.len(), 4);
    assert_eq!(hits[0].profile.database, "BILL");
    assert!(!hits[0].source.has_password, "SQL Developer's passwords are not read");
    assert_eq!(hits[1].profile.engine_settings.oracle.connect_by, OracleConnectBy::Sid);
    assert_eq!(hits[2].profile.engine_settings.oracle.connect_by, OracleConnectBy::Tns("FINANCE".into()));
    assert_eq!((hits[3].profile.engine, hits[3].profile.database.as_str()), (Engine::MySql, "crm"));
}

#[test]
fn reads_beekeeper_dbvisualizer_and_squirrel() {
    let home = Home::new("others");
    assert_eq!(gui::others(&home.0).note.as_deref(), Some("Not installed"));
    let dbvis = r#"<DbVisualizer><Databases>
      <Database id="1"><Alias>crm</Alias><Url>jdbc:mysql://crm-db:3306/crm</Url><Driver>MySQL</Driver><Userid>crm</Userid></Database>
      <Database id="2"><Alias>pg vars</Alias><Url/><Driver>PostgreSQL</Driver><Userid>u</Userid>
        <UrlVariables><Driver>PostgreSQL<UrlVariable UrlVariableName="Server">pg1</UrlVariable><UrlVariable UrlVariableName="Port">5433</UrlVariable>
        <UrlVariable UrlVariableName="Database">app</UrlVariable></Driver></UrlVariables></Database>
    </Databases></DbVisualizer>"#;
    let hits = gui::dbvis_parse(dbvis);
    assert_eq!(targets(&hits), ["mysql://crm@crm-db:3306/crm", "postgres://u@pg1:5433/app"]);
    let squirrel = r#"<Beans><Bean Class="net.sourceforge.squirrel_sql.client.gui.db.SQLAlias">
      <name>ora</name><url>jdbc:oracle:thin:@ora1:1521/XE</url><userName>scott</userName><password>tiger</password></Bean></Beans>"#;
    let hits = gui::squirrel_parse(squirrel);
    assert_eq!(targets(&hits), ["oracle://scott@ora1:1521/xe"]);
    assert!(hits[0].source.has_password);

    let path = home.0.join(".config/beekeeper-studio/app.db");
    if cfg!(target_os = "linux") {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TABLE saved_connection (name TEXT, connectionType TEXT, host TEXT, port INTEGER, username TEXT, defaultDatabase TEXT, sshEnabled INTEGER);
             INSERT INTO saved_connection VALUES ('bk', 'postgresql', 'bk-db', 5432, 'bk', 'bkdb', 0);
             INSERT INTO saved_connection VALUES ('lite', 'sqlite', NULL, NULL, NULL, '/x.db', 0);",
        )
        .unwrap();
        drop(db);
        let read = gui::others(&home.0);
        assert_eq!(targets(&read.hits), ["postgres://bk@bk-db:5432/bkdb"]);
    }
}

#[test]
fn reads_sqltools_and_azure_data_studio() {
    let settings = r#"{
      // SQLTools
      "sqltools.connections": [
        {"name": "shop", "driver": "PostgreSQL", "server": "localhost", "port": 5432, "database": "shop", "username": "app", "password": "pw"},
        {"name": "mssql", "driver": "MSSQL", "server": "x"},
      ],
      "datasource.connections": [
        {"options": {"server": "pg-ads", "database": "ads", "user": "a"}, "providerName": "PGSQL"}
      ],
    }"#;
    let hits = gui::vscode_parse(settings, "VS Code").unwrap();
    assert_eq!(targets(&hits), ["postgres://app@localhost:5432/shop", "postgres://a@pg-ads:5432/ads"]);
    assert!(hits[0].source.has_password);
    assert_eq!(hits[0].source.label, "VS Code (SQLTools)");
}

// ---------------------------------------------------------------------------
// Command-line clients
// ---------------------------------------------------------------------------

#[test]
fn reads_pgpass_services_and_pgcli() {
    let hits = cli::pgpass_parse("~/.pgpass", "# comment\nlocalhost:5433:reports:reports:s3cr\\:et\n*:*:*:postgres:x\ndb1:*:*:ro:pw\n");
    assert_eq!(targets(&hits), ["postgres://reports@localhost:5433/reports", "postgres://ro@db1:5432/postgres"]);
    assert_eq!(hits[0].profile.password, "s3cr:et");
    assert_eq!(hits[0].source.detail.as_deref(), Some("line 2"));
    let hits = cli::pg_service_parse("[shop]\nhost=db1\nport=5434\ndbname=shop\nuser=app\nsslmode=verify-full\n");
    assert_eq!(targets(&hits), ["postgres://app@db1:5434/shop"]);
    assert_eq!(hits[0].profile.tls_mode, TlsMode::VerifyFull);
    let hits = cli::pgcli_parse("[main]\nx = 1\n[alias_dsn]\nlocal = postgresql://me:pw@localhost/dev\n");
    assert_eq!(targets(&hits), ["postgres://me@localhost:5432/dev"]);

    let home = Home::new("pg");
    home.write(".pgpass", "localhost:5432:shop:app:pw\n");
    if cfg!(unix) {
        let read = cli::pg(&home.0, &Default::default());
        assert!(read.hits.iter().any(|h| h.profile.password == "pw" && h.source.label == "~/.pgpass"));
    }
}

#[test]
fn reads_my_cnf_and_mycli() {
    let hits = cli::my_cnf_parse("~/.my.cnf", "[client]\nuser=jnana\npassword=\"jn ana\"\n[mysql]\nhost=127.0.0.1\nport=3307\ndatabase=shop\n[mysqld]\nport=1\n", false);
    assert_eq!(targets(&hits), ["mysql://jnana@localhost:3307/shop"]);
    assert_eq!(hits[0].profile.password, "jn ana");
    assert!(cli::my_cnf_parse("~/.my.cnf", "[mysqld]\nuser=mysql\n", false).is_empty());
    let home = Home::new("mycli");
    home.write(".myclirc", "[alias_dsn]\ncrm = mysql://crm:pw@crm-db:3306/crm\n");
    let read = cli::mysql(&home.0, &Default::default());
    assert_eq!(targets(&read.hits), ["mysql://crm@crm-db:3306/crm"]);
    assert_eq!(read.hits[0].source.label, "mycli");
}

/// `.mylogin.cnf` the way `mysql_config_editor` writes it.
fn mylogin_fixture(text: &str) -> Vec<u8> {
    use aes::cipher::{BlockEncrypt, KeyInit, generic_array::GenericArray};
    let raw: [u8; 20] = std::array::from_fn(|i| (i as u8).wrapping_mul(37).wrapping_add(11));
    let mut key = [0u8; 16];
    for (i, b) in raw.iter().enumerate() {
        key[i % 16] ^= b;
    }
    let cipher = aes::Aes128::new_from_slice(&key).unwrap();
    let mut out = vec![0u8; 4];
    out.extend_from_slice(&raw);
    for line in text.split_inclusive('\n') {
        let mut buf = line.as_bytes().to_vec();
        let pad = 16 - buf.len() % 16;
        buf.extend(std::iter::repeat_n(pad as u8, pad));
        for block in buf.chunks_exact_mut(16) {
            cipher.encrypt_block(GenericArray::from_mut_slice(block));
        }
        out.extend_from_slice(&(buf.len() as u32).to_le_bytes());
        out.extend_from_slice(&buf);
    }
    out
}

#[test]
fn reads_mylogin_cnf() {
    let bytes = mylogin_fixture("[client]\nuser = \"root\"\npassword = \"rootpw\"\nhost = \"localhost\"\n[staging]\nuser = \"app\"\nhost = \"db-staging\"\nport = 3307\n");
    let text = cli::mylogin_decrypt(&bytes).unwrap();
    assert!(text.contains("[staging]"));
    let hits = cli::my_cnf_parse("~/.mylogin.cnf", &text, true);
    assert_eq!(targets(&hits), ["mysql://root@localhost:3306/", "mysql://app@db-staging:3307/"]);
    assert_eq!((hits[0].profile.password.as_str(), hits[1].profile.name.as_str()), ("rootpw", "staging"));
    assert_eq!(hits[1].source.detail.as_deref(), Some("login path staging"));
    assert!(cli::mylogin_decrypt(b"short").is_none());
    let home = Home::new("mylogin");
    std::fs::write(home.0.join(".mylogin.cnf"), &bytes).unwrap();
    assert_eq!(cli::mysql(&home.0, &Default::default()).hits.len(), 2);
}

#[test]
fn reads_tnsnames_and_sqlcl() {
    let home = Home::new("oracle");
    home.write(
        "oracle/network/admin/tnsnames.ora",
        "BILL = (DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST=ora-bill)(PORT=1521))(CONNECT_DATA=(SERVICE_NAME=BILL)))\n\
         SECURE = (DESCRIPTION=(ADDRESS=(PROTOCOL=TCPS)(HOST=ora-sec)(PORT=2484))(CONNECT_DATA=(SID=SEC)))\n",
    );
    home.write(".dbtools/connections/abc/dbtools.properties", "name=hr\nurl=jdbc\\:oracle\\:thin\\:@//ora-hr\\:1521/HR\nuser=hr\n");
    let read = cli::oracle(&home.0, &Default::default());
    assert_eq!(read.note.as_deref(), Some("2 aliases"));
    let bill = read.hits.iter().find(|h| h.profile.name == "bill").unwrap();
    assert_eq!(bill.profile.engine_settings.oracle.connect_by, OracleConnectBy::Tns("BILL".into()));
    assert_eq!((bill.profile.host.as_str(), bill.profile.database.as_str()), ("ora-bill", "BILL"));
    assert_eq!(bill.needs_you, ["Enter the user name"]);
    let sec = read.hits.iter().find(|h| h.profile.name == "secure").unwrap();
    assert_eq!(sec.profile.tls_mode, TlsMode::Require);
    let hr = read.hits.iter().find(|h| h.source.label == "SQLcl").unwrap();
    assert_eq!(key(&hr.profile), "oracle://hr@ora-hr:1521/hr");
}

#[test]
fn reads_usql() {
    let yaml = "init: |\n  x\nconnections:\n  pg_local: postgres://me:pw@localhost/dev\n  my_crm:\n    protocol: mysql\n    hostname: crm-db\n    port: 3307\n    database: crm\n    username: crm\n  odd: sqlite:/tmp/x.db\ncommands:\n  a: b\n";
    let hits = cli::usql_config_parse(yaml);
    assert_eq!(targets(&hits), ["postgres://me@localhost:5432/dev", "mysql://crm@crm-db:3307/crm"]);
    let hits = cli::usqlpass_parse("pg:db1:5432:*:app:pw\nmy:*:*:*:x:y\n");
    assert_eq!(targets(&hits), ["postgres://app@db1:5432/postgres"]);
    assert_eq!(hits[0].profile.password, "pw");
}

// ---------------------------------------------------------------------------
// Your own files
// ---------------------------------------------------------------------------

#[test]
fn shell_history_never_keeps_passwords() {
    let bash = "ls\npsql -h db1 -U app -d shop\nPGPASSWORD=hunter2 psql -h db1 -U app -d shop\nmysql -h crm-db -u crm -psecret crm\n\
                sqlplus scott/tiger@ORCL\nsqlplus hr/hr@//ora-hr:1521/HR\npsql\ncat x | psql -h db2 -U u -d d\nusql pg://me@pgx/app\n";
    let hits = files::history_parse(bash, "bash");
    assert_eq!(
        targets(&hits),
        [
            "postgres://app@db1:5432/shop",
            "mysql://crm@crm-db:3306/crm",
            "oracle://scott@localhost:1521/tns:orcl",
            "oracle://hr@ora-hr:1521/hr",
            "postgres://me@pgx:5432/app",
        ]
    );
    assert!(hits.iter().all(|h| h.profile.password.is_empty() && !h.source.has_password), "never a password");
    assert_eq!((hits[0].history, hits[0].source.detail.as_deref()), (2, Some("used 2 times")));
    assert!(!format!("{hits:?}").contains("hunter2") && !format!("{hits:?}").contains("tiger"));
    let zsh = ": 1700000000:0;psql postgresql://me:pw@localhost:5434/shop_dev\n";
    assert_eq!(targets(&files::history_parse(zsh, "zsh")), ["postgres://me@localhost:5434/shop_dev"]);
    let fish = "- cmd: mycli mysql://a@b/c\n  when: 1700000000\n";
    assert_eq!(targets(&files::history_parse(fish, "fish")), ["mysql://a@b:3306/c"]);

    let home = Home::new("history");
    home.write(".bash_history", bash);
    let read = files::shell_history(&home.0);
    assert_eq!(read.hits.len(), 5);
    assert_eq!(read.hits[0].source.label, "Shell history (bash)");
}

#[test]
fn reads_env_files() {
    let env = "# app\nDATABASE_URL=\"postgres://app:pw@localhost:5434/shop_dev\"\nREDIS_URL=redis://x\nexport READ_REPLICA_URL=mysql://ro@replica/shop # comment\n\
               DB_CONNECTION=pgsql\nDB_HOST=127.0.0.1\nDB_PORT=5435\nDB_DATABASE=laravel\nDB_USERNAME=lara\nDB_PASSWORD=secret\nOTHER_URL=${DATABASE_URL}\n";
    let hits = files::env_file_parse(env, ".env in ~/code/shop-api");
    assert_eq!(targets(&hits), ["postgres://app@localhost:5434/shop_dev", "mysql://ro@replica:3306/shop", "postgres://lara@localhost:5435/laravel"]);
    assert_eq!((hits[0].source.detail.as_deref(), hits[0].profile.password.as_str()), (Some("line 2"), "pw"));
    assert_eq!(hits[2].source.detail.as_deref(), Some("line 6"));
}

#[test]
fn reads_database_yml() {
    let yml = "default: &default\n  adapter: postgresql\n  host: localhost\n  username: rails\n  password: <%= ENV['PW'] %>\n\n\
               development:\n  <<: *default\n  database: app_dev\n\nproduction:\n  <<: *default\n  host: db.prod.internal\n  database: app_prod\n\n\
               test:\n  adapter: sqlite3\n  database: db/test.sqlite3\n";
    let hits = files::database_yml_parse(yml, "database.yml in ~/code/app");
    assert_eq!(targets(&hits), ["postgres://rails@localhost:5432/app_dev", "postgres://rails@db.prod.internal:5432/app_prod"]);
    assert!(hits[0].profile.password.is_empty(), "ERB is not evaluated");
    assert_eq!(hits[1].profile.environment, Some(Environment::Production));
    assert_eq!(hits[1].source.detail.as_deref(), Some("production"));
}

#[test]
fn reads_compose_files() {
    let compose = "services:\n  db:\n    image: postgres:16\n    ports:\n      - \"5434:5432\"\n    environment:\n      POSTGRES_DB: shop\n      POSTGRES_PASSWORD: jnana\n\
                   \x20 cache:\n    image: redis:7\n    ports:\n      - 6379:6379\n  maria:\n    image: mariadb:11.4\n    ports:\n      - 127.0.0.1:3307:3306\n    environment:\n      - MARIADB_DATABASE=crm\n      - MARIADB_USER=app\n      - MARIADB_PASSWORD=apppw\nvolumes:\n  data:\n";
    let hits = files::compose_parse(compose, "docker-compose.yml in ~/code/shop");
    assert_eq!(targets(&hits), ["postgres://postgres@localhost:5434/shop", "mysql://app@localhost:3307/crm"]);
    assert_eq!(hits[0].profile.password, "jnana");
    assert_eq!(hits[1].profile.password, "apppw");
    assert_eq!(hits[1].source.detail.as_deref(), Some("service maria"));
}

#[test]
fn project_walk_is_bounded_and_skips_dependencies() {
    let home = Home::new("projects");
    home.write("code/shop-api/.env", "DATABASE_URL=postgres://a@localhost/shop\n");
    home.write("code/shop-api/node_modules/pkg/.env", "DATABASE_URL=postgres://b@localhost/dep\n");
    home.write("code/org/app/config/database.yml", "development:\n  adapter: mysql2\n  database: app\n  username: root\n");
    home.write("code/a/b/c/d/.env", "DATABASE_URL=postgres://c@localhost/deep\n");
    home.write("code/.hidden/.env", "DATABASE_URL=postgres://d@localhost/hidden\n");
    let read = files::projects(&home.0, &[home.0.join("code"), home.0.join("missing")], &[]);
    let mut t = targets(&read.hits);
    t.sort();
    assert_eq!(t, ["mysql://root@localhost:3306/app", "postgres://a@localhost:5432/shop"]);
    let env = read.hits.iter().find(|h| h.profile.database == "shop").unwrap();
    assert_eq!(env.source.label, ".env in ~/code/shop-api");
    let yml = read.hits.iter().find(|h| h.profile.database == "app").unwrap();
    assert_eq!(yml.source.label, "database.yml in ~/code/org/app");
    assert_eq!(files::projects(&home.0, &[], &[]).note.as_deref(), Some("No project folders"));
}

#[test]
fn reads_environment_variables() {
    let vars = vec![
        (0, "DATABASE_URL".to_string(), "postgres://app@db1/shop".to_string()),
        (0, "PGHOST".to_string(), "pg2".to_string()),
        (0, "PGUSER".to_string(), "me".to_string()),
        (0, "HOME".to_string(), "/home/x".to_string()),
    ];
    let hits = files::env_vars_parse(&vars);
    assert_eq!(targets(&hits), ["postgres://app@db1:5432/shop", "postgres://me@pg2:5432/postgres"]);
    assert_eq!((hits[0].source.label.as_str(), hits[0].source.detail.as_deref()), ("Environment variable DATABASE_URL", None));
}

// ---------------------------------------------------------------------------
// Running here
// ---------------------------------------------------------------------------

#[test]
fn reads_ssh_forwards() {
    let home = Home::new("ssh");
    let config = "Host *\n  ServerAliveInterval 30\n\nHost jump\n  HostName jump.example.net\n  User ops\n\n\
                  Host bastion prod-db\n  HostName bastion.example.net\n  User me\n  Port 2222\n  IdentityFile ~/.ssh/id_ed25519\n  ProxyJump jump\n\
                  \x20 LocalForward 15432 db.internal:5432\n  LocalForward 8080 web:80\n  LocalForward 13306 localhost:3306\n";
    home.write(".ssh/config", config);
    let read = local::ssh(&home.0);
    assert_eq!(read.note.as_deref(), Some("2 forwards to a database port"));
    let pg = &read.hits[0].profile;
    assert_eq!((pg.engine, pg.host.as_str(), pg.port), (Engine::Postgres, "db.internal", 5432));
    let t = pg.ssh.as_ref().unwrap();
    // The alias itself: its host, port, user, key and jump are read from the
    // config at each connect.
    assert_eq!((t.host.as_str(), t.port, t.port_given, t.user.as_str()), ("bastion", 22, Some(false), ""));
    assert!(t.jumps.is_empty());
    assert_eq!(read.hits[0].source.detail.as_deref(), Some("SSH through bastion"));
    // A forward to the bastion's own MySQL is not this computer's, and the
    // alias is one with the host and port it stands for.
    let mine = &read.hits[1].profile;
    let mut full = mine.clone();
    let t = full.ssh.as_mut().unwrap();
    (t.host, t.port, t.port_given) = ("bastion.example.net".into(), 2222, Some(true));
    for p in [mine, &full] {
        assert!(super::key_in(p, Some(&home.0)).contains("@bastion.example.net:2222~ssh:3306/"), "{p:?}");
    }
}

#[test]
fn container_passwords_by_engine_and_user() {
    use crate::discover::container_password as pw;
    let env = "POSTGRES_PASSWORD=pg\nMYSQL_ROOT_PASSWORD=root\nMYSQL_PASSWORD=app\nORACLE_PASSWORD=sys\nAPP_USER_PASSWORD=appo\n";
    assert_eq!(pw(Engine::Postgres, Some("postgres"), env).as_deref(), Some("pg"));
    assert_eq!(pw(Engine::MySql, None, env).as_deref(), Some("root"));
    assert_eq!(pw(Engine::MySql, Some("app"), env).as_deref(), Some("app"));
    assert_eq!(pw(Engine::Oracle, None, env).as_deref(), Some("sys"));
    assert_eq!(pw(Engine::Oracle, Some("jnana"), env).as_deref(), Some("appo"));
    assert_eq!(pw(Engine::MySql, Some("app"), "").as_deref(), None);
}

/// A whole scan over an empty home: every place reports, then Finished.
/// Docker and the port probes are real, so only the shape is checked.
#[test]
fn a_scan_reports_every_place_then_finishes() {
    let home = Home::new("scan");
    let opts = ScanOptions { shell_history: false, ..ScanOptions::new(home.0.clone()) };
    let n = places(&opts).len();
    let events = crate::runtime().block_on(async move {
        let mut rx = scan(opts);
        let mut out = Vec::new();
        while let Some(e) = rx.recv().await {
            out.push(e);
        }
        out
    });
    let started = events.iter().filter(|e| matches!(e, ScanEvent::PlaceStarted(_))).count();
    let done: Vec<_> = events.iter().filter_map(|e| if let ScanEvent::PlaceDone { place, note, .. } = e { Some((*place, note.clone())) } else { None }).collect();
    assert_eq!((started, done.len()), (n, n));
    assert_eq!(events.last(), Some(&ScanEvent::Finished));
    assert!(done.contains(&("shell_history", Some("Switched off".into()))));
    assert!(done.contains(&("dbeaver", Some("Not installed".into()))));
}

#[test]
fn last_used_is_saved_and_old_profiles_load_without_it() {
    let old = r#"{"id":"6f1c3b1e-1111-4a3c-9d9f-0123456789ab","name":"shop","engine":"MySql"}"#;
    let mut p: ConnectionProfile = serde_json::from_str(old).unwrap();
    assert!(p.last_used.is_none());
    let before = p.clone();
    p.touch();
    assert!(p.last_used.is_some());
    assert!(p.connect_settings_eq(&before), "using it changes nothing about how it connects");
    let back: ConnectionProfile = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
    assert_eq!(back.last_used, p.last_used);
}

#[test]
fn group_and_opens_in_load_and_save() {
    let old = r#"{"id":"6f1c3b1e-1111-4a3c-9d9f-0123456789ab","name":"shop","engine":"Postgres"}"#;
    let mut p: ConnectionProfile = serde_json::from_str(old).unwrap();
    assert_eq!((p.group.as_deref(), p.opens_in.as_deref()), (None, None));
    p.group = Some("prod/finance".into());
    p.opens_in = Some("sales".into());
    let back: ConnectionProfile = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
    assert_eq!((back.group.as_deref(), back.opens_in.as_deref()), (Some("prod/finance"), Some("sales")));
    // The group is only where it is listed; Opens in changes the session.
    let mut moved = back.clone();
    moved.group = None;
    assert!(back.connect_settings_eq(&moved));
    moved.opens_in = None;
    assert!(!back.connect_settings_eq(&moved));
}
