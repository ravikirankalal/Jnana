//! Whether a connection's server answers at all (phase 11f, "Not
//! answering"): a plain TCP connect to the saved host and port, or to the
//! first SSH host of a tunnelled profile. Never a sign-in. The app runs it
//! at launch, on Scan again and on Check again, never on a timer.

use std::time::{Duration, SystemTime};

use tokio::net::TcpStream;

use crate::{ConnectionProfile, Engine, OracleConnectBy};

/// The limit of each check in [`check_all`].
pub const TIMEOUT: Duration = Duration::from_secs(2);

/// How many servers are contacted at once, checks, sign-ins and the scan's
/// port probes together.
pub(crate) static CONTACTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(8);

/// What a check found.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Reach {
    /// Not known yet, or being checked.
    #[default]
    Checking,
    /// Something accepts connections on the port.
    Answering,
    /// Nothing did: when it was tried, and why in plain words
    /// ("Connection refused", "No answer within 2 s").
    NotAnswering { at: SystemTime, detail: String },
}

impl Reach {
    pub fn is_not_answering(&self) -> bool {
        matches!(self, Reach::NotAnswering { .. })
    }
}

impl ConnectionProfile {
    /// Where a reachability check connects: the first SSH hop when the
    /// profile is tunnelled (the database is only reachable through it),
    /// else the database's host and port (a TNS alias resolved). `None`
    /// when there is no host to try.
    pub fn reach_target(&self) -> Option<(String, u16)> {
        // Where the tunnel itself would go: the SSH config's name, port and
        // jumps.
        if let Some(ssh) = &self.ssh {
            return crate::ssh::way_in(ssh).map(|w| (w.host, w.port));
        }
        if self.engine == Engine::Oracle
            && let OracleConnectBy::Tns(alias) = &self.engine_settings.oracle.connect_by
        {
            let a = crate::tns::find(alias, None)?;
            return Some((a.host, a.port));
        }
        let host = self.host.trim().trim_start_matches('[').trim_end_matches(']');
        (!host.is_empty() && !crate::connect::is_socket_path(host)).then(|| (host.to_string(), self.port))
    }
}

/// A plain TCP connect to `host:port` within `timeout`, closed at once.
pub async fn check(host: &str, port: u16, timeout: Duration) -> Reach {
    let addr = crate::connect::host_port(host, port);
    let detail = match tokio::time::timeout(timeout, TcpStream::connect(&addr)).await {
        Ok(Ok(_)) => return Reach::Answering,
        Ok(Err(e)) => io_detail(host, &e),
        Err(_) => format!("No answer within {}", seconds(timeout)),
    };
    Reach::NotAnswering { at: SystemTime::now(), detail }
}

/// [`check`] for every profile at once, [`TIMEOUT`] each; a profile with
/// no host to try is reported as not answering. `None`: nothing can be said,
/// the server is reached through a `ProxyCommand` and not directly.
pub async fn check_all(profiles: &[ConnectionProfile]) -> Vec<(uuid::Uuid, Option<Reach>)> {
    let checks = profiles.iter().map(|p| {
        let id = p.id;
        let target = p.reach_target();
        let way = p.ssh.as_ref().and_then(crate::ssh::way_in);
        let proxied = way.as_ref().is_some_and(|w| w.proxied);
        let otherwise = way.and_then(|w| w.otherwise);
        let socket = (p.ssh.is_none() && crate::connect::is_socket_path(&p.host)).then(|| crate::connect::socket_words(p.port));
        async move {
            let reach = match target {
                Some((host, port)) => {
                    let _turn = CONTACTS.acquire().await;
                    let mut reach = check(&host, port, TIMEOUT).await;
                    // As the tunnel goes: the config's jump when the host
                    // itself doesn't answer.
                    if reach.is_not_answering()
                        && let Some((jump, at)) = otherwise
                    {
                        reach = check(&jump, at, TIMEOUT).await;
                    }
                    reach
                }
                None => Reach::NotAnswering { at: SystemTime::now(), detail: socket.unwrap_or_else(|| "No host to try".into()) },
            };
            (id, Some(reach).filter(|r| !(proxied && r.is_not_answering())))
        }
    });
    futures::future::join_all(checks).await
}

