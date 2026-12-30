//! A hop's connection that can be seen to close while the SSH library isn't
//! reading it: it stops while one of the server's own questions waits for
//! the person, so a server that gives up would go unnoticed.
//! Not here: asking ([`super::ask`]), and a session's link once it is up
//! (`link_probe`).

use std::future::{Future, poll_fn};
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use parking_lot::Mutex;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// The most read ahead while a question waits.
const MOST_AHEAD: usize = 64 * 1024;

struct State<S> {
    stream: S,
    /// Read ahead of the library, which gets it first.
    ahead: Vec<u8>,
}

/// The stream, as the library is given it.
pub(super) struct Watched<S>(Arc<Mutex<State<S>>>);

/// The other hold on it, for who waits.
pub(super) struct Watch<S>(Arc<Mutex<State<S>>>);

pub(super) fn watch<S>(stream: S) -> (Watched<S>, Watch<S>) {
    let state = Arc::new(Mutex::new(State { stream, ahead: Vec::new() }));
    (Watched(state.clone()), Watch(state))
}

impl<S: AsyncRead + Unpin> Watch<S> {
    /// Ends once the server has closed the connection. Only for while the
    /// library is not reading.
    pub(super) fn closed(&self) -> impl Future<Output = ()> + '_ {
        poll_fn(|cx| {
            let mut state = self.0.lock();
            loop {
                if state.ahead.len() >= MOST_AHEAD {
                    return Poll::Pending;
                }
                let mut chunk = [0u8; 4096];
                let mut read = ReadBuf::new(&mut chunk);
                match Pin::new(&mut state.stream).poll_read(cx, &mut read) {
                    Poll::Ready(Ok(())) if !read.filled().is_empty() => state.ahead.extend_from_slice(read.filled()),
                    Poll::Ready(_) => return Poll::Ready(()),
                    Poll::Pending => return Poll::Pending,
                }
            }
        })
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Watched<S> {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let mut state = self.0.lock();
        if state.ahead.is_empty() {
            return Pin::new(&mut state.stream).poll_read(cx, buf);
        }
        let n = state.ahead.len().min(buf.remaining());
        buf.put_slice(&state.ahead[..n]);
        state.ahead.drain(..n);
        Poll::Ready(Ok(()))
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Watched<S> {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.0.lock().stream).poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0.lock().stream).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0.lock().stream).poll_shutdown(cx)
    }
}
