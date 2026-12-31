//! LSP lifecycle conformance tests against the real `ripr lsp --stdio`
//! binary (issue #2030).
//!
//! These tests spawn the actual server process and speak JSON-RPC over
//! stdio with `Content-Length` framing, pinning the standard LSP lifecycle:
//!
//! 1. requests before `initialize` fail with `-32002` (server not initialized);
//! 2. `initialize` is accepted exactly once (a duplicate fails `-32600`);
//! 3. the `initialized` notification completes the handshake (and cannot
//!    substitute for `initialize`);
//! 4. normal requests are answered after the handshake;
//! 5. `shutdown` returns a `null` result and transitions state;
//! 6. requests after `shutdown` fail `-32600` (InvalidRequest per LSP);
//! 7. the `exit` notification terminates the process;
//! 8. stdin EOF / malformed frames do not hang the server, and a refused
//!    well-framed body is answered without ending the session (#14219);
//! 9. transport/typed-payload bounds stay bounded under adversarial input
//!    (issue #2034);
//! 10. `ripr.collectContext` / `ripr.collectEvidenceContext` with a missing
//!     or non-object first argument return JSON-RPC `-32602` InvalidParams
//!     naming the accepted object shape, never silent `result: null`
//!     (issue #4358);
//! 11. the compatibility-command journey (`initialize` → server-executed
//!     collect commands → `shutdown`/`exit`) runs over the real wire and
//!     emits a bounded receipt (issue #1930).
//! 12. `ripr/listActionableItems` answers the honest `no_snapshot` shape
//!     before refresh and the `actionable_items` envelope echoing the
//!     refreshed snapshot after it (issue #7146).
//!
//! Named limitations (verified against tower-lsp-server 0.23, the transport
//! stack in `crates/ripr/src/lsp.rs`):
//!
//! - `InitializeParams.processId` is still not monitored; the Unix parent-death
//!   watchdog (#12575) observes launcher reparenting via `parent_id()` when
//!   stdio stays open, not the LSP `processId` field.
//!   `initialize_accepts_client_process_id_without_monitoring` documents the
//!   accepted-but-unmonitored `processId` behavior. Windows has no safe
//!   parent-PID probe yet (#12575).
//! - LSP §exit says a server that receives `exit` without a prior `shutdown`
//!   "should exit with an error code". tower-lsp-server treats `exit` as an
//!   unconditional stop, so `ripr lsp` records the wire order itself and
//!   exits 2 when `exit` arrives without a prior `shutdown` request
//!   (`exit_without_shutdown_exits_nonzero`, #5249). `shutdown` then `exit`
//!   still exits 0, as do stdin EOF and malformed-frame termination, which
//!   never set the exit flag.
//!
//! Every spawned server is terminated and reaped by `LspSession::drop`, so a
//! failing test cannot orphan a process that would hold a file lock on the
//! binary and break later builds.

#[cfg(feature = "lang-rust")]
#[path = "lsp_lifecycle/gap_corpus_currentness.rs"]
mod gap_corpus_currentness;

#[path = "lsp_lifecycle/configuration_permutation.rs"]
mod configuration_permutation;

#[cfg(feature = "lang-rust")]
#[path = "lsp_lifecycle/workspace_folder_reselection.rs"]
mod workspace_folder_reselection;

#[path = "common/printed_words.rs"]
mod printed_words;

#[cfg(any(feature = "lang-typescript", feature = "lang-rust"))]
#[path = "common/mod.rs"]
mod common;
#[cfg(feature = "lang-typescript")]
#[path = "support/typescript_related_rows.rs"]
mod typescript_related_rows;

#[cfg(feature = "lang-typescript")]
#[test]
fn typescript_rows_reach_diagnostic_data_and_related_information() -> Result<(), String> {
    let dir = typescript_related_rows::workspace(false)?;
    let root = dir.path();
    let findings = typescript_related_rows::findings(root)?;
    let mut session = LspSession::spawn()?;
    let initialize = session.request("initialize", serde_json::json!({
        "processId": null,
        "rootUri": editor_file_uri(root)?,
        "initializationOptions": { "baseRef": "HEAD", "checkMode": "instant", "diagnosticProfile": "full" },
        "capabilities": {"textDocument":{"publishDiagnostics":{"relatedInformation":true}}}
    }))?;
    expect_result(&initialize, "initialize")?;
    session.notify("initialized", Some(serde_json::json!({})))?;
    let refresh_id = fire(
        &mut session,
        "workspace/executeCommand",
        serde_json::json!({"command": "ripr.refresh", "arguments": []}),
    )?;
    let deadline = Instant::now() + ANALYSIS_TIMEOUT;
    let mut diagnostics = Vec::new();
    let mut refreshed = false;
    while !refreshed
        || !findings.iter().all(|f| {
            diagnostics
                .iter()
                .any(|d: &serde_json::Value| d["data"]["finding_id"] == f["id"])
        })
    {
        let message = session.await_message(deadline, "TypeScript refresh")?;
        if message.get("id").and_then(serde_json::Value::as_u64) == Some(refresh_id) {
            expect_result(&message, "ripr.refresh")?;
            refreshed = true;
            continue;
        }
        if message["method"] == "textDocument/publishDiagnostics"
            && let Some(published) = message
                .pointer("/params/diagnostics")
                .and_then(serde_json::Value::as_array)
        {
            diagnostics.extend_from_slice(published);
        }
    }
    for finding in findings {
        let diagnostic = diagnostics
            .iter()
            .find(|d| d["data"]["finding_id"] == finding["id"])
            .ok_or_else(|| format!("no diagnostic for {}", finding["id"]))?;
        assert_eq!(
            diagnostic["data"]["classification"],
            finding["classification"]
        );
        // These singleton preview findings carry rows in the context packet
        // and reasons in related information. There is no canonical group.
        let response = session.request(
            "workspace/executeCommand",
            serde_json::json!({
                "command": "ripr.collectContext",
                "arguments": [{"finding_id": diagnostic["data"]["finding_id"]}]
            }),
        )?;
        let packet = expect_result(&response, "ripr.collectContext")?;
        typescript_related_rows::verify_rows(&finding["related_tests"], &packet["related_tests"])?;
        let related = diagnostic["relatedInformation"]
            .as_array()
            .ok_or("no related information")?;
        for row in finding["related_tests"]
            .as_array()
            .ok_or("no related tests")?
        {
            let name = row["name"].as_str().ok_or("no test name")?;
            let starting_with = |prefix: String| {
                related.iter().find(|i| {
                    i["message"]
                        .as_str()
                        .is_some_and(|message| message.starts_with(&prefix))
                })
            };
            let item = starting_with(format!("Related test `{name}` "));
            if let Some(why) = row["why"].as_str() {
                // The test named as the fix site carries its reason there
                // instead of in a second row.
                let item = item
                    .or_else(|| starting_with(format!("Fix site: related test `{name}` ")))
                    .ok_or_else(|| format!("no related information for {name}: {related:?}"))?;
                assert!(
                    item["message"].as_str().is_some_and(|s| s.ends_with(why)),
                    "{item}"
                );
                let file = row["file"].as_str().ok_or("no file")?;
                assert!(
                    item["location"]["uri"]
                        .as_str()
                        .and_then(editor_uri_path)
                        .is_some_and(|path| path.ends_with(file)),
                    "{item}"
                );
                assert_eq!(
                    item["location"]["range"]["start"]["line"],
                    row["line"].as_u64().ok_or("no line")? - 1
                );
            } else {
                assert!(item.is_none(), "{item:?}");
            }
        }
    }
    shutdown_exit_and_wait(&mut session)
}

use std::fs;
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Generous per-read budget so a hung server fails fast with a clear
/// message instead of blocking CI; far above healthy response latency.
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(15);
/// Extended budget for requests that trigger a full workspace analysis
/// (e.g. `ripr.refresh`). On Windows, NTFS I/O and process spawn latency
/// can push analysis past the standard 15s budget (#2495). Measured at
/// ~62s on a warm Windows cache; 90s gives headroom for cold-cache runs.
const ANALYSIS_TIMEOUT: Duration = Duration::from_secs(90);
/// Budget for the process to terminate after `exit`/EOF.
const EXIT_TIMEOUT: Duration = Duration::from_secs(15);

const SERVER_NOT_INITIALIZED: i64 = -32002;
const INVALID_REQUEST: i64 = -32600;
const PARSE_ERROR: i64 = -32700;

/// Events forwarded by the stdout reader thread. `Failed` carries a framing
/// or JSON error observed on the wire; channel disconnect signals EOF.
enum WireEvent {
    Message(serde_json::Value),
    Failed(String),
}

/// Incremental `Content-Length` frame decoder for the server's stdout.
struct FrameReader<R> {
    inner: R,
    buffer: Vec<u8>,
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn parse_content_length(headers: &str) -> Result<usize, String> {
    const NAME: &str = "Content-Length:";
    for line in headers.split("\r\n") {
        if let Some(value) = line
            .get(..NAME.len())
            .filter(|name| name.eq_ignore_ascii_case(NAME))
            .and_then(|_| line.get(NAME.len()..))
        {
            return value
                .trim()
                .parse::<usize>()
                .map_err(|err| format!("invalid Content-Length in {headers:?}: {err}"));
        }
    }
    Err(format!("missing Content-Length header in {headers:?}"))
}

impl<R: Read> FrameReader<R> {
    fn read_message(&mut self) -> Result<Option<serde_json::Value>, String> {
        loop {
            if let Some(header_end) = find_subslice(&self.buffer, b"\r\n\r\n") {
                let headers = std::str::from_utf8(&self.buffer[..header_end])
                    .map_err(|err| format!("frame headers are not UTF-8: {err}"))?;
                let content_length = parse_content_length(headers)?;
                let frame_len = header_end + 4 + content_length;
                if self.buffer.len() >= frame_len {
                    let body = self.buffer[header_end + 4..frame_len].to_vec();
                    self.buffer.drain(..frame_len);
                    let text = String::from_utf8(body)
                        .map_err(|err| format!("frame body is not UTF-8: {err}"))?;
                    let value = serde_json::from_str(&text)
                        .map_err(|err| format!("frame body is not JSON: {err}; body: {text}"))?;
                    return Ok(Some(value));
                }
            }
            let mut chunk = [0_u8; 4096];
            let read = self
                .inner
                .read(&mut chunk)
                .map_err(|err| format!("reading server stdout: {err}"))?;
            if read == 0 {
                if self.buffer.is_empty() {
                    return Ok(None);
                }
                return Err(format!(
                    "server stdout hit EOF mid-frame with {} buffered byte(s)",
                    self.buffer.len()
                ));
            }
            self.buffer.extend_from_slice(&chunk[..read]);
        }
    }
}

/// A live `ripr lsp --stdio` process plus its framed stdout stream.
/// Dropping kills and reaps the child so tests never orphan a server.
struct LspSession {
    child: Child,
    stdin: Option<ChildStdin>,
    events: Receiver<WireEvent>,
    next_id: u64,
    /// Reply `null` to every server-to-client request as it is read, the way
    /// an editor acknowledges `client/registerCapability`. Off by default:
    /// most cases model a client that never answers.
    answer_server_requests: bool,
}

impl LspSession {
    fn spawn() -> Result<Self, String> {
        Self::spawn_with_env(&[])
    }

    /// Same stdio server as [`Self::spawn`], with extra child environment.
    /// Existing callers, including `gap_corpus_currentness`, keep using
    /// [`Self::spawn`] so this helper does not ripple into that module.
    fn spawn_with_env(env: &[(&str, &str)]) -> Result<Self, String> {
        let binary = env!("CARGO_BIN_EXE_ripr");
        let mut command = Command::new(binary);
        command
            .args(["lsp", "--stdio"])
            // Cases already run in parallel. Keep a real multi-thread runtime
            // without multiplying host-sized or inherited scheduler pools.
            .env("TOKIO_WORKER_THREADS", "2");
        for (key, value) in env {
            command.env(key, value);
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // Tracing output is not part of the wire contract; dropping
            // stderr also removes any chance of a full pipe stalling the
            // server under test.
            .stderr(Stdio::null())
            .spawn()
            .map_err(|err| format!("failed to spawn `{binary} lsp --stdio`: {err}"))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "spawned server is missing a stdin pipe".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "spawned server is missing a stdout pipe".to_string())?;
        let (sender, events) = sync_channel(64);
        std::thread::spawn(move || {
            let mut reader = FrameReader {
                inner: stdout,
                buffer: Vec::new(),
            };
            loop {
                match reader.read_message() {
                    Ok(Some(value)) => {
                        if sender.send(WireEvent::Message(value)).is_err() {
                            break;
                        }
                    }
                    Ok(None) => break,
                    Err(err) => {
                        let _ = sender.send(WireEvent::Failed(err));
                        break;
                    }
                }
            }
        });
        Ok(Self {
            child,
            stdin: Some(stdin),
            events,
            next_id: 1,
            answer_server_requests: false,
        })
    }

    fn send_frame(&mut self, body: &[u8]) -> Result<(), String> {
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| "stdin is already closed".to_string())?;
        let header = format!("Content-Length: {}\r\n\r\n", body.len());
        stdin
            .write_all(header.as_bytes())
            .and_then(|()| stdin.write_all(body))
            .and_then(|()| stdin.flush())
            .map_err(|err| format!("writing frame to server stdin: {err}"))
    }

    fn send_raw(&mut self, bytes: &[u8]) -> Result<(), String> {
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| "stdin is already closed".to_string())?;
        stdin
            .write_all(bytes)
            .and_then(|()| stdin.flush())
            .map_err(|err| format!("writing raw bytes to server stdin: {err}"))
    }

    fn request(
        &mut self,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        self.request_with_timeout(method, params, RESPONSE_TIMEOUT)
    }

    /// Like [`request`](Self::request) but with an explicit timeout for
    /// requests that trigger heavier work (e.g. full-workspace analysis).
    fn request_with_timeout(
        &mut self,
        method: &str,
        params: serde_json::Value,
        timeout: Duration,
    ) -> Result<serde_json::Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let message = serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        self.send_frame(message.to_string().as_bytes())?;
        self.await_response(id, timeout)
    }

    fn notify(&mut self, method: &str, params: Option<serde_json::Value>) -> Result<(), String> {
        let mut message = serde_json::json!({
            "jsonrpc": "2.0",
            "method": method,
        });
        if let Some(params) = params {
            message["params"] = params;
        }
        self.send_frame(message.to_string().as_bytes())
    }

    /// Returns the response correlated to `id`, skipping server-to-client
    /// notifications. Any other response id is a protocol violation and
    /// fails the test with the offending message captured.
    fn await_response(&mut self, id: u64, timeout: Duration) -> Result<serde_json::Value, String> {
        let deadline = Instant::now() + timeout;
        loop {
            let message = self.await_message(deadline, &format!("response id {id}"))?;
            let is_response = message.get("result").is_some() || message.get("error").is_some();
            if !is_response {
                continue;
            }
            if message.get("id").and_then(serde_json::Value::as_u64) == Some(id) {
                return Ok(message);
            }
            return Err(format!(
                "protocol violation: received response with id {:?} while awaiting id {id}: {message}",
                message.get("id")
            ));
        }
    }

    /// Returns the next message of any kind before `deadline`.
    fn await_message(
        &mut self,
        deadline: Instant,
        waiting_for: &str,
    ) -> Result<serde_json::Value, String> {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or_else(|| format!("timed out waiting {RESPONSE_TIMEOUT:?} for {waiting_for}"))?;
        match self.events.recv_timeout(remaining) {
            Ok(WireEvent::Message(message)) => {
                if self.answer_server_requests
                    && message.get("method").is_some()
                    && let Some(id) = message.get("id")
                {
                    let reply = serde_json::json!({"jsonrpc": "2.0", "id": id, "result": null});
                    self.send_frame(reply.to_string().as_bytes())?;
                }
                Ok(message)
            }
            Ok(WireEvent::Failed(err)) => Err(format!(
                "stdout framing failed while awaiting {waiting_for}: {err}"
            )),
            Err(RecvTimeoutError::Timeout) => Err(format!("timed out waiting for {waiting_for}")),
            Err(RecvTimeoutError::Disconnected) => Err(format!(
                "server closed stdout (EOF or exit) while awaiting {waiting_for}"
            )),
        }
    }

    fn close_stdin(&mut self) {
        self.stdin.take();
    }

    fn wait_exit(&mut self, timeout: Duration) -> Result<ExitStatus, String> {
        let deadline = Instant::now() + timeout;
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => return Ok(status),
                Ok(None) => {
                    if Instant::now() >= deadline {
                        return Err(format!(
                            "ripr lsp did not exit within {timeout:?} (terminated by Drop)"
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(err) => return Err(format!("try_wait on server process failed: {err}")),
            }
        }
    }
}

impl Drop for LspSession {
    fn drop(&mut self) {
        // Closing stdin lets the server exit on its own; give an exiting
        // instrumented process time to finish writing its coverage profile
        // before the owned kill, which would otherwise truncate it (#4978).
        self.stdin = None;
        let grace = Instant::now() + Duration::from_secs(2);
        while matches!(self.child.try_wait(), Ok(None)) && Instant::now() < grace {
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn initialize_params() -> serde_json::Value {
    serde_json::json!({
        "processId": null,
        "rootUri": null,
        "capabilities": {},
    })
}

fn hover_params() -> serde_json::Value {
    serde_json::json!({
        "textDocument": { "uri": "file:///ripr-lsp-lifecycle/nonexistent.rs" },
        "position": { "line": 0, "character": 0 },
    })
}

fn expect_result<'a>(
    response: &'a serde_json::Value,
    method: &str,
) -> Result<&'a serde_json::Value, String> {
    response
        .get("result")
        .ok_or_else(|| format!("expected a result for `{method}`, got: {response}"))
}

fn expect_error(response: &serde_json::Value, method: &str, code: i64) -> Result<(), String> {
    let actual = response
        .pointer("/error/code")
        .and_then(serde_json::Value::as_i64);
    if actual == Some(code) {
        return Ok(());
    }
    Err(format!(
        "expected `{method}` to fail with error code {code}, got: {response}"
    ))
}

/// JSON-RPC 2.0 error object: `error` present, `result` absent. A silent
/// `result: null` success (the #4358 hole) fails this check even when the
/// body otherwise looks empty.
fn expect_typed_invalid_params_naming(
    response: &serde_json::Value,
    case: &str,
    expected_fragments: &[&str],
) -> Result<(), String> {
    if response.get("result").is_some() {
        return Err(format!(
            "{case}: must be a JSON-RPC error without `result` (not silent null): {response}"
        ));
    }
    expect_error(response, case, INVALID_PARAMS)?;
    let message = response
        .pointer("/error/message")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| format!("{case}: InvalidParams must carry a message: {response}"))?;
    for fragment in expected_fragments {
        if !message.contains(fragment) {
            return Err(format!(
                "{case}: error message must contain `{fragment}`: {message}"
            ));
        }
    }
    Ok(())
}

/// Full handshake: `initialize` request + `initialized` notification.
fn handshake(session: &mut LspSession) -> Result<(), String> {
    let response = session.request("initialize", initialize_params())?;
    expect_result(&response, "initialize")?;
    session.notify("initialized", Some(serde_json::json!({})))
}

/// Sends a request frame without awaiting its response (load generation).
/// Allocates the id from the session sequence so it cannot collide with a
/// later `request()` call; returns the id used.
fn fire(session: &mut LspSession, method: &str, params: serde_json::Value) -> Result<u64, String> {
    let id = session.next_id;
    session.next_id += 1;
    let message = serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
    });
    session.send_frame(message.to_string().as_bytes())?;
    Ok(id)
}

/// Collects the responses for `ids` in any arrival order, failing on a stray
/// response id (protocol violation) or timeout.
fn collect_responses(
    session: &mut LspSession,
    ids: &[u64],
    timeout: Duration,
) -> Result<Vec<serde_json::Value>, String> {
    let deadline = Instant::now() + timeout;
    let mut collected: Vec<serde_json::Value> = Vec::new();
    while collected.len() < ids.len() {
        let message = session.await_message(deadline, "queued responses")?;
        let is_response = message.get("result").is_some() || message.get("error").is_some();
        if !is_response {
            continue;
        }
        let id = message.get("id").and_then(serde_json::Value::as_u64);
        match id {
            Some(id) if ids.contains(&id) => collected.push(message),
            other => {
                return Err(format!(
                    "protocol violation: stray response id {other:?} while collecting {} responses",
                    ids.len()
                ));
            }
        }
    }
    Ok(collected)
}

/// Orderly termination: `shutdown` request, then `exit`, requiring exit code
/// 0 within the budget. Bare `exit` exits 2 per LSP §exit (#5249), so every
/// test that wants a clean stop goes through this helper; the shutdown
/// response itself is ignored because callers that already shut down (or
/// never initialized) get a benign `-32600`/`-32002` there, which does not
/// affect the exit order the server records.
fn shutdown_exit_and_wait(session: &mut LspSession) -> Result<(), String> {
    let _ = session.request("shutdown", serde_json::Value::Null)?;
    session.notify("exit", None)?;
    let status = session.wait_exit(EXIT_TIMEOUT)?;
    if status.success() {
        return Ok(());
    }
    Err(format!(
        "expected exit code 0 after `shutdown` then `exit`, got: {status}"
    ))
}

// ── 1. Pre-initialize request handling ──

#[test]
fn request_before_initialize_fails_server_not_initialized() -> Result<(), String> {
    let mut session = LspSession::spawn()?;
    let response = session.request("textDocument/hover", hover_params())?;
    expect_error(&response, "textDocument/hover", SERVER_NOT_INITIALIZED)?;
    // The rejection must not poison the server: a proper handshake still works.
    handshake(&mut session)?;
    shutdown_exit_and_wait(&mut session)
}

#[test]
fn shutdown_before_initialize_fails_server_not_initialized() -> Result<(), String> {
    let mut session = LspSession::spawn()?;
    let response = session.request("shutdown", serde_json::Value::Null)?;
    expect_error(&response, "shutdown", SERVER_NOT_INITIALIZED)?;
    handshake(&mut session)?;
    shutdown_exit_and_wait(&mut session)
}

// ── Shutdown clears pushed diagnostics (#5202) ──

/// Grace window after a `shutdown` response for trailing
/// `textDocument/publishDiagnostics` notifications. The server queues the
/// clear-all publishes before answering `shutdown`, but the response frame
/// may win the race to the test's reader thread.
const SHUTDOWN_DRAIN_GRACE: Duration = Duration::from_secs(3);

