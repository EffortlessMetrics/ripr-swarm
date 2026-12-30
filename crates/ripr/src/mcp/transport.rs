use super::{
    framing::{FrameRead, FrameReader},
    server::InitializeSessionService,
    writer::FrameWriter,
};
use crate::workspace_status::{WorkspaceState, WorkspaceStatus};
use rmcp::{
    RoleServer, ServiceExt,
    model::{
        ClientJsonRpcMessage, ClientNotification, ClientRequest, CustomRequest, ErrorCode,
        GetExtensions, RequestId, ServerJsonRpcMessage,
    },
    transport::{Transport, async_rw::JsonRpcMessageCodec},
};
use serde_json::json;
use std::{
    io::{Error, Write},
    path::PathBuf,
    sync::{
        Arc, Mutex as StdMutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::{Mutex, Notify},
};
use tokio_util::{bytes::BytesMut, codec::Decoder};

#[derive(Default)]
struct TransportFailure {
    reason: StdMutex<Option<&'static str>>,
    wake: Notify,
}
type Failure = Arc<TransportFailure>;
/// Requests stay admitted until their actual reply frame is flushed.
///
/// Admission is serial with one exception (#15983). A `ripr_refresh` call
/// admitted while nothing else is pending takes the `refresh` slot, and while
/// it runs the transport keeps reading. A request whose answer does not
/// depend on that attempt's outcome ([`Lane::Observer`], and a repeated
/// refresh, which the session refuses `analysis_in_flight`) is admitted one
/// at a time into the `serial` slot. Any other request is held unanswered
/// until the refresh reply is flushed, so a pipelined follower still binds
/// the snapshot that refresh commits. Input is still read behind one held
/// request, so a status poll, `ping` or a cancellation written after it is
/// answered beside the refresh (#17790); reading stops at a second held
/// request. At most two requests are admitted and two replies exist at once,
/// at most two more are held, and only one is an analysis.
#[derive(Default)]
struct Admission {
    slots: StdMutex<AdmissionSlots>,
    wake: Notify,
    /// A malformed `initialize` (one the SDK cannot type) and the message
    /// naming its bad field. The SDK answers it before the handshake with a
    /// generic `_meta` error; the reply for this id says what is actually
    /// wrong instead.
    initialize_hint: StdMutex<Option<(RequestId, String)>>,
}
#[derive(Default)]
struct AdmissionSlots {
    serial: Option<(RequestId, Lane)>,
    refresh: Option<RequestId>,
}
impl Admission {
    fn note_malformed_initialize(&self, id: RequestId, message: String) {
        if let Ok(mut hint) = self.initialize_hint.lock() {
            *hint = Some((id, message));
        }
    }
    /// Rewrites the SDK's pre-handshake `_meta` refusal so it also names the
    /// session lifecycle (or, for a malformed `initialize`, the bad field).
    /// The wire code and id are unchanged. The stored hint is taken only by
    /// the reply for its own request id, so an unrelated refusal cannot
    /// consume it, and any reply for that id (a refusal or not) clears it.
    fn clarify(&self, mut item: ServerJsonRpcMessage) -> ServerJsonRpcMessage {
        let reply_id = match &item {
            ServerJsonRpcMessage::Response(response) => Some(&response.id),
            ServerJsonRpcMessage::Error(error) => error.id.as_ref(),
            _ => None,
        };
        let hint = reply_id.and_then(|reply_id| self.take_initialize_hint(reply_id));
        if let ServerJsonRpcMessage::Error(error) = &mut item
            && error.error.code == ErrorCode::INVALID_PARAMS
            && error.error.message.starts_with(META_REFUSAL_PREFIX)
        {
            error.error.message = match hint {
                Some(message) => message.into(),
                None => format!(
                    "{}; if no session is established yet, send an `initialize` request first (params: protocolVersion, capabilities, clientInfo) then the `notifications/initialized` notification; a session that already uses the inline lifecycle must complete params._meta with the `io.modelcontextprotocol/...` keys",
                    error.error.message
                )
                .into(),
            };
        }
        item
    }
    /// The stored `initialize` hint, removed only when it belongs to `id`.
    fn take_initialize_hint(&self, id: &RequestId) -> Option<String> {
        let mut slot = self.initialize_hint.lock().ok()?;
        if slot
            .as_ref()
            .is_some_and(|(hint_id, _message)| hint_id == id)
        {
            slot.take().map(|(_id, message)| message)
        } else {
            None
        }
    }
    fn slots(&self) -> Result<std::sync::MutexGuard<'_, AdmissionSlots>, Error> {
        self.slots
            .lock()
            .map_err(|_error| Error::other("MCP admission unavailable"))
    }
    /// Input is not read while the serial slot is occupied.
    fn serial_pending(&self) -> Result<bool, Error> {
        self.slots().map(|slots| slots.serial.is_some())
    }
    fn refresh_pending(&self) -> Result<bool, Error> {
        self.slots().map(|slots| slots.refresh.is_some())
    }
    /// Nothing admitted: the point where EOF and an idle signal end the session.
    fn is_idle(&self) -> Result<bool, Error> {
        self.slots()
            .map(|slots| slots.serial.is_none() && slots.refresh.is_none())
    }
    /// The admitted refreshes: the refresh slot and a refresh in the serial
    /// slot (a successor admitted while the previous reply flushes).
    fn admitted_refreshes(&self) -> Vec<RequestId> {
        self.slots()
            .map(|slots| {
                slots
                    .refresh
                    .iter()
                    .cloned()
                    .chain(
                        slots
                            .serial
                            .iter()
                            .filter(|(_, lane)| *lane == Lane::Refresh)
                            .map(|(id, _)| id.clone()),
                    )
                    .collect()
            })
            .unwrap_or_default()
    }
    /// Whether `id` names a request whose reply is still owed.
    fn holds(&self, id: &RequestId) -> Result<bool, Error> {
        self.slots().map(|slots| {
            slots.refresh.as_ref() == Some(id)
                || slots
                    .serial
                    .as_ref()
                    .is_some_and(|(serial_id, _)| serial_id == id)
        })
    }
    fn admit(&self, id: RequestId, lane: Lane) -> Result<(), Error> {
        let mut slots = self.slots()?;
        if slots.serial.is_some() {
            return Err(Error::other("MCP admission already pending"));
        }
        if lane == Lane::Refresh && slots.refresh.is_none() {
            slots.refresh = Some(id);
        } else {
            slots.serial = Some((id, lane));
        }
        Ok(())
    }
    /// Releases the slot `id` holds, if any: its reply frame was flushed, or
    /// the client cancelled it and the SDK will drop the reply.
    fn complete(&self, id: Option<RequestId>) -> Result<(), Error> {
        let mut slots = self.slots()?;
        if id.is_none() {
            return Ok(());
        }
        let mut released = false;
        if slots.serial.as_ref().map(|(serial_id, _)| serial_id) == id.as_ref() {
            slots.serial = None;
            released = true;
        }
        if slots.refresh == id {
            // The client can read a completed refresh reply and send another
            // refresh before the writer finishes its flush. That unmarked
            // successor may now be doing analysis in the serial slot. Move
            // it here so observers and repeated refreshes can reach it.
            slots.refresh = slots
                .serial
                .take_if(|(_, lane)| *lane == Lane::Refresh)
                .map(|(successor, _)| successor);
            released = true;
        }
        if released {
            self.wake.notify_one();
        }
        Ok(())
    }
}
/// The SDK's refusal text for a request that lacks its inline-lifecycle
/// `_meta` (rmcp `missing_request_metadata_error`).
const META_REFUSAL_PREFIX: &str = "request _meta is missing or has malformed required fields";

