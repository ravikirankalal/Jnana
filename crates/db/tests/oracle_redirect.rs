//! A listener that answers REDIRECT is followed (the vendored oracle-rs's
//! patch 48), and one reached through a tunnel says where it sends to.
//!
//! Not here: what a redirected server then does.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;

use oracle_rs::{Config, Connection, Error};

/// A TNS packet with a 2-byte length.
fn packet(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut p = ((body.len() + 8) as u16).to_be_bytes().to_vec();
    p.extend([0, 0, kind, 0, 0, 0]);
    p.extend_from_slice(body);
    p
}

/// The next packet: its header and body.
fn receive(socket: &mut std::net::TcpStream) -> (Vec<u8>, Vec<u8>) {
    let mut header = vec![0u8; 8];
    socket.read_exact(&mut header).unwrap();
    let mut body = vec![0u8; u16::from_be_bytes([header[0], header[1]]) as usize - 8];
    socket.read_exact(&mut body).unwrap();
    (header, body)
}

/// A listener that redirects its first caller to `port`, the address and
/// connect data in a packet of their own.
fn redirecting(port: u16) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let own = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        receive(&mut socket);
        let data = format!("(ADDRESS=(PROTOCOL=TCP)(HOST=127.0.0.1)(PORT={port}))\0(DESCRIPTION=(CONNECT_DATA=(SERVICE_NAME=there)(INSTANCE_NAME=n2)))");
        socket.write_all(&packet(5, &(data.len() as u16).to_be_bytes())).unwrap();
        // The data flags of a DATA packet, then the redirect's data.
        let mut body = vec![0, 0];
        body.extend(data.bytes());
        socket.write_all(&packet(6, &body)).unwrap();
        let _ = socket.read(&mut [0u8; 64]);
    });
    own
}

/// The listener redirected to: passes on the first packet it got, and hangs
/// up.
fn target() -> (u16, mpsc::Receiver<(Vec<u8>, Vec<u8>)>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        tx.send(receive(&mut socket)).unwrap();
    });
    (port, rx)
}

fn connect(port: u16, follow: bool) -> Error {
    let config = Config::new("127.0.0.1", port, "here", "ann", "secret").follow_redirects(follow);
    jnana_db::runtime().block_on(Connection::connect_with_config(config)).err().expect("no server behind the fakes")
}

#[test]
fn a_redirect_is_followed_with_its_connect_data_and_flag() {
    let (there, got) = target();
    connect(redirecting(there), true);
    let (header, body) = got.recv_timeout(std::time::Duration::from_secs(5)).expect("the second listener was called");
    assert_eq!(header[4], 1, "a CONNECT");
    assert_eq!(header[5] & 0x04, 0x04, "flagged as redirected");
    assert!(String::from_utf8_lossy(&body).contains("(INSTANCE_NAME=n2)"), "with the redirect's connect data");
}

#[test]
fn through_a_tunnel_the_address_is_named() {
    let (there, got) = target();
    let said = connect(redirecting(there), false).to_string();
    assert!(said.contains(&format!("sends the connection on to 127.0.0.1:{there}, which the tunnel doesn’t forward")), "{said}");
    assert!(got.try_recv().is_err(), "not called");
}
