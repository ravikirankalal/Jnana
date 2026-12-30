//! A `ProxyCommand`: the command as it will run, what the person has allowed
//! (in Jnana's own settings, never in ssh's files), and the program while it
//! carries a connection.
//! Not here: asking ([`super::ask`]), which hosts have one
//! ([`super::route`]).

use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::task::{Context, Poll};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, ReadBuf};
use tokio::process::{ChildStdin, ChildStdout, Command};
use tokio::sync::watch;

use super::{SshTunnel, ask};

/// The most of the program's words kept.
const MOST_SAID: usize = 4000;

/// The file in Jnana's settings.
const FILE: &str = "ssh-programs.json";

/// A command the person allowed for a host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllowedProgram {
    pub host: String,
    pub port: u16,
    /// The config's line as written.
    pub command: String,
}

/// `%h`, `%p`, `%r`, `%n` and `%%`, as ssh expands a `ProxyCommand`; the
/// rest is the shell's.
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

fn write(settings: &Path, all: &[AllowedProgram]) -> Result<(), String> {
    let cant = |e: &dyn std::fmt::Display| format!("Jnana can’t keep that in {}: {e}.", settings.join(FILE).display());
    std::fs::create_dir_all(settings).map_err(|e| cant(&e))?;
    let bytes = serde_json::to_vec_pretty(all).map_err(|e| cant(&e))?;
    let beside = settings.join(format!("{FILE}.new"));
    std::fs::write(&beside, bytes).and_then(|()| std::fs::rename(&beside, settings.join(FILE))).map_err(|e| cant(&e))
}

/// One person's changes to the file at a time.
static WRITING: Mutex<()> = Mutex::new(());

/// What is allowed for `host:port`, if anything is.
pub(super) fn allowed(settings: Option<&Path>, host: &str, port: u16) -> Option<AllowedProgram> {
    read(settings?).into_iter().find(|p| p.port == port && p.host.eq_ignore_ascii_case(host))
}

/// Allows `command` for `host:port`, in place of what was.
pub(super) fn allow(settings: Option<&Path>, host: &str, port: u16, command: &str) -> Result<(), String> {
    let settings = settings.ok_or("This computer has no settings folder for Jnana.")?;
    let _one = WRITING.lock();
    let mut all = read(settings);
    all.retain(|p| !(p.port == port && p.host.eq_ignore_ascii_case(host)));
    all.push(AllowedProgram { host: host.to_string(), port, command: command.to_string() });
    write(settings, &all)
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
    let _one = WRITING.lock();
    let mut all = read(&settings);
    all.retain(|p| p != program);
    write(&settings, &all)
}

/// What the running program has said and how it ended.
#[derive(Clone)]
pub(crate) struct Heard {
    said: Arc<Mutex<String>>,
    /// `Some`: it ended, with its code where it had one.
    ended: watch::Receiver<Option<Option<i32>>>,
}

impl Heard {
    /// Its words on stderr, the last of them.
    pub(super) fn said(&self) -> Option<String> {
        let said = self.said.lock().trim().to_string();
        (!said.is_empty()).then_some(said)
    }

    /// Why no connection came through it, once it has had a moment to end.
    pub(super) async fn failure(&mut self, command: &str) -> String {
        let ended = async { self.ended.wait_for(Option::is_some).await.ok().and_then(|code| *code) };
        let code = tokio::time::timeout(std::time::Duration::from_millis(500), ended).await.ok().flatten().flatten();
        // Its last words may follow its end.
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let program = name(command);
        let how = match code {
            Some(127) => format!("The program {program} was not found on this computer."),
            Some(code) => format!("The program {program} ended with code {code} without opening the way."),
            None => format!("The program {program} didn’t open the way."),
        };
        match self.said() {
            Some(said) => format!("{how} It said: {said}"),
            None => how,
        }
    }
}

/// Ends the program and what it started.
struct Kill {
    group: Option<u32>,
}

impl Drop for Kill {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(group) = self.group.and_then(|pid| i32::try_from(pid).ok()) {
            // Its own group, made for it: nothing else is in it.
            unsafe { libc::killpg(group, libc::SIGKILL) };
        }
    }
}

/// The connection through the program: what is written goes to its input,
/// what it writes is what arrives. It ends with this.
pub(super) struct Through {
    out: ChildStdout,
    into: ChildStdin,
    _kill: Kill,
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

/// Runs `command` as ssh does: by the person's shell, replaced by it.
pub(super) fn run(command: &str) -> Result<(Through, Heard), String> {
    let shell = std::env::var_os("SHELL").filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/sh".into());
    let mut spawn = Command::new(shell);
    spawn.arg("-c").arg(format!("exec {command}")).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(false);
    #[cfg(unix)]
    spawn.process_group(0);
    let mut child = spawn.spawn().map_err(|e| format!("The program {} couldn’t be started: {e}", name(command)))?;
    let kill = Kill { group: child.id() };
    let (Some(into), Some(out), Some(mut errors)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
        return Err(format!("The program {} couldn’t be started.", name(command)));
    };
    let said: Arc<Mutex<String>> = Arc::default();
    let heard = said.clone();
    tokio::spawn(async move {
        let mut chunk = [0u8; 1024];
        while let Ok(n @ 1..) = errors.read(&mut chunk).await {
            let mut said = heard.lock();
            said.push_str(&ask::shown(&String::from_utf8_lossy(&chunk[..n]), MOST_SAID));
            let over = said.chars().count().saturating_sub(MOST_SAID);
            if over > 0 {
                *said = said.chars().skip(over).collect();
            }
        }
    });
    let (ends, ended) = watch::channel(None);
    tokio::spawn(async move {
        let code = child.wait().await.ok().and_then(|status| status.code());
        let _ = ends.send(Some(code));
    });
    Ok((Through { out, into, _kill: kill }, Heard { said, ended }))
}
