#![cfg(not(ripr_lib_test_skip = "mcp"))]
use super::super::server::McpServer;
use super::*;
use rmcp::model::ErrorData;
use serde_json::{Value, json};
use std::{
    pin::Pin,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    task::{Context, Poll, Waker},
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

#[derive(Default)]
struct OutputGate {
    held: AtomicBool,
    blocked: Notify,
    waker: StdMutex<Option<Waker>>,
}
impl OutputGate {
    fn release(&self) -> Result<(), String> {
        self.held.store(false, Ordering::SeqCst);
        if let Some(waker) = self
            .waker
            .lock()
            .map_err(|_error| "output gate poisoned")?
            .take()
        {
            waker.wake();
        }
        Ok(())
    }
}
struct GatedWriter<W> {
    inner: W,
    gate: Arc<OutputGate>,
}
impl<W: AsyncWrite + Unpin> AsyncWrite for GatedWriter<W> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let this = self.get_mut();
        if this.gate.held.load(Ordering::SeqCst) {
            let Ok(mut waker) = this.gate.waker.lock() else {
                return Poll::Ready(Err(Error::other("test output gate poisoned")));
            };
            *waker = Some(cx.waker().clone());
            if this.gate.held.load(Ordering::SeqCst) {
                this.gate.blocked.notify_one();
                return Poll::Pending;
            }
        }
        Pin::new(&mut this.inner).poll_write(cx, bytes)
    }
    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_flush(cx)
    }
    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_shutdown(cx)
    }
}

/// Count actual transport admissions to the real SDK, not prefetched bytes.
struct ObservedTransport<R, W> {
    inner: BoundedTransport<R, W>,
    requests: Arc<AtomicUsize>,
    admitted: Arc<Notify>,
}
impl<R: AsyncRead + Unpin + Send, W: AsyncWrite + Unpin + Send + 'static> Transport<RoleServer>
    for ObservedTransport<R, W>
{
    type Error = Error;
    fn send(
        &mut self,
        item: ServerJsonRpcMessage,
    ) -> impl Future<Output = Result<(), Error>> + Send + 'static {
        self.inner.send(item)
    }
    async fn receive(&mut self) -> Option<ClientJsonRpcMessage> {
        let message = self.inner.receive().await;
        if matches!(message, Some(ClientJsonRpcMessage::Request(_))) {
            self.requests.fetch_add(1, Ordering::SeqCst);
            self.admitted.notify_one();
        }
        message
    }
    async fn close(&mut self) -> Result<(), Error> {
        self.inner.close().await
    }
}
fn current_meta() -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
        "io.modelcontextprotocol/clientInfo": {"name":"backpressure-test","version":"1"}
    })
}
fn frame(value: Value) -> Result<Vec<u8>, String> {
    let mut bytes = serde_json::to_vec(&value).map_err(|error| error.to_string())?;
    bytes.push(b'\n');
    Ok(bytes)
}
async fn next_reply<R: AsyncRead + Unpin>(reader: &mut BufReader<R>) -> Result<Value, String> {
    let mut bytes = Vec::new();
    let count = tokio::time::timeout(Duration::from_secs(5), reader.read_until(b'\n', &mut bytes))
        .await
        .map_err(|_error| "actual SDK reply deadline")?
        .map_err(|error| error.to_string())?;
    if count == 0 {
        return Err("actual SDK reply stream ended early".into());
    }
    serde_json::from_slice(&bytes).map_err(|error| error.to_string())
}

