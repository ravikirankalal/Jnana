//! The `ssh` group's own server, made for one case: russh on a free port with
//! keys made now, taking one key and the password `pw`, forwarding to what it
//! is asked for, and counting every sign-in that reaches it. In front of it is
//! a way that can be frozen (nothing read on or answered) or closed, which is
//! how a case makes the server silent or gone. Lifted from the server of
//! `jnana_db`'s SSH tests.
//!
//! Not here: the cases (`ssh.rs`), what the app keeps of the server's key.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use russh::keys::ssh_key::LineEnding;
use russh::keys::{Algorithm, PrivateKey, PublicKey};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Runtime;

/// The one password it takes.
pub const PASSWORD: &str = "pw";

/// What reached the server.
#[derive(Default)]
struct Counts {
    passwords: AtomicUsize,
    keys: AtomicUsize,
}

#[derive(Clone)]
struct Takes {
    key: PublicKey,
    counts: Arc<Counts>,
}

impl russh::server::Handler for Takes {
    type Error = russh::Error;

    async fn auth_password(&mut self, _user: &str, password: &str) -> Result<russh::server::Auth, Self::Error> {
        self.counts.passwords.fetch_add(1, Ordering::SeqCst);
        Ok(if password == PASSWORD { russh::server::Auth::Accept } else { russh::server::Auth::reject() })
    }

    async fn auth_publickey(&mut self, _user: &str, key: russh::server::VerifiedPublicKey<'_>) -> Result<russh::server::Auth, Self::Error> {
        self.counts.keys.fetch_add(1, Ordering::SeqCst);
        let right = self.key.key_data() == key.public_key.key_data();
        Ok(if right { russh::server::Auth::Accept } else { russh::server::Auth::reject() })
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: russh::Channel<russh::server::Msg>,
        host: &str,
        port: u32,
        _originator: &str,
        _originator_port: u32,
        reply: russh::server::ChannelOpenHandle,
        _session: &mut russh::server::Session,
    ) -> Result<(), Self::Error> {
        match TcpStream::connect((host, port as u16)).await {
            Ok(mut tcp) => {
                reply.accept().await;
                tokio::spawn(async move {
                    let mut stream = channel.into_stream();
                    let _ = tokio::io::copy_bidirectional(&mut tcp, &mut stream).await;
                });
            }
            Err(_) => reply.reject(russh::ChannelOpenFailure::ConnectFailed).await,
        }
        Ok(())
    }
}

/// The way's state, shared with its pumps.
#[derive(Default)]
struct Way {
    frozen: AtomicBool,
    closed: AtomicBool,
    pumps: Mutex<Vec<tokio::task::AbortHandle>>,
}

pub struct SshServer {
    /// Where a client connects.
    pub port: u16,
    /// Its host key as a known_hosts line.
    pub known_hosts: String,
    /// The private key it takes, as a key file holds it.
    pub client_key: String,
    counts: Arc<Counts>,
    way: Arc<Way>,
    tasks: Vec<tokio::task::AbortHandle>,
}

impl SshServer {
    pub fn start(runtime: &Runtime) -> anyhow::Result<Self> {
        let host = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)?;
        let client = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)?;
        let counts = Arc::new(Counts::default());
        let takes = Takes { key: client.public_key().clone(), counts: counts.clone() };
        let public = host.public_key().to_openssh()?;
        let client_key = client.to_openssh(LineEnding::LF)?.to_string();
        let config = Arc::new(russh::server::Config {
            keys: vec![host],
            auth_rejection_time: Duration::from_millis(10),
            auth_rejection_time_initial: Some(Duration::ZERO),
            ..Default::default()
        });
        let way = Arc::new(Way::default());
        let (server, front) = runtime.block_on(async { anyhow::Ok((TcpListener::bind("127.0.0.1:0").await?, TcpListener::bind("127.0.0.1:0").await?)) })?;
        let (server_port, port) = (server.local_addr()?.port(), front.local_addr()?.port());
        let serving = runtime.spawn(async move {
            while let Ok((socket, _)) = server.accept().await {
                let (config, takes) = (config.clone(), takes.clone());
                tokio::spawn(async move {
                    if let Ok(session) = russh::server::run_stream(config, socket, takes).await {
                        let _ = session.await;
                    }
                });
            }
        });
        let through = way.clone();
        let fronting = runtime.spawn(async move {
            while let Ok((client, _)) = front.accept().await {
                if through.closed.load(Ordering::SeqCst) {
                    continue;
                }
                let Ok(to) = TcpStream::connect(("127.0.0.1", server_port)).await else { continue };
                let (client_read, client_write) = client.into_split();
                let (server_read, server_write) = to.into_split();
                for (mut from, mut into) in [(client_read, server_write), (server_read, client_write)] {
                    let held = through.clone();
                    let pump = tokio::spawn(async move {
                        let mut chunk = [0u8; 8192];
                        while let Ok(n @ 1..) = from.read(&mut chunk).await {
                            // Frozen: held, as TCP holds it, and nothing closed.
                            while held.frozen.load(Ordering::SeqCst) {
                                tokio::time::sleep(Duration::from_millis(20)).await;
                            }
                            if into.write_all(&chunk[..n]).await.is_err() {
                                break;
                            }
                        }
                    });
                    through.pumps.lock().unwrap_or_else(|e| e.into_inner()).push(pump.abort_handle());
                }
            }
        });
        Ok(Self {
            port,
            known_hosts: format!("[127.0.0.1]:{port} {public}\n"),
            client_key,
            counts,
            way,
            tasks: vec![serving.abort_handle(), fronting.abort_handle()],
        })
    }

    pub fn passwords(&self) -> usize {
        self.counts.passwords.load(Ordering::SeqCst)
    }

    pub fn keys(&self) -> usize {
        self.counts.keys.load(Ordering::SeqCst)
    }

    pub fn reset_counts(&self) {
        self.counts.passwords.store(0, Ordering::SeqCst);
        self.counts.keys.store(0, Ordering::SeqCst);
    }

    /// Stops reading and answering, or goes on.
    pub fn freeze(&self, frozen: bool) {
        self.way.frozen.store(frozen, Ordering::SeqCst);
    }

    /// Closes every connection and takes no new one.
    pub fn close(&self) {
        self.way.closed.store(true, Ordering::SeqCst);
        self.way.pumps.lock().unwrap_or_else(|e| e.into_inner()).drain(..).for_each(|pump| pump.abort());
    }

    pub fn reopen(&self) {
        self.way.closed.store(false, Ordering::SeqCst);
    }
}

impl Drop for SshServer {
    fn drop(&mut self) {
        self.close();
        self.tasks.iter().for_each(tokio::task::AbortHandle::abort);
    }
}
