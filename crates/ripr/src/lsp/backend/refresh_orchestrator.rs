//! Own LSP refresh admission, execution, publication and cancellation.

mod execution;
mod submission;
mod transaction;

#[cfg(test)]
pub(super) use submission::INTERACTIVE_REFRESH_DEBOUNCE;

pub(in crate::lsp) use transaction::RefreshTransaction;

#[cfg(test)]
use super::LspAnalysisConfig;
use super::{
    AnalysisProgressEnd, Backend, RefreshAttemptOutcome, RefreshDecision, RefreshRequest,
    RefreshScheduler,
};
#[cfg(test)]
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// A single session supplies both the scheduling authority and the state to publish.
pub(in crate::lsp) struct RefreshExecution<'a> {
    backend: &'a Backend,
}

#[cfg(test)]
impl Backend {
    pub(in crate::lsp) fn refresh_execution_for_test(&self) -> RefreshExecution<'_> {
        RefreshExecution { backend: self }
    }
}

#[derive(Default)]
pub(super) struct RefreshOrchestrator {
    pub(super) scheduler: Arc<RefreshScheduler>,
    /// At most one interactive trigger sleeps before sampling its workspace revision.
    debounce_window_open: AtomicBool,
    workspace_revision: Mutex<u64>,
    /// Highest workspace revision a published snapshot analyzed.
    last_published_workspace_revision: AtomicU64,
    #[cfg(test)]
    last_requested_workspace_revision: AtomicU64,
    #[cfg(test)]
    last_requested_config: Mutex<Option<LspAnalysisConfig>>,
    #[cfg(test)]
    last_requested_root: Mutex<Option<(PathBuf, u64)>>,
}

impl RefreshOrchestrator {
    pub(super) fn debounce_is_open(&self) -> bool {
        self.debounce_window_open.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub(super) fn set_debounce_open_for_test(&self, open: bool) {
        self.debounce_window_open.store(open, Ordering::Release);
    }

    fn claim_debounce(&self) -> Option<InteractiveDebounceClaim<'_>> {
        InteractiveDebounceClaim::try_acquire(&self.debounce_window_open)
    }

    pub(super) async fn drive(&self, backend: &Backend, decision: RefreshDecision) {
        // Armed before the first wait: a client that cancels the request while
        // the status is being sent drops this future, and the scheduler's
        // active request must end then too. Otherwise every later refresh
        // queues behind an attempt that never runs.
        let guard = match &decision {
            RefreshDecision::Start(request) => Some(RefreshCancellationGuard::new(
                backend,
                request.as_ref().clone(),
            )),
            _ => None,
        };
        // Dropping the handle detaches announcement from refresh completion.
        drop(backend.emit_progress_for_decision(&decision).await);
        let (mut request, mut cancellation_guard) = match (decision, guard) {
            (RefreshDecision::Start(request), Some(guard)) => {
                let request = *request;
                backend.mark_attempt_queued(&request);
                backend.publish_analysis_status().await;
                (request, guard)
            }
            (RefreshDecision::Queued { generation, .. }, _) => {
                if let Some(request) = self.scheduler.pending_request(generation) {
                    backend.mark_pending_attempt(&request);
                    backend.publish_analysis_status().await;
                    // #14526: no inline pull-marker re-serve here. It would
                    // await `workspace/diagnostic/refresh` (bounded only by
                    // the 30s client-request timeout) and hold this handler
                    // despite the answer-once-queued contract below; the
                    // active attempt's loop re-serves on its next transition.
                }
                backend.log_refresh_queued(generation).await;
                // #8733: answer once the scheduler has accepted (and
                // deduplicated) the queued request. The old idle-wait held
                // the `ripr.refresh` executeCommand response — and one of
                // the four notification-handler slots for interactive
                // triggers — parked for the entire in-flight analysis, up
                // to the production refresh deadline, so the recovery
                // gesture every failure surface names appeared dead. The
                // queued request still starts when the active attempt
                // finishes; nothing downstream depended on this wait.
                return;
            }
            (RefreshDecision::Start(_), None)
            | (RefreshDecision::Deduplicated | RefreshDecision::Stopped, _) => return,
        };
        // #14447: re-serve the marker only once the cancellation guard is
        // armed, so a handler dropped while the pull client answers the
        // refresh request still finishes the scheduler's active request. The
        // re-serve runs alongside the attempt and is dropped once the attempt
        // ends, so a pull client slow to answer `workspace/diagnostic/refresh`
        // delays neither analysis nor the attempt's outcome handling.
        loop {
            let attempt_started = Instant::now();
            let outcome = {
                let execution = RefreshExecution { backend };
                let attempt = execution.run_refresh_request(&request);
                let marker = backend.refresh_pending_marker_surfaces();
                tokio::pin!(attempt, marker);
                tokio::select! {
                    biased;
                    outcome = &mut attempt => outcome,
                    () = &mut marker => attempt.await,
                }
            };
            let attempt_duration = attempt_started.elapsed();
            self.scheduler
                .record_attempt_outcome(outcome, attempt_duration);
            backend.record_health_outcome(&request, outcome);
            backend.disclose_deadline_exceeded(&request, outcome).await;
            backend.publish_analysis_status().await;
            backend.end_progress_for_attempt(&request, outcome).await;
            backend
                .log_refresh_attempt_outcome(outcome, attempt_duration)
                .await;
            let Some(next) = self
                .scheduler
                .finish(&request, outcome == RefreshAttemptOutcome::Published)
            else {
                cancellation_guard.disarm();
                // #14447: an attempt that ended without a snapshot, with no
                // follow-up request, leaves the marker naming the route that
                // starts analysis again. A follow-up keeps "in progress", so
                // the start route never flashes between handed-off attempts.
                backend.refresh_pending_marker_surfaces().await;
                backend.mark_retained_lenses_stale().await;
                return;
            };
            request = next;
            cancellation_guard.update(request.clone());
            backend
                .progress
                .transition_to_analyzing(request.generation)
                .await;
            backend.mark_attempt_running(&request);
            backend.publish_analysis_status().await;
        }
    }
}

