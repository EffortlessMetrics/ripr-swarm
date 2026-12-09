#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "lsp"))]
use super::*;
use std::sync::atomic::AtomicUsize;
use tokio::io::AsyncReadExt;

fn counting_end() -> (SessionEnd, Arc<AtomicUsize>) {
    let count = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&count);
    let end = SessionEnd::new(Arc::new(move || {
        seen.fetch_add(1, Ordering::SeqCst);
    }));
    (end, count)
}

/// #16091: a waiter that is already parked when the mark arrives is
/// woken, and a waiter that arrives after it resolves at once. The parked
/// waiter is one future, polled to `Pending` before the mark and awaited
/// after it, so the wake-up is checked without relying on task scheduling.
#[tokio::test]
async fn session_ended_releases_waiters_parked_before_and_after_the_mark() -> Result<(), String> {
    let ended = SessionEnded::default();
    let mut parked = Box::pin(ended.wait());
    let early = tokio::time::timeout(std::time::Duration::from_millis(50), parked.as_mut()).await;
    if early.is_ok() {
        return Err("a session that has not ended must not release waiters".to_string());
    }
    ended.mark();
    ended.mark();
    tokio::time::timeout(std::time::Duration::from_secs(5), parked)
        .await
        .map_err(|_elapsed| "the parked waiter was not released".to_string())?;
    tokio::time::timeout(std::time::Duration::from_secs(5), ended.wait())
        .await
        .map_err(|_elapsed| "a waiter after the mark was not released".to_string())
}

#[test]
fn signal_runs_the_hook_exactly_once() {
    let (end, count) = counting_end();
    end.signal();
    end.clone().signal();
    end.signal();
    assert_eq!(count.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn end_of_input_signals_only_after_the_last_byte() -> Result<(), String> {
    let (end, count) = counting_end();
    let mut reader = EndOfInput::new(&b"abc"[..], end);
    let mut one = [0u8; 2];
    let n = reader.read(&mut one).await.map_err(|e| e.to_string())?;
    assert_eq!(&one[..n], b"ab");
    assert_eq!(count.load(Ordering::SeqCst), 0, "data is not the end");
    let n = reader.read(&mut one).await.map_err(|e| e.to_string())?;
    assert_eq!(&one[..n], b"c");
    assert_eq!(
        count.load(Ordering::SeqCst),
        0,
        "the last bytes are not the end"
    );
    let n = reader.read(&mut one).await.map_err(|e| e.to_string())?;
    assert_eq!(n, 0);
    assert_eq!(count.load(Ordering::SeqCst), 1);
    Ok(())
}

struct FailingReader;

impl AsyncRead for FailingReader {
    fn poll_read(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        _buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Poll::Ready(Err(io::Error::other("broken pipe")))
    }
}

#[tokio::test]
async fn a_read_error_also_ends_the_session() {
    let (end, count) = counting_end();
    let mut reader = EndOfInput::new(FailingReader, end);
    let mut byte = [0u8; 1];
    let failure = reader.read(&mut byte).await;
    assert_eq!(failure.map_err(|e| e.kind()), Err(io::ErrorKind::Other));
    assert_eq!(count.load(Ordering::SeqCst), 1);
}

/// The `exit` notification reaches the hook through the real layer, even
/// though no `shutdown` handler ran; any other method does not.
#[tokio::test]
async fn the_exit_notification_signals_the_session_end() -> Result<(), String> {
    use super::super::{RecordShutdownExit, ShutdownExitOrder};
    use tower::Service;
    use tower_lsp_server::jsonrpc::{Request, Response};

    struct Ignore;
    impl Service<Request> for Ignore {
        type Response = Option<Response>;
        type Error = std::convert::Infallible;
        type Future = std::future::Ready<Result<Option<Response>, Self::Error>>;
        fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }
        fn call(&mut self, _request: Request) -> Self::Future {
            std::future::ready(Ok(None))
        }
    }

    let (end, count) = counting_end();
    let order = ShutdownExitOrder::default().ending_session_with(end);
    let mut layer = RecordShutdownExit::new(Ignore, order);
    for method in ["textDocument/didOpen", "shutdown"] {
        layer
            .call(Request::build(method.to_owned()).finish())
            .await
            .unwrap_or_else(|infallible| match infallible {});
    }
    assert_eq!(count.load(Ordering::SeqCst), 0);
    layer
        .call(Request::build("exit".to_owned()).finish())
        .await
        .unwrap_or_else(|infallible| match infallible {});
    assert_eq!(count.load(Ordering::SeqCst), 1);
    Ok(())
}
