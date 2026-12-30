//! What Jnana tells when a server closes a connection or turns it away, and
//! what became of the rows of a load that failed.
//!
//! Not here: a connection lost under a running statement against a real
//! server (`live.rs`).

use std::io::{Read, Write};
use std::net::TcpListener;

use jnana_db::console::{AfterLoad, after_failed_load};
use jnana_db::error::{SERVER_CLOSED, is_closed_connection};
use jnana_db::{ActivityLog, CommitUnknown, ConnectError, Connection, ConnectionProfile, Engine, SessionEnd, TlsMode, commit_cut_by};

/// A server that greets every connection with `reply` and closes it. With
/// `speaks_first` it doesn't wait to be asked.
fn serving(reply: Vec<u8>, speaks_first: bool) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut socket in listener.incoming().flatten() {
            let reply = reply.clone();
            std::thread::spawn(move || {
                let mut asked = [0u8; 4096];
                if speaks_first || socket.read(&mut asked).is_ok_and(|n| n > 0) {
                    let _ = socket.write_all(&reply);
                }
            });
        }
    });
    port
}

fn refused(engine: Engine, port: u16) -> ConnectError {
    let mut p = ConnectionProfile::new(engine);
    p.host = "127.0.0.1".into();
    p.port = port;
    p.user = "ann".into();
    p.tls_mode = TlsMode::Off;
    let failed = jnana_db::runtime().block_on(Connection::open(p, ActivityLog::default())).err().expect("refused");
    ConnectError::from_anyhow(&failed).expect("a connect error").clone()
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
fn a_server_without_a_free_connection_is_named_as_that() {
    let pg = refused(Engine::Postgres, serving(postgres_error("53300", "sorry, too many clients already"), false));
    let my = refused(Engine::MySql, serving(mysql_error(1040, "Too many connections"), true));
    for e in [pg, my] {
        assert_eq!(e.title, "The server has no free connection for ann.", "{e}");
        assert_eq!(e.hint, "Close other programs’ connections, or raise its limit; then Try again.");
        assert!(e.message.contains("oo many"), "the server's words are kept: {}", e.message);
    }
}

#[test]
fn a_locked_account_and_an_expired_password_have_their_own_titles() {
    let locked = mysql_error(3118, "Access denied for user 'ann'@'localhost'. Account is locked.");
    let e = refused(Engine::MySql, serving(locked, true));
    assert_eq!((e.title.as_str(), e.short()), ("The account ann is locked.", "Account locked"));
    let expired = mysql_error(1862, "Your password has expired.");
    let e = refused(Engine::MySql, serving(expired, true));
    assert_eq!((e.title.as_str(), e.short()), ("The password of ann has expired.", "Password expired"));
}

#[test]
fn a_closed_connection_is_said_plainly_and_the_drivers_words_are_details() {
    for engine in [Engine::Postgres, Engine::MySql] {
        let e = refused(engine, serving(Vec::new(), true));
        assert_eq!(e.title, SERVER_CLOSED, "{e}");
        assert!(!e.message.is_empty());
        assert!(!e.to_string().contains(&e.message), "{e}");
    }
    for raw in [
        "error communicating with database: peer closed connection without sending TLS close_notify: https://docs.rs/rustls/",
        "expected to read 5 bytes, got 0 bytes at EOF",
        "I/O error: early eof",
    ] {
        assert!(is_closed_connection(raw), "{raw}");
    }
    assert!(!is_closed_connection("ERROR 42601: syntax error at or near \"early eof\""), "the server answered");
}

/// The reason every surface gives comes from why the session ended, never
/// from the words of an error: the same end, the same words.
#[test]
fn the_end_of_a_session_is_told_one_way() {
    for (end, cut, why) in [
        (SessionEnd::Stop, "Cancelling closed the connection", "cancelling closed it"),
        (SessionEnd::AgentStop("LedgerBot".into()), "An agent’s Stop closed the connection", "LedgerBot’s Stop closed it"),
        (SessionEnd::TimeLimit, "The time limit closed the connection", "the statement’s time limit closed it"),
        (SessionEnd::Closed, "The connection was closed", "it was closed"),
        (SessionEnd::TunnelClosed, "The SSH tunnel closed", "its SSH tunnel closed"),
        (SessionEnd::JnanaStop, "Jnana’s stop closed the connection", "Jnana stopped the statement, which closed it"),
        (SessionEnd::SetAside(None), "Jnana closed the connection", "Jnana closed it: it could not vouch for it"),
        (SessionEnd::SetAside(Some("A fault inside Jnana.".into())), "Jnana closed the connection", "Jnana closed it: A fault inside Jnana"),
        (SessionEnd::Server(None), "The server ended the session", "the server ended it"),
        (SessionEnd::Unknown, "The connection dropped", "the server ended it or the network dropped"),
    ] {
        assert_eq!(commit_cut_by(Some(&end)), cut);
        assert_eq!(end.why(), why);
        let said = CommitUnknown { error: "early eof".into(), end: Some(end) }.to_string();
        assert!(said.starts_with(&format!("Outcome unknown. {cut} while COMMIT ran")), "{said}");
    }
    let server = SessionEnd::Server(Some("FATAL 57P01: terminating connection".into()));
    assert_eq!(server.why(), "the server ended it: FATAL 57P01: terminating connection");
    // Words that mention a stop don't make it one.
    let said = CommitUnknown { error: "No longer waiting: …".into(), end: None }.to_string();
    assert!(said.starts_with("Outcome unknown. The connection dropped while COMMIT ran"), "{said}");
}

#[test]
fn a_failed_load_says_what_became_of_the_rows_already_sent() {
    let said = |after| after_failed_load(500, Engine::Postgres, after).unwrap();
    assert_eq!(said(AfterLoad::Lost), "None of the 500 rows already sent were kept: the server undoes them with the lost connection.");
    assert_eq!(said(AfterLoad::LostCommitting), "500 rows were committed before this. Whether the next rows were saved is unknown.");
    assert_eq!(said(AfterLoad::Open), "500 rows are loaded and not committed yet.");
    assert!(said(AfterLoad::Failed).starts_with("None of the 500 rows"));
    assert_eq!(said(AfterLoad::Committed), "500 rows were loaded and committed before this error.");
    assert!(after_failed_load(1, Engine::MySql, AfterLoad::Lost).unwrap().contains("MyISAM"));
    assert_eq!(after_failed_load(0, Engine::Oracle, AfterLoad::Open), None);
}