/// Drain `textDocument/publishDiagnostics` notifications until the response
/// with `id` arrives, then keep draining through a grace window so
/// publishes queued just before the response are still observed. Returns
/// the collected `(uri, diagnostic count)` pairs plus the response.
fn collect_publishes_until_response(
    session: &mut LspSession,
    id: u64,
    what: &str,
) -> Result<(Vec<(String, usize)>, serde_json::Value), String> {
    let deadline = Instant::now() + ANALYSIS_TIMEOUT;
    let mut published: Vec<(String, usize)> = Vec::new();
    let mut record = |message: &serde_json::Value| {
        if message.get("method").and_then(serde_json::Value::as_str)
            == Some("textDocument/publishDiagnostics")
        {
            let uri = message
                .pointer("/params/uri")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string();
            let count = message
                .pointer("/params/diagnostics")
                .and_then(serde_json::Value::as_array)
                .map_or(0, Vec::len);
            published.push((uri, count));
        }
    };
    let response = loop {
        let message = session.await_message(deadline, what)?;
        record(&message);
        // Match responses only: a server-to-client request (its own id
        // space) with a colliding id must not end the loop early, or the
        // caller fails on a non-response and skips earlier notifications.
        let is_response = message.get("result").is_some() || message.get("error").is_some();
        if is_response && message.get("id").and_then(serde_json::Value::as_u64) == Some(id) {
            break message;
        }
    };
    let grace_deadline = Instant::now() + SHUTDOWN_DRAIN_GRACE;
    loop {
        match session.events.try_recv() {
            Ok(WireEvent::Message(message)) => record(&message),
            Ok(WireEvent::Failed(err)) => {
                return Err(format!(
                    "stdout framing failed while awaiting {what}: {err}"
                ));
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                if Instant::now() >= grace_deadline {
                    break;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
        }
    }
    Ok((published, response))
}

/// `shutdown` clears every tracked URI on a push client: after a refresh
/// that publishes diagnostics, the shutdown drain must carry an empty
/// diagnostic set for each URI that received a nonempty one (#5202,
/// RIPR-SPEC-0124).
/// Without the shutdown clear path this test observes no empty publishes
/// and fails; it is the red half of the guarded-publish pair.
#[test]
fn shutdown_publishes_empty_diagnostics_for_tracked_uris() -> Result<(), String> {
    let base = unique_compat_fixture_root("shutdown-clear")?;
    let root = build_native_root_fixture(&base.path, "repo")?;
    let root_uri = editor_file_uri(&root)?;
    let mut session = LspSession::spawn()?;
    let initialize = session.request(
        "initialize",
        serde_json::json!({
            "processId": null,
            "rootUri": root_uri,
            "initializationOptions": {
                "baseRef": "HEAD~1",
                "checkMode": "instant",
                "diagnosticProfile": "full"
            },
            "capabilities": {},
        }),
    )?;
    expect_result(&initialize, "initialize")?;
    session.notify("initialized", Some(serde_json::json!({})))?;

    let refresh_id = fire(
        &mut session,
        "workspace/executeCommand",
        serde_json::json!({"command": "ripr.refresh", "arguments": []}),
    )?;
    let (published, refresh) =
        collect_publishes_until_response(&mut session, refresh_id, "ripr.refresh response")?;
    expect_result(&refresh, "ripr.refresh")?;
    let mut tracked: Vec<String> = published
        .iter()
        .filter(|(_, count)| *count > 0)
        .map(|(uri, _)| uri.clone())
        .collect();
    tracked.sort();
    tracked.dedup();
    if tracked.is_empty() {
        return Err(format!(
            "fixture setup: refresh must publish diagnostics before shutdown can clear them: {published:?}"
        ));
    }

    let shutdown_id = fire(&mut session, "shutdown", serde_json::Value::Null)?;
    let (cleared, shutdown) =
        collect_publishes_until_response(&mut session, shutdown_id, "shutdown response")?;
    let result = expect_result(&shutdown, "shutdown")?;
    if !result.is_null() {
        return Err(format!("shutdown must answer null, got: {shutdown}"));
    }
    let mut missing = Vec::new();
    for uri in &tracked {
        let cleared_uri = cleared
            .iter()
            .any(|(cleared_uri, count)| cleared_uri == uri && *count == 0);
        if !cleared_uri {
            missing.push(uri.clone());
        }
    }
    if !missing.is_empty() {
        return Err(format!(
            "shutdown must publish an empty diagnostic set for every tracked URI; missing {missing:?} (tracked: {tracked:?}, shutdown drain: {cleared:?})"
        ));
    }
    shutdown_exit_and_wait(&mut session)
}

/// A pull client (`textDocument.diagnostic` negotiated) receives no pushed
/// diagnostics at all: neither the refresh nor `shutdown` may publish
/// (#5202, RIPR-SPEC-0124). This is the guard half of the pair — an
/// implementation that published unconditionally on shutdown would fail
/// here.
#[test]
fn shutdown_publishes_nothing_for_pull_diagnostics_client() -> Result<(), String> {
    let base = unique_compat_fixture_root("shutdown-pull")?;
    let root = build_native_root_fixture(&base.path, "repo")?;
    let root_uri = editor_file_uri(&root)?;
    let mut session = LspSession::spawn()?;
    let initialize = session.request(
        "initialize",
        serde_json::json!({
            "processId": null,
            "rootUri": root_uri,
            "initializationOptions": {
                "baseRef": "HEAD~1",
                "checkMode": "instant",
                "diagnosticProfile": "full"
            },
            "capabilities": {
                "textDocument": { "diagnostic": {} }
            },
        }),
    )?;
    expect_result(&initialize, "initialize")?;
    session.notify("initialized", Some(serde_json::json!({})))?;

    let refresh_id = fire(
        &mut session,
        "workspace/executeCommand",
        serde_json::json!({"command": "ripr.refresh", "arguments": []}),
    )?;
    let (published, refresh) =
        collect_publishes_until_response(&mut session, refresh_id, "ripr.refresh response")?;
    expect_result(&refresh, "ripr.refresh")?;
    if !published.is_empty() {
        return Err(format!(
            "pull client must receive no pushed diagnostics during refresh: {published:?}"
        ));
    }
    // The refresh still commits a full snapshot server-side: tracked URIs
    // exist even though nothing is pushed, so the shutdown drain below is
    // a real guard check, not a vacuous no-op.
    let status = execute_compat_command(&mut session, "ripr.collectWorkspaceStatus")?;
    check_workspace_status_envelope(&status, "pull shutdown")?;
    if status.get("run_status").and_then(serde_json::Value::as_str) != Some("full") {
        return Err(format!(
            "pull-client refresh must commit a full snapshot: {status}"
        ));
    }

    let shutdown_id = fire(&mut session, "shutdown", serde_json::Value::Null)?;
    let (cleared, shutdown) =
        collect_publishes_until_response(&mut session, shutdown_id, "shutdown response")?;
    let result = expect_result(&shutdown, "shutdown")?;
    if !result.is_null() {
        return Err(format!("shutdown must answer null, got: {shutdown}"));
    }
    if !cleared.is_empty() {
        return Err(format!(
            "pull client must receive no pushed diagnostics on shutdown: {cleared:?}"
        ));
    }
    shutdown_exit_and_wait(&mut session)
}

/// `shutdown` with zero tracked URIs stays silent: no refresh ran, so no
/// empty publishes are emitted and the handshake is unchanged (#5202,
/// RIPR-SPEC-0124). Guards against a clear path that publishes for
/// invented URIs instead of only previously published ones.
#[test]
fn shutdown_with_zero_tracked_uris_sends_no_publishes() -> Result<(), String> {
    let base = unique_compat_fixture_root("shutdown-zero")?;
    let root = build_native_root_fixture(&base.path, "repo")?;
    let root_uri = editor_file_uri(&root)?;
    let mut session = LspSession::spawn()?;
    let initialize = session.request(
        "initialize",
        serde_json::json!({
            "processId": null,
            "rootUri": root_uri,
            "initializationOptions": {
                "baseRef": "HEAD~1",
                "checkMode": "instant",
                "diagnosticProfile": "full"
            },
            "capabilities": {},
        }),
    )?;
    expect_result(&initialize, "initialize")?;
    session.notify("initialized", Some(serde_json::json!({})))?;

    // No refresh: nothing was ever published, so nothing is tracked.
    let shutdown_id = fire(&mut session, "shutdown", serde_json::Value::Null)?;
    let (cleared, shutdown) =
        collect_publishes_until_response(&mut session, shutdown_id, "shutdown response")?;
    let result = expect_result(&shutdown, "shutdown")?;
    if !result.is_null() {
        return Err(format!("shutdown must answer null, got: {shutdown}"));
    }
    if !cleared.is_empty() {
        return Err(format!(
            "shutdown with zero tracked URIs must publish nothing: {cleared:?}"
        ));
    }
    shutdown_exit_and_wait(&mut session)
}

// ── 2. `initialize` is accepted exactly once ──

#[test]
fn initialize_is_accepted_exactly_once() -> Result<(), String> {
    let mut session = LspSession::spawn()?;
    let first = session.request("initialize", initialize_params())?;
    let result = expect_result(&first, "initialize")?;
    if result.get("capabilities").is_none() {
        return Err(format!(
            "initialize result must carry server capabilities: {first}"
        ));
    }
    let second = session.request("initialize", initialize_params())?;
    expect_error(&second, "duplicate initialize", INVALID_REQUEST)?;
    // The server stays in the initialized state after rejecting the duplicate.
    let hover = session.request("textDocument/hover", hover_params())?;
    expect_result(&hover, "textDocument/hover")?;
    shutdown_exit_and_wait(&mut session)
}

#[test]
fn initialize_advertises_incremental_sync_with_save_notifications() -> Result<(), String> {
    // Saved content is ripr's analysis input. Under the LSP spec only the
    // options form's `save` field opts a client into `textDocument/didSave`;
    // the bare numeric kind does not. Edits arrive as incremental ranged
    // changes (#1746), and `save: {includeText: false}` keeps that opt-in
    // without the client resending the whole document — the shape the VS
    // Code compatibility check accepts.
    let mut session = LspSession::spawn()?;
    let response = session.request("initialize", initialize_params())?;
    let result = expect_result(&response, "initialize")?;
    let sync = &result["capabilities"]["textDocumentSync"];
    if sync["openClose"] != serde_json::json!(true)
        || sync["change"] != serde_json::json!(2)
        || sync["save"]["includeText"] != serde_json::json!(false)
    {
        return Err(format!(
            "textDocumentSync must request open/close, incremental changes and didSave without text: {sync}"
        ));
    }
    shutdown_exit_and_wait(&mut session)
}

// ── 3. `initialized` notification transition ──

#[test]
fn initialized_notification_completes_handshake_without_a_response() -> Result<(), String> {
    let mut session = LspSession::spawn()?;
    let initialize = session.request("initialize", initialize_params())?;
    expect_result(&initialize, "initialize")?;
    session.notify("initialized", Some(serde_json::json!({})))?;
    // Notifications have no id, so the next response must correlate to the
    // next request's id; `await_response` fails on any stray response.
    let hover = session.request("textDocument/hover", hover_params())?;
    expect_result(&hover, "textDocument/hover")?;
    shutdown_exit_and_wait(&mut session)
}

#[test]
fn initialized_notification_before_initialize_does_not_initialize() -> Result<(), String> {
    let mut session = LspSession::spawn()?;
    session.notify("initialized", Some(serde_json::json!({})))?;
    let response = session.request("textDocument/hover", hover_params())?;
    expect_error(&response, "textDocument/hover", SERVER_NOT_INITIALIZED)?;
    handshake(&mut session)?;
    shutdown_exit_and_wait(&mut session)
}

// ── 4. Normal request handling after initialize ──

#[test]
fn normal_request_after_initialize_returns_result() -> Result<(), String> {
    let mut session = LspSession::spawn()?;
    handshake(&mut session)?;
    let hover = session.request("textDocument/hover", hover_params())?;
    let result = expect_result(&hover, "textDocument/hover")?;
    let text = result
        .pointer("/contents/value")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| format!("hover result must carry markup contents: {hover}"))?;
    if !text.contains("ripr") {
        return Err(format!("hover contents should describe ripr, got: {text}"));
    }
    shutdown_exit_and_wait(&mut session)
}

/// LSP 3.17 "$ Notifications and Requests": a `$/` notification may be
/// ignored, but a `$/` request must be answered with `MethodNotFound`
/// (#4456). tower-lsp-server drops both unless ripr's layer answers.
#[test]
fn dollar_request_is_answered_method_not_found() -> Result<(), String> {
    let mut session = LspSession::spawn()?;
    handshake(&mut session)?;
    session.notify("$/ripr-unknown", Some(serde_json::json!({})))?;
    let response = session.request("$/ripr-unknown", serde_json::json!({}))?;
    expect_error(&response, "$/ripr-unknown", -32601)?;
    let data = response.pointer("/error/data");
    if data != Some(&serde_json::json!("$/ripr-unknown")) {
        return Err(format!(
            "`$/` MethodNotFound should name the method like other unknown methods: {response}"
        ));
    }
    let hover = session.request("textDocument/hover", hover_params())?;
    expect_result(&hover, "textDocument/hover")?;
    shutdown_exit_and_wait(&mut session)
}

// ── 5/6. `shutdown` transition and request-after-shutdown rejection ──

#[test]
fn shutdown_returns_null_result_and_transitions() -> Result<(), String> {
    let mut session = LspSession::spawn()?;
    handshake(&mut session)?;
    let shutdown = session.request("shutdown", serde_json::Value::Null)?;
    let result = expect_result(&shutdown, "shutdown")?;
    if !result.is_null() {
        return Err(format!(
            "LSP requires a null result for `shutdown`, got: {shutdown}"
        ));
    }
    shutdown_exit_and_wait(&mut session)
}

#[test]
fn requests_after_shutdown_are_rejected_invalid_request() -> Result<(), String> {
    let mut session = LspSession::spawn()?;
    handshake(&mut session)?;
    let shutdown = session.request("shutdown", serde_json::Value::Null)?;
    expect_result(&shutdown, "shutdown")?;
    // LSP §shutdown: after shutdown, any request except `exit` must fail
    // with InvalidRequest.
    let hover = session.request("textDocument/hover", hover_params())?;
    expect_error(&hover, "textDocument/hover", INVALID_REQUEST)?;
    let second_shutdown = session.request("shutdown", serde_json::Value::Null)?;
    expect_error(&second_shutdown, "duplicate shutdown", INVALID_REQUEST)?;
    shutdown_exit_and_wait(&mut session)
}

// ── 7. `exit` notification terminates the process ──

#[test]
fn exit_after_shutdown_exits_zero() -> Result<(), String> {
    let mut session = LspSession::spawn()?;
    handshake(&mut session)?;
    let shutdown = session.request("shutdown", serde_json::Value::Null)?;
    expect_result(&shutdown, "shutdown")?;
    shutdown_exit_and_wait(&mut session)
}

#[test]
fn exit_without_shutdown_exits_nonzero() -> Result<(), String> {
    // LSP §exit: a server that receives `exit` without a prior `shutdown`
    // "should exit with an error code". tower-lsp-server stops
    // unconditionally; `ripr lsp` records the wire order and reports the
    // violation as a CLI failure (exit 2, #5249).
    let mut session = LspSession::spawn()?;
    handshake(&mut session)?;
    session.notify("exit", None)?;
    let status = session.wait_exit(EXIT_TIMEOUT)?;
    if status.code() == Some(2) {
        return Ok(());
    }
    Err(format!(
        "expected exit code 2 for exit without a prior shutdown, got: {status}"
    ))
}

#[test]
fn shutdown_notification_then_exit_still_exits_nonzero() -> Result<(), String> {
    // `shutdown` is an LSP request, not a notification: an ID-less
    // `shutdown` frame must not authorize a clean exit (#6253 review).
    let mut session = LspSession::spawn()?;
    handshake(&mut session)?;
    session.notify("shutdown", None)?;
    session.notify("exit", None)?;
    let status = session.wait_exit(EXIT_TIMEOUT)?;
    if status.code() == Some(2) {
        return Ok(());
    }
    Err(format!(
        "expected exit code 2 for exit after a shutdown notification (no request), got: {status}"
    ))
}

// ── 8. EOF / malformed transport cleanup ──

#[test]
fn stdin_eof_lets_the_process_exit_on_its_own() -> Result<(), String> {
    let mut session = LspSession::spawn()?;
    handshake(&mut session)?;
    session.close_stdin();
    let status = session.wait_exit(EXIT_TIMEOUT)?;
    if status.success() {
        return Ok(());
    }
    Err(format!(
        "expected exit code 0 after stdin EOF, got: {status}"
    ))
}

#[test]
fn stdin_eof_before_initialize_still_exits() -> Result<(), String> {
    let mut session = LspSession::spawn()?;
    session.close_stdin();
    let status = session.wait_exit(EXIT_TIMEOUT)?;
    if status.success() {
        return Ok(());
    }
    Err(format!(
        "expected exit code 0 when stdin closes before initialize, got: {status}"
    ))
}

#[test]
fn zero_length_frame_does_not_delay_the_next_reply() -> Result<(), String> {
    let mut session = LspSession::spawn()?;
    // The tower-lsp codec treats an empty body as "no message" and leaves the
    // bytes after it buffered; without the transport's read split, a request
    // written in the same burst is answered only once more input or EOF
    // arrives. Send the empty frame and a valid request in ONE write.
    let id = session.next_id;
    session.next_id += 1;
    let init = serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "initialize",
        "params": initialize_params(),
    })
    .to_string();
    let mut burst = b"Content-Length: 0\r\n\r\n".to_vec();
    burst.extend_from_slice(format!("Content-Length: {}\r\n\r\n{init}", init.len()).as_bytes());
    session.send_raw(&burst)?;
    let response = session.await_response(id, RESPONSE_TIMEOUT)?;
    expect_result(&response, "initialize")?;
    session.notify("initialized", Some(serde_json::json!({})))?;
    shutdown_exit_and_wait(&mut session)
}

#[test]
fn malformed_frame_yields_parse_error_then_the_server_exits() -> Result<(), String> {
    let mut session = LspSession::spawn()?;
    // `Content-Length` is mandatory and must be an integer; this frame is
    // malformed at the transport layer, before JSON-RPC dispatch.
    session.send_raw(b"Content-Length: nope\r\n\r\n")?;
    let message =
        session.await_message(Instant::now() + RESPONSE_TIMEOUT, "parse-error response")?;
    if message
        .pointer("/error/code")
        .and_then(serde_json::Value::as_i64)
        != Some(PARSE_ERROR)
    {
        return Err(format!(
            "expected a -32700 parse error for a malformed frame, got: {message}"
        ));
    }
    if !message.get("id").is_some_and(serde_json::Value::is_null) {
        return Err(format!(
            "parse-error response must carry a null id (no request to correlate), got: {message}"
        ));
    }
    // The server must not hang after a malformed frame: tokio-util's
    // FramedRead fuses the stream after the first decode error
    // (`has_errored` in framed_impl.rs), so tower-lsp-server's read loop
    // ends and the process exits on its own with code 0 even though this
    // test still holds stdin open. Frame-level recovery therefore does NOT
    // happen on the wire (the codec's own recover-after-error unit test is
    // decoder-level only); the pinned contract is "respond -32700, then
    // exit promptly", which is the no-hang behavior issue #2030 requires.
    let status = session.wait_exit(EXIT_TIMEOUT)?;
    if status.success() {
        return Ok(());
    }
    Err(format!(
        "expected exit code 0 after a malformed frame, got: {status}"
    ))
}

/// #14219: one well-framed body the codec refuses gets the codec's own
/// null-id error, and the session keeps serving the frames behind it: a
/// request is answered and `shutdown` then `exit` still exits 0. Unlike a
/// header violation (above), the frame boundary is intact, so there is a
/// next frame to recover at.
fn refused_body_is_answered_and_the_session_keeps_serving(
    body: &[u8],
    code: i64,
    case: &str,
) -> Result<(), String> {
    let mut session = LspSession::spawn()?;
    handshake(&mut session)?;
    session.send_frame(body)?;
    let deadline = Instant::now() + RESPONSE_TIMEOUT;
    let reply = loop {
        let message = session.await_message(deadline, case)?;
        if message.get("error").is_some() {
            break message;
        }
    };
    if !reply.get("id").is_some_and(serde_json::Value::is_null) {
        return Err(format!(
            "{case}: the reply must carry a null id, got: {reply}"
        ));
    }
    if reply
        .pointer("/error/code")
        .and_then(serde_json::Value::as_i64)
        != Some(code)
    {
        return Err(format!("{case}: expected error {code}, got: {reply}"));
    }
    let hover = session.request("textDocument/hover", hover_params())?;
    expect_result(&hover, &format!("hover after {case}"))?;
    shutdown_exit_and_wait(&mut session)
}

#[test]
fn lone_surrogate_did_open_is_answered_and_the_session_keeps_serving() -> Result<(), String> {
    // `JSON.stringify` writes an unpaired surrogate in a JavaScript string
    // as this escape; serde_json refuses it, so before #14219 the whole
    // session ended and an editor reopening the buffer looped on restarts.
    refused_body_is_answered_and_the_session_keeps_serving(
        br#"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///ripr-lsp-lifecycle/lone.rs","languageId":"rust","version":1,"text":"fn f() {} // \ud800"}}}"#,
        PARSE_ERROR,
        "lone-surrogate didOpen",
    )
}

#[test]
fn invalid_request_body_is_answered_and_the_session_keeps_serving() -> Result<(), String> {
    refused_body_is_answered_and_the_session_keeps_serving(
        br#"{"jsonrpc":"2.0","id":3,"method":7}"#,
        INVALID_REQUEST,
        "request with a numeric method",
    )?;
    refused_body_is_answered_and_the_session_keeps_serving(
        b"42",
        INVALID_REQUEST,
        "bare JSON number",
    )?;
    refused_body_is_answered_and_the_session_keeps_serving(b"{nope", PARSE_ERROR, "non-JSON body")
}

/// #20778: header spellings the LSP base protocol allows (header names in
/// any case, `charset=UTF-8`, a `Content-Type` without a charset, headers
/// the server does not know) start a session like the plain
/// `Content-Length` header instead of ending it with one `-32700`.
#[test]
fn allowed_header_spellings_start_the_session() -> Result<(), String> {
    let cases: [(&str, &dyn Fn(usize) -> String); 4] = [
        ("charset=UTF-8", &|length| {
            format!(
                "Content-Length: {length}\r\nContent-Type: application/vscode-jsonrpc; charset=UTF-8"
            )
        }),
        ("Content-Type without a charset", &|length| {
            format!("Content-Length: {length}\r\nContent-Type: application/vscode-jsonrpc")
        }),
        ("lowercase content-length", &|length| {
            format!("content-length: {length}")
        }),
        ("three header lines", &|length| {
            format!("Content-Length: {length}\r\nX-A: 1\r\nX-B: 2")
        }),
    ];
    for (case, header) in cases {
        let mut session = LspSession::spawn()?;
        let id = session.next_id;
        session.next_id += 1;
        let body = serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "initialize",
            "params": initialize_params(),
        })
        .to_string();
        let mut frame = header(body.len()).into_bytes();
        frame.extend_from_slice(b"\r\n\r\n");
        frame.extend_from_slice(body.as_bytes());
        session.send_raw(&frame)?;
        let response = session.await_response(id, RESPONSE_TIMEOUT)?;
        expect_result(&response, &format!("initialize with {case}"))?;
        session.notify("initialized", Some(serde_json::json!({})))?;
        let hover = session.request("textDocument/hover", hover_params())?;
        expect_result(&hover, &format!("hover after {case}"))?;
        shutdown_exit_and_wait(&mut session)?;
    }
    Ok(())
}

// ── `InitializeParams.processId` (documented limitation) ──

#[test]
fn initialize_accepts_client_process_id_without_monitoring() -> Result<(), String> {
    // Named limitation (see module header): the server accepts a live
    // `processId` but neither tower-lsp-server 0.23 nor `lsp/backend.rs`
    // monitors it, so a dead client that holds stdin open is never noticed.
    // This test pins only that a real pid is accepted and the lifecycle is
    // unchanged; it deliberately does NOT fabricate monitoring evidence.
    let mut session = LspSession::spawn()?;
    let mut params = initialize_params();
    params["processId"] = serde_json::Value::from(std::process::id());
    let response = session.request("initialize", params)?;
    expect_result(&response, "initialize with processId")?;
    session.notify("initialized", Some(serde_json::json!({})))?;
    shutdown_exit_and_wait(&mut session)
}

// ── 9. Transport and typed-payload bounds (issue #2034) ──
//
// Adversarial framing/payload cases against the same real binary. Every
// negative asserts a bounded wire response (or bounded rejection), prompt
// clean termination where framing cannot recover, and a server that starts
// no analysis, Git, or filesystem work for the rejected input: the rejected
// paths run before dispatch, and the follow-up healthy request in each test
// proves no poisoned or half-applied state. Peak-memory classes are pinned
// by construction (rejection happens before the declared body is read or
// the typed payload is iterated), not by one-host RSS measurement.

const INVALID_PARAMS: i64 = -32602;

