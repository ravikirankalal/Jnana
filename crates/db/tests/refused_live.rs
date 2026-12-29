//! An open connection whose password stops being taken, against the local
//! PostgreSQL behind a relay that counts the sign-ins it turns away: the
//! cancel, query, terminal and metadata sessions and a reconnect share one
//! refusal, and a sign-in that works clears it.
//! Run with `JNANA_LIVE_TESTS=1 cargo test -p jnana-db --test refused_live`.
//!
//! Not here: what needs no server (`refused.rs`).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use jnana_db::console::ConsoleDefaults;
use jnana_db::{ActivityLog, Borrower, Connection, ConnectionProfile, Engine, MetaRequest, TlsMode, send_again};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};

struct Door {
    /// Sign-ins still let through to the server.
    open: AtomicUsize,
    refused: AtomicUsize,
}

impl Door {
    fn refused(&self) -> usize {
        self.refused.load(Ordering::SeqCst)
    }
}

async fn relay(open: usize) -> (Arc<Door>, ConnectionProfile) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let port = listener.local_addr().expect("an address").port();
    let door = Arc::new(Door { open: AtomicUsize::new(open), refused: AtomicUsize::new(0) });
    let shared = door.clone();
    tokio::spawn(async move {
        while let Ok((mut client, _)) = listener.accept().await {
            let door = shared.clone();
            tokio::spawn(async move {
                let mut first = vec![0u8; 4096];
                let Ok(n) = client.read(&mut first).await else { return };
                if n == 0 {
                    return;
                }
                if door.open.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |left| left.checked_sub(1)).is_err() {
                    door.refused.fetch_add(1, Ordering::SeqCst);
                    let body = "SFATAL\0VFATAL\0C28P01\0Mpassword authentication failed for user \"postgres\"\0\0";
                    let mut packet = vec![b'E'];
                    packet.extend((body.len() as u32 + 4).to_be_bytes());
                    packet.extend(body.bytes());
                    let _ = client.write_all(&packet).await;
                    return;
                }
                let Ok(mut server) = TcpStream::connect("127.0.0.1:5432").await else { return };
                if server.write_all(&first[..n]).await.is_ok() {
                    let _ = tokio::io::copy_bidirectional(&mut client, &mut server).await;
                }
            });
        }
    });
    let mut p = ConnectionProfile::new(Engine::Postgres);
    p.host = "127.0.0.1".into();
    p.port = port;
    p.user = "postgres".into();
    p.password = "jnana".into();
    p.database = "shop".into();
    p.tls_mode = TlsMode::Off;
    (door, p)
}

#[test]
fn one_refusal_serves_every_session_of_the_connection() {
    if !std::env::var("JNANA_LIVE_TESTS").is_ok_and(|v| v == "1") {
        eprintln!("skipped: set JNANA_LIVE_TESTS=1 to run live database tests");
        return;
    }
    jnana_db::runtime().block_on(async {
        // The first session signs in; the cancel connection is refused.
        let (door, p) = relay(1).await;
        let conn = Connection::open(p.clone(), ActivityLog::default()).await.expect("connected");
        assert_eq!(door.refused(), 1, "the cancel connection");
        assert!(conn.open_session().await.is_err(), "a query session");
        assert!(conn.open_terminal(Borrower(1), &ConsoleDefaults::default()).await.is_err(), "a terminal");
        assert!(conn.list_columns("public", "customers", MetaRequest::default()).await.is_err(), "the metadata session");
        assert!(conn.sessions()[0].reconnect_staged(|_, _| {}).await.is_err(), "a reconnect");
        assert_eq!(door.refused(), 1, "nothing more reached the server");

        // The person asks, and the password is taken again.
        door.open.store(100, Ordering::SeqCst);
        send_again(&p);
        conn.open_session().await.expect("a query session");
        // What works clears the refusal: a later one is found by trying.
        door.open.store(0, Ordering::SeqCst);
        assert!(conn.open_session().await.is_err());
        assert_eq!(door.refused(), 2);
    });
}
