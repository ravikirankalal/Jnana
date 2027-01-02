//! What Jnana contacts without being asked: only databases of this computer,
//! and signs in only where the port's owner is known.
//!
//! Not here: that it happens once per server and user
//! (`connections::discovery`).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpListener};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[cfg(target_os = "linux")]
use jnana_db::found::Reach;
use jnana_db::found::{Listener, Listening, Owner, check_all, check_by_itself, ends_here, listening_now, may_knock, may_sign_in, of_image, of_process};
use jnana_db::{ConnectionProfile, Engine, Environment, SshTunnel};

/// A listener on this computer and how many connections it took.
fn counting() -> (u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let taken = Arc::new(AtomicUsize::new(0));
    let count = taken.clone();
    std::thread::spawn(move || {
        for socket in listener.incoming() {
            if socket.is_ok() {
                count.fetch_add(1, Ordering::SeqCst);
            }
        }
    });
    (port, taken)
}

fn local(port: u16) -> ConnectionProfile {
    let mut p = ConnectionProfile::new(Engine::Postgres);
    p.host = "127.0.0.1".into();
    p.port = port;
    p.user = "u".into();
    p
}

#[test]
fn a_server_behind_a_tunnel_is_contacted_only_when_asked() {
    let (port, taken) = counting();
    let mut p = local(port);
    // The hop is what a check reaches: here, so that it can be counted.
    let mut hop = SshTunnel::new("127.0.0.1", "ops");
    hop.port = port;
    p.ssh = Some(hop);
    jnana_db::runtime().block_on(async {
        let silent = check_by_itself(std::slice::from_ref(&p)).await;
        assert_eq!(silent, [(p.id, None)], "its row says nothing");
        assert_eq!(taken.load(Ordering::SeqCst), 0);
        check_all(std::slice::from_ref(&p)).await;
    });
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert_eq!(taken.load(Ordering::SeqCst), 1, "Check again knocks");
}

#[test]
fn another_computer_is_never_contacted_by_itself() {
    let mut far = local(5432);
    far.host = "db.example.com".into();
    assert!(!ends_here(&far));
    let here = Listening::default().noting(5432, Listener::Database);
    assert!(!may_knock(&far, &here));
    assert!(!may_sign_in(&far, &here));
}

/// Nobody there, a process another account runs, and one that is seen and is
/// none of ours.
#[test]
fn what_listens_decides_what_is_contacted() {
    let p = local(1);
    let nobody = Listening::default().listed();
    assert_eq!(nobody.of(1), Listener::Nobody);
    assert!(!may_knock(&p, &nobody) && !may_sign_in(&p, &nobody));
    let hidden = nobody.clone().noting(1, Listener::Hidden);
    assert!(may_knock(&p, &hidden), "a server of this computer");
    assert!(!may_sign_in(&p, &hidden), "not signed in to by itself");
    let other = hidden.noting(1, Listener::Unknown);
    assert_eq!(other.of(1), Listener::Unknown, "a process that is seen counts");
    assert!(!may_knock(&p, &other) && !may_sign_in(&p, &other));
}

/// Nobody listening is not answering, with no contact; a process Jnana
/// doesn't know is left alone and its row says nothing.
#[cfg(target_os = "linux")]
#[test]
fn a_launch_check_tells_nobody_from_a_stranger() {
    let (port, taken) = counting();
    let gone = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let (there, away) = (local(port), local(gone));
    jnana_db::runtime().block_on(async {
        let all = check_by_itself(&[there.clone(), away.clone()]).await;
        assert_eq!(all[0], (there.id, None));
        assert!(matches!(&all[1].1, Some(Reach::NotAnswering { detail, .. }) if detail == "Connection refused"), "{all:?}");
    });
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert_eq!(taken.load(Ordering::SeqCst), 0);
}

#[test]
fn a_port_is_left_alone_until_its_owner_is_known() {
    let unknown = Listening::default();
    let p = local(1);
    assert!(!may_knock(&p, &unknown), "nobody knows who listens");
    assert!(!may_sign_in(&p, &unknown));
    // What a container engine publishes is local also when ssh carries it.
    for seen in [Listener::Server, Listener::Database] {
        let known = Listening::default().noting(1, Listener::Forward).noting(1, seen);
        assert_eq!(may_knock(&p, &known), seen == Listener::Database, "{seen:?}");
    }
    let database = Listening::default().noting(1, Listener::Database);
    assert!(may_sign_in(&p, &database));
    let proxy = Listening::default().noting(1, Listener::Container);
    assert!(may_knock(&p, &proxy));
    assert!(!may_sign_in(&p, &proxy), "a proxy's image is no database");
    let mut production = p.clone();
    production.environment = Some(Environment::Production);
    assert!(!may_sign_in(&production, &database));
    let mut oracle = p;
    oracle.engine = Engine::Oracle;
    assert!(!may_sign_in(&oracle, &database), "Oracle never without a password");
}