/// Awaits one bounded framing-level rejection (null id, bounded message),
/// then requires the process to exit on its own: tokio-util's FramedRead
/// fuses after the first decode error, so an ingress bound trip ends the
/// session exactly like a malformed frame.
fn expect_bounded_frame_rejection(session: &mut LspSession, case: &str) -> Result<(), String> {
    let message = session.await_message(Instant::now() + RESPONSE_TIMEOUT, case)?;
    if !message.get("id").is_some_and(serde_json::Value::is_null) {
        return Err(format!(
            "{case}: framing rejection must carry a null id, got: {message}"
        ));
    }
    let code = message
        .pointer("/error/code")
        .and_then(serde_json::Value::as_i64);
    if code != Some(PARSE_ERROR) && code != Some(INVALID_REQUEST) {
        return Err(format!("{case}: expected -32700 or -32600, got: {message}"));
    }
    let rendered = message.to_string();
    if rendered.len() > 4096 {
        return Err(format!(
            "{case}: rejection response must be bounded, got {} bytes",
            rendered.len()
        ));
    }
    let status = session.wait_exit(EXIT_TIMEOUT)?;
    if status.success() {
        return Ok(());
    }
    Err(format!(
        "{case}: expected exit code 0 after rejection, got: {status}"
    ))
}

/// Awaits a typed -32602 rejection for the in-flight request id, asserting
/// the message is bounded and carries no attacker-controlled payload.
fn expect_bounded_invalid_params(
    session: &mut LspSession,
    id: u64,
    case: &str,
    attacker_marker: &str,
) -> Result<(), String> {
    let response = session.await_response(id, RESPONSE_TIMEOUT)?;
    expect_error(&response, case, INVALID_PARAMS)?;
    let message = response
        .pointer("/error/message")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| format!("{case}: rejection must carry a message: {response}"))?;
    if message.len() > 256 {
        return Err(format!(
            "{case}: rejection message must be bounded, got {} bytes",
            message.len()
        ));
    }
    if !attacker_marker.is_empty() && message.contains(attacker_marker) {
        return Err(format!(
            "{case}: rejection message must not echo attacker input: {message}"
        ));
    }
    Ok(())
}

#[test]
fn oversized_declared_content_length_is_rejected_before_body() -> Result<(), String> {
    // 16 MiB + 1 exceeds the transport message cap; no body is ever sent.
    // If the server waited for the declared body this test would time out
    // instead of receiving the bounded rejection.
    let mut session = LspSession::spawn()?;
    session.send_raw(b"Content-Length: 16777217\r\n\r\n")?;
    expect_bounded_frame_rejection(&mut session, "oversized Content-Length")
}

#[test]
fn oversized_header_block_is_rejected() -> Result<(), String> {
    // Well past the 8 KiB header-block cap with no terminator in sight.
    let mut session = LspSession::spawn()?;
    let mut frame = b"Content-Length: 2\r\nX-Pad: ".to_vec();
    frame.extend_from_slice(&[b'x'; 16 * 1024]);
    session.send_raw(&frame)?;
    expect_bounded_frame_rejection(&mut session, "oversized header block")
}

#[test]
fn integer_overflow_content_length_is_rejected() -> Result<(), String> {
    let mut session = LspSession::spawn()?;
    session.send_raw(b"Content-Length: 99999999999999999999\r\n\r\n")?;
    expect_bounded_frame_rejection(&mut session, "overflowing Content-Length")
}

#[test]
fn negative_content_length_is_rejected() -> Result<(), String> {
    let mut session = LspSession::spawn()?;
    session.send_raw(b"Content-Length: -1\r\n\r\n")?;
    expect_bounded_frame_rejection(&mut session, "negative Content-Length")
}

#[test]
fn deeply_nested_json_is_rejected_bounded() -> Result<(), String> {
    // serde_json's default recursion limit (128) must reject the body as a
    // bounded codec error; the nesting must not produce allocation or a
    // response proportional to depth.
    let mut session = LspSession::spawn()?;
    let depth = 5000;
    let mut params = String::with_capacity(depth * 2 + 2);
    params.extend(std::iter::repeat_n('[', depth));
    params.extend(std::iter::repeat_n(']', depth));
    let body = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"textDocument/hover\",\"params\":{params}}}"
    );
    session.send_frame(body.as_bytes())?;
    let message =
        session.await_message(Instant::now() + RESPONSE_TIMEOUT, "nested-JSON rejection")?;
    let code = message
        .pointer("/error/code")
        .and_then(serde_json::Value::as_i64);
    if code != Some(PARSE_ERROR) && code != Some(INVALID_REQUEST) {
        return Err(format!(
            "deeply nested JSON: expected -32700 or -32600, got: {message}"
        ));
    }
    let rendered = message.to_string();
    if rendered.len() > 4096 {
        return Err(format!(
            "deeply nested JSON: rejection must be bounded, got {} bytes",
            rendered.len()
        ));
    }
    if rendered.contains("[[[[") {
        return Err("deeply nested JSON: rejection must not echo the payload".to_string());
    }
    // The frame boundary is intact, so the session keeps serving (#14219).
    shutdown_exit_and_wait(&mut session)
}

#[test]
fn giant_previous_result_ids_are_rejected_and_server_stays_healthy() -> Result<(), String> {
    let mut session = LspSession::spawn()?;
    handshake(&mut session)?;
    // 5000 entries (with duplicates) exceed the 4096-entry typed bound.
    let ids: Vec<serde_json::Value> = (0..5000)
        .map(|index| {
            serde_json::json!({
                "uri": format!("file:///ripr-bounds/f{}.rs", index % 2500),
                "value": format!("attacker-marker-result-{index}")
            })
        })
        .collect();
    let response = session.request(
        "workspace/diagnostic",
        serde_json::json!({ "previousResultIds": ids }),
    )?;
    expect_error(&response, "oversized previousResultIds", INVALID_PARAMS)?;
    let message = response
        .pointer("/error/message")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| format!("rejection must carry a message: {response}"))?;
    if message.contains("attacker-marker") {
        return Err(format!("rejection must not echo attacker input: {message}"));
    }
    // A legitimately sized set is accepted, and the rejection left no
    // half-applied state: the server answers normally afterwards.
    let legit = session.request(
        "workspace/diagnostic",
        serde_json::json!({
            "previousResultIds": [
                {"uri": "file:///ripr-bounds/a.rs", "value": "digest-1"},
                {"uri": "file:///ripr-bounds/a.rs", "value": "digest-1"}
            ]
        }),
    )?;
    expect_result(&legit, "legit previousResultIds")?;
    let hover = session.request("textDocument/hover", hover_params())?;
    expect_result(&hover, "textDocument/hover")?;
    shutdown_exit_and_wait(&mut session)
}

#[test]
fn previous_result_ids_oversized_value_is_rejected() -> Result<(), String> {
    let mut session = LspSession::spawn()?;
    handshake(&mut session)?;
    let id = fire(
        &mut session,
        "workspace/diagnostic",
        serde_json::json!({
            "previousResultIds": [
                {"uri": "file:///ripr-bounds/a.rs", "value": "v".repeat(2048)}
            ]
        }),
    )?;
    expect_bounded_invalid_params(&mut session, id, "oversized result-id value", "")?;
    shutdown_exit_and_wait(&mut session)
}

#[test]
fn oversized_execute_command_arguments_are_rejected() -> Result<(), String> {
    let mut session = LspSession::spawn()?;
    handshake(&mut session)?;
    // One argument object carrying a 200 KiB identifier exceeds the 64 KiB
    // typed arguments bound.
    let id = fire(
        &mut session,
        "workspace/executeCommand",
        serde_json::json!({
            "command": "ripr.collectContext",
            "arguments": [{"gap_id": "g".repeat(200 * 1024)}]
        }),
    )?;
    expect_bounded_invalid_params(
        &mut session,
        id,
        "oversized executeCommand arguments",
        "gggg",
    )?;
    // Too many argument entries is rejected on the count bound alone.
    let id = fire(
        &mut session,
        "workspace/executeCommand",
        serde_json::json!({
            "command": "ripr.collectContext",
            "arguments": [{}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}]
        }),
    )?;
    expect_bounded_invalid_params(&mut session, id, "too many executeCommand arguments", "")?;
    // A legitimate command still runs; rejection did not poison the session.
    let status = session.request(
        "workspace/executeCommand",
        serde_json::json!({"command": "ripr.collectWorkspaceStatus", "arguments": []}),
    )?;
    expect_result(&status, "ripr.collectWorkspaceStatus")?;
    shutdown_exit_and_wait(&mut session)
}

#[test]
fn collect_context_commands_reject_missing_or_malformed_first_argument_on_the_wire()
-> Result<(), String> {
    // #4358: a missing or non-object first argument is a typed bad request,
    // not a successful null that a generic client cannot distinguish from
    // "no evidence found". In-process handler tests are not this oracle —
    // they never serialize the JSON-RPC envelope.
    let mut session = LspSession::spawn()?;
    handshake(&mut session)?;
    let cases: [(&str, serde_json::Value); 8] = [
        (
            "ripr.collectContext omitted arguments",
            serde_json::json!({"command": "ripr.collectContext"}),
        ),
        (
            "ripr.collectContext empty arguments",
            serde_json::json!({"command": "ripr.collectContext", "arguments": []}),
        ),
        (
            "ripr.collectContext string first argument",
            serde_json::json!({
                "command": "ripr.collectContext",
                "arguments": ["not-an-object"]
            }),
        ),
        (
            "ripr.collectContext null first argument",
            serde_json::json!({
                "command": "ripr.collectContext",
                "arguments": [null]
            }),
        ),
        (
            "ripr.collectEvidenceContext omitted arguments",
            serde_json::json!({"command": "ripr.collectEvidenceContext"}),
        ),
        (
            "ripr.collectEvidenceContext empty arguments",
            serde_json::json!({"command": "ripr.collectEvidenceContext", "arguments": []}),
        ),
        (
            "ripr.collectEvidenceContext string first argument",
            serde_json::json!({
                "command": "ripr.collectEvidenceContext",
                "arguments": ["not-an-object"]
            }),
        ),
        (
            "ripr.collectEvidenceContext null first argument",
            serde_json::json!({
                "command": "ripr.collectEvidenceContext",
                "arguments": [null]
            }),
        ),
    ];
    for (case, params) in cases {
        let command = params
            .get("command")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| format!("{case}: fixture must name a command"))?
            .to_string();
        let response = session.request("workspace/executeCommand", params)?;
        expect_typed_invalid_params_naming(&response, case, &[&command, "expects one object"])?;
    }
    let status = session.request(
        "workspace/executeCommand",
        serde_json::json!({"command": "ripr.collectWorkspaceStatus", "arguments": []}),
    )?;
    expect_result(&status, "ripr.collectWorkspaceStatus")?;
    shutdown_exit_and_wait(&mut session)
}

#[test]
fn oversized_initialization_options_are_rejected_without_poisoning() -> Result<(), String> {
    let mut session = LspSession::spawn()?;
    let mut params = initialize_params();
    params["initializationOptions"] = serde_json::json!({"pad": "p".repeat(1024 * 1024)});
    let rejected = session.request("initialize", params)?;
    expect_error(
        &rejected,
        "oversized initialization_options",
        INVALID_PARAMS,
    )?;
    // The rejection happened before any state mutation: a clean initialize
    // on the same connection still completes the handshake.
    handshake(&mut session)?;
    let hover = session.request("textDocument/hover", hover_params())?;
    expect_result(&hover, "textDocument/hover")?;
    shutdown_exit_and_wait(&mut session)
}

#[test]
fn concurrent_requests_and_cancel_stay_bounded_and_serviceable() -> Result<(), String> {
    let mut session = LspSession::spawn()?;
    handshake(&mut session)?;
    // Fire a burst beyond the in-flight concurrency bound whose aggregate
    // bytes also exceed the 8 KiB framing-header cap (~15 KiB across 96
    // frames): the transport queue (bounded, backpressured) and the framing
    // observer must absorb it without dropping, corrupting, or false-tripping
    // on legitimate coalesced reads.
    let mut ids = Vec::new();
    for _ in 0..96 {
        ids.push(fire(&mut session, "textDocument/hover", hover_params())?);
    }
    // A cancellation for an unknown/queued id is a lightweight lifecycle
    // notification; it must stay serviceable under load and must not break
    // the session.
    session.notify("$/cancelRequest", Some(serde_json::json!({"id": 9999})))?;
    let responses = collect_responses(&mut session, &ids, RESPONSE_TIMEOUT)?;
    for response in &responses {
        if response.get("result").is_none() && response.get("error").is_none() {
            return Err(format!(
                "burst response must be a result or error: {response}"
            ));
        }
    }
    // The server is still healthy after the burst.
    let hover = session.request("textDocument/hover", hover_params())?;
    expect_result(&hover, "textDocument/hover after burst")?;
    shutdown_exit_and_wait(&mut session)
}

#[test]
fn shutdown_and_eof_during_request_load_exits_zero() -> Result<(), String> {
    let mut session = LspSession::spawn()?;
    handshake(&mut session)?;
    let mut hover_ids = Vec::new();
    for _ in 0..32 {
        hover_ids.push(fire(&mut session, "textDocument/hover", hover_params())?);
    }
    // Shutdown + exit while requests are still queued: lifecycle messages
    // must stay serviceable and the process must terminate cleanly. The
    // shutdown request is required: bare `exit` exits 2 per LSP §exit
    // (#5249), so omitting it would confuse the load assertion with the
    // shutdown-order contract. The shutdown request fires while the hovers
    // are still queued and its response is collected with theirs, so the
    // test keeps its load condition (#6253 review).
    let shutdown_id = fire(&mut session, "shutdown", serde_json::Value::Null)?;
    let mut all_ids = hover_ids.clone();
    all_ids.push(shutdown_id);
    let responses = collect_responses(&mut session, &all_ids, RESPONSE_TIMEOUT)?;
    let shutdown = responses
        .iter()
        .find(|response| {
            response.get("id").and_then(serde_json::Value::as_u64) == Some(shutdown_id)
        })
        .ok_or_else(|| {
            format!("shutdown response id {shutdown_id} missing under load: {responses:?}")
        })?;
    expect_result(shutdown, "shutdown under load")?;
    session.notify("exit", None)?;
    let status = session.wait_exit(EXIT_TIMEOUT)?;
    if status.success() {
        return Ok(());
    }
    Err(format!(
        "expected exit code 0 for exit during request load, got: {status}"
    ))
}

// ── 10. Compatibility-command journey + receipt (issue #1930) ──
//
// Sections 1–9 pin lifecycle and transport conformance; this section pins
// the *compatibility-command journey* over the real binary: initialize
// against a real fixture workspace with its own git history (the framed
// `lsp/tests.rs` fixture recipe), drive the server-executed compatibility
// commands through `workspace/executeCommand`, and require typed,
// non-vacuous payloads on the wire. Before any analysis ran, the workspace
// status must disclose the honest no-snapshot shape — explicit
// `no_snapshot`, never fabricated populated counts. The journey ends with a
// bounded receipt under `target/ripr/reports/` (git-ignored) recording
// binary identity, fixture identity, the ordered protocol sequence, and
// the shutdown result.

/// Server-executed compatibility command ids in the exact order
/// `lsp/capabilities.rs` advertises them via `executeCommandProvider`.
const EXPECTED_SERVER_EXECUTED_COMMANDS: [&str; 8] = [
    "ripr.refresh",
    "ripr.collectContext",
    "ripr.collectEvidenceContext",
    "ripr.collectWorkspaceStatus",
    "ripr.collectRepairPacket",
    "ripr.collectTopLimitation",
    "ripr.collectReceiptStatus",
    "ripr.showRelatedTest",
];

/// Receipt destination relative to the workspace root. `target/` is
/// git-ignored, so the receipt may carry machine-local paths; it is test
/// evidence, not a committed artifact.
const COMPAT_JOURNEY_RECEIPT: &str = "target/ripr/reports/lsp-compat-journey-receipt.json";

/// A unique temp fixture root, removed on drop so a failing journey cannot
/// leak the analysis output the server writes under the root.
struct CompatFixtureRoot {
    path: PathBuf,
}

impl Drop for CompatFixtureRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Per-process sequence for fixture roots. Parallel tests reuse one name
/// (every `ripr_binary_probe` call asks for `binary-probe`), and pid plus a
/// clock stamp alone can repeat: Windows reports time in 100 ns ticks. Two
/// probes sharing a directory write one `stdout` file from two processes, which
/// splices their JSON into invalid output (#10458).
static NEXT_COMPAT_FIXTURE: AtomicU64 = AtomicU64::new(0);

fn unique_compat_fixture_root(name: &str) -> Result<CompatFixtureRoot, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let sequence = NEXT_COMPAT_FIXTURE.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "ripr-lsp-{name}-{}-{sequence}-{stamp}",
        std::process::id()
    ));
    fs::create_dir_all(&path).map_err(|err| format!("create compat fixture root failed: {err}"))?;
    Ok(CompatFixtureRoot { path })
}

