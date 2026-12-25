//! Passive progress events for the shared check application pipeline.
//!
//! The producer reports only boundaries it has reached. Elapsed time is
//! observational and never becomes part of analysis identity or output.
//! Unknown work totals stay unknown: this layer does not invent percentages.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::time::Instant;

use crate::analysis::cancellation::AnalysisAbortKind;

/// Closed stage vocabulary for one check invocation.
///
/// Substages such as indexing or classification are omitted until those
/// producers own trustworthy counters. CLI stderr and LSP work-done mapping
/// are later projections of these same identities.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AnalysisProgressStage {
    LoadingInput,
    Analyzing,
    BuildingOutput,
    Completed,
    Cancelled,
    Failed,
}

impl AnalysisProgressStage {
    /// Stable lowercase token: the `analyzing` in a `ripr progress:` line and
    /// the `ripr: timing [scope] ...` phase lines printed under `-v` or
    /// `RIPR_VERBOSE`.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::LoadingInput => "loading_input",
            Self::Analyzing => "analyzing",
            Self::BuildingOutput => "building_output",
            Self::Completed => "completed",
            Self::Cancelled => "cancelled",
            Self::Failed => "failed",
        }
    }

    const fn is_terminal_stage(self) -> bool {
        matches!(self, Self::Completed | Self::Cancelled | Self::Failed)
    }
}

/// Mode identity without a checkout path or source text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AnalysisProgressScope {
    Diff,
    Worktree,
    Repo,
}

impl AnalysisProgressScope {
    /// Stable lowercase token for stderr: the `[worktree]` in a progress line
    /// and the `scope = worktree` in the `-v` diagnostics are this value.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Diff => "diff",
            Self::Worktree => "worktree",
            Self::Repo => "repo",
        }
    }
}

/// One bounded, path-free progress observation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct AnalysisProgressEvent {
    pub(crate) stage: AnalysisProgressStage,
    pub(crate) scope: AnalysisProgressScope,
    pub(crate) completed_units: Option<u64>,
    pub(crate) total_units: Option<u64>,
    pub(crate) elapsed_ms: u64,
}

impl AnalysisProgressEvent {
    fn boundary(
        stage: AnalysisProgressStage,
        scope: AnalysisProgressScope,
        elapsed_ms: u64,
    ) -> Self {
        Self {
            stage,
            scope,
            completed_units: None,
            total_units: None,
            elapsed_ms,
        }
    }

    #[cfg(test)]
    fn is_terminal(self) -> bool {
        matches!(
            self.stage,
            AnalysisProgressStage::Completed
                | AnalysisProgressStage::Cancelled
                | AnalysisProgressStage::Failed
        )
    }
}

/// Optional, best-effort observer. Implementations must return quickly.
/// A sink failure, including a panic, cannot change the check result.
pub(crate) trait AnalysisProgressSink {
    fn emit(&self, event: AnalysisProgressEvent);

    /// Called immediately before a `Failed` terminal when the failure is a
    /// user-fixable input problem (unresolvable base, missing diff file,
    /// unusable root or config) that the caller reports as its own error
    /// (#9922). A human-facing sink may suppress the `failed` projection so
    /// it does not read like an internal crash; the `Failed` event is still
    /// delivered, so protocol sinks keep their terminal. Default: no-op.
    fn user_fixable_failure(&self) {}

    /// A `'static` seam-count emitter the inventory walk can capture onto
    /// rayon workers (#8643). Default `None` keeps unknown totals unknown.
    /// The returned function must not change analysis identity; a panic is
    /// isolated by [`repo_inventory_with_progress`].
    fn unit_emitter(&self) -> Option<Arc<dyn Fn(u64, u64) + Send + Sync>> {
        None
    }
}

pub(crate) struct ProgressRun<'a> {
    sink: Option<&'a dyn AnalysisProgressSink>,
    scope: AnalysisProgressScope,
    started: Instant,
    terminal: bool,
    /// The last stage boundary and its elapsed time, recorded only under
    /// `-v`/`RIPR_VERBOSE` so the phase-timing lines can name how long each
    /// stage took. Off, it stays `None` and costs nothing.
    phase_mark: Option<(AnalysisProgressStage, u64)>,
}

impl<'a> ProgressRun<'a> {
    /// Whether this run reports to a user-facing progress sink. The CLI
    /// installs one only for a human-format run without `--quiet`, so
    /// default-screen stderr notes follow the same switch (#17615).
    pub(crate) fn reports_to_user(&self) -> bool {
        self.sink.is_some()
    }

    pub(crate) fn new(
        sink: Option<&'a dyn AnalysisProgressSink>,
        scope: AnalysisProgressScope,
    ) -> Self {
        Self {
            sink,
            scope,
            started: Instant::now(),
            terminal: false,
            phase_mark: None,
        }
    }

    pub(crate) fn emit(&mut self, stage: AnalysisProgressStage) {
        if self.terminal {
            return;
        }
        self.emit_now(stage);
    }

