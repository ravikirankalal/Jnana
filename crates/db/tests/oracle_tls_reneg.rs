//! A TCPS listener that asks for a second TLS handshake (the packet flag
//! 0x08) gets one over the same socket, and the connect request again (the
//! vendored oracle-rs's patch 52).
//!
//! Not here: the certificate checks themselves (`tls.rs`).

use std::path::PathBuf;
use std::sync::Arc;

use oracle_rs::{Config, Connection, TlsConfig};
use rustls::ServerConfig;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

const CONNECT: u8 = 1;
const RESEND: u8 = 11;
const TLS_RENEG: u8 = 0x08;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tls").join(name)
}

fn acceptor() -> TlsAcceptor {
    let pem = std::fs::read(fixture("server.pem")).unwrap();
    let certs: Vec<CertificateDer<'static>> = rustls_pemfile::certs(&mut pem.as_slice()).map(Result::unwrap).collect();
    let pem = std::fs::read(fixture("server.key")).unwrap();
    let key: PrivateKeyDer<'static> = rustls_pemfile::private_key(&mut pem.as_slice()).unwrap().unwrap();
    let config = ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .unwrap();
    TlsAcceptor::from(Arc::new(config))
}

/// The type of the next TNS packet, its body read.
async fn packet(from: &mut (impl AsyncReadExt + Unpin)) -> u8 {
    let mut header = [0u8; 8];
    from.read_exact(&mut header).await.unwrap();
    let mut body = vec![0u8; u16::from_be_bytes([header[0], header[1]]) as usize - 8];
    from.read_exact(&mut body).await.unwrap();
    header[4]
}

#[test]
fn a_listener_that_asks_for_a_new_handshake_gets_one() {
    jnana_db::runtime().block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let served = tokio::spawn(async move {
            let tls = acceptor();
            let (socket, _) = listener.accept().await.unwrap();
            let mut first = tls.accept(socket).await.expect("the first handshake");
            let asked_first = packet(&mut first).await;
            first.write_all(&[0, 8, 0, 0, RESEND, TLS_RENEG, 0, 0]).await.unwrap();
            first.flush().await.unwrap();
            let (socket, _) = first.into_inner();
            let mut second = tls.accept(socket).await.expect("the second handshake");
            (asked_first, packet(&mut second).await)
        });
        let limit = std::time::Duration::from_secs(20);
        let tls = TlsConfig::new().with_ca_cert(fixture("ca.pem").to_string_lossy()).with_server_name("localhost");
        let config = Config::new("127.0.0.1", port, "here", "ann", "secret").tls_config(tls);
        let connected = tokio::time::timeout(limit, Connection::connect_with_config(config)).await;
        let asked = tokio::time::timeout(limit, served).await.expect("the listener is done").unwrap();
        assert_eq!(asked, (CONNECT, CONNECT));
        assert!(connected.expect("the connect ended").is_err(), "no server behind the listener");
    });
}
