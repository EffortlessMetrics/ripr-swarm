//! Standard LSP work-done progress for accepted analysis requests (#1971).
//!
//! Every accepted refresh generation gets one progress token
//! (`ripr-analysis-{generation}`) created via `window/workDoneProgress/create`
//! and driven by `$/progress` notifications:
//!
//! - begin (`queued` for a coalesced request, `analyzing` for an immediately
//!   started request) -> optional bounded reports at real phase boundaries
//!   (queued -> analyzing, analyzing -> publishing) -> exactly one terminal
//!   end (complete | limited | failed | cancelled | superseded | not_started).
//!
//! Rules enforced here:
//!
//! - deduplicated requests never reach this module, so they create no token;
//! - the denominator for real percentages is unknown, so no percentage is
//!   ever emitted — title/message + phase only;
//! - terminal intent suppresses new announcements/reports; registry custody
//!   survives cancellation while cleanup waits. End sends serialize per token,
//!   and successful cleanup removes the entry before releasing its token lock;
//! - progress is best-effort: a client error on
//!   `window/workDoneProgress/create` is logged and the token is dropped
//!   (per the spec no progress notifications may follow a failed create);
//!   analysis state is never touched;
//! - clients without `window.workDoneProgress` support see no progress
//!   traffic at all (`supported` stays false and every entry point no-ops);
//! - generic messages only: no file paths, source excerpts, or config
//!   values. Reasons, scopes, failure kinds, and run statuses are internal
//!   enum tags.
//!
//! The richer RIPR-specific `ripr/analysisStatus` notification remains the
//! authoritative status channel; the terminal end message is derived from
//! the same attempt outcome/run status so the two surfaces agree.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tower_lsp_server::Client;
use tower_lsp_server::ls_types::{
    MessageType, ProgressParams, ProgressParamsValue, ProgressToken, WorkDoneProgress,
    WorkDoneProgressBegin, WorkDoneProgressEnd, WorkDoneProgressReport,
    notification::Progress as ProgressNotification,
};

use super::progress_stages::stage_report_message;
use super::refresh_scheduler::RefreshRequest;
use super::state::AnalysisFailureKind;

use crate::app::AnalysisProgressStage;

/// Lifecycle phase of an accepted analysis request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum AnalysisProgressPhase {
    /// Accepted while another analysis is active; waiting to start.
    Queued,
    /// Actively running workspace analysis.
    Analyzing,
}

impl AnalysisProgressPhase {
    fn begin_message(self, request: &RefreshRequest) -> String {
        match self {
            Self::Queued => format!(
                "queued; waiting for the active analysis ({})",
                request.reason.as_str()
            ),
            Self::Analyzing => format!("analyzing workspace ({})", request.reason.as_str()),
        }
    }
}

/// Terminal state for one progress token. Every accepted generation ends
/// with exactly one of these on every path — completion, failure,
/// cancellation, deadline expiry, supersession, root invalidation, or a
/// pre-start stop.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum AnalysisProgressEnd {
    /// Snapshot published with run status `full`.
    Complete,
    /// Snapshot published with a limited run status. Carries no run-status
    /// tag: the tag is machine-only vocabulary and stays on the typed
    /// `ripr/analysisStatus` payload; the client-facing end message is a
    /// pinned human phrase (see `Self::message`).
    Limited,
    /// Analysis or analysis task failed (carries the internal failure kind
    /// tag, e.g. `analysis_error`/`task_failure`; never the raw error, which
    /// may contain paths).
    Failed(Option<AnalysisFailureKind>),
    Cancelled,
    /// The physical refresh deadline (#1972) expired mid-attempt; the
    /// refresh was dropped fail-closed with no committed limited snapshot.
    DeadlineExceeded,
    Superseded,
    NotStarted,
}

impl AnalysisProgressEnd {
    fn message(&self) -> String {
        match self {
            Self::Complete => "analysis complete".to_string(),
            Self::Limited => "analysis completed with limited evidence".to_string(),
            Self::Failed(Some(kind)) => format!("analysis failed ({})", kind.as_str()),
            Self::Failed(None) => "analysis failed".to_string(),
            Self::Cancelled => "analysis cancelled".to_string(),
            Self::DeadlineExceeded => "analysis deadline exceeded".to_string(),
            Self::Superseded => "analysis superseded by a newer request".to_string(),
            Self::NotStarted => "analysis did not start".to_string(),
        }
    }
}

