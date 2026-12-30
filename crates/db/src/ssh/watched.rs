//! A hop's connection that can be seen to close whether or not the SSH
//! library is reading it: it stops while one of the server's own questions
//! waits, and a server that gives up while a person types would go unnoticed.
//! Not here: asking ([`super::ask`]), and a session's link once it is up
//! (`link_probe`).

use std::future::{Future, poll_fn};
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll, Wake, Waker};

use parking_lot::Mutex;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// The most read ahead of the library.
const MOST_AHEAD: usize = 64 * 1024;

/// The stream keeps one waker, and two wait for it: both are woken.
#[derive(Default)]
struct Both {
    library: Mutex<Option<Waker>>,
    watch: Mutex<Option<Waker>>,
}

impl Both {
    fn wake_library(&self) {
        if let Some(waker) = self.library.lock().take() {
            waker.wake();
        }
    }
}

impl Wake for Both {
    fn wake(self: Arc<Self>) {
        self.wake_library();
        if let Some(waker) = self.watch.lock().take() {
            waker.wake();
        }
    }
}

struct State<S> {
    stream: S,
    /// Read ahead of the library, which gets it first.
    ahead: Vec<u8>,
    /// How many reads from the far end have brought something.
    arrived: Arrived,
}

/// Goes up with everything that comes from the far end.
pub(super) type Arrived = Arc<AtomicUsize>;

struct Shared<S> {
    state: Mutex<State<S>>,
    both: Arc<Both>,
}

/// The stream, as the library is given it.
pub(super) struct Watched<S>(Arc<Shared<S>>);

/// The other hold on it, for who waits.
pub(super) struct Watch<S>(Arc<Shared<S>>);

pub(super) fn watch<S>(stream: S) -> (Watched<S>, Watch<S>) {
    let shared = Arc::new(Shared { state: Mutex::new(State { stream, ahead: Vec::new(), arrived: Arrived::default() }), both: Arc::default() });
    (Watched(shared.clone()), Watch(shared))
}

impl<S: AsyncRead + Unpin> Watch<S> {
    fn poll_closed(&self, cx: &mut Context<'_>) -> Poll<()> {
        let both = &self.0.both;
        *both.watch.lock() = Some(cx.waker().clone());
        let waker = Waker::from(both.clone());
        let mut cx = Context::from_waker(&waker);
        let mut state = self.0.state.lock();
        loop {
            // A server that pours this much at one that is asking has
            // stopped waiting: its close would never be seen behind it.
            if state.ahead.len() >= MOST_AHEAD {
                both.wake_library();
                return Poll::Ready(());
            }
            let mut chunk = [0u8; 4096];
            let mut read = ReadBuf::new(&mut chunk);
            match Pin::new(&mut state.stream).poll_read(&mut cx, &mut read) {
                Poll::Ready(Ok(())) if !read.filled().is_empty() => {
                    state.arrived.fetch_add(1, Ordering::SeqCst);
                    state.ahead.extend_from_slice(read.filled());
                    // It was taken from under the library's feet.
                    both.wake_library();
                }
                Poll::Ready(_) => {
                    both.wake_library();
                    return Poll::Ready(());
                }
                Poll::Pending => return Poll::Pending,
            }
        }
    }

    /// Ends once the server has closed the connection.
    pub(super) fn closed(&self) -> impl Future<Output = ()> + '_ {
        poll_fn(|cx| self.poll_closed(cx))
    }

    /// Whether the far end has said anything at all.
    pub(super) fn heard(&self) -> bool {
        self.0.state.lock().arrived.load(Ordering::SeqCst) > 0
    }

    /// The count that stays good after this hold is gone.
    pub(super) fn arrived(&self) -> Arrived {
        self.0.state.lock().arrived.clone()
    }

    /// Whether the server has closed it by now.
    pub(super) fn is_closed(&self) -> bool {
        self.poll_closed(&mut Context::from_waker(Waker::noop())).is_ready()
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Watched<S> {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let both = &self.0.both;
        let mut state = self.0.state.lock();
        if state.ahead.is_empty() {
            *both.library.lock() = Some(cx.waker().clone());
            let waker = Waker::from(both.clone());
            let before = buf.filled().len();
            let read = Pin::new(&mut state.stream).poll_read(&mut Context::from_waker(&waker), buf);
            if buf.filled().len() > before {
                state.arrived.fetch_add(1, Ordering::SeqCst);
            }
            return read;
        }
        let n = state.ahead.len().min(buf.remaining());
        buf.put_slice(&state.ahead[..n]);
        state.ahead.drain(..n);
        Poll::Ready(Ok(()))
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Watched<S> {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.0.state.lock().stream).poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0.state.lock().stream).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0.state.lock().stream).poll_shutdown(cx)
    }
}
