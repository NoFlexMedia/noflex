// SPDX-License-Identifier: AGPL-3.0-only
//
// Bytes over the server's own HTTP connections, counted on the sockets
// themselves so headers, WebSockets and aborted responses all count. The
// host's interface counters can't say which traffic is NoFlex's.

use std::{
    io,
    net::SocketAddr,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    task::{Context, Poll},
};

use axum::{
    extract::connect_info::Connected,
    serve::{IncomingStream, Listener},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{TcpListener, TcpStream},
};

/// Running byte totals in each direction since the process started.
#[derive(Debug, Default)]
pub struct TrafficCounter {
    received: AtomicU64,
    sent: AtomicU64,
}

impl TrafficCounter {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// `(received, sent)`.
    pub fn totals(&self) -> (u64, u64) {
        (
            self.received.load(Ordering::Relaxed),
            self.sent.load(Ordering::Relaxed),
        )
    }
}

/// A [`TcpListener`] whose connections count into a [`TrafficCounter`].
pub struct CountingListener {
    inner: TcpListener,
    counter: Arc<TrafficCounter>,
}

impl CountingListener {
    pub fn new(inner: TcpListener, counter: Arc<TrafficCounter>) -> Self {
        Self { inner, counter }
    }
}

impl Listener for CountingListener {
    type Io = Counted<TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        let (io, addr) = Listener::accept(&mut self.inner).await;
        let io = Counted {
            io,
            counter: self.counter.clone(),
        };
        (io, addr)
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        Listener::local_addr(&self.inner)
    }
}

/// The TCP peer of a connection accepted by a [`CountingListener`], for
/// `ConnectInfo`. axum implements that only for its own listeners'
/// `SocketAddr`, and the orphan rule keeps us from adding ours.
#[derive(Debug, Clone, Copy)]
pub struct PeerAddr(pub SocketAddr);

impl Connected<IncomingStream<'_, CountingListener>> for PeerAddr {
    fn connect_info(stream: IncomingStream<'_, CountingListener>) -> Self {
        Self(*stream.remote_addr())
    }
}

/// A stream that adds what passes through it to a [`TrafficCounter`].
pub struct Counted<T> {
    io: T,
    counter: Arc<TrafficCounter>,
}

impl<T: AsyncRead + Unpin> AsyncRead for Counted<T> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let poll = Pin::new(&mut self.io).poll_read(cx, buf);
        let read = buf.filled().len().saturating_sub(before);
        self.counter
            .received
            .fetch_add(read as u64, Ordering::Relaxed);
        poll
    }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for Counted<T> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let poll = Pin::new(&mut self.io).poll_write(cx, buf);
        if let Poll::Ready(Ok(n)) = poll {
            self.counter.sent.fetch_add(n as u64, Ordering::Relaxed);
        }
        poll
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let poll = Pin::new(&mut self.io).poll_write_vectored(cx, bufs);
        if let Poll::Ready(Ok(n)) = poll {
            self.counter.sent.fetch_add(n as u64, Ordering::Relaxed);
        }
        poll
    }

    fn is_write_vectored(&self) -> bool {
        self.io.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    use super::*;

    #[tokio::test]
    async fn counts_both_directions_of_an_accepted_connection() {
        let inner = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = inner.local_addr().expect("addr");
        let counter = TrafficCounter::new();
        let mut listener = CountingListener::new(inner, counter.clone());

        let client = tokio::spawn(async move {
            let mut stream = TcpStream::connect(addr).await.expect("connect");
            stream.write_all(b"hello").await.expect("write");
            let mut reply = [0u8; 3];
            stream.read_exact(&mut reply).await.expect("read");
        });
        let (mut io, _) = Listener::accept(&mut listener).await;
        let mut got = [0u8; 5];
        io.read_exact(&mut got).await.expect("read");
        io.write_all(b"hey").await.expect("write");
        client.await.expect("client");

        assert_eq!(counter.totals(), (5, 3));
    }
}