/// One `$/progress` notification payload.
pub(super) enum ProgressNotificationValue {
    Begin { title: String, message: String },
    Report { message: String },
    End { message: String },
}

pub(super) type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Transport for progress traffic. Abstracted so unit tests can record the
/// wire sequence without a live client.
pub(super) trait ProgressSink: Send + Sync {
    fn create(&self, token: String) -> BoxFuture<'_, Result<(), String>>;
    fn notify(&self, token: String, value: ProgressNotificationValue) -> BoxFuture<'_, ()>;
}

impl ProgressSink for Client {
    fn create(&self, token: String) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            self.create_work_done_progress(ProgressToken::String(token))
                .await
                .map_err(|error| error.to_string())
        })
    }

    fn notify(&self, token: String, value: ProgressNotificationValue) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let value = match value {
                ProgressNotificationValue::Begin { title, message } => {
                    ProgressParamsValue::WorkDone(WorkDoneProgress::Begin(WorkDoneProgressBegin {
                        title,
                        // Server-driven analysis is not cancelled through this
                        // token, so no cancel button is advertised.
                        cancellable: Some(false),
                        message: Some(message),
                        // No fabricated percentages: the denominator is
                        // unknown, so progress stays unbounded.
                        percentage: None,
                    }))
                }
                ProgressNotificationValue::Report { message } => ProgressParamsValue::WorkDone(
                    WorkDoneProgress::Report(WorkDoneProgressReport {
                        message: Some(message),
                        ..WorkDoneProgressReport::default()
                    }),
                ),
                ProgressNotificationValue::End { message } => {
                    ProgressParamsValue::WorkDone(WorkDoneProgress::End(WorkDoneProgressEnd {
                        message: Some(message),
                    }))
                }
            };
            self.send_notification::<ProgressNotification>(ProgressParams {
                token: ProgressToken::String(token),
                value,
            })
            .await;
        })
    }
}

struct TokenRecord {
    token: String,
    phase: AnalysisProgressPhase,
    // Terminal intent retains registry custody while awaited cleanup can be
    // canceled, and suppresses late Begin/report even before cleanup completes.
    terminal: Option<AnalysisProgressEnd>,
    // Shared by same-token senders and retryable terminal cleanup.
    notifications: Arc<tokio::sync::Mutex<TokenNotifications>>,
}

#[derive(Default)]
struct TokenNotifications {
    /// True once the `$/progress` begin notification has actually been sent.
    /// A token ended while `started == false` is removed silently: per the LSP
    /// spec no progress notifications may precede a begin, and none may follow
    /// a failed create.
    started: bool,
    /// Last producer stage forwarded as a report on this token (#4811).
    /// Consecutive duplicate stage events are suppressed so repeated
    /// equivalent events stay within the declared record ceiling.
    last_stage: Option<AnalysisProgressStage>,
    /// Stages produced while the detached announce was still waiting for the
    /// client's `create` answer (#9362). They are queued behind `Begin` and
    /// flushed in producer order once it is sent, never dropped. Consecutive
    /// duplicates collapse and the queue is capped at
    /// `MAX_PENDING_STAGE_REPORTS`; past the cap the newest repeats are
    /// dropped, which the three-stage producer vocabulary never reaches.
    pending_stages: Vec<AnalysisProgressStage>,
}

/// Upper bound on stage reports queued ahead of `Begin`; the producer
/// vocabulary has three reportable stages, so this only guards repeats.
const MAX_PENDING_STAGE_REPORTS: usize = 8;

fn progress_token(generation: u64) -> String {
    format!("ripr-analysis-{generation}")
}