/// The params an `initialize` request must carry, as every refusal names them.
const INITIALIZE_PARAMS_SHAPE: &str = "`protocolVersion` (string), `capabilities` (object) and `clientInfo` (object with string `name` and `version`)";

/// Names what is wrong with the params of an `initialize` request the SDK
/// could not type, or `None` when no single field explains it.
pub(super) fn describe_malformed_initialize(params: Option<&serde_json::Value>) -> Option<String> {
    let Some(object) = params.and_then(serde_json::Value::as_object) else {
        return Some(format!(
            "invalid params for `initialize`: params must be an object with {INITIALIZE_PARAMS_SHAPE}"
        ));
    };
    let problem = if !object
        .get("protocolVersion")
        .is_some_and(serde_json::Value::is_string)
    {
        "`protocolVersion` is required and must be a string such as \"2025-11-25\""
    } else if !object
        .get("capabilities")
        .is_some_and(serde_json::Value::is_object)
    {
        "`capabilities` is required and must be an object (`{}` when the client has none)"
    } else if !object
        .get("clientInfo")
        .is_some_and(serde_json::Value::is_object)
    {
        "`clientInfo` is required and must be an object with string `name` and `version`"
    } else if !object.get("clientInfo").is_some_and(|info| {
        info.get("name").is_some_and(serde_json::Value::is_string)
            && info
                .get("version")
                .is_some_and(serde_json::Value::is_string)
    }) {
        "`clientInfo` must carry string `name` and `version`"
    } else {
        // The named fields are well formed, so the SDK refused something
        // else (for example a nested `capabilities` member): no single
        // field explains it, and the generic lifecycle text is used.
        return None;
    };
    Some(format!("invalid params for `initialize`: {problem}"))
}

