//! Who listens on a port of this computer: nobody, a database server or a
//! container, something that forwards elsewhere, a process this user can't
//! see, or one Jnana doesn't know.
//!
//! Not here: what Jnana does with the answer (`by_itself`).

use std::collections::HashMap;
use std::path::Path;

/// What is known of the listener of one port.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listener {
    /// Nothing listens: known from the system's table, with no contact.
    Nobody,
    /// Something listens and its process is not this user's to see (a server
    /// run by another account: an installer's PostgreSQL, a system MySQL).
    Hidden,
    /// A database server of this computer.
    Server,
    /// The port leads elsewhere: an SSH forward (running or configured),
    /// `kubectl port-forward`, a cloud proxy.
    Forward,
    /// Docker or Podman lists it as published by a container of a database
    /// image: of this computer, also when `ssh` carries it (Colima, Lima).
    Database,
    /// Published by a container of another image (a proxy, say), or held by
    /// a container engine's proxy while the engine names no container for it:
    /// something of this computer, not known to be a database.
    Container,
    /// A process that is seen and is none of these, or the system's table
    /// couldn't be read.
    Unknown,
}

/// What a port published by a container of `image` is: a database's
/// ([`Listener::Database`]) when the container holds the database itself, not
/// a proxy, a tunnel or a tool in front of one ([`Listener::Container`]).
pub fn of_image(image: &str) -> Listener {
    let name = image.rsplit('/').next().unwrap_or(image);
    let name = name.split([':', '@']).next().unwrap_or(name).to_ascii_lowercase();
    const NOT: [&str; 14] = [
        "proxy", "bouncer", "exporter", "admin", "client", "backup", "router", "pool", "tunnel", "forward", "relay", "socat", "ssh",
        "gateway",
    ];
    const DATABASES: [&str; 8] = ["postgres", "postgis", "pgvector", "timescale", "mysql", "mariadb", "percona", "oracle"];
    // Oracle's own image is `…/database/free`.
    let database = !NOT.iter().any(|n| name.contains(n)) && (name == "free" || DATABASES.iter().any(|d| name.contains(d)));
    if database { Listener::Database } else { Listener::Container }
}

/// The listeners seen, by port.
#[derive(Debug, Default, Clone)]
pub struct Listening {
    ports: HashMap<u16, Listener>,
    /// The system's table of listening ports was read: a port not in it has
    /// no listener.
    listed: bool,
}

impl Listening {
    pub fn of(&self, port: u16) -> Listener {
        let none = if self.listed { Listener::Nobody } else { Listener::Unknown };
        self.ports.get(&port).copied().unwrap_or(none)
    }

    /// `self` as read from a whole table: every other port has no listener.
    pub fn listed(mut self) -> Self {
        self.listed = true;
        self
    }

    /// `self` with `what` noted for `port` too. Of several, the more telling
    /// stays: a process seen over one that isn't, a forward over a server,
    /// what a container engine publishes over what carries it.
    pub fn noting(mut self, port: u16, what: Listener) -> Self {
        self.note(port, what);
        self
    }

    fn note(&mut self, port: u16, what: Listener) {
        let rank = |l: Listener| match l {
            Listener::Nobody => 0,
            Listener::Hidden => 1,
            Listener::Unknown => 2,
            Listener::Server => 3,
            Listener::Forward => 4,
            Listener::Container => 5,
            Listener::Database => 6,
        };
        if self.ports.get(&port).is_none_or(|was| rank(what) > rank(*was)) {
            self.ports.insert(port, what);
        }
    }
}

/// What a process of this name does with a port it listens on.
pub fn of_process(name: &str) -> Listener {
    const SERVERS: [&str; 6] = ["postgres", "postmaster", "mysqld", "mariadbd", "tnslsnr", "oracle"];
    // They carry whatever a container publishes, a tunnel's port too: what is
    // behind one is only what the engine's list says (`published`).
    const ENGINES: [&str; 5] = ["com.docker.backend", "vpnkit", "docker-proxy", "gvproxy", "rootlessport"];
    const FORWARDS: [&str; 6] = ["ssh", "autossh", "tsh", "nc", "ncat", "socat"];
    // Matched by how the name starts: `cloud-sql-proxy.darwin.arm64`, and
    // names the system cuts short.
    const STARTS: [&str; 8] =
        ["cloud-sql-proxy", "cloud_sql_proxy", "alloydb-auth-", "session-manager", "kubectl", "cloudflared", "boundary", "teleport"];
    let name = name.to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    if SERVERS.contains(&name) {
        Listener::Server
    } else if ENGINES.contains(&name) {
        Listener::Container
    } else if FORWARDS.contains(&name) || STARTS.iter().any(|s| name.starts_with(s)) {
        Listener::Forward
    } else {
        Listener::Unknown
    }
}

/// The listeners now. Docker and Podman are asked only when something listens
/// on one of `ports`, those the caller means to judge. Blocking.
pub(crate) fn now(home: &Path, ports: &[u16]) -> Listening {
    let mut all = Listening::default();
    running(&mut all);
    for port in super::readers::local::forwarded_ports(home) {
        // Only where something listens: with nobody there, there is nothing
        // to reach, and that is said.
        if all.of(port) != Listener::Nobody {
            all.note(port, Listener::Forward);
        }
    }
    if ports.iter().any(|&p| all.of(p) != Listener::Nobody) {
        published(home, &mut all);
    }
    all
}