#[tokio::test]
async fn actual_sdk_held_stdout_preserves_serial_request_admission() -> Result<(), String> {
    const BURST: u64 = 32;
    let (mut input, source) = tokio::io::duplex(64 * 1024);
    let (sink, output) = tokio::io::duplex(64 * 1024);
    let gate = Arc::new(OutputGate::default());
    let requests = Arc::new(AtomicUsize::new(0));
    let admitted = Arc::new(Notify::new());
    let transport = ObservedTransport {
        inner: BoundedTransport {
            reader: Arc::new(Mutex::new(FrameReader::new(source))),
            writer: Arc::new(Mutex::new(FrameWriter::new(GatedWriter {
                inner: sink,
                gate: gate.clone(),
            }))),
            failure: Arc::new(TransportFailure::default()),
            admission: Arc::new(Admission::default()),
            pending_protocol_error: None,
            writer_needs_drain: false,
            held: None,
            held_next: None,
            recheck: None,
            attempt_running: Arc::new(AtomicBool::new(false)),
            attempt_cancel: Default::default(),
            input_closed: Arc::new(AtomicBool::new(false)),
            idle_interrupt: None,
        },
        requests: requests.clone(),
        admitted: admitted.clone(),
    };
    let server = McpServer::new(WorkspaceStatus::resolve_with_root(None).0, None)
        .map_err(|error| error.to_string())?;
    let service_task = tokio::spawn(async move {
        let service = server
            .serve(transport)
            .await
            .map_err(|error| error.to_string())?;
        service.waiting().await.map_err(|error| error.to_string())?;
        Ok::<_, String>(())
    });
    input.write_all(&frame(json!({"jsonrpc":"2.0","id":"discover","method":"server/discover","params":{"_meta":current_meta()}}))?)
        .await.map_err(|error| error.to_string())?;
    let mut output = BufReader::new(output);
    let discovery = next_reply(&mut output).await?;
    if discovery.get("id").and_then(Value::as_str) != Some("discover")
        || discovery.get("result").is_none()
        || requests.load(Ordering::SeqCst) != 1
    {
        service_task.abort();
        return Err("actual SDK discovery did not establish one admitted request".into());
    }
    gate.held.store(true, Ordering::SeqCst);
    let mut burst = Vec::new();
    for id in 0..BURST {
        burst.extend(frame(json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"_meta":current_meta(),"name":"ripr_workspace_status","arguments":{}}}))?);
    }
    input
        .write_all(&burst)
        .await
        .map_err(|error| error.to_string())?;
    tokio::time::timeout(Duration::from_secs(5), gate.blocked.notified())
        .await
        .map_err(|_error| "actual response writer never reached Pending")?;
    // Give queued, nonempty input a bounded opportunity to expose admission
    // beyond the one response whose stdout write has actually suspended.
    let exceeded = tokio::time::timeout(Duration::from_millis(200), async {
        loop {
            if requests.load(Ordering::SeqCst) > 2 {
                break;
            }
            admitted.notified().await;
        }
    })
    .await
    .is_ok();
    let held_admissions = requests.load(Ordering::SeqCst);
    gate.release()?;
    let mut ids = std::collections::BTreeSet::new();
    for _ in 0..BURST {
        let reply = next_reply(&mut output).await?;
        let id = reply
            .get("id")
            .and_then(Value::as_u64)
            .ok_or_else(|| "actual status response omitted its numeric ID".to_string())?;
        if reply.get("result").is_none() || !ids.insert(id) {
            service_task.abort();
            return Err("actual SDK lost or duplicated a status response".into());
        }
    }
    drop(input);
    tokio::time::timeout(Duration::from_secs(5), service_task)
        .await
        .map_err(|_error| "SDK service did not terminate after actual responses and EOF")?
        .map_err(|error| error.to_string())??;
    if ids != (0..BURST).collect() {
        return Err("actual SDK status response IDs differ from the finite input burst".into());
    }
    if exceeded || held_admissions != 2 {
        return Err(format!(
            "held stdout admitted {held_admissions} requests; expected discovery plus one pending response"
        ));
    }
    Ok(())
}

const TWO_REQUESTS: &[u8] = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\",\"params\":{}}\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\",\"params\":{}}\n";

fn direct_transport<W: AsyncWrite + Unpin>(writer: W) -> BoundedTransport<&'static [u8], W> {
    BoundedTransport {
        reader: Arc::new(Mutex::new(FrameReader::new(TWO_REQUESTS))),
        writer: Arc::new(Mutex::new(FrameWriter::new(writer))),
        failure: Arc::new(TransportFailure::default()),
        admission: Arc::new(Admission::default()),
        pending_protocol_error: None,
        writer_needs_drain: false,
        held: None,
        held_next: None,
        recheck: None,
        attempt_running: Arc::new(AtomicBool::new(false)),
        attempt_cancel: Default::default(),
        input_closed: Arc::new(AtomicBool::new(false)),
        idle_interrupt: None,
    }
}
async fn require_request<R, W>(
    transport: &mut BoundedTransport<R, W>,
    id: i64,
) -> Result<(), String>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send + 'static,
{
    // Bounded: a regression that keeps the request unadmitted must end this
    // test, not stall the suite waiting for a reply only the test can send.
    match tokio::time::timeout(Duration::from_secs(5), transport.receive()).await {
        Ok(Some(ClientJsonRpcMessage::Request(request)))
            if request.id == rmcp::model::RequestId::Number(id) =>
        {
            Ok(())
        }
        Ok(_) => Err(format!("actual transport did not admit request {id}")),
        Err(_) => Err(format!("request {id} was not admitted within the deadline")),
    }
}
async fn require_pending<R, W>(transport: &mut BoundedTransport<R, W>) -> Result<(), String>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send + 'static,
{
    use std::{future::Future, future::poll_fn};
    let mut receiving = Box::pin(transport.receive());
    poll_fn(|cx| match receiving.as_mut().poll(cx) {
        Poll::Pending => Poll::Ready(Ok(())),
        Poll::Ready(_) => Poll::Ready(Err("unflushed request admitted additional input".into())),
    })
    .await
}
fn reply(id: i64) -> ServerJsonRpcMessage {
    ServerJsonRpcMessage::error(
        ErrorData::internal_error("admission witness", None),
        Some(rmcp::model::RequestId::Number(id)),
    )
}

