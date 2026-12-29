//! Who listens on a port of this computer: a database server (or a
//! container's proxy), something that forwards elsewhere, or unknown.
//!
//! Not here: what Jnana does with the answer (`by_itself`).

use std::collections::HashMap;
use std::path::Path;

/// What is known of the listener of one port.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listener {
    /// A database server of this computer, or a container engine's proxy.
    Server,
    /// The port leads elsewhere: an SSH forward (running or configured),
    /// `kubectl port-forward`, a cloud proxy.
    Forward,
    /// Nothing listens, or whose it is can't be seen.
    Unknown,
}

/// The listeners seen, by port.
#[derive(Debug, Default, Clone)]
pub struct Listening(HashMap<u16, Listener>);

impl Listening {
    pub fn of(&self, port: u16) -> Listener {
        self.0.get(&port).copied().unwrap_or(Listener::Unknown)
    }

    /// Notes `what` for `port`; a forward is never taken back.
    fn note(&mut self, port: u16, what: Listener) {
        if what == Listener::Unknown {
            return;
        }
        let at = self.0.entry(port).or_insert(what);
        if what == Listener::Forward {
            *at = what;
        }
    }
}

/// What a process of this name does with a port it listens on.
fn of_process(name: &str) -> Listener {
    const SERVERS: [&str; 10] =
        ["postgres", "postmaster", "mysqld", "mariadbd", "tnslsnr", "com.docker.backend", "vpnkit", "docker-proxy", "gvproxy", "rootlessport"];
    const FORWARDS: [&str; 14] = [
        "ssh", "autossh", "kubectl", "socat", "cloud-sql-proxy", "cloud_sql_proxy", "tsh", "session-manager-plugin",
        "session-manager", "cloudflared", "boundary", "teleport", "nc", "ncat",
    ];
    if SERVERS.contains(&name) {
        Listener::Server
    } else if FORWARDS.contains(&name) {
        Listener::Forward
    } else {
        Listener::Unknown
    }
}

/// The listeners now. Blocking.
pub(crate) fn now(home: &Path) -> Listening {
    let mut all = Listening::default();
    running(&mut all);
    for port in super::readers::local::forwarded_ports(home) {
        all.note(port, Listener::Forward);
    }
    all
}

/// From `/proc`: the socket's user says it for a server run by its own
/// account; this user's processes are named by the files they hold open.
#[cfg(target_os = "linux")]
fn running(all: &mut Listening) {
    let mut sockets: Vec<(u16, u32, String)> = Vec::new();
    for table in ["/proc/net/tcp", "/proc/net/tcp6"] {
        let Ok(text) = std::fs::read_to_string(table) else { continue };
        for line in text.lines().skip(1) {
            let f: Vec<&str> = line.split_whitespace().collect();
            // 0A: listening.
            let (Some(local), Some(&"0A"), Some(uid), Some(inode)) = (f.get(1), f.get(3), f.get(7), f.get(9)) else { continue };
            let Some(port) = local.rsplit(':').next().and_then(|p| u16::from_str_radix(p, 16).ok()) else { continue };
            sockets.push((port, uid.parse().unwrap_or(0), format!("socket:[{inode}]")));
        }
    }
    let users = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let database_user = |uid: u32| {
        users.lines().any(|l| {
            let f: Vec<&str> = l.split(':').collect();
            f.get(2).and_then(|n| n.parse::<u32>().ok()) == Some(uid) && matches!(f.first(), Some(&("postgres" | "mysql" | "mariadb" | "oracle")))
        })
    };
    for (port, uid, _) in &sockets {
        if database_user(*uid) {
            all.note(*port, Listener::Server);
        }
    }
    let Ok(processes) = std::fs::read_dir("/proc") else { return };
    for process in processes.flatten() {
        let dir = process.path();
        if !process.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(open) = std::fs::read_dir(dir.join("fd")) else { continue };
        let held: Vec<u16> = open
            .flatten()
            .filter_map(|fd| std::fs::read_link(fd.path()).ok())
            .filter_map(|to| sockets.iter().find(|(_, _, s)| to.as_os_str() == s.as_str()).map(|(port, ..)| *port))
            .collect();
        if held.is_empty() {
            continue;
        }
        let name = std::fs::read_to_string(dir.join("comm")).unwrap_or_default();
        for port in held {
            all.note(port, of_process(name.trim()));
        }
    }
}

/// From `lsof`, which lists this user's processes; a server another account
/// runs stays unknown.
#[cfg(target_os = "macos")]
fn running(all: &mut Listening) {
    use std::io::Read as _;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    let child = Command::new("/usr/sbin/lsof")
        .args(["+c", "0", "-nP", "-iTCP", "-sTCP:LISTEN", "-Fcn"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else { return };
    let Some(mut out) = child.stdout.take() else { return };
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = out.read_to_string(&mut text);
        text
    });
    let until = Instant::now() + Duration::from_secs(3);
    while matches!(child.try_wait(), Ok(None)) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    let _ = child.wait();
    let mut name = String::new();
    for line in reader.join().unwrap_or_default().lines() {
        if let Some(command) = line.strip_prefix('c') {
            name = command.to_string();
        } else if let Some(address) = line.strip_prefix('n')
            && let Some(port) = address.rsplit(':').next().and_then(|p| p.parse().ok())
        {
            all.note(port, of_process(&name));
        }
    }
}

/// Elsewhere nothing is known: only containers and configured forwards.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn running(_: &mut Listening) {
    let _ = of_process;
}
