//! Signing in and forwarding against the library's own SSH server and agent,
//! with a home folder of each test's own.
//! Not here: the dialog's words for any of it (`jnana-connections`).

use std::borrow::Cow;

use russh::keys::ssh_key::certificate::{Builder, CertType};
use russh::keys::ssh_key::LineEnding;
use russh::keys::{Algorithm, EcdsaCurve, PrivateKey, PublicKey};
use russh::{MethodKind, MethodSet};
use uuid::Uuid;

use super::*;

// Test keys published with the ssh-key crate.
const KEY: &str = "-----BEGIN OPENSSH PRIVATE KEY-----
b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZW
QyNTUxOQAAACCzPq7zfqLffKoBDe/eo04kH2XxtSmk9D7RQyf1xUqrYgAAAJgAIAxdACAM
XQAAAAtzc2gtZWQyNTUxOQAAACCzPq7zfqLffKoBDe/eo04kH2XxtSmk9D7RQyf1xUqrYg
AAAEC2BsIi0QwW2uFscKTUUXNHLsYX4FxlaSDSblbAj7WR7bM+rvN+ot98qgEN796jTiQf
ZfG1KaT0PtFDJ/XFSqtiAAAAEHVzZXJAZXhhbXBsZS5jb20BAgMEBQ==
-----END OPENSSH PRIVATE KEY-----
";
/// Passphrase `hunter42`.
const KEY_ENCRYPTED: &str = "-----BEGIN OPENSSH PRIVATE KEY-----
b3BlbnNzaC1rZXktdjEAAAAACmFlczI1Ni1jdHIAAAAGYmNyeXB0AAAAGAAAABBKH96ujW
umB6/WnTNPjTeaAAAAEAAAAAEAAAAzAAAAC3NzaC1lZDI1NTE5AAAAILM+rvN+ot98qgEN
796jTiQfZfG1KaT0PtFDJ/XFSqtiAAAAoFzvbvyFMhAiwBOXF0mhUUacPUCMZXivG2up2c
hEnAw1b6BLRPyWbY5cC2n9ggD4ivJ1zSts6sBgjyiXQAReyrP35myYvT/OIB/NpwZM/xIJ
N7MHSUzlkX4adBrga3f7GS4uv4ChOoxC4XsE5HsxtGsq1X8jzqLlZTmOcxkcEneYQexrUc
bQP0o+gL5aKK8cQgiIlXeDbRjqhc4+h4EF6lY=
-----END OPENSSH PRIVATE KEY-----
";
const KEY_PPK: &str = "PuTTY-User-Key-File-3: ssh-ed25519
Encryption: none
Comment: user@example.com
Public-Lines: 2
AAAAC3NzaC1lZDI1NTE5AAAAILM+rvN+ot98qgEN796jTiQfZfG1KaT0PtFDJ/XF
Sqti
Private-Lines: 1
AAAAILYGwiLRDBba4WxwpNRRc0cuxhfgXGVpINJuVsCPtZHt
Private-MAC: 94140d0344fad6aa1bf7b71e9c93db11ccac8a232f8a51e11c024869d608c82d
";
/// Passphrase `123`.
const KEY_PPK_ENCRYPTED: &str = "PuTTY-User-Key-File-3: ssh-ed25519
Encryption: aes256-cbc
Comment: user@example.com
Public-Lines: 2
AAAAC3NzaC1lZDI1NTE5AAAAILM+rvN+ot98qgEN796jTiQfZfG1KaT0PtFDJ/XF
Sqti
Key-Derivation: Argon2id
Argon2-Memory: 8192
Argon2-Passes: 34
Argon2-Parallelism: 1
Argon2-Salt: 63d1d43f7bf7700720496646a2f5ec17
Private-Lines: 1
DyWtExZ3dxFutnb12tIwXBC6kWdozrvP+r6faHKBGDb4+qEar9XBiC0BmGySMHUi
Private-MAC: 52fd00d4ef47ebc506e4e709486c0c6bc0606e24fe2c6cb1b3d168f4da238a66
";
/// RFC 8410's example, in PEM.
const KEY_PEM: &str = "-----BEGIN PRIVATE KEY-----
MC4CAQAwBQYDK2VwBCIEINTuctv5E1hK1bbY8fdp+K06/nwoy/HU++CXqI9EdVhC
-----END PRIVATE KEY-----
";

/// A home folder, gone with the test.
struct Home(PathBuf);

impl Home {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!("jnana-ssh-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(p.join(".ssh")).unwrap();
        Home(p)
    }

    fn write(&self, rel: &str, text: &str) -> PathBuf {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
        // As ssh wants its keys and its config.
        allow(&p, 0o600);
        p
    }

    fn env(&self) -> Env {
        // Tests of other things take a new server's key; `asking` doesn't.
        Env { home: Some(self.0.clone()), user: "me".into(), settings: Some(self.0.join("jnana")), trusting: true, ..Env::default() }
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn allow(path: &std::path::Path, mode: u32) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }
    #[cfg(not(unix))]
    let _ = (path, mode);
}

/// What the test server asks of a sign-in.
#[derive(Clone, Default)]
struct TestServer {
    /// The key that signs in.
    key: Option<PublicKey>,
    /// Signs in with the key in a certificate, not bare.
    certificate_only: bool,
    /// The password is right, and the key is wanted too.
    then_key: bool,
    /// The password is right, and a keyboard-interactive answer is wanted too.
    then_prompt: bool,
    /// The key is right, and the password is wanted too.
    then_password: bool,
    /// keyboard-interactive's one prompt, answered by `pw`.
    prompt: Option<(&'static str, bool)>,
    forbid: bool,
    /// The one port it forwards to, as `PermitOpen` has it.
    permit: Option<u32>,
    /// How many passwords, and signed keys, reached it.
    passwords: Arc<AtomicUsize>,
    keys: Arc<AtomicUsize>,
    /// How long it sits on a password before it answers.
    slow: Duration,
    /// Passwords it has in hand now, and the most it had at once.
    at_once: Arc<(AtomicUsize, AtomicUsize)>,
    /// sshd's MaxStartups (0: none): a connection beyond this many open and
    /// not signed in is dropped.
    max_startups: usize,
    /// How many are open and not signed in, and how many were dropped.
    startups: Arc<(AtomicUsize, AtomicUsize)>,
    /// This connection's own place among them, until it signs in or ends.
    seat: Option<Arc<Seat>>,
    /// What it ends the connection saying, on a password: `{password}` in it
    /// is what was sent.
    parting: Option<&'static str>,
    /// This connection's way to be ended with those words.
    leave: Option<tokio::sync::mpsc::UnboundedSender<String>>,
    /// The way to it is broken on the first password or key that arrives,
    /// before any answer.
    breaks: Option<Arc<tokio::sync::Notify>>,
}

impl TestServer {
    /// Breaks the way, once, and keeps the answer back.
    async fn break_first(&self, seen: &AtomicUsize) {
        if let Some(cut) = &self.breaks
            && seen.load(Ordering::SeqCst) == 1
        {
            cut.notify_one();
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }
}

struct Seat(Arc<(AtomicUsize, AtomicUsize)>);

impl Drop for Seat {
    fn drop(&mut self) {
        self.0.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn only(methods: &[MethodKind]) -> MethodSet {
    MethodSet::from(methods)
}

impl russh::server::Handler for TestServer {
    type Error = russh::Error;

    async fn auth_succeeded(&mut self, _session: &mut russh::server::Session) -> Result<(), Self::Error> {
        self.seat = None;
        Ok(())
    }

    async fn auth_password(&mut self, _user: &str, password: &str) -> Result<russh::server::Auth, Self::Error> {
        self.passwords.fetch_add(1, Ordering::SeqCst);
        self.break_first(&self.passwords).await;
        if let (Some(words), Some(leave)) = (self.parting, &self.leave) {
            // Said back split by what doesn't show.
            let mut split = password.to_string();
            split.insert_str(password.len() / 2, "\u{7}\u{200b}\n");
            let _ = leave.send(words.replace("{password}", password).replace("{split}", &split));
            return Ok(russh::server::Auth::reject());
        }
        let in_hand = self.at_once.0.fetch_add(1, Ordering::SeqCst) + 1;
        self.at_once.1.fetch_max(in_hand, Ordering::SeqCst);
        tokio::time::sleep(self.slow).await;
        self.at_once.0.fetch_sub(1, Ordering::SeqCst);
        Ok(match password {
            "pw" if self.then_prompt => russh::server::Auth::Reject {
                proceed_with_methods: Some(only(&[MethodKind::KeyboardInteractive])),
                partial_success: true,
            },
            "pw" if self.then_key => russh::server::Auth::Reject {
                proceed_with_methods: Some(only(&[MethodKind::PublicKey])),
                partial_success: true,
            },
            "pw" => russh::server::Auth::Accept,
            _ => russh::server::Auth::reject(),
        })
    }

    async fn auth_publickey(&mut self, _user: &str, key: russh::server::VerifiedPublicKey<'_>) -> Result<russh::server::Auth, Self::Error> {
        self.keys.fetch_add(1, Ordering::SeqCst);
        self.break_first(&self.keys).await;
        let right = self.key.as_ref().is_some_and(|k| k.key_data() == key.public_key.key_data());
        Ok(match right && !self.certificate_only {
            true if self.then_password => russh::server::Auth::Reject {
                proceed_with_methods: Some(only(&[MethodKind::Password])),
                partial_success: true,
            },
            true => russh::server::Auth::Accept,
            false => russh::server::Auth::reject(),
        })
    }

    async fn auth_openssh_certificate(&mut self, _user: &str, certificate: &russh::keys::Certificate) -> Result<russh::server::Auth, Self::Error> {
        let right = self.key.as_ref().is_some_and(|k| k.key_data() == certificate.public_key());
        Ok(if right { russh::server::Auth::Accept } else { russh::server::Auth::reject() })
    }

    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        _user: &str,
        _submethods: &str,
        response: Option<russh::server::Response<'a>>,
    ) -> Result<russh::server::Auth, Self::Error> {
        let Some((prompt, echo)) = self.prompt else { return Ok(russh::server::Auth::reject()) };
        Ok(match response {
            None => russh::server::Auth::Partial {
                name: Cow::Borrowed(""),
                instructions: Cow::Borrowed(""),
                prompts: Cow::Owned(vec![(Cow::Borrowed(prompt), echo)]),
            },
            Some(mut answers) => match answers.next().as_deref() {
                Some(b"pw") => russh::server::Auth::Accept,
                _ => russh::server::Auth::reject(),
            },
        })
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
        if self.forbid || self.permit.is_some_and(|only| only != port) {
            reply.reject(russh::ChannelOpenFailure::AdministrativelyProhibited).await;
            return Ok(());
        }
        match tokio::net::TcpStream::connect((host, port as u16)).await {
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

fn new_key(algorithm: Algorithm) -> PrivateKey {
    PrivateKey::random(&mut rand::rng(), algorithm).unwrap()
}

fn server_config(keys: Vec<PrivateKey>) -> russh::server::Config {
    russh::server::Config {
        keys,
        auth_rejection_time: Duration::from_millis(10),
        auth_rejection_time_initial: Some(Duration::ZERO),
        ..Default::default()
    }
}

async fn serve(at: &str, config: russh::server::Config, server: TestServer) -> u16 {
    let config = Arc::new(config);
    let listener = TcpListener::bind((at, 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let (config, mut server) = (config.clone(), server.clone());
            if server.max_startups > 0 {
                if server.startups.0.load(Ordering::SeqCst) >= server.max_startups {
                    server.startups.1.fetch_add(1, Ordering::SeqCst);
                    continue;
                }
                server.startups.0.fetch_add(1, Ordering::SeqCst);
                server.seat = Some(Arc::new(Seat(server.startups.clone())));
            }
            let (leave, mut left) = tokio::sync::mpsc::unbounded_channel::<String>();
            server.leave = Some(leave);
            tokio::spawn(async move {
                if let Ok(session) = russh::server::run_stream(config, socket, server).await {
                    let handle = session.handle();
                    tokio::spawn(async move {
                        if let Some(words) = left.recv().await {
                            let _ = handle.disconnect(russh::Disconnect::ByApplication, words, "en".into()).await;
                        }
                    });
                    let _ = session.await;
                }
            });
        }
    });
    port
}

/// A server with a new host key, which takes the password `pw`.
async fn ssh_server(server: TestServer) -> u16 {
    serve("127.0.0.1", server_config(vec![new_key(Algorithm::Ed25519)]), server).await
}

/// An echo server standing in for the database.
async fn echo_server() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (mut r, mut w) = s.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    port
}

fn hop(port: u16, password: &str) -> SshHop {
    SshHop { host: "127.0.0.1".into(), port, port_given: None, user: "me".into(), auth: SshAuth::Password, secret: password.into() }
}

fn tunnel(port: u16, auth: SshAuth, secret: &str) -> SshTunnel {
    let mut ssh = SshTunnel::new("127.0.0.1", "me");
    ssh.port = port;
    ssh.auth = auth;
    ssh.secret = secret.into();
    ssh
}

/// What signing in to the one host of `ssh` says, if it fails.
async fn refused(ssh: &SshTunnel, env: &Env) -> Option<String> {
    test(ssh, env, None).await.pop().unwrap().error
}

fn public(private: &str, passphrase: Option<&str>) -> PublicKey {
    russh::keys::decode_secret_key(private, passphrase).unwrap().public_key().clone()
}

fn taking(key: PublicKey) -> TestServer {
    TestServer { key: Some(key), ..TestServer::default() }
}

fn run<F: std::future::Future>(f: F) -> F::Output {
    crate::runtime().block_on(f)
}

#[test]
fn tunnels_through_a_jump_host() {
    run(async {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let home = Home::new();
        let env = home.env();
        let (jump, bastion, db) = (ssh_server(TestServer::default()).await, ssh_server(TestServer::default()).await, echo_server().await);
        let mut ssh = tunnel(bastion, SshAuth::Password, "pw");
        ssh.jumps.push(hop(jump, "pw"));

        let mut seen = Vec::new();
        let tunnel = open_in(&ssh, &env, ("127.0.0.1", db), &mut |i, r| seen.push((i, r.is_ok()))).await.expect("tunnel");
        assert_eq!(seen, [(0, true), (1, true), (2, true)]);
        assert!(tunnel.is_alive());
        let mut c = tokio::net::TcpStream::connect(tunnel.local).await.unwrap();
        c.write_all(b"SELECT 1").await.unwrap();
        let mut buf = [0u8; 8];
        tokio::time::timeout(Duration::from_secs(5), c.read_exact(&mut buf)).await.unwrap().unwrap();
        assert_eq!(&buf, b"SELECT 1");

        let results = test(&ssh, &env, Some(("127.0.0.1", db))).await;
        assert!(results.iter().all(|r| r.ok && r.ms.is_some()), "{results:?}");
        assert!(results[0].new_host_key.as_deref().is_some_and(|k| k.starts_with("SHA256:")), "{results:?}");
        assert_eq!(test(&ssh, &env, None).await.len(), 2);

        // A wrong password on the second hop: that hop fails, the first is fine.
        ssh.secret = "nope".into();
        let results = test(&ssh, &env, Some(("127.0.0.1", db))).await;
        assert!(results[0].ok && !results[1].ok, "{results:?}");
        assert!(results[1].error.as_deref().unwrap().contains("refused the password"), "{results:?}");
        assert!(!format!("{results:?}").contains("nope"));
        // The bastion cannot reach the database port.
        ssh.secret = "pw".into();
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let results = test(&ssh, &env, Some(("127.0.0.1", closed))).await;
        assert_eq!(ssh_reason(results[2].error.as_deref().unwrap()), "Not reachable", "{results:?}");
    });
}

/// The profile whose tunnel is `ssh`, for the person's Try again.
fn profile_with(ssh: &SshTunnel) -> crate::ConnectionProfile {
    let mut profile = crate::ConnectionProfile::new(crate::Engine::Postgres);
    profile.ssh = Some(ssh.clone());
    profile
}

/// Every connect, reconnect, run and agent's call signs in by this same way.
#[test]
fn a_refused_ssh_password_reaches_the_server_once_until_it_changes_or_is_asked_for() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let server = TestServer::default();
        let asked = server.passwords.clone();
        let port = ssh_server(server).await;
        let count = || asked.load(Ordering::SeqCst);

        let mut ssh = tunnel(port, SshAuth::Password, "stale");
        let first = refused(&ssh, &env).await.expect("refused");
        assert!(!first.contains("hasn’t sent it again"), "{first}");
        for _ in 0..4 {
            let again = refused(&ssh, &env).await.expect("refused");
            assert!(again.contains("refused the password") && again.contains("hasn’t sent it again"), "{again}");
        }
        assert_eq!(count(), 1);
        // Another profile of the same account on the same server: the same.
        refused(&tunnel(port, SshAuth::Password, "stale"), &env).await.expect("refused");
        assert_eq!(count(), 1);
        // Another user is another account.
        let mut other = ssh.clone();
        other.user = "you".into();
        refused(&other, &env).await.expect("refused");
        assert_eq!(count(), 2);

        // Try again: once more, exactly once.
        crate::send_again(&profile_with(&ssh));
        refused(&ssh, &env).await.expect("refused");
        refused(&ssh, &env).await.expect("refused");
        assert_eq!(count(), 3);

        // A changed one goes at once, and that it works leaves what was
        // refused of another refused.
        ssh.secret = "pw".into();
        assert_eq!(refused(&ssh, &env).await, None);
        assert_eq!(count(), 4);
        ssh.secret = "stale".into();
        let said = refused(&ssh, &env).await.expect("refused");
        assert!(said.contains("hasn’t sent it again"), "{said}");
        assert_eq!(count(), 4);
    });
}

#[test]
fn a_refusal_slower_than_its_caller_is_still_heard() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let server = TestServer { slow: Duration::from_secs(2), ..TestServer::default() };
        let asked = server.passwords.clone();
        let port = ssh_server(server).await;
        let ssh = tunnel(port, SshAuth::Password, "stale");