/// How a request relates to a running refresh.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lane {
    /// A `ripr_refresh` call: the one request other input is read beside.
    Refresh,
    /// Answerable while a refresh runs: liveness, the catalog and workspace
    /// status, none of which reads the snapshot that refresh will commit.
    Observer,
    /// Everything else waits for the running refresh, in arrival order.
    Ordered,
}
/// Classified from the SDK-typed request, so the lane and the dispatched
/// handler never disagree. A tool call or catalog request whose raw params
/// were preserved as a custom request is refused quickly and stays ordered.
fn request_lane(request: &ClientRequest) -> Lane {
    use super::protocol::{REFRESH_TOOL_NAME, STATUS_RESOURCE_URI, STATUS_TOOL_NAME};
    match request {
        ClientRequest::CallToolRequest(call) if call.params.name == REFRESH_TOOL_NAME => {
            Lane::Refresh
        }
        ClientRequest::CallToolRequest(call) if call.params.name == STATUS_TOOL_NAME => {
            Lane::Observer
        }
        // The same one-trailing-slash normalization `read_resource` applies.
        ClientRequest::ReadResourceRequest(read)
            if super::gaps::trim_one_trailing_slash(&read.params.uri) == STATUS_RESOURCE_URI =>
        {
            Lane::Observer
        }
        ClientRequest::PingRequest(_)
        | ClientRequest::ListToolsRequest(_)
        | ClientRequest::ListResourcesRequest(_)
        | ClientRequest::ListResourceTemplatesRequest(_) => Lane::Observer,
        _ => Lane::Ordered,
    }
}
/// The id of a request message, `None` for anything else.
fn request_id(message: Option<&ClientJsonRpcMessage>) -> Option<&RequestId> {
    match message {
        Some(ClientJsonRpcMessage::Request(request)) => Some(&request.id),
        _ => None,
    }
}
/// The refresh attempt's cancellation state (#18022): the token the running
/// handler published under its request id, plus the ids of admitted refreshes
/// whose cancel or EOF arrived before their handler published a token.
/// Requests are keyed by id so a late cancel naming a finished refresh never
/// reaches a later one, and a second admitted refresh never wipes an earlier
/// one's recorded cancel.
#[derive(Default)]
pub(super) struct AttemptCancelState {
    pub(super) token: Option<crate::analysis::cancellation::AnalysisCancellationToken>,
    /// The request whose handler published `token`.
    pub(super) running: Option<RequestId>,
    /// Refreshes cancelled before their handler started. Consumed at
    /// publication, removed when the handler exits or the id is admitted
    /// again, and capped so ids whose handler never ran cannot accumulate.
    /// A record outlives its admission: the transport releases a cancelled
    /// request's slot at once, before its handler may have published.
    pub(super) requested: Vec<RequestId>,
    /// Recently exited handlers. A cancel naming one (read while its reply
    /// was still flushing) is not recorded, so such leftovers cannot crowd a
    /// live record out of the cap.
    pub(super) finished: Vec<RequestId>,
}
/// At most two refreshes are admitted at once (refresh and serial slots);
/// the cap leaves room for ids the SDK dropped before their handler ran.
const MAX_RECORDED_CANCELS: usize = 8;
fn push_capped(ids: &mut Vec<RequestId>, id: RequestId) {
    if !ids.contains(&id) {
        if ids.len() >= MAX_RECORDED_CANCELS {
            ids.remove(0);
        }
        ids.push(id);
    }
}
pub(super) type AttemptCancel = Arc<std::sync::Mutex<AttemptCancelState>>;
impl AttemptCancelState {
    /// Publishes the handler's token, honouring a cancel recorded for `id`.
    pub(super) fn publish(
        &mut self,
        id: Option<RequestId>,
        token: crate::analysis::cancellation::AnalysisCancellationToken,
    ) {
        if let Some(id) = &id
            && let Some(position) = self.requested.iter().position(|recorded| recorded == id)
        {
            self.requested.remove(position);
            let _recorded =
                token.cancel(crate::analysis::cancellation::AnalysisAbortKind::Cancelled);
        }
        self.token = Some(token);
        self.running = id;
    }
    /// Ends the claim of the handler for `id` on the state.
    pub(super) fn clear(&mut self, id: Option<&RequestId>) {
        if self.running.as_ref() == id {
            self.token = None;
            self.running = None;
        }
        if let Some(id) = id {
            self.requested.retain(|recorded| recorded != id);
            push_capped(&mut self.finished, id.clone());
        }
    }
    /// Stops the attempt for `id` when its handler is running, otherwise
    /// records the request for its handler to apply at publication, unless
    /// that handler already exited.
    fn request(&mut self, id: &RequestId) {
        if self.running.as_ref() == Some(id) {
            if let Some(token) = &self.token {
                let _recorded =
                    token.cancel(crate::analysis::cancellation::AnalysisAbortKind::Cancelled);
            }
            return;
        }
        if !self.finished.contains(id) {
            push_capped(&mut self.requested, id.clone());
        }
    }
}
/// Stops the refresh `id` through the cancellation a termination signal
/// takes: bounded child waits end, owned process trees are terminated, and
/// the attempt settles as a failed (cancelled) attempt that commits nothing.
/// When its handler has not published a token yet the request is recorded
/// and applied at publication. Callers pass only admitted refresh ids.
fn cancel_refresh(attempt_cancel: &AttemptCancel, id: &RequestId) {
    if let Ok(mut state) = attempt_cancel.lock() {
        state.request(id);
    }
}
/// Input ended: stop the running attempt and every admitted refresh that has
/// not started, since nobody will read their analysis.
fn cancel_on_end_of_input(
    attempt_cancel: &AttemptCancel,
    attempt_running: bool,
    admitted: &[RequestId],
) {
    if let Ok(mut state) = attempt_cancel.lock() {
        if attempt_running && let Some(token) = &state.token {
            let _recorded =
                token.cancel(crate::analysis::cancellation::AnalysisAbortKind::Cancelled);
        }
        for id in admitted {
            state.request(id);
        }
    }
}
/// A newly admitted refresh `id` starts without a leftover request recorded
/// under the same id (a client may reuse the id of a finished request).
fn forget_recorded_cancel(attempt_cancel: &AttemptCancel, id: &RequestId) {
    if let Ok(mut state) = attempt_cancel.lock() {
        state.requested.retain(|recorded| recorded != id);
        state.finished.retain(|finished| finished != id);
    }
}
/// The request a typed `notifications/cancelled` names.
///
/// The SDK drops the reply of a request it cancelled, so no reply frame would
/// ever release that request's slot. Only the SDK-typed notification counts:
/// one whose params do not type (and which the SDK therefore does not act on)
/// releases nothing. Only reachable while a refresh runs or a request is
/// held behind one: input is not read while the serial slot is occupied.
fn cancelled_request_id(notification: &ClientNotification) -> Option<RequestId> {
    match notification {
        ClientNotification::CancelledNotification(cancelled) => cancelled.params.request_id.clone(),
        _ => None,
    }
}
/// Marks a `ripr_refresh` that was admitted while an attempt was running
/// (#15983).
///
/// The handler refuses it `analysis_in_flight` from this mark, not from the
/// session flag alone: the running attempt can commit between this request's
/// admission and its handler, and the repeat must not then start an analysis.
/// The mark follows the server's attempt flag, not the refresh slot: the slot
/// stays occupied until the reply frame is flushed, and a client that has
/// read that reply may already have written its next, legitimate refresh.
#[derive(Clone, Copy)]
pub(super) struct BesideRunningRefresh;
fn record_failure(failure: &Failure, reason: &'static str) {
    if let Ok(mut stored) = failure.reason.lock()
        && stored.is_none()
    {
        *stored = Some(reason);
    }
    // A response send task can fail while the SDK is awaiting receive.
    // Notify retains a permit even if that future is between polls.
    failure.wake.notify_one();
}
/// A termination signal ends an idle session (#14102).
///
/// The server entry turns the first SIGINT or SIGTERM into a flag that a
/// running refresh attempt consumes as its cancellation. With no request
/// admitted nothing else reads that flag: the transport would stay blocked on
/// input, so a single `kill` or Ctrl-C could not stop the server, and the
/// armed flag would cancel whichever refresh came next. The transport
/// therefore treats a still-pending signal observed at its idle point (every
/// earlier reply flushed, no request admitted) as a clean end of input.
///
/// The pair is the server interrupt flag and the wake of a receive blocked on
/// input. An attempt that consumed the signal has already cleared the flag,
/// so that signal never ends the session, and the wake permit it left behind
/// is harmless: the flag alone decides. (A plain pair, so targets without a
/// signal source carry no unconstructed type.)
pub(super) type IdleInterrupt = (Arc<AtomicBool>, Arc<Notify>);
/// Consumes the pending signal, as an attempt's terminal exchange does: the
/// stop request ends this session only. A later `mcp::run` in the same
/// process starts with a clear flag, and the repeated-signal native escape
/// is re-armed by the next signal rather than left armed by this one.
fn take_idle_interrupt(interrupt: Option<&IdleInterrupt>) -> bool {
    interrupt.is_some_and(|(pending, _wake)| pending.swap(false, Ordering::SeqCst))
}
/// Resolves when a signal may be pending; never resolves without a source.
async fn idle_interrupt_wake(interrupt: Option<&IdleInterrupt>) {
    match interrupt {
        Some((_pending, wake)) => wake.notified().await,
        None => std::future::pending().await,
    }
}
struct BoundedTransport<R, W> {
    /// Shared across handshake attempts so bytes already buffered from a
    /// pipelined frame survive a retried handshake (#5267).
    reader: Arc<Mutex<FrameReader<R>>>,
    writer: Arc<Mutex<FrameWriter<W>>>,
    failure: Failure,
    admission: Arc<Admission>,
    pending_protocol_error: Option<Vec<u8>>,
    writer_needs_drain: bool,
    /// A request read while a refresh runs whose answer waits for it.
    held: Option<ClientJsonRpcMessage>,
    /// A second such request. Input is read past one held request, so status,
    /// ping and cancellation still reach the server (#17790); it stops only
    /// once this slot fills, keeping at most two held reads.
    held_next: Option<ClientJsonRpcMessage>,
    /// A frame whose request id still held a slot when it was read. It is
    /// looked at once more after the pending reply flush (#20442).
    recheck: Option<Vec<u8>>,
    /// The serving session's attempt flag (see [`BesideRunningRefresh`]).
    attempt_running: Arc<AtomicBool>,
    /// The running attempt's cancellation (#18022).
    attempt_cancel: AttemptCancel,
    /// Input reached EOF while a request was still admitted. Shared across
    /// handshake attempts like the reader it describes.
    input_closed: Arc<AtomicBool>,
    idle_interrupt: Option<IdleInterrupt>,
}

