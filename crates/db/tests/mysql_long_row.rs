//! A MySQL row whose first column is 16 MiB or more is read as a row, not as
//! the end of the rows (the vendored sqlx-mysql's patch 5), and a ping's
//! status flags are kept (patch 6).
//!
//! Not here: how long values are shown (`long_values.rs`).

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};

use sqlx::mysql::{MySqlConnectOptions, MySqlSslMode};
use sqlx::{ConnectOptions, Row};

const PART: usize = 0xFF_FF_FF;

/// Sends `payload` as protocol packets from `sequence` on.
fn send(socket: &mut TcpStream, sequence: &mut u8, payload: &[u8]) -> std::io::Result<()> {
    let mut rest = payload;
    loop {
        let size = rest.len().min(PART);
        socket.write_all(&(size as u32).to_le_bytes()[..3])?;
        socket.write_all(&[*sequence])?;
        socket.write_all(&rest[..size])?;
        *sequence = sequence.wrapping_add(1);
        rest = &rest[size..];
        if size < PART {
            return Ok(());
        }
    }
}

fn receive(socket: &mut TcpStream) -> std::io::Result<()> {
    let mut header = [0u8; 4];
    socket.read_exact(&mut header)?;
    let size = u32::from_le_bytes([header[0], header[1], header[2], 0]) as usize;
    socket.read_exact(&mut vec![0; size])
}

fn greeting() -> Vec<u8> {
    // PROTOCOL_41, SECURE_CONNECTION, PLUGIN_AUTH, DEPRECATE_EOF and the
    // plain ones.
    let capabilities: u32 = 1 | 0x200 | 0x2000 | 0x8000 | 0x1_0000 | 0x2_0000 | 0x8_0000 | 0x100_0000;
    let mut p = vec![10];
    p.extend(b"8.0.36\0");
    p.extend(1u32.to_le_bytes());
    p.extend(b"abcdefgh\0");
    p.extend((capabilities as u16).to_le_bytes());
    p.push(45);
    p.extend(2u16.to_le_bytes());
    p.extend(((capabilities >> 16) as u16).to_le_bytes());
    p.push(21);
    p.extend([0; 10]);
    p.extend(b"ijklmnopqrst\0mysql_native_password\0");
    p
}

/// A binary BLOB column named `a`.
fn column() -> Vec<u8> {
    let mut p = Vec::new();
    for word in ["def", "", "", "", "a", ""] {
        p.push(word.len() as u8);
        p.extend(word.bytes());
    }
    p.push(0x0c);
    p.extend(63u16.to_le_bytes());
    p.extend(u32::MAX.to_le_bytes());
    p.push(0xfc);
    p.extend(0x80u16.to_le_bytes());
    p.extend([0, 0, 0]);
    p
}

/// Answers one query with two rows: `long` bytes, then one.
fn serve(listener: TcpListener, long: usize) -> std::io::Result<()> {
    let (mut socket, _) = listener.accept()?;
    send(&mut socket, &mut 0, &greeting())?;
    receive(&mut socket)?;
    send(&mut socket, &mut 2, &[0, 0, 0, 2, 0, 0, 0])?;
    receive(&mut socket)?;
    let mut sequence = 1;
    send(&mut socket, &mut sequence, &[1])?;
    send(&mut socket, &mut sequence, &column())?;
    let mut row = vec![0xfe];
    row.extend((long as u64).to_le_bytes());
    row.resize(row.len() + long, b'x');
    send(&mut socket, &mut sequence, &row)?;
    send(&mut socket, &mut sequence, &[1, b'y'])?;
    send(&mut socket, &mut sequence, &[0xfe, 0, 0, 2, 0, 0, 0])?;
    // Until the client hangs up.
    let _ = receive(&mut socket);
    Ok(())
}