/// The fixture recipe from the framed `lsp/tests.rs` tests: a package with
/// one production function and one unrelated test.
fn write_compat_fixture(root: &Path) -> Result<(), String> {
    fs::create_dir_all(root.join("src"))
        .map_err(|err| format!("create fixture src failed: {err}"))?;
    fs::create_dir_all(root.join("tests"))
        .map_err(|err| format!("create fixture tests failed: {err}"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"lsp-compat-journey\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .map_err(|err| format!("write fixture manifest failed: {err}"))?;
    fs::write(
        root.join("src/lib.rs"),
        "pub fn gate_state(flag: bool) -> bool { flag }\n",
    )
    .map_err(|err| format!("write fixture production file failed: {err}"))?;
    fs::write(
        root.join("tests/end_to_end.rs"),
        "#[test]\nfn unchanged_test_helper() {\n    assert_eq!(true, true);\n}\n",
    )
    .map_err(|err| format!("write fixture test file failed: {err}"))
}

fn run_compat_git(root: &Path, args: &[&str]) -> Result<(), String> {
    compat_git_stdout(root, args).map(|_| ())
}

/// Stdout of a successful fixture `git` run (#16518 reads index blobs).
fn compat_git_stdout(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|err| format!("run git {args:?} failed: {err}"))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    Err(format!(
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    ))
}

/// Minimal `file://` URI for an absolute fixture path; temp roots on the
/// test host need no encoding beyond spaces.
fn compat_file_uri(path: &Path) -> Result<String, String> {
    if !path.is_absolute() {
        return Err(format!("fixture root must be absolute: {}", path.display()));
    }
    let text = path
        .to_str()
        .ok_or_else(|| format!("fixture root is not UTF-8: {}", path.display()))?;
    // A `file:` URI always uses forward slashes and an absolute path that begins
    // with `/`. On Unix the path already satisfies both, so `file://` + `/home/x`
    // yields a valid `file:///home/x`. A Windows path starts with a drive letter
    // and uses backslashes, so concatenating it directly produces a URI whose
    // first backslash the server rejects as `Invalid params` — the whole session
    // then fails to initialize.
    let text = text.replace('\\', "/");
    let absolute = if text.starts_with('/') {
        text
    } else {
        format!("/{text}")
    };
    // The production encoder is `lsp::uri::file_uri_for_path`, but it is
    // `pub(super)` within the `lsp` module and so unreachable from this
    // integration-test binary; widening the crate's internal surface for a
    // fixture is not worth it. Encode the characters that would otherwise change
    // the URI's meaning. `%` must be encoded first, or the escapes introduced
    // below would themselves be re-encoded.
    let encoded = absolute
        .replace('%', "%25")
        .replace(' ', "%20")
        .replace('#', "%23")
        .replace('?', "%3F");
    Ok(format!("file://{encoded}"))
}

/// Process-local digest of the committed fixture contents. `DefaultHasher`
/// is stable within one toolchain build but not across versions, which is
/// sufficient for a git-ignored receipt under `target/`.
fn compat_fixture_digest(root: &Path) -> Result<String, String> {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for relative in ["Cargo.toml", "src/lib.rs", "tests/end_to_end.rs"] {
        let bytes = fs::read(root.join(relative))
            .map_err(|err| format!("read fixture file {relative} failed: {err}"))?;
        relative.hash(&mut hasher);
        bytes.hash(&mut hasher);
    }
    Ok(format!("{:016x}", hasher.finish()))
}

/// Run the Cargo-selected CLI binary with bounded process ownership and
/// file captures, so neither a full stdout pipe nor a hung producer stalls
/// the framed corpus-currentness journey. This generalizes the existing
/// version-probe Command site; it does not introduce another spawn route.
fn ripr_binary_probe(
    current_dir: Option<&Path>,
    args: &[&str],
) -> Result<std::process::Output, String> {
    let captured = unique_compat_fixture_root("binary-probe")?;
    let stdout_path = captured.path.join("stdout");
    let stderr_path = captured.path.join("stderr");
    let binary = env!("CARGO_BIN_EXE_ripr");
    let mut command = Command::new(binary);
    command.args(args).stdin(Stdio::null());
    if let Some(root) = current_dir {
        command.current_dir(root);
    }
    command
        .stdout(fs::File::create(&stdout_path).map_err(|error| error.to_string())?)
        .stderr(fs::File::create(&stderr_path).map_err(|error| error.to_string())?);
    let mut child = ripr::process_owner::OwnedProcess::spawn(command)
        .map_err(|error| format!("spawn real CLI {args:?}: {error}"))?;
    let deadline = Instant::now() + ANALYSIS_TIMEOUT;
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            break status;
        }
        if Instant::now() >= deadline {
            child.terminate_tree()?;
            return Err(format!(
                "real CLI {args:?} exceeded {ANALYSIS_TIMEOUT:?}; terminated and reaped"
            ));
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    child.terminate_tree()?;
    Ok(std::process::Output {
        status,
        stdout: fs::read(&stdout_path).map_err(|error| error.to_string())?,
        stderr: fs::read(&stderr_path).map_err(|error| error.to_string())?,
    })
}

fn ripr_binary_version() -> Result<String, String> {
    let output = ripr_binary_probe(None, &["--version"])?;
    if !output.status.success() {
        return Err(format!(
            "`ripr --version` failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Runs one server-executed compatibility command over the wire and
/// returns its typed result payload, failing on a protocol error.
fn execute_compat_command(
    session: &mut LspSession,
    command: &str,
) -> Result<serde_json::Value, String> {
    let response = session.request(
        "workspace/executeCommand",
        serde_json::json!({"command": command, "arguments": []}),
    )?;
    Ok(expect_result(&response, command)?.clone())
}

/// The typed envelope every `ripr.collectWorkspaceStatus` payload must
/// carry, in both the no-snapshot and committed-snapshot shapes.
fn check_workspace_status_envelope(payload: &serde_json::Value, phase: &str) -> Result<(), String> {
    for (key, expected) in [
        ("kind", "workspace_status"),
        ("tool", "ripr"),
        ("schema_version", "0.1"),
    ] {
        let actual = payload.get(key).and_then(serde_json::Value::as_str);
        if actual != Some(expected) {
            return Err(format!(
                "{phase}: workspace status `{key}` must be {expected:?}, got: {payload}"
            ));
        }
    }
    if !payload
        .get("run_status")
        .is_some_and(serde_json::Value::is_string)
    {
        return Err(format!(
            "{phase}: workspace status must carry a typed `run_status`: {payload}"
        ));
    }
    Ok(())
}

fn write_journey_receipt(
    relative_path: &str,
    receipt: &serde_json::Value,
) -> Result<PathBuf, String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative_path);
    let parent = path
        .parent()
        .ok_or_else(|| format!("receipt path has no parent: {}", path.display()))?;
    fs::create_dir_all(parent).map_err(|err| format!("create receipt dir failed: {err}"))?;
    let rendered = serde_json::to_string_pretty(receipt)
        .map_err(|err| format!("render receipt failed: {err}"))?;
    fs::write(&path, format!("{rendered}\n"))
        .map_err(|err| format!("write receipt {} failed: {err}", path.display()))?;
    Ok(path)
}

#[test]
fn compat_journey_collect_workspace_status_over_real_wire() -> Result<(), String> {
    // Fixture workspace with its own git history: a committed base plus a
    // committed production change, so the base..HEAD analysis run by
    // `ripr.refresh` has real input.
    let root = unique_compat_fixture_root("compat-journey")?;
    write_compat_fixture(&root.path)?;
    run_compat_git(&root.path, &["init"])?;
    run_compat_git(
        &root.path,
        &["config", "user.email", "ripr@example.invalid"],
    )?;
    run_compat_git(&root.path, &["config", "user.name", "RIPR Test"])?;
    run_compat_git(
        &root.path,
        &["add", "Cargo.toml", "src/lib.rs", "tests/end_to_end.rs"],
    )?;
    run_compat_git(&root.path, &["commit", "-m", "base"])?;
    fs::write(
        root.path.join("src/lib.rs"),
        "pub fn gate_state(flag: bool) -> bool {\n    if flag { true } else { false }\n}\n",
    )
    .map_err(|err| format!("write changed production fixture failed: {err}"))?;
    run_compat_git(&root.path, &["add", "src/lib.rs"])?;
    run_compat_git(&root.path, &["commit", "-m", "change production"])?;
    let root_uri = compat_file_uri(&root.path)?;
    let fixture_digest = compat_fixture_digest(&root.path)?;

    let mut protocol_sequence: Vec<String> = Vec::new();
    let mut session = LspSession::spawn()?;

    // Step 1: initialize against the fixture root. The advertised
    // `executeCommandProvider` set is the typed compatibility surface.
    let initialize = session.request(
        "initialize",
        serde_json::json!({
            "processId": null,
            "rootUri": root_uri,
            "initializationOptions": {
                "baseRef": "HEAD~1",
                "checkMode": "instant",
                "diagnosticProfile": "full"
            },
            "capabilities": {},
        }),
    )?;
    protocol_sequence.push("initialize".to_string());
    let initialize_result = expect_result(&initialize, "initialize")?;
    let advertised: Vec<&str> = initialize_result
        .pointer("/capabilities/executeCommandProvider/commands")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| {
            format!("initialize must advertise executeCommandProvider commands: {initialize}")
        })?
        .iter()
        .map(serde_json::Value::as_str)
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| format!("advertised commands must be strings: {initialize}"))?;
    if advertised != EXPECTED_SERVER_EXECUTED_COMMANDS {
        return Err(format!(
            "server-executed command set drifted: expected {EXPECTED_SERVER_EXECUTED_COMMANDS:?}, got {advertised:?}"
        ));
    }
    session.notify("initialized", Some(serde_json::json!({})))?;
    protocol_sequence.push("initialized".to_string());

    // Step 2: workspace status before any analysis ran must disclose the
    // honest no-snapshot shape — typed, explicit, never fabricated counts.
    let status = execute_compat_command(&mut session, "ripr.collectWorkspaceStatus")?;
    protocol_sequence.push("workspace/executeCommand ripr.collectWorkspaceStatus".to_string());
    check_workspace_status_envelope(&status, "pre-refresh")?;
    if status
        .pointer("/diagnostic_budget_state/reason")
        .and_then(serde_json::Value::as_str)
        != Some("no_snapshot")
    {
        return Err(format!(
            "pre-refresh: diagnostic budget state must disclose `no_snapshot`, got: {status}"
        ));
    }
    for key in ["diagnostics", "snapshot_age_ms", "top_actionable_packet"] {
        if !status.get(key).is_some_and(serde_json::Value::is_null) {
            return Err(format!(
                "pre-refresh: `{key}` must be null without a snapshot, got: {status}"
            ));
        }
    }

    // Step 3: explicit refresh is the demand path that commits the first
    // snapshot (RIPR-SPEC-0105); its result is null. ANALYSIS_TIMEOUT is only
    // an outer safety margin; the compatibility contract still requires the
    // refresh to complete within RESPONSE_TIMEOUT (#2495).
    let refresh_started = Instant::now();
    let refresh = session.request_with_timeout(
        "workspace/executeCommand",
        serde_json::json!({"command": "ripr.refresh", "arguments": []}),
        ANALYSIS_TIMEOUT,
    )?;
    let refresh_elapsed = refresh_started.elapsed();
    protocol_sequence.push("workspace/executeCommand ripr.refresh".to_string());
    let refresh_result = expect_result(&refresh, "ripr.refresh")?;
    if !refresh_result.is_null() {
        return Err(format!(
            "ripr.refresh must return a null result, got: {refresh}"
        ));
    }
    if refresh_elapsed >= RESPONSE_TIMEOUT {
        return Err(format!(
            "ripr.refresh exceeded the ordinary {RESPONSE_TIMEOUT:?} compatibility budget: {refresh_elapsed:?}"
        ));
    }

    // Step 4: workspace status with a committed snapshot carries typed
    // counts and no longer reports `no_snapshot`.
    let status = execute_compat_command(&mut session, "ripr.collectWorkspaceStatus")?;
    protocol_sequence.push("workspace/executeCommand ripr.collectWorkspaceStatus".to_string());
    check_workspace_status_envelope(&status, "post-refresh")?;
    if status.get("run_status").and_then(serde_json::Value::as_str) != Some("full") {
        return Err(format!(
            "post-refresh: explicit refresh must publish a trustworthy full snapshot: {status}"
        ));
    }
    let input_authority = status
        .pointer("/analysis_status/input_authority/current")
        .ok_or_else(|| format!("post-refresh: missing current input authority: {status}"))?;
    if input_authority
        .get("requested_base")
        .and_then(serde_json::Value::as_str)
        != Some("HEAD~1")
        || input_authority
            .get("resolved_base")
            .and_then(serde_json::Value::as_str)
            .is_none()
    {
        return Err(format!(
            "post-refresh: expected resolved HEAD~1 input identity: {status}"
        ));
    }
    let components = status
        .pointer("/analysis_status/components")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| format!("post-refresh: missing component outcomes: {status}"))?;
    if components.iter().any(|component| {
        component
            .get("findings_trustworthy")
            .and_then(serde_json::Value::as_bool)
            != Some(true)
            || component.get("kind").and_then(serde_json::Value::as_str)
                == Some("git_invocation_timeout")
    }) {
        return Err(format!(
            "post-refresh: component outcomes must remain trustworthy and timeout-free: {status}"
        ));
    }
    let diagnostics = status
        .get("diagnostics")
        .and_then(serde_json::Value::as_object)
        .ok_or_else(|| format!("post-refresh: diagnostics must be an object: {status}"))?;
    for key in ["total", "files", "findings"] {
        if !diagnostics.get(key).is_some_and(serde_json::Value::is_u64) {
            return Err(format!(
                "post-refresh: diagnostics.{key} must be a count, got: {status}"
            ));
        }
    }
    if status
        .pointer("/diagnostic_budget_state/reason")
        .and_then(serde_json::Value::as_str)
        == Some("no_snapshot")
    {
        return Err(format!(
            "post-refresh: budget state must not stay `no_snapshot` after a committed snapshot: {status}"
        ));
    }

    // Step 5: the remaining cheap server-executed compatibility commands
    // return typed payloads on the same wire.
    let limitation = execute_compat_command(&mut session, "ripr.collectTopLimitation")?;
    protocol_sequence.push("workspace/executeCommand ripr.collectTopLimitation".to_string());
    for key in ["status", "run_status"] {
        if !limitation
            .get(key)
            .is_some_and(serde_json::Value::is_string)
        {
            return Err(format!(
                "top limitation must carry a typed `{key}`, got: {limitation}"
            ));
        }
    }
    let receipt_status = execute_compat_command(&mut session, "ripr.collectReceiptStatus")?;
    protocol_sequence.push("workspace/executeCommand ripr.collectReceiptStatus".to_string());
    if receipt_status
        .get("kind")
        .and_then(serde_json::Value::as_str)
        != Some("receipt_status")
    {
        return Err(format!(
            "receipt status must carry kind `receipt_status`, got: {receipt_status}"
        ));
    }
    if !receipt_status
        .get("receipt_status")
        .is_some_and(serde_json::Value::is_string)
    {
        return Err(format!(
            "receipt status must carry a typed `receipt_status` field, got: {receipt_status}"
        ));
    }

    // Step 6: shutdown + exit, recording the termination result.
    let shutdown = session.request("shutdown", serde_json::Value::Null)?;
    protocol_sequence.push("shutdown".to_string());
    let shutdown_result = expect_result(&shutdown, "shutdown")?;
    if !shutdown_result.is_null() {
        return Err(format!(
            "LSP requires a null result for `shutdown`, got: {shutdown}"
        ));
    }
    session.notify("exit", None)?;
    protocol_sequence.push("exit".to_string());
    let exit_status = session.wait_exit(EXIT_TIMEOUT)?;
    if !exit_status.success() {
        return Err(format!(
            "expected exit code 0 after `exit` notification, got: {exit_status}"
        ));
    }

    // Step 7: bounded receipt (git-ignored `target/`), echoed to captured
    // test stdout for `cargo test -- --nocapture` inspection.
    let receipt = serde_json::json!({
        "schema_version": "0.1",
        "kind": "lsp_compat_journey_receipt",
        "issue": 1930,
        "binary": {
            "path": env!("CARGO_BIN_EXE_ripr"),
            "version": ripr_binary_version()?,
        },
        "fixture": {
            "recipe": "cargo-package-base-plus-committed-production-change",
            "root": root.path.display().to_string(),
            "content_digest": fixture_digest,
            "files": ["Cargo.toml", "src/lib.rs", "tests/end_to_end.rs"],
        },
        "protocol_sequence": protocol_sequence,
        "shutdown": {
            "exit_code": exit_status.code().unwrap_or(-1),
            "clean": true,
        },
        "limits_note": "Test-harness receipt under git-ignored target/; records harness identity, not a committed artifact.",
    });
    let receipt_path = write_journey_receipt(COMPAT_JOURNEY_RECEIPT, &receipt)?;
    println!(
        "compat journey receipt written to {}",
        receipt_path.display()
    );
    println!("{receipt}");
    Ok(())
}

// ── Native path roots (#3922) ──

/// A `file:` URI spelled the way VS Code's `Uri.file(..).toString()` spells it:
/// every byte outside `[A-Za-z0-9-._~/]` percent-encoded (so spaces, `'`, and
/// UTF-8 become escapes) and a Windows drive written as `/c%3A/`. This is the
/// form an editor client actually sends, unlike `compat_file_uri`.
fn editor_file_uri(path: &Path) -> Result<String, String> {
    let text = path
        .to_str()
        .ok_or_else(|| format!("fixture root is not UTF-8: {}", path.display()))?
        .replace('\\', "/");
    let mut absolute = if text.starts_with('/') {
        text
    } else {
        format!("/{text}")
    };
    if absolute.as_bytes().get(2) == Some(&b':') {
        absolute.replace_range(1..2, &absolute[1..2].to_ascii_lowercase());
    }
    let mut encoded = String::from("file://");
    for byte in absolute.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    Ok(encoded)
}

/// Decode a server-published `file:` URI back to a host path.
fn editor_uri_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let mut bytes = Vec::with_capacity(rest.len());
    let raw = rest.as_bytes();
    let mut index = 0;
    while index < raw.len() {
        if raw[index] == b'%' {
            let hex = std::str::from_utf8(raw.get(index + 1..index + 3)?).ok()?;
            bytes.push(u8::from_str_radix(hex, 16).ok()?);
            index += 3;
        } else {
            bytes.push(raw[index]);
            index += 1;
        }
    }
    let decoded = String::from_utf8(bytes).ok()?;
    if cfg!(windows) {
        Some(PathBuf::from(decoded.trim_start_matches('/')))
    } else {
        Some(PathBuf::from(decoded))
    }
}

/// Initialize against `root` with an editor-encoded URI, run the explicit
/// refresh, and require a full snapshot whose diagnostics are published for
/// `root/src/lib.rs`. The root, the published URI, and the analysis all cross
/// the same unusual path.
fn assert_lsp_refresh_publishes_under_root(root: &Path) -> Result<(), String> {
    let root_uri = editor_file_uri(root)?;
    let mut session = LspSession::spawn()?;
    let initialize = session.request(
        "initialize",
        serde_json::json!({
            "processId": null,
            "rootUri": root_uri,
            "initializationOptions": {
                "baseRef": "HEAD~1",
                "checkMode": "instant",
                "diagnosticProfile": "full"
            },
            "capabilities": {},
        }),
    )?;
    expect_result(&initialize, "initialize")?;
    session.notify("initialized", Some(serde_json::json!({})))?;

    let refresh_id = fire(
        &mut session,
        "workspace/executeCommand",
        serde_json::json!({"command": "ripr.refresh", "arguments": []}),
    )?;
    let deadline = Instant::now() + ANALYSIS_TIMEOUT;
    let mut published: Vec<(String, usize)> = Vec::new();
    loop {
        let message = session.await_message(deadline, "ripr.refresh response")?;
        if message.get("method").and_then(serde_json::Value::as_str)
            == Some("textDocument/publishDiagnostics")
        {
            let uri = message
                .pointer("/params/uri")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string();
            let count = message
                .pointer("/params/diagnostics")
                .and_then(serde_json::Value::as_array)
                .map_or(0, Vec::len);
            published.push((uri, count));
            continue;
        }
        if message.get("id").and_then(serde_json::Value::as_u64) == Some(refresh_id) {
            expect_result(&message, "ripr.refresh")?;
            break;
        }
    }

    let status = execute_compat_command(&mut session, "ripr.collectWorkspaceStatus")?;
    check_workspace_status_envelope(&status, "native root")?;
    if status.get("run_status").and_then(serde_json::Value::as_str) != Some("full") {
        return Err(format!(
            "refresh under {} must publish a full snapshot: {status}",
            root.display()
        ));
    }
    let expected = fs::canonicalize(root.join("src").join("lib.rs"))
        .map_err(|err| format!("canonicalize fixture file failed: {err}"))?;
    let hit = published.iter().any(|(uri, count)| {
        *count > 0
            && editor_uri_path(uri)
                .and_then(|path| fs::canonicalize(path).ok())
                .is_some_and(|path| path == expected)
    });
    if !hit {
        return Err(format!(
            "refresh must publish diagnostics for {}; published (uri, count): {published:?}",
            expected.display()
        ));
    }
    shutdown_exit_and_wait(&mut session)
}

/// Build the compatibility fixture at `base/relative` with a committed base
/// and a committed production change. Git commits at a short staging path;
/// the completed repository then moves under the requested root.
fn build_native_root_fixture(base: &Path, relative: &str) -> Result<PathBuf, String> {
    let root = base.join(relative);
    let staging = base.join("fixture-staging");
    write_compat_fixture(&staging)?;
    let git = |args: &[&str]| {
        let mut full = vec!["-c", "core.longpaths=true", "-C", "fixture-staging"];
        full.extend_from_slice(args);
        run_compat_git(base, &full)
    };
    git(&["init", "-q"])?;
    git(&["config", "core.longpaths", "true"])?;
    git(&["config", "user.email", "ripr@example.invalid"])?;
    git(&["config", "user.name", "RIPR Test"])?;
    git(&["add", "Cargo.toml", "src/lib.rs", "tests/end_to_end.rs"])?;
    git(&["commit", "-q", "-m", "base"])?;
    fs::write(
        staging.join("src/lib.rs"),
        "pub fn gate_state(flag: bool) -> bool {\n    if flag { true } else { false }\n}\n",
    )
    .map_err(|err| format!("write changed production fixture failed: {err}"))?;
    git(&["add", "src/lib.rs"])?;
    git(&["commit", "-q", "-m", "change production"])?;
    let parent = root
        .parent()
        .ok_or_else(|| format!("fixture setup: root has no parent: {}", root.display()))?;
    fs::create_dir_all(parent)
        .map_err(|err| format!("fixture setup: create {}: {err}", parent.display()))?;
    fs::rename(&staging, &root).map_err(|err| {
        format!(
            "fixture setup: move {} to {}: {err}",
            staging.display(),
            root.display()
        )
    })?;
    Ok(root)
}

#[test]
fn refresh_publishes_diagnostics_under_a_spaced_unicode_root() -> Result<(), String> {
    let base = unique_compat_fixture_root("native-unicode")?;
    let root = build_native_root_fixture(&base.path, "it's ünïcødé 日本語 😀/repo")?;
    assert_lsp_refresh_publishes_under_root(&root)
}

/// Compare the full decoded fixture paths, not a root-relative suffix. Valid
/// URI encodings may differ; Windows paths also need case/separator folding.
/// This lexical comparison still works after the fixture file is deleted.
fn same_fixture_file_uri(left: &str, right: &str) -> bool {
    let (Some(left), Some(right)) = (editor_uri_path(left), editor_uri_path(right)) else {
        return false;
    };
    #[cfg(windows)]
    {
        let normalize = |path: PathBuf| path.to_string_lossy().replace('\\', "/").to_lowercase();
        normalize(left) == normalize(right)
    }
    #[cfg(not(windows))]
    {
        left == right
    }
}

/// #16323: an encoded and a literal drive colon name the same file, and a
/// different directory or file does not.
#[test]
fn fixture_uri_match_accepts_an_encoding_alias_and_refuses_another_file() {
    // The drive is spliced in so the source holds no local path.
    let drive = 'd';
    let requested = format!("file:///{drive}%3A/fixture/src/lib.rs");
    let published = format!("file:///{drive}:/fixture/src/lib.rs");
    assert_ne!(requested, published);
    assert!(same_fixture_file_uri(&published, &requested));
    assert!(!same_fixture_file_uri(
        &format!("file:///{drive}:/another/src/lib.rs"),
        &requested
    ));
    assert!(!same_fixture_file_uri(
        &format!("file:///{drive}:/fixture/src/main.rs"),
        &requested
    ));
}

/// Reads publishes until one whose full decoded path is `expected` satisfies
/// `accept` (given its diagnostic count), failing at `ANALYSIS_TIMEOUT`.
fn await_publish_for(
    session: &mut LspSession,
    expected: &str,
    waiting_for: &str,
    pending_response: Option<u64>,
    accept: impl Fn(usize) -> bool,
) -> Result<(), String> {
    let deadline = Instant::now() + ANALYSIS_TIMEOUT;
    await_publish_and_response(
        || session.await_message(deadline, waiting_for),
        expected,
        pending_response,
        accept,
    )
}

/// A refresh publishes diagnostics and returns a response on independent
/// output paths. Observe both before issuing another request; neither arrival
/// order may discard the other obligation. No response is expected for a
/// watched-file notification.
fn await_publish_and_response(
    mut next: impl FnMut() -> Result<serde_json::Value, String>,
    expected: &str,
    mut pending_response: Option<u64>,
    accept: impl Fn(usize) -> bool,
) -> Result<(), String> {
    let mut published = false;
    while !published || pending_response.is_some() {
        let message = next()?;
        if message.get("result").is_some() || message.get("error").is_some() {
            let id = message.get("id").and_then(serde_json::Value::as_u64);
            if pending_response.is_none() || id != pending_response {
                return Err(format!(
                    "unexpected response while awaiting publication: {message}"
                ));
            }
            expect_result(&message, "ripr.refresh")?;
            pending_response = None;
            continue;
        }
        if message.get("method").and_then(serde_json::Value::as_str)
            != Some("textDocument/publishDiagnostics")
        {
            continue;
        }
        let names_expected = message
            .pointer("/params/uri")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|uri| same_fixture_file_uri(uri, expected));
        let accepted = message
            .pointer("/params/diagnostics")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|diagnostics| accept(diagnostics.len()));
        published |= names_expected && accepted;
    }
    Ok(())
}

#[path = "lsp_lifecycle/publication_response_order.rs"]
mod publication_response_order;

#[cfg(all(
    feature = "lang-rust",
    feature = "lang-python",
    feature = "lang-typescript"
))]
#[path = "lsp_lifecycle/incremental_differential.rs"]
mod incremental_differential;

#[path = "lsp_lifecycle/stale_reads.rs"]
mod stale_reads;

#[path = "lsp_lifecycle/open_untracked_file.rs"]
mod open_untracked_file;

/// #14099: a file that is not open has no document-sync path. Deleting it
/// outside the editor reaches the server only as a watched-file event, and
/// the server must then retract the diagnostics it published for that file
/// without waiting for a manual refresh. A watched-file event for the same
/// file while its bytes are unchanged (a `touch`) is sent first and settled
/// with a refresh round-trip while the file still exists: it must not be what
/// clears the rows, so the empty publish is awaited only after the delete.
#[test]
fn deleting_an_unopened_file_outside_the_editor_retracts_its_diagnostics() -> Result<(), String> {
    let base = unique_compat_fixture_root("external-delete")?;
    let root = build_native_root_fixture(&base.path, "repo")?;
    let relative = Path::new("src").join("lib.rs");
    let lib = root.join(&relative);
    let lib_uri = editor_file_uri(&lib)?;
    let mut session = start_session_with_published_diagnostics(&root, &relative)?;

    // Unchanged bytes: the touch itself schedules nothing. Settle it with an
    // explicit refresh while the file still exists so a delayed touch cannot
    // observe the deletion and satisfy the retraction assertion instead.
    session.notify(
        "workspace/didChangeWatchedFiles",
        Some(serde_json::json!({"changes": [{"uri": lib_uri, "type": 2}]})),
    )?;
    let touch_refresh_id = fire(
        &mut session,
        "workspace/executeCommand",
        serde_json::json!({"command": "ripr.refresh", "arguments": []}),
    )?;
    await_publish_for(
        &mut session,
        &lib_uri,
        "the post-touch diagnostics and refresh response",
        Some(touch_refresh_id),
        |count| count > 0,
    )?;

    fs::remove_file(&lib).map_err(|err| format!("delete fixture file failed: {err}"))?;
    session.notify(
        "workspace/didChangeWatchedFiles",
        Some(serde_json::json!({"changes": [{"uri": lib_uri, "type": 3}]})),
    )?;
    await_publish_for(
        &mut session,
        &lib_uri,
        "the retraction for the deleted file (no manual refresh was sent)",
        None,
        |count| count == 0,
    )?;
    shutdown_exit_and_wait(&mut session)
}

/// #14099: a folder deleted as one entry reaches the server as an event for
/// the folder, never for the files it held. The diagnostics published for a
/// file inside it must still be retracted without a manual refresh. The
/// folder event is sent before the folder is removed, so it must not be what
/// clears the rows.
#[test]
fn deleting_a_folder_outside_the_editor_retracts_the_diagnostics_below_it() -> Result<(), String> {
    let base = unique_compat_fixture_root("external-folder-delete")?;
    let root = build_native_root_fixture(&base.path, "repo")?;
    let relative = Path::new("src").join("lib.rs");
    let folder = root.join("src");
    let folder_uri = editor_file_uri(&folder)?;
    let lib_uri = editor_file_uri(&root.join(&relative))?;
    let mut session = start_session_with_published_diagnostics(&root, &relative)?;

    // The folder still exists: not a deletion, nothing to refresh.
    session.notify(
        "workspace/didChangeWatchedFiles",
        Some(serde_json::json!({"changes": [{"uri": folder_uri, "type": 3}]})),
    )?;
    fs::remove_dir_all(&folder).map_err(|err| format!("delete fixture folder failed: {err}"))?;
    session.notify(
        "workspace/didChangeWatchedFiles",
        Some(serde_json::json!({"changes": [{"uri": folder_uri, "type": 3}]})),
    )?;
    await_publish_for(
        &mut session,
        &lib_uri,
        "the retraction for the file below the deleted folder (no manual refresh was sent)",
        None,
        |count| count == 0,
    )?;
    shutdown_exit_and_wait(&mut session)
}

