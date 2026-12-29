//! 送不出去的連線要在一定時間內放棄。
//!
//! 對方不再收資料時，寫入會一直卡著，`russh` 的 keepalive 也跟著發不出去。放棄的條件是
//! 「寫不出去」**而且**「對方也一段時間沒有送任何東西來」：很慢的線路上寫入可能卡超過一分鐘，
//! 但伺服器的回覆會一直到（`russh` 卡在寫入時不讀，回覆會堆在接收緩衝區裡越來越多）。

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::time::{Sleep, sleep};

/// 期限分成幾段來看。
const LOOKS: u32 = 4;

/// 已經到了、還沒讀走的位元組數。
pub trait Arrived {
    fn unread(&mut self, cx: &mut Context<'_>) -> usize;
}

impl Arrived for TcpStream {
    fn unread(&mut self, cx: &mut Context<'_>) -> usize {
        let mut space = vec![0; 64 * 1024];
        match self.poll_peek(cx, &mut ReadBuf::new(&mut space)) {
            Poll::Ready(Ok(count)) => count,
            _ => 0,
        }
    }
}

struct Waiting {
    look: Pin<Box<Sleep>>,
    unread: usize,
    /// 連續幾次沒有新東西到。
    quiet: u32,
}

pub struct Stall<S> {
    inner: S,
    limit: Duration,
    /// 寫入卡住時開始看，寫得出去就取消。
    waiting: Option<Waiting>,
}

impl<S: Arrived> Stall<S> {
    pub fn new(inner: S, limit: Duration) -> Self {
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
        let step = self.limit / LOOKS;
        if self.waiting.is_none() {
            self.waiting = Some(Waiting {
                look: Box::pin(sleep(step)),
                unread: self.inner.unread(cx),
                quiet: 0,
            });
        }
        let Some(waiting) = &mut self.waiting else {
            return Poll::Pending;
        };
        while waiting.look.as_mut().poll(cx).is_ready() {
            let unread = self.inner.unread(cx);
            waiting.quiet = if unread > waiting.unread {
                0
            } else {
                waiting.quiet + 1
            };
            waiting.unread = unread;
            if waiting.quiet >= LOOKS {
                return Poll::Ready(Err(io::ErrorKind::TimedOut.into()));
            }
            waiting
                .look
                .as_mut()
                .reset(tokio::time::Instant::now() + step);
        }
        Poll::Pending
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Stall<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let result = Pin::new(&mut self.inner).poll_read(cx, buf);
        // 讀走了：有東西到過，從頭算起。
        if buf.filled().len() > before
            && let Some(waiting) = &mut self.waiting
        {
            waiting.quiet = 0;
            waiting.unread = 0;
        }
        result
    }
}

impl<S: AsyncWrite + Arrived + Unpin> AsyncWrite for Stall<S> {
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
    use tokio::io::{AsyncReadExt, AsyncWriteExt, duplex};

    use super::*;

    /// 寫不出去的通道；`talking` 時對方一直有東西送來。
    struct Stuck {
        talking: bool,
        arrived: usize,
    }

    impl Arrived for Stuck {
        fn unread(&mut self, _: &mut Context<'_>) -> usize {
            self.arrived += usize::from(self.talking);
            self.arrived
        }
    }

    impl AsyncWrite for Stuck {
        fn poll_write(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            _: &[u8],
        ) -> Poll<io::Result<usize>> {
            Poll::Pending
        }

        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Pending
        }

        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Pending
        }
    }

    impl Arrived for tokio::io::DuplexStream {
        fn unread(&mut self, _: &mut Context<'_>) -> usize {
            0
        }
    }

    #[tokio::test]
    async fn a_peer_that_keeps_answering_is_not_given_up() {
        for talking in [true, false] {
            let mut stream = Stall::new(
                Stuck {
                    talking,
                    arrived: 0,
                },
                Duration::from_millis(200),
            );
            let write = stream.write_all(b"x");
            let gave_up = tokio::time::timeout(Duration::from_millis(900), write).await;
            assert_eq!(gave_up.is_ok(), !talking);
        }
    }

    #[tokio::test]
    async fn gives_up_only_when_nothing_moves() {
        let (near, mut far) = duplex(4);
        let mut near = Stall::new(near, Duration::from_millis(400));
        // 對方收得很慢（每 100 毫秒一點），一直有進度就不放棄。
        let slow = tokio::spawn(async move {
            let mut buffer = [0; 4];
            for _ in 0..4 {
                sleep(Duration::from_millis(100)).await;
                far.read_exact(&mut buffer).await.unwrap();
            }
            far
        });
        near.write_all(&[1; 20]).await.unwrap();
        let _far = slow.await.unwrap();
        // 之後完全不收了。
        let started = tokio::time::Instant::now();
        let error = near.write_all(&[2; 20]).await.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(started.elapsed() >= Duration::from_millis(400));
    }

    #[tokio::test]
    async fn reading_what_arrived_starts_the_count_over() {
        let (near, mut far) = duplex(4);
        let mut near = Stall::new(near, Duration::from_millis(400));
        near.waiting = Some(Waiting {
            look: Box::pin(sleep(Duration::from_secs(60))),
            unread: 100,
            quiet: 3,
        });
        far.write_all(b"x").await.unwrap();
        near.read_exact(&mut [0]).await.unwrap();
        let waiting = near.waiting.as_ref().unwrap();
        assert_eq!((waiting.unread, waiting.quiet), (0, 0));
    }
}