/// Owns the progress-token registry for accepted analysis generations.
///
/// Terminal intent and per-token serialization keep cleanup retryable while
/// waiting, silence late announcements/reports, and prevent concurrent or
/// repeated terminal paths from completing two ends for one token.
pub(super) struct AnalysisProgressTracker {
    client: Client,
    sink: Mutex<Arc<dyn ProgressSink>>,
    supported: AtomicBool,
    tokens: Arc<Mutex<BTreeMap<u64, TokenRecord>>>,
    /// Liveness bound for the `window/workDoneProgress/create` round trip
    /// (#5278). Announcement is detached from refresh (#9149); the bound
    /// also limits how long that best-effort task waits for the client.
    client_request_timeout: std::time::Duration,
}

impl AnalysisProgressTracker {
    pub(super) fn new(client: Client) -> Self {
        Self::with_client_request_timeout(client, super::transport_bounds::CLIENT_REQUEST_TIMEOUT)
    }

    pub(super) fn with_client_request_timeout(
        client: Client,
        client_request_timeout: std::time::Duration,
    ) -> Self {
        let sink: Arc<dyn ProgressSink> = Arc::new(client.clone());
        Self {
            client,
            sink: Mutex::new(sink),
            supported: AtomicBool::new(false),
            tokens: Arc::new(Mutex::new(BTreeMap::new())),
            client_request_timeout,
        }
    }

    pub(super) fn set_supported(&self, supported: bool) {
        self.supported.store(supported, Ordering::SeqCst);
    }

    #[cfg(test)]
    pub(super) fn is_supported(&self) -> bool {
        self.supported.load(Ordering::SeqCst)
    }

    #[cfg(test)]
    fn set_sink(&self, sink: Arc<dyn ProgressSink>) {
        if let Ok(mut current) = self.sink.lock() {
            *current = sink;
        }
    }

    #[cfg(test)]
    pub(super) fn install_recorder(&self, sink: Arc<RecordingSink>) {
        let recorder: Arc<dyn ProgressSink> = sink;
        self.set_sink(recorder);
        self.set_supported(true);
    }

    /// Install an arbitrary test transport (for example a sink whose sends
    /// never resolve) so bounded-drain guarantees can be exercised without a
    /// live client.
    #[cfg(test)]
    pub(super) fn install_test_sink(&self, sink: Arc<dyn ProgressSink>) {
        self.set_sink(sink);
        self.set_supported(true);
    }

    fn sink(&self) -> Option<Arc<dyn ProgressSink>> {
        self.sink.lock().ok().map(|sink| Arc::clone(&sink))
    }

    /// Register before spawning the announcement so termination can always
    /// remove an accepted token, even before the task is first polled.
    fn register(&self, request: &RefreshRequest, phase: AnalysisProgressPhase) -> bool {
        if !self.supported.load(Ordering::SeqCst) {
            return false;
        }
        let Ok(mut tokens) = self.tokens.lock() else {
            return false;
        };
        if tokens.contains_key(&request.generation) {
            return false;
        }
        tokens.insert(
            request.generation,
            TokenRecord {
                token: progress_token(request.generation),
                phase,
                terminal: None,
                notifications: Arc::new(tokio::sync::Mutex::new(TokenNotifications::default())),
            },
        );
        true
    }

    /// Progress is advisory: an unanswered create must not hold refresh or
    /// shutdown in the transport's request pipeline (#9149).
    pub(super) fn begin_detached(
        self: &Arc<Self>,
        request: &RefreshRequest,
        phase: AnalysisProgressPhase,
    ) -> Option<tokio::task::JoinHandle<()>> {
        if !self.register(request, phase) {
            return None;
        }
        let tracker = Arc::clone(self);
        let request = request.clone();
        Some(tokio::spawn(
            async move { tracker.announce(&request).await },
        ))
    }

    #[cfg(test)]
    pub(super) async fn begin(&self, request: &RefreshRequest, phase: AnalysisProgressPhase) {
        if self.register(request, phase) {
            self.announce(request).await;
        }
    }