    /// Close the run as failed because of a user-fixable input problem
    /// (#9922). See [`AnalysisProgressSink::user_fixable_failure`].
    pub(crate) fn fail_user_fixable(&mut self) {
        if self.terminal {
            return;
        }
        if let Some(sink) = self.sink {
            let _ = catch_unwind(AssertUnwindSafe(|| sink.user_fixable_failure()));
        }
        self.finish(AnalysisProgressStage::Failed);
    }

    pub(crate) fn complete(&mut self) {
        self.finish(AnalysisProgressStage::Completed);
    }

    fn finish(&mut self, stage: AnalysisProgressStage) {
        if self.terminal {
            return;
        }
        self.terminal = true;
        self.emit_now(stage);
    }

    fn emit_now(&mut self, stage: AnalysisProgressStage) {
        if crate::stderr_diagnostics() {
            let now = elapsed_ms(self.started);
            // Best effort, never `eprintln!`: this also runs from `Drop`
            // during an unwind, where a closed stderr pipe must not turn
            // into a second panic and an abort. The macro still closes an
            // open in-place progress row before the line.
            for line in phase_timing_lines(self.scope, self.phase_mark, stage, now) {
                eprintln_best_effort!("{line}");
            }
            self.phase_mark = Some((stage, now));
        }
        let Some(sink) = self.sink else {
            return;
        };
        let event = AnalysisProgressEvent::boundary(stage, self.scope, elapsed_ms(self.started));
        let _ = catch_unwind(AssertUnwindSafe(|| sink.emit(event)));
    }
}

impl Drop for ProgressRun<'_> {
    fn drop(&mut self) {
        let stage = match crate::analysis::cancellation::current_abort_kind() {
            Some(
                AnalysisAbortKind::Cancelled
                | AnalysisAbortKind::Superseded
                | AnalysisAbortKind::DeadlineExceeded,
            ) => AnalysisProgressStage::Cancelled,
            None => AnalysisProgressStage::Failed,
        };
        self.finish(stage);
    }
}

/// The `-v`/`RIPR_VERBOSE` phase-timing lines for one stage boundary: the
/// previous stage's duration, and the run total when `stage` is terminal.
/// Pure so the wording is testable without a clock or stderr capture.
fn phase_timing_lines(
    scope: AnalysisProgressScope,
    previous: Option<(AnalysisProgressStage, u64)>,
    stage: AnalysisProgressStage,
    now_ms: u64,
) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some((previous_stage, started_ms)) = previous {
        lines.push(format!(
            "ripr: timing [{}] {} took {} ms",
            scope.as_str(),
            previous_stage.as_str(),
            now_ms.saturating_sub(started_ms)
        ));
    }
    if stage.is_terminal_stage() {
        lines.push(format!(
            "ripr: timing [{}] {} after {} ms total",
            scope.as_str(),
            stage.as_str(),
            now_ms
        ));
    }
    lines
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Bracket one full-repo inventory walk and its artifact assembly with
/// repo-scope progress boundaries (#4945).
///
/// The repo-scoped formats drive the seam walkers from the render layer, so
/// this is the repo-scope analog of [`crate::app::check::check_with_progress`]: the same closed
/// stage vocabulary at the same [`AnalysisProgressScope::Repo`] scope, emitted
/// around the walk the caller owns. `LoadingInput` opens the run at the
/// diff-path's entry boundary and is followed immediately by `Analyzing`:
/// the inventory closures own corpus discovery and the walk/classification
/// compute together, and no separate discovery/compute boundary exists
/// without re-plumbing the inventory signatures, so `Analyzing` is the one
/// honest coarse stage for the whole walk (heartbeats report under it).
/// `BuildingOutput` covers the assembly callback and `Completed` the producer
/// boundary. The CLI projection holds `Completed` until the command has
/// committed stdout. An early return through either closure drops the run,
/// which fail-closes as `failed` (or `cancelled`) exactly like the
/// diff-scoped path.
pub(crate) fn repo_inventory_with_progress<T, R>(
    sink: Option<&dyn AnalysisProgressSink>,
    inventory: impl FnOnce() -> Result<T, String>,
    assemble: impl FnOnce(T) -> Result<R, String>,
) -> Result<R, String> {
    let mut run = ProgressRun::new(sink, AnalysisProgressScope::Repo);
    run.emit(AnalysisProgressStage::LoadingInput);
    run.emit(AnalysisProgressStage::Analyzing);
    let units_listener = sink
        .and_then(AnalysisProgressSink::unit_emitter)
        .map(|emit| {
            Arc::new(move |completed: u64, total: u64| {
                let _ = catch_unwind(AssertUnwindSafe(|| emit(completed, total)));
            }) as Arc<dyn Fn(u64, u64) + Send + Sync>
        });
    let value = crate::analysis::inventory_progress::with_listener(units_listener, inventory)?;
    run.emit(AnalysisProgressStage::BuildingOutput);
    let assembled = assemble(value)?;
    run.complete();
    Ok(assembled)
}

#[cfg(test)]
mod tests;