/// The longest [`published`] asks the clients.
const CLIENTS_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

/// The ports this computer's Docker and Podman publish (a client pointed at
/// another computer lists none).
fn published(home: &Path, all: &mut Listening) {
    use super::readers::docker::{State, client_dirs, list};
    let dirs = client_dirs(home);
    let until = std::time::Instant::now() + CLIENTS_LIMIT;
    for program in ["docker", "podman"] {
        if let State::Running(containers) = list(program, home, &dirs, until) {
            for c in containers {
                // Published on a network address only: what answers on
                // localhost at that port is something else.
                if super::is_local(&c.found.host) {
                    all.note(c.found.port, of_image(&c.image));
                }
            }
        }
    }
}

/// From `/proc`: every listening socket is in the table; the socket's user
/// says it for a server run by its own account, and this user's processes are
/// named by the files they hold open. What is left has a process not to be
/// seen.
#[cfg(target_os = "linux")]
fn running(all: &mut Listening) {
    let mut sockets: Vec<(u16, u32, String)> = Vec::new();
    for table in ["/proc/net/tcp", "/proc/net/tcp6"] {
        let Ok(text) = std::fs::read_to_string(table) else { continue };
        all.listed = true;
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
    let mut seen = std::collections::HashSet::new();
    for process in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let dir = process.path();
        if !process.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(open) = std::fs::read_dir(dir.join("fd")) else { continue };
        let held: Vec<(u16, usize)> = open
            .flatten()
            .filter_map(|fd| std::fs::read_link(fd.path()).ok())
            .filter_map(|to| sockets.iter().enumerate().find(|(_, (_, _, s))| to.as_os_str() == s.as_str()).map(|(i, (port, ..))| (*port, i)))
            .collect();
        if held.is_empty() {
            continue;
        }
        let name = std::fs::read_to_string(dir.join("comm")).unwrap_or_default();
        for (port, socket) in held {
            seen.insert(socket);
            all.note(port, of_process(name.trim()));
        }
    }
    for (i, (port, uid, _)) in sockets.iter().enumerate() {
        if database_user(*uid) {
            all.note(*port, Listener::Server);
        } else if !seen.contains(&i) {
            all.note(*port, Listener::Hidden);
        }
    }
}

/// What a command of the system prints; `None` when it can't be run or takes
/// more than three seconds.
#[cfg(any(target_os = "macos", windows))]
fn said(program: &str, args: &[&str]) -> Option<String> {
    use std::io::Read as _;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    let mut command = Command::new(program);
    command.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        // CREATE_NO_WINDOW: no console flashes up from the app.
        command.creation_flags(0x0800_0000);
    }
    let mut child = command.spawn().ok()?;
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = out.read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    });
    let until = Instant::now() + Duration::from_secs(3);
    while matches!(child.try_wait(), Ok(None)) {
        if Instant::now() >= until {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    reader.join().ok()
}

/// `netstat` has every listening port, `lsof` this user's processes: a port
/// of the first alone has a process not to be seen.
#[cfg(target_os = "macos")]
fn running(all: &mut Listening) {
    let Some(table) = said("/usr/sbin/netstat", &["-an", "-p", "tcp"]) else { return };
    all.listed = true;
    let listening: Vec<u16> = table
        .lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            (f.last() == Some(&"LISTEN")).then(|| f.get(3)?.rsplit('.').next()?.parse().ok()).flatten()
        })
        .collect();
    let seen = said("/usr/sbin/lsof", &["+c", "0", "-nP", "-iTCP", "-sTCP:LISTEN", "-Fcn"]);
    let mut name = String::new();
    for line in seen.as_deref().unwrap_or_default().lines() {
        if let Some(command) = line.strip_prefix('c') {
            name = command.to_string();
        } else if let Some(address) = line.strip_prefix('n')
            && let Some(port) = address.rsplit(':').next().and_then(|p| p.parse().ok())
        {
            all.note(port, of_process(&name));
        }
    }
    // Without `lsof` a proxy of this user's would look unseen too.
    let other = if seen.is_some() { Listener::Hidden } else { Listener::Unknown };
    for port in listening {
        if !all.ports.contains_key(&port) {
            all.note(port, other);
        }
    }
}

/// `netstat -ano` has every listening port with its process's number (a
/// listener is known by its empty far end, whatever the system's language),
/// `tasklist` the names.
#[cfg(windows)]
fn running(all: &mut Listening) {
    let Some(table) = said("netstat", &["-ano"]) else { return };
    all.listed = true;
    let tasks = said("tasklist", &["/FO", "CSV", "/NH"]).unwrap_or_default();
    let names: HashMap<&str, &str> = tasks
        .lines()
        .filter_map(|line| {
            let mut f = line.split("\",\"");
            Some((f.next()?.trim_start_matches('"'), f.next()?)).map(|(name, pid)| (pid, name))
        })
        .collect();
    for line in table.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        let (Some(&"TCP"), Some(local), Some(&("0.0.0.0:0" | "[::]:0")), Some(pid)) = (f.first(), f.get(1), f.get(2), f.last()) else {
            continue;
        };
        let Some(port) = local.rsplit(':').next().and_then(|p| p.parse().ok()) else { continue };
        all.note(port, names.get(pid).map_or(Listener::Hidden, |name| of_process(name)));
    }
}

/// Elsewhere the table isn't read: only containers and configured forwards.
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn running(_: &mut Listening) {
    let _ = of_process;
}