/// Claims the one in-flight interactive debounce window (#8528).
///
/// `try_acquire` fails when a window is already open: that trigger has
/// already advanced the workspace revision, so it returns without parking a
/// notification slot. The owner drops the claim after the sleep, then reads
/// `workspace_revision` so a folded trigger cannot be sampled into a request
/// that has already chosen its revision.
pub(super) struct InteractiveDebounceClaim<'a> {
    flag: &'a AtomicBool,
}

impl<'a> InteractiveDebounceClaim<'a> {
    fn try_acquire(flag: &'a AtomicBool) -> Option<Self> {
        if flag.swap(true, Ordering::AcqRel) {
            None
        } else {
            Some(Self { flag })
        }
    }
}

impl Drop for InteractiveDebounceClaim<'_> {
    fn drop(&mut self) {
        self.flag.store(false, Ordering::Release);
    }
}

pub(super) struct RefreshCancellationGuard<'a> {
    backend: &'a Backend,
    request: RefreshRequest,
    armed: bool,
}

impl<'a> RefreshCancellationGuard<'a> {
    pub(super) fn new(backend: &'a Backend, request: RefreshRequest) -> Self {
        Self {
            backend,
            request,
            armed: true,
        }
    }

    fn update(&mut self, request: RefreshRequest) {
        self.request = request;
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for RefreshCancellationGuard<'_> {
    fn drop(&mut self) {
        if self.armed && self.backend.refresh.scheduler.cancel(&self.request) {
            self.backend.mark_attempt_cancelled(&self.request);
            // The refresh loop is being dropped mid-flight (e.g. the
            // dispatcher cancelled the future), so its outcome-based end
            // never runs. Terminate this generation's token plus any queued
            // token the scheduler just cancelled. Best-effort: the send is
            // spawned because Drop is synchronous; the tracker's registry
            // keeps the end exactly-once.
            if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                let progress = Arc::clone(&self.backend.progress);
                let generation = self.request.generation;
                runtime.spawn(async move {
                    progress
                        .end(generation, AnalysisProgressEnd::Cancelled)
                        .await;
                    progress.end_queued(AnalysisProgressEnd::Cancelled).await;
                });
            }
            // Invariant: guard drops outside a current tokio runtime (sync
            // teardown) skip the best-effort end entirely. That is accepted
            // rather than hidden: the tracker's registry never emits a second
            // end, and a skipped end only leaves the client without a terminal
            // for a generation that never produced diagnostics.
        }
    }
}
