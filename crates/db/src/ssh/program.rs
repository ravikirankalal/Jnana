//! A `ProxyCommand`: the command as it will run, what the person has allowed
//! (in Jnana's own settings, never in ssh's files), and the program while it
//! carries a connection.
//! Not here: asking ([`super::ask`]), which hosts have one
//! ([`super::route`]).

use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::{Arc, LazyLock};
use std::task::{Context, Poll};
use std::time::Duration;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, ReadBuf};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::watch;
use uuid::Uuid;

use super::{SshTunnel, ask};

/// The most of the program's words kept.
const MOST_SAID: usize = 4000;

/// The file in Jnana's settings.
const FILE: &str = "ssh-programs.json";

/// How often a running program is looked at for its end.
const LOOK: Duration = Duration::from_millis(100);

/// A command the person allowed for a host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllowedProgram {
    pub host: String,
    pub port: u16,
    /// The config's line as written.
    pub command: String,
    /// The command as it ran then, its tokens expanded.
    #[serde(default)]
    pub runs: String,
}

/// Whether `line` puts the user name into the command (`%r`, not `%%r`).
pub(super) fn takes_user(line: &str) -> bool {
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '%' && chars.next() == Some('r') {
            return true;
        }
    }
    false
}

/// `%h`, `%p`, `%r`, `%n` and `%%`, as ssh expands a `ProxyCommand`; the
/// rest is the shell's. The hosts have been checked ([`super::route`]), the
/// user before this where the line takes it.
pub(super) fn expand(line: &str, host: &str, port: u16, user: &str, written: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('%') => out.push('%'),
            Some('h') => out.push_str(host),
            Some('p') => out.push_str(&port.to_string()),
            Some('r') => out.push_str(user),
            Some('n') => out.push_str(written),
            other => return Err(format!("%{}", other.map(String::from).unwrap_or_default())),
        }
    }
    Ok(out)
}

/// The command's name alone: "cloudflared" of "/opt/bin/cloudflared access".
pub(super) fn name(command: &str) -> String {
    let first = command.split_whitespace().find(|word| *word != "exec" && !word.contains('=')).unwrap_or(command);
    Path::new(first.trim_matches(['"', '\''])).file_name().map_or_else(|| first.to_string(), |n| n.to_string_lossy().into_owned())
}

