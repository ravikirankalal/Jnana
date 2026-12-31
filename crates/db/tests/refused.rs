//! A password a server refused is not sent again by itself, counted at the
//! server: a fake PostgreSQL that turns every sign-in away.
//!
//! Not here: SSH secrets (`src/ssh/tests.rs`), the lanes and terminals of an
//! open connection (`refused_live.rs`), the buttons that ask again
//! (`jnana`'s `refused_buttons`).

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use jnana_db::{ActivityLog, Connection, ConnectionProfile, Engine, TlsMode, send_again};

/// A server that refuses every sign-in, and how many reached it. A
/// connection that says nothing (the reach check) isn't one.
fn refusing() -> (u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    std::thread::spawn(move || {
        for mut socket in listener.incoming().flatten() {
            let count = count.clone();
            std::thread::spawn(move || {
                let mut said = [0u8; 4096];
                if socket.read(&mut said).is_ok_and(|n| n > 0) {
                    count.fetch_add(1, Ordering::SeqCst);
                    let body = "SFATAL\0VFATAL\0C28P01\0Mpassword authentication failed for user \"ann\"\0\0";
                    let mut packet = vec![b'E'];
                    packet.extend((body.len() as u32 + 4).to_be_bytes());
                    packet.extend(body.bytes());
                    let _ = socket.write_all(&packet);
                }
            });
        }
    });
    (port, asked)
}

fn profile(port: u16, user: &str, password: &str) -> ConnectionProfile {
    let mut p = ConnectionProfile::new(Engine::Postgres);
    p.host = "127.0.0.1".into();
    p.port = port;
    p.user = user.into();
    p.password = password.into();
    p.tls_mode = TlsMode::Off;
    p
}

/// What opening `p` says; it never opens here.
fn open(p: &ConnectionProfile) -> String {
    let failed = jnana_db::runtime().block_on(Connection::open(p.clone(), ActivityLog::default())).err().expect("refused");
    failed.to_string()
}

#[test]
fn a_refused_password_reaches_the_server_once() {
    let (port, asked) = refusing();
    let p = profile(port, "ann", "stale");
    let first = open(&p);
    for _ in 0..4 {
        let again = open(&p);
        assert!(again.contains("password authentication failed") && again.contains("hasn’t sent it again"), "{again}");
    }
    assert!(!first.contains("hasn’t sent it again"), "{first}");
    assert_eq!(asked.load(Ordering::SeqCst), 1);
}

#[test]
fn a_changed_password_goes_at_once_and_try_again_sends_once_more() {
    let (port, asked) = refusing();
    let mut p = profile(port, "ann", "stale");
    open(&p);
    p.password = "changed".into();
    open(&p);
    assert_eq!(asked.load(Ordering::SeqCst), 2, "a changed secret");
    // What asks the keychain again before Try again sends.
    assert!(jnana_db::was_refused(&p));
    send_again(&p);
    assert!(!jnana_db::was_refused(&p));
    open(&p);
    open(&p);
    assert_eq!(asked.load(Ordering::SeqCst), 3, "once more, exactly once");
}

/// A server that answers every connection with `packet`: at once when it
/// `speaks_first` (MySQL), else when asked, after `slow`. Counts the
/// connections made, and those that said something.
fn answering(packet: Vec<u8>, speaks_first: bool, slow: Duration) -> (u16, Arc<AtomicUsize>, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (made, said) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (connections, sayings) = (made.clone(), said.clone());
    std::thread::spawn(move || {
        for mut socket in listener.incoming().flatten() {
            connections.fetch_add(1, Ordering::SeqCst);
            let (packet, sayings) = (packet.clone(), sayings.clone());
            std::thread::spawn(move || {
                let mut heard = [0u8; 4096];
                if !speaks_first {
                    if !socket.read(&mut heard).is_ok_and(|n| n > 0) {
                        return;
                    }
                    sayings.fetch_add(1, Ordering::SeqCst);
                    std::thread::sleep(slow);
                }
                let _ = socket.write_all(&packet);
            });
        }
    });
    (port, made, said)
}

fn postgres_error(code: &str, message: &str) -> Vec<u8> {
    let body = format!("SFATAL\0VFATAL\0C{code}\0M{message}\0\0");
    let mut packet = vec![b'E'];
    packet.extend((body.len() as u32 + 4).to_be_bytes());
    packet.extend(body.bytes());
    packet
}

/// A MySQL ERR packet sent in place of the greeting.
fn mysql_error(number: u16, message: &str) -> Vec<u8> {
    let mut body = vec![0xff];
    body.extend(number.to_le_bytes());
    body.extend(message.bytes());
    let mut packet = (body.len() as u32).to_le_bytes()[..3].to_vec();
    packet.push(0);
    packet.extend(body);
    packet
}

#[test]
fn a_refusal_that_says_nothing_of_the_password_is_not_remembered() {
    let rules = postgres_error("28000", "no pg_hba.conf entry for host");
    let (port, _, said) = answering(rules, false, Duration::ZERO);
    let p = profile(port, "ann", "right");
    open(&p);
    let again = open(&p);
    assert!(!again.contains("hasn’t sent it again"), "{again}");
    assert_eq!(said.load(Ordering::SeqCst), 2, "a VPN not up yet: tried again");

    // MySQL: the reach check connects too, so a held try is one connection.
    for (number, sent) in [(1130, 2), (1045, 1)] {
        let (port, made, _) = answering(mysql_error(number, "refused"), true, Duration::ZERO);
        let mut p = profile(port, "ann", "stale");
        p.engine = Engine::MySql;
        open(&p);
        let before = made.load(Ordering::SeqCst);
        open(&p);
        assert_eq!(made.load(Ordering::SeqCst) - before, sent, "ERROR {number}");
    }
}

#[test]
fn a_refusal_slower_than_its_caller_is_still_heard() {
    let wrong = postgres_error("28P01", "password authentication failed for user \"ann\"");
    let (port, _, said) = answering(wrong, false, Duration::from_secs(2));
    let p = profile(port, "ann", "stale");
    let gave_up = jnana_db::runtime().block_on(async {
        jnana_db::within_limit(Duration::from_millis(500), Connection::open(p.clone(), ActivityLog::default())).await
    });
    assert!(gave_up.is_none(), "the caller's limit passed first");
    // Meanwhile the next try waits for that one's answer.
    let again = open(&p);
    assert!(again.contains("hasn’t sent it again"), "{again}");
    assert_eq!(said.load(Ordering::SeqCst), 1);
}

#[test]
fn profiles_of_one_account_share_the_refusal_and_others_dont() {
    let (port, asked) = refusing();
    let mut first = profile(port, "ann", "stale");
    first.database = "shop".into();
    open(&first);
    let mut second = profile(port, "ann", "stale");
    second.database = "crm".into();
    open(&second);
    assert_eq!(asked.load(Ordering::SeqCst), 1, "the same user and server");
    open(&profile(port, "bea", "stale"));
    assert_eq!(asked.load(Ordering::SeqCst), 2, "another user");
    let (other, asked_there) = refusing();
    open(&profile(other, "ann", "stale"));
    assert_eq!(asked_there.load(Ordering::SeqCst), 1, "another server");
}