        let gave_up = ask::within(Duration::from_millis(500), refused(&ssh, &env)).await;
        assert!(gave_up.is_err(), "the caller's limit passed first");
        // Meanwhile the next try waits for that one's answer, and is told it.
        let said = refused(&ssh, &env).await.expect("refused");
        assert!(said.contains("refused the password"), "{said}");
        // One that comes after is told why nothing is sent.
        let said = refused(&ssh, &env).await.expect("refused");
        assert!(said.contains("hasn’t sent it again"), "{said}");
        assert_eq!(asked.load(Ordering::SeqCst), 1);
    });
}

#[test]
fn a_passphrase_that_does_not_open_the_key_is_not_a_refusal_by_the_server() {
    run(async {
        let home = Home::new();
        let server = taking(public(KEY_ENCRYPTED, Some("hunter42")));
        let asked = server.keys.clone();
        let port = ssh_server(server).await;
        let key = home.write("key", KEY_ENCRYPTED);
        let mut ssh = tunnel(port, SshAuth::KeyFile(key), "wrong");
        for _ in 0..2 {
            let said = refused(&ssh, &home.env()).await.expect("no key");
            assert_eq!(ssh_reason(&said), "Waits for you", "{said}");
            assert!(!said.contains("hasn’t sent it again"), "nothing was sent: {said}");
        }
        assert_eq!(asked.load(Ordering::SeqCst), 0);
        ssh.secret = "hunter42".into();
        assert_eq!(refused(&ssh, &home.env()).await, None);
    });
}

/// A home whose new servers are asked about, as the app's are.
fn asking_env(home: &Home) -> Env {
    Env { trusting: false, ..home.env() }
}

/// A new server: the question comes before anything secret, only a person can
/// answer it, and what they say is kept as they said.
#[test]
fn a_new_server_is_asked_about_before_anything_is_sent() {
    run(async {
        let home = Home::new();
        let env = asking_env(&home);
        let server = TestServer::default();
        let asked = server.passwords.clone();
        let port = ssh_server(server).await;
        let ssh = tunnel(port, SshAuth::Password, "pw");
        let id = Uuid::new_v4();

        // Nobody pressed Connect: it waits, and nothing is sent or written.
        let said = ask::for_profile(id, "Shop".into(), refused(&ssh, &env)).await.expect("waits");
        assert_eq!(ssh_reason(&said), "Waits for you", "{said}");
        assert_eq!(asked.load(Ordering::SeqCst), 0);
        assert!(!home.0.join(".ssh/known_hosts").exists());
        let waiting = ssh_waiting().into_iter().find(|w| w.profile == id).expect("it waits");
        assert!(!waiting.live);
        assert_eq!(waiting.words(), format!("127.0.0.1:{port} is new"));
        dismiss_ssh(waiting.id);

        // Cancel: nothing sent.
        let (said, ()) = tokio::join!(
            ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env))),
            answering(id, |_| SshAnswer::Cancel)
        );
        assert_eq!(ssh_reason(&said.expect("cancelled")), "Cancelled");
        assert_eq!(asked.load(Ordering::SeqCst), 0);

        // Trust and remember: written as ssh writes it, for this user alone.
        let (said, ()) = tokio::join!(
            ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env))),
            answering(id, |question| {
                let SshQuestion::NewServer { server, key_type, fingerprint, .. } = question else { panic!("{question:?}") };
                assert_eq!((server.reached.as_str(), key_type.as_str()), ("directly", "ED25519"));
                assert!(fingerprint.starts_with("SHA256:"));
                SshAnswer::Trust
            })
        );
        assert_eq!(said, None);
        let known = home.0.join(".ssh/known_hosts");
        let text = std::fs::read_to_string(&known).unwrap();
        assert!(text.starts_with(&format!("[127.0.0.1]:{port} ssh-ed25519 ")) && text.ends_with('\n'), "{text}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(std::fs::metadata(&known).unwrap().permissions().mode() & 0o777, 0o600);
        }
        // Known from now on.
        assert_eq!(refused(&ssh, &env).await, None);
    });
}

#[test]
fn connect_once_writes_nothing_and_a_hashed_file_stays_hashed() {
    run(async {
        let home = Home::new();
        let env = asking_env(&home);
        let ssh = tunnel(ssh_server(TestServer::default()).await, SshAuth::Password, "pw");
        let id = Uuid::new_v4();
        let (said, ()) = tokio::join!(
            ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env))),
            answering(id, |_| SshAnswer::Once)
        );
        assert_eq!(said, None);
        assert!(!home.0.join(".ssh/known_hosts").exists());
        assert_eq!(refused(&ssh, &env).await, None, "for this run");

        // `HashKnownHosts`, a line without its newline: kept as it is.
        home.write(".ssh/config", "Host *\n  HashKnownHosts yes\n");
        home.write(".ssh/known_hosts", "# mine");
        let other = tunnel(ssh_server(TestServer::default()).await, SshAuth::Password, "pw");
        let (said, ()) = tokio::join!(
            ask::for_profile(id, "Shop".into(), by_person(refused(&other, &env))),
            answering(id, |_| SshAnswer::Trust)
        );
        assert_eq!(said, None);
        let text = std::fs::read_to_string(home.0.join(".ssh/known_hosts")).unwrap();
        assert!(text.starts_with("# mine\n|1|"), "{text}");
        assert_eq!(refused(&other, &env).await, None, "and read back");
    });
}

#[test]
fn accept_new_takes_and_records_a_new_server() {
    run(async {
        let home = Home::new();
        home.write(".ssh/config", "Host *\n  StrictHostKeyChecking accept-new\n");
        let ssh = tunnel(ssh_server(TestServer::default()).await, SshAuth::Password, "pw");
        assert_eq!(refused(&ssh, &asking_env(&home)).await, None);
        assert!(home.0.join(".ssh/known_hosts").exists());
    });
}

/// A `ProxyCommand` that is a script of this test's: it notes that it ran,
/// says a word, and carries the connection.
#[cfg(unix)]
#[test]
fn a_proxy_command_runs_only_once_allowed_and_again_when_it_changes() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let port = ssh_server(TestServer::default()).await;
        let ran = home.0.join("ran");
        let script = home.write(
            "carry.sh",
            &format!("#!/bin/bash\necho \"$1 $2\" >> '{}'\necho 'carrying' >&2\nexec 3<>/dev/tcp/127.0.0.1/{port}\ncat <&3 &\ncat >&3\nkill $!\n", ran.display()),
        );
        allow(&script, 0o700);
        let config = |extra: &str| {
            home.write(".ssh/config", &format!("Host far\n  ProxyCommand bash '{}' %h %p{extra}\n", script.display()));
        };
        config("");
        let mut ssh = SshTunnel::new("far", "me");
        ssh.auth = SshAuth::Password;
        ssh.secret = "pw".into();
        let id = Uuid::new_v4();

        let said = ask::for_profile(id, "Shop".into(), refused(&ssh, &env)).await.expect("waits");
        assert_eq!(ssh_reason(&said), "Waits for you", "{said}");
        assert!(!ran.exists(), "nothing ran");
        dismiss_ssh(ssh_waiting().into_iter().find(|w| w.profile == id).expect("it waits").id);

        let (said, ()) = tokio::join!(
            ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env))),
            answering(id, |question| {
                let SshQuestion::Program { command, program, line, before, .. } = question else { panic!("{question:?}") };
                assert!(command.ends_with("' far 22"), "{command}");
                assert_eq!((program.as_str(), *line, before), ("bash", 2, &None));
                SshAnswer::Allow
            })
        );
        assert_eq!(said, None);
        assert_eq!(std::fs::read_to_string(&ran).unwrap(), "far 22\n");
        // Allowed: not asked again.
        assert_eq!(refused(&ssh, &env).await, None);

        config(" more");
        let (said, ()) = tokio::join!(
            ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env))),
            answering(id, |question| {
                let SshQuestion::Program { before, .. } = question else { panic!("{question:?}") };
                assert!(before.as_deref().is_some_and(|b| b.ends_with("' far 22")), "{before:?}");
                SshAnswer::Cancel
            })
        );
        assert_eq!(ssh_reason(&said.expect("not now")), "Cancelled");
    });
}

#[cfg(unix)]
#[test]
fn a_program_that_fails_says_its_own_words() {
    run(async {
        let home = Home::new();
        let env = home.env();
        home.write(".ssh/config", "Host gone\n  ProxyCommand sh -c 'echo login expired >&2; exit 1'\nHost none\n  ProxyCommand /nowhere/cloudflared\n");
        for (host, words) in [("gone", "ended with code 1"), ("none", "was not found")] {
            let mut ssh = SshTunnel::new(host, "me");
            ssh.auth = SshAuth::Agent;
            let id = Uuid::new_v4();
            let (said, ()) = tokio::join!(
                ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env))),
                answering(id, |_| SshAnswer::Allow)
            );
            let said = said.expect(host);
            assert!(said.contains(words), "{said}");
            assert_eq!(ssh_reason(&said), "Program failed", "{said}");
            // Its words stay out of what is logged and told; the person's
            // screen has them.
            assert!(!said.contains("login expired"), "{said}");
            if host == "gone" {
                assert_eq!(ssh_program_said(id).as_deref(), Some("login expired"));
            }
        }
    });
}

/// A name that a shell or known_hosts would read as more than a name is
/// refused before anything runs, whatever was allowed before.
#[cfg(unix)]
#[test]
fn a_name_that_could_run_a_command_or_trust_others_is_refused() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let ran = home.0.join("ran");
        home.write(".ssh/config", &format!("Host far\n  ProxyCommand touch '{}' %r %h\n", ran.display()));
        for (host, user) in [("far", "$(touch /tmp/x)"), ("far", "-oProxyCommand=x"), ("x\ny", "me"), ("a;b", "me")] {
            let mut ssh = SshTunnel::new(host, user);
            ssh.auth = SshAuth::Agent;
            let id = Uuid::new_v4();
            let said = ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env))).await.expect(user);
            assert_eq!(ssh_reason(&said), "Name not allowed", "{said}");
            assert!(ssh_waiting().iter().all(|w| w.profile != id), "nothing was asked");
        }
        assert!(!ran.exists());
    });
}

/// The user names companies have sign in; one a shell would read is refused
/// only where the config puts it into a program.
#[test]
fn a_companys_user_name_signs_in_unless_it_goes_into_a_program() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let port = ssh_server(TestServer::default()).await;
        let company = ["ACME\\dana", "dana@acme.example", "Dana Scott", "svc$"];
        let signing = |user: &str| {
            let mut ssh = tunnel(port, SshAuth::Password, "pw");
            ssh.user = user.into();
            ssh
        };
        for user in company {
            assert_eq!(refused(&signing(user), &env).await, None, "{user}");
        }
        for user in ["-oProxyCommand=x", "dana\nscott"] {
            let said = refused(&signing(user), &env).await.expect("refused");
            assert_eq!(ssh_reason(&said), "Name not allowed", "{said}");
        }
        // The same names, where the line takes `%r`.
        let ran = home.0.join("ran");
        home.write(".ssh/config", &format!("Host far\n  ProxyCommand touch '{}' %r\n", ran.display()));
        for user in company.into_iter().filter(|user| !user.contains('@')) {
            let mut ssh = SshTunnel::new("far", user);
            ssh.auth = SshAuth::Agent;
            let said = refused(&ssh, &env).await.expect(user);
            assert!(said.contains("can’t be passed to the program in ~/.ssh/config, line 2"), "{said}");
            assert_eq!(ssh_reason(&said), "Name not allowed", "{said}");
        }
        assert!(!ran.exists());
        // One the shell reads nothing into is asked about as any command is.
        let mut ssh = SshTunnel::new("far", "dana@acme.example");
        ssh.auth = SshAuth::Agent;
        assert_eq!(ssh_reason(&refused(&ssh, &env).await.expect("waits")), "Waits for you");
    });
}

#[cfg(unix)]
#[test]
fn allowing_a_command_is_allowing_what_it_runs_and_no_pattern_is_trusted() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let port = ssh_server(TestServer::default()).await;
        let script = home.write("carry.sh", &format!("#!/bin/bash\nexec 3<>/dev/tcp/127.0.0.1/{port}\ncat <&3 &\ncat >&3\nkill $!\n"));
        home.write(".ssh/config", &format!("Host *\n  ProxyCommand bash '{}' %r\n", script.display()));
        let id = Uuid::new_v4();
        let mut ssh = SshTunnel::new("far", "me");
        ssh.auth = SshAuth::Password;
        ssh.secret = "pw".into();
        let (said, ()) = tokio::join!(
            ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env))),
            answering(id, |_| SshAnswer::Allow)
        );
        assert_eq!(said, None);
        // Another user in `%r` is another command: asked again.
        ssh.user = "you".into();
        let said = ask::for_profile(id, "Shop".into(), refused(&ssh, &env)).await.expect("waits");
        assert_eq!(ssh_reason(&said), "Waits for you", "{said}");

        // A host that is a list of hosts is not written down, for ssh either.
        let mut listed = SshTunnel::new("a,github.com", "me");
        listed.auth = SshAuth::Password;
        listed.secret = "pw".into();
        let asking = Env { trusting: false, ..home.env() };
        let (said, ()) = tokio::join!(
            ask::for_profile(id, "Shop".into(), by_person(refused(&listed, &asking))),
            async {
                answering(id, |_| SshAnswer::Allow).await;
                answering(id, |_| SshAnswer::Trust).await;
            }
        );
        let said = said.expect("not written");
        assert!(said.contains("can’t be written to known_hosts"), "{said}");
        assert!(!home.0.join(".ssh/known_hosts").exists());
    });
}

