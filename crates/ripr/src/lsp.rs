mod action_contract;
mod actions;
pub(crate) mod agent_protocol;
mod analysis_thread;
mod backend;
mod capabilities;
mod client_features;
mod component_outcome;
mod config;
pub mod diagnostic_budget;
mod diagnostic_catalog;
mod diagnostics;
mod dollar_requests;
mod fix_instruction_authority;
mod frame_recovery;
mod gap_artifacts;
mod git_inputs;
mod git_ref_watch;
mod hover;
mod initialize_repair;
mod input_identity;
mod lens;
mod panic_containment;
mod parent_death_watchdog;
mod payload_bounds;
mod position;
mod progress;
mod progress_stages;
mod refresh_scheduler;
mod repair_card;
mod resolved_findings;
#[cfg(test)]
mod saved_edit_measurement;
#[cfg(test)]
mod saved_edit_sequence;
mod session_end;
#[cfg(test)]
mod source_origin_tests;
mod start_here;
mod state;
#[cfg(test)]
mod tests;
mod transport_bounds;
mod uri;
mod watched_source_drift;
mod workspace_folder_bounds;

use backend::Backend;
pub use diagnostics::{DiagnosticBatch, workspace_diagnostic_batches};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};
use tower::Service;
use tower_lsp_server::jsonrpc::{Request, Response};
use tower_lsp_server::ls_types::{LSPAny, notification::Notification};
use tower_lsp_server::{ClientSocket, LspService, Server};

pub(super) struct AnalysisStatusNotification;

impl Notification for AnalysisStatusNotification {
    type Params = LSPAny;
    const METHOD: &'static str = "ripr/analysisStatus";
}

const COPY_CONTEXT_COMMAND: &str = "ripr.copyContext";
const COPY_AGENT_REPAIR_COMMAND: &str = "ripr.copyAgentRepairCommand";
const COPY_AGENT_PACKET_COMMAND: &str = "ripr.copyAgentPacketCommand";
const COPY_AGENT_BRIEF_COMMAND: &str = "ripr.copyAgentBriefCommand";
const COPY_BEFORE_SNAPSHOT_COMMAND: &str = "ripr.copyBeforeSnapshotCommand";
const COPY_AFTER_SNAPSHOT_COMMAND: &str = "ripr.copyAfterSnapshotCommand";
const COPY_AGENT_VERIFY_COMMAND: &str = "ripr.copyAgentVerifyCommand";
const COPY_AGENT_RECEIPT_COMMAND: &str = "ripr.copyAgentReceiptCommand";
const COPY_SUGGESTED_ASSERTION_COMMAND: &str = "ripr.copySuggestedAssertion";
const COPY_TARGETED_TEST_BRIEF_COMMAND: &str = "ripr.copyTargetedTestBrief";
const COLLECT_CONTEXT_COMMAND: &str = "ripr.collectContext";
const COLLECT_EVIDENCE_CONTEXT_COMMAND: &str = "ripr.collectEvidenceContext";
const COLLECT_WORKSPACE_STATUS_COMMAND: &str = "ripr.collectWorkspaceStatus";
const COLLECT_REPAIR_PACKET_COMMAND: &str = "ripr.collectRepairPacket";
const COLLECT_TOP_LIMITATION_COMMAND: &str = "ripr.collectTopLimitation";
const COLLECT_RECEIPT_STATUS_COMMAND: &str = "ripr.collectReceiptStatus";
const OPEN_RELATED_TEST_COMMAND: &str = "ripr.openRelatedTest";
const SHOW_RELATED_TEST_COMMAND: &str = "ripr.showRelatedTest";
const REFRESH_COMMAND: &str = "ripr.refresh";
const HOVER_TEXT: &str = "ripr estimates static RIPR exposure for changed Rust behavior. Run `ripr check --format json` for current findings.";

pub fn serve() -> Result<(), String> {
    // Each save re-indexes the workspace; unchanged files' parse facts are
    // served from memory instead of being decoded from the disk cache again.
    crate::analysis::enable_process_fact_memo();
    // Classifying a saved change reads whole test files for their
    // assertions; unchanged files keep their reading between saves.
    crate::analysis::enable_process_assertion_readings();
    // Index passes that read one file's text for an answer keep it too.
    crate::analysis::enable_process_text_memos();
    // Every refresh runs on one analysis thread; its per-run syntax memo
    // keeps the products that are pure in their text key between refreshes.
    crate::analysis::keep_pure_run_products_between_runs();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|err| format!("failed to start LSP runtime: {err}"))?;
    runtime.block_on(serve_stdio())
}

async fn serve_stdio() -> Result<(), String> {
    let ending = serve_stdio_session().await?;
    // #14219: the session ends with exit 0 either way; this line is the
    // only place a client's server log shows why it stopped.
    write_session_notice(ending, &mut std::io::stderr().lock());
    Ok(())
}