/// Answers a query with two rows whose closing packet says more than 9
/// bytes, then a second statement.
fn serve_two(listener: TcpListener) -> std::io::Result<()> {
    let (mut socket, _) = listener.accept()?;
    send(&mut socket, &mut 0, &greeting())?;
    receive(&mut socket)?;
    send(&mut socket, &mut 2, &[0, 0, 0, 2, 0, 0, 0])?;
    receive(&mut socket)?;
    let mut sequence = 1;
    send(&mut socket, &mut sequence, &[1])?;
    send(&mut socket, &mut sequence, &column())?;
    send(&mut socket, &mut sequence, &[1, b'x'])?;
    send(&mut socket, &mut sequence, &[1, b'y'])?;
    let mut closing = vec![0xfe, 0, 0, 2, 0, 0, 0];
    closing.extend(b"some words about it");
    send(&mut socket, &mut sequence, &closing)?;
    receive(&mut socket)?;
    send(&mut socket, &mut 1, &[0, 0, 0, 2, 0, 0, 0])?;
    let _ = receive(&mut socket);
    Ok(())
}

/// The reader that skips the rest of a result takes the same closing packet.
#[test]
fn a_result_left_early_is_drained_to_its_long_closing_packet() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || serve_two(listener));
    jnana_db::runtime().block_on(async {
        let mut connection = plain(port).connect().await.expect("connected");
        let first = sqlx::raw_sql("SELECT a FROM t").fetch_optional(&mut connection).await.expect("a row");
        assert!(first.is_some());
        let next = sqlx::raw_sql("DO 1").execute(&mut connection);
        tokio::time::timeout(std::time::Duration::from_secs(5), next).await.expect("not stuck").expect("done");
    });
    server.join().unwrap().unwrap();
}

/// A connection that sends nothing of its own after signing in.
fn plain(port: u16) -> MySqlConnectOptions {
    MySqlConnectOptions::new()
        .host("127.0.0.1")
        .port(port)
        .username("ann")
        .ssl_mode(MySqlSslMode::Disabled)
        .pipes_as_concat(false)
        .no_engine_substitution(false)
        .timezone(None)
        .set_names(false)
}

/// Answers a statement with "a transaction is open", then a ping with "none
/// is".
fn serve_ping(listener: TcpListener) -> std::io::Result<()> {
    let (mut socket, _) = listener.accept()?;
    send(&mut socket, &mut 0, &greeting())?;
    receive(&mut socket)?;
    send(&mut socket, &mut 2, &[0, 0, 0, 2, 0, 0, 0])?;
    receive(&mut socket)?;
    send(&mut socket, &mut 1, &[0, 0, 0, 3, 0, 0, 0])?;
    receive(&mut socket)?;
    send(&mut socket, &mut 1, &[0, 0, 0, 2, 0, 0, 0])?;
    let _ = receive(&mut socket);
    Ok(())
}

/// The vendored ping keeps its answer's status flags (patch 6): after a
/// failed statement they say whether the transaction is still open.
#[test]
fn a_ping_says_whether_a_transaction_is_open() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || serve_ping(listener));
    jnana_db::runtime().block_on(async {
        let mut connection = plain(port).connect().await.expect("connected");
        sqlx::raw_sql("BEGIN").execute(&mut connection).await.expect("done");
        assert!(connection.in_transaction());
        sqlx::Connection::ping(&mut connection).await.expect("answered");
        assert!(!connection.in_transaction());
    });
    server.join().unwrap().unwrap();
}

#[test]
fn a_first_column_of_16_mib_is_a_row() {
    let long = PART + 2;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || serve(listener, long));
    jnana_db::runtime().block_on(async {
        let mut connection = plain(port).connect().await.expect("connected");
        let rows = sqlx::raw_sql("SELECT a FROM t").fetch_all(&mut connection).await.expect("rows");
        let lengths: Vec<usize> = rows.iter().map(|r| r.get::<Vec<u8>, _>(0).len()).collect();
        assert_eq!(lengths, [long, 1]);
    });
    server.join().unwrap().unwrap();
}