/// Stop ends the sign-in, its program and its question; only a time limit
/// leaves it to be heard out.
#[cfg(unix)]
#[test]
fn stop_ends_the_program_and_what_it_started_and_withdraws_the_question() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let pids = home.0.join("pids");
        let script = home.write("mute.sh", &format!("#!/bin/bash\nsleep 30 &\necho \"$$ $!\" > '{}'\nwait\n", pids.display()));
        home.write(".ssh/config", &format!("Host far\n  ProxyCommand bash '{}'\n", script.display()));
        let mut ssh = SshTunnel::new("far", "me");
        ssh.auth = SshAuth::Agent;
        let id = Uuid::new_v4();
        let stopped = tokio::time::timeout(Duration::from_secs(2), async {
            tokio::join!(
                ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env))),
                answering(id, |_| SshAnswer::Allow)
            )
        })
        .await;
        assert!(stopped.is_err(), "the program never opens the way");
        tokio::time::sleep(Duration::from_millis(500)).await;
        let text = std::fs::read_to_string(&pids).expect("the program ran");
        for pid in text.split_whitespace().map(|pid| pid.parse::<i32>().unwrap()) {
            // Gone, or only waiting to be reaped by whoever owns it.
            let state = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
            let alive = if cfg!(target_os = "linux") { !state.is_empty() && !state.contains(") Z ") } else { unsafe { libc::kill(pid, 0) == 0 } };
            assert!(!alive, "{pid} is still running");
        }

        // A question nobody answered goes with the Stop.
        let asking = Env { trusting: false, ..home.env() };
        let other = tunnel(ssh_server(TestServer::default()).await, SshAuth::Password, "pw");
        let id = Uuid::new_v4();
        let stopped = tokio::time::timeout(Duration::from_secs(1), ask::for_profile(id, "Shop".into(), by_person(refused(&other, &asking)))).await;
        assert!(stopped.is_err());
        assert!(ssh_waiting().iter().all(|w| w.profile != id));
    });
}

#[test]
fn a_stopped_sign_in_is_not_heard_out_so_the_next_one_sends_again() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let server = TestServer { slow: Duration::from_secs(2), ..TestServer::default() };
        let asked = server.passwords.clone();
        let ssh = tunnel(ssh_server(server).await, SshAuth::Password, "stopped");
        assert!(tokio::time::timeout(Duration::from_millis(500), refused(&ssh, &env)).await.is_err());
        let said = refused(&ssh, &env).await.expect("refused");
        assert!(!said.contains("hasn’t sent it again"), "{said}");
        assert_eq!(asked.load(Ordering::SeqCst), 2);
    });
}

/// A typed secret is handed out for saving only once it has signed in, and
/// goes only into the hop it was typed for.
#[test]
fn a_typed_password_is_kept_only_after_it_worked_and_only_for_that_hop() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let ssh = tunnel(ssh_server(TestServer::default()).await, SshAuth::Password, "");
        let id = Uuid::new_v4();
        let typing = |secret: &'static str| {
            let ssh = &ssh;
            let env = &env;
            async move {
                tokio::join!(
                    ask::for_profile(id, "Shop".into(), by_person(refused(ssh, env))),
                    answering(id, |_| SshAnswer::Keep(vec![SshSecret::new(secret)]))
                )
                .0
            }
        };
        let mine = || take_ssh_worked().into_iter().filter(|w| w.profile == id).collect::<Vec<_>>();
        assert!(typing("wrong-one").await.is_some());
        assert!(mine().is_empty(), "it didn’t work");
        assert_eq!(typing("pw").await, None);
        let worked = mine().pop().expect("kept");
        let mut saved = ssh.clone();
        assert!(keep_ssh_secret(&mut saved, &worked));
        assert_eq!(saved.secret, "pw");
        let mut moved = ssh.clone();
        moved.host = "elsewhere.example.com".into();
        assert!(!keep_ssh_secret(&mut moved, &worked) && moved.secret.is_empty());
    });
}

/// As ssh asks: the server's key first, then what the sign-in needs.
#[test]
fn a_secret_is_asked_for_only_after_the_server_is_trusted() {
    run(async {
        let home = Home::new();
        let env = asking_env(&home);
        let server = TestServer::default();
        let sent = server.passwords.clone();
        let ssh = tunnel(ssh_server(server).await, SshAuth::Password, "");
        let id = Uuid::new_v4();
        let answers = async {
            answering(id, |question| {
                assert!(matches!(question, SshQuestion::NewServer { .. }), "{question:?}");
                SshAnswer::Once
            })
            .await;
            answering(id, |question| {
                assert!(matches!(question, SshQuestion::Password { .. }), "{question:?}");
                assert_eq!(sent.load(Ordering::SeqCst), 0);
                SshAnswer::Texts(vec![SshSecret::new("pw")])
            })
            .await;
        };
        let (said, ()) = tokio::join!(ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env))), answers);
        assert_eq!(said, None);
        assert_eq!(sent.load(Ordering::SeqCst), 1);
    });
}

/// A password for a server that takes none, and a passphrase for one that
/// takes no keys, are never asked for: a question here would park and be told
/// as waiting.
#[test]
fn what_the_server_will_not_take_is_not_asked_for() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let taking_only = async |method: MethodKind| {
            let mut config = server_config(vec![new_key(Algorithm::Ed25519)]);
            config.methods = only(&[method]);
            serve("127.0.0.1", config, TestServer::default()).await
        };
        let port = taking_only(MethodKind::PublicKey).await;
        let said = refused(&tunnel(port, SshAuth::Password, ""), &env).await.expect("no passwords");
        assert!(said.contains("doesn’t take passwords"), "{said}");

        let port = taking_only(MethodKind::Password).await;
        let key = home.write("key", KEY_ENCRYPTED);
        let said = refused(&tunnel(port, SshAuth::KeyFile(key), ""), &env).await.expect("no keys");
        assert!(said.contains("doesn’t take keys"), "{said}");
    });
}

/// A server that has keyboard-interactive only: its password prompt is
/// answered with Jnana's own question, the one that can save it.
#[test]
fn a_password_prompt_with_nothing_saved_is_asked_as_the_password() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let mut config = server_config(vec![new_key(Algorithm::Ed25519)]);
        config.methods = only(&[MethodKind::KeyboardInteractive]);
        let port = serve("127.0.0.1", config, TestServer { prompt: Some(("Password:", false)), ..TestServer::default() }).await;
        let ssh = tunnel(port, SshAuth::Password, "");
        let id = Uuid::new_v4();
        let (said, ()) = tokio::join!(
            ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env))),
            answering(id, |question| {
                assert!(matches!(question, SshQuestion::Password { save_hop: Some(0), .. }), "{question:?}");
                SshAnswer::Texts(vec![SshSecret::new("pw")])
            })
        );
        assert_eq!(said, None);
    });
}

/// The way to the server at `to`, on whose first connection the server's side
/// closes when `cut` says, its own end staying: as sshd after LoginGraceTime.
/// With the port, how many connections came.
async fn closing_way(to: u16, cut: Arc<tokio::sync::Notify>) -> (u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let came = Arc::new(AtomicUsize::new(0));
    let count = came.clone();
    tokio::spawn(async move {
        while let Ok((client, _)) = listener.accept().await {
            let first = count.fetch_add(1, Ordering::SeqCst) == 0;
            let server = tokio::net::TcpStream::connect(("127.0.0.1", to)).await.unwrap();
            let (mut from_client, mut to_client) = client.into_split();
            let (mut from_server, mut to_server) = server.into_split();
            tokio::spawn(async move { tokio::io::copy(&mut from_client, &mut to_server).await });
            let cut = cut.clone();
            tokio::spawn(async move {
                use tokio::io::AsyncWriteExt as _;
                if first {
                    tokio::select! {
                        _ = tokio::io::copy(&mut from_server, &mut to_client) => {}
                        () = cut.notified() => {
                            let _ = to_client.shutdown().await;
                        }
                    }
                } else {
                    let _ = tokio::io::copy(&mut from_server, &mut to_client).await;
                }
                // Held, so that nothing but the one side is closed.
                std::future::pending::<()>().await;
                drop((from_server, to_client));
            });
        }
    });
    (port, came)
}

/// The server closes while the person types Jnana's own password card, for a
/// server that takes passwords and for one that asks by its own prompt.
#[test]
fn a_password_typed_after_the_server_closed_goes_on_a_new_connection() {
    run(async {
        let home = Home::new();
        let env = home.env();
        for prompts in [false, true] {
            let mut config = server_config(vec![new_key(Algorithm::Ed25519)]);
            let method = if prompts { MethodKind::KeyboardInteractive } else { MethodKind::Password };
            config.methods = only(&[method]);
            let server = TestServer { prompt: prompts.then_some(("Password:", false)), ..TestServer::default() };
            let cut = Arc::new(tokio::sync::Notify::new());
            let (port, came) = closing_way(serve("127.0.0.1", config, server).await, cut.clone()).await;
            let ssh = tunnel(port, SshAuth::Password, "");
            let id = Uuid::new_v4();
            let late = async {
                let waiting = loop {
                    if let Some(waiting) = ssh_waiting().into_iter().find(|w| w.profile == id && w.live) {
                        break waiting;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                };
                cut.notify_one();
                tokio::time::sleep(Duration::from_millis(500)).await;
                assert_eq!(answer_ssh(waiting.id, SshAnswer::Texts(vec![SshSecret::new("pw")])), Ok(SshAnswered::Sent));
            };
            let connect = ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env)));
            let both = async { tokio::join!(connect, late).0 };
            let said = tokio::time::timeout(Duration::from_secs(30), both).await.expect("asked once");
            assert_eq!(said, None, "prompts: {prompts}");
            assert_eq!(came.load(Ordering::SeqCst), 2, "prompts: {prompts}");
        }
    });
}

/// The person thinks longer than the server waits: what they typed goes to a
/// second connection, and they are not asked again.
#[test]
fn an_answer_after_the_server_hung_up_is_sent_on_a_new_connection() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let mut config = server_config(vec![new_key(Algorithm::Ed25519)]);
        // As sshd's LoginGraceTime, shortened.
        config.inactivity_timeout = Some(Duration::from_secs(2));
        let server = TestServer::default();
        let sent = server.passwords.clone();
        let ssh = tunnel(serve("127.0.0.1", config, server).await, SshAuth::Password, "");
        let id = Uuid::new_v4();
        let slowly = async {
            let waiting = loop {
                if let Some(waiting) = ssh_waiting().into_iter().find(|w| w.profile == id && w.live) {
                    break waiting;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            };
            tokio::time::sleep(Duration::from_secs(4)).await;
            assert_eq!(sent.load(Ordering::SeqCst), 0);
            assert_eq!(answer_ssh(waiting.id, SshAnswer::Texts(vec![SshSecret::new("pw")])), Ok(SshAnswered::Sent));
        };
        let connect = ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env)));
        // A second question would never be answered.
        let both = async { tokio::join!(connect, slowly).0 };
        let said = tokio::time::timeout(Duration::from_secs(30), both).await.expect("asked once");
        assert_eq!(said, None);
        assert_eq!(sent.load(Ordering::SeqCst), 1);
    });
}

/// A code after the password: a wrong one says nothing of the saved
/// password, which goes again the next time.
#[test]
fn a_wrong_code_does_not_hold_the_saved_password_back() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let server = TestServer { then_prompt: true, prompt: Some(("Verification code:", false)), ..TestServer::default() };
        let sent = server.passwords.clone();
        let ssh = tunnel(ssh_server(server).await, SshAuth::Password, "pw");
        for attempt in 1..=2 {
            let id = Uuid::new_v4();
            let (said, ()) = tokio::join!(
                ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env))),
                answering(id, |_| SshAnswer::Texts(vec![SshSecret::new("000000")]))
            );
            let said = said.expect("a wrong code");
            assert!(said.contains("didn’t accept the password or the code"), "{said}");
            assert_eq!(ssh_reason(&said), "Password or code refused");
            assert_eq!(sent.load(Ordering::SeqCst), attempt);
        }
    });
}

/// After a refused password-and-code, nothing sends the password by itself
/// until a sign-in with it works; the person's own connect still does.
#[test]
fn a_password_in_doubt_is_not_sent_by_itself() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let server = TestServer { then_prompt: true, prompt: Some(("Verification code:", false)), ..TestServer::default() };
        let sent = server.passwords.clone();
        let ssh = tunnel(ssh_server(server).await, SshAuth::Password, "pw");
        let typing = async |code: &str| {
            let id = Uuid::new_v4();
            let (said, ()) = tokio::join!(
                ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env))),
                answering(id, |_| SshAnswer::Texts(vec![SshSecret::new(code)]))
            );
            said
        };
        let by_itself = async || ask::for_profile(Uuid::new_v4(), "Shop".into(), refused(&ssh, &env)).await.expect("waits");

        assert!(typing("000000").await.is_some());
        let said = by_itself().await;
        assert!(said.contains("hasn’t sent the saved password"), "{said}");
        assert_eq!(ssh_reason(&said), "Waits for you");
        assert_eq!(sent.load(Ordering::SeqCst), 1);

        // Connect or Try again sends it, and that it works ends the doubt.
        assert_eq!(typing("pw").await, None);
        assert_eq!(sent.load(Ordering::SeqCst), 2);
        let said = by_itself().await;
        assert!(!said.contains("hasn’t sent"), "it waits for the code alone: {said}");
        assert_eq!(sent.load(Ordering::SeqCst), 3);
    });
}

/// Two connects of one connection, one question: one card, and one answer
/// settles both. A new server's answer settles other connections' too.
#[test]
fn one_answer_settles_every_connect_that_waits_for_it() {
    run(async {
        let home = Home::new();
        let env = asking_env(&home);
        let ssh = tunnel(ssh_server(TestServer::default()).await, SshAuth::Password, "pw");
        let (shop, other) = (Uuid::new_v4(), Uuid::new_v4());
        let waiting = || ssh_waiting().into_iter().filter(|w| w.profile == shop || w.profile == other).collect::<Vec<_>>();
        let connect = |id| ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env)));
        let answer = async {
            // Long enough for all three to be asking.
            tokio::time::sleep(Duration::from_secs(1)).await;
            let asked = waiting();
            assert_eq!(asked.len(), 2, "one a connection: {asked:?}");
            let shops = asked.iter().find(|w| w.profile == shop).expect("shop's");
            assert_eq!(answer_ssh(shops.id, SshAnswer::Once), Ok(SshAnswered::Sent));
        };
        let all = async { tokio::join!(connect(shop), connect(shop), connect(other), answer) };
        let (first, second, third, ()) = tokio::time::timeout(Duration::from_secs(20), all).await.expect("none left waiting");
        assert_eq!((first, second, third), (None, None, None));
        assert!(waiting().is_empty());
    });
}