#[tokio::test]
async fn cancelled_receive_and_wrong_reply_id_cannot_release_admission() -> Result<(), String> {
    let mut transport = direct_transport(Vec::<u8>::new());
    require_request(&mut transport, 1).await?;
    require_pending(&mut transport).await?;
    let notification: ServerJsonRpcMessage = serde_json::from_value(serde_json::json!({
        "jsonrpc": "2.0",
        "method": "notifications/tools/list_changed"
    }))
    .map_err(|error| error.to_string())?;
    if !matches!(notification, ServerJsonRpcMessage::Notification(_)) {
        return Err("notification admission control did not construct a typed notification".into());
    }
    transport
        .send(notification)
        .await
        .map_err(|error| error.to_string())?;
    require_pending(&mut transport).await?;
    transport
        .send(reply(99))
        .await
        .map_err(|error| error.to_string())?;
    require_pending(&mut transport).await?;
    transport
        .send(reply(1))
        .await
        .map_err(|error| error.to_string())?;
    require_request(&mut transport, 2).await
}

#[tokio::test]
async fn unknown_id_protocol_error_cannot_release_an_admitted_request() -> Result<(), String> {
    let mut transport = direct_transport(Vec::<u8>::new());
    require_request(&mut transport, 1).await?;
    transport
        .send(ServerJsonRpcMessage::error(
            ErrorData::invalid_request("unknown-ID admission witness", None),
            None,
        ))
        .await
        .map_err(|error| error.to_string())?;
    require_pending(&mut transport).await?;
    transport
        .send(reply(1))
        .await
        .map_err(|error| error.to_string())?;
    require_request(&mut transport, 2).await
}

#[tokio::test]
async fn cancelled_partial_response_retains_admission_until_actual_flush() -> Result<(), String> {
    use std::{future::Future, future::poll_fn};
    let (sink, mut output) = tokio::io::duplex(2);
    let mut transport = direct_transport(sink);
    require_request(&mut transport, 1).await?;
    {
        let mut sending = Box::pin(transport.send(reply(1)));
        poll_fn(|cx| match sending.as_mut().poll(cx) {
            Poll::Pending => Poll::Ready(Ok(())),
            Poll::Ready(_) => {
                Poll::Ready(Err("partial response never reached Pending".to_string()))
            }
        })
        .await?;
    }
    require_pending(&mut transport).await?;
    let collector = tokio::spawn(async move {
        use tokio::io::AsyncReadExt;
        let mut bytes = Vec::new();
        output
            .read_to_end(&mut bytes)
            .await
            .map_err(|error| error.to_string())?;
        Ok::<_, String>(bytes)
    });
    tokio::time::timeout(Duration::from_secs(5), require_request(&mut transport, 2))
        .await
        .map_err(|_error| "cancelled partial response did not resume before admission")??;
    transport.close().await.map_err(|error| error.to_string())?;
    let bytes = tokio::time::timeout(Duration::from_secs(5), collector)
        .await
        .map_err(|_error| "partial reply collector exceeded its deadline")?
        .map_err(|error| error.to_string())??;
    let response: Value = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
    if response.get("id").and_then(Value::as_i64) != Some(1)
        || bytes.iter().filter(|byte| **byte == b'\n').count() != 1
    {
        return Err("resumed actual reply was duplicated or lost its original ID".into());
    }
    Ok(())
}

#[tokio::test]
async fn cancelled_flush_retains_admission_after_all_reply_bytes_are_written() -> Result<(), String>
{
    use std::{future::Future, future::poll_fn};
    struct FlushHeldWriter {
        bytes: Vec<u8>,
        gate: Arc<OutputGate>,
    }
    impl AsyncWrite for FlushHeldWriter {
        fn poll_write(
            mut self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            bytes: &[u8],
        ) -> Poll<std::io::Result<usize>> {
            self.bytes.extend_from_slice(bytes);
            Poll::Ready(Ok(bytes.len()))
        }
        fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            if !self.bytes.is_empty() && self.gate.held.load(Ordering::SeqCst) {
                let Ok(mut waker) = self.gate.waker.lock() else {
                    return Poll::Ready(Err(Error::other("test flush gate poisoned")));
                };
                *waker = Some(cx.waker().clone());
                return Poll::Pending;
            }
            Poll::Ready(Ok(()))
        }
        fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            self.poll_flush(cx)
        }
    }
    let gate = Arc::new(OutputGate::default());
    gate.held.store(true, Ordering::SeqCst);
    let mut transport = direct_transport(FlushHeldWriter {
        bytes: Vec::new(),
        gate: gate.clone(),
    });
    require_request(&mut transport, 1).await?;
    {
        let mut sending = Box::pin(transport.send(reply(1)));
        poll_fn(|cx| match sending.as_mut().poll(cx) {
            Poll::Pending => Poll::Ready(Ok(())),
            Poll::Ready(_) => Poll::Ready(Err("reply flush never reached Pending".to_string())),
        })
        .await?;
    }
    let expected =
        super::super::writer::encode_message(&reply(1)).map_err(|error| error.to_string())?;
    {
        let writer = transport.writer.lock().await;
        if writer.output().bytes != expected {
            return Err(
                "flush control did not write the entire actual reply before cancellation".into(),
            );
        }
    }
    require_pending(&mut transport).await?;
    gate.release()?;
    tokio::time::timeout(Duration::from_secs(5), require_request(&mut transport, 2))
        .await
        .map_err(|_error| "cancelled flush did not resume before admission")??;
    let writer = transport.writer.lock().await;
    if writer.output().bytes != expected {
        return Err("cancelled flush duplicated or changed the completed reply frame".into());
    }
    Ok(())
}

