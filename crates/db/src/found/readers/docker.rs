//! The Docker and Podman clients: found without a shell or a login script,
//! asked only about an engine on this computer, and what each answered.
//!
//! Not here: turning containers into connections (`local`, `files`), which
//! databases an image holds (`crate::discover`).

use std::collections::HashMap;
use std::io::Read as _;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use crate::discover::{Found, container_entries};

/// The longest one command of a client may take.
const COMMAND_LIMIT: Duration = Duration::from_secs(3);

/// A database one running container publishes on this computer.
#[derive(Debug, Clone)]
pub(crate) struct Container {
    pub found: Found,
    /// The container's environment, one `KEY=value` per line.
    pub env: String,
    pub image: String,
    /// The compose service and project folder it was started from.
    pub service: Option<String>,
    pub dir: Option<PathBuf>,
}

/// What a client answered.
#[derive(Debug, Clone)]
pub(crate) enum State {
    NotInstalled,
    NotRunning,
    NoPermission,
    /// It didn't answer in time.
    Silent,
    /// It points to another computer (`scheme://host`), so it was not asked.
    Elsewhere(String),
    Failed,
    Running(Vec<Container>),
}

/// Where the clients are looked for: `PATH` first, then where Docker Desktop,
/// OrbStack, Rancher Desktop, Homebrew and Podman put them (an app started
/// from Finder or the Dock has none of these in its `PATH`; Colima uses
/// Homebrew's `docker`).
pub(crate) fn client_dirs(home: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).filter(|d| d.is_absolute()).collect()).unwrap_or_default();
    let in_home = [".docker/bin", ".orbstack/bin", ".rd/bin"].map(|d| home.join(d));
    let system: &[&str] = if cfg!(target_os = "macos") {
        &[
            "/usr/local/bin",
            "/opt/homebrew/bin",
            "/Applications/Docker.app/Contents/Resources/bin",
            "/Applications/OrbStack.app/Contents/MacOS/xbin",
            "/Applications/Rancher Desktop.app/Contents/Resources/resources/darwin/bin",
            "/opt/podman/bin",
            "/opt/local/bin",
        ]
    } else if cfg!(windows) {
        &["C:\\Program Files\\Docker\\Docker\\resources\\bin", "C:\\Program Files\\RedHat\\Podman"]
    } else {
        &["/usr/bin", "/usr/local/bin", "/snap/bin", "/home/linuxbrew/.linuxbrew/bin"]
    };
    out.extend(system.iter().map(PathBuf::from));
    out.extend(in_home);
    out.dedup();
    out
}

/// The first `program` in `dirs` that is safe to run.
fn client(program: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    let name = if cfg!(windows) { format!("{program}.exe") } else { program.to_string() };
    dirs.iter().map(|d| d.join(&name)).find(|p| safe(p))
}

/// Whether `path` is a program that only this user or the system can
/// replace: neither it, its folder nor what it links to is writable by
/// others, and no folder above lets anyone rename what is in it.
#[cfg(unix)]
fn safe(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: both only read this process's ids.
    let (uid, gid) = unsafe { (libc::getuid(), libc::getegid()) };
    let trusted = |p: &Path| {
        std::fs::metadata(p).is_ok_and(|m| {
            // macOS's `admin` group (80) writes /usr/local and Homebrew.
            let group_ok = m.mode() & 0o020 == 0 || m.gid() == 0 || m.gid() == 80 || m.gid() == gid;
            (m.uid() == 0 || m.uid() == uid) && m.mode() & 0o002 == 0 && group_ok
        })
    };
    let Ok(target) = std::fs::canonicalize(path) else { return false };
    let runs = std::fs::metadata(&target).is_ok_and(|m| m.is_file() && m.mode() & 0o111 != 0);
    let open_above = |p: &Path| p.ancestors().skip(2).any(|a| std::fs::metadata(a).is_ok_and(|m| m.mode() & 0o002 != 0 && m.mode() & 0o1000 == 0));
    runs && [path, target.as_path()].iter().all(|p| trusted(p) && p.parent().is_some_and(trusted) && !open_above(p))
}