/// A container that holds the database is one; a proxy or a tunnel in a
/// container leads elsewhere, whatever database its name says.
#[test]
fn only_a_database_image_is_a_database() {
    for image in [
        "postgres:16",
        "pgvector/pgvector:pg16",
        "mysql:8.4",
        "library/mariadb@sha256:0",
        "percona:8",
        "gvenzl/oracle-free:23",
        "container-registry.oracle.com/database/free:latest",
    ] {
        assert_eq!(of_image(image), Listener::Database, "{image}");
    }
    for image in [
        "alpine/socat",
        "bitnami/pgbouncer",
        "bitnami/pgpool",
        "mysql/mysql-router",
        "gcr.io/cloud-sql-connectors/cloud-sql-proxy",
        "me/postgres-tunnel",
        "me/mysql-over-ssh",
        "me/postgres-port-forward",
        "me/mariadb-relay",
        "nginx",
    ] {
        assert_eq!(of_image(image), Listener::Container, "{image}");
    }
}

/// By the name of the process that listens, with no engine naming a
/// container: who is knocked on, and who is signed in to.
#[test]
fn a_listener_s_name_alone_signs_in_to_a_server_only() {
    let cases = [
        ("mysqld", Listener::Server, true, true),
        // A container engine's proxy: a tunnel's container looks the same.
        ("docker-proxy", Listener::Container, true, false),
        ("vpnkit", Listener::Container, true, false),
        ("com.docker.backend.exe", Listener::Container, true, false),
        ("gvproxy", Listener::Container, true, false),
        ("rootlessport", Listener::Container, true, false),
        ("ssh", Listener::Forward, false, false),
        ("socat", Listener::Forward, false, false),
        ("kubectl", Listener::Forward, false, false),
        ("cloud-sql-proxy", Listener::Forward, false, false),
        // VS Code's and JetBrains' tunnels.
        ("code", Listener::Unknown, false, false),
        ("java", Listener::Unknown, false, false),
    ];
    for (name, expected, knock, sign_in) in cases {
        assert_eq!(of_process(name), expected, "{name}");
        let listening = Listening::default().noting(1, of_process(name));
        assert_eq!(may_knock(&local(1), &listening), knock, "{name}");
        assert_eq!(may_sign_in(&local(1), &listening), sign_in, "{name}");
        // Once the engine names the database container behind it, it is one,
        // whatever carries its port (Colima and Lima use `ssh`).
        let named = listening.noting(1, of_image("postgres:16"));
        assert!(may_sign_in(&local(1), &named), "{name}");
    }
    // A port whose owner can't be told is knocked on, never signed in to.
    let hidden = Listening::default().noting(1, Listener::Hidden);
    assert!(may_knock(&local(1), &hidden) && !may_sign_in(&local(1), &hidden));
}

/// Two listeners on one port, one of them at a loopback address: who answers
/// there isn't sure, whatever the engine lists.
#[test]
fn a_port_two_listen_on_waits_for_a_click() {
    let v4: IpAddr = Ipv4Addr::LOCALHOST.into();
    let v6: IpAddr = Ipv6Addr::LOCALHOST.into();
    let all4: IpAddr = Ipv4Addr::UNSPECIFIED.into();
    let all6: IpAddr = Ipv6Addr::UNSPECIFIED.into();
    let (ssh, engine, other) = (Some(Owner::Process(7)), Some(Owner::Process(8)), Some(Owner::Process(9)));
    let database = Listening::default().noting(1, Listener::Database);
    let sure = [
        // Colima, Lima: one `ssh` alone, on both loopbacks.
        vec![(v4, ssh), (v6, ssh)],
        // `docker-proxy`'s two, on all addresses, seen or not.
        vec![(all4, engine), (all6, other)],
        vec![(all4, None), (all6, None)],
        // A server of another account on both loopbacks.
        vec![(v4, Some(Owner::User(26))), (v6, Some(Owner::User(26)))],
        // A forward on a network address takes nothing of `localhost`.
        vec![(all4, engine), (IpAddr::from([192, 0, 2, 7]), ssh)],
    ];
    let unsure = [
        // `ssh -L` beside a container.
        vec![(v4, ssh), (all4, engine)],
        vec![(v4, ssh), (all6, engine)],
        vec![(v6, ssh), (all4, engine)],
        vec![(v4, ssh), (v6, engine)],
        // The other's owner can't be told.
        vec![(v4, ssh), (all4, None)],
        vec![(v4, None), (all6, None)],
    ];
    for (cases, sign_in) in [(sure.as_slice(), true), (unsure.as_slice(), false)] {
        for sockets in cases {
            let listening = sockets.iter().fold(database.clone(), |l, (at, by)| l.holding(1, *at, *by));
            assert_eq!(may_sign_in(&local(1), &listening), sign_in, "{sockets:?}");
            assert!(may_knock(&local(1), &listening), "still checked for an answer: {sockets:?}");
        }
    }
}

#[test]
fn a_port_an_ssh_forward_names_is_left_alone() {
    let home: PathBuf = std::env::temp_dir().join(format!("jnana-forward-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    // The forward is running: something listens.
    let (port, _) = counting();
    std::fs::write(home.join(".ssh/config"), format!("Host bastion\n  LocalForward 127.0.0.1:{port} db.internal:5432\n")).unwrap();
    let listening = listening_now(&home, &[port]);
    assert_eq!(listening.of(port), Listener::Forward);
    assert!(!may_knock(&local(port), &listening));
    assert!(!may_sign_in(&local(port), &listening));
    std::fs::remove_dir_all(&home).unwrap();
}
