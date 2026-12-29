//! What Jnana contacts without being asked: only databases of this computer,
//! and signs in only where the port's owner is known.
//!
//! Not here: that it happens once per server and user
//! (`connections::discovery`).

use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use jnana_db::found::{Listener, Listening, check_all, check_by_itself, ends_here, listening_now, may_knock, may_sign_in};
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

#[test]
fn a_port_an_ssh_forward_names_is_left_alone() {
    let home: PathBuf = std::env::temp_dir().join(format!("jnana-forward-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    std::fs::write(home.join(".ssh/config"), "Host bastion\n  LocalForward 127.0.0.1:15432 db.internal:5432\n").unwrap();
    let listening = listening_now(&home);
    assert_eq!(listening.of(15432), Listener::Forward);
    assert!(!may_knock(&local(15432), &listening));
    assert!(!may_sign_in(&local(15432), &listening));
    std::fs::remove_dir_all(&home).unwrap();
}
