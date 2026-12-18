//! Notices a session whose server closed the connection, without sending
//! anything (QA Run 12, defect 1): the session's upkeep asks once a second,
//! while the session is idle, for its socket's TCP state. A peer that closed
//! its end (a killed server session, a server restart, a tunnel that went)
//! has sent FIN or RST: the socket is no longer ESTABLISHED, whatever data
//! (Postgres's FATAL 57P01, MariaDB's "connection was killed") waits unread
//! in front of it. Nothing is read, so the driver's stream stays intact.
//!
//! A link that died silently (no FIN, no RST) is found by TCP keep-alive
//! (the vendored drivers: about 30 s), which also closes the socket and so
//! shows here.

/// Whether the TCP connection on `fd` was closed by the peer (or reset);
/// `None` when the state can't be read (another platform, not a TCP socket).
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub(crate) fn peer_closed(fd: i32) -> Option<bool> {
    // `struct tcp_connection_info`: the state is its first byte.
    const TCPS_ESTABLISHED: u8 = 4;
    let mut info = [0u8; 256];
    let mut len = info.len() as libc::socklen_t;
    // SAFETY: `info` is writable for `len` bytes; `fd` is a socket the
    // caller holds open (its driver's lock is held across the call).
    let r = unsafe { libc::getsockopt(fd, libc::IPPROTO_TCP, libc::TCP_CONNECTION_INFO, info.as_mut_ptr().cast(), &mut len) };
    (r == 0 && len > 0).then(|| info[0] != TCPS_ESTABLISHED)
}

/// See the macOS version: Linux's `struct tcp_info`, first byte.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub(crate) fn peer_closed(fd: i32) -> Option<bool> {
    const TCP_ESTABLISHED: u8 = 1;
    let mut info = [0u8; 256];
    let mut len = info.len() as libc::socklen_t;
    // SAFETY: as above.
    let r = unsafe { libc::getsockopt(fd, libc::IPPROTO_TCP, libc::TCP_INFO, info.as_mut_ptr().cast(), &mut len) };
    (r == 0 && len > 0).then(|| info[0] != TCP_ESTABLISHED)
}

#[cfg(not(any(target_os = "macos", target_os = "ios", target_os = "linux", target_os = "android")))]
pub(crate) fn peer_closed(_fd: i32) -> Option<bool> {
    None
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
mod tests {
    use super::*;
    use std::os::fd::AsRawFd;

    #[test]
    fn a_socket_the_peer_closed_is_noticed_without_reading_it() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let client = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut server, _) = listener.accept().unwrap();
        assert_eq!(peer_closed(client.as_raw_fd()), Some(false), "open");
        // Data waiting unread, then the close (Postgres's FATAL, then FIN).
        const SENT: &[u8] = b"E\0\0\0\x05fatal"; // 10 bytes
        std::io::Write::write_all(&mut server, SENT).unwrap();
        drop(server);
        let closed = (0..100).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(10));
            peer_closed(client.as_raw_fd()) == Some(true)
        });
        assert!(closed, "the peer's close is seen with its data unread");
        // Every byte the peer sent is still there, in order, then EOF: the
        // probe (called up to 100 times above) consumed none of them.
        let mut left = Vec::new();
        std::io::Read::read_to_end(&mut &client, &mut left).unwrap();
        assert_eq!(left, SENT, "nothing was read by the probe");
    }
}