fn read(settings: &Path) -> Vec<AllowedProgram> {
    std::fs::read(settings.join(FILE)).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

/// One change to the file at a time, between two Jnanas too: read, changed
/// and put in place whole, for this user alone.
fn change(settings: &Path, change: impl FnOnce(&mut Vec<AllowedProgram>)) -> Result<(), String> {
    static WRITING: Mutex<()> = Mutex::new(());
    let cant = |e: &dyn std::fmt::Display| format!("Jnana can’t keep that in {}: {e}.", settings.join(FILE).display());
    std::fs::create_dir_all(settings).map_err(|e| cant(&e))?;
    let _one = WRITING.lock();
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let lock = options.open(settings.join(format!("{FILE}.lock"))).map_err(|e| cant(&e))?;
    #[cfg(unix)]
    if unsafe { libc::flock(std::os::fd::AsRawFd::as_raw_fd(&lock), libc::LOCK_EX) } != 0 {
        return Err(cant(&std::io::Error::last_os_error()));
    }
    let mut all = read(settings);
    change(&mut all);
    let bytes = serde_json::to_vec_pretty(&all).map_err(|e| cant(&e))?;
    let beside = settings.join(format!("{FILE}.{}.new", Uuid::new_v4().simple()));
    options.create_new(true);
    let written = options.open(&beside).and_then(|mut file| file.write_all(&bytes));
    let placed = written.and_then(|()| std::fs::rename(&beside, settings.join(FILE)));
    if placed.is_err() {
        let _ = std::fs::remove_file(&beside);
    }
    // The lock ends with its file.
    drop(lock);
    placed.map_err(|e| cant(&e))
}

/// What is allowed for `host:port`, if anything is.
pub(super) fn allowed(settings: Option<&Path>, host: &str, port: u16) -> Option<AllowedProgram> {
    read(settings?).into_iter().find(|p| p.port == port && p.host.eq_ignore_ascii_case(host))
}

/// Allows `program` for its host, in place of what was.
pub(super) fn allow(settings: Option<&Path>, program: AllowedProgram) -> Result<(), String> {
    let settings = settings.ok_or("This computer has no settings folder for Jnana.")?;
    change(settings, |all| {
        all.retain(|p| !(p.port == program.port && p.host.eq_ignore_ascii_case(&program.host)));
        all.push(program);
    })
}

fn default_settings() -> Option<PathBuf> {
    crate::Store::default_dir().ok()
}

/// What is allowed for the hosts of `ssh` ("Runs cloudflared · Forget").
pub fn allowed_programs(ssh: &SshTunnel) -> Vec<AllowedProgram> {
    let env = super::Env::of_this_computer();
    let Ok(route) = super::route::route(ssh, &env) else { return Vec::new() };
    let hops = route.hops.iter().chain(route.otherwise.iter().flatten());
    let mut found: Vec<AllowedProgram> = hops
        .filter(|hop| hop.proxy.is_some())
        .filter_map(|hop| allowed(env.settings.as_deref(), &hop.host, hop.port))
        .collect();
    found.dedup();
    found
}

/// Jnana asks again before it runs that host's program.
pub fn forget_program(program: &AllowedProgram) -> Result<(), String> {
    let settings = default_settings().ok_or("This computer has no settings folder for Jnana.")?;
    change(&settings, |all| all.retain(|p| p != program))
}

/// What each connection's last program said as it failed. Kept from the log
/// and from agents: it may hold a sign-in link.
static SAID: LazyLock<Mutex<HashMap<Uuid, String>>> = LazyLock::new(Default::default);

pub(super) fn note_said(profile: Uuid, said: Option<String>) {
    let mut all = SAID.lock();
    match said {
        Some(said) => all.insert(profile, said),
        None => all.remove(&profile),
    };
}

/// The words of the program that last failed to open the way for `profile`,
/// for the person's screen only.
pub fn ssh_program_said(profile: Uuid) -> Option<String> {
    SAID.lock().get(&profile).cloned()
}

/// The process groups of the programs running now.
static RUNNING: LazyLock<Mutex<HashSet<i32>>> = LazyLock::new(Default::default);

/// A program's process group, until its leader is about to be reaped: the
/// number is ours only until then.
type Group = Arc<Mutex<Option<i32>>>;

/// Ends the group, once.
fn end(group: &Group) {
    let mut group = group.lock();
    if let Some(id) = group.take() {
        #[cfg(unix)]
        // Its own group, made for it, and its leader not yet reaped.
        unsafe {
            libc::killpg(id, libc::SIGKILL);
        }
        RUNNING.lock().remove(&id);
    }
}

/// At quit: no program is left running.
pub fn end_ssh_programs() {
    let running: Vec<i32> = RUNNING.lock().drain().collect();
    #[cfg(unix)]
    for group in running {
        unsafe {
            libc::killpg(group, libc::SIGKILL);
        }
    }
    #[cfg(not(unix))]
    let _ = running;
}

/// Whether the leader has ended, without reaping it.
#[cfg(unix)]
fn ended(id: i32) -> bool {
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let looked = unsafe { libc::waitid(libc::P_PID, id as libc::id_t, &mut info, libc::WEXITED | libc::WNOHANG | libc::WNOWAIT) };
    looked == 0 && info.si_signo == libc::SIGCHLD
}

/// Waits for the program's end, kills what it left in its group and only then
/// reaps it.
async fn reap(mut child: Child, group: Group) -> Option<i32> {
    #[cfg(unix)]
    loop {
        let over = group.lock().is_none_or(ended);
        if over {
            end(&group);
            break;
        }
        tokio::time::sleep(LOOK).await;
    }
    let code = child.wait().await.ok().and_then(|status| status.code());
    end(&group);
    code
}

/// What the running program has said and how it ended.
#[derive(Clone)]
pub(crate) struct Heard {
    /// The bytes as they came, many more than are shown: a secret is looked
    /// for across its chunks and lines before anything is cut.
    said: Arc<Mutex<Vec<u8>>>,
    /// What its words are never to give back.
    hidden: Arc<Mutex<Vec<String>>>,
    /// `Some`: it ended, with its code where it had one.
    ended: watch::Receiver<Option<Option<i32>>>,
    group: Group,
}

impl Heard {
    /// Its words are shared with `typed` (what the person answers, as it is
    /// answered) and never give it back, nor `saved`.
    pub(super) fn hide(&mut self, typed: Arc<Mutex<Vec<String>>>, saved: &str) {
        typed.lock().push(saved.to_string());
        self.hidden = typed;
    }

    /// Its words on stderr, the last of them.
    pub(super) fn said(&self) -> Option<String> {
        let said = String::from_utf8_lossy(&self.said.lock()).into_owned();
        let said = crate::outside::masked(&said, &self.hidden.lock());
        let clean = ask::shown(&said, usize::MAX);
        let over = clean.chars().count().saturating_sub(MOST_SAID);
        let said = clean.chars().skip(over).collect::<String>().trim().to_string();
        (!said.is_empty()).then_some(said)
    }

    /// Why no connection came through it, once it has had a moment to end.
    /// Without its words: this goes to the log and to agents.
    pub(super) async fn failure(&mut self, command: &str) -> String {
        let ended = async { self.ended.wait_for(Option::is_some).await.ok().and_then(|code| *code) };
        let code = tokio::time::timeout(Duration::from_millis(500), ended).await.ok().flatten().flatten();
        // Its last words may follow its end.
        tokio::time::sleep(Duration::from_millis(50)).await;
        let program = ask::shown(&name(command), 80);
        match code {
            Some(127) => format!("The program {program} was not found on this computer."),
            Some(code) => format!("The program {program} ended with code {code} without opening the way."),
            None => format!("The program {program} didn’t open the way."),
        }
    }
}

/// Ends the program when the try it serves is dropped or fails.
pub(super) struct EndOnDrop(Option<Heard>);

impl EndOnDrop {
    pub(super) fn new(heard: Heard) -> Self {
        Self(Some(heard))
    }

    /// The way is open: the connection owns the program from here.
    pub(super) fn keep(&mut self) {
        self.0 = None;
    }
}

impl Drop for EndOnDrop {
    fn drop(&mut self) {
        if let Some(heard) = self.0.take() {
            end(&heard.group);
        }
    }
}

/// The connection through the program: what is written goes to its input,
/// what it writes is what arrives. It ends with this.
pub(super) struct Through {
    out: ChildStdout,
    into: ChildStdin,
    group: Group,
}

impl Drop for Through {
    fn drop(&mut self) {
        end(&self.group);
    }
}

impl AsyncRead for Through {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.out).poll_read(cx, buf)
    }
}