/// Writes the ending's stderr notice, if any, best effort. `eprintln!`
/// panics when stderr is closed, which the startup boundary would turn into
/// exit 2; a client that stopped reading the server log must still see the
/// session's exit 0. The notice is fixed text, so no terminal sanitizing is
/// needed.
fn write_session_notice(ending: SessionEnding, stderr: &mut impl std::io::Write) {
    if let Some(notice) = ending.stderr_notice() {
        let _ = writeln!(stderr, "{notice}");
    }
}

async fn serve_stdio_session() -> Result<SessionEnding, String> {
    let watched_parent = parent_death_watchdog::initial_parent_process_id();
    let root =
        std::env::current_dir().map_err(|err| format!("failed to get current dir: {err}"))?;
    let stdin = tokio::io::stdin();
    let stdout = tokio::io::stdout();
    serve_streams(
        stdin,
        stdout,
        root,
        &transport_bounds::TransportBounds::default(),
        watched_parent,
    )
    .await
}

/// How a served session stopped (#14219).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SessionEnding {
    /// The client sent `exit`.
    Exit,
    /// The input stream closed, including the write-stall trip, which ends
    /// input on purpose.
    InputClosed,
    /// The read loop stopped while input was still open: the codec refused
    /// a message with no frame boundary to recover at (a bad header or an
    /// oversized frame). The client received one error reply with a null id
    /// and nothing else. A well-framed body the codec refuses no longer ends
    /// the session (#14219, `frame_recovery`).
    /// This is the catch-all for any other stop with input open, such as the
    /// service refusing to become ready, which tower-lsp-server only logs.
    UndecodableInput,
}

impl SessionEnding {
    fn stderr_notice(self) -> Option<&'static str> {
        match self {
            Self::Exit | Self::InputClosed => None,
            Self::UndecodableInput => Some(
                "ripr lsp: stopped while input was still open, typically after a message header it could not decode or a message over the size cap (answered with one JSON-RPC error with a null id). The session does not recover from this; restart the language server.",
            ),
        }
    }
}

/// Serves one LSP session over the given transport pair with the reviewed
/// ingress/concurrency/egress bounds from `lsp/transport_bounds.rs` (issue
/// #2034). Separated from `serve_stdio` so the bounded composition is
/// exercised in-process by tests, not only by spawned binaries.
async fn serve_streams<I, O>(
    stdin: I,
    stdout: O,
    root: std::path::PathBuf,
    bounds: &transport_bounds::TransportBounds,
    watched_parent: Option<u32>,
) -> Result<SessionEnding, String>
where
    I: tokio::io::AsyncRead + Unpin,
    O: tokio::io::AsyncWrite + Unpin,
{
    let (stdin, stdout) = bounds.wrap(stdin, stdout);
    // #10016: repair raw non-ASCII URIs in the first initialize frame before
    // tower-lsp-server's strict RFC 3986 Uri parser rejects the whole request.
    let (service, socket) = build_service(root.clone(), bounds.client_request_timeout);
    // #11439: `exit` and the end of stdin cancel in-flight analysis, so the
    // server does not wait out a refresh that can no longer be delivered.
    let session_end = session_end::SessionEnd::new(service.inner().session_end_hook());
    let analysis_thread = service.inner().analysis_thread();
    parent_death_watchdog::spawn_parent_death_watchdog(
        session_end.clone(),
        Arc::clone(&analysis_thread),
        watched_parent,
    );
    let stdin = initialize_repair::InitializeRepairReader::new(stdin);
    // #14219: a well-framed body the codec refuses gets its error reply and
    // the session keeps serving the next frame.
    let stdin = frame_recovery::FrameRecoveryReader::new(stdin);
    let stdin = session_end::EndOfInput::new(stdin, session_end.clone());
    let input_reached_eof = stdin.eof_flag();
    let order = ShutdownExitOrder::default().ending_session_with(session_end);

    Server::new(stdin, stdout, socket)
        .concurrency_level(bounds.request_concurrency)
        .serve(panic_containment::ContainPanics(
            frame_recovery::AnswerUndecodableMessages(dollar_requests::AnswerDollarRequests(
                RecordShutdownExit::new(service, order.clone()),
            )),
        ))
        .await;
    // #20780: `exit` stops serving without waiting for the refresh it just
    // cancelled, and a Git child that refresh is waiting on outlives a process
    // that ends first. A wait that fails to start changes nothing else.
    let _ = tokio::task::spawn_blocking(move || analysis_thread.finish_cancelled_jobs()).await;
    if order.exit_without_shutdown() {
        return Err(
            "lsp: received `exit` without a prior `shutdown` request; LSP section exit requires a nonzero exit"
                .to_string(),
        );
    }
    if order.exit_received() {
        Ok(SessionEnding::Exit)
    } else if input_reached_eof.load(Ordering::SeqCst) {
        Ok(SessionEnding::InputClosed)
    } else {
        Ok(SessionEnding::UndecodableInput)
    }
}