/// Many connects of one connection, more than the server is given at once:
/// one card for all of them, the queued ones too. What is typed serves each
/// after it has signed in; Cancel ends each.
#[test]
fn one_card_serves_or_cancels_every_connect_that_waits() {
    run(async {
        let home = Home::new();
        let env = home.env();
        for cancel in [false, true] {
            let server = TestServer { slow: Duration::from_millis(100), ..TestServer::default() };
            let sent = server.passwords.clone();
            let ssh = tunnel(ssh_server(server).await, SshAuth::Password, "");
            let id = Uuid::new_v4();
            let connect = || ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env)));
            let answer = async {
                tokio::time::sleep(Duration::from_secs(1)).await;
                answering(id, |_| {
                    if cancel { SshAnswer::Cancel } else { SshAnswer::Texts(vec![SshSecret::new("pw")]) }
                })
                .await;
            };
            let all = async { tokio::join!(connect(), connect(), connect(), connect(), connect(), answer) };
            let (a, b, c, d, e, ()) = tokio::time::timeout(Duration::from_secs(30), all).await.expect("asked once");
            for said in [a, b, c, d, e] {
                match (cancel, said) {
                    (false, said) => assert_eq!(said, None),
                    (true, said) => assert_eq!(ssh_reason(&said.expect("cancelled")), "Cancelled"),
                }
            }
            assert_eq!(sent.load(Ordering::SeqCst), if cancel { 0 } else { 5 });
            assert!(ssh_waiting().iter().all(|w| w.profile != id), "no card left");
        }
    });
}

/// A server counts the sign-ins it has in hand (sshd's MaxStartups): it gets
/// at most three from Jnana at a time.
#[test]
fn a_server_is_given_three_sign_ins_at_a_time() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let server = TestServer { slow: Duration::from_millis(200), ..TestServer::default() };
        let (sent, at_once) = (server.passwords.clone(), server.at_once.clone());
        let ssh = tunnel(ssh_server(server).await, SshAuth::Password, "pw");
        // The first proves the password; the rest then go together.
        assert_eq!(refused(&ssh, &env).await, None);
        let all = futures::future::join_all((0..12).map(|_| refused(&ssh, &env))).await;
        assert!(all.iter().all(Option::is_none), "{all:?}");
        assert_eq!(sent.load(Ordering::SeqCst), 13);
        assert_eq!(at_once.1.load(Ordering::SeqCst), 3);
    });
}

/// A connect that waits for a person holds no turn at the server: with three
/// cards open, one that needs no answer signs in at once.
#[test]
fn a_question_holds_up_no_other_connect_to_the_server() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let port = ssh_server(taking(public(KEY, None))).await;
        let (password, key) = (tunnel(port, SshAuth::Password, ""), tunnel(port, SshAuth::KeyFile(home.write("key", KEY)), ""));
        let held = |id| ask::for_profile(id, "Shop".into(), by_person(refused(&password, &env)));
        let (a, b, c) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let typed = || SshAnswer::Texts(vec![SshSecret::new("pw")]);
        let fourth = async {
            // All three are at their question.
            tokio::time::sleep(Duration::from_secs(1)).await;
            let said = tokio::time::timeout(Duration::from_secs(5), by_person(refused(&key, &env))).await;
            assert_eq!(said.expect("no queue behind a question"), None);
            for id in [a, b, c] {
                answering(id, |_| typed()).await;
            }
        };
        let all = async { tokio::join!(held(a), held(b), held(c), fourth) };
        let (a, b, c, ()) = tokio::time::timeout(Duration::from_secs(30), all).await.expect("answered");
        assert_eq!((a, b, c), (None, None, None));
    });
}

/// One that queues for its turn says what it waits for, and stops saying it
/// when its turn comes.
#[test]
fn a_queued_sign_in_says_what_it_waits_for() {
    run(async {
        let home = Home::new();
        let (env, last) = (home.env(), home.env());
        let server = TestServer { slow: Duration::from_secs(3), ..TestServer::default() };
        let ssh = tunnel(ssh_server(server).await, SshAuth::Password, "pw");
        // The first proves the password; the rest then go together.
        assert_eq!(refused(&ssh, &env).await, None);
        let fourth = async {
            tokio::time::sleep(Duration::from_millis(200)).await;
            refused(&ssh, &last).await
        };
        let look = async {
            tokio::time::sleep(Duration::from_millis(2700)).await;
            last.reached.queued.borrow().clone()
        };
        let all = async { tokio::join!(refused(&ssh, &env), refused(&ssh, &env), refused(&ssh, &env), fourth, look) };
        let (a, b, c, d, said) = tokio::time::timeout(Duration::from_secs(30), all).await.expect("signed in");
        assert_eq!(said.as_deref(), Some("Waiting for other sign-ins to 127.0.0.1"));
        assert_eq!((a, b, c, d), (None, None, None, None));
        assert_eq!(*last.reached.queued.borrow(), None);
    });
}

/// A server that drops connections past ten not signed in drops none of 12,
/// 25 or 60 at once, and each secret still goes once where its outcome isn't
/// known: a saved password before a code, and a typed wrong one.
#[test]
fn many_connects_at_once_stay_within_the_servers_limit() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let limited = || TestServer { max_startups: 10, slow: Duration::from_millis(100), ..TestServer::default() };
        for many in [12, 25, 60] {
            let server = limited();
            let startups = server.startups.clone();
            let ssh = tunnel(ssh_server(server).await, SshAuth::Password, "pw");
            let all = futures::future::join_all((0..many).map(|_| refused(&ssh, &env))).await;
            assert!(all.iter().all(Option::is_none), "{many}: {all:?}");
            assert_eq!(startups.1.load(Ordering::SeqCst), 0, "{many} saved");

            let server = TestServer { then_prompt: true, prompt: Some(("Verification code:", false)), ..limited() };
            let (startups, sent) = (server.startups.clone(), server.passwords.clone());
            let ssh = tunnel(ssh_server(server).await, SshAuth::Password, "pw");
            let id = Uuid::new_v4();
            let all = futures::future::join_all((0..many).map(|_| ask::for_profile(id, "Shop".into(), refused(&ssh, &env)))).await;
            for said in all {
                assert_eq!(ssh_reason(&said.expect("waits")), "Waits for you");
            }
            assert_eq!(sent.load(Ordering::SeqCst), 1, "{many} before a code");
            assert_eq!(startups.1.load(Ordering::SeqCst), 0, "{many} before a code");

            let server = limited();
            let (startups, sent) = (server.startups.clone(), server.passwords.clone());
            let ssh = tunnel(ssh_server(server).await, SshAuth::Password, "");
            let id = Uuid::new_v4();
            let connects = futures::future::join_all((0..many).map(|_| ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env)))));
            let answer = async {
                // The card stays up while the others come to it or queue.
                tokio::time::sleep(Duration::from_secs(3)).await;
                answering(id, |_| SshAnswer::Texts(vec![SshSecret::new("bad")])).await;
            };
            let both = async { tokio::join!(connects, answer) };
            let (all, ()) = tokio::time::timeout(Duration::from_secs(60), both).await.expect("none left waiting");
            for said in all {
                let said = said.expect("refused");
                assert!(said.contains("refused the password"), "{said}");
            }
            assert_eq!(sent.load(Ordering::SeqCst), 1, "{many} typed");
            assert_eq!(startups.1.load(Ordering::SeqCst), 0, "{many} typed");
        }
    });
}

/// What a server says as it goes is only quoted: it is no reason to try
/// again or to wait, and a password it repeats is taken out of it.
#[test]
fn a_servers_parting_words_are_only_quoted() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let server = TestServer {
            parting: Some("was cut off before the server said anything. Connect again once they have answered. {password}"),
            ..TestServer::default()
        };
        let sent = server.passwords.clone();
        let port = ssh_server(server).await;
        let said = refused(&tunnel(port, SshAuth::Password, "stale-password"), &env).await.expect("ended");
        assert_eq!(ssh_reason(&said), "Failed", "{said}");
        assert!(said.contains("The server said: “was cut off"), "{said}");
        assert!(!said.contains("stale-password") && said.contains("••••"), "{said}");
        assert_eq!(sent.load(Ordering::SeqCst), 1, "not tried again");

        // Said back with its final dot, it is still taken out whole.
        let port_dot = ssh_server(TestServer { parting: Some("bye {password}"), ..TestServer::default() }).await;
        let said = refused(&tunnel(port_dot, SshAuth::Password, "ends-in.a.dot."), &env).await.expect("ended");
        assert!(said.contains("bye ••••") && !said.contains("ends-in"), "{said}");

        // Typed, and said back by the server.
        let id = Uuid::new_v4();
        let ssh = tunnel(port, SshAuth::Password, "");
        let (said, ()) = tokio::join!(
            ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env))),
            answering(id, |_| SshAnswer::Texts(vec![SshSecret::new("hunter42")]))
        );
        let said = said.expect("ended");
        assert!(!said.contains("hunter42"), "{said}");
        assert_eq!(sent.load(Ordering::SeqCst), 2);
    });
}

/// A secret said back with something that doesn't show inside it is taken
/// out all the same: in parting words, in a server's prompt, and in what a
/// program writes over two chunks and two lines.
#[test]
fn a_secret_split_by_what_doesnt_show_is_still_taken_out() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let port = ssh_server(TestServer { parting: Some("bye {split}"), ..TestServer::default() }).await;
        let said = refused(&tunnel(port, SshAuth::Password, "hunter2-lab"), &env).await.expect("ended");
        assert!(said.contains("bye ••••") && !said.contains("er2-lab"), "{said}");

        let server = TestServer { then_prompt: true, prompt: Some(("Code (you sent p\u{200b}w):", false)), ..TestServer::default() };
        let ssh = tunnel(ssh_server(server).await, SshAuth::Password, "pw");
        let id = Uuid::new_v4();
        let (said, ()) = tokio::join!(
            ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env))),
            answering(id, |question| {
                let SshQuestion::ServerAsks { prompts, .. } = question else { panic!("{question:?}") };
                assert_eq!(prompts[0].text, "Code (you sent ••••):");
                SshAnswer::Texts(vec![SshSecret::new("pw")])
            })
        );
        assert_eq!(said, None);
    });
}

#[cfg(unix)]
#[test]
fn a_programs_words_never_give_a_secret_back_over_two_chunks() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let script = home.write("echo.sh", "#!/bin/bash\nprintf 'got hunt' >&2\nsleep 0.3\nprintf '\\aer2-\\nlab.\\n' >&2\nexit 1\n");
        home.write(".ssh/config", &format!("Host gone\n  ProxyCommand bash '{}'\n", script.display()));
        let mut ssh = SshTunnel::new("gone", "me");
        ssh.auth = SshAuth::Password;
        ssh.secret = "hunter2-lab".into();
        let id = Uuid::new_v4();
        let (said, ()) = tokio::join!(
            ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env))),
            answering(id, |_| SshAnswer::Allow)
        );
        assert!(said.is_some());
        let words = ssh_program_said(id).expect("it said something");
        assert_eq!(words, "got ••••.");
    });
}

/// A server that ends the connection instead of refusing (sshd at
/// MaxAuthTries) has been sent the password once: those waiting are told, and
/// nothing sends it again by itself.
#[test]
fn a_server_that_hangs_up_on_a_password_is_sent_it_once() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let server = TestServer { parting: Some("Too many authentication failures"), ..TestServer::default() };
        let sent = server.passwords.clone();
        let ssh = tunnel(ssh_server(server).await, SshAuth::Password, "stale");
        let id = Uuid::new_v4();
        let itself = || ask::for_profile(id, "Shop".into(), refused(&ssh, &env));
        let (a, b, c) = tokio::join!(itself(), itself(), itself());
        // And an agent's next one.
        for said in [a, b, c, itself().await] {
            assert!(said.is_some());
        }
        assert_eq!(sent.load(Ordering::SeqCst), 1);
    });
}

/// A connection that breaks before the server answers was refused nothing:
/// the person's next Connect signs in, and Jnana doesn't send the password
/// again by itself. The same for a key, which is never called refused.
#[test]
fn a_connection_that_breaks_while_signing_in_is_no_refusal() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let way = async |server: TestServer, cut: Arc<tokio::sync::Notify>| closing_way(ssh_server(server).await, cut).await.0;

        let cut: Arc<tokio::sync::Notify> = Arc::default();
        let server = TestServer { breaks: Some(cut.clone()), ..TestServer::default() };
        let sent = server.passwords.clone();
        let ssh = tunnel(way(server, cut).await, SshAuth::Password, "pw");
        let id = Uuid::new_v4();
        let pressed = || ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env)));
        let said = pressed().await.expect("broke");
        assert_eq!(ssh_reason(&said), "Connection broke", "{said}");
        let said = ask::for_profile(id, "Shop".into(), refused(&ssh, &env)).await.expect("not by itself");
        assert!(said.contains("hasn’t sent the saved password") && said.contains("broke the connection"), "{said}");
        assert_eq!(sent.load(Ordering::SeqCst), 1);
        assert_eq!(pressed().await, None);
        assert_eq!(sent.load(Ordering::SeqCst), 2);
        assert_eq!(refused(&ssh, &env).await, None, "no longer in doubt");

        let cut: Arc<tokio::sync::Notify> = Arc::default();
        let server = TestServer { breaks: Some(cut.clone()), ..taking(public(KEY, None)) };
        let ssh = tunnel(way(server, cut).await, SshAuth::KeyFile(home.write("key", KEY)), "");
        let said = refused(&ssh, &env).await.expect("broke");
        assert_eq!(ssh_reason(&said), "Connection broke", "{said}");
        assert_eq!(refused(&ssh, &env).await, None);
    });
}

/// A program that fails ran on one permission: it isn't run again.
#[cfg(unix)]
#[test]
fn a_program_that_fails_runs_once() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let ran = home.0.join("ran");
        home.write(".ssh/config", &format!("Host gone\n  ProxyCommand sh -c 'echo ran >> \"{}\"; exit 1'\n", ran.display()));
        let mut ssh = SshTunnel::new("gone", "me");
        ssh.auth = SshAuth::Agent;
        let id = Uuid::new_v4();
        let (said, ()) = tokio::join!(
            ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env))),
            answering(id, |_| SshAnswer::Allow)
        );
        assert_eq!(ssh_reason(&said.expect("failed")), "Program failed");
        assert_eq!(std::fs::read_to_string(&ran).unwrap(), "ran\n");
    });
}

/// "Connect once" holds to the key it was said of: another one at the same
/// address is a changed key, with no card and nothing sent to it.
#[test]
fn another_key_after_connect_once_is_a_changed_one() {
    run(async {
        let home = Home::new();
        let env = asking_env(&home);
        let (first, then) = (TestServer::default(), TestServer::default());
        let reached = then.passwords.clone();
        let (first, then) = (ssh_server(first).await, ssh_server(then).await);
        // The first connection reaches one server, every later one another.
        let way = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = way.local_addr().unwrap().port();
        tokio::spawn(async move {
            let mut to = first;
            while let Ok((mut client, _)) = way.accept().await {
                let mut server = tokio::net::TcpStream::connect(("127.0.0.1", to)).await.unwrap();
                to = then;
                tokio::spawn(async move { tokio::io::copy_bidirectional(&mut client, &mut server).await });
            }
        });
        let id = Uuid::new_v4();
        let ssh = tunnel(port, SshAuth::Password, "pw");
        let (said, ()) = tokio::join!(
            ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env))),
            answering(id, |question| {
                assert!(matches!(question, SshQuestion::NewServer { .. }), "{question:?}");
                SshAnswer::Once
            })
        );
        let said = said.expect("refused");
        assert_eq!(ssh_reason(&said), "Host key changed", "{said}");
        assert_eq!(reached.load(Ordering::SeqCst), 0);
        assert!(ssh_waiting().iter().all(|w| w.profile != id), "no second card");
    });
}