#[cfg(not(unix))]
fn safe(path: &Path) -> bool {
    path.is_file()
}

struct Output {
    ok: bool,
    out: String,
    err: String,
}

/// Runs the client, killed at [`COMMAND_LIMIT`] or `until`; `None` when it
/// did not answer in time. Both pipes are drained while it runs.
fn run(client: &Path, args: &[&str], until: Instant) -> Option<Output> {
    let until = until.min(Instant::now() + COMMAND_LIMIT);
    let mut command = Command::new(client);
    command.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = match command.spawn() {
        // A file just written can still be "busy" for a moment.
        Err(e) if e.raw_os_error() == Some(26) => {
            std::thread::sleep(Duration::from_millis(50));
            command.spawn()
        }
        spawned => spawned,
    }
    .ok()?;
    let drain = |pipe: Option<Box<dyn std::io::Read + Send>>| {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut text = Vec::new();
            if let Some(pipe) = pipe {
                let _ = pipe.take(super::util::MAX_FILE).read_to_end(&mut text);
            }
            let _ = tx.send(String::from_utf8_lossy(&text).into_owned());
        });
        rx
    };
    let out = drain(child.stdout.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>));
    let err = drain(child.stderr.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>));
    let ok = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let wait = Duration::from_millis(500);
    Some(Output { ok, out: out.recv_timeout(wait).unwrap_or_default(), err: err.recv_timeout(wait).unwrap_or_default() })
}

/// How long one answer serves: a search and the checks it leads to ask once.
const ANSWER_SERVES: Duration = Duration::from_secs(20);

/// A client and the home it was asked for, and its last answer.
type Answers = HashMap<(PathBuf, PathBuf), Arc<parking_lot::Mutex<Option<(Instant, State)>>>>;

static ANSWERS: std::sync::LazyLock<parking_lot::Mutex<Answers>> = std::sync::LazyLock::new(Default::default);

/// The running containers of `program` ("docker" or "podman") that publish a
/// database, asked until `until`. Who asks while another does waits for that
/// answer; a program that isn't installed is not run.
pub(crate) fn list(program: &str, home: &Path, dirs: &[PathBuf], until: Instant) -> State {
    let Some(client) = client(program, dirs) else { return State::NotInstalled };
    let slot = ANSWERS.lock().entry((client.clone(), home.to_path_buf())).or_default().clone();
    let mut answer = slot.lock();
    if let Some((at, state)) = &*answer
        && at.elapsed() < ANSWER_SERVES
    {
        return state.clone();
    }
    let state = ask(program, &client, home, until);
    *answer = Some((Instant::now(), state.clone()));
    state
}

fn ask(program: &str, client: &Path, home: &Path, until: Instant) -> State {
    let client = client.to_path_buf();
    let elsewhere = if program == "podman" { podman_elsewhere(&client, until) } else { docker_elsewhere(&client, home, until) };
    if let Some(state) = elsewhere {
        return state;
    }
    let Some(ps) = run(&client, &["ps", "--format", "{{.Names}}\t{{.Image}}\t{{.Ports}}"], until) else { return State::Silent };
    if !ps.ok {
        return refusal(&ps.err);
    }
    let mut out = Vec::new();
    for line in ps.out.lines() {
        let mut cols = line.split('\t');
        let (Some(name), Some(image), Some(ports)) = (cols.next(), cols.next(), cols.next()) else { continue };
        if container_entries(name, image, ports, "").is_empty() {
            continue;
        }
        let format = "{{index .Config.Labels \"com.docker.compose.service\"}}{{println}}\
                      {{index .Config.Labels \"com.docker.compose.project.working_dir\"}}{{println}}\
                      {{range .Config.Env}}{{println .}}{{end}}";
        let detail = run(&client, &["inspect", "--format", format, name], until).filter(|o| o.ok).map(|o| o.out).unwrap_or_default();
        let mut lines = detail.lines();
        let mut label = || lines.next().map(str::trim).filter(|v| !v.is_empty() && *v != "<no value>").map(str::to_string);
        let (service, dir) = (label(), label().map(PathBuf::from));
        let env: String = lines.map(|l| format!("{l}\n")).collect();
        for found in container_entries(name, image, ports, &env) {
            out.push(Container { found, env: env.clone(), image: image.to_string(), service: service.clone(), dir: dir.clone() });
        }
    }
    State::Running(out)
}