/// VS Code keeps a deleted file's editor open and sends no `didClose`, so the
/// watched-file events are the only signal for an open document too: the
/// deletion retracts the findings (this session is a push client without
/// version support), and the same bytes coming back serve them again with no
/// save and no manual refresh.
#[test]
fn deleting_and_restoring_an_open_file_retracts_and_restores_its_findings() -> Result<(), String> {
    let base = unique_compat_fixture_root("open-delete-restore")?;
    let root = build_native_root_fixture(&base.path, "repo")?;
    let relative = Path::new("src").join("lib.rs");
    let lib = root.join(&relative);
    let lib_uri = editor_file_uri(&lib)?;
    let mut session = start_session_with_published_diagnostics(&root, &relative)?;
    let source = fs::read_to_string(&lib).map_err(|err| format!("read fixture: {err}"))?;
    session.notify(
        "textDocument/didOpen",
        Some(serde_json::json!({"textDocument": {
            "uri": lib_uri, "languageId": "rust", "version": 1, "text": source
        }})),
    )?;

    fs::remove_file(&lib).map_err(|err| format!("delete fixture file failed: {err}"))?;
    session.notify(
        "workspace/didChangeWatchedFiles",
        Some(serde_json::json!({"changes": [{"uri": lib_uri, "type": 3}]})),
    )?;
    await_publish_for(
        &mut session,
        &lib_uri,
        "the retraction for the deleted open file",
        None,
        |count| count == 0,
    )?;

    fs::write(&lib, &source).map_err(|err| format!("restore fixture file failed: {err}"))?;
    session.notify(
        "workspace/didChangeWatchedFiles",
        Some(serde_json::json!({"changes": [{"uri": lib_uri, "type": 1}]})),
    )?;
    let deadline = Instant::now() + ANALYSIS_TIMEOUT;
    loop {
        let message = session.await_message(deadline, "the findings of the restored open file")?;
        let findings_back = message
            .pointer("/params/uri")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|uri| same_fixture_file_uri(uri, &lib_uri))
            && message
                .pointer("/params/diagnostics")
                .and_then(serde_json::Value::as_array)
                .is_some_and(|rows| {
                    !rows.is_empty()
                        && rows
                            .iter()
                            .all(|row| row["code"] != "ripr-diagnostic-quarantine-withdrawn")
                });
        if findings_back {
            break;
        }
    }
    shutdown_exit_and_wait(&mut session)
}

/// Start the server on `root`, refresh once, and return after the first
/// non-empty publish for `relative`. The refresh response and that publish
/// arrive in either order; both are consumed here, or a late response is read
/// by `shutdown` as a stray id (#14467 CI).
fn start_session_with_published_diagnostics(
    root: &Path,
    relative: &Path,
) -> Result<LspSession, String> {
    let root_uri = editor_file_uri(root)?;
    let mut session = LspSession::spawn()?;
    let initialize = session.request(
        "initialize",
        serde_json::json!({
            "processId": null,
            "rootUri": root_uri,
            "initializationOptions": {
                "baseRef": "HEAD~1",
                "checkMode": "instant",
                "diagnosticProfile": "full"
            },
            "capabilities": {},
        }),
    )?;
    expect_result(&initialize, "initialize")?;
    session.notify("initialized", Some(serde_json::json!({})))?;
    let refresh_id = fire(
        &mut session,
        "workspace/executeCommand",
        serde_json::json!({"command": "ripr.refresh", "arguments": []}),
    )?;
    let deadline = Instant::now() + ANALYSIS_TIMEOUT;
    let (mut refreshed, mut published) = (false, false);
    while !(refreshed && published) {
        let message = session.await_message(deadline, "the refresh and the first diagnostics")?;
        if message.get("id").and_then(serde_json::Value::as_u64) == Some(refresh_id) {
            expect_result(&message, "ripr.refresh")?;
            refreshed = true;
            continue;
        }
        if message.get("method").and_then(serde_json::Value::as_str)
            == Some("textDocument/publishDiagnostics")
        {
            let names_expected = message
                .pointer("/params/uri")
                .and_then(serde_json::Value::as_str)
                .and_then(editor_uri_path)
                .is_some_and(|path| path.ends_with(relative));
            let count = message
                .pointer("/params/diagnostics")
                .and_then(serde_json::Value::as_array)
                .map_or(0, Vec::len);
            published |= names_expected && count > 0;
        }
    }
    Ok(session)
}

/// Refresh under a root past `MAX_PATH`. Windows cannot start git there and
/// 0.11 does not claim it can (#4350, a 0.11 non-claim in #2766), so on
/// Windows the control pins the actionable limitation the server reports;
/// everywhere else the root must publish like any other.
#[test]
fn refresh_under_a_root_beyond_max_path_publishes_or_names_the_windows_path_limit()
-> Result<(), String> {
    let base = unique_compat_fixture_root("native-long")?;
    let segment = "long-path-segment-0123456789-abcdefghijklmnopqrstuvwxyz";
    let relative = format!("{segment}-0/{segment}-1/{segment}-2/{segment}-3/{segment}-4/repo");
    let root = build_native_root_fixture(&base.path, &relative)?;
    let length = root.as_os_str().len();
    if length <= 260 {
        return Err(format!(
            "fixture setup: long root is only {length} bytes, not beyond MAX_PATH"
        ));
    }
    if cfg!(windows) {
        assert_lsp_refresh_names_the_windows_path_limit(&root)
    } else {
        assert_lsp_refresh_publishes_under_root(&root)
    }
}

/// Refresh under an overlong Windows root commits no snapshot, publishes no
/// diagnostic for the changed file, and reports the MAX_PATH limit as the
/// analysis failure the editor shows.
fn assert_lsp_refresh_names_the_windows_path_limit(root: &Path) -> Result<(), String> {
    let root_uri = editor_file_uri(root)?;
    let mut session = LspSession::spawn()?;
    let initialize = session.request(
        "initialize",
        serde_json::json!({
            "processId": null,
            "rootUri": root_uri,
            "initializationOptions": {
                "baseRef": "HEAD~1",
                "checkMode": "instant",
                "diagnosticProfile": "full"
            },
            "capabilities": {},
        }),
    )?;
    expect_result(&initialize, "initialize")?;
    session.notify("initialized", Some(serde_json::json!({})))?;

    let refresh_id = fire(
        &mut session,
        "workspace/executeCommand",
        serde_json::json!({"command": "ripr.refresh", "arguments": []}),
    )?;
    let deadline = Instant::now() + ANALYSIS_TIMEOUT;
    let mut nonempty_publications = Vec::new();
    loop {
        let message = session.await_message(deadline, "ripr.refresh response")?;
        if message.get("method").and_then(serde_json::Value::as_str)
            == Some("textDocument/publishDiagnostics")
        {
            if message
                .pointer("/params/diagnostics")
                .and_then(serde_json::Value::as_array)
                .is_some_and(|diagnostics| !diagnostics.is_empty())
            {
                nonempty_publications.push(message);
            }
            continue;
        }
        if message.get("id").and_then(serde_json::Value::as_u64) == Some(refresh_id) {
            break;
        }
    }
    if !nonempty_publications.is_empty() {
        return Err(format!(
            "refresh under an overlong Windows root must publish no diagnostics: \
             {nonempty_publications:?}"
        ));
    }

    let status = execute_compat_command(&mut session, "ripr.collectWorkspaceStatus")?;
    check_workspace_status_envelope(&status, "overlong Windows root")?;
    if status.get("run_status").and_then(serde_json::Value::as_str) != Some("no_snapshot") {
        return Err(format!(
            "refresh under a {}-byte root committed a snapshot; #4350's MAX_PATH non-claim no \
             longer holds, so this control must assert publication again: {status}",
            root.as_os_str().len()
        ));
    }
    let message = status
        .pointer("/analysis_status/failure/message")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| format!("refresh failure must carry a message: {status}"))?;
    // The server bounds client-visible failure text to 240 characters. The
    // message leads with the remedy so the editor keeps it along with the
    // limit (#4350; the earlier wording lost the remedy, observed natively on
    // 0fc223b). Pin what the editor receives.
    let named = message
        .contains("failed to run git: clone or move the repository to a shorter path; ")
        && message.contains("over the 258 Windows allows for a working directory (MAX_PATH)");
    if !named {
        return Err(format!(
            "refresh failure must name the remedy and the MAX_PATH limit: {message}"
        ));
    }
    shutdown_exit_and_wait(&mut session)
}

// ── Startup disclosure of a blocked workspace root ──
//
// tower-lsp-server drops custom notifications while `initialize` runs, so a
// root that blocks analysis must be disclosed from `initialized`. A generic
// editor (no `riprEditor` block) sees nothing else: no diagnostics, and hover
// falls back to generic text.

/// Collects server notifications until `done` holds for the collected set,
/// then keeps reading for `settle` so a negative assertion also sees any
/// message the same handler sends right after the awaited one.
fn collect_notifications(
    session: &mut LspSession,
    done: impl Fn(&[serde_json::Value]) -> bool,
    settle: Duration,
) -> Result<Vec<serde_json::Value>, String> {
    let deadline = Instant::now() + RESPONSE_TIMEOUT;
    let mut notifications = Vec::new();
    while !done(&notifications) {
        let message = session.await_message(deadline, "startup notifications")?;
        if message.get("method").is_some() && message.get("id").is_none() {
            notifications.push(message);
        }
    }
    let settle_deadline = Instant::now() + settle;
    while let Ok(message) = session.await_message(settle_deadline, "settle window") {
        if message.get("method").is_some() && message.get("id").is_none() {
            notifications.push(message);
        }
    }
    Ok(notifications)
}

const STARTUP_SETTLE: Duration = Duration::from_secs(2);

fn messages_of<'a>(notifications: &'a [serde_json::Value], method: &str) -> Vec<&'a str> {
    notifications
        .iter()
        .filter(|message| message.get("method").and_then(serde_json::Value::as_str) == Some(method))
        .filter_map(|message| {
            message
                .pointer("/params/message")
                .and_then(serde_json::Value::as_str)
        })
        .collect()
}

fn startup_root_states(notifications: &[serde_json::Value]) -> Vec<&str> {
    notifications
        .iter()
        .filter(|message| {
            message.get("method").and_then(serde_json::Value::as_str) == Some("ripr/analysisStatus")
        })
        .filter_map(|message| {
            message
                .pointer("/params/root_state")
                .and_then(serde_json::Value::as_str)
        })
        .collect()
}

fn initialize_with(
    session: &mut LspSession,
    params: serde_json::Value,
    done: impl Fn(&[serde_json::Value]) -> bool,
) -> Result<Vec<serde_json::Value>, String> {
    let response = session.request("initialize", params)?;
    expect_result(&response, "initialize")?;
    session.notify("initialized", Some(serde_json::json!({})))?;
    collect_notifications(session, done, STARTUP_SETTLE)
}

/// Native `Path::display()` uses `\` on Windows. The LSP warning lists folders
/// with `/` even when the stored path came from a Windows URI decode. Match
/// the warning against the slash-normalized display form so both platforms
/// can pin that each named folder appears (#5241).
fn slash_normalized_display(path: &Path) -> String {
    path.display().to_string().replace('\\', "/")
}

fn warning_names_both_workspace_folders(warning: &str, first: &Path, second: &Path) -> bool {
    let first_name = slash_normalized_display(first);
    let second_name = slash_normalized_display(second);
    first_name != second_name && warning.contains(&first_name) && warning.contains(&second_name)
}

/// Models the native-Windows `display()` / forward-slash warning mismatch on
/// any host: a `PathBuf` built from backslash text still `display()`s those
/// backslashes, so a naive `contains(display())` misses the `/` warning.
/// Drive-letter shapes are assembled from parts: `check-local-context`
/// forbids drive-letter path literals in tracked files.
#[test]
fn workspace_folder_warning_match_is_separator_safe_and_requires_both_names() {
    let drive = "H:";
    let first = PathBuf::from(format!("{drive}{}tmp{}ripr-lsp-ambiguous-a-1", '\\', '\\'));
    let second = PathBuf::from(format!("{drive}{}tmp{}ripr-lsp-ambiguous-b-2", '\\', '\\'));
    let first_listed = format!("{drive}/tmp/ripr-lsp-ambiguous-a-1");
    let second_listed = format!("{drive}/tmp/ripr-lsp-ambiguous-b-2");
    let warning = format!("Folders: {first_listed}, {second_listed}");
    assert!(
        first.display().to_string().contains('\\'),
        "this control models Windows Path::display() backslashes"
    );
    assert!(
        !warning.contains(&first.display().to_string()),
        "raw display() must not match the forward-slash warning"
    );
    assert!(
        !warning.contains(&second.display().to_string()),
        "raw display() must not match the forward-slash warning"
    );
    assert!(warning_names_both_workspace_folders(
        &warning, &first, &second
    ));
    assert!(!warning_names_both_workspace_folders(
        &format!("Folders: {first_listed}"),
        &first,
        &second
    ));
    assert!(!warning_names_both_workspace_folders(
        &format!("Folders: {second_listed}"),
        &first,
        &second
    ));
    assert!(!warning_names_both_workspace_folders(
        &format!("Folders: {drive}/tmp"),
        &first,
        &second
    ));
    assert!(!warning_names_both_workspace_folders(
        &warning, &first, &first
    ));
}

#[test]
fn two_workspace_folders_warn_a_generic_client_at_startup() -> Result<(), String> {
    let first = unique_compat_fixture_root("ambiguous-a")?;
    let second = unique_compat_fixture_root("ambiguous-b")?;
    let mut session = LspSession::spawn()?;
    let notifications = initialize_with(
        &mut session,
        serde_json::json!({
            "processId": null,
            "rootUri": compat_file_uri(&first.path)?,
            "workspaceFolders": [
                {"uri": compat_file_uri(&first.path)?, "name": "a"},
                {"uri": compat_file_uri(&second.path)?, "name": "b"},
            ],
            "capabilities": {},
        }),
        |seen: &[serde_json::Value]| !messages_of(seen, "window/showMessage").is_empty(),
    )?;
    let shown = messages_of(&notifications, "window/showMessage");
    if shown.len() != 1 || !shown[0].contains("workspace_ambiguous") {
        return Err(format!(
            "expected one workspace_ambiguous window/showMessage, got: {notifications:?}"
        ));
    }
    if !warning_names_both_workspace_folders(shown[0], &first.path, &second.path) {
        return Err(format!("warning must name the folders, got: {}", shown[0]));
    }
    if !messages_of(&notifications, "window/logMessage")
        .iter()
        .any(|message| message.contains("workspace_ambiguous"))
    {
        return Err(format!(
            "expected the warning in the log too, got: {notifications:?}"
        ));
    }
    if !startup_root_states(&notifications).contains(&"workspace_ambiguous") {
        return Err(format!(
            "expected a ripr/analysisStatus with root_state workspace_ambiguous, got: {notifications:?}"
        ));
    }
    session.request("shutdown", serde_json::Value::Null)?;
    shutdown_exit_and_wait(&mut session)
}

// ── Workspace-folder membership bounds (#4483) ──

/// Must stay aligned with `lsp/workspace_folder_bounds.rs`.
const WORKSPACE_FOLDER_ENTRY_LIMIT: usize = 64;

#[test]
fn initialize_rejects_workspace_folder_membership_over_limit_on_real_binary() -> Result<(), String>
{
    let folders: Vec<serde_json::Value> = (0..=WORKSPACE_FOLDER_ENTRY_LIMIT)
        .map(|index| {
            serde_json::json!({
                "uri": format!("file:///ripr-wf-cap/{index}"),
                "name": format!("f{index}"),
            })
        })
        .collect();
    let mut session = LspSession::spawn()?;
    let notifications = initialize_with(
        &mut session,
        serde_json::json!({
            "processId": null,
            "workspaceFolders": folders,
            "capabilities": {},
        }),
        |seen: &[serde_json::Value]| {
            messages_of(seen, "window/showMessage")
                .iter()
                .any(|message| message.contains("membership_capacity_exceeded"))
        },
    )?;
    let shown = messages_of(&notifications, "window/showMessage");
    let warning = shown
        .iter()
        .find(|message| message.contains("membership_capacity_exceeded"))
        .ok_or_else(|| format!("expected membership_capacity_exceeded warning, got: {shown:?}"))?;
    if warning.len() > 512 {
        return Err(format!(
            "rejection warning must stay bounded, got {} bytes",
            warning.len()
        ));
    }
    if warning.contains("file:///ripr-wf-cap/") {
        return Err("rejection warning must not echo hostile folder URIs".to_string());
    }
    shutdown_exit_and_wait(&mut session)
}

#[test]
fn missing_workspace_root_warns_a_generic_client_at_startup() -> Result<(), String> {
    let mut session = LspSession::spawn()?;
    let notifications = initialize_with(
        &mut session,
        initialize_params(),
        |seen: &[serde_json::Value]| !messages_of(seen, "window/showMessage").is_empty(),
    )?;
    let shown = messages_of(&notifications, "window/showMessage");
    if shown.len() != 1 || !shown[0].contains("root_unavailable") {
        return Err(format!(
            "expected one root_unavailable window/showMessage, got: {notifications:?}"
        ));
    }
    if !startup_root_states(&notifications).contains(&"root_unavailable") {
        return Err(format!(
            "expected a ripr/analysisStatus with root_state root_unavailable, got: {notifications:?}"
        ));
    }
    session.request("shutdown", serde_json::Value::Null)?;
    shutdown_exit_and_wait(&mut session)
}

#[test]
fn ripr_editor_client_gets_the_blocked_root_in_the_log_only() -> Result<(), String> {
    let mut session = LspSession::spawn()?;
    let notifications = initialize_with(
        &mut session,
        serde_json::json!({
            "processId": null,
            "rootUri": null,
            "capabilities": {"experimental": {"riprEditor": {"version": "0.1", "commands": []}}},
        }),
        |seen: &[serde_json::Value]| {
            messages_of(seen, "window/logMessage")
                .iter()
                .any(|message| message.contains("root_unavailable"))
        },
    )?;
    if !messages_of(&notifications, "window/showMessage").is_empty() {
        return Err(format!(
            "the riprEditor integration renders root state itself; no showMessage expected, got: {notifications:?}"
        ));
    }
    if !messages_of(&notifications, "window/logMessage")
        .iter()
        .any(|message| message.contains("root_unavailable"))
    {
        return Err(format!("expected the log warning, got: {notifications:?}"));
    }
    session.request("shutdown", serde_json::Value::Null)?;
    shutdown_exit_and_wait(&mut session)
}

#[test]
fn single_workspace_root_starts_without_a_root_warning() -> Result<(), String> {
    let root = unique_compat_fixture_root("single-root")?;
    let mut session = LspSession::spawn()?;
    let notifications = initialize_with(
        &mut session,
        serde_json::json!({
            "processId": null,
            "rootUri": compat_file_uri(&root.path)?,
            "workspaceFolders": [{"uri": compat_file_uri(&root.path)?, "name": "only"}],
            "capabilities": {},
        }),
        |seen: &[serde_json::Value]| startup_root_states(seen).contains(&"selected_single_root"),
    )?;
    if !messages_of(&notifications, "window/showMessage").is_empty() {
        return Err(format!(
            "a single root must not warn, got: {notifications:?}"
        ));
    }
    if !startup_root_states(&notifications).contains(&"selected_single_root") {
        return Err(format!(
            "expected the startup ripr/analysisStatus for the selected root, got: {notifications:?}"
        ));
    }
    session.request("shutdown", serde_json::Value::Null)?;
    shutdown_exit_and_wait(&mut session)
}

/// `ripr/listActionableItems` over the real wire before and after a refresh
/// that commits a snapshot (#7146). Pre-refresh the request must disclose
/// the honest `no_snapshot` shape (the same fail-closed shape the agentic
/// bench pins); post-refresh it must answer the `actionable_items` success
/// envelope whose `snapshot_id` echoes the refreshed snapshot. A real
/// refresh producing a snapshot the handler misreads would pass the
/// handler-level tests; this journey is the wire witness.
#[test]
fn list_actionable_items_wire_journey_around_refresh() -> Result<(), String> {
    let base = unique_compat_fixture_root("list-actionable")?;
    let root = build_native_root_fixture(&base.path, "repo")?;
    let root_uri = editor_file_uri(&root)?;
    let mut session = LspSession::spawn()?;
    let initialize = session.request(
        "initialize",
        serde_json::json!({
            "processId": null,
            "rootUri": root_uri,
            "initializationOptions": {
                "baseRef": "HEAD~1",
                "checkMode": "instant",
                "diagnosticProfile": "full"
            },
            "capabilities": {},
        }),
    )?;
    expect_result(&initialize, "initialize")?;
    // #1928: this client sent no `riprAgent` block, so it is never told the
    // private request name; the handler still answers when it is called.
    if initialize.to_string().contains("listActionableItems") {
        return Err(format!(
            "initialize named the private request to a generic client: {initialize}"
        ));
    }
    session.notify("initialized", Some(serde_json::json!({})))?;

    // Pre-refresh: the honest no-snapshot shape, never a success envelope.
    let pre = session.request("ripr/listActionableItems", serde_json::json!({}))?;
    let pre_result = expect_result(&pre, "ripr/listActionableItems")?;
    if pre_result
        .pointer("/error/kind")
        .and_then(serde_json::Value::as_str)
        != Some("no_snapshot")
    {
        return Err(format!(
            "pre-refresh listActionableItems must disclose the honest no_snapshot shape: {pre}"
        ));
    }

    // Refresh commits the snapshot. The fixture-setup guard requires the
    // refresh to publish diagnostics, so `selected_count >= 1` below is a
    // real budget selection, not a vacuous count over an empty snapshot.
    let refresh_id = fire(
        &mut session,
        "workspace/executeCommand",
        serde_json::json!({"command": "ripr.refresh", "arguments": []}),
    )?;
    let (published, refresh) =
        collect_publishes_until_response(&mut session, refresh_id, "ripr.refresh response")?;
    expect_result(&refresh, "ripr.refresh")?;
    if !published.iter().any(|(_, count)| *count > 0) {
        return Err(format!(
            "fixture setup: refresh must publish diagnostics before the listing can select them: {published:?}"
        ));
    }

    // The independent snapshot identity for the echo assertion: the same
    // generation string `ripr.refresh` committed, served by the status
    // surface rather than the listing under test.
    let status = session.request(
        "workspace/executeCommand",
        serde_json::json!({"command": "ripr.collectWorkspaceStatus", "arguments": []}),
    )?;
    let status_result = expect_result(&status, "ripr.collectWorkspaceStatus")?;
    let expected_snapshot = status_result
        .pointer("/analysis_status/snapshot_id")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| {
            format!("post-refresh: workspace status must carry the committed snapshot id: {status}")
        })?;

    let listed = session.request("ripr/listActionableItems", serde_json::json!({}))?;
    let listed_result = expect_result(&listed, "ripr/listActionableItems")?;
    if listed_result
        .get("status")
        .and_then(serde_json::Value::as_str)
        != Some("ok")
    {
        return Err(format!(
            "post-refresh listActionableItems must answer status ok: {listed}"
        ));
    }
    if listed_result
        .get("kind")
        .and_then(serde_json::Value::as_str)
        != Some("actionable_items")
    {
        return Err(format!(
            "post-refresh listActionableItems must answer kind actionable_items: {listed}"
        ));
    }
    let selected_count = listed_result
        .get("selected_count")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| {
            format!("post-refresh listActionableItems must carry a selected_count: {listed}")
        })?;
    if selected_count < 1 {
        return Err(format!(
            "post-refresh listActionableItems must select at least one item: {listed}"
        ));
    }
    if listed_result
        .get("snapshot_id")
        .and_then(serde_json::Value::as_str)
        != Some(expected_snapshot)
    {
        return Err(format!(
            "post-refresh listActionableItems must echo the refreshed snapshot id {expected_snapshot:?}: {listed}"
        ));
    }
    shutdown_exit_and_wait(&mut session)
}

