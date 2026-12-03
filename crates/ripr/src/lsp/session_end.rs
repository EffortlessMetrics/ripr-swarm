//! Session-end signal for in-flight analysis (#11439).
//!
//! tower-lsp-server stops serving as soon as `exit` arrives or stdin ends, but
//! it first waits for every request and notification already in flight. A
//! `didOpen` handler awaits its whole refresh, and `shutdown` itself is
//! cancelled by an `exit` that follows it back to back, so its
//! `refresh_scheduler.stop()` never runs. The analysis then ran to completion
//! before the process could return (about 12 s for a 6,000-line unsaved
//! buffer).
//!
//! The two events that end a session therefore also cancel the analysis
//! directly: the `exit` notification (recorded by `RecordShutdownExit`) and
//! the end of the ingress byte stream (`EndOfInput`, which also covers a read
//! error). Both call the same hook, which is `RefreshScheduler::stop`: it
//! only cancels the active and pending tokens, so the analysis exits at its
//! next checkpoint and its result is dropped fail-closed. It is idempotent
//! and does not replace `shutdown`'s terminal diagnostics clear.
//!
//! The same signal releases handlers that are waiting for the client to
//! answer a server-to-client request (#16091, [`SessionEnded`]): the answer
//! can no longer arrive, and waiting out the request bound kept the exited
//! process alive for about 28 s.

use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, ReadBuf};

/// Cancels in-flight analysis because the session is ending.
pub(super) type SessionEndHook = Arc<dyn Fn() + Send + Sync>;

/// Lets a handler that is waiting on the client learn that the session has
/// ended (#16091). Once `exit` arrives or input ends, a server-to-client
/// request can never be answered, and tower-lsp-server keeps the process
/// alive until every in-flight handler returns, so a handler that waits out
/// the full request bound holds the exited process open for that long.
#[derive(Clone)]
pub(super) struct SessionEnded(Arc<tokio::sync::watch::Sender<bool>>);

impl Default for SessionEnded {
    fn default() -> Self {
        Self(Arc::new(tokio::sync::watch::Sender::new(false)))
    }
}

impl SessionEnded {
    /// Idempotent; wakes every current and future waiter.
    pub(super) fn mark(&self) {
        self.0.send_replace(true);
    }

    /// Resolves once the session has ended, immediately if it already has.
    pub(super) async fn wait(&self) {
        let mut ended = self.0.subscribe();
        // The sender lives in `self`, so the channel cannot close first.
        let _still_open = ended.wait_for(|ended| *ended).await;
    }
}

/// Fires the hook once, however many session-end signals arrive.
#[derive(Clone)]
pub(super) struct SessionEnd {
    hook: SessionEndHook,
    fired: Arc<AtomicBool>,
}

impl SessionEnd {
    pub(super) fn new(hook: SessionEndHook) -> Self {
        Self {
            hook,
            fired: Arc::new(AtomicBool::new(false)),
        }
    }

    pub(super) fn signal(&self) {
        if !self.fired.swap(true, Ordering::SeqCst) {
            (self.hook)();
        }
    }
}

/// Signals the session end when the wrapped reader reaches end of input or
/// fails. Bytes pass through untouched.
pub(super) struct EndOfInput<R> {
    inner: R,
    end: SessionEnd,
    /// Set only on a clean end of input (#14219), so `serve_streams` can
    /// tell a closed client from a read loop that stopped on a message the
    /// codec refused.
    reached_eof: Arc<AtomicBool>,
}

impl<R> EndOfInput<R> {
    pub(super) fn new(inner: R, end: SessionEnd) -> Self {
        Self {
            inner,
            end,
            reached_eof: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Shared flag that turns true once the wrapped reader reports a clean
    /// end of input. A read error does not set it.
    pub(super) fn eof_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.reached_eof)
    }
}

impl<R: AsyncRead + Unpin> AsyncRead for EndOfInput<R> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let polled = Pin::new(&mut self.inner).poll_read(cx, buf);
        match &polled {
            Poll::Ready(Ok(())) if buf.filled().len() == before && buf.remaining() > 0 => {
                self.reached_eof.store(true, Ordering::SeqCst);
                self.end.signal();
            }
            Poll::Ready(Err(_)) => self.end.signal(),
            _ => {}
        }
        polled
    }
}

#[cfg(test)]
mod tests;