#[tokio::test]
async fn fatal_send_wakes_receive_with_an_admitted_request() -> Result<(), String> {
    let mut transport = direct_transport(Vec::<u8>::new());
    require_request(&mut transport, 1).await?;
    let giant = ServerJsonRpcMessage::error(
        ErrorData::internal_error("fatal admission witness", None),
        Some(rmcp::model::RequestId::String(
            "\n".repeat(70 * 1024).into(),
        )),
    );
    let reason = transport
        .send(giant)
        .await
        .err()
        .ok_or_else(|| "giant correlated response unexpectedly fit".to_string())?;
    if reason.to_string() != "MCP output limit" {
        return Err("fatal admitted response lost its bounded reason".into());
    }
    if tokio::time::timeout(Duration::from_secs(5), transport.receive())
        .await
        .map_err(|_error| "fatal output did not release blocked receive for termination")?
        .is_some()
    {
        return Err("fatal output admitted another request".into());
    }
    Ok(())
}

fn refresh_lane_transport(input: &'static [u8]) -> BoundedTransport<&'static [u8], Vec<u8>> {
    BoundedTransport {
        reader: Arc::new(Mutex::new(FrameReader::new(input))),
        // These tests model a refresh whose attempt is running.
        attempt_running: Arc::new(AtomicBool::new(true)),
        attempt_cancel: Default::default(),
        ..direct_transport(Vec::<u8>::new())
    }
}
async fn require_end_of_input<R, W>(transport: &mut BoundedTransport<R, W>) -> Result<(), String>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send + 'static,
{
    match tokio::time::timeout(Duration::from_secs(5), transport.receive()).await {
        Ok(None) => Ok(()),
        Ok(Some(_)) => Err("transport admitted a message after end of input".into()),
        Err(_) => Err("transport did not end at idle end of input".into()),
    }
}

/// #15983: while the only admitted request is a `ripr_refresh` call, input is
/// still read. Status, liveness and a repeated refresh are admitted one at a
/// time; a request that reads the snapshot is held until the refresh reply is
/// flushed, and input is still read past it (#17790).
#[tokio::test]
async fn running_refresh_admits_observers_and_holds_snapshot_readers() -> Result<(), String> {
    let mut transport = refresh_lane_transport(
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"ripr_refresh\",\"arguments\":{}}}\n\
{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"ripr_workspace_status\",\"arguments\":{}}}\n\
{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/call\",\"params\":{\"name\":\"ripr_refresh\",\"arguments\":{}}}\n\
{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"ping\"}\n\
{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"resources/read\",\"params\":{\"uri\":\"ripr://workspace/status\"}}\n\
{\"jsonrpc\":\"2.0\",\"id\":6,\"method\":\"tools/call\",\"params\":{\"name\":\"ripr_list_gaps\",\"arguments\":{}}}\n\
{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"tools/call\",\"params\":{\"name\":\"ripr_workspace_status\",\"arguments\":{}}}\n",
    );
    require_request(&mut transport, 1).await?;
    require_request(&mut transport, 2).await?;
    // One observer at a time: nothing is read until its reply is flushed.
    require_pending(&mut transport).await?;
    transport
        .send(reply(2))
        .await
        .map_err(|error| error.to_string())?;
    // The repeated refresh is an ordinary request, not a second lane, and it
    // carries the mark its handler refuses from.
    match tokio::time::timeout(Duration::from_secs(5), transport.receive()).await {
        Ok(Some(ClientJsonRpcMessage::Request(request)))
            if request.id == rmcp::model::RequestId::Number(3)
                && request
                    .request
                    .extensions()
                    .get::<BesideRunningRefresh>()
                    .is_some() => {}
        _ => return Err("the repeated refresh was not admitted with its mark".into()),
    }
    require_pending(&mut transport).await?;
    transport
        .send(reply(3))
        .await
        .map_err(|error| error.to_string())?;
    require_request(&mut transport, 4).await?;
    transport
        .send(reply(4))
        .await
        .map_err(|error| error.to_string())?;
    require_request(&mut transport, 5).await?;
    transport
        .send(reply(5))
        .await
        .map_err(|error| error.to_string())?;
    // The snapshot reader is held, but input is still read past it (#17790):
    // the status call written behind it is admitted beside the refresh.
    require_request(&mut transport, 7).await?;
    require_pending(&mut transport).await?;
    transport
        .send(reply(7))
        .await
        .map_err(|error| error.to_string())?;
    // EOF follows; the held read still waits for the refresh reply.
    require_pending(&mut transport).await?;
    transport
        .send(reply(1))
        .await
        .map_err(|error| error.to_string())?;
    require_request(&mut transport, 6).await?;
    // With no refresh running, admission is serial again.
    require_pending(&mut transport).await?;
    transport
        .send(reply(6))
        .await
        .map_err(|error| error.to_string())?;
    match tokio::time::timeout(Duration::from_secs(5), transport.receive()).await {
        Ok(None) => Ok(()),
        _ => Err("input did not end once every admitted reply was flushed".into()),
    }
}

/// Without a running refresh nothing opens the second slot: a snapshot read
/// and a status call behind it are admitted strictly one at a time.
#[tokio::test]
async fn only_a_refresh_tool_call_opens_the_second_slot() -> Result<(), String> {
    let mut transport = refresh_lane_transport(
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"ripr_list_gaps\",\"arguments\":{}}}\n\
{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"ripr_workspace_status\",\"arguments\":{}}}\n\
{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/list\",\"params\":{}}\n",
    );
    require_request(&mut transport, 1).await?;
    require_pending(&mut transport).await?;
    transport
        .send(reply(1))
        .await
        .map_err(|error| error.to_string())?;
    require_request(&mut transport, 2).await?;
    require_pending(&mut transport).await
}

/// End of input read while a refresh runs still owes that refresh its reply,
/// as it did when input could not be read before the reply was flushed.
#[tokio::test]
async fn end_of_input_during_a_refresh_waits_for_its_reply() -> Result<(), String> {
    let mut transport = refresh_lane_transport(
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"ripr_refresh\",\"arguments\":{}}}\n",
    );
    require_request(&mut transport, 1).await?;
    require_pending(&mut transport).await?;
    transport
        .send(reply(99))
        .await
        .map_err(|error| error.to_string())?;
    require_pending(&mut transport).await?;
    transport
        .send(reply(1))
        .await
        .map_err(|error| error.to_string())?;
    require_end_of_input(&mut transport).await
}

/// The SDK drops the reply of a cancelled request, so the typed cancellation
/// itself releases the slot; a cancellation naming another id releases nothing.
#[tokio::test]
async fn cancelling_the_running_refresh_releases_its_slot() -> Result<(), String> {
    let mut transport = refresh_lane_transport(
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"ripr_refresh\",\"arguments\":{}}}\n\
{\"jsonrpc\":\"2.0\",\"method\":\"notifications/cancelled\",\"params\":{\"requestId\":7}}\n\
{\"jsonrpc\":\"2.0\",\"method\":\"notifications/cancelled\",\"params\":{\"requestId\":1,\"reason\":\"client timeout\"}}\n",
    );
    require_request(&mut transport, 1).await?;
    if !matches!(
        tokio::time::timeout(Duration::from_secs(5), transport.receive()).await,
        Ok(Some(ClientJsonRpcMessage::Notification(_)))
    ) {
        return Err("unrelated cancellation was not delivered".into());
    }
    if transport
        .admission
        .is_idle()
        .map_err(|error| error.to_string())?
    {
        return Err("a cancellation naming another request released the refresh".into());
    }
    if !matches!(
        tokio::time::timeout(Duration::from_secs(5), transport.receive()).await,
        Ok(Some(ClientJsonRpcMessage::Notification(_)))
    ) {
        return Err("typed cancellation was not delivered".into());
    }
    require_end_of_input(&mut transport).await
}

/// Only the SDK-typed cancellation names a request to release. A frame whose
/// params do not type as a cancellation (the SDK does not act on it) names
/// none, whether the SDK rejects it or carries it as a custom notification.
#[test]
fn untyped_cancellation_names_no_request() -> Result<(), String> {
    let typed: ClientJsonRpcMessage = serde_json::from_str(
        r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1,"reason":"client timeout"}}"#,
    )
    .map_err(|error| error.to_string())?;
    let ClientJsonRpcMessage::Notification(typed) = typed else {
        return Err("typed cancellation did not decode as a notification".into());
    };
    if cancelled_request_id(&typed.notification) != Some(rmcp::model::RequestId::Number(1)) {
        return Err("typed cancellation did not name request 1".into());
    }
    let untyped = serde_json::from_str::<ClientJsonRpcMessage>(
        r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1,"reason":42}}"#,
    );
    match untyped {
        Ok(ClientJsonRpcMessage::Notification(untyped))
            if cancelled_request_id(&untyped.notification).is_some() =>
        {
            Err("an untyped cancellation named a request to release".into())
        }
        _ => Ok(()),
    }
}