/// Two hops that share a name don't share a typed password: each is asked.
#[test]
fn two_hops_of_one_name_are_each_asked() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let port = ssh_server(TestServer::default()).await;
        // Through itself to itself.
        let mut ssh = tunnel(port, SshAuth::Password, "");
        ssh.jumps = vec![hop(port, "")];
        let id = Uuid::new_v4();
        let asked = AtomicUsize::new(0);
        let answers = async {
            loop {
                answering(id, |_| {
                    asked.fetch_add(1, Ordering::SeqCst);
                    SshAnswer::Texts(vec![SshSecret::new("pw")])
                })
                .await;
            }
        };
        let said = tokio::select! {
            said = ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env))) => said,
            _ = answers => unreachable!(),
        };
        assert_eq!(said, None);
        assert_eq!(asked.load(Ordering::SeqCst), 2);
    });
}

/// A connect to a new server is two connections to it (one that shows the key,
/// one after the person trusted it): nothing is opened beside them to look.
#[test]
fn a_connect_opens_no_connection_just_to_look() {
    run(async {
        let way = closing_way(ssh_server(TestServer::default()).await, Arc::new(tokio::sync::Notify::new())).await;
        oracle_through(way.0, 1).await;
        assert_eq!(way.1.load(Ordering::SeqCst), 2);
    });
}

/// A connection dropped before the server said anything (a busy sshd) has
/// sent nothing: it is tried again, twice at most.
#[test]
fn a_connection_cut_before_the_server_speaks_is_tried_again() {
    run(async {
        let home = Home::new();
        let env = home.env();
        for dropped in [2, 3] {
            let server = ssh_server(TestServer::default()).await;
            let way = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = way.local_addr().unwrap().port();
            let came = Arc::new(AtomicUsize::new(0));
            let count = came.clone();
            tokio::spawn(async move {
                while let Ok((mut client, _)) = way.accept().await {
                    if count.fetch_add(1, Ordering::SeqCst) < dropped {
                        continue;
                    }
                    let mut to = tokio::net::TcpStream::connect(("127.0.0.1", server)).await.unwrap();
                    tokio::spawn(async move { tokio::io::copy_bidirectional(&mut client, &mut to).await });
                }
            });
            let said = refused(&tunnel(port, SshAuth::Password, "pw"), &env).await;
            assert_eq!(said.is_none(), dropped == 2, "{said:?}");
            assert_eq!(came.load(Ordering::SeqCst), 3);
        }
    });
}

/// Connects that start together (tabs restored after a restart) send a saved
/// password once until it is known to work: a wrong one counts once.
#[test]
fn connects_that_start_together_send_a_wrong_saved_password_once() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let server = TestServer { slow: Duration::from_millis(500), ..TestServer::default() };
        let sent = server.passwords.clone();
        let port = ssh_server(server).await;
        let wrong = tunnel(port, SshAuth::Password, "stale");
        let all = tokio::join!(refused(&wrong, &env), refused(&wrong, &env), refused(&wrong, &env), refused(&wrong, &env));
        for said in [all.0, all.1, all.2, all.3] {
            let said = said.expect("refused");
            assert!(said.contains("refused the password"), "{said}");
        }
        assert_eq!(sent.load(Ordering::SeqCst), 1);

        // One that works goes for each of them, after the first.
        let right = tunnel(port, SshAuth::Password, "pw");
        let all = tokio::join!(refused(&right, &env), refused(&right, &env), refused(&right, &env));
        assert_eq!(all, (None, None, None));
        assert_eq!(sent.load(Ordering::SeqCst), 4);
    });
}

/// With a code after it, the password goes once too: while the server's
/// question is unanswered the others don't send it, however many wait for a
/// turn.
#[test]
fn connects_that_start_together_send_a_password_before_a_code_once() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let server = TestServer {
            then_prompt: true,
            prompt: Some(("Verification code:", false)),
            slow: Duration::from_millis(500),
            ..TestServer::default()
        };
        let sent = server.passwords.clone();
        let ssh = tunnel(ssh_server(server).await, SshAuth::Password, "pw");
        let id = Uuid::new_v4();
        let itself = || ask::for_profile(id, "Shop".into(), refused(&ssh, &env));
        let all = futures::future::join_all((0..12).map(|_| itself())).await;
        // One that comes later doesn't send it either.
        for said in all.into_iter().chain([itself().await]) {
            assert_eq!(ssh_reason(&said.expect("waits")), "Waits for you");
        }
        assert_eq!(sent.load(Ordering::SeqCst), 1);
        // The person's answer settles it.
        let (said, ()) = tokio::join!(
            ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env))),
            answering(id, |_| SshAnswer::Texts(vec![SshSecret::new("pw")]))
        );
        assert_eq!(said, None);
        assert_eq!(sent.load(Ordering::SeqCst), 2);
    });
}

/// Connects given one typed password by one card send it once; refused, all
/// say so, one that was still on its way to the card too: none asks again.
#[test]
fn a_typed_password_shared_by_two_connects_is_sent_once() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let server = TestServer { slow: Duration::from_millis(500), ..TestServer::default() };
        let sent = server.passwords.clone();
        let ssh = tunnel(ssh_server(server).await, SshAuth::Password, "");
        let id = Uuid::new_v4();
        let connect = || ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env)));
        let answer = async {
            tokio::time::sleep(Duration::from_secs(1)).await;
            answering(id, |_| SshAnswer::Texts(vec![SshSecret::new("bad")])).await;
        };
        let together = futures::future::join_all((0..12).map(|_| connect()));
        // Comes while the password is on its way.
        let late = async {
            tokio::time::sleep(Duration::from_millis(1200)).await;
            connect().await
        };
        let all = async { tokio::join!(together, late, answer) };
        let (all, late, ()) = tokio::time::timeout(Duration::from_secs(20), all).await.expect("none left waiting");
        for said in all.into_iter().chain([late]) {
            let said = said.expect("refused");
            assert!(said.contains("refused the password"), "{said}");
        }
        assert_eq!(sent.load(Ordering::SeqCst), 1);
        assert!(ssh_waiting().iter().all(|w| w.profile != id), "no second card");
    });
}

/// A connect that is stopped while it has the turn lets the next one go.
#[test]
fn a_stopped_connect_does_not_hold_the_others() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let server = TestServer { slow: Duration::from_secs(2), ..TestServer::default() };
        let sent = server.passwords.clone();
        let ssh = tunnel(ssh_server(server).await, SshAuth::Password, "pw");
        let first = tokio::spawn({
            let (ssh, env) = (ssh.clone(), env.clone());
            async move { refused(&ssh, &env).await }
        });
        while sent.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let stop = async {
            tokio::time::sleep(Duration::from_millis(500)).await;
            assert_eq!(sent.load(Ordering::SeqCst), 1, "the second waits for the first");
            first.abort();
        };
        let both = async { tokio::join!(refused(&ssh, &env), stop).0 };
        let said = tokio::time::timeout(Duration::from_secs(10), both).await.expect("not held");
        assert_eq!(said, None);
        assert_eq!(sent.load(Ordering::SeqCst), 2);
    });
}

/// A way that goes silent (a Wi-Fi gap, a VPN reconnecting, a closed lid):
/// the tunnel says it isn't answering and closes nothing, so what was open
/// through it goes on when the way is back. A real close ends it at once.
/// The tunnel asks a hundred times as often as it does for a person, so the
/// 45 s of such a gap take under half a second.
#[test]
fn a_silent_tunnel_is_said_to_be_and_nothing_through_it_is_closed() {
    run(async {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let home = Home::new();
        let env = Env { ask_every: Some(Duration::from_millis(100)), ..home.env() };
        let server = ssh_server(TestServer::default()).await;
        let database = echo_server().await;
        // A way to the server that can be frozen: what is sent is held, as
        // TCP does, and nothing is closed.
        let frozen = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let carrying = Arc::new(Mutex::new(Vec::new()));
        let way = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = way.local_addr().unwrap().port();
        let (stop, pumps) = (frozen.clone(), carrying.clone());
        tokio::spawn(async move {
            while let Ok((client, _)) = way.accept().await {
                let to = tokio::net::TcpStream::connect(("127.0.0.1", server)).await.unwrap();
                let (client_read, client_write) = client.into_split();
                let (server_read, server_write) = to.into_split();
                for (mut from, mut into) in [(client_read, server_write), (server_read, client_write)] {
                    let stop = stop.clone();
                    let pump = tokio::spawn(async move {
                        let mut chunk = [0u8; 4096];
                        while let Ok(n @ 1..) = from.read(&mut chunk).await {
                            while stop.load(Ordering::SeqCst) {
                                tokio::time::sleep(Duration::from_millis(10)).await;
                            }
                            if into.write_all(&chunk[..n]).await.is_err() {
                                break;
                            }
                        }
                    });
                    pumps.lock().push(pump.abort_handle());
                }
            }
        });
        let ssh = tunnel(port, SshAuth::Password, "pw");
        let opened = open_in(&ssh, &env, ("127.0.0.1", database), &mut |_, _| {}).await.expect("opens");
        let mut through = tokio::net::TcpStream::connect(opened.local).await.unwrap();
        through.write_all(b"ping").await.unwrap();
        let mut back = [0u8; 4];
        through.read_exact(&mut back).await.unwrap();
        assert!(opened.is_alive() && !opened.is_silent());

        frozen.store(true, Ordering::SeqCst);
        through.write_all(b"comm").await.unwrap();
        let said = async {
            while !opened.is_silent() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(10), said).await.expect("said not to answer");
        // Far longer than the silences it takes to be said.
        assert!(tokio::time::timeout(Duration::from_secs(1), through.read(&mut back)).await.is_err(), "nothing closed");
        assert!(opened.is_alive());

        // The way is back: what was sent meanwhile arrives and is answered,
        // and the tunnel says so by itself.
        frozen.store(false, Ordering::SeqCst);
        tokio::time::timeout(Duration::from_secs(10), through.read_exact(&mut back)).await.expect("answered").unwrap();
        assert_eq!(&back, b"comm");
        let answering = async {
            while opened.is_silent() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(10), answering).await.expect("answers again");

        // A real close is another thing: everything through it closes.
        carrying.lock().iter().for_each(tokio::task::AbortHandle::abort);
        let closed = tokio::time::timeout(Duration::from_secs(10), through.read(&mut back)).await.expect("closed");
        assert!(matches!(closed, Ok(0) | Err(_)));
        assert!(!opened.is_alive());
    });
}

/// Who nobody pressed for is told what a person is being asked, not kept
/// waiting; the person's own connect waits its turn.
#[test]
fn a_run_behind_a_question_is_told() {
    run(async {
        let home = Home::new();
        let env = asking_env(&home);
        let ssh = tunnel(ssh_server(TestServer::default()).await, SshAuth::Password, "pw");
        let id = Uuid::new_v4();
        let meanwhile = async {
            let told = ask::unless_person_asked(id, std::future::pending::<()>()).await;
            assert!(told.expect_err("asked").ends_with("is new"));
            let waits = by_person(ask::unless_person_asked(id, std::future::pending::<()>()));
            assert!(tokio::time::timeout(Duration::from_millis(200), waits).await.is_err());
            answering(id, |_| SshAnswer::Once).await;
        };
        let (said, ()) = tokio::join!(ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env))), meanwhile);
        assert_eq!(said, None);
    });
}

/// The library reads nothing while the server's own question waits; the
/// server giving up is seen all the same.
#[test]
fn a_server_that_gives_up_during_its_own_question_is_noticed() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let mut config = server_config(vec![new_key(Algorithm::Ed25519)]);
        config.methods = only(&[MethodKind::KeyboardInteractive]);
        config.inactivity_timeout = Some(Duration::from_secs(2));
        let port = serve("127.0.0.1", config, TestServer { prompt: Some(("Verification code:", false)), ..TestServer::default() }).await;
        let ssh = tunnel(port, SshAuth::Password, "");
        let id = Uuid::new_v4();
        let connect = ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env)));
        let said = tokio::time::timeout(Duration::from_secs(20), connect).await.expect("noticed").expect("gave up");
        assert!(said.contains("stopped waiting for your answer"), "{said}");
        // Not the network's fault: the title says what happened.
        let (title, hint) = super::tunnel_trouble(&said, "127.0.0.1", None);
        assert_eq!(title, "127.0.0.1 stopped waiting for your answer.");
        assert!(hint.starts_with("Try again"), "{hint}");
        let left = ssh_waiting().into_iter().find(|w| w.profile == id).expect("the card says so");
        assert!(left.stopped && !left.live);
        dismiss_ssh(left.id);
    });
}

/// A key only `~/.ssh/config` names, the agent chosen: its passphrase is
/// asked for, as ssh asks.
#[test]
fn a_locked_key_the_config_names_is_asked_about() {
    run(async {
        let home = Home::new();
        let env = home.env();
        home.write("locked", KEY_ENCRYPTED);
        home.write(".ssh/config", "Host 127.0.0.1\n  IdentityAgent none\n  IdentityFile ~/locked\n");
        let port = ssh_server(taking(public(KEY_ENCRYPTED, Some("hunter42")))).await;
        let ssh = tunnel(port, SshAuth::Agent, "");
        let said = refused(&ssh, &env).await.expect("nobody there");
        assert_eq!(ssh_reason(&said), "Waits for you", "{said}");
        let id = Uuid::new_v4();
        let answers = async {
            for (typed, wrong_before) in [("nope", false), ("hunter42", true)] {
                answering(id, |question| {
                    let SshQuestion::Passphrase { again, save_hop: None, .. } = question else { panic!("{question:?}") };
                    assert_eq!(*again, wrong_before);
                    SshAnswer::Texts(vec![SshSecret::new(typed)])
                })
                .await;
            }
        };
        let (said, ()) = tokio::join!(ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env))), answers);
        assert_eq!(said, None);
    });
}

/// A server with prompts only: asked in its own words, with the agent chosen
/// as with a password that isn't saved.
#[test]
fn a_servers_own_prompts_are_shown_whatever_was_chosen() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let mut config = server_config(vec![new_key(Algorithm::Ed25519)]);
        config.methods = only(&[MethodKind::KeyboardInteractive]);
        let port = serve("127.0.0.1", config, TestServer { prompt: Some(("Duo passcode:", false)), ..TestServer::default() }).await;
        for auth in [SshAuth::Agent, SshAuth::Password] {
            let ssh = tunnel(port, auth, "");
            let id = Uuid::new_v4();
            let (said, ()) = tokio::join!(
                ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env))),
                answering(id, |question| {
                    assert!(matches!(question, SshQuestion::ServerAsks { .. }), "{question:?}");
                    SshAnswer::Texts(vec![SshSecret::new("pw")])
                })
            );
            assert_eq!(said, None);
        }
    });
}

/// Asked again with nothing changed: the same question, so that the card a
/// person has open still answers it.
#[test]
fn a_retry_keeps_the_waiting_question() {
    run(async {
        let home = Home::new();
        let env = asking_env(&home);
        let ssh = tunnel(ssh_server(TestServer::default()).await, SshAuth::Password, "pw");
        let id = Uuid::new_v4();
        let waiting = || ssh_waiting().into_iter().filter(|w| w.profile == id).map(|w| w.id).collect::<Vec<_>>();
        ask::for_profile(id, "Shop".into(), refused(&ssh, &env)).await.expect("waits");
        let first = waiting();
        assert_eq!(first.len(), 1);
        ask::for_profile(id, "Shop".into(), refused(&ssh, &env)).await.expect("waits");
        assert_eq!(waiting(), first);
        assert_eq!(answer_ssh(first[0], SshAnswer::Once), Ok(SshAnswered::ConnectAgain));
    });
}