impl AsyncWrite for Through {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.into).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.into).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.into).poll_shutdown(cx)
    }
}

/// Runs `command` as ssh does: by the person's shell, replaced by it, without
/// Jnana's own variables.
pub(super) fn run(command: &str) -> Result<(Through, Heard), String> {
    let shell = std::env::var_os("SHELL").filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/sh".into());
    let mut spawn = Command::new(shell);
    spawn.arg("-c").arg(format!("exec {command}")).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(false);
    for (key, _) in std::env::vars_os() {
        if key.to_str().is_some_and(|key| key.starts_with("JNANA_")) {
            spawn.env_remove(key);
        }
    }
    #[cfg(unix)]
    spawn.process_group(0);
    // Also gone when Jnana is killed and can't end it (one that reads its
    // input would notice by itself). The signal follows the spawning thread:
    // the runtime's, which last as long as Jnana.
    #[cfg(target_os = "linux")]
    // SAFETY: prctl is async-signal-safe and touches only the child.
    unsafe {
        spawn.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong);
            Ok(())
        });
    }
    let program = ask::shown(&name(command), 80);
    let mut child = spawn.spawn().map_err(|e| format!("The program {program} couldn’t be started: {e}"))?;
    let group: Group = Arc::new(Mutex::new(child.id().and_then(|id| i32::try_from(id).ok())));
    if let Some(id) = *group.lock() {
        RUNNING.lock().insert(id);
    }
    let (Some(into), Some(out), Some(mut errors)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
        end(&group);
        return Err(format!("The program {program} couldn’t be started."));
    };
    let said: Arc<Mutex<Vec<u8>>> = Arc::default();
    let heard = said.clone();
    tokio::spawn(async move {
        let mut chunk = [0u8; 1024];
        while let Ok(n @ 1..) = errors.read(&mut chunk).await {
            let mut said = heard.lock();
            said.extend_from_slice(&chunk[..n]);
            let over = said.len().saturating_sub(MOST_SAID * 8);
            said.drain(..over);
        }
    });
    let (ends, ended) = watch::channel(None);
    let reaped = group.clone();
    tokio::spawn(async move {
        let code = reap(child, reaped).await;
        let _ = ends.send(Some(code));
    });
    Ok((Through { out, into, group: group.clone() }, Heard { said, hidden: Arc::default(), ended, group }))
}