/// The refresh slot stays occupied until the reply frame is flushed, and a
/// client that has read that reply may already have written its next refresh.
/// With the attempt over, that refresh is admitted without the refusal mark.
#[tokio::test]
async fn refresh_written_after_the_attempt_ended_is_not_marked() -> Result<(), String> {
    let mut transport = refresh_lane_transport(
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"ripr_refresh\",\"arguments\":{}}}\n\
{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"ripr_refresh\",\"arguments\":{}}}\n",
    );
    require_request(&mut transport, 1).await?;
    transport.attempt_running.store(false, Ordering::SeqCst);
    match tokio::time::timeout(Duration::from_secs(5), transport.receive()).await {
        Ok(Some(ClientJsonRpcMessage::Request(request)))
            if request.id == rmcp::model::RequestId::Number(2)
                && request
                    .request
                    .extensions()
                    .get::<BesideRunningRefresh>()
                    .is_none() =>
        {
            Ok(())
        }
        _ => Err("a refresh written after the attempt ended was marked or not admitted".into()),
    }
}

/// A client can issue its next refresh after reading the first reply, while
/// the transport still owns the first ID. A real successor opens admission
/// for a ping after that flush. A marked repeat must keep the ping behind it.
#[tokio::test]
async fn predecessor_reply_preserves_the_successor_refresh_role() -> Result<(), String> {
    for prior_attempt_running in [false, true] {
        let mut transport = refresh_lane_transport(
            b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"ripr_refresh\",\"arguments\":{}}}\n\
{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"ripr_refresh\",\"arguments\":{}}}\n\
{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"ping\"}\n",
        );
        require_request(&mut transport, 1).await?;
        transport
            .attempt_running
            .store(prior_attempt_running, Ordering::SeqCst);
        let Ok(Some(ClientJsonRpcMessage::Request(second))) =
            tokio::time::timeout(Duration::from_secs(5), transport.receive()).await
        else {
            return Err("successor refresh was not admitted".into());
        };
        assert_eq!(second.id, rmcp::model::RequestId::Number(2));
        assert_eq!(
            second
                .request
                .extensions()
                .get::<BesideRunningRefresh>()
                .is_some(),
            prior_attempt_running,
        );
        require_pending(&mut transport).await?;
        transport.send(reply(1)).await.map_err(|e| e.to_string())?;
        if prior_attempt_running {
            require_pending(&mut transport).await?;
            transport.send(reply(2)).await.map_err(|e| e.to_string())?;
            require_request(&mut transport, 3).await?;
        } else {
            require_request(&mut transport, 3).await?;
            transport.send(reply(2)).await.map_err(|e| e.to_string())?;
            require_pending(&mut transport).await?;
        }
        transport.send(reply(3)).await.map_err(|e| e.to_string())?;
        require_end_of_input(&mut transport).await?;
    }
    Ok(())
}