/// The handshake runs in the library's own task: the changed key is still
/// filed under the connection that met it.
#[test]
fn a_changed_key_is_kept_for_its_connection() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let port = ssh_server(TestServer::default()).await;
        let other = new_key(Algorithm::Ed25519).public_key().to_openssh().unwrap();
        home.write(".ssh/known_hosts", &format!("[127.0.0.1]:{port} {other}\n"));
        let id = Uuid::new_v4();
        ask::for_profile(id, "Shop".into(), refused(&tunnel(port, SshAuth::Password, "pw"), &env)).await.expect("changed");
        let changed = ssh_changed_key(id).expect("kept");
        assert_eq!((changed.line, changed.host.as_str()), (1, "127.0.0.1"));
        assert!(changed.recorded.starts_with("SHA256:") && changed.recorded != changed.shown, "{changed:?}");
    });
}

/// What the steps of a connect say of a hop that refuses.
#[test]
fn a_refused_hop_is_said_by_its_reason() {
    let (seen, short, title, message) = run(async {
        let (jump, bastion) = (ssh_server(TestServer::default()).await, ssh_server(TestServer::default()).await);
        let mut p = crate::ConnectionProfile::new(crate::Engine::Postgres);
        let mut ssh = tunnel(bastion, SshAuth::Password, "nope");
        ssh.jumps.push(hop(jump, "pw"));
        p.ssh = Some(ssh);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = seen.clone();
        let id = p.id;
        let connect = crate::Connection::connect_staged(p, crate::ActivityLog::default(), move |s, st| sink.lock().push((s, st)));
        let error = saying_once(id, connect).await.err().expect("the second hop refuses");
        let seen = seen.lock().clone();
        (seen, error.short(), error.title, error.message)
    });
    assert_eq!(short, "Password refused");
    assert!(title.ends_with("refused the sign-in."), "{title}");
    assert!(!message.contains("nope"));
    let failed = seen.iter().find_map(|(s, st)| match st {
        crate::StageState::Failed { detail, .. } => Some((s.label(crate::Engine::Postgres), detail.clone())),
        _ => None,
    });
    let (label, detail) = failed.expect("a failed step");
    assert!(label.starts_with("SSH me@127.0.0.1:") && detail == "Password refused", "{label} {detail}");
}

#[test]
fn refused_port_is_reported_per_hop() {
    let home = Home::new();
    // Bind and drop a listener to get a port nothing listens on.
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut ssh = SshTunnel::new("127.0.0.1", "me");
    ssh.port = port;
    ssh.jumps.push(SshHop { host: "127.0.0.1".into(), port, port_given: None, user: "j".into(), auth: SshAuth::Agent, secret: String::new() });
    let r = run(test(&ssh, &home.env(), Some(("db.internal", 5432))));
    assert_eq!(r.len(), 3);
    assert_eq!(r[0].label, format!("j@127.0.0.1:{port}"));
    assert!(!r[0].ok && r[0].error.as_deref().unwrap().contains("Nothing answers"), "{r:?}");
    assert!(r[1].error.is_none() && r[2].error.is_none() && !r[2].ok, "later hops not tried: {r:?}");
    assert_eq!(r[2].label, "db.internal:5432");
}

/// The recorded kind of key is asked for, and another kind alone is a change.
#[test]
fn a_recorded_host_must_show_its_recorded_key() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let (ed, ecdsa) = (new_key(Algorithm::Ed25519), new_key(Algorithm::Ecdsa { curve: EcdsaCurve::NistP256 }));
        let recorded = ecdsa.public_key().to_openssh().unwrap();

        // Both offered: the recorded one is asked for, not the preferred one.
        let both = serve("127.0.0.1", server_config(vec![ed.clone(), ecdsa]), TestServer::default()).await;
        home.write(".ssh/known_hosts", &format!("[127.0.0.1]:{both} {recorded}\n"));
        let r = test(&tunnel(both, SshAuth::Password, "pw"), &env, None).await;
        assert!(r[0].ok && r[0].new_host_key.is_none(), "{r:?}");

        // Only a kind that isn't recorded: refused, before any password.
        let other = serve("127.0.0.1", server_config(vec![ed.clone()]), TestServer::default()).await;
        home.write(".ssh/known_hosts", &format!("[127.0.0.1]:{other} {recorded}\n"));
        let said = refused(&tunnel(other, SshAuth::Password, "pw"), &env).await.expect("refused");
        assert_eq!(ssh_reason(&said), "Host key changed", "{said}");

        let shown = ed.public_key().to_openssh().unwrap();
        home.write(".ssh/known_hosts", &format!("@revoked * {shown}\n"));
        let said = refused(&tunnel(other, SshAuth::Password, "pw"), &env).await.expect("revoked");
        assert_eq!(ssh_reason(&said), "Host key revoked", "{said}");

        // A wildcard record, and a hashed one.
        home.write(".ssh/known_hosts", &format!("[127.*]:{other} {shown}\n"));
        let r = test(&tunnel(other, SshAuth::Password, "pw"), &env, None).await;
        assert!(r[0].ok && r[0].new_host_key.is_none(), "{r:?}");
        let salt = [7u8; 20];
        let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, &salt);
        let hash = ring::hmac::sign(&key, format!("[127.0.0.1]:{other}").as_bytes());
        home.write(".ssh/known_hosts2", &format!("|1|{}|{} {recorded}\n", base64(&salt), base64(hash.as_ref())));
        std::fs::remove_file(home.0.join(".ssh/known_hosts")).unwrap();
        let said = refused(&tunnel(other, SshAuth::Password, "pw"), &env).await.expect("hashed record");
        assert_eq!(ssh_reason(&said), "Host key changed", "{said}");

        // There, and not readable: never taken for empty.
        std::fs::create_dir(home.0.join(".ssh/known_hosts")).unwrap();
        let said = refused(&tunnel(other, SshAuth::Password, "pw"), &env).await.expect("unreadable");
        assert_eq!(ssh_reason(&said), "Known hosts unreadable", "{said}");
    });
}

fn base64(bytes: &[u8]) -> String {
    const SET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= chunk.len() { SET[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

fn certificate(key: &PublicKey, ca: &PrivateKey, kind: CertType, principal: &str) -> russh::keys::Certificate {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let mut builder = Builder::new_with_random_nonce(&mut rand::rng(), key.key_data().clone(), now - 60, now + 3600).unwrap();
    builder.cert_type(kind).unwrap();
    builder.valid_principal(principal).unwrap();
    builder.sign(ca).unwrap()
}

#[test]
fn a_host_certificate_is_taken_only_from_a_recorded_authority() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let (ca, stranger, host) = (new_key(Algorithm::Ed25519), new_key(Algorithm::Ed25519), new_key(Algorithm::Ed25519));
        let cert = certificate(host.public_key(), &ca, CertType::Host, "127.0.0.1");
        let mut config = server_config(vec![host]);
        config.certificates = vec![cert];
        let port = serve("127.0.0.1", config, TestServer::default()).await;
        let ssh = tunnel(port, SshAuth::Password, "pw");

        home.write(".ssh/known_hosts", &format!("@cert-authority * {}\n", ca.public_key().to_openssh().unwrap()));
        let r = test(&ssh, &env, None).await;
        assert!(r[0].ok && r[0].new_host_key.is_none(), "{r:?}");

        home.write(".ssh/known_hosts", &format!("@cert-authority * {}\n", stranger.public_key().to_openssh().unwrap()));
        let said = refused(&ssh, &env).await.expect("another authority");
        assert_eq!(ssh_reason(&said), "Host not trusted", "{said}");

        // A bare key where only an authority is on record, and one whose
        // record can't be read.
        let bare = ssh_server(TestServer::default()).await;
        let ssh = tunnel(bare, SshAuth::Password, "pw");
        home.write(".ssh/known_hosts", &format!("@cert-authority [127.0.0.1]:{bare} {}\n", ca.public_key().to_openssh().unwrap()));
        let said = refused(&ssh, &env).await.expect("a bare key");
        assert_eq!(ssh_reason(&said), "Host not trusted", "{said}");
        home.write(".ssh/known_hosts", &format!("[127.0.0.1]:{bare} ssh-ed25519 not-a-key\n"));
        let said = refused(&ssh, &env).await.expect("an unreadable record");
        assert_eq!(ssh_reason(&said), "Host key changed", "{said}");
    });
}

#[test]
fn a_server_that_wants_two_steps_gets_both() {
    run(async {
        let home = Home::new();
        let env = home.env();
        home.write(".ssh/id_ed25519", KEY);
        let server = TestServer { then_key: true, ..taking(public(KEY, None)) };
        let port = ssh_server(server).await;
        assert_eq!(refused(&tunnel(port, SshAuth::Password, "pw"), &env).await, None);

        // Without a key for the second step it says what was accepted.
        std::fs::remove_file(home.0.join(".ssh/id_ed25519")).unwrap();
        let said = refused(&tunnel(port, SshAuth::Password, "pw"), &env).await.expect("no key");
        assert!(!said.contains("refused the password"), "{said}");
        assert!(said.contains("No key in ~/.ssh"), "{said}");
    });
}

#[test]
fn keyboard_interactive_takes_the_password_and_says_what_else_is_asked() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let config = || {
            let mut config = server_config(vec![new_key(Algorithm::Ed25519)]);
            config.methods = only(&[MethodKind::KeyboardInteractive]);
            config
        };
        let password = TestServer { prompt: Some(("Password:", false)), ..TestServer::default() };
        let port = serve("127.0.0.1", config(), password).await;
        assert_eq!(refused(&tunnel(port, SshAuth::Password, "pw"), &env).await, None);
        let said = refused(&tunnel(port, SshAuth::Password, "nope"), &env).await.expect("wrong");
        assert_eq!(ssh_reason(&said), "Password refused", "{said}");

        let code = TestServer { prompt: Some(("Verification code:", false)), ..TestServer::default() };
        let port = serve("127.0.0.1", config(), code).await;
        let said = refused(&tunnel(port, SshAuth::Password, "nope"), &env).await.expect("a code");
        assert_eq!(ssh_reason(&said), "Waits for you", "{said}");

        // With a person there, the server's words are shown and the answer
        // goes back.
        let ssh = tunnel(port, SshAuth::Password, "nope");
        let id = Uuid::new_v4();
        let (said, ()) = tokio::join!(
            ask::for_profile(id, "Shop".into(), by_person(refused(&ssh, &env))),
            answering(id, |question| {
                let SshQuestion::ServerAsks { prompts, again, .. } = question else { panic!("{question:?}") };
                assert_eq!(*prompts, [SshPrompt { text: "Verification code:".into(), echo: false }]);
                assert!(!again);
                SshAnswer::Texts(vec![SshSecret::new("pw")])
            })
        );
        assert_eq!(said, None);
    });
}

/// Waits for the question of `profile` and answers it.
async fn answering(profile: Uuid, answer: impl FnOnce(&SshQuestion) -> SshAnswer) {
    let mut changes = ssh_waiting_changes();
    let waiting = loop {
        if let Some(waiting) = ssh_waiting().into_iter().find(|w| w.profile == profile && w.live) {
            break waiting;
        }
        tokio::time::timeout(Duration::from_secs(10), changes.changed()).await.expect("a question").unwrap();
    };
    let reply = answer(&waiting.question);
    assert_eq!(answer_ssh(waiting.id, reply), Ok(SshAnswered::Sent));
}

/// Runs `connect` as the person's own, who says "connect once" to each new
/// server: `connect_staged` reads this computer's ssh files, which record no
/// test server, and "once" writes nothing to them.
async fn saying_once<T>(profile: Uuid, connect: impl std::future::Future<Output = T>) -> T {
    let answers = async {
        loop {
            answering(profile, |question| {
                assert!(matches!(question, SshQuestion::NewServer { .. }), "{question:?}");
                SshAnswer::Once
            })
            .await;
        }
    };
    tokio::select! {
        out = by_person(connect) => out,
        _ = answers => unreachable!(),
    }
}

#[test]
fn key_files_of_each_kind_sign_in() {
    run(async {
        let home = Home::new();
        let env = home.env();
        for (name, text, passphrase) in [
            ("openssh", KEY, ""),
            ("openssh-encrypted", KEY_ENCRYPTED, "hunter42"),
            ("putty", KEY_PPK, ""),
            ("putty-encrypted", KEY_PPK_ENCRYPTED, "123"),
            ("pem", KEY_PEM, ""),
        ] {
            let path = home.write(name, text);
            let port = ssh_server(taking(public(text, (!passphrase.is_empty()).then_some(passphrase)))).await;
            assert_eq!(refused(&tunnel(port, SshAuth::KeyFile(path.clone()), passphrase), &env).await, None, "{name}");
            if !passphrase.is_empty() {
                let said = refused(&tunnel(port, SshAuth::KeyFile(path), ""), &env).await.expect(name);
                assert_eq!(ssh_reason(&said), "Waits for you", "{name}: {said}");
            }
        }

        let port = ssh_server(TestServer::default()).await;
        let chosen = home.write("key.pub", &public(KEY, None).to_openssh().unwrap());
        let said = refused(&tunnel(port, SshAuth::KeyFile(chosen), ""), &env).await.expect("public");
        assert_eq!(ssh_reason(&said), "Public key chosen", "{said}");
        let key = home.write("key", KEY);
        let said = refused(&tunnel(port, SshAuth::KeyFile(key), ""), &env).await.expect("not taken");
        assert_eq!(ssh_reason(&said), "Key refused", "{said}");
        assert!(said.contains("It accepts:") && said.contains("password"), "{said}");
    });
}

#[test]
fn the_certificate_beside_a_key_is_offered() {
    run(async {
        let home = Home::new();
        let key = home.write("key", KEY);
        let ca = new_key(Algorithm::Ed25519);
        let cert = certificate(&public(KEY, None), &ca, CertType::User, "me");
        home.write("key-cert.pub", &cert.to_openssh().unwrap());
        let server = TestServer { certificate_only: true, ..taking(public(KEY, None)) };
        let port = ssh_server(server).await;
        assert_eq!(refused(&tunnel(port, SshAuth::KeyFile(key), ""), &home.env()).await, None);
    });
}

#[test]
fn the_config_names_the_host_the_user_the_key_and_the_jumps() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let jump = ssh_server(taking(public(KEY, None))).await;
        let bastion = ssh_server(taking(public(KEY, None))).await;
        let db = echo_server().await;
        home.write("keys/mine", KEY);
        home.write(".ssh/config.d/jump", &format!("Host hop\n  HostName 127.0.0.1\n  Port {jump}\n  User j\n"));
        home.write(
            ".ssh/config",
            &format!(
                "Include config.d/*\nHost inner !other\n  HostName = 127.0.0.1\n  Port {bastion}\n  User=me\n  ProxyJump hop\n\
                 Host fenced\n  ProxyCommand cloudflared access ssh --hostname %h\n\
                 Match host 127.0.0.1\n  IdentityFile \"~/keys/mine\"\n"
            ),
        );
        let mut ssh = SshTunnel::new("inner", "");
        ssh.auth = SshAuth::Agent;
        let mut seen = Vec::new();
        let tunnel = open_in(&ssh, &env, ("127.0.0.1", db), &mut |i, r| seen.push((i, r.map(drop).map_err(str::to_string)))).await;
        assert!(tunnel.is_ok(), "{seen:?}");
        // The jump is part of the one hop the form has.
        assert_eq!(seen, [(0, Ok(())), (1, Ok(()))]);
        // And said to have been taken: an alias's jump is followed at once.
        let r = test(&ssh, &env, None).await;
        assert!(r[0].label.ends_with(&format!("through j@hop:{jump}")), "{r:?}");

        let said = refused(&SshTunnel::new("fenced", "me"), &env).await.expect("not run");
        assert_eq!(ssh_reason(&said), "Waits for you", "{said}");
    });
}