/// A transport-level protocol error with an explicit null id, pre-encoded
/// through the writer cap. rmcp's `JsonRpcError` omits a missing id, but
/// JSON-RPC requires `"id": null` when the request id is unknown (#5254
/// item 3), so these frames bypass the SDK type.
fn protocol_error_frame(code: i32, message: &str) -> std::io::Result<Vec<u8>> {
    protocol_error_frame_with_id(json!(null), code, message)
}
fn protocol_error_frame_with_id(
    id: serde_json::Value,
    code: i32,
    message: &str,
) -> std::io::Result<Vec<u8>> {
    super::writer::encode(&json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {"code": code, "message": message},
    }))
}
fn carries_id_member(frame: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(frame)
        .ok()
        .and_then(|value| value.as_object().map(|object| object.contains_key("id")))
        .unwrap_or(false)
}
/// The request id of a typed-shape-invalid frame, when it is still readable.
///
/// JSON-RPC 2.0 says the error id is the request's id when it can be
/// detected, and null only otherwise. A frame that is a JSON object with a
/// `method` and a string or integer `id` names its request even when `params`
/// or `_meta` is the wrong shape, so the client can correlate the rejection.
/// The id is echoed verbatim: any JSON integer is accepted, a superset of the
/// SDK's i64 `RequestId` (a u64 above `i64::MAX` is the client's own id).
/// Notifications, null, boolean, float and structured ids stay null.
fn recoverable_request_id(frame: &[u8]) -> Option<serde_json::Value> {
    let value: serde_json::Value = serde_json::from_slice(frame).ok()?;
    let object = value.as_object()?;
    object.get("method")?.as_str()?;
    let id = object.get("id")?;
    let echoable = id.is_string() || id.is_i64() || id.is_u64();
    // An id over the admission bound is never echoed, even in a rejection:
    // the reply would otherwise carry it past the response cap.
    let within_bound = serde_json::to_vec(id)
        .map(|serialized| serialized.len() <= super::MAX_REQUEST_ID_BYTES)
        .unwrap_or(false);
    (echoable && within_bound).then(|| id.clone())
}
/// The error frame for a message the SDK could not type: Parse error with a
/// null id when the bytes are not JSON (including JSON nested past the
/// parser's depth limit), Invalid Request carrying the request id when one is
/// still readable.
fn unreadable_frame_error(frame: &[u8]) -> std::io::Result<Vec<u8>> {
    if serde_json::from_slice::<serde_json::Value>(frame).is_err() {
        return protocol_error_frame(-32700, "Parse error");
    }
    let id = recoverable_request_id(frame);
    let message = id
        .as_ref()
        .and_then(|_id| non_object_params_message(frame))
        .unwrap_or_else(|| "Invalid request".to_owned());
    protocol_error_frame_with_id(id.unwrap_or(serde_json::Value::Null), -32600, &message)
}
/// The fix for a request the SDK refused only because its `params` is not an
/// object (for example an array): the SDK decodes params as a map before any
/// handler sees the request, so neither the initialize hint nor
/// `on_custom_request` can name the shape. Only a valid `"jsonrpc": "2.0"`
/// envelope for one of the methods whose params are required gets the
/// method-specific text; the code and id are those of the generic rejection.
fn non_object_params_message(frame: &[u8]) -> Option<String> {
    let value: serde_json::Value = serde_json::from_slice(frame).ok()?;
    let object = value.as_object()?;
    if object.get("jsonrpc").and_then(serde_json::Value::as_str) != Some("2.0") {
        return None;
    }
    let params = object.get("params")?;
    if params.is_object() {
        return None;
    }
    let method = object.get("method")?.as_str()?;
    let shape = match method {
        "initialize" => INITIALIZE_PARAMS_SHAPE,
        "tools/call" => "`name` (string) and, when present, `arguments` (object)",
        "resources/read" => "`uri` (string)",
        _ => return None,
    };
    Some(format!(
        "invalid request for `{method}`: params must be an object with {shape}"
    ))
}
/// The request id of an over-cap message, read from its retained prefix.
///
/// Only a top-level `"id"` member that is a string or integer and that
/// finishes inside the prefix counts; members are walked in order and skipped
/// structurally, so an `"id"` nested inside `params` or text inside a string
/// is never mistaken for the request id. A prefix cut before the id (or an
/// id past the prefix) yields `None`, and the error keeps the null id.
fn oversized_request_id(prefix: &[u8]) -> Option<serde_json::Value> {
    use serde::de::{Deserializer, IgnoredAny, MapAccess, Visitor};
    use std::{cell::RefCell, fmt};
    struct Members<'a>(&'a RefCell<Option<serde_json::Value>>);
    impl<'de> Visitor<'de> for Members<'_> {
        type Value = ();
        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a JSON object")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
            while let Some(key) = map.next_key::<String>()? {
                if key == "id" {
                    let id: serde_json::Value = map.next_value()?;
                    // Accept the id only once the member after it parses: a
                    // number cut by the prefix end would otherwise read as a
                    // shorter, different id.
                    map.next_key::<IgnoredAny>()?;
                    if id.is_string() || id.is_i64() || id.is_u64() {
                        *self.0.borrow_mut() = Some(id);
                    }
                    return Ok(());
                }
                map.next_value::<IgnoredAny>()?;
            }
            Ok(())
        }
    }
    let found = RefCell::new(None);
    let mut deserializer = serde_json::Deserializer::from_slice(prefix);
    // A truncated prefix always errors after the id is captured or lost;
    // the captured value is the only output that matters.
    let _ = deserializer.deserialize_map(Members(&found));
    found.into_inner()
}
/// The refusal of a request that reuses the id of one still unanswered
/// (#20442). Slots, cancellation and the client's own correlation are all
/// keyed by id, so admitting it would leave one of the two unanswered. The
/// error id is null on purpose: a reply carrying the shared id would settle
/// the request that is still running.
fn duplicate_request_id_error(id: &RequestId) -> std::io::Result<Vec<u8>> {
    protocol_error_frame(
        -32600,
        &format!(
            "request id {} is already in flight; this request was not run. Send it again with a new id: the first request keeps its id and is still answered",
            json!(id)
        ),
    )
}
impl<R, W> BoundedTransport<R, W> {
    /// Whether `id` belongs to a request that is admitted or held.
    fn id_in_flight(&self, id: &RequestId) -> Result<bool, Error> {
        Ok(request_id(self.held.as_ref()) == Some(id)
            || request_id(self.held_next.as_ref()) == Some(id)
            || self.admission.holds(id)?)
    }
}
impl<R: AsyncRead + Unpin + Send, W: AsyncWrite + Unpin + Send + 'static> Transport<RoleServer>
    for BoundedTransport<R, W>
{
    type Error = Error;
    fn send(
        &mut self,
        item: ServerJsonRpcMessage,
    ) -> impl Future<Output = Result<(), Error>> + Send + 'static {
        let writer = self.writer.clone();
        let failure = self.failure.clone();
        let admission = self.admission.clone();
        let item = admission.clarify(item);
        async move {
            let result = async {
                let mut writer = writer.lock().await;
                admission.complete(writer.finish_pending().await?)?;
                writer.queue(&item)?;
                // Retained notification and frame identity survive a dropped send.
                admission.wake.notify_one();
                admission.complete(writer.finish_pending().await?)
            }
            .await;
            if let Err(error) = &result {
                record_failure(&failure, super::writer::failure_reason(error));
            }
            result
        }
    }
    async fn receive(&mut self) -> Option<ClientJsonRpcMessage> {
        loop {
            if self
                .failure
                .reason
                .lock()
                .map_or(true, |reason| reason.is_some())
            {
                return None;
            }
            match self.admission.serial_pending() {
                Err(_) => {
                    record_failure(&self.failure, "MCP admission unavailable");
                    return None;
                }
                Ok(true) => {
                    // Never hold the admission mutex while acquiring the writer.
                    let mut writer = tokio::select! {
                        _ = self.failure.wake.notified() => return None,
                        writer = self.writer.lock() => writer,
                    };
                    if writer.has_pending() {
                        let flushed = tokio::select! {
                            _ = self.failure.wake.notified() => return None,
                            flushed = writer.finish_pending() => flushed,
                        };
                        match flushed.and_then(|id| self.admission.complete(id)) {
                            Ok(()) => continue,
                            Err(error) => {
                                record_failure(
                                    &self.failure,
                                    super::writer::failure_reason(&error),
                                );
                                return None;
                            }
                        }
                    }
                    drop(writer);
                    if self.admission.serial_pending().ok() != Some(true) {
                        continue;
                    }
                    tokio::select! {
                        _ = self.failure.wake.notified() => return None,
                        _ = self.admission.wake.notified() => continue,
                    }
                }
                Ok(false) => {}
            }
            if self.pending_protocol_error.is_some() || self.writer_needs_drain {
                let mut writer = self.writer.lock().await;
                if let Err(error) = writer
                    .finish_pending()
                    .await
                    .and_then(|id| self.admission.complete(id))
                {
                    record_failure(&self.failure, super::writer::failure_reason(&error));
                    return None;
                }
                self.writer_needs_drain = false;
                if let Some(frame) = self.pending_protocol_error.take() {
                    if let Err(error) = writer.queue_raw(frame) {
                        record_failure(&self.failure, super::writer::failure_reason(&error));
                        return None;
                    }
                    self.writer_needs_drain = true;
                    if let Err(error) = writer
                        .finish_pending()
                        .await
                        .and_then(|id| self.admission.complete(id))
                    {
                        record_failure(&self.failure, super::writer::failure_reason(&error));
                        return None;
                    }
                    self.writer_needs_drain = false;
                }
            }
            if self.held.is_none() {
                self.held = self.held_next.take();
            }
            if self.held.is_some() {
                match self.admission.refresh_pending() {
                    // One held read does not stop input (#17790): observers,
                    // a repeated refresh and cancellations written behind it
                    // are still read and answered beside the running refresh.
                    // A second held read fills the bound and stops reading.
                    Ok(true) if self.held_next.is_none() => {}
                    Ok(true) => {
                        tokio::select! {
                            _ = self.failure.wake.notified() => return None,
                            _ = self.admission.wake.notified() => continue,
                        }
                    }
                    Ok(false) => {
                        let message = self.held.take()?;
                        if let ClientJsonRpcMessage::Request(request) = &message
                            && self
                                .admission
                                .admit(request.id.clone(), request_lane(&request.request))
                                .is_err()
                        {
                            record_failure(&self.failure, "MCP admission unavailable");
                            return None;
                        }
                        return Some(message);
                    }
                    Err(_) => {
                        record_failure(&self.failure, "MCP admission unavailable");
                        return None;
                    }
                }
            }
            let idle = match self.admission.is_idle() {
                Ok(idle) => idle,
                Err(_) => {
                    record_failure(&self.failure, "MCP admission unavailable");
                    return None;
                }
            };
            // The idle point: nothing admitted, every earlier reply flushed.
            // A signal still pending here was not consumed by an attempt, so
            // it asks the server itself to stop (#14102). A running refresh
            // is not idle: the signal is that attempt's cancellation.
            if idle && take_idle_interrupt(self.idle_interrupt.as_ref()) {
                return None;
            }
            if self.input_closed.load(Ordering::SeqCst) {
                // EOF arrived while a refresh was running. Its reply is still
                // owed, exactly as when EOF could not be read before the
                // reply was flushed.
                if idle {
                    return None;
                }
                tokio::select! {
                    _ = self.failure.wake.notified() => return None,
                    _ = self.admission.wake.notified() => continue,
                }
            }
            let recheck = self.recheck.take();
            let rechecked = recheck.is_some();
            let read = if let Some(frame) = recheck {
                Ok(FrameRead::Frame(frame))
            } else {
                tokio::select! {
                _ = self.failure.wake.notified() => return None,
                // Re-check the flag from the top: an attempt may have
                // consumed the signal that left this wake behind.
                _ = idle_interrupt_wake(self.idle_interrupt.as_ref()) => continue,
                // The refresh reply was flushed while this read was blocked:
                // return to the top so the idle point is evaluated again.
                _ = self.admission.wake.notified(), if !idle => continue,
                read = async {
                    let mut reader = self.reader.lock().await;
                    reader.read_frame().await
                } => read,
                }
            };
            let frame = match read {
                Ok(FrameRead::Eof) => {
                    self.input_closed.store(true, Ordering::SeqCst);
                    // The reply is still owed, but nobody will read the
                    // analysis: stop it instead of computing past EOF.
                    cancel_on_end_of_input(
                        &self.attempt_cancel,
                        self.attempt_running.load(Ordering::SeqCst),
                        &self.admission.admitted_refreshes(),
                    );
                    continue;
                }
                Ok(FrameRead::Empty) => continue,
                Ok(FrameRead::Oversized(prefix)) => {
                    match protocol_error_frame_with_id(
                        oversized_request_id(&prefix).unwrap_or(serde_json::Value::Null),
                        -32600,
                        &format!(
                            "MCP message exceeds the configured limit of {} bytes; send a smaller message",
                            super::MAX_MESSAGE_BYTES
                        ),
                    ) {
                        Ok(frame) => {
                            self.pending_protocol_error = Some(frame);
                        }
                        Err(error) => {
                            record_failure(&self.failure, super::writer::failure_reason(&error));
                            return None;
                        }
                    }
                    continue;
                }
                Ok(FrameRead::Frame(frame)) => frame,
                Err(_) => {
                    record_failure(&self.failure, "MCP input IO failed");
                    return None;
                }
            };
            // The SDK codec owns typed parsing and compatibility. Framing
            // already enforced the product input bound, including at EOF.
            let mut bytes = BytesMut::from(frame.as_slice());
            match JsonRpcMessageCodec::<ClientJsonRpcMessage>::default().decode_eof(&mut bytes) {
                // A frame with an `id` member is a request, never a
                // notification. The SDK's untagged decode falls back to the
                // notification shape (ignoring `id`) when the id is null or
                // not a string/integer, which dropped the request unanswered.
                Ok(Some(ClientJsonRpcMessage::Notification(_))) if carries_id_member(&frame) => {
                    match unreadable_frame_error(&frame) {
                        Ok(frame) => {
                            self.pending_protocol_error = Some(frame);
                        }
                        Err(error) => {
                            record_failure(&self.failure, super::writer::failure_reason(&error));
                            return None;
                        }
                    }
                }
                Ok(Some(mut message)) => {
                    if let ClientJsonRpcMessage::Request(request) = &message
                        && serde_json::to_vec(&request.id)
                            .map(|id| id.len() > super::MAX_REQUEST_ID_BYTES)
                            .unwrap_or(true)
                    {
                        match protocol_error_frame(
                            -32600,
                            "MCP request id exceeds the configured byte limit",
                        ) {
                            Ok(frame) => self.pending_protocol_error = Some(frame),
                            Err(error) => {
                                record_failure(
                                    &self.failure,
                                    super::writer::failure_reason(&error),
                                );
                                return None;
                            }
                        }
                        continue;
                    }
                    if let Some(id) = request_id(Some(&message)) {
                        let refusal = match self.id_in_flight(id) {
                            Ok(false) => None,
                            // A client can read a reply before its slot is
                            // released. Finish that flush and look again, so
                            // reusing the id of an answered request stays
                            // allowed. The frame is kept in the transport
                            // because the SDK may drop this receive meanwhile.
                            Ok(true) if !rechecked => {
                                self.recheck = Some(frame);
                                self.writer_needs_drain = true;
                                continue;
                            }
                            Ok(true) => Some(duplicate_request_id_error(id)),
                            Err(_) => {
                                record_failure(&self.failure, "MCP admission unavailable");
                                return None;
                            }
                        };
                        match refusal {
                            None => {}
                            Some(Ok(frame)) => {
                                self.pending_protocol_error = Some(frame);
                                continue;
                            }
                            Some(Err(error)) => {
                                record_failure(
                                    &self.failure,
                                    super::writer::failure_reason(&error),
                                );
                                return None;
                            }
                        }
                    }
                    preserve_malformed_request_params(&mut message, &frame);
                    if let ClientJsonRpcMessage::Request(request) = &message
                        && let ClientRequest::CustomRequest(custom) = &request.request
                        && custom.method == "initialize"
                        && let Some(hint) = describe_malformed_initialize(custom.params.as_ref())
                    {
                        self.admission
                            .note_malformed_initialize(request.id.clone(), hint);
                    }
                    let request = match &message {
                        ClientJsonRpcMessage::Request(request) => {
                            Some((request.id.clone(), request_lane(&request.request)))
                        }
                        _ => None,
                    };
                    let admitted = match request {
                        Some((id, mut lane)) => {
                            // One reading for both arms below.
                            let running = self.attempt_running.load(Ordering::SeqCst);
                            match self.admission.refresh_pending() {
                                // A held read keeps its place (#17790): while
                                // one is held, every later request except an
                                // observer, or a refresh refused in flight
                                // beside a running attempt, is held behind it.
                                // That covers a read arriving just after the
                                // refresh reply flushed (the slot is already
                                // free, so it would otherwise overtake), and a
                                // refresh after the attempt ended, which would
                                // otherwise start a successor analysis the held
                                // read then binds.
                                Ok(pending)
                                    if (pending && lane == Lane::Ordered)
                                        || (self.held.is_some()
                                            && lane != Lane::Observer
                                            && !(pending && running && lane == Lane::Refresh)) =>
                                {
                                    if self.held.is_some() {
                                        self.held_next = Some(message);
                                    } else {
                                        self.held = Some(message);
                                    }
                                    continue;
                                }
                                Ok(beside_running) => {
                                    if beside_running
                                        && lane == Lane::Refresh
                                        && running
                                        && let ClientJsonRpcMessage::Request(request) = &mut message
                                    {
                                        request
                                            .request
                                            .extensions_mut()
                                            .insert(BesideRunningRefresh);
                                        // Its handler returns the in-flight refusal.
                                        lane = Lane::Observer;
                                    }
                                    if lane == Lane::Refresh {
                                        forget_recorded_cancel(&self.attempt_cancel, &id);
                                    }
                                    self.admission.admit(id, lane)
                                }
                                Err(error) => Err(error),
                            }
                        }
                        None => match &message {
                            ClientJsonRpcMessage::Notification(notification) => {
                                let cancelled = cancelled_request_id(&notification.notification);
                                // A cancelled held read is never dispatched, so
                                // it gets no reply, as for any cancelled request.
                                if cancelled.is_some() {
                                    if request_id(self.held_next.as_ref()) == cancelled.as_ref() {
                                        self.held_next = None;
                                    }
                                    if request_id(self.held.as_ref()) == cancelled.as_ref() {
                                        self.held = self.held_next.take();
                                    }
                                }
                                // Only the running refresh's own cancellation
                                // stops the analysis (#18022); a cancel naming
                                // any other request leaves it running.
                                let admitted = self.admission.admitted_refreshes();
                                if let Some(id) = &cancelled
                                    && admitted.contains(id)
                                {
                                    cancel_refresh(&self.attempt_cancel, id);
                                }
                                self.admission.complete(cancelled)
                            }
                            _ => Ok(()),
                        },
                    };
                    if admitted.is_err() {
                        record_failure(&self.failure, "MCP admission unavailable");
                        return None;
                    }
                    return Some(message);
                }
                Ok(None) => continue,
                // JSON-RPC 2.0: text that is not JSON is a Parse error
                // (-32700) and anything that is JSON but not a request the
                // SDK can type is an Invalid Request (-32600). Both must be
                // answered: a silent drop leaves the client waiting forever
                // on a request it cannot know was rejected. Classifying by an
                // independent JSON parse (not the codec's error category)
                // keeps SDK id and nesting-limit failures from being ignored.
                Err(_) => match unreadable_frame_error(&frame) {
                    Ok(frame) => {
                        self.pending_protocol_error = Some(frame);
                    }
                    Err(error) => {
                        record_failure(&self.failure, super::writer::failure_reason(&error));
                        return None;
                    }
                },
            }
        }
    }
    async fn close(&mut self) -> Result<(), Error> {
        let result = self.writer.lock().await.close().await;
        if let Err(error) = &result {
            record_failure(&self.failure, super::writer::failure_reason(error));
        }
        result
    }
}