// ── #11832: language-neutral changed-line budget over the real LSP wire ──

/// Baseline plus six added Python lines. The parser budget counts added and
/// removed payloads, so a lowered `RIPR_MAX_DIFF_CHANGED_LINES=5` must stop
/// before analysis; the same diff under 1000 must not trip this ceiling.
const OVERSIZED_PYTHON_BASELINE: &str = "def score():\n    return 0\n";
const OVERSIZED_PYTHON_CHANGED: &str = "def score():\n    return 0\ndef extra_a():\n    return 1\ndef extra_b():\n    return 2\ndef extra_c():\n    return 3\n";
const OVERSIZED_PYTHON_RELATIVE: &str = "pkg/app.py";

fn build_one_file_python_worktree_diff(root: &Path) -> Result<PathBuf, String> {
    let relative = Path::new(OVERSIZED_PYTHON_RELATIVE);
    let parent = root.join(
        relative
            .parent()
            .ok_or_else(|| "python fixture path has no parent".to_string())?,
    );
    fs::create_dir_all(&parent)
        .map_err(|err| format!("create python fixture parent failed: {err}"))?;
    let file = root.join(relative);
    fs::write(&file, OVERSIZED_PYTHON_BASELINE)
        .map_err(|err| format!("write python baseline failed: {err}"))?;
    run_compat_git(root, &["init", "-q"])?;
    run_compat_git(root, &["config", "user.email", "ripr@example.invalid"])?;
    run_compat_git(root, &["config", "user.name", "RIPR Test"])?;
    run_compat_git(root, &["add", OVERSIZED_PYTHON_RELATIVE])?;
    run_compat_git(root, &["commit", "-q", "-m", "baseline"])?;
    fs::write(&file, OVERSIZED_PYTHON_CHANGED)
        .map_err(|err| format!("write python change failed: {err}"))?;
    Ok(file)
}

fn is_terminal_analysis_attempt(message: &serde_json::Value) -> bool {
    message.get("method").and_then(serde_json::Value::as_str) == Some("ripr/analysisStatus")
        && message
            .pointer("/params/attempt_id")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|id| !id.is_empty())
        && matches!(
            message
                .pointer("/params/state")
                .and_then(serde_json::Value::as_str),
            Some("succeeded" | "failed" | "cancelled" | "stopped")
        )
}

#[test]
fn startup_status_is_not_a_terminal_analysis_attempt() -> Result<(), String> {
    let status = |state: &str, attempt_id: Option<&str>| {
        serde_json::json!({
            "method": "ripr/analysisStatus",
            "params": { "state": state, "attempt_id": attempt_id }
        })
    };
    if is_terminal_analysis_attempt(&status("stopped", None))
        || is_terminal_analysis_attempt(&status("stopped", Some("")))
        || is_terminal_analysis_attempt(&status("running", Some("2")))
        || !is_terminal_analysis_attempt(&status("succeeded", Some("2")))
    {
        return Err(
            "only a terminal status for an actual analysis attempt should finish the wait"
                .to_string(),
        );
    }
    Ok(())
}

/// Open and save the changed Python file, then return the last terminal
/// `ripr/analysisStatus` plus every `textDocument/publishDiagnostics` seen
/// while waiting. Uses the existing bounded await helpers, not a sleep.
fn open_save_and_read_terminal_status(
    session: &mut LspSession,
    root_uri: &str,
    file_uri: &str,
) -> Result<(serde_json::Value, Vec<serde_json::Value>), String> {
    let initialize = session.request(
        "initialize",
        serde_json::json!({
            "processId": null,
            "rootUri": root_uri,
            "initializationOptions": {
                "baseRef": "HEAD",
                "checkMode": "instant",
                "diagnosticProfile": "full"
            },
            "capabilities": {},
        }),
    )?;
    expect_result(&initialize, "initialize")?;
    session.notify("initialized", Some(serde_json::json!({})))?;
    session.notify(
        "textDocument/didOpen",
        Some(serde_json::json!({
            "textDocument": {
                "uri": file_uri,
                "languageId": "python",
                "version": 1,
                "text": OVERSIZED_PYTHON_CHANGED,
            }
        })),
    )?;
    session.notify(
        "textDocument/didSave",
        Some(serde_json::json!({
            "textDocument": { "uri": file_uri },
            "text": OVERSIZED_PYTHON_CHANGED,
        })),
    )?;

    // Initialization can publish stopped/no_snapshot before the save's attempt starts.
    let deadline = Instant::now() + ANALYSIS_TIMEOUT;
    let mut published = Vec::new();
    let mut terminal: Option<serde_json::Value> = None;
    while terminal.is_none() {
        let message = session.await_message(deadline, "terminal ripr/analysisStatus")?;
        if message.get("method").and_then(serde_json::Value::as_str)
            == Some("textDocument/publishDiagnostics")
        {
            published.push(message);
            continue;
        }
        if is_terminal_analysis_attempt(&message) {
            terminal = Some(message);
        }
    }
    // Same settle pattern as `collect_notifications`: a later didSave
    // terminal status, if the server emits one, replaces the first.
    let settle_deadline = Instant::now() + STARTUP_SETTLE;
    while let Ok(message) = session.await_message(settle_deadline, "analysis settle window") {
        if message.get("method").and_then(serde_json::Value::as_str)
            == Some("textDocument/publishDiagnostics")
        {
            published.push(message);
            continue;
        }
        if is_terminal_analysis_attempt(&message) {
            terminal = Some(message);
        }
    }
    let status = terminal
        .ok_or_else(|| "expected a terminal ripr/analysisStatus after open/save".to_string())?;
    let params = status
        .get("params")
        .cloned()
        .ok_or_else(|| format!("ripr/analysisStatus must carry params: {status}"))?;
    Ok((params, published))
}

fn names_changed_line_budget(value: &serde_json::Value) -> bool {
    value.to_string().contains("RIPR_MAX_DIFF_CHANGED_LINES")
}

fn python_file_finding_diagnostics<'a>(
    published: &'a [serde_json::Value],
    file_uri: &str,
) -> Vec<&'a serde_json::Value> {
    published
        .iter()
        .filter(|message| {
            message
                .pointer("/params/uri")
                .and_then(serde_json::Value::as_str)
                == Some(file_uri)
        })
        .filter_map(|message| message.pointer("/params/diagnostics"))
        .filter_map(serde_json::Value::as_array)
        .flatten()
        .filter(|diagnostic| {
            let code = diagnostic.get("code").and_then(serde_json::Value::as_str);
            if matches!(
                code,
                Some(
                    "ripr-scope-diff-oversized"
                        | "ripr-diagnostic-analysis-pending"
                        | "ripr-diagnostic-analysis-failed"
                )
            ) {
                return false;
            }
            diagnostic
                .pointer("/data/kind")
                .and_then(serde_json::Value::as_str)
                != Some("delivery_limitation")
        })
        .collect()
}

fn assert_typed_limited_changed_line_budget(
    status: &serde_json::Value,
    published: &[serde_json::Value],
    file_uri: &str,
) -> Result<(), String> {
    if status.get("run_status").and_then(serde_json::Value::as_str) != Some("limited") {
        return Err(format!(
            "over-budget non-Rust diff must report run_status=limited, got: {status}"
        ));
    }
    match status.get("analysis_outcome") {
        None | Some(serde_json::Value::Null) => {}
        Some(outcome) => {
            let kind = outcome.get("kind").and_then(serde_json::Value::as_str);
            if matches!(
                kind,
                Some(
                    "complete_no_findings"
                        | "complete_with_findings"
                        | "no_scope"
                        | "no_changed_lines"
                        | "no_behavioral_candidates"
                )
            ) {
                return Err(format!(
                    "over-budget non-Rust diff must not report a complete analysis_outcome kind, got: {status}"
                ));
            }
        }
    }
    if !names_changed_line_budget(status) {
        return Err(format!(
            "limited outcome must name the RIPR_MAX_DIFF_CHANGED_LINES budget: {status}"
        ));
    }
    let components = status
        .get("components")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| format!("limited outcome must carry components: {status}"))?;
    let diff = components.iter().find(|component| {
        component
            .get("component")
            .and_then(serde_json::Value::as_str)
            == Some("diff")
    });
    let Some(diff) = diff else {
        return Err(format!(
            "limited outcome must carry a diff component: {status}"
        ));
    };
    if diff.get("kind").and_then(serde_json::Value::as_str) != Some("diff_scope_oversized") {
        return Err(format!(
            "diff component kind must be diff_scope_oversized: {status}"
        ));
    }
    if diff
        .get("findings_trustworthy")
        .and_then(serde_json::Value::as_bool)
        != Some(false)
    {
        return Err(format!(
            "over-budget diff must mark findings untrustworthy: {status}"
        ));
    }
    let findings = python_file_finding_diagnostics(published, file_uri);
    if !findings.is_empty() {
        return Err(format!(
            "over-budget non-Rust diff must not publish complete finding diagnostics for {file_uri}: {findings:?}"
        ));
    }
    Ok(())
}

fn assert_not_limited_by_changed_line_budget(status: &serde_json::Value) -> Result<(), String> {
    if names_changed_line_budget(status) {
        return Err(format!(
            "control diff under RIPR_MAX_DIFF_CHANGED_LINES=1000 must not name that budget: {status}"
        ));
    }
    if status
        .pointer("/analysis_outcome/kind")
        .and_then(serde_json::Value::as_str)
        == Some("analysis_failed")
    {
        return Err(format!(
            "control diff must not fail analysis from this budget: {status}"
        ));
    }
    Ok(())
}

/// #11832: a one-file non-Rust worktree diff over a lowered changed-line
/// budget yields the typed limited LSP result; the same diff under a higher
/// budget is not limited by this ceiling.
#[test]
fn oversized_non_rust_diff_over_changed_line_budget_is_typed_limited() -> Result<(), String> {
    let root = unique_compat_fixture_root("oversized-changed-line")?;
    let file = build_one_file_python_worktree_diff(&root.path)?;
    let root_uri = compat_file_uri(&root.path)?;
    let file_uri = compat_file_uri(&file)?;

    let mut limited = LspSession::spawn_with_env(&[("RIPR_MAX_DIFF_CHANGED_LINES", "5")])?;
    let (limited_status, limited_published) =
        open_save_and_read_terminal_status(&mut limited, &root_uri, &file_uri)?;
    assert_typed_limited_changed_line_budget(&limited_status, &limited_published, &file_uri)?;
    let root_warning = limited_published.iter().any(|publication| {
        publication
            .pointer("/params/uri")
            .and_then(serde_json::Value::as_str)
            == Some(&root_uri)
            && publication
                .pointer("/params/diagnostics")
                .and_then(serde_json::Value::as_array)
                .is_some_and(|items| {
                    items.iter().any(|item| {
                        item["code"] == "ripr-scope-diff-oversized" && item["severity"] == 2
                    })
                })
    });
    if !root_warning {
        return Err(format!(
            "expected the oversized-diff warning at {root_uri}: {limited_published:?}"
        ));
    }
    shutdown_exit_and_wait(&mut limited)?;

    let mut control = LspSession::spawn_with_env(&[("RIPR_MAX_DIFF_CHANGED_LINES", "1000")])?;
    let (control_status, _) =
        open_save_and_read_terminal_status(&mut control, &root_uri, &file_uri)?;
    assert_not_limited_by_changed_line_budget(&control_status)?;
    shutdown_exit_and_wait(&mut control)
}

/// The `>= 100` -> `> 100` Rust boundary fixture shared by the editor
/// repair-start journeys (#13716, #13636): committed on top of the base when
/// `commit_change`, else left as an uncommitted production edit.
fn boundary_change_fixture(
    name: &str,
    commit_change: bool,
) -> Result<(CompatFixtureRoot, PathBuf), String> {
    let base = unique_compat_fixture_root(name)?;
    let root = base.path.join("repo");
    fs::create_dir_all(root.join("src")).map_err(|err| format!("create src: {err}"))?;
    fs::create_dir_all(root.join("tests")).map_err(|err| format!("create tests: {err}"))?;
    let write = |relative: &str, text: &str| {
        fs::write(root.join(relative), text).map_err(|err| format!("write {relative}: {err}"))
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"discount-fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(".gitignore", "/target/\n")?;
    write(
        "src/lib.rs",
        "pub fn discount(total: u32) -> u32 {\n    if total >= 100 {\n        10\n    } else {\n        0\n    }\n}\n",
    )?;
    write(
        "tests/discount.rs",
        "use discount_fixture::discount;\n\n#[test]\nfn big_order_gets_discount() {\n    assert_eq!(discount(150), 10);\n}\n\n#[test]\nfn small_order_gets_none() {\n    assert_eq!(discount(10), 0);\n}\n",
    )?;
    let git = |args: &[&str]| run_compat_git(&root, args);
    git(&["init", "-q"])?;
    git(&["config", "user.email", "ripr@example.invalid"])?;
    git(&["config", "user.name", "RIPR Test"])?;
    git(&["add", "-A"])?;
    git(&["commit", "-q", "-m", "base"])?;
    write(
        "src/lib.rs",
        "pub fn discount(total: u32) -> u32 {\n    if total > 100 {\n        10\n    } else {\n        0\n    }\n}\n",
    )?;
    if commit_change {
        git(&["commit", "-q", "-am", "change boundary"])?;
    }
    Ok((base, root))
}

/// Opens a full-profile session on `root` with `base_ref`, refreshes, and
/// returns the session plus the real server's own weakly-gripped seam
/// diagnostic (no injected fix-instruction).
fn refreshed_seam_session(
    root: &Path,
    base_ref: &str,
) -> Result<(LspSession, Option<serde_json::Value>, serde_json::Value), String> {
    let (session, mut seams) = refreshed_seam_sessions(root, base_ref)?;
    let (uri, diagnostic) = seams
        .pop()
        .ok_or("fixture setup: the boundary change must publish a seam diagnostic")?;
    Ok((session, uri, diagnostic))
}

/// Every reached, uninjected seam diagnostic the real server publishes on
/// refresh, in publication order (#16645 two-seam row).
type PublishedSeam = (Option<serde_json::Value>, serde_json::Value);

fn refreshed_seam_sessions(
    root: &Path,
    base_ref: &str,
) -> Result<(LspSession, Vec<PublishedSeam>), String> {
    let mut session = LspSession::spawn()?;
    let initialize = session.request(
        "initialize",
        serde_json::json!({
            "processId": null,
            "rootUri": editor_file_uri(root)?,
            "initializationOptions": {
                "baseRef": base_ref,
                "checkMode": "instant",
                "diagnosticProfile": "full"
            },
            "capabilities": {
                "textDocument": {"codeAction": {
                    "disabledSupport": true,
                    "codeActionLiteralSupport": {"codeActionKind": {"valueSet": ["quickfix"]}}
                }},
                "experimental": {"riprEditor": {
                    "version": "0.10.0",
                    "commands": [
                        "ripr.copyAgentRepairCommand",
                        "ripr.copyTargetedTestBrief"
                    ],
                    "guardedTestEdit": false
                }}
            },
        }),
    )?;
    expect_result(&initialize, "initialize")?;
    session.notify("initialized", Some(serde_json::json!({})))?;

    let refresh_id = fire(
        &mut session,
        "workspace/executeCommand",
        serde_json::json!({"command": "ripr.refresh", "arguments": []}),
    )?;
    let deadline = Instant::now() + ANALYSIS_TIMEOUT;
    let mut seams: Vec<PublishedSeam> = Vec::new();
    loop {
        let message = session.await_message(deadline, "ripr.refresh response")?;
        if message.get("method").and_then(serde_json::Value::as_str)
            == Some("textDocument/publishDiagnostics")
            && let Some(diagnostics) = message
                .pointer("/params/diagnostics")
                .and_then(serde_json::Value::as_array)
        {
            let uri = message.pointer("/params/uri").cloned();
            // A later publication for the same document replaces its set.
            seams.retain(|(seen, _)| *seen != uri);
            for diagnostic in diagnostics {
                if diagnostic["code"] == "ripr-seam-weakly-gripped"
                    && diagnostic.pointer("/data/seam_id").is_some()
                {
                    seams.push((uri.clone(), diagnostic.clone()));
                }
            }
        }
        let is_response = message.get("result").is_some() || message.get("error").is_some();
        if is_response && message.get("id").and_then(serde_json::Value::as_u64) == Some(refresh_id)
        {
            expect_result(&message, "ripr.refresh")?;
            break;
        }
    }
    for (_, diagnostic) in &seams {
        // These tests exercise a reached seam whose existing tests miss the
        // boundary, independently of instant mode's changed-line finding.
        if diagnostic
            .pointer("/data/evidence/reach")
            .and_then(serde_json::Value::as_str)
            != Some("yes")
        {
            return Err(format!(
                "fixture setup: the seam must be reached: {diagnostic}"
            ));
        }
        // Precondition: this is the production payload, not an injected summary.
        for injected in ["fix_instruction", "witness", "finding_id"] {
            if diagnostic.pointer(&format!("/data/{injected}")).is_some() {
                return Err(format!(
                    "seam diagnostic unexpectedly carries {injected}: {diagnostic}"
                ));
            }
        }
    }

    Ok((session, seams))
}

/// #13716: on a real Rust repository with a committed `>= 100` -> `> 100`
/// change, the real server's own seam diagnostic (no injected
/// fix-instruction) is offered "Start repair: copy repair command", and the
/// targeted-test brief is not disabled with a language-boundary reason. The
/// editor and `ripr agent repair --seam-id` read the same seam repair gate.
#[test]
fn real_seam_diagnostic_offers_the_repair_start_on_a_committed_change() -> Result<(), String> {
    let (_base, root) = boundary_change_fixture("repair-start", true)?;
    let (mut session, uri, diagnostic) = refreshed_seam_session(&root, "HEAD~1")?;
    let actions = session.request(
        "textDocument/codeAction",
        serde_json::json!({
            "textDocument": {"uri": uri},
            "range": diagnostic["range"].clone(),
            "context": {"diagnostics": [diagnostic.clone()]},
        }),
    )?;
    let actions = expect_result(&actions, "textDocument/codeAction")?
        .as_array()
        .cloned()
        .unwrap_or_default();
    let titled = |title: &str| actions.iter().find(|action| action["title"] == title);
    let start = titled("Start repair: copy repair command")
        .ok_or_else(|| format!("the repair start must be offered: {actions:?}"))?;
    if start.get("disabled").is_some() {
        return Err(format!("the repair start must be enabled: {start}"));
    }
    let start_command = start
        .pointer("/command/arguments/0/command")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let seam_id = diagnostic
        .pointer("/data/seam_id")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    if !start_command.starts_with("ripr agent repair ")
        || !start_command.contains(&format!("--seam-id {seam_id}"))
    {
        return Err(format!("the start must name this seam: {start}"));
    }
    let brief = titled("Write targeted test: copy brief")
        .ok_or_else(|| format!("the targeted-test brief must be offered: {actions:?}"))?;
    if brief.get("disabled").is_some() {
        return Err(format!("the brief must not be disabled: {brief}"));
    }
    shutdown_exit_and_wait(&mut session)?;

    // The CLI half of the parity: the before phase the start names accepts
    // this seam on the same clean, committed fixture and starts an attempt.
    let before = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["agent", "repair", "--root"])
        .arg(&root)
        .args(["--seam-id", seam_id, "--phase", "before"])
        .current_dir(&root)
        .output()
        .map_err(|err| format!("run agent repair before phase: {err}"))?;
    let stderr = String::from_utf8_lossy(&before.stderr);
    let stdout = String::from_utf8_lossy(&before.stdout);
    // Since #13803 the human start step reports the started attempt once, in
    // the stdout summary; stderr no longer repeats the attempt manifest line.
    if !before.status.success() || !stdout.contains(&format!("Repair prepared for seam {seam_id}"))
    {
        return Err(format!(
            "`ripr agent repair --phase before` must accept the offered seam: status {:?}\nstdout:\n{stdout}\nstderr:\n{stderr}",
            before.status.code()
        ));
    }
    Ok(())
}

/// #13636: with the same boundary change left uncommitted, the real server
/// lists "Start repair: copy repair command" inert, naming the commit step,
/// and `ripr agent repair --phase before` refuses the same start ("committed
/// first ... Nothing was started"). After the commit, the same session offers
/// the enabled start with no refresh.
#[test]
fn real_seam_diagnostic_names_the_commit_step_on_an_uncommitted_change() -> Result<(), String> {
    let (_base, root) = boundary_change_fixture("repair-start-uncommitted", false)?;
    let (mut session, uri, diagnostic) = refreshed_seam_session(&root, "HEAD")?;
    let seam_id = diagnostic
        .pointer("/data/seam_id")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string();
    let request_start = |session: &mut LspSession| -> Result<serde_json::Value, String> {
        let actions = session.request(
            "textDocument/codeAction",
            serde_json::json!({
                "textDocument": {"uri": uri},
                "range": diagnostic["range"].clone(),
                "context": {"diagnostics": [diagnostic.clone()]},
            }),
        )?;
        let actions = expect_result(&actions, "textDocument/codeAction")?
            .as_array()
            .cloned()
            .unwrap_or_default();
        actions
            .iter()
            .find(|action| action["title"] == "Start repair: copy repair command")
            .cloned()
            .ok_or_else(|| format!("the repair start must be listed: {actions:?}"))
    };

    let start = request_start(&mut session)?;
    let reason = start
        .pointer("/disabled/reason")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| format!("the start must be inert on an uncommitted change: {start}"))?;
    if start.get("command").is_some()
        || start.pointer("/data/disabled_reason")
            != Some(&serde_json::json!("uncommitted_production_change"))
        || !reason.starts_with("Commit your uncommitted source files first")
        || !reason.contains("--literal-pathspecs commit -m \"<message>\" -- src/lib.rs")
    {
        return Err(format!(
            "the inert start must name the commit step: {start}"
        ));
    }

    // The CLI half: the before phase refuses this very start.
    let before = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["agent", "repair", "--root"])
        .arg(&root)
        .args(["--seam-id", &seam_id, "--phase", "before"])
        .current_dir(&root)
        .output()
        .map_err(|err| format!("run agent repair before phase: {err}"))?;
    let stderr = String::from_utf8_lossy(&before.stderr);
    if before.status.success()
        || !stderr.contains("committed first")
        || !stderr.contains("src/lib.rs")
    {
        return Err(format!(
            "`ripr agent repair --phase before` must refuse the uncommitted start: status {:?}\nstderr:\n{stderr}",
            before.status.code()
        ));
    }

    // Commit: the same session re-enables the start without a refresh.
    run_compat_git(&root, &["commit", "-q", "-am", "change boundary"])?;
    // The server memoizes the preflight for one second per root.
    std::thread::sleep(Duration::from_millis(1100));
    let start = request_start(&mut session)?;
    if start.get("disabled").is_some()
        || !start
            .pointer("/command/arguments/0/command")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|command| command.contains(&format!("--seam-id {seam_id}")))
    {
        return Err(format!("the committed start must be enabled: {start}"));
    }
    shutdown_exit_and_wait(&mut session)
}