// #18022: cancellation of the running refresh attempt. These drive the real
// transport against a real cancellation token placed in the shared slot.
const REFRESH_1: &[u8] = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"ripr_refresh\",\"arguments\":{}}}\n";

fn request_id(id: i64) -> rmcp::model::RequestId {
    rmcp::model::RequestId::Number(id)
}
/// Publishes a token as the handler of refresh `id` does.
fn publish_token_for(
    transport: &BoundedTransport<&'static [u8], Vec<u8>>,
    id: i64,
) -> crate::analysis::cancellation::AnalysisCancellationToken {
    let token = crate::analysis::cancellation::AnalysisCancellationToken::new();
    if let Ok(mut state) = transport.attempt_cancel.lock() {
        state.publish(Some(request_id(id)), token.clone());
    }
    token
}
fn publish_token(
    transport: &BoundedTransport<&'static [u8], Vec<u8>>,
) -> crate::analysis::cancellation::AnalysisCancellationToken {
    publish_token_for(transport, 1)
}
fn cancelled(token: &crate::analysis::cancellation::AnalysisCancellationToken) -> bool {
    token.abort_kind() == Some(crate::analysis::cancellation::AnalysisAbortKind::Cancelled)
}
fn request_recorded(transport: &BoundedTransport<&'static [u8], Vec<u8>>) -> bool {
    transport
        .attempt_cancel
        .lock()
        .is_ok_and(|state| !state.requested.is_empty())
}
fn recorded_for(transport: &BoundedTransport<&'static [u8], Vec<u8>>, id: i64) -> bool {
    transport
        .attempt_cancel
        .lock()
        .is_ok_and(|state| state.requested.contains(&request_id(id)))
}
/// Reads until the transport blocks: input is exhausted and a reply is owed.
async fn drain_until_blocked(
    transport: &mut BoundedTransport<&'static [u8], Vec<u8>>,
) -> Result<(), String> {
    match tokio::time::timeout(Duration::from_millis(200), transport.receive()).await {
        Err(_) => Ok(()),
        Ok(_) => Err("transport returned while a reply was still owed".into()),
    }
}
async fn require_notification(
    transport: &mut BoundedTransport<&'static [u8], Vec<u8>>,
) -> Result<(), String> {
    match tokio::time::timeout(Duration::from_secs(5), transport.receive()).await {
        Ok(Some(ClientJsonRpcMessage::Notification(_))) => Ok(()),
        _ => Err("cancellation notification was not delivered".into()),
    }
}

