//! Map shared producer-owned analysis stages onto standard LSP work-done
//! progress (#4811).
//!
//! The producer vocabulary (`crate::app::AnalysisProgressStage`) is the only
//! stage authority. This module is a pure projection: it invents no stage,
//! percentage, or counter. Terminal stages are never reported through the
//! mapping — the terminal disposition stays derived from the attempt
//! outcome (`AnalysisProgressEnd`), which carries the typed lifecycle
//! granularity (limited/deferred, deadline, supersession) the producer
//! boundary alone cannot express. Cancellation, timeout, supersession and
//! failure therefore never publish a fake completed stage.
//!
//! [`StageReportBridge`] exists because the producer sink is synchronous
//! (`AnalysisProgressSink::emit`) while the tracker is async: the blocking
//! analysis closure pushes events into the bridge, and a drain task on the
//! async side forwards them to the accepted generation's token as bounded
//! `$/progress` reports. The bridge is best-effort: a stalled drain or a
//! transport failure cannot change the analysis result.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::sync::Notify;

use super::progress::AnalysisProgressTracker;
use crate::app::{AnalysisProgressEvent, AnalysisProgressSink, AnalysisProgressStage};

/// Client-appropriate bounded wording for one shared producer stage.
///
/// Returns `None` for terminal stages: terminals are the outcome-derived
/// end's job, never a report. Every non-terminal producer stage has exactly
/// one mapping; removing or diluting this mapping breaks the cross-surface
/// parity oracle even though legacy begin/end traffic still emits text
/// (#4811 control 10).
pub(super) fn stage_report_message(stage: AnalysisProgressStage) -> Option<&'static str> {
    match stage {
        AnalysisProgressStage::LoadingInput => Some("loading input"),
        // #21570 / #4811: LSP keeps the three-report budget; workspace prep is
        // folded into `loading input` on stderr only.
        AnalysisProgressStage::PreparingWorkspace => None,
        AnalysisProgressStage::Analyzing => Some("analyzing workspace"),
        AnalysisProgressStage::BuildingOutput => Some("building output"),
        AnalysisProgressStage::Completed
        | AnalysisProgressStage::Cancelled
        | AnalysisProgressStage::Failed => None,
    }
}

/// Synchronous producer-sink side of the stage bridge.
///
/// `emit` only appends to a bounded in-memory queue and wakes the drain; it
/// never blocks on transport and never touches analysis state, so progress
/// mapping failure cannot fail or strengthen the underlying analysis result
/// (#4811 mapping law).
pub(super) struct StageReportBridge {
    queue: Mutex<VecDeque<AnalysisProgressEvent>>,
    notify: Notify,
    finished: AtomicBool,
}

impl StageReportBridge {
    pub(super) fn new() -> Self {
        Self {
            queue: Mutex::new(VecDeque::new()),
            notify: Notify::new(),
            finished: AtomicBool::new(false),
        }
    }

    /// Pop the next queued producer event, if any.
    pub(super) fn pop(&self) -> Option<AnalysisProgressEvent> {
        match self.queue.lock() {
            Ok(mut queue) => queue.pop_front(),
            Err(poisoned) => poisoned.into_inner().pop_front(),
        }
    }

    /// True once the producer side has finished (the analysis closure has
    /// returned) and the drain may exit after one final drain pass.
    pub(super) fn is_finished(&self) -> bool {
        self.finished.load(Ordering::SeqCst)
    }

    /// Stop the drain: flag first, then wake. `Notify::notify_one` stores a
    /// permit, so the drain cannot miss the wakeup even when it is between
    /// its final pop and `wait`.
    pub(super) fn finish(&self) {
        self.finished.store(true, Ordering::SeqCst);
        self.notify.notify_one();
    }

    /// Wait until an event may be queued or the bridge finished. A stale
    /// permit from an earlier emit/finish makes this return immediately,
    /// which the drain's pop-then-check loop tolerates.
    pub(super) async fn wait(&self) {
        self.notify.notified().await;
    }
}

impl Default for StageReportBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl AnalysisProgressSink for StageReportBridge {
    fn emit(&self, event: AnalysisProgressEvent) {
        match self.queue.lock() {
            Ok(mut queue) => queue.push_back(event),
            Err(poisoned) => poisoned.into_inner().push_back(event),
        }
        self.notify.notify_one();
    }
}

/// Keeps the producer's output boundary behind the LSP-only spot inventory
/// (#5143).
///
/// A full refresh walks the repo-wide seam inventory after the shared check
/// pipeline has returned, so forwarding the check's `building_output` as it
/// arrives would name output building for the whole walk. The walk is
/// analysis and has no stage of its own: this sink holds `building_output`
/// and the `completed` that follows it until [`Self::release`], which leaves
/// `analyzing` as the reported stage meanwhile. It adds, renames and reorders
/// no producer stage. Events never released (a failed check) are dropped.
pub(super) struct OutputStageHold<'a> {
    inner: &'a dyn AnalysisProgressSink,
    held: Mutex<Vec<AnalysisProgressEvent>>,
}

impl<'a> OutputStageHold<'a> {
    pub(super) fn new(inner: &'a dyn AnalysisProgressSink) -> Self {
        Self {
            inner,
            held: Mutex::new(Vec::new()),
        }
    }

    /// Forward the held events in the order the producer emitted them.
    pub(super) fn release(&self) {
        let held = match self.held.lock() {
            Ok(mut held) => std::mem::take(&mut *held),
            Err(poisoned) => std::mem::take(&mut *poisoned.into_inner()),
        };
        for event in held {
            self.inner.emit(event);
        }
    }
}

impl AnalysisProgressSink for OutputStageHold<'_> {
    fn emit(&self, event: AnalysisProgressEvent) {
        if !matches!(
            event.stage,
            AnalysisProgressStage::BuildingOutput | AnalysisProgressStage::Completed
        ) {
            self.inner.emit(event);
            return;
        }
        match self.held.lock() {
            Ok(mut held) => held.push(event),
            Err(poisoned) => poisoned.into_inner().push(event),
        }
    }
}

/// Budget for forwarding advisory stage reports once the producer finished.
/// A stalled client may delay, never block, result handling and the next
/// refresh: the drain task and the backend's defensive final forward each
/// apply this bound, so the worst-case added delay is twice this budget.
/// Stage reports are progress-only, and the outcome-derived end (emitted
/// after this request resolves) still reports the terminal disposition on
/// the same bounded transport the legacy begin/end traffic already uses.
pub(super) const STAGE_DRAIN_BUDGET: Duration = Duration::from_secs(5);

/// Forward every queued stage report to the tracker's accepted generation,
/// waiting for in-flight forwards at most [`STAGE_DRAIN_BUDGET`]. Returns the
/// number of reports forwarded. On budget exhaustion the wait is abandoned:
/// reports are advisory, and the outcome-derived end still reports the
/// terminal disposition.
pub(super) async fn drain_stage_reports(
    bridge: &StageReportBridge,
    tracker: &AnalysisProgressTracker,
    generation: u64,
) -> usize {
    let outcome = tokio::time::timeout(STAGE_DRAIN_BUDGET, async {
        let mut forwarded = 0usize;
        loop {
            while let Some(event) = bridge.pop() {
                tracker.report_stage(generation, event.stage).await;
                forwarded += 1;
            }
            if bridge.is_finished() {
                break forwarded;
            }
            bridge.wait().await;
        }
    })
    .await;
    outcome.unwrap_or(0)
}

#[cfg(test)]
mod tests;