/// Shutdown/exit order observed on the wire (#5249).
///
/// LSP section exit says a server that receives `exit` without a prior
/// `shutdown` "should exit with an error code". tower-lsp-server stops
/// unconditionally, so the order is recorded here and `serve_streams`
/// reports the violation as a failure (exit 2 through the CLI failure
/// mapping). EOF and malformed-frame termination never set the exit flag,
/// so their exit-0 contract is unchanged.
#[derive(Clone, Default)]
struct ShutdownExitOrder {
    shutdown_received: Arc<AtomicBool>,
    exit_received: Arc<AtomicBool>,
    /// Signalled when `exit` arrives (#11439).
    session_end: Option<session_end::SessionEnd>,
}

impl ShutdownExitOrder {
    fn ending_session_with(mut self, session_end: session_end::SessionEnd) -> Self {
        self.session_end = Some(session_end);
        self
    }

    fn record(&self, method: &str) {
        match method {
            "shutdown" => self.shutdown_received.store(true, Ordering::SeqCst),
            "exit" => {
                self.exit_received.store(true, Ordering::SeqCst);
                if let Some(session_end) = &self.session_end {
                    session_end.signal();
                }
            }
            _ => {}
        }
    }

    fn exit_received(&self) -> bool {
        self.exit_received.load(Ordering::SeqCst)
    }

    fn exit_without_shutdown(&self) -> bool {
        self.exit_received.load(Ordering::SeqCst) && !self.shutdown_received.load(Ordering::SeqCst)
    }
}

/// Records `shutdown`/`exit` order so `serve_streams` can exit nonzero when
/// `exit` arrives without a prior `shutdown` (#5249). `exit` is a
/// notification, so its receipt alone counts; `shutdown` is a request, so
/// only a processed request authorizes a clean exit — an ID-less `shutdown`
/// notification never does (#6253 review). tower-lsp-server 0.23 exposes no
/// `id()` getter (only the consuming `into_parts`), so `shutdown` is
/// recorded on the response path: the inner service answers a real request
/// with `Some` and drops a notification to `None`. Observes only; answers
/// pass through untouched, and the existing `$/`-request layer keeps its
/// position outside this one.
struct RecordShutdownExit<S> {
    inner: S,
    order: ShutdownExitOrder,
}

impl<S> RecordShutdownExit<S> {
    fn new(inner: S, order: ShutdownExitOrder) -> Self {
        Self { inner, order }
    }
}

impl<S> Service<Request> for RecordShutdownExit<S>
where
    S: Service<Request, Response = Option<Response>>,
    S::Future: Send + 'static,
{
    type Response = Option<Response>;
    type Error = S::Error;
    type Future = Pin<Box<dyn Future<Output = Result<Option<Response>, S::Error>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, request: Request) -> Self::Future {
        let method = request.method().to_owned();
        // `exit` arrives as a notification, so its receipt alone counts:
        // even if the inner service errors or the call is cancelled, the
        // message arrived. `shutdown` records on the response path below.
        if method == "exit" {
            self.order.record("exit");
        }
        let future = self.inner.call(request);
        let order = self.order.clone();
        Box::pin(async move {
            let response = future.await?;
            if method == "shutdown" && response.is_some() {
                order.record("shutdown");
            }
            Ok(response)
        })
    }
}

/// Builds the LSP service with the standard trace lifecycle registered
/// (`$/setTrace`, #2035, RIPR-SPEC-0137). tower-lsp-server has no native
/// `$/setTrace` handler — unregistered notifications are silently dropped —
/// so the notification is registered as a custom method whose handler takes
/// untyped params and validates them manually (a typed-params parse failure
/// would be dropped silently). The framed duplex tests use this same
/// constructor so the trace contract is exercised through the wire harness.
/// `client_request_timeout` is the backend's server→client request liveness
/// bound (#5278); the reviewed default lives in `transport_bounds`.
fn build_service(
    root: std::path::PathBuf,
    client_request_timeout: std::time::Duration,
) -> (LspService<Backend>, ClientSocket) {
    LspService::build(|client| {
        Backend::new(client, root).with_client_request_timeout(client_request_timeout)
    })
    .custom_method("$/setTrace", Backend::set_trace)
    .custom_method(
        "ripr/listActionableItems",
        Backend::ripr_list_actionable_items,
    )
    .finish()
}

#[cfg(test)]
mod surface_conformance_tests;