#[tokio::test]
async fn cancel_naming_the_running_refresh_cancels_its_attempt() -> Result<(), String> {
    let mut transport = refresh_lane_transport(
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"ripr_refresh\",\"arguments\":{}}}\n\
{\"jsonrpc\":\"2.0\",\"method\":\"notifications/cancelled\",\"params\":{\"requestId\":1}}\n",
    );
    let token = publish_token(&transport);
    require_request(&mut transport, 1).await?;
    if cancelled(&token) {
        return Err("attempt cancelled before any cancellation arrived".into());
    }
    require_notification(&mut transport).await?;
    if !cancelled(&token) {
        return Err("cancel naming the refresh did not cancel its attempt".into());
    }
    Ok(())
}

#[tokio::test]
async fn cancel_naming_another_request_leaves_the_attempt_running() -> Result<(), String> {
    let mut transport = refresh_lane_transport(
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"ripr_refresh\",\"arguments\":{}}}\n\
{\"jsonrpc\":\"2.0\",\"method\":\"notifications/cancelled\",\"params\":{\"requestId\":7}}\n",
    );
    let token = publish_token(&transport);
    require_request(&mut transport, 1).await?;
    require_notification(&mut transport).await?;
    if cancelled(&token) || request_recorded(&transport) {
        return Err("a cancel naming another request touched the attempt".into());
    }
    Ok(())
}

#[tokio::test]
async fn end_of_input_cancels_the_running_attempt() -> Result<(), String> {
    let mut transport = refresh_lane_transport(REFRESH_1);
    let token = publish_token(&transport);
    require_request(&mut transport, 1).await?;
    drain_until_blocked(&mut transport).await?;
    if !cancelled(&token) {
        return Err("end of input did not cancel the running attempt".into());
    }
    // The reply is still owed and flushes before the session ends.
    transport
        .send(reply(1))
        .await
        .map_err(|error| error.to_string())?;
    require_end_of_input(&mut transport).await
}

#[tokio::test]
async fn end_of_input_with_no_refresh_leaves_a_token_untouched() -> Result<(), String> {
    let mut transport = refresh_lane_transport(b"");
    transport.attempt_running.store(false, Ordering::SeqCst);
    let token = publish_token(&transport);
    require_end_of_input(&mut transport).await?;
    if cancelled(&token) || request_recorded(&transport) {
        return Err("end of input with nothing admitted cancelled or recorded".into());
    }
    Ok(())
}

/// Input read before the handler started: the cancellation is recorded and
/// applies when the handler publishes its token.
#[tokio::test]
async fn end_of_input_before_the_handler_starts_is_sticky() -> Result<(), String> {
    let mut transport = refresh_lane_transport(REFRESH_1);
    transport.attempt_running.store(false, Ordering::SeqCst);
    require_request(&mut transport, 1).await?;
    drain_until_blocked(&mut transport).await?;
    if !request_recorded(&transport) {
        return Err("early end of input was not recorded".into());
    }
    let token = publish_token(&transport);
    if !cancelled(&token) {
        return Err("the published token ignored the recorded cancellation".into());
    }
    if request_recorded(&transport) {
        return Err("publication left the request recorded".into());
    }
    Ok(())
}