    async fn announce(&self, request: &RefreshRequest) {
        let Some(notifications) = self.notification_state(request.generation) else {
            return;
        };
        let Some(sink) = self.sink() else {
            return;
        };
        let token = progress_token(request.generation);
        // #5278: the create is a server→client request whose response can
        // never arrive once the transport read loop has fused (or if the
        // client simply never answers). Expiry takes the same drop-and-log
        // path as any other create failure; analysis state is unaffected.
        let created =
            match tokio::time::timeout(self.client_request_timeout, sink.create(token.clone()))
                .await
            {
                Ok(result) => result,
                Err(_) => Err(format!(
                    "no response within its {}s liveness bound (#5278)",
                    self.client_request_timeout.as_secs()
                )),
            };
        if let Err(error) = created {
            if let Ok(mut tokens) = self.tokens.lock() {
                tokens.remove(&request.generation);
            }
            self.client
                .log_message(
                    MessageType::WARNING,
                    format!(
                        "ripr work-done progress unavailable for generation {}: {error}",
                        request.generation
                    ),
                )
                .await;
            return;
        }
        let mut notifications = notifications.lock().await;
        let phase = {
            let Ok(tokens) = self.tokens.lock() else {
                return;
            };
            let Some(record) = tokens.get(&request.generation) else {
                // Terminated while create was pending: #1971 requires silence.
                return;
            };
            if record.terminal.is_some() {
                return;
            }
            record.phase
        };
        sink.notify(
            token.clone(),
            ProgressNotificationValue::Begin {
                title: "ripr analysis".to_string(),
                message: phase.begin_message(request),
            },
        )
        .await;
        // A terminal owner may have marked this entry while Begin was
        // sending. Cleanup must observe this completed Begin and send End
        // after acquiring the same token lock.
        notifications.started = true;
        // Stages issued while `create` was pending follow Begin in producer
        // order under the same token lock, so End still comes last (#9362).
        let pending = std::mem::take(&mut notifications.pending_stages);
        // Held stages are advisory and this send holds the token lock that
        // End needs: apply the stage drain budget so a client that stops
        // reading after Begin cannot pin cleanup.
        let _ = tokio::time::timeout(super::progress_stages::STAGE_DRAIN_BUDGET, async {
            for stage in pending {
                let Some(message) = stage_report_message(stage) else {
                    continue;
                };
                let live = self.tokens.lock().is_ok_and(|tokens| {
                    tokens.get(&request.generation).is_some_and(|record| {
                        record.terminal.is_none()
                            && record.phase == AnalysisProgressPhase::Analyzing
                    })
                });
                if !live || notifications.last_stage == Some(stage) {
                    continue;
                }
                notifications.last_stage = Some(stage);
                sink.notify(
                    token.clone(),
                    ProgressNotificationValue::Report {
                        message: message.to_string(),
                    },
                )
                .await;
            }
        })
        .await;
    }

    fn notification_state(
        &self,
        generation: u64,
    ) -> Option<Arc<tokio::sync::Mutex<TokenNotifications>>> {
        let tokens = self.tokens.lock().ok()?;
        tokens
            .get(&generation)
            .map(|record| Arc::clone(&record.notifications))
    }

    /// Move a queued token to `analyzing` on the SAME token when the queued
    /// request starts. An unstarted token records the new phase silently.
    /// No-op for tokens already analyzing or unknown.
    pub(super) async fn transition_to_analyzing(&self, generation: u64) {
        let Some(notifications) = self.notification_state(generation) else {
            return;
        };
        let notifications = notifications.lock().await;
        let token = {
            let Ok(mut tokens) = self.tokens.lock() else {
                return;
            };
            let Some(record) = tokens.get_mut(&generation) else {
                return;
            };
            if record.terminal.is_some() || record.phase != AnalysisProgressPhase::Queued {
                return;
            }
            record.phase = AnalysisProgressPhase::Analyzing;
            if !notifications.started {
                // A delayed create must announce the current phase when it
                // succeeds, rather than claiming the promoted request is queued.
                return;
            }
            record.token.clone()
        };
        let Some(sink) = self.sink() else {
            return;
        };
        sink.notify(
            token,
            ProgressNotificationValue::Report {
                message: "analyzing workspace".to_string(),
            },
        )
        .await;
    }

