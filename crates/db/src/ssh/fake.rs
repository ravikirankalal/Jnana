//! A stand-in SSH host for headless tests of what a press in the app sends:
//! one password is right, every one that reaches it is kept, and it forwards
//! nowhere.
//!
//! Not here: the tunnel's own tests and their fuller server (`tests`).

use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;

/// RFC 8410's example key.
const HOST_KEY: &str = "-----BEGIN PRIVATE KEY-----
MC4CAQAwBQYDK2VwBCIEINTuctv5E1hK1bbY8fdp+K06/nwoy/HU++CXqI9EdVhC
-----END PRIVATE KEY-----
";

#[derive(Clone)]
struct Host {
    right: String,
    tried: Arc<Mutex<Vec<String>>>,
}

impl russh::server::Handler for Host {
    type Error = russh::Error;

    async fn auth_password(&mut self, _user: &str, password: &str) -> Result<russh::server::Auth, Self::Error> {
        self.tried.lock().push(password.to_string());
        Ok(if password == self.right { russh::server::Auth::Accept } else { russh::server::Auth::reject() })
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        _channel: russh::Channel<russh::server::Msg>,
        _host: &str,
        _port: u32,
        _originator: &str,
        _originator_port: u32,
        reply: russh::server::ChannelOpenHandle,
        _session: &mut russh::server::Session,
    ) -> Result<(), Self::Error> {
        reply.reject(russh::ChannelOpenFailure::ConnectFailed).await;
        Ok(())
    }
}

/// Listens on this computer until the process ends. Returns the port, and the
/// passwords that reached it, in order.
pub fn fake_ssh(right: &str) -> (u16, Arc<Mutex<Vec<String>>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port for the test");
    let port = listener.local_addr().expect("its address").port();
    listener.set_nonblocking(true).expect("a listener tokio takes");
    let tried = Arc::new(Mutex::new(Vec::new()));
    let host = Host { right: right.to_string(), tried: tried.clone() };
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
        runtime.block_on(async move {
            let config = Arc::new(russh::server::Config {
                keys: vec![russh::keys::decode_secret_key(HOST_KEY, None).expect("the host key")],
                auth_rejection_time: Duration::from_millis(10),
                auth_rejection_time_initial: Some(Duration::ZERO),
                ..Default::default()
            });
            let listener = tokio::net::TcpListener::from_std(listener).expect("the listener");
            while let Ok((socket, _)) = listener.accept().await {
                let (config, host) = (config.clone(), host.clone());
                tokio::spawn(async move {
                    if let Ok(session) = russh::server::run_stream(config, socket, host).await {
                        let _ = session.await;
                    }
                });
            }
        });
    });
    (port, tried)
}