/// #16518: a path commit records each worktree copy, so when the uncommitted
/// production file is also staged apart from its worktree copy (`MM`), the
/// editor offers neither the commit nor the start. The inert "Start repair"
/// names the shared reasons and the read-only staged diff, the hover prints no
/// commit, and producing them leaves the staged blob untouched. The positive
/// control is `real_seam_diagnostic_names_the_commit_step_on_an_uncommitted_change`.
#[test]
fn real_seam_start_prints_no_commit_over_a_file_staged_apart() -> Result<(), String> {
    let (_base, root) = boundary_change_fixture("repair-start-staged-apart", false)?;
    let worktree = fs::read_to_string(root.join("src/lib.rs"))
        .map_err(|err| format!("read src/lib.rs: {err}"))?;
    fs::write(
        root.join("src/lib.rs"),
        format!("{worktree}\npub fn staged_only() {{}}\n"),
    )
    .map_err(|err| format!("write staged copy: {err}"))?;
    run_compat_git(&root, &["add", "src/lib.rs"])?;
    fs::write(root.join("src/lib.rs"), &worktree)
        .map_err(|err| format!("restore worktree copy: {err}"))?;
    let git_stdout = |args: &[&str]| -> Result<String, String> {
        compat_git_stdout(&root, args).map(|text| text.trim().to_string())
    };
    let status = git_stdout(&["status", "--porcelain", "--", "src/lib.rs"])?;
    if !status.starts_with("MM ") {
        return Err(format!(
            "precondition, src/lib.rs is staged apart: {status:?}"
        ));
    }
    let staged_blob = git_stdout(&["rev-parse", ":src/lib.rs"])?;

    let (mut session, uri, diagnostic) = refreshed_seam_session(&root, "HEAD")?;
    let actions = session.request(
        "textDocument/codeAction",
        serde_json::json!({
            "textDocument": {"uri": uri},
            "range": diagnostic["range"].clone(),
            "context": {"diagnostics": [diagnostic.clone()]},
        }),
    )?;
    let actions = expect_result(&actions, "textDocument/codeAction")?
        .as_array()
        .cloned()
        .unwrap_or_default();
    let start = actions
        .iter()
        .find(|action| action["title"] == "Start repair: copy repair command")
        .ok_or_else(|| format!("the inert start must be listed: {actions:?}"))?;
    let reason = start
        .pointer("/disabled/reason")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| format!("the start must be inert: {start}"))?;
    if start.get("command").is_some()
        || start.pointer("/data/disabled_reason")
            != Some(&serde_json::json!("uncommitted_production_change"))
        || reason.contains("--literal-pathspecs commit")
        || !reason.contains("`src/lib.rs` has staged changes that differ from its working copy")
        || !reason.contains("--literal-pathspecs diff --cached -- src/lib.rs")
    {
        return Err(format!(
            "the inert start must name the reason and the staged diff, not a commit: {start}"
        ));
    }
    let printed = serde_json::to_string(&actions).map_err(|err| err.to_string())?;
    if printed.contains("--literal-pathspecs commit") {
        return Err(format!("no action may carry the commit: {printed}"));
    }

    let hover = session.request(
        "textDocument/hover",
        serde_json::json!({
            "textDocument": {"uri": uri}, "position": diagnostic["range"]["start"]
        }),
    )?;
    let contents = expect_result(&hover, "textDocument/hover")?
        .pointer("/contents/value")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string();
    if contents.contains("--literal-pathspecs commit")
        || contents.contains("repair (start here)")
        || !contents.contains("no commit ripr can print records your files as they are")
        || !contents.contains("--literal-pathspecs diff --cached -- src/lib.rs")
    {
        return Err(format!(
            "the hover must withhold the commit and name the staged diff:\n{contents}"
        ));
    }
    shutdown_exit_and_wait(&mut session)?;
    let after = git_stdout(&["rev-parse", ":src/lib.rs"])?;
    if after != staged_blob {
        return Err(format!(
            "the editor must leave the staged blob untouched: {staged_blob} -> {after}"
        ));
    }
    Ok(())
}

/// #16499: the seam's selected target is the inline `#[cfg(test)]` module in
/// `src/lib.rs`. An index-only edit to it (staged, the worktree copy back at
/// HEAD) is invisible to a worktree-against-HEAD premise, yet the start
/// refuses it because the index differs. The editor asks the held-target
/// predicate `ripr check` and `ripr pilot` use, so the start is inert and
/// names the staged diff, not a commit (a path commit would record the
/// worktree copy and drop the staged edit), and computing it leaves the
/// staged blob untouched. The clean committed tree in the same root is the
/// control: its start is enabled.
#[test]
fn real_seam_start_is_inert_over_an_index_only_edit_to_its_inline_target() -> Result<(), String> {
    let base = unique_compat_fixture_root("repair-start-inline-index-only")?;
    let root = base.path.join("repo");
    fs::create_dir_all(root.join("src")).map_err(|err| format!("create src: {err}"))?;
    let write = |relative: &str, text: &str| {
        fs::write(root.join(relative), text).map_err(|err| format!("write {relative}: {err}"))
    };
    let lib = |op: &str| {
        format!(
            "pub fn discount(total: u32) -> u32 {{\n    if total {op} 100 {{\n        10\n    }} else {{\n        0\n    }}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn big_order_gets_discount() {{\n        assert_eq!(discount(150), 10);\n    }}\n\n    #[test]\n    fn small_order_gets_none() {{\n        assert_eq!(discount(10), 0);\n    }}\n}}\n"
        )
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"discount-fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(".gitignore", "/target/\n")?;
    write("src/lib.rs", &lib(">="))?;
    let git = |args: &[&str]| run_compat_git(&root, args);
    git(&["init", "-q"])?;
    git(&["config", "user.email", "ripr@example.invalid"])?;
    git(&["config", "user.name", "RIPR Test"])?;
    git(&["add", "-A"])?;
    git(&["commit", "-q", "-m", "base"])?;
    write("src/lib.rs", &lib(">"))?;
    git(&["commit", "-q", "-am", "change boundary"])?;

    let (mut session, uri, diagnostic) = refreshed_seam_session(&root, "HEAD~1")?;
    let request_start = |session: &mut LspSession| -> Result<serde_json::Value, String> {
        let actions = session.request(
            "textDocument/codeAction",
            serde_json::json!({
                "textDocument": {"uri": uri},
                "range": diagnostic["range"].clone(),
                "context": {"diagnostics": [diagnostic.clone()]},
            }),
        )?;
        let actions = expect_result(&actions, "textDocument/codeAction")?
            .as_array()
            .cloned()
            .unwrap_or_default();
        actions
            .iter()
            .find(|action| action["title"] == "Start repair: copy repair command")
            .cloned()
            .ok_or_else(|| format!("the repair start must be listed: {actions:?}"))
    };
    // Control: the committed tree offers the enabled start.
    let start = request_start(&mut session)?;
    if start.get("disabled").is_some() {
        return Err(format!(
            "control, the committed inline-target start must be enabled: {start}"
        ));
    }

    // Stage an edit to the inline target, then put its worktree copy back.
    let committed = lib(">");
    write(
        "src/lib.rs",
        &format!("{committed}\npub fn staged_only() {{}}\n"),
    )?;
    git(&["add", "src/lib.rs"])?;
    write("src/lib.rs", &committed)?;
    let git_stdout = |args: &[&str]| -> Result<String, String> {
        compat_git_stdout(&root, args).map(|text| text.trim().to_string())
    };
    // Index against HEAD and worktree against index both differ (`MM`),
    // while the worktree copy equals HEAD: a worktree-against-HEAD diff
    // names nothing.
    let status = git_stdout(&["status", "--porcelain", "--", "src/lib.rs"])?;
    let worktree_vs_head = git_stdout(&["diff", "--name-only", "HEAD", "--", "src/lib.rs"])?;
    if !status.starts_with("MM ") || !worktree_vs_head.is_empty() {
        return Err(format!(
            "precondition, src/lib.rs differs from HEAD in the index only: {status:?} {worktree_vs_head:?}"
        ));
    }
    let staged_blob = git_stdout(&["rev-parse", ":src/lib.rs"])?;
    // The server memoizes the preflight for one second per root and seam.
    std::thread::sleep(Duration::from_millis(1100));
    let start = request_start(&mut session)?;
    let reason = start
        .pointer("/disabled/reason")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| format!("the start must be inert over the staged edit: {start}"))?;
    if start.get("command").is_some()
        || reason.contains("--literal-pathspecs commit")
        || !reason.contains("`src/lib.rs` has staged changes that differ from its working copy")
        || !reason.contains("--literal-pathspecs diff --cached -- src/lib.rs")
    {
        return Err(format!(
            "the inert start must name the staged diff, not a commit: {start}"
        ));
    }
    shutdown_exit_and_wait(&mut session)?;
    let after = git_stdout(&["rev-parse", ":src/lib.rs"])?;
    if after != staged_blob {
        return Err(format!(
            "the editor must leave the staged blob untouched: {staged_blob} -> {after}"
        ));
    }

    // The CLI half: the before phase refuses the same start, so an enabled
    // start here would have been one that refuses.
    let seam_id = diagnostic
        .pointer("/data/seam_id")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string();
    expect_before_phase_refuses_over(&root, &seam_id, "src/lib.rs")?;
    Ok(())
}

/// #16440: Git refuses a path commit during a merge ("cannot do a partial
/// commit during a merge", git 2.43). With the production change uncommitted
/// and a conflicted merge's resolution staged, the inert start and the hover
/// name the merge with its own continue and abort commands and `git status`,
/// print no commit and no start, and leave `MERGE_HEAD` and the staged
/// resolution untouched. The ordinary-checkout control is
/// `real_seam_diagnostic_names_the_commit_step_on_an_uncommitted_change`.
#[test]
fn real_seam_start_prints_no_commit_during_a_merge() -> Result<(), String> {
    let (_base, root) = boundary_change_fixture("repair-start-merge", false)?;
    let git = |args: &[&str]| run_compat_git(&root, args);
    let side = |text: &str| {
        fs::write(
            root.join("src/side.rs"),
            format!("pub fn side() -> u8 {{\n    {text}\n}}\n"),
        )
        .map_err(|err| format!("write src/side.rs: {err}"))
    };
    let main = compat_git_stdout(&root, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    side("0")?;
    git(&["add", "src/side.rs"])?;
    git(&["commit", "-q", "-m", "side", "--", "src/side.rs"])?;
    git(&["checkout", "-q", "-b", "other"])?;
    side("1")?;
    git(&["commit", "-q", "-m", "other", "--", "src/side.rs"])?;
    git(&["checkout", "-q", main.trim()])?;
    side("2")?;
    git(&["commit", "-q", "-m", "main", "--", "src/side.rs"])?;
    if git(&["-c", "core.editor=true", "merge", "-q", "other"]).is_ok() {
        return Err("precondition: the merge must conflict".to_string());
    }
    side("9")?;
    git(&["add", "src/side.rs"])?;
    let merge_head = compat_git_stdout(&root, &["rev-parse", "--git-path", "MERGE_HEAD"])?;
    let merge_head = root.join(merge_head.trim());
    let resolution = compat_git_stdout(&root, &["rev-parse", ":src/side.rs"])?;
    if !merge_head.exists() {
        return Err("precondition: MERGE_HEAD".to_string());
    }

    let (mut session, uri, diagnostic) = refreshed_seam_session(&root, "HEAD")?;
    let actions = session.request(
        "textDocument/codeAction",
        serde_json::json!({
            "textDocument": {"uri": uri},
            "range": diagnostic["range"].clone(),
            "context": {"diagnostics": [diagnostic.clone()]},
        }),
    )?;
    let actions = expect_result(&actions, "textDocument/codeAction")?
        .as_array()
        .cloned()
        .unwrap_or_default();
    let start = actions
        .iter()
        .find(|action| action["title"] == "Start repair: copy repair command")
        .ok_or_else(|| format!("the inert start must be listed: {actions:?}"))?;
    let reason = start
        .pointer("/disabled/reason")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| format!("the start must be inert: {start}"))?;
    let merge = "a merge is in progress (Git refuses a commit naming files until it is finished); finish it with `git merge --continue` or abort it with `git merge --abort`";
    let printed = serde_json::to_string(&actions).map_err(|err| err.to_string())?;
    if start.get("command").is_some()
        || printed.contains("--literal-pathspecs commit")
        || !reason.contains(merge)
    {
        return Err(format!(
            "the inert start must name the merge, not a commit: {start}"
        ));
    }
    let inspect = reason
        .split_once("Inspect them with: ")
        .map(|(_, command)| command)
        .ok_or_else(|| format!("the inert start must name its inspect command: {start}"))?;
    assert_merge_status_root(inspect, &root)?;
    let hover = session.request(
        "textDocument/hover",
        serde_json::json!({
            "textDocument": {"uri": uri}, "position": diagnostic["range"]["start"]
        }),
    )?;
    let contents = expect_result(&hover, "textDocument/hover")?
        .pointer("/contents/value")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string();
    if contents.contains("--literal-pathspecs commit")
        || contents.contains("repair (start here)")
        || !contents.contains(merge)
    {
        return Err(format!(
            "the hover must name the merge, not a commit:\n{contents}"
        ));
    }
    shutdown_exit_and_wait(&mut session)?;
    if !merge_head.exists()
        || compat_git_stdout(&root, &["rev-parse", ":src/side.rs"])? != resolution
    {
        return Err("the editor must leave MERGE_HEAD and the staged resolution".to_string());
    }
    Ok(())
}

/// Compare the printed command's actual root, not its native display spelling.
/// On Windows the LSP URI uses forward slashes and URI drive casing, while
/// `canonicalize` returns the native verbatim path spelling.
/// Decode using the shared test replay reader, then resolve both paths through
/// the filesystem. An unrelated root or a command other than `git -C ROOT status`
/// must still fail this oracle (#3922 / #15601).
fn assert_merge_status_root(command: &str, root: &Path) -> Result<(), String> {
    let words = printed_words::printed_words(command)?;
    let [program, flag, printed_root, operation] = words.as_slice() else {
        return Err(format!("expected exactly `git -C ROOT status`: {command}"));
    };
    if program != "git" || flag != "-C" || operation != "status" {
        return Err(format!("expected exactly `git -C ROOT status`: {command}"));
    }
    let actual = fs::canonicalize(printed_root)
        .map_err(|err| format!("canonicalize printed root {printed_root:?}: {err}"))?;
    let expected = fs::canonicalize(root)
        .map_err(|err| format!("canonicalize fixture root {}: {err}", root.display()))?;
    if actual != expected {
        return Err(format!(
            "inspect command names {}, expected {}: {command}",
            actual.display(),
            expected.display()
        ));
    }
    Ok(())
}

#[test]
fn merge_status_root_oracle_keeps_root_and_read_only_command_binding() -> Result<(), String> {
    let fixture = unique_compat_fixture_root("merge-status-répo with spaces")?;
    let root = fixture.path.join("repo");
    fs::create_dir_all(&root).map_err(|err| format!("create oracle root: {err}"))?;
    let status = |path: &Path| {
        let path = path.to_string_lossy();
        let quoted = if cfg!(windows) {
            format!("\"{path}\"")
        } else {
            format!("'{}'", path.replace('\'', "'\\''"))
        };
        format!("git -C {quoted} status")
    };
    let command = status(&root);
    assert_merge_status_root(&command, &root)?;
    let alias = root.join(".");
    let same_root = status(&alias);
    assert_merge_status_root(&same_root, &root)?;
    for rejected in [
        status(&fixture.path),
        command.replace(" status", " commit"),
        format!("{command} --porcelain"),
        "git status".to_string(),
    ] {
        if assert_merge_status_root(&rejected, &root).is_ok() {
            return Err(format!("the command/root oracle accepted {rejected:?}"));
        }
    }
    Ok(())
}

/// #16518 review: the editor memoizes the dirty premise for one second per
/// root. A hover that cached a safe commit (the file only unstaged) must not
/// print that commit again once the same file is staged apart inside the
/// window, because running it would replace the staged blob. The positive
/// control is the immediate repeat hover with the index unchanged, which still
/// names the commit. The hovers run back to back with no sleep, so the second
/// and third hovers land inside the memo window.
#[test]
fn a_warm_premise_memo_never_reprints_a_commit_after_the_file_is_staged_apart() -> Result<(), String>
{
    let (_base, root) = boundary_change_fixture("repair-start-warm-memo", false)?;
    let (mut session, uri, diagnostic) = refreshed_seam_session(&root, "HEAD")?;
    let hover = |session: &mut LspSession| -> Result<String, String> {
        let hover = session.request(
            "textDocument/hover",
            serde_json::json!({
                "textDocument": {"uri": uri}, "position": diagnostic["range"]["start"]
            }),
        )?;
        Ok(expect_result(&hover, "textDocument/hover")?
            .pointer("/contents/value")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string())
    };
    let commit = "--literal-pathspecs commit -m \"<message>\" -- src/lib.rs";
    let first = hover(&mut session)?;
    let repeat = hover(&mut session)?;
    if !first.contains(commit) || !repeat.contains(commit) {
        return Err(format!(
            "control: an only-unstaged file keeps the commit on both hovers:\n{first}\n---\n{repeat}"
        ));
    }

    let worktree = fs::read_to_string(root.join("src/lib.rs"))
        .map_err(|err| format!("read src/lib.rs: {err}"))?;
    fs::write(
        root.join("src/lib.rs"),
        format!("{worktree}\npub fn staged_only() {{}}\n"),
    )
    .map_err(|err| format!("write staged copy: {err}"))?;
    run_compat_git(&root, &["add", "src/lib.rs"])?;
    fs::write(root.join("src/lib.rs"), &worktree)
        .map_err(|err| format!("restore worktree copy: {err}"))?;
    let staged_blob = compat_git_stdout(&root, &["rev-parse", ":src/lib.rs"])?;
    let after = hover(&mut session)?;
    if after.contains("--literal-pathspecs commit")
        || after.contains("repair (start here)")
        || after.contains("then repair:")
        || !after.contains("--literal-pathspecs diff --cached -- src/lib.rs")
    {
        return Err(format!(
            "a warm memo must not reprint the commit over the staged copy:\n{after}"
        ));
    }
    shutdown_exit_and_wait(&mut session)?;
    if compat_git_stdout(&root, &["rev-parse", ":src/lib.rs"])? != staged_blob {
        return Err("the editor must leave the staged blob untouched".to_string());
    }
    Ok(())
}

/// The editor's "Start repair" code action for `diagnostic` (#16645 rows).
fn seam_start_action(
    session: &mut LspSession,
    uri: &Option<serde_json::Value>,
    diagnostic: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let actions = session.request(
        "textDocument/codeAction",
        serde_json::json!({
            "textDocument": {"uri": uri},
            "range": diagnostic["range"].clone(),
            "context": {"diagnostics": [diagnostic.clone()]},
        }),
    )?;
    let actions = expect_result(&actions, "textDocument/codeAction")?
        .as_array()
        .cloned()
        .unwrap_or_default();
    actions
        .iter()
        .find(|action| action["title"] == "Start repair: copy repair command")
        .cloned()
        .ok_or_else(|| format!("the repair start must be listed: {actions:?}"))
}

/// The editor's seam hover markdown at `diagnostic` (#16645 rows).
fn seam_hover_text(
    session: &mut LspSession,
    uri: &Option<serde_json::Value>,
    diagnostic: &serde_json::Value,
) -> Result<String, String> {
    let hover = session.request(
        "textDocument/hover",
        serde_json::json!({
            "textDocument": {"uri": uri}, "position": diagnostic["range"]["start"]
        }),
    )?;
    Ok(expect_result(&hover, "textDocument/hover")?
        .pointer("/contents/value")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string())
}

fn diagnostic_seam_id(diagnostic: &serde_json::Value) -> String {
    diagnostic
        .pointer("/data/seam_id")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// Requires the code action and the hover to offer `seam_id`'s runnable
/// start and no commit.
fn expect_runnable_editor_start(
    session: &mut LspSession,
    uri: &Option<serde_json::Value>,
    diagnostic: &serde_json::Value,
    label: &str,
) -> Result<(), String> {
    let seam_id = diagnostic_seam_id(diagnostic);
    let start = seam_start_action(session, uri, diagnostic)?;
    if start.get("disabled").is_some()
        || !start
            .pointer("/command/arguments/0/command")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|command| {
                command.starts_with("ripr agent repair ")
                    && command.contains(&format!("--seam-id {seam_id}"))
            })
    {
        return Err(format!("{label}: the start must be runnable: {start}"));
    }
    let hover = seam_hover_text(session, uri, diagnostic)?;
    if !hover.contains("repair (start here)")
        || !hover.contains(&format!("--seam-id {seam_id}"))
        || hover.contains("--literal-pathspecs commit")
    {
        return Err(format!(
            "{label}: the hover must offer the start and no commit:\n{hover}"
        ));
    }
    Ok(())
}

/// Requires the code action to list the start inert with the commit of
/// `file`, and the hover to name that commit before the start, with no
/// runnable start on either.
fn expect_commit_before_editor_start(
    session: &mut LspSession,
    uri: &Option<serde_json::Value>,
    diagnostic: &serde_json::Value,
    file: &str,
    label: &str,
) -> Result<(), String> {
    let commit = format!("--literal-pathspecs commit -m \"<message>\" -- {file}");
    let start = seam_start_action(session, uri, diagnostic)?;
    let reason = start
        .pointer("/disabled/reason")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    if start.get("command").is_some()
        || start.pointer("/data/disabled_reason")
            != Some(&serde_json::json!("uncommitted_production_change"))
        || !reason.contains(&commit)
    {
        return Err(format!(
            "{label}: the start must be inert and name the commit of {file}: {start}"
        ));
    }
    let hover = seam_hover_text(session, uri, diagnostic)?;
    if hover.contains("repair (start here)")
        || !hover.contains("- commit first")
        || !hover.contains(&commit)
        || !hover.contains("- then repair:")
    {
        return Err(format!(
            "{label}: the hover must name the commit of {file} before the start:\n{hover}"
        ));
    }
    Ok(())
}

/// Runs the start's before phase and requires it to refuse naming `file`,
/// starting nothing.
fn expect_before_phase_refuses_over(root: &Path, seam_id: &str, file: &str) -> Result<(), String> {
    let before = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["agent", "repair", "--root"])
        .arg(root)
        .args(["--seam-id", seam_id, "--phase", "before"])
        .current_dir(root)
        .output()
        .map_err(|err| format!("run agent repair before phase: {err}"))?;
    let stderr = String::from_utf8_lossy(&before.stderr);
    let stdout = String::from_utf8_lossy(&before.stdout);
    if before.status.code() != Some(2)
        || !stderr.contains(file)
        || stdout.contains("Repair prepared for seam")
    {
        return Err(format!(
            "`ripr agent repair --phase before` must refuse {seam_id} over {file}: status {:?}\nstdout:\n{stdout}\nstderr:\n{stderr}",
            before.status.code()
        ));
    }
    Ok(())
}

fn touch_test_file(root: &Path, relative: &str) -> Result<(), String> {
    let path = root.join(relative);
    let text = fs::read_to_string(&path).map_err(|err| format!("read {relative}: {err}"))?;
    fs::write(&path, format!("{text}\n// edited after the commit\n"))
        .map_err(|err| format!("write {relative}: {err}"))
}

/// #16645 cold row: with the production change committed and the seam's
/// selected test file `tests/discount.rs` edited but not committed, the
/// editor lists the start inert with the commit of that test file and the
/// hover names the same commit before the start, because
/// `ripr agent repair --phase before` refuses the start over that file
/// ("The test file ... has uncommitted changes"). After the commit the same
/// session offers the runnable start on the very next request, with no sleep.
/// The clean control is
/// `real_seam_diagnostic_offers_the_repair_start_on_a_committed_change`.
#[test]
fn a_dirty_selected_test_file_names_its_commit_before_the_editor_start() -> Result<(), String> {
    let (_base, root) = boundary_change_fixture("repair-start-dirty-test", true)?;
    touch_test_file(&root, "tests/discount.rs")?;
    let (mut session, uri, diagnostic) = refreshed_seam_session(&root, "HEAD~1")?;
    let seam_id = diagnostic_seam_id(&diagnostic);
    expect_commit_before_editor_start(
        &mut session,
        &uri,
        &diagnostic,
        "tests/discount.rs",
        "dirty selected test",
    )?;
    expect_before_phase_refuses_over(&root, &seam_id, "tests/discount.rs")?;

    run_compat_git(&root, &["commit", "-q", "-am", "edit test"])?;
    expect_runnable_editor_start(&mut session, &uri, &diagnostic, "after the commit")?;
    shutdown_exit_and_wait(&mut session)
}