#[test]
fn a_server_that_forbids_forwarding_is_said_to() {
    run(async {
        let home = Home::new();
        let port = ssh_server(TestServer { forbid: true, ..TestServer::default() }).await;
        let r = test(&tunnel(port, SshAuth::Password, "pw"), &home.env(), Some(("::1", 5432))).await;
        let said = r[1].error.as_deref().expect("forbidden");
        assert_eq!(ssh_reason(said), "Forwarding forbidden", "{said}");
        assert_eq!(r[1].label, "[::1]:5432");
        assert!(said.contains("[::1]:5432"), "{said}");
    });
}

#[test]
fn a_hop_is_reached_over_ipv6() {
    if let Err(e) = std::net::TcpListener::bind("[::1]:0") {
        eprintln!("skipped: ::1 can't be bound here ({e})");
        return;
    }
    run(async {
        let home = Home::new();
        let port = serve("::1", server_config(vec![new_key(Algorithm::Ed25519)]), TestServer::default()).await;
        let mut ssh = tunnel(port, SshAuth::Password, "pw");
        ssh.host = "::1".into();
        assert_eq!(refused(&ssh, &home.env()).await, None);
    });
}

#[test]
fn a_handshake_with_nothing_in_common_names_what_the_server_offers() {
    run(async {
        let home = Home::new();
        let mut config = server_config(vec![new_key(Algorithm::Ed25519)]);
        config.preferred = russh::Preferred { cipher: Cow::Owned(vec![russh::cipher::AES_256_CBC]), ..russh::Preferred::DEFAULT };
        let port = serve("127.0.0.1", config, TestServer::default()).await;
        let said = refused(&tunnel(port, SshAuth::Password, "pw"), &home.env()).await.expect("nothing shared");
        assert!(said.contains("share no cipher") && said.contains("aes256-cbc"), "{said}");
        assert_eq!(ssh_reason(&said), "No shared algorithm");
    });
}

/// A saved password answers one hidden question, once.
#[test]
fn a_saved_password_is_never_shown_nor_sent_twice() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let mut config = server_config(vec![new_key(Algorithm::Ed25519)]);
        config.methods = only(&[MethodKind::KeyboardInteractive]);
        let shown = TestServer { prompt: Some(("Password:", true)), ..TestServer::default() };
        let port = serve("127.0.0.1", config, shown).await;
        let said = refused(&tunnel(port, SshAuth::Password, "pw"), &env).await.expect("echoed");
        assert_eq!(ssh_reason(&said), "Waits for you", "{said}");

        let again = TestServer { then_prompt: true, prompt: Some(("Password:", false)), ..TestServer::default() };
        let port = ssh_server(again).await;
        let said = refused(&tunnel(port, SshAuth::Password, "pw"), &env).await.expect("asked again");
        assert_eq!(ssh_reason(&said), "Waits for you", "{said}");
    });
}

#[test]
fn a_host_typed_in_full_takes_the_configs_jump_only_when_it_does_not_answer() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let host_key = new_key(Algorithm::Ed25519);
        let shown = host_key.public_key().to_openssh().unwrap();
        let host = serve("127.0.0.1", server_config(vec![host_key]), TestServer::default()).await;
        let (jump, db) = (ssh_server(TestServer::default()).await, echo_server().await);
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        home.write(".ssh/known_hosts", &format!("[127.0.0.1]:{host} {shown}\n[127.0.0.1]:{closed} {shown}\n"));
        home.write(".ssh/id_ed25519", KEY);
        let config = |user: &str| format!("Host 127.0.0.1\n  ProxyJump {user}@localhost:{jump}\n");
        home.write(".ssh/config", &config("j"));
        // The jump takes no key: had it been used, the tunnel would fail.
        let r = test(&tunnel(host, SshAuth::Password, "pw"), &env, Some(("127.0.0.1", db))).await;
        assert!(r.iter().all(|r| r.ok) && !r[0].label.contains("through"), "{r:?}");
        // A refused sign-in sends it no other way.
        let r = test(&tunnel(host, SshAuth::Password, "nope"), &env, None).await;
        assert!(r[0].error.as_deref().is_some_and(|e| e.contains("refused the password") && !e.starts_with("Through")), "{r:?}");

        // Nothing answers there: the jump is taken, and said.
        let through = format!("Through j@localhost:{jump}: ");
        let r = test(&tunnel(closed, SshAuth::Password, "pw"), &env, None).await;
        assert!(r[0].error.as_deref().is_some_and(|e| e.starts_with(&through)), "{r:?}");
        // With no key on record there, nothing would tell the host from
        // another at its address: the config's way at once.
        std::fs::remove_file(home.0.join(".ssh/known_hosts")).unwrap();
        let r = test(&tunnel(host, SshAuth::Password, "pw"), &env, None).await;
        assert!(r[0].error.as_deref().is_some_and(|e| e.starts_with(&through)), "{r:?}");
    });
}

/// What the profile sets wins over the config, and a profile saved before the
/// config was read goes where it went.
#[test]
fn what_the_person_set_wins_over_the_config() {
    let home = Home::new();
    let env = home.env();
    home.write(
        ".ssh/config",
        "Host work\n  HostName real.example.net\n  Port 2222\nHost db.example.com\n  Port 2200\n  ProxyCommand nc %h %p\n",
    );
    let way = |host: &str, port: u16, given: Option<bool>| {
        let mut ssh = SshTunnel::new(host, "");
        ssh.port = port;
        ssh.port_given = given;
        let w = way_in_with(&ssh, &env).expect("a host");
        (w.host, w.port, w.proxied)
    };
    let real = || "real.example.net".to_string();
    assert_eq!(way("work", 22, None), (real(), 2222, false), "an alias saved before");
    assert_eq!(way("work", 22, Some(false)), (real(), 2222, false), "left empty");
    assert_eq!(way("work", 22, Some(true)), (real(), 22, false), "22 typed");
    assert_eq!(way("work", 2022, None), (real(), 2022, false));
    let full = || "db.example.com".to_string();
    assert_eq!(way("db.example.com", 22, None), (full(), 22, true), "typed in full, saved before");
    assert_eq!(way("db.example.com", 22, Some(false)), (full(), 2200, true));
}

#[test]
fn an_ipv6_hop_is_shown_in_brackets_and_keeps_its_secrets_name() {
    let hop = SshHop { host: "::1".into(), port: 22, port_given: None, user: "me".into(), auth: SshAuth::Password, secret: String::new() };
    assert_eq!(hop.label(), "me@[::1]:22");
    assert_eq!(hop.secret_key(), "me@::1:22");
}

#[test]
fn the_configs_word_on_host_keys_holds() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let host_key = new_key(Algorithm::Ed25519);
        let shown = host_key.public_key().to_openssh().unwrap();
        let port = serve("127.0.0.1", server_config(vec![host_key]), TestServer::default()).await;
        let ssh = tunnel(port, SshAuth::Password, "pw");
        let why = |said: Option<String>| said.map(|s| ssh_reason(&s).to_string());
        let with = |config: &str| {
            home.write(".ssh/config", &format!("Host 127.0.0.1 # a comment\n{config}"));
        };

        with("  StrictHostKeyChecking yes\n");
        assert_eq!(why(refused(&ssh, &env).await), Some("Host key not recorded".into()));
        with("  KnownHostsCommand /bin/false\n");
        assert_eq!(why(refused(&ssh, &env).await), Some("Not supported yet".into()));
        // Recorded in a file the config names, with tokens and a space.
        home.write(&format!("my keys/127.0.0.1_{port}"), &format!("[127.0.0.1]:{port} {shown}\n"));
        with("  UserKnownHostsFile \"~/my keys/%h_%p\"\n  StrictHostKeyChecking yes\n");
        assert_eq!(refused(&ssh, &env).await, None);
        with("  UserKnownHostsFile ~/keys/%z\n");
        assert_eq!(why(refused(&ssh, &env).await), Some("Known hosts unreadable".into()));
        // An alias of its own is recorded without a port.
        home.write(".ssh/known_hosts", &format!("prod {}\n", new_key(Algorithm::Ed25519).public_key().to_openssh().unwrap()));
        with("  HostKeyAlias prod\n");
        assert_eq!(why(refused(&ssh, &env).await), Some("Host key changed".into()));
        home.write("revoked", &format!("{shown}\n"));
        std::fs::remove_file(home.0.join(".ssh/known_hosts")).unwrap();
        with("  RevokedHostKeys ~/revoked\n");
        assert_eq!(why(refused(&ssh, &env).await), Some("Host key revoked".into()));
        with("  RevokedHostKeys ~/nowhere\n");
        assert_eq!(why(refused(&ssh, &env).await), Some("Known hosts unreadable".into()));
    });
}

#[cfg(unix)]
#[test]
fn a_config_or_key_that_others_can_reach_is_refused() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let port = ssh_server(taking(public(KEY, None))).await;
        let key = home.write("key", KEY);
        allow(&key, 0o644);
        let said = refused(&tunnel(port, SshAuth::KeyFile(key), ""), &env).await.expect("readable");
        assert!(said.contains("chmod 600"), "{said}");

        let config = home.write(".ssh/config", "");
        allow(&config, 0o666);
        let said = refused(&tunnel(port, SshAuth::Password, "pw"), &env).await.expect("writable");
        assert!(said.contains("others can write it"), "{said}");

        // A config that includes itself is refused, not half read.
        home.write(".ssh/config", "Include config\n");
        let said = refused(&tunnel(port, SshAuth::Password, "pw"), &env).await.expect("a circle");
        assert!(said.contains("nested too deeply"), "{said}");
    });
}

#[test]
fn an_expired_password_is_said_to_be() {
    run(async {
        let home = Home::new();
        let mut config = server_config(vec![new_key(Algorithm::Ed25519)]);
        config.methods = only(&[MethodKind::KeyboardInteractive]);
        let server = TestServer { prompt: Some(("New password:", false)), ..TestServer::default() };
        let port = serve("127.0.0.1", config, server).await;
        let said = refused(&tunnel(port, SshAuth::Password, "pw"), &home.env()).await.expect("expired");
        assert_eq!(ssh_reason(&said), "Password expired", "{said}");
    });
}

/// The form says password; the server wants a key first, or takes keys only.
#[test]
fn a_server_that_wants_a_key_first_or_only_is_answered_so() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let keys_first = || {
            let mut config = server_config(vec![new_key(Algorithm::Ed25519)]);
            config.methods = only(&[MethodKind::PublicKey]);
            config
        };
        home.write(".ssh/id_ed25519", KEY);
        let both = TestServer { then_password: true, ..taking(public(KEY, None)) };
        let port = serve("127.0.0.1", keys_first(), both).await;
        assert_eq!(refused(&tunnel(port, SshAuth::Password, "pw"), &env).await, None);

        let port = serve("127.0.0.1", keys_first(), TestServer::default()).await;
        let said = refused(&tunnel(port, SshAuth::Password, "pw"), &env).await.expect("keys only");
        assert!(said.contains("doesn’t take passwords") && said.contains("publickey"), "{said}");
        assert_eq!(ssh_reason(&said), "Sign-in not offered");
    });
}

#[test]
fn a_wrong_or_missing_passphrase_is_said_in_words() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let port = ssh_server(TestServer::default()).await;
        let why = |said: Option<String>| said.map(|s| ssh_reason(&s).to_string());
        for (name, text) in [("openssh", KEY_ENCRYPTED), ("putty", KEY_PPK_ENCRYPTED)] {
            let path = home.write(name, text);
            let said = refused(&tunnel(port, SshAuth::KeyFile(path), "wrong"), &env).await;
            assert_eq!(why(said), Some("Waits for you".into()), "{name}");
        }
        // Only the headers are read for these.
        let pem = "-----BEGIN EC PRIVATE KEY-----\nProc-Type: 4,ENCRYPTED\nDEK-Info: AES-256-CBC,00\n\nAAAA\n-----END EC PRIVATE KEY-----\n";
        let said = refused(&tunnel(port, SshAuth::KeyFile(home.write("ec", pem)), "x"), &env).await.expect("ec");
        assert!(said.contains("ssh-keygen -p"), "{said}");
        let pkcs8 = "-----BEGIN ENCRYPTED PRIVATE KEY-----\nAAAA\n-----END ENCRYPTED PRIVATE KEY-----\n";
        let said = refused(&tunnel(port, SshAuth::KeyFile(home.write("p8", pkcs8)), ""), &env).await;
        assert_eq!(why(said), Some("Waits for you".into()));
    });
}

/// A recorded line that matches is enough, whichever it is.
#[test]
fn any_recorded_line_of_the_host_is_enough() {
    run(async {
        let home = Home::new();
        let env = home.env();
        let host_key = new_key(Algorithm::Ed25519);
        let shown = host_key.public_key().to_openssh().unwrap();
        let port = serve("127.0.0.1", server_config(vec![host_key]), TestServer::default()).await;
        let other = new_key(Algorithm::Ed25519).public_key().to_openssh().unwrap();
        home.write(".ssh/known_hosts", &format!("[127.0.0.1]:{port} {other}\n[127.0.0.1]:{port} {shown}\n"));
        assert_eq!(refused(&tunnel(port, SshAuth::Password, "pw"), &env).await, None);
    });
}

/// A way to the server that can stop carrying what the connections made so
/// far send, and take it up again; later ones are untouched.
struct Path {
    port: u16,
    made: Arc<AtomicUsize>,
    /// Connections numbered below this carry nothing.
    stopped: Arc<AtomicUsize>,
    /// What carries each connection, both ways, in their order.
    carrying: Arc<parking_lot::Mutex<Vec<[tokio::task::AbortHandle; 2]>>>,
}

impl Path {
    /// Closes connection `number`, at both ends.
    fn cut(&self, number: usize) {
        self.carrying.lock()[number].iter().for_each(|way| way.abort());
    }
}

async fn path_to(server: u16) -> Path {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let path = Path { port: listener.local_addr().unwrap().port(), made: Arc::default(), stopped: Arc::default(), carrying: Arc::default() };
    let (made, stopped, carrying) = (path.made.clone(), path.stopped.clone(), path.carrying.clone());
    tokio::spawn(async move {
        while let Ok((near, _)) = listener.accept().await {
            let number = made.fetch_add(1, Ordering::SeqCst);
            let far = tokio::net::TcpStream::connect(("127.0.0.1", server)).await.unwrap();
            let ((from_near, to_near), (from_far, to_far)) = (near.into_split(), far.into_split());
            let out = tokio::spawn(carry(from_near, to_far, number, stopped.clone()));
            let back = tokio::spawn(carry(from_far, to_near, number, stopped.clone()));
            carrying.lock().push([out.abort_handle(), back.abort_handle()]);
        }
    });
    path
}

async fn carry(
    mut from: tokio::net::tcp::OwnedReadHalf,
    mut to: tokio::net::tcp::OwnedWriteHalf,
    number: usize,
    stopped: Arc<AtomicUsize>,
) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut buffer = [0u8; 4096];
    while let Ok(n @ 1..) = from.read(&mut buffer).await {
        while number < stopped.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        if to.write_all(&buffer[..n]).await.is_err() {
            break;
        }
    }
}