/// A cancel recorded for refresh 1 survives the admission of refresh 2 and
/// applies only to refresh 1's handler (#18022 review: an unconditional reset
/// at admission lost it, and an unkeyed flag would cancel refresh 2).
#[tokio::test]
async fn cancel_before_the_handler_starts_is_sticky_but_not_for_the_next_refresh()
-> Result<(), String> {
    let mut transport = refresh_lane_transport(
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"ripr_refresh\",\"arguments\":{}}}\n\
{\"jsonrpc\":\"2.0\",\"method\":\"notifications/cancelled\",\"params\":{\"requestId\":1}}\n\
{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"ripr_refresh\",\"arguments\":{}}}\n",
    );
    transport.attempt_running.store(false, Ordering::SeqCst);
    require_request(&mut transport, 1).await?;
    require_notification(&mut transport).await?;
    if !recorded_for(&transport, 1) {
        return Err("early cancel was not recorded".into());
    }
    require_request(&mut transport, 2).await?;
    if !recorded_for(&transport, 1) {
        return Err("admitting refresh 2 dropped refresh 1's recorded cancel".into());
    }
    if recorded_for(&transport, 2) {
        return Err("the recorded cancel leaked into the next refresh".into());
    }
    if cancelled(&publish_token_for(&transport, 2)) {
        return Err("the next refresh's attempt was cancelled".into());
    }
    if !cancelled(&publish_token_for(&transport, 1)) {
        return Err("refresh 1's handler ignored its recorded cancel".into());
    }
    if request_recorded(&transport) {
        return Err("publication left a cancel recorded".into());
    }
    Ok(())
}

/// A cancel naming a refresh whose handler already exited (its reply not yet
/// flushed) is recorded under that id only, so the next refresh's handler
/// publishes an uncancelled token.
#[test]
fn a_late_cancel_for_a_finished_refresh_never_reaches_the_next_one() {
    let mut state = AttemptCancelState::default();
    let first = crate::analysis::cancellation::AnalysisCancellationToken::new();
    state.publish(Some(request_id(1)), first.clone());
    state.clear(Some(&request_id(1)));
    assert!(state.token.is_none() && state.running.is_none());
    state.request(&request_id(1));
    assert!(
        !cancelled(&first),
        "a cleared attempt's token is not cancelled"
    );
    let second = crate::analysis::cancellation::AnalysisCancellationToken::new();
    state.publish(Some(request_id(2)), second.clone());
    assert!(
        !cancelled(&second),
        "refresh 2 inherited refresh 1's cancel"
    );
    state.request(&request_id(2));
    assert!(
        cancelled(&second),
        "a cancel naming the running refresh stops it"
    );
}

/// A cancel releases the refresh's admission slot at once, so its record must
/// outlive the admission: end of input read after the cancel, before the
/// handler publishes, must not drop it (#18022 review).
#[tokio::test]
async fn a_recorded_cancel_survives_end_of_input_until_its_handler_publishes() -> Result<(), String>
{
    let mut transport = refresh_lane_transport(
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"ripr_refresh\",\"arguments\":{}}}\n\
{\"jsonrpc\":\"2.0\",\"method\":\"notifications/cancelled\",\"params\":{\"requestId\":1}}\n",
    );
    transport.attempt_running.store(false, Ordering::SeqCst);
    require_request(&mut transport, 1).await?;
    require_notification(&mut transport).await?;
    // The cancel released the only slot, so end of input ends the session.
    require_end_of_input(&mut transport).await?;
    if !recorded_for(&transport, 1) {
        return Err("end of input dropped the recorded cancel".into());
    }
    if !cancelled(&publish_token_for(&transport, 1)) {
        return Err("the cancelled refresh's handler ran uncancelled".into());
    }
    Ok(())
}

/// Recorded cancels whose handler never ran stay bounded, a cancel naming a
/// handler that already exited is not recorded, and a re-admitted id starts
/// clean.
#[test]
fn recorded_cancels_are_bounded_and_forgotten_on_readmission() {
    let attempt_cancel = AttemptCancel::default();
    let recorded = |attempt_cancel: &AttemptCancel| {
        attempt_cancel
            .lock()
            .map(|state| state.requested.clone())
            .unwrap_or_default()
    };
    // A late cancel for a refresh whose handler exited records nothing.
    if let Ok(mut state) = attempt_cancel.lock() {
        state.publish(
            Some(request_id(5)),
            crate::analysis::cancellation::AnalysisCancellationToken::new(),
        );
        state.clear(Some(&request_id(5)));
    }
    cancel_refresh(&attempt_cancel, &request_id(5));
    assert!(
        recorded(&attempt_cancel).is_empty(),
        "a cancel for an exited handler was recorded"
    );
    for id in 0..20 {
        cancel_refresh(&attempt_cancel, &request_id(id));
    }
    assert_eq!(recorded(&attempt_cancel).len(), MAX_RECORDED_CANCELS);
    assert!(recorded(&attempt_cancel).contains(&request_id(19)));
    forget_recorded_cancel(&attempt_cancel, &request_id(19));
    assert!(
        !recorded(&attempt_cancel).contains(&request_id(19)),
        "re-admission forgets its own id"
    );
    // A re-admitted id whose earlier handler exited is recordable again.
    forget_recorded_cancel(&attempt_cancel, &request_id(5));
    cancel_refresh(&attempt_cancel, &request_id(5));
    assert!(recorded(&attempt_cancel).contains(&request_id(5)));
}