/// An existing snapshot can outlive its readable Git premise.
#[test]
fn editor_start_requires_a_readable_premise() -> Result<(), String> {
    let (_base, root) = boundary_change_fixture("repair-start-unreadable", true)?;
    let (mut session, uri, diagnostic) = refreshed_seam_session(&root, "HEAD~1")?;
    expect_runnable_editor_start(&mut session, &uri, &diagnostic, "clean")?;
    let head = root.join(".git/HEAD");
    let saved = fs::read(&head).map_err(|err| err.to_string())?;
    fs::write(&head, "ref: refs/heads/unborn\n").map_err(|err| err.to_string())?;

    let actions = session.request(
        "textDocument/codeAction",
        serde_json::json!({
            "textDocument": {"uri": uri}, "range": diagnostic["range"],
            "context": {"diagnostics": [diagnostic]},
        }),
    )?;
    let actions = expect_result(&actions, "textDocument/codeAction")?
        .as_array()
        .ok_or("expected code actions")?;
    let hover = seam_hover_text(&mut session, &uri, &diagnostic)?;
    if actions
        .iter()
        .any(|action| action["title"] == "Start repair: copy repair command")
        || !hover.contains("could not validate the prerequisites for the repair start")
        || hover.contains("ripr agent repair ")
    {
        return Err(format!(
            "unreadable premise: actions {actions:?}, hover {hover}"
        ));
    }
    fs::write(head, saved).map_err(|err| err.to_string())?;
    expect_runnable_editor_start(&mut session, &uri, &diagnostic, "restored")?;
    touch_test_file(&root, "tests/discount.rs")?;
    expect_commit_before_editor_start(
        &mut session,
        &uri,
        &diagnostic,
        "tests/discount.rs",
        "dirty",
    )?;
    shutdown_exit_and_wait(&mut session)
}

/// #16645 warm same-seam row (review on the issue): a clean observation is
/// never served from the editor's one-second memo. The code action and the
/// hover offer the runnable start twice on an unchanged clean tree (the
/// unchanged-clean positive). Then only the tracked selected test file
/// changes, and the very next code action and hover on the same seam,
/// requested back to back with no sleep and so inside any one-second window,
/// drop the stale start and name the commit. The assertion does not depend
/// on timing: the memo refuses to reuse a clean observation at any age.
#[test]
fn a_warm_clean_start_is_withdrawn_once_its_selected_test_changes() -> Result<(), String> {
    let (_base, root) = boundary_change_fixture("repair-start-warm-test", true)?;
    let (mut session, uri, diagnostic) = refreshed_seam_session(&root, "HEAD~1")?;
    expect_runnable_editor_start(&mut session, &uri, &diagnostic, "clean, first")?;
    expect_runnable_editor_start(&mut session, &uri, &diagnostic, "clean, repeated")?;

    touch_test_file(&root, "tests/discount.rs")?;
    expect_commit_before_editor_start(
        &mut session,
        &uri,
        &diagnostic,
        "tests/discount.rs",
        "warm, after the test edit",
    )?;
    expect_before_phase_refuses_over(&root, &diagnostic_seam_id(&diagnostic), "tests/discount.rs")?;
    shutdown_exit_and_wait(&mut session)
}

/// Two committed boundary changes in one crate, each tested by its own file:
/// `discount` by `tests/discount.rs` and `shipping` by `tests/shipping.rs`.
fn two_seam_fixture(name: &str) -> Result<(CompatFixtureRoot, PathBuf), String> {
    let base = unique_compat_fixture_root(name)?;
    let root = base.path.join("repo");
    fs::create_dir_all(root.join("src")).map_err(|err| format!("create src: {err}"))?;
    fs::create_dir_all(root.join("tests")).map_err(|err| format!("create tests: {err}"))?;
    let write = |relative: &str, text: &str| {
        fs::write(root.join(relative), text).map_err(|err| format!("write {relative}: {err}"))
    };
    let lib = |op: &str| {
        format!(
            "pub fn discount(total: u32) -> u32 {{\n    if total {op} 100 {{\n        10\n    }} else {{\n        0\n    }}\n}}\n\npub fn shipping(weight: u32) -> u32 {{\n    if weight {op} 50 {{\n        0\n    }} else {{\n        5\n    }}\n}}\n"
        )
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"two-seam-fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(".gitignore", "/target/\n")?;
    write("src/lib.rs", &lib(">="))?;
    write(
        "tests/discount.rs",
        "use two_seam_fixture::discount;\n\n#[test]\nfn big_order_gets_discount() {\n    assert_eq!(discount(150), 10);\n}\n\n#[test]\nfn small_order_gets_none() {\n    assert_eq!(discount(10), 0);\n}\n",
    )?;
    write(
        "tests/shipping.rs",
        "use two_seam_fixture::shipping;\n\n#[test]\nfn heavy_parcel_ships_free() {\n    assert_eq!(shipping(80), 0);\n}\n\n#[test]\nfn light_parcel_pays() {\n    assert_eq!(shipping(5), 5);\n}\n",
    )?;
    let git = |args: &[&str]| run_compat_git(&root, args);
    git(&["init", "-q"])?;
    git(&["config", "user.email", "ripr@example.invalid"])?;
    git(&["config", "user.name", "RIPR Test"])?;
    git(&["add", "-A"])?;
    git(&["commit", "-q", "-m", "base"])?;
    write("src/lib.rs", &lib(">"))?;
    git(&["commit", "-q", "-am", "change boundaries"])?;
    Ok((base, root))
}

/// #16645 two-seam row: two distinct seams under one root each get their
/// own answer from the editor. Clean, each start names its own seam. With
/// only `discount`'s selected test edited, both seams' starts are refused by
/// the before phase (the edited file is the selected test of one and lies
/// outside the other's packet surface), and the editor names the commit of
/// that file for each seam, alternating between them back to back.
#[test]
fn two_seams_under_one_root_each_read_their_own_start_refusal() -> Result<(), String> {
    let (_base, root) = two_seam_fixture("repair-start-two-seams")?;
    let (mut session, seams) = refreshed_seam_sessions(&root, "HEAD~1")?;
    let mut ids: Vec<String> = seams
        .iter()
        .map(|(_, diagnostic)| diagnostic_seam_id(diagnostic))
        .collect();
    ids.sort();
    ids.dedup();
    if seams.len() != 2 || ids.len() != 2 {
        return Err(format!(
            "fixture setup: two distinct seam diagnostics: {seams:?}"
        ));
    }
    for (uri, diagnostic) in &seams {
        expect_runnable_editor_start(&mut session, uri, diagnostic, "clean seam")?;
    }

    touch_test_file(&root, "tests/discount.rs")?;
    for round in 0..2 {
        for (uri, diagnostic) in &seams {
            expect_commit_before_editor_start(
                &mut session,
                uri,
                diagnostic,
                "tests/discount.rs",
                &format!("round {round}, seam {}", diagnostic_seam_id(diagnostic)),
            )?;
        }
    }
    for id in &ids {
        expect_before_phase_refuses_over(&root, id, "tests/discount.rs")?;
    }

    run_compat_git(&root, &["commit", "-q", "-am", "edit test"])?;
    for (uri, diagnostic) in &seams {
        expect_runnable_editor_start(&mut session, uri, diagnostic, "after the commit")?;
    }
    shutdown_exit_and_wait(&mut session)
}

#[cfg(feature = "lang-rust")]
#[path = "common/repair_start_fixture.rs"]
mod repair_start_fixture;

/// The inspection card can retain a proposed target on an unreached seam.
/// Starting a repair from the editor requires the stronger producer fact.
#[cfg(feature = "lang-rust")]
#[test]
fn no_test_path_start_uses_the_saved_workspace_finding_over_stdio() -> Result<(), String> {
    use repair_start_fixture::{CALLED_BASE, CALLED_NEW, LOYALTY_BASE, LOYALTY_NEW, LOYALTY_TEST};
    use serde_json::{Value, json};

    const CANONICAL_GAP: &str =
        "gap:rust:src/lib.rs:loyalty_price:predicate_boundary:predicate:member_years==5";

    for (base, changed, line, mode, cap, startable) in [
        (LOYALTY_BASE, LOYALTY_NEW, 6, "deep", "0", true),
        (CALLED_BASE, CALLED_NEW, 10, "deep", "0", false),
        (LOYALTY_BASE, LOYALTY_NEW, 6, "instant", "0", false),
        (LOYALTY_BASE, LOYALTY_NEW, 6, "deep", "2", false),
    ] {
        let fixture = unique_compat_fixture_root("repair-start")?;
        let root = &fixture.path;
        fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
        fs::create_dir_all(root.join("tests")).map_err(|e| e.to_string())?;
        for (file, source) in [
            (
                "Cargo.toml",
                "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            (".gitignore", "/target/\n"),
            ("src/lib.rs", base),
            ("tests/t.rs", LOYALTY_TEST),
        ] {
            fs::write(root.join(file), source).map_err(|e| e.to_string())?;
        }
        run_compat_git(root, &["-c", "init.defaultBranch=main", "init", "-q"])?;
        run_compat_git(root, &["add", "."])?;
        run_compat_git(
            root,
            &[
                "-c",
                "user.name=RIPR fixture",
                "-c",
                "user.email=fixture@ripr.invalid",
                "-c",
                "commit.gpgSign=false",
                "commit",
                "-qm",
                "base",
            ],
        )?;
        run_compat_git(root, &["checkout", "-qb", "feature"])?;
        fs::write(root.join("src/lib.rs"), changed).map_err(|e| e.to_string())?;
        run_compat_git(root, &["add", "."])?;
        run_compat_git(
            root,
            &[
                "-c",
                "user.name=RIPR fixture",
                "-c",
                "user.email=fixture@ripr.invalid",
                "-c",
                "commit.gpgSign=false",
                "commit",
                "-qm",
                "change",
            ],
        )?;

        let uri = editor_file_uri(&root.join("src/lib.rs"))?;
        let mut session = LspSession::spawn_with_env(&[("RIPR_REPO_EXPOSURE_SEAM_LIMIT", cap)])?;
        let initialize = session.request("initialize", json!({
            "rootUri": editor_file_uri(root)?,
            "initializationOptions": {"baseRef":"main", "checkMode":mode, "diagnosticProfile":"full"},
            "capabilities": {
                "textDocument":{"codeAction":{"disabledSupport":true,
                    "codeActionLiteralSupport":{"codeActionKind":{"valueSet":["quickfix"]}}}},
                "experimental":{"riprEditor":{"version":"0.10.0","commands":[
                    "ripr.copyContext","ripr.copyAgentRepairCommand"], "guardedTestEdit":false}}
            }
        }))?;
        expect_result(&initialize, "initialize")?;
        session.notify("initialized", Some(json!({})))?;
        let refresh = fire(
            &mut session,
            "workspace/executeCommand",
            json!({
                "command":"ripr.refresh", "arguments":[]
            }),
        )?;
        let deadline = Instant::now() + ANALYSIS_TIMEOUT;
        let mut diagnostic = None;
        let mut refreshed = false;
        while !refreshed || diagnostic.is_none() {
            let message = session.await_message(deadline, "repair-start seam diagnostics")?;
            if message["id"].as_u64() == Some(refresh) {
                expect_result(&message, "ripr.refresh")?;
                refreshed = true;
            }
            // The workspace publication can spell the same file differently
            // from the client (a literal drive colon where the client sent
            // `%3A`), so match the decoded path, not the raw text (#16323).
            if message["method"] == "textDocument/publishDiagnostics"
                && message
                    .pointer("/params/uri")
                    .and_then(Value::as_str)
                    .is_some_and(|published| same_fixture_file_uri(published, &uri))
                && let Some(entries) = message
                    .pointer("/params/diagnostics")
                    .and_then(Value::as_array)
                && let Some(seam) = entries.iter().find(|entry| {
                    entry["code"] == "ripr-seam-ungripped"
                        && entry.pointer("/range/start/line").and_then(Value::as_u64)
                            == Some(line - 1)
                        && entry["data"]["seam_kind"] == "predicate_boundary"
                })
            {
                diagnostic = Some(seam.clone());
            }
        }
        let diagnostic = diagnostic.ok_or("missing current seam")?;
        assert_eq!(diagnostic["data"]["evidence"]["reach"], "no");
        let seam = diagnostic["data"]["seam_id"]
            .as_str()
            .ok_or("missing seam id")?;
        let reply = session.request(
            "textDocument/codeAction",
            json!({
                "textDocument":{"uri":uri}, "range":diagnostic["range"],
                "context":{"diagnostics":[diagnostic]}
            }),
        )?;
        let actions = expect_result(&reply, "textDocument/codeAction")?
            .as_array()
            .ok_or("missing code action array")?;
        let start = actions.iter().find(|action| {
            action["command"]["command"] == "ripr.copyAgentRepairCommand"
                && action["disabled"].is_null()
        });
        assert_eq!(
            start.is_some(),
            startable,
            "{mode} seam at line {line}, cap {cap}: unexpected Start repair"
        );
        let start_command = if let Some(start) = start {
            let command = start
                .pointer("/command/arguments/0/command")
                .and_then(Value::as_str)
                .ok_or("missing start command")?;
            assert!(command.starts_with("ripr agent repair --root "));
            assert!(command.ends_with(&format!(" --seam-id {seam} --phase before")));
            assert_eq!(
                start["data"]["evidence_identity"],
                diagnostic["data"]["evidence_identity"]
            );
            Some(command)
        } else {
            None
        };

        // Request the server's read-only packet for the same current spot.
        // The command string is data, and none of the offered commands run.
        let reply = session.request(
            "workspace/executeCommand",
            json!({"command":"ripr.collectEvidenceContext","arguments":[{
                "seam_id": seam,
                "evidence_identity": diagnostic["data"]["evidence_identity"]
            }]}),
        )?;
        let context = expect_result(&reply, "ripr.collectEvidenceContext")?;
        assert_eq!(context["seam_id"], seam);
        assert_eq!(context["base"], "main");
        assert_eq!(context["mode"], mode);
        assert_eq!(context["range"]["start"], line);
        assert_eq!(context["evidence_path"]["reach"], "missing");
        assert_eq!(context["suggested_test"]["file"], "tests/loyalty_price.rs");
        assert_eq!(context.get("repair_command"), Some(&json!(start_command)));
        let inspection = context["agent_packet_command"]
            .as_str()
            .ok_or("missing inspection command")?;
        assert!(inspection.contains(&format!("--seam-id {seam}")));

        let card_action = actions.iter().find(|action| {
            action["command"]["command"] == "ripr.copyContext"
                && action
                    .pointer("/command/arguments/0/label")
                    .and_then(Value::as_str)
                    == Some("repair_card")
        });
        if cap == "0" {
            let card_action = card_action.ok_or("missing direct-copy RepairCard")?;
            assert_eq!(
                card_action["data"]["evidence_identity"],
                diagnostic["data"]["evidence_identity"]
            );
            let card: Value = serde_json::from_str(
                card_action
                    .pointer("/command/arguments/0/packet")
                    .and_then(Value::as_str)
                    .ok_or("missing card payload")?,
            )
            .map_err(|e| e.to_string())?;
            assert_eq!(card["subject"]["seam_id"], seam);
            // #5316: instant mode does not search the unchanged test file, so
            // its finding abstains to a static-limited `static_unknown`, which
            // mints no canonical gap; the card binds the seam alone.
            if mode == "instant" {
                assert!(card["subject"]["canonical_gap_id"].is_null(), "{card}");
            } else {
                assert_eq!(card["subject"]["canonical_gap_id"], CANONICAL_GAP);
            }
            assert_eq!(card["snapshot"]["currentness"], "current");
            assert_eq!(card["selected_target"]["file"], "tests/loyalty_price.rs");
            if startable {
                assert_eq!(card["canonical_next_action"]["action_class"], "run_command");
                assert_eq!(
                    card["canonical_next_action"]["command"]["role"],
                    "inspection"
                );
            } else if mode == "instant" {
                // #5316: with no canonical gap the card binds no finding
                // witness, so it fails closed to `unavailable` rather than
                // binding a witness by location; nothing is offered to run.
                assert_eq!(card["instruction"]["state"], "unavailable");
                assert!(card["next_action"].is_null(), "{card}");
            } else {
                assert_eq!(card["instruction"]["state"], "static_limitation");
                assert!(card["next_action"].is_null(), "{card}");
            }
        } else {
            assert!(card_action.is_none(), "capped inventory cannot bind a card");
            let status = execute_compat_command(&mut session, "ripr.collectWorkspaceStatus")?;
            assert_eq!(status["run_status"], "limited");
            let components = status
                .pointer("/analysis_status/components")
                .and_then(Value::as_array)
                .ok_or("missing component outcomes")?;
            assert!(
                components.iter().any(|outcome| {
                    outcome["component"] == "seam_inventory"
                        && outcome["state"] == "limited"
                        && outcome["kind"] == "seam_inventory_truncated"
                }),
                "{components:?}"
            );
        }
        let hover = session.request(
            "textDocument/hover",
            json!({
                "textDocument":{"uri":uri}, "position":diagnostic["range"]["start"]
            }),
        )?;
        let contents = expect_result(&hover, "textDocument/hover")?
            .pointer("/contents/value")
            .and_then(Value::as_str)
            .ok_or("missing seam hover")?;
        assert!(
            contents.contains("## Handoff, verify, and receipt commands"),
            "{contents}"
        );
        assert_eq!(
            contents.contains("repair (start here)"),
            startable,
            "{contents}"
        );
        shutdown_exit_and_wait(&mut session)?;
        assert!(!root.join("tests/loyalty_price.rs").exists());
        assert!(!root.join("target/ripr/repair-attempts").exists());
    }
    Ok(())
}

/// The `weakly_exposed` severities in one `publishDiagnostics` message for
/// `uri`, or `None` for any other message.
#[cfg(feature = "lang-rust")]
fn weakly_exposed_severities(message: &serde_json::Value, uri: &str) -> Option<Vec<i64>> {
    if message.get("method").and_then(serde_json::Value::as_str)
        != Some("textDocument/publishDiagnostics")
        || !same_fixture_file_uri(
            message
                .pointer("/params/uri")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default(),
            uri,
        )
    {
        return None;
    }
    let diagnostics = message.pointer("/params/diagnostics")?.as_array()?;
    Some(
        diagnostics
            .iter()
            .filter(|diagnostic| diagnostic["code"] == "weakly_exposed")
            .filter_map(|diagnostic| diagnostic["severity"].as_i64())
            .collect(),
    )
}

/// #17338: the same finding keeps one severity on an interactive open (the
/// seam inventory is deferred) and after an explicit `ripr.refresh` (the seam
/// inventory ran). It used to publish as Information on open and Warning
/// after the refresh, with an identical message.
#[cfg(feature = "lang-rust")]
#[test]
fn finding_severity_is_stable_across_open_and_refresh() -> Result<(), String> {
    let root = unique_compat_fixture_root("severity-stable")?;
    fs::create_dir_all(root.path.join("src"))
        .map_err(|err| format!("create fixture src failed: {err}"))?;
    fs::create_dir_all(root.path.join("tests"))
        .map_err(|err| format!("create fixture tests failed: {err}"))?;
    fs::write(
        root.path.join("Cargo.toml"),
        "[package]\nname = \"severity_stable\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .map_err(|err| format!("write fixture manifest failed: {err}"))?;
    fs::write(
        root.path.join("src/lib.rs"),
        "pub fn total(x: u32) -> u32 {\n    x - 10\n}\n",
    )
    .map_err(|err| format!("write fixture production file failed: {err}"))?;
    fs::write(
        root.path.join("tests/basic.rs"),
        "use severity_stable::total;\n#[test]\nfn total_is_positive() {\n    assert!(total(20) > 0);\n}\n",
    )
    .map_err(|err| format!("write fixture test file failed: {err}"))?;
    run_compat_git(&root.path, &["init", "-q"])?;
    run_compat_git(
        &root.path,
        &["config", "user.email", "ripr@example.invalid"],
    )?;
    run_compat_git(&root.path, &["config", "user.name", "RIPR Test"])?;
    run_compat_git(
        &root.path,
        &["add", "Cargo.toml", "src/lib.rs", "tests/basic.rs"],
    )?;
    run_compat_git(&root.path, &["commit", "-q", "-m", "base"])?;
    let changed = "pub fn total(x: u32) -> u32 {\n    x - 15\n}\n";
    fs::write(root.path.join("src/lib.rs"), changed)
        .map_err(|err| format!("write changed production fixture failed: {err}"))?;
    run_compat_git(&root.path, &["commit", "-q", "-am", "change production"])?;

    let root_uri = editor_file_uri(&root.path)?;
    let lib_uri = editor_file_uri(&root.path.join("src/lib.rs"))?;
    let mut session = LspSession::spawn()?;
    let initialize = session.request(
        "initialize",
        serde_json::json!({
            "processId": null,
            "rootUri": root_uri,
            "initializationOptions": {
                "baseRef": "HEAD~1",
                "diagnosticProfile": "full"
            },
            "capabilities": {},
        }),
    )?;
    expect_result(&initialize, "initialize")?;
    session.notify("initialized", Some(serde_json::json!({})))?;

    // Interactive open: the seam inventory is deferred for this refresh.
    session.notify(
        "textDocument/didOpen",
        Some(serde_json::json!({
            "textDocument": {
                "uri": lib_uri,
                "languageId": "rust",
                "version": 1,
                "text": changed,
            }
        })),
    )?;
    let deadline = Instant::now() + ANALYSIS_TIMEOUT;
    let on_open = loop {
        let message = session.await_message(deadline, "weakly_exposed publish after didOpen")?;
        if let Some(severities) = weakly_exposed_severities(&message, &lib_uri)
            && !severities.is_empty()
        {
            break severities;
        }
    };

    // Explicit refresh: the seam inventory runs.
    let refresh_id = fire(
        &mut session,
        "workspace/executeCommand",
        serde_json::json!({"command": "ripr.refresh", "arguments": []}),
    )?;
    let deadline = Instant::now() + ANALYSIS_TIMEOUT;
    let mut after_refresh: Option<Vec<i64>> = None;
    loop {
        let message = session.await_message(deadline, "ripr.refresh response")?;
        if let Some(severities) = weakly_exposed_severities(&message, &lib_uri) {
            after_refresh = Some(severities);
        }
        let is_response = message.get("result").is_some() || message.get("error").is_some();
        if is_response && message.get("id").and_then(serde_json::Value::as_u64) == Some(refresh_id)
        {
            expect_result(&message, "ripr.refresh")?;
            break;
        }
    }
    let grace_deadline = Instant::now() + SHUTDOWN_DRAIN_GRACE;
    while let Ok(message) = session.await_message(grace_deadline, "post-refresh publishes") {
        if let Some(severities) = weakly_exposed_severities(&message, &lib_uri) {
            after_refresh = Some(severities);
        }
    }
    let status = execute_compat_command(&mut session, "ripr.collectWorkspaceStatus")?;
    if status.get("run_status").and_then(serde_json::Value::as_str) != Some("full") {
        return Err(format!(
            "fixture setup: the explicit refresh must reach a full run, got: {status}"
        ));
    }
    // A refresh whose snapshot is unchanged may publish nothing for the file;
    // the open-time severities then stand.
    let after_refresh = after_refresh.unwrap_or_else(|| on_open.clone());
    if on_open != after_refresh {
        return Err(format!(
            "the same weakly_exposed finding changed severity: {on_open:?} on open, {after_refresh:?} after ripr.refresh"
        ));
    }
    if on_open != [2] {
        return Err(format!(
            "a weakly_exposed finding is a Warning (2) on open, as the CLI reports it; got {on_open:?}"
        ));
    }
    shutdown_exit_and_wait(&mut session)
}
