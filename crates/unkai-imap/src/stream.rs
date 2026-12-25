//! The connection under an IMAP session, with a limit on silence.

use std::fmt::Debug;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll, ready};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::time::{Sleep, sleep};

/// Anything a session can run on.  TLS in the app, a pipe in tests.
pub(crate) trait Connection: AsyncRead + AsyncWrite + Debug + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Debug + Send + Unpin> Connection for T {}

/// Fails a read or write that made no progress for `limit`.
///
/// A limit on whole commands would cut off big downloads on a slow line,
/// and without any, a connection that died silently (sleep, changed
/// network) keeps a command waiting forever.  Unused connections are not
/// affected, as only a waiting read or write starts the clock.
#[derive(Debug)]
pub(crate) struct SilenceLimit {
    inner: Box<dyn Connection>,
    limit: Duration,
    waiting: Option<Pin<Box<Sleep>>>,
}

impl SilenceLimit {
    pub(crate) fn new(inner: Box<dyn Connection>, limit: Duration) -> Self {
        Self {
            inner,
            limit,
            waiting: None,
        }
    }

    fn watch<T>(
        &mut self,
        cx: &mut Context<'_>,
        result: Poll<io::Result<T>>,
    ) -> Poll<io::Result<T>> {
        if result.is_ready() {
            self.waiting = None;
            return result;
        }
        let limit = self.limit;
        let timer = self.waiting.get_or_insert_with(|| Box::pin(sleep(limit)));
        ready!(timer.as_mut().poll(cx));
        self.waiting = None;
        Poll::Ready(Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "the server stopped answering",
        )))
    }
}

impl AsyncRead for SilenceLimit {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let result = Pin::new(&mut self.inner).poll_read(cx, buf);
        self.watch(cx, result)
    }
}

impl AsyncWrite for SilenceLimit {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.inner).poll_write(cx, buf);
        self.watch(cx, result)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let result = Pin::new(&mut self.inner).poll_flush(cx);
        self.watch(cx, result)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let result = Pin::new(&mut self.inner).poll_shutdown(cx);
        self.watch(cx, result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test(start_paused = true)]
    async fn only_silence_ends_a_read() {
        let (mut server, client) = tokio::io::duplex(64);
        let mut client = SilenceLimit::new(Box::new(client), Duration::from_secs(10));
        tokio::spawn(async move {
            for _ in 0..5 {
                sleep(Duration::from_secs(8)).await;
                server.write_all(b"x").await.unwrap();
            }
            std::future::pending::<()>().await;
        });
        let mut buf = [0; 5];
        client.read_exact(&mut buf).await.unwrap();
        let err = client.read_exact(&mut buf).await.unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
    }
}