/// The method a malformed `tools/call` travels under from this transport to
/// `on_custom_request` (#20567). From rmcp 3.13 the SDK answers a custom
/// request named `tools/call` itself, before any handler, with a text that
/// does not say what to pass. The transport renames the request and marks it
/// with [`MalformedToolCall`], so it still passes the SDK's lifecycle and
/// metadata checks and the server words the refusal.
pub(super) const MALFORMED_TOOL_CALL_METHOD: &str = "ripr/malformed-tools-call";

/// Set only by this transport on a request it renamed to
/// [`MALFORMED_TOOL_CALL_METHOD`]. A client that sends that method name
/// itself carries no marker and gets Method not found.
#[derive(Clone, Copy, Debug)]
pub(super) struct MalformedToolCall;

fn malformed_tool_call(
    params: Option<serde_json::Value>,
    mut extensions: rmcp::model::Extensions,
) -> CustomRequest {
    let _ = extensions.insert(MalformedToolCall);
    let mut custom = CustomRequest::new(MALFORMED_TOOL_CALL_METHOD, params);
    custom.extensions = extensions;
    custom
}

/// The SDK can erase a wrongly typed catalog cursor or treat a null tool
/// argument object as omission. Keep that raw input available to the existing
/// custom request handler, after ID validation and before normal SDK dispatch.
/// Moving decoded extensions preserves protocol/metadata validation precedence.
fn preserve_malformed_request_params(message: &mut ClientJsonRpcMessage, frame: &[u8]) {
    let ClientJsonRpcMessage::Request(request) = message else {
        return;
    };
    // A `tools/call` the SDK could not type (no `name`, for example) arrives
    // as a custom request under its own method name.
    if let ClientRequest::CustomRequest(custom) = &mut request.request
        && custom.method == "tools/call"
    {
        *custom = malformed_tool_call(custom.params.take(), std::mem::take(&mut custom.extensions));
        return;
    }
    if !matches!(
        &request.request,
        ClientRequest::CallToolRequest(_)
            | ClientRequest::ListToolsRequest(_)
            | ClientRequest::ListPromptsRequest(_)
            | ClientRequest::ListResourcesRequest(_)
            | ClientRequest::ListResourceTemplatesRequest(_)
    ) {
        return;
    }
    let Ok(raw) = serde_json::from_slice::<serde_json::Value>(frame) else {
        return;
    };
    let Some(params) = raw.get("params") else {
        return;
    };
    let malformed = if matches!(&request.request, ClientRequest::CallToolRequest(_)) {
        params
            .get("arguments")
            .is_some_and(|arguments| !arguments.is_object())
    } else {
        params
            .get("cursor")
            .is_some_and(|cursor| !cursor.is_null() && !cursor.is_string())
    };
    if !malformed {
        return;
    }
    let extensions = std::mem::take(request.request.extensions_mut());
    let custom = if matches!(&request.request, ClientRequest::CallToolRequest(_)) {
        malformed_tool_call(Some(params.clone()), extensions)
    } else {
        let mut custom = CustomRequest::new(request.request.method(), Some(params.clone()));
        custom.extensions = extensions;
        custom
    };
    request.request = ClientRequest::CustomRequest(custom);
}

