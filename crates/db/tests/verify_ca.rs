//! "Verify CA" connects through the drivers in a process where nothing chose
//! a TLS provider (this test binary is its own): against a fake PostgreSQL
//! and a fake MySQL that speak TLS and then turn the password away. Also a
//! panic turned into an error's words.
//!
//! Not here: the certificate checks themselves (`tls.rs`).

use std::path::PathBuf;
use std::sync::Arc;

use jnana_db::{ActivityLog, ConnectError, ConnectErrorKind, Connection, ConnectionProfile, Engine, TlsMode};
use rustls::ServerConfig;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tls").join(name)
}

fn acceptor() -> TlsAcceptor {
    let pem = std::fs::read(fixture("server.pem")).unwrap();
    let certs: Vec<CertificateDer<'static>> = rustls_pemfile::certs(&mut pem.as_slice()).map(Result::unwrap).collect();
    let pem = std::fs::read(fixture("server.key")).unwrap();
    let key: PrivateKeyDer<'static> = rustls_pemfile::private_key(&mut pem.as_slice()).unwrap().unwrap();
    // The server names its provider, so it chooses none for the process.
    let config = ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .unwrap();
    TlsAcceptor::from(Arc::new(config))
}

async fn postgres(mut socket: TcpStream, tls: TlsAcceptor) -> std::io::Result<()> {
    let mut request = [0u8; 8];
    socket.read_exact(&mut request).await?;
    socket.write_all(b"S").await?;
    let mut secured = tls.accept(socket).await?;
    let mut startup = [0u8; 1024];
    if secured.read(&mut startup).await? > 0 {
        let body = "SFATAL\0VFATAL\0C28P01\0Mpassword authentication failed for user \"ann\"\0\0";
        let mut error = vec![b'E'];
        error.extend((body.len() as u32 + 4).to_be_bytes());
        error.extend(body.bytes());
        secured.write_all(&error).await?;
        secured.flush().await?;
    }
    Ok(())
}

async fn packet(to: &mut (impl AsyncWriteExt + Unpin), sequence: u8, body: &[u8]) -> std::io::Result<()> {
    to.write_all(&(body.len() as u32).to_le_bytes()[..3]).await?;
    to.write_all(&[sequence]).await?;
    to.write_all(body).await?;
    to.flush().await
}

async fn read_packet(from: &mut (impl AsyncReadExt + Unpin)) -> std::io::Result<()> {
    let mut header = [0u8; 4];
    from.read_exact(&mut header).await?;
    let size = u32::from_le_bytes([header[0], header[1], header[2], 0]) as usize;
    from.read_exact(&mut vec![0; size]).await?;
    Ok(())
}

async fn mysql(mut socket: TcpStream, tls: TlsAcceptor) -> std::io::Result<()> {
    // PROTOCOL_41, SSL, SECURE_CONNECTION, PLUGIN_AUTH and the plain ones.
    let capabilities: u32 = 1 | 0x200 | 0x800 | 0x2000 | 0x8000 | 0x8_0000 | 0x100_0000;
    let mut greeting = vec![10];
    greeting.extend(b"8.0.36\0");
    greeting.extend(1u32.to_le_bytes());
    greeting.extend(b"abcdefgh\0");
    greeting.extend((capabilities as u16).to_le_bytes());
    greeting.push(45);
    greeting.extend(2u16.to_le_bytes());
    greeting.extend(((capabilities >> 16) as u16).to_le_bytes());
    greeting.push(21);
    greeting.extend([0; 10]);
    greeting.extend(b"ijklmnopqrst\0mysql_native_password\0");
    packet(&mut socket, 0, &greeting).await?;
    read_packet(&mut socket).await?;
    let mut secured = tls.accept(socket).await?;
    read_packet(&mut secured).await?;
    let mut error = vec![0xff];
    error.extend(1045u16.to_le_bytes());
    error.extend(b"#28000Access denied for user 'ann'@'localhost'");
    packet(&mut secured, 3, &error).await
}

#[test]
fn verify_ca_reaches_the_server_on_both_drivers() {
    for engine in [Engine::Postgres, Engine::MySql] {
        let failed = jnana_db::runtime().block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let tls = acceptor();
            tokio::spawn(async move {
                while let Ok((socket, _)) = listener.accept().await {
                    let tls = tls.clone();
                    tokio::spawn(async move {
                        let _ = match engine {
                            Engine::Postgres => postgres(socket, tls).await,
                            _ => mysql(socket, tls).await,
                        };
                    });
                }
            });
            let mut p = ConnectionProfile::new(engine);
            p.host = "localhost".into();
            p.port = port;
            p.user = "ann".into();
            p.password = "no".into();
            p.tls_mode = TlsMode::VerifyCa;
            p.ca_cert = Some(fixture("ca.pem"));
            Connection::open(p, ActivityLog::default()).await.err().expect("the password is refused")
        });
        let e = ConnectError::from_anyhow(&failed).unwrap_or_else(|| panic!("{engine:?}: {failed:#}"));
        assert_eq!(e.kind, ConnectErrorKind::AuthFailed, "{engine:?}: {e}");
    }
}

#[test]
fn a_panic_comes_back_as_words() {
    let said = jnana_db::runtime().block_on(jnana_db::contained("connecting", async { panic!("no {}", "provider") }));
    assert_eq!(said.map(|()| ()), Err("Jnana hit an internal error while connecting: no provider".to_string()));
}