fn refusal(err: &str) -> State {
    let err = err.to_ascii_lowercase();
    let not_running = ["cannot connect", "daemon running", "daemon is running", "connection refused", "no such file", "failed to connect", "unable to connect", "error during connect"];
    if err.contains("permission denied") {
        State::NoPermission
    } else if not_running.iter().any(|m| err.contains(m)) {
        State::NotRunning
    } else {
        State::Failed
    }
}

/// Where the client would connect, by its own rules (`DOCKER_HOST`, the
/// current context); `Some` when it should not be asked. Asking for the
/// context connects to nothing.
fn docker_elsewhere(client: &Path, home: &Path, until: Instant) -> Option<State> {
    let Some(o) = run(client, &["context", "inspect", "--format", "{{.Endpoints.docker.Host}}"], until) else { return Some(State::Silent) };
    if o.ok {
        let endpoint = o.out.trim();
        return (!on_this_computer(endpoint)).then(|| State::Elsewhere(shown(endpoint)));
    }
    // A client without contexts: only its plain local socket will do.
    let chosen = std::env::var_os("DOCKER_HOST").is_some()
        || std::env::var_os("DOCKER_CONTEXT").is_some()
        || super::util::read_text(&home.join(".docker/config.json")).is_ok_and(|c| c.is_some_and(|c| c.contains("\"currentContext\"")));
    chosen.then_some(State::Failed)
}

/// Podman's own choice: `CONTAINER_HOST`, else (where it runs in a machine,
/// not on Linux) its default connection.
fn podman_elsewhere(client: &Path, until: Instant) -> Option<State> {
    let judge = |url: &str| (!on_this_computer(url)).then(|| State::Elsewhere(shown(url)));
    if let Ok(url) = std::env::var("CONTAINER_HOST") {
        return judge(&url);
    }
    if cfg!(target_os = "linux") {
        return None;
    }
    let o = run(client, &["system", "connection", "list", "--format", "{{.Name}}\t{{.Default}}\t{{.URI}}"], until)?;
    let named = std::env::var("CONTAINER_CONNECTION").ok();
    o.out.lines().find_map(|l| {
        let mut cols = l.split('\t');
        let (name, default, url) = (cols.next()?, cols.next()?, cols.next()?);
        named.as_deref().map_or(default == "true", |n| n == name).then(|| judge(url))?
    })
}

/// A socket, a local pipe or a loopback address.
fn on_this_computer(url: &str) -> bool {
    let url = url.trim();
    if url.starts_with("unix://") || url.starts_with("fd://") || url.starts_with('/') {
        return true;
    }
    if let Some(pipe) = url.strip_prefix("npipe://") {
        return pipe.starts_with("//./") || pipe.starts_with("\\\\.\\");
    }
    let host = host_of(url);
    host.eq_ignore_ascii_case("localhost") || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = rest.split('/').next().unwrap_or_default();
    let authority = authority.rsplit('@').next().unwrap_or_default();
    match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or_default(),
        None => authority.rsplit_once(':').map_or(authority, |(h, _)| h),
    }
}

/// An endpoint for a note: no user, no path.
fn shown(url: &str) -> String {
    match url.split_once("://") {
        Some((scheme, _)) => format!("{scheme}://{}", host_of(url)),
        None if url.is_empty() => "unknown".into(),
        None => host_of(url).to_string(),
    }
}