/// The check nobody asked for (at launch, after a scan or an import): only
/// servers [`super::may_knock`] allows are contacted. A port of this computer
/// nobody listens on is not answering, with no contact; the others get `None`
/// and their rows say nothing. A socket's row says why it is not dialled.
pub async fn check_by_itself(profiles: &[ConnectionProfile]) -> Vec<(uuid::Uuid, Option<Reach>)> {
    let local = |p: &ConnectionProfile| super::ends_here(p).then(|| p.reach_target()).flatten().map(|(_, port)| port);
    let ports: Vec<u16> = profiles.iter().filter_map(local).collect();
    let listening = if ports.is_empty() {
        super::Listening::default()
    } else {
        let home = dirs::home_dir().unwrap_or_default();
        tokio::task::spawn_blocking(move || super::listening_now(&home, &ports)).await.unwrap_or_default()
    };
    let socket = |p: &ConnectionProfile| p.ssh.is_none() && crate::connect::is_socket_path(&p.host);
    let allowed: Vec<ConnectionProfile> =
        profiles.iter().filter(|p| socket(p) || super::may_knock(p, &listening)).cloned().collect();
    let mut checked: std::collections::HashMap<uuid::Uuid, Reach> =
        check_all(&allowed).await.into_iter().filter_map(|(id, reach)| Some((id, reach?))).collect();
    for p in profiles {
        if local(p).is_some_and(|port| listening.of(port) == super::Listener::Nobody) {
            checked.insert(p.id, Reach::NotAnswering { at: SystemTime::now(), detail: "Connection refused".into() });
        }
    }
    profiles.iter().map(|p| (p.id, checked.remove(&p.id))).collect()
}

/// The error in plain words, without the OS error number.
fn io_detail(host: &str, e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::ConnectionRefused => "Connection refused".into(),
        std::io::ErrorKind::TimedOut => "No answer".into(),
        _ => {
            let msg = crate::connect::plain_os_error(&e.to_string());
            let lower = msg.to_ascii_lowercase();
            if lower.contains("lookup") || lower.contains("resolve") || lower.contains("name or service") || lower.contains("nodename") {
                format!("There is no host named {host}")
            } else {
                msg
            }
        }
    }
}

fn seconds(d: Duration) -> String {
    let ms = d.as_millis();
    if ms % 1000 == 0 { format!("{} s", ms / 1000) } else { format!("{:.1} s", d.as_secs_f64()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SshHop, SshTunnel};

    #[test]
    fn targets_the_ssh_host_when_tunnelled() {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.host = "db.internal".into();
        p.port = 5433;
        assert_eq!(p.reach_target(), Some(("db.internal".into(), 5433)));
        let mut t = SshTunnel::new("bastion", "ops");
        t.port = 2222;
        p.ssh = Some(t.clone());
        assert_eq!(p.reach_target(), Some(("bastion".into(), 2222)));
        t.jumps.push(SshHop { host: "jump".into(), port: 22, port_given: None, user: "u".into(), auth: Default::default(), secret: String::new() });
        p.ssh = Some(t);
        assert_eq!(p.reach_target(), Some(("jump".into(), 22)), "the first hop is what is reached");
        let mut empty = ConnectionProfile::new(Engine::MySql);
        empty.host = " ".into();
        assert_eq!(empty.reach_target(), None);
    }

    #[test]
    fn checks_a_closed_and_an_open_port() {
        crate::runtime().block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let open = listener.local_addr().unwrap().port();
            assert_eq!(check("127.0.0.1", open, TIMEOUT).await, Reach::Answering);
            drop(listener);
            match check("127.0.0.1", open, TIMEOUT).await {
                Reach::NotAnswering { detail, .. } => assert_eq!(detail, "Connection refused"),
                other => panic!("{other:?}"),
            }
            let mut a = ConnectionProfile::new(Engine::Postgres);
            a.host = "127.0.0.1".into();
            a.port = open;
            let mut b = a.clone();
            b.id = uuid::Uuid::new_v4();
            b.host.clear();
            let all = check_all(&[a.clone(), b.clone()]).await;
            assert_eq!(all.len(), 2);
            assert_eq!(all[0].0, a.id);
            assert!(all.iter().all(|(_, r)| r.as_ref().is_some_and(Reach::is_not_answering)));
        });
    }

    #[test]
    fn os_error_numbers_are_dropped() {
        use crate::connect::plain_os_error;
        assert_eq!(plain_os_error("Connection refused (os error 111)"), "Connection refused");
        assert_eq!(plain_os_error("io: Connection reset by peer (os error 104); retry"), "io: Connection reset by peer; retry");
        assert_eq!(plain_os_error("keep (os error x) as is"), "keep (os error x) as is");
        assert_eq!(seconds(Duration::from_secs(2)), "2 s");
    }
}