pub(super) async fn serve_stdio(explicit_root: Option<PathBuf>) -> Result<(), String> {
    let (status, analysis_root) = WorkspaceStatus::resolve_with_root(explicit_root);
    if let Some(warning) = startup_warning(&status) {
        // Stdout is protocol-only; an operational failure belongs on stderr.
        // Fallible write: `eprintln!` panics when a stderr write fails, which
        // would abort startup before `serve`. A lost warning is acceptable;
        // the typed `workspace_unavailable` replies still carry the failure.
        let _ = writeln!(std::io::stderr(), "{warning}");
    }
    serve_interruptible(
        tokio::io::stdin(),
        tokio::io::stdout(),
        status,
        analysis_root,
        stdio_idle_interrupt()?,
    )
    .await
}
/// Bind the installed server interrupt flag to an async wake (Unix).
///
/// `None` when the entry installed no interrupts (an embedder that owns its
/// own signal policy): the transport then keeps stdin EOF as its only exit.
/// The streams share signal-hook's handler chain with the flag registration,
/// which runs first, so the flag is already set when a wake is observed.
#[cfg(unix)]
fn stdio_idle_interrupt() -> Result<Option<IdleInterrupt>, String> {
    use tokio::signal::unix::{SignalKind, signal};
    let Some(pending) = crate::cli::interrupt::server_interrupt_flag() else {
        return Ok(None);
    };
    let wake = Arc::new(Notify::new());
    for kind in [SignalKind::interrupt(), SignalKind::terminate()] {
        let mut stream = signal(kind).map_err(|error| {
            format!("observe MCP termination signals: {error}; restart `ripr mcp --stdio`, or report this as a ripr bug with the MCP client and ripr version")
        })?;
        let wake = wake.clone();
        let _forwarder = tokio::spawn(async move {
            while stream.recv().await.is_some() {
                wake.notify_one();
            }
        });
    }
    Ok(Some((pending, wake)))
}
#[cfg(not(unix))]
fn stdio_idle_interrupt() -> Result<Option<IdleInterrupt>, String> {
    Ok(None)
}
/// One operator-facing line when the workspace root did not resolve, so the
/// failure is not visible only as `workspace_unavailable` in tool output.
/// Carries no path: the status document never exposes an absolute path. The
/// reason and next step come from the root owner (`RootErrorCode`), the same
/// wording the `workspace_unavailable` tool replies use (#9895).
fn startup_warning(status: &WorkspaceStatus) -> Option<String> {
    if status.workspace_state != WorkspaceState::Unavailable {
        return None;
    }
    let (code, cause, next) = match status.root.error_code {
        Some(code) => (
            code.as_str(),
            code.cause(status.root.source),
            code.next_step(status.root.source),
        ),
        None => (
            "unknown",
            "the root could not be validated".to_string(),
            "pass `--root <repository>`",
        ),
    };
    Some(format!(
        "ripr mcp: warning: workspace root unavailable ({code}): {cause}; {next}. \
         Tools will fail closed with workspace_unavailable until the server is restarted."
    ))
}
/// The session without a signal source: stdin EOF is its only clean exit.
#[cfg(test)]
pub(super) async fn serve<R, W>(
    reader: R,
    writer: W,
    status: WorkspaceStatus,
    analysis_root: Option<PathBuf>,
) -> Result<(), String>
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    serve_interruptible(reader, writer, status, analysis_root, None).await
}
pub(super) async fn serve_interruptible<R, W>(
    reader: R,
    writer: W,
    status: WorkspaceStatus,
    analysis_root: Option<PathBuf>,
    idle_interrupt: Option<IdleInterrupt>,
) -> Result<(), String>
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let failure: Failure = Arc::new(TransportFailure::default());
    let writer = Arc::new(Mutex::new(FrameWriter::new(writer)));
    let reader = Arc::new(Mutex::new(FrameReader::new(reader)));
    let admission = Arc::new(Admission::default());
    let input_closed = Arc::new(AtomicBool::new(false));
    // A pre-initialize message the SDK refuses (a request without its
    // required `_meta`, or a stray notification) ends one handshake attempt
    // with the typed error already on the wire. ADR 0022's contract is
    // recovery with Invalid Request, not process death (#5267), so the
    // handshake restarts on the same connection; each attempt consumes at
    // least one frame, so the loop always makes progress toward a real
    // initialize, a valid-meta request, or stdin EOF.
    loop {
        let server = InitializeSessionService::new(status.clone(), analysis_root.clone())
            .map_err(|_error| "MCP status projection failed; restart `ripr mcp --stdio`, or report this as a ripr bug with the MCP client and ripr version".to_owned())?;
        let attempt_running = server.attempt_running();
        let attempt_cancel = server.attempt_cancel();
        let transport = BoundedTransport {
            reader: reader.clone(),
            writer: writer.clone(),
            failure: failure.clone(),
            admission: admission.clone(),
            pending_protocol_error: None,
            writer_needs_drain: false,
            held: None,
            held_next: None,
            recheck: None,
            attempt_running,
            attempt_cancel,
            input_closed: input_closed.clone(),
            idle_interrupt: idle_interrupt.clone(),
        };
        let service = match server.serve(transport).await {
            Ok(service) => service,
            Err(error) => {
                let reason = failure
                    .reason
                    .lock()
                    .map_err(|_error| "MCP transport status unavailable; restart `ripr mcp --stdio`, or report this as a ripr bug with the MCP client and ripr version".to_string())?
                    .take();
                if let Some(reason) = reason {
                    return Err(reason.to_string());
                }
                match error {
                    // stdin EOF before initialize is a normal client exit.
                    rmcp::service::ServerInitializeError::ConnectionClosed(_) => return Ok(()),
                    // The violating message is answered; the session lives.
                    rmcp::service::ServerInitializeError::ExpectedInitializeRequest(_) => {
                        continue;
                    }
                    _ => return Err("MCP SDK startup failed; restart `ripr mcp --stdio`, or report this as a ripr bug with the MCP client and ripr version".to_string()),
                }
            }
        };
        service
            .waiting()
            .await
            .map_err(|_error| "MCP SDK service failed; restart `ripr mcp --stdio`, or report this as a ripr bug with the MCP client and ripr version".to_string())?;
        let error = failure
            .reason
            .lock()
            .map_err(|_error| "MCP transport status unavailable; restart `ripr mcp --stdio`, or report this as a ripr bug with the MCP client and ripr version".to_string())?
            .take();
        return match error {
            Some(error) => Err(error.to_string()),
            None => Ok(()),
        };
    }
}

#[cfg(test)]
#[path = "transport_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "wire_panic_tests.rs"]
mod wire_panic_tests;

#[cfg(test)]
#[path = "transport_backpressure_tests.rs"]
mod backpressure_tests;
