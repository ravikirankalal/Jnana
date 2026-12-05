//! Which program is on the other end of an agent connection, as the
//! operating system reports it (never as the client says): the approval
//! dialog and Preferences › Agents show it, and an allowed client is known
//! by its name and this path together.
//!
//! The socket's peer is normally `jnana --mcp` (the bridge), started by the
//! agent's program: then the program is the bridge's parent. A peer that is
//! not this Jnana binary connected by itself, and is the program.

use std::os::fd::AsRawFd as _;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

/// The program that connected `stream`: its absolute path, or empty when it
/// could not be read.
pub fn program(stream: &UnixStream) -> String {
    let Some(peer) = peer_pid(stream) else { return String::new() };
    let me = std::env::current_exe().ok().and_then(|p| p.canonicalize().ok());
    let peer_exe = exe_of(peer).and_then(|p| p.canonicalize().ok());
    let pid = if peer_exe.is_some() && peer_exe == me { parent_of(peer).unwrap_or(peer) } else { peer };
    exe_of(pid).map(|p| p.display().to_string()).unwrap_or_default()
}

#[cfg(target_os = "linux")]
fn peer_pid(stream: &UnixStream) -> Option<i32> {
    let mut cred = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: a valid socket fd, and `cred`/`len` describe a ucred buffer.
    let r = unsafe {
        libc::getsockopt(stream.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut cred).cast(), &mut len)
    };
    (r == 0 && cred.pid > 0).then_some(cred.pid)
}

#[cfg(target_os = "linux")]
fn parent_of(pid: i32) -> Option<i32> {
    // /proc/<pid>/stat: "pid (comm) state ppid …"; comm may hold spaces
    // and parentheses, so read after the last ')'.
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace().nth(1)?.parse().ok().filter(|p: &i32| *p > 0)
}

#[cfg(target_os = "linux")]
fn exe_of(pid: i32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/exe")).ok()
}

#[cfg(target_os = "macos")]
fn peer_pid(stream: &UnixStream) -> Option<i32> {
    let mut pid: libc::pid_t = 0;
    let mut len = std::mem::size_of::<libc::pid_t>() as libc::socklen_t;
    // SAFETY: a valid socket fd, and `pid`/`len` describe a pid_t buffer.
    let r = unsafe { libc::getsockopt(stream.as_raw_fd(), libc::SOL_LOCAL, libc::LOCAL_PEERPID, (&raw mut pid).cast(), &mut len) };
    (r == 0 && pid > 0).then_some(pid)
}

#[cfg(target_os = "macos")]
fn parent_of(pid: i32) -> Option<i32> {
    // SAFETY: proc_bsdinfo is plain data; proc_pidinfo fills at most its size.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let n = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    (n == size && info.pbi_ppid > 0).then_some(info.pbi_ppid as i32)
}

#[cfg(target_os = "macos")]
fn exe_of(pid: i32) -> Option<PathBuf> {
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: the buffer is PROC_PIDPATHINFO_MAXSIZE bytes long.
    let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if n <= 0 {
        return None;
    }
    buf.truncate(n as usize);
    String::from_utf8(buf).ok().map(PathBuf::from)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn peer_pid(_: &UnixStream) -> Option<i32> {
    None
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn parent_of(_: i32) -> Option<i32> {
    None
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn exe_of(_: i32) -> Option<PathBuf> {
    None
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;

    #[test]
    fn a_peer_in_this_process_is_this_program() {
        // Both ends are this test binary: not the bridge's parent but the
        // test program itself (it is "this Jnana binary", so its parent is
        // read; whichever it is, the path is absolute).
        let (a, _b) = UnixStream::pair().unwrap();
        assert_eq!(peer_pid(&a), Some(std::process::id() as i32));
        let path = program(&a);
        assert!(path.starts_with('/'), "{path}");
    }
}