/// What the echo behind `tunnel` sends back on `session`.
async fn echoed(session: &mut tokio::net::TcpStream) -> Option<u8> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    session.write_all(b"x").await.ok()?;
    let mut byte = [0u8; 1];
    tokio::time::timeout(Duration::from_secs(5), session.read_exact(&mut byte)).await.ok()?.ok()?;
    Some(byte[0])
}

#[test]
fn a_tunnel_that_stops_answering_keeps_its_sessions_while_another_takes_the_new_ones() {
    run(async {
        use tokio::io::AsyncReadExt;
        let home = Home::new();
        let (hop, db) = (ssh_server(TestServer::default()).await, echo_server().await);
        let path = path_to(hop).await;
        let ssh = tunnel(path.port, SshAuth::Password, "pw");
        let first = open_in(&ssh, &home.env(), ("127.0.0.1", db), &mut |_, _| {}).await.expect("tunnel");
        assert!(first.answers().await);
        let mut old = tokio::net::TcpStream::connect(first.local).await.unwrap();
        assert_eq!(echoed(&mut old).await, Some(b'x'));

        path.stopped.store(path.made.load(Ordering::SeqCst), Ordering::SeqCst);
        assert!(!first.answers().await);
        let second = open_in(&ssh, &home.env(), ("127.0.0.1", db), &mut |_, _| {}).await.expect("beside it");
        first.retire();
        let mut new = tokio::net::TcpStream::connect(second.local).await.unwrap();
        assert_eq!(echoed(&mut new).await, Some(b'x'));
        // The other session is waiting, not closed, and goes on once the hop
        // answers again.
        let mut byte = [0u8; 1];
        assert!(tokio::time::timeout(Duration::from_millis(500), old.read(&mut byte)).await.is_err());
        path.stopped.store(0, Ordering::SeqCst);
        assert_eq!(echoed(&mut old).await, Some(b'x'));
    });
}

/// Each session is lost with its own tunnel only. Against the local Postgres:
/// `JNANA_LIVE_TESTS=1`.
#[test]
fn a_session_is_lost_with_the_tunnel_it_goes_by_and_no_other() {
    if !std::env::var("JNANA_LIVE_TESTS").is_ok_and(|v| v == "1") {
        eprintln!("skipped: set JNANA_LIVE_TESTS=1 to run live database tests");
        return;
    }
    run(async {
        let path = path_to(ssh_server(TestServer::default()).await).await;
        let mut p = crate::ConnectionProfile::new(crate::Engine::Postgres);
        (p.host, p.port, p.database) = ("127.0.0.1".into(), 5432, "shop".into());
        (p.user, p.password) = ("postgres".into(), "jnana".into());
        p.ssh = Some(tunnel(path.port, SshAuth::Password, "pw"));
        let id = p.id;
        let connecting = crate::Connection::connect_staged(p, crate::ActivityLog::default(), |_, _| {});
        let conn = saying_once(id, connecting).await.ok().expect("connected");
        // Held as a tab holds it.
        let first = conn.acquire(crate::Borrower(1)).await.expect("held");
        let (_run, done) = first.start_script("BEGIN", 10, crate::RunRequest::default());
        let _ = done.await.expect("ran");
        assert!(first.snapshot().txn.is_some());

        // The first tunnel says nothing: a second one takes the new session.
        path.stopped.store(path.made.load(Ordering::SeqCst), Ordering::SeqCst);
        let second = conn.acquire(crate::Borrower(2)).await.expect("beside it");
        path.stopped.store(0, Ordering::SeqCst);
        let lost = async |session: &crate::UserSession| {
            let wait = async {
                while session.snapshot().link != crate::Link::Lost {
                    conn.lose_with_tunnel();
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            };
            tokio::time::timeout(Duration::from_secs(20), wait).await.expect("lost");
        };

        // Connection 0 showed the new server's key; 1 and 2 are the tunnels.
        path.cut(2);
        lost(&second).await;
        assert_eq!(first.snapshot().link, crate::Link::Connected);
        assert!(first.snapshot().txn.is_some(), "its change is still open");

        path.cut(1);
        lost(&first).await;
        assert!(matches!(first.snapshot().ended, Some(crate::SessionEnd::TunnelClosed)));
        conn.close().await;
    });
}

/// A password typed to be kept when the connection opened is what it
/// reconnects with after a real close. Against the local Postgres:
/// `JNANA_LIVE_TESTS=1`.
#[test]
fn a_kept_password_reconnects_without_asking() {
    if !std::env::var("JNANA_LIVE_TESTS").is_ok_and(|v| v == "1") {
        eprintln!("skipped: set JNANA_LIVE_TESTS=1 to run live database tests");
        return;
    }
    run(async {
        let server = TestServer::default();
        let sent = server.passwords.clone();
        let path = path_to(ssh_server(server).await).await;
        let mut p = crate::ConnectionProfile::new(crate::Engine::Postgres);
        (p.host, p.port, p.database) = ("127.0.0.1".into(), 5432, "shop".into());
        (p.user, p.password) = ("postgres".into(), "jnana".into());
        p.ssh = Some(tunnel(path.port, SshAuth::Password, ""));
        let id = p.id;
        let connecting = by_person(crate::Connection::connect_staged(p, crate::ActivityLog::default(), |_, _| {}));
        let answers = async {
            loop {
                answering(id, |question| match question {
                    SshQuestion::NewServer { .. } => SshAnswer::Once,
                    _ => SshAnswer::Keep(vec![SshSecret::new("pw")]),
                })
                .await;
            }
        };
        let conn = tokio::select! {
            conn = connecting => conn.ok().expect("connected"),
            _ = answers => unreachable!(),
        };
        let session = conn.acquire(crate::Borrower(1)).await.expect("held");
        // Connection 0 showed the new server's key.
        path.cut(1);
        let lost = async {
            while session.snapshot().link != crate::Link::Lost {
                conn.lose_with_tunnel();
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(20), lost).await.expect("lost");
        // Nobody to ask: a question would end it as waiting.
        conn.reconnect_lost().await.expect("reconnected");
        assert_eq!(session.snapshot().link, crate::Link::Connected);
        assert_eq!(sent.load(Ordering::SeqCst), 2);
        conn.close().await;
    });
}

/// Not answering ends with the first thing that comes through, not with the
/// next time the hop is asked.
#[test]
fn a_silent_tunnel_that_is_heard_from_is_not_called_silent_any_more() {
    run(async {
        let home = Home::new();
        let (hop, db) = (ssh_server(TestServer::default()).await, echo_server().await);
        let path = path_to(hop).await;
        let env = Env { ask_every: Some(Duration::from_secs(1)), ..home.env() };
        let tunnel = open_in(&tunnel(path.port, SshAuth::Password, "pw"), &env, ("127.0.0.1", db), &mut |_, _| {}).await.expect("tunnel");
        path.stopped.store(path.made.load(Ordering::SeqCst), Ordering::SeqCst);
        let silent = async {
            while !tunnel.is_silent() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(20), silent).await.expect("said not to answer");
        // The hop has just been asked: the next time is a second away.
        path.stopped.store(0, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(!tunnel.is_silent());
    });
}

/// A listener that answers each TNS CONNECT by `answer`, and the packets it
/// got, header and body.
async fn listener(redirect_to: Option<u16>) -> (u16, tokio::sync::mpsc::UnboundedReceiver<(Vec<u8>, Vec<u8>)>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    fn packet(kind: u8, body: &[u8]) -> Vec<u8> {
        let mut p = ((body.len() + 8) as u16).to_be_bytes().to_vec();
        p.extend([0, 0, kind, 0, 0, 0]);
        p.extend_from_slice(body);
        p
    }
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (seen, got) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let seen = seen.clone();
            tokio::spawn(async move {
                let mut header = vec![0u8; 8];
                // The tunnel's own look at the forward sends nothing.
                if socket.read_exact(&mut header).await.is_err() {
                    return;
                }
                let mut body = vec![0u8; u16::from_be_bytes([header[0], header[1]]) as usize - 8];
                socket.read_exact(&mut body).await.unwrap();
                let _ = seen.send((header, body));
                let Some(to) = redirect_to else { return };
                let data = format!("(ADDRESS=(PROTOCOL=TCP)(HOST=127.0.0.1)(PORT={to}))\0(DESCRIPTION=(CONNECT_DATA=(SERVICE_NAME=there)))");
                let _ = socket.write_all(&packet(5, &(data.len() as u16).to_be_bytes())).await;
                let mut body = vec![0, 0];
                body.extend(data.bytes());
                let _ = socket.write_all(&packet(6, &body)).await;
                let _ = socket.read(&mut [0u8; 64]).await;
            });
        }
    });
    (port, got)
}

/// What a connect to the Oracle listener at `port` through the hop says.
async fn oracle_through(hop: u16, port: u16) -> String {
    let mut p = crate::ConnectionProfile::new(crate::Engine::Oracle);
    (p.host, p.port, p.database) = ("127.0.0.1".into(), port, "here".into());
    (p.user, p.password) = ("ann".into(), "secret".into());
    p.ssh = Some(tunnel(hop, SshAuth::Password, "pw"));
    let id = p.id;
    let connected = saying_once(id, crate::Connection::connect_staged(p, crate::ActivityLog::default(), |_, _| {})).await;
    connected.err().expect("no server behind the fakes").message
}

#[test]
fn an_oracle_redirect_is_reached_by_the_last_hop() {
    run(async {
        let (there, mut got) = listener(None).await;
        let (first, _) = listener(Some(there)).await;
        oracle_through(ssh_server(TestServer::default()).await, first).await;
        let (header, _) = tokio::time::timeout(Duration::from_secs(5), got.recv()).await.expect("called").expect("a packet");
        assert_eq!(header[5] & 0x04, 0x04, "flagged as redirected");

        // A hop that forwards to the first listener only.
        let (there, mut got) = listener(None).await;
        let (first, _) = listener(Some(there)).await;
        let only = TestServer { permit: Some(first.into()), ..TestServer::default() };
        let said = oracle_through(ssh_server(only).await, first).await;
        assert!(said.contains("forbids forwarding") && said.contains(&format!("127.0.0.1:{there}")), "{said}");
        assert!(got.try_recv().is_err(), "not called");
    });
}

#[cfg(unix)]
mod agent {
    use russh::keys::agent::client::AgentClient;

    use super::*;

    #[derive(Clone)]
    struct Yes;
    impl russh::keys::agent::server::Agent for Yes {}

    /// An agent holding `keys`, on a socket in `home`.
    async fn agent_with(keys: &[PrivateKey]) -> PathBuf {
        // A socket's path must be short, which macOS's temp folder is not.
        let socket = PathBuf::from(format!("/tmp/jn-{}.sock", &uuid::Uuid::new_v4().simple().to_string()[..12]));
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let incoming = Box::pin(futures::stream::unfold(listener, |listener| async move {
            let accepted = listener.accept().await.map(|(stream, _)| stream);
            Some((accepted, listener))
        }));
        tokio::spawn(russh::keys::agent::server::serve(incoming, Yes));
        let mut client = AgentClient::connect_uds(&socket).await.unwrap();
        for key in keys {
            client.add_identity(key, &[]).await.unwrap();
        }
        socket
    }

    #[test]
    fn the_agents_keys_sign_in_and_too_many_are_said_to_be() {
        run(async {
            let home = Home::new();
            let mine = new_key(Algorithm::Ed25519);
            let mut keys: Vec<PrivateKey> = (0..5).map(|_| new_key(Algorithm::Ed25519)).collect();
            keys.push(mine.clone());
            let socket = agent_with(&keys).await;
            let env = Env { auth_sock: Some(socket.clone()), ..home.env() };
            let server = taking(mine.public_key().clone());

            let port = ssh_server(server.clone()).await;
            assert_eq!(refused(&tunnel(port, SshAuth::Agent, ""), &env).await, None);

            // A server that allows few tries ends the connection first, unless
            // the config says which key to offer.
            let config = || {
                let mut config = server_config(vec![new_key(Algorithm::Ed25519)]);
                config.max_auth_attempts = 2;
                config
            };
            let other = taking(new_key(Algorithm::Ed25519).public_key().clone());
            let strict = serve("127.0.0.1", config(), other).await;
            let said = refused(&tunnel(strict, SshAuth::Agent, ""), &env).await.expect("too many");
            assert_eq!(ssh_reason(&said), "Too many keys tried", "{said}");
            // Too many tries say nothing of the right key: tried again.
            let again = refused(&tunnel(strict, SshAuth::Agent, ""), &env).await.expect("too many");
            assert!(!again.contains("hasn’t sent it again"), "{again}");

            let strict = serve("127.0.0.1", config(), server).await;
            let text = mine.to_openssh(LineEnding::LF).unwrap();
            home.write("mine", &text);
            home.write("mine.pub", &mine.public_key().to_openssh().unwrap());
            home.write(".ssh/config", "Host 127.0.0.1\n  IdentityFile ~/mine\n");
            assert_eq!(refused(&tunnel(strict, SshAuth::Agent, ""), &env).await, None);
            let _ = std::fs::remove_file(socket);
        });
    }

    #[test]
    fn ssh_add_lifts_a_refusal_of_the_agents_keys() {
        run(async {
            let home = Home::new();
            let (wrong, right) = (new_key(Algorithm::Ed25519), new_key(Algorithm::Ed25519));
            let socket = agent_with(std::slice::from_ref(&wrong)).await;
            let env = Env { auth_sock: Some(socket.clone()), ..home.env() };
            let server = taking(right.public_key().clone());
            let asked = server.keys.clone();
            let ssh = tunnel(ssh_server(server).await, SshAuth::Agent, "");

            let first = refused(&ssh, &env).await.expect("refused");
            assert!(first.contains("refused every key"), "{first}");
            let again = refused(&ssh, &env).await.expect("refused");
            assert!(again.contains("hasn’t sent it again"), "{again}");
            assert_eq!(asked.load(Ordering::SeqCst), 1);

            AgentClient::connect_uds(&socket).await.unwrap().add_identity(&right, &[]).await.unwrap();
            assert_eq!(refused(&ssh, &env).await, None);
            let _ = std::fs::remove_file(socket);
        });
    }

    #[test]
    fn sshs_own_files_follow_the_agents_keys_unless_identities_only() {
        run(async {
            let home = Home::new();
            home.write(".ssh/id_ed25519", KEY);
            let socket = agent_with(&[new_key(Algorithm::Ed25519)]).await;
            let env = Env { auth_sock: Some(socket.clone()), ..home.env() };
            let port = ssh_server(taking(public(KEY, None))).await;
            assert_eq!(refused(&tunnel(port, SshAuth::Agent, ""), &env).await, None);

            // With `IdentitiesOnly` and a file named, the agent's other key
            // and ssh's own files stay where they are; and no agent at all
            // where the config says none.
            home.write("other", &new_key(Algorithm::Ed25519).to_openssh(LineEnding::LF).unwrap());
            home.write(".ssh/config", "Host 127.0.0.1\n  IdentitiesOnly true\n  IdentityAgent none\n  IdentityFile ~/other\n");
            let said = refused(&tunnel(port, SshAuth::Agent, ""), &env).await.expect("not offered");
            assert!(said.contains("refused every key file"), "{said}");
            let _ = std::fs::remove_file(socket);
        });
    }

    #[test]
    fn without_an_agent_the_keys_ssh_tries_by_itself_are_tried() {
        run(async {
            let home = Home::new();
            home.write(".ssh/id_ed25519", KEY);
            let port = ssh_server(taking(public(KEY, None))).await;
            assert_eq!(refused(&tunnel(port, SshAuth::Agent, ""), &home.env()).await, None);
        });
    }
}
