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
    send_again(&p);
    open(&p);
    open(&p);
    assert_eq!(asked.load(Ordering::SeqCst), 3, "once more, exactly once");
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