    /// Bounded report at the real phase boundary where analysis results are
    /// about to be published.
    pub(super) async fn report_publishing(&self, generation: u64) {
        let Some(notifications) = self.notification_state(generation) else {
            return;
        };
        let notifications = notifications.lock().await;
        let token = {
            let Ok(tokens) = self.tokens.lock() else {
                return;
            };
            let Some(record) = tokens.get(&generation) else {
                return;
            };
            if record.terminal.is_some()
                || !notifications.started
                || record.phase != AnalysisProgressPhase::Analyzing
            {
                return;
            }
            record.token.clone()
        };
        let Some(sink) = self.sink() else {
            return;
        };
        sink.notify(
            token,
            ProgressNotificationValue::Report {
                message: "publishing diagnostics".to_string(),
            },
        )
        .await;
    }

    /// Bounded report carrying one shared producer stage identity (#4811).
    ///
    /// This is the standard work-done consumption of the same
    /// `AnalysisProgressStage` vocabulary the CLI projects onto stderr:
    /// `loading_input`, `analyzing`, and `building_output` each become one
    /// client-appropriate bounded report on the accepted generation's token.
    /// Terminal stages are never reported here — the terminal disposition
    /// stays derived from the attempt outcome so cancellation, timeout,
    /// supersession, failure, and limited/deferred states keep their typed
    /// honesty and can never publish a fake completed stage.
    ///
    /// Reports are message-only: no percentage is ever attached, so unknown
    /// totals stay unknown. No-ops (never an error, never analysis-relevant):
    /// unsupported clients, unknown generations, tokens still queued,
    /// terminal stages, and consecutive duplicate stages. A stage issued while
    /// the detached announce is still waiting for `create` is queued behind
    /// `Begin` (#9362); a token that never starts drops it with the record.
    pub(super) async fn report_stage(&self, generation: u64, stage: AnalysisProgressStage) {
        let Some(notifications) = self.notification_state(generation) else {
            return;
        };
        let mut notifications = notifications.lock().await;
        if !self.supported.load(Ordering::SeqCst) {
            return;
        }
        let Some(message) = stage_report_message(stage) else {
            return;
        };
        let token = {
            let Ok(mut tokens) = self.tokens.lock() else {
                return;
            };
            let Some(record) = tokens.get_mut(&generation) else {
                return;
            };
            if record.terminal.is_some() || record.phase != AnalysisProgressPhase::Analyzing {
                return;
            }
            if !notifications.started {
                // The detached announce has not sent Begin yet: queue behind
                // it instead of dropping the stage (#9362).
                let last = notifications
                    .pending_stages
                    .last()
                    .copied()
                    .or(notifications.last_stage);
                if last != Some(stage)
                    && notifications.pending_stages.len() < MAX_PENDING_STAGE_REPORTS
                {
                    notifications.pending_stages.push(stage);
                }
                return;
            }
            if notifications.last_stage == Some(stage) {
                return;
            }
            notifications.last_stage = Some(stage);
            record.token.clone()
        };
        let Some(sink) = self.sink() else {
            return;
        };
        sink.notify(
            token,
            ProgressNotificationValue::Report {
                message: message.to_string(),
            },
        )
        .await;
    }

    /// Mark one token terminal before awaiting its sender. Registry custody
    /// remains available if the waiting cleanup future is canceled.
    pub(super) async fn end(&self, generation: u64, end: AnalysisProgressEnd) {
        let notifications = {
            let Ok(mut tokens) = self.tokens.lock() else {
                return;
            };
            let Some(record) = tokens.get_mut(&generation) else {
                return;
            };
            record.terminal.get_or_insert(end);
            Arc::clone(&record.notifications)
        };
        self.finish_end(generation, notifications).await;
    }

    async fn finish_end(
        &self,
        generation: u64,
        notifications: Arc<tokio::sync::Mutex<TokenNotifications>>,
    ) {
        let notifications = notifications.lock_owned().await;
        let (token, end) = {
            let Ok(tokens) = self.tokens.lock() else {
                return;
            };
            let Some(record) = tokens.get(&generation) else {
                return;
            };
            let Some(end) = &record.terminal else {
                return;
            };
            (record.token.clone(), end.clone())
        };
        // #1971: never send End for a token whose Begin was not sent.
        if notifications.started
            && let Some(sink) = self.sink()
        {
            // A transport can enqueue End before its send future completes.
            // Keep that one send and its lock alive even if the awaiting
            // caller is canceled; a retry must not send a second End.
            let tokens = Arc::clone(&self.tokens);
            let delivery = tokio::spawn(async move {
                sink.notify(
                    token,
                    ProgressNotificationValue::End {
                        message: end.message(),
                    },
                )
                .await;
                if let Ok(mut tokens) = tokens.lock() {
                    tokens.remove(&generation);
                }
                drop(notifications);
            });
            let _ = delivery.await;
        } else if let Ok(mut tokens) = self.tokens.lock() {
            tokens.remove(&generation);
        }
    }

    /// Mark every queued token before awaiting cleanup. Cancellation cannot
    /// drop the unvisited entries of a bulk drain; their terminal intent also
    /// prevents a delayed create from announcing them in the meantime.
    pub(super) async fn end_queued(&self, end: AnalysisProgressEnd) {
        let pending = {
            let Ok(mut tokens) = self.tokens.lock() else {
                return;
            };
            tokens
                .iter_mut()
                .filter(|(_, record)| record.phase == AnalysisProgressPhase::Queued)
                .map(|(generation, record)| {
                    record.terminal.get_or_insert_with(|| end.clone());
                    (*generation, Arc::clone(&record.notifications))
                })
                .collect::<Vec<_>>()
        };
        for (generation, notifications) in pending {
            self.finish_end(generation, notifications).await;
        }
    }

    /// Mark every open token before awaiting cleanup. A drain still awaits
    /// each token's in-flight notification; this is not a total shutdown
    /// latency bound. Unvisited records retain registry custody on cancellation.
    pub(super) async fn end_all(&self, end: AnalysisProgressEnd) {
        let pending = {
            let Ok(mut tokens) = self.tokens.lock() else {
                return;
            };
            tokens
                .iter_mut()
                .map(|(generation, record)| {
                    record.terminal.get_or_insert_with(|| end.clone());
                    (*generation, Arc::clone(&record.notifications))
                })
                .collect::<Vec<_>>()
        };
        for (generation, notifications) in pending {
            self.finish_end(generation, notifications).await;
        }
    }
}

#[cfg(test)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum ProgressEvent {
    Create {
        token: String,
    },
    Begin {
        token: String,
        title: String,
        message: String,
    },
    Report {
        token: String,
        message: String,
    },
    End {
        token: String,
        message: String,
    },
}

#[cfg(test)]
#[derive(Default)]
pub(super) struct RecordingSink {
    events: Mutex<Vec<ProgressEvent>>,
    fail_create: AtomicBool,
}

#[cfg(test)]
impl RecordingSink {
    pub(super) fn events(&self) -> Vec<ProgressEvent> {
        self.events
            .lock()
            .map(|events| events.clone())
            .unwrap_or_default()
    }

    pub(super) fn set_fail_create(&self, fail: bool) {
        self.fail_create.store(fail, Ordering::SeqCst);
    }

    fn push(&self, event: ProgressEvent) {
        if let Ok(mut events) = self.events.lock() {
            events.push(event);
        }
    }
}

#[cfg(test)]
impl ProgressSink for RecordingSink {
    fn create(&self, token: String) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            self.push(ProgressEvent::Create { token });
            if self.fail_create.load(Ordering::SeqCst) {
                return Err("client rejected work-done progress create".to_string());
            }
            Ok(())
        })
    }

    fn notify(&self, token: String, value: ProgressNotificationValue) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            match value {
                ProgressNotificationValue::Begin { title, message } => {
                    self.push(ProgressEvent::Begin {
                        token,
                        title,
                        message,
                    });
                }
                ProgressNotificationValue::Report { message } => {
                    self.push(ProgressEvent::Report { token, message });
                }
                ProgressNotificationValue::End { message } => {
                    self.push(ProgressEvent::End { token, message });
                }
            }
        })
    }
}

#[cfg(test)]
mod tests;
