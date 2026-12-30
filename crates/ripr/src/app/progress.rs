//! Passive progress events for the shared check application pipeline.
//!
//! The producer reports only boundaries it has reached. Elapsed time is
//! observational and never becomes part of analysis identity or output.
//! Unknown work totals stay unknown: this layer does not invent percentages.

use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use crate::analysis::cancellation::AnalysisAbortKind;
use crate::analysis::workspace_prep_progress::WorkspaceIndexReadyHook;

/// Closed stage vocabulary for one check invocation.
///
/// `PreparingWorkspace` covers diff/repo-scoped discovery and workspace index
/// preparation before probe classification (#21570). CLI stderr and LSP
/// work-done mapping are later projections of these same identities.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AnalysisProgressStage {
    LoadingInput,
    PreparingWorkspace,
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
            Self::PreparingWorkspace => "preparing_workspace",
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
    pub(crate) fn boundary(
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

    /// Workspace-index counter for diff-scoped Rust preparation (#21570).
    fn workspace_prep_unit_emitter(&self) -> Option<Arc<dyn Fn(u64, u64) + Send + Sync>> {
        None
    }

    /// When true, [`ProgressRun::complete`] hands terminal boundaries to an
    /// outer owner (the CLI) instead of emitting [`AnalysisProgressStage::Completed`]
    /// immediately (#21570).
    fn defers_terminal_completion_to_outer_owner(&self) -> bool {
        false
    }

    /// Records when the in-app check pipeline finished so the CLI can attribute
    /// `finalizing` wall time after rendering (#21570).
    fn note_app_pipeline_finished_for_deferred_cli(
        &self,
        _app_finished_ms: u64,
        _scope: AnalysisProgressScope,
    ) {
    }

    /// When set, the producer can avoid duplicating a stage the sink already
    /// projected (for example a workspace-index boundary hook) (#21570).
    fn current_progress_stage(&self) -> Option<AnalysisProgressStage> {
        None
    }
}

struct ProgressRunState<'a> {
    sink: Option<&'a dyn AnalysisProgressSink>,
    scope: AnalysisProgressScope,
    started: Instant,
    terminal: bool,
    defer_terminal_to_cli: bool,
    cli_owns_terminal: bool,
    last_boundary_ms: u64,
    phase_mark: Option<(AnalysisProgressStage, u64)>,
}

/// Emits the `preparing_workspace` → `analyzing` boundary when the Rust index is ready (#21570).
pub(crate) struct WorkspaceIndexReadyBoundary<'a> {
    inner: Rc<RefCell<ProgressRunState<'a>>>,
}

impl<'a> WorkspaceIndexReadyBoundary<'a> {
    pub(crate) fn from_progress(progress: &ProgressRun<'a>) -> Self {
        Self {
            inner: Rc::clone(&progress.inner),
        }
    }

    pub(crate) fn emit(&mut self) {
        ProgressRun::emit_workspace_index_ready_boundary_from_inner(&self.inner);
    }
}

impl WorkspaceIndexReadyHook for WorkspaceIndexReadyBoundary<'_> {
    fn emit_rust_workspace_index_ready_boundary(&mut self) {
        self.emit();
    }
}

pub(crate) struct ProgressRun<'a> {
    inner: Rc<RefCell<ProgressRunState<'a>>>,
}

impl<'a> ProgressRun<'a> {
    /// Whether this run reports to a user-facing progress sink. The CLI
    /// installs one only for a human-format run without `--quiet`, so
    /// default-screen stderr notes follow the same switch (#17615).
    pub(crate) fn reports_to_user(&self) -> bool {
        self.inner.borrow().sink.is_some()
    }

    pub(crate) fn new(
        sink: Option<&'a dyn AnalysisProgressSink>,
        scope: AnalysisProgressScope,
    ) -> Self {
        Self::new_with_options(sink, scope, false)
    }

    pub(crate) fn new_deferring_terminal_to_cli(
        sink: Option<&'a dyn AnalysisProgressSink>,
        scope: AnalysisProgressScope,
    ) -> Self {
        Self::new_with_options(sink, scope, true)
    }

    fn new_with_options(
        sink: Option<&'a dyn AnalysisProgressSink>,
        scope: AnalysisProgressScope,
        defer_terminal_to_cli: bool,
    ) -> Self {
        let inner = Rc::new(RefCell::new(ProgressRunState {
            sink,
            scope,
            started: Instant::now(),
            terminal: false,
            defer_terminal_to_cli,
            cli_owns_terminal: false,
            last_boundary_ms: 0,
            phase_mark: None,
        }));
        Self { inner }
    }

    pub(crate) fn defers_terminal_to_cli(&self) -> bool {
        self.inner.borrow().defer_terminal_to_cli
    }

    pub(crate) fn workspace_prep_unit_emitter(
        &self,
    ) -> Option<Arc<dyn Fn(u64, u64) + Send + Sync>> {
        self.inner
            .borrow()
            .sink
            .and_then(AnalysisProgressSink::workspace_prep_unit_emitter)
    }

    fn emit_workspace_index_ready_boundary_from_inner(inner: &Rc<RefCell<ProgressRunState<'_>>>) {
        let Ok(mut state) = inner.try_borrow_mut() else {
            return;
        };
        if state.terminal {
            return;
        }
        if state.phase_mark.is_some_and(|(stage, _)| {
            matches!(
                stage,
                AnalysisProgressStage::Analyzing
                    | AnalysisProgressStage::BuildingOutput
                    | AnalysisProgressStage::Completed
            )
        }) {
            return;
        }
        Self::emit_now(&mut state, AnalysisProgressStage::Analyzing);
    }

    pub(crate) fn emit_analyzing_if_not_reached(&mut self) {
        let mut state = self.inner.borrow_mut();
        if state.terminal
            || state
                .phase_mark
                .is_some_and(|(stage, _)| stage == AnalysisProgressStage::Analyzing)
            || state
                .phase_mark
                .is_some_and(|(stage, _)| stage == AnalysisProgressStage::BuildingOutput)
        {
            return;
        }
        let skip_sink = state
            .sink
            .and_then(AnalysisProgressSink::current_progress_stage)
            == Some(AnalysisProgressStage::Analyzing);
        let boundary_ms = elapsed_ms(state.started);
        if crate::stderr_diagnostics() {
            for line in phase_timing_lines(
                state.scope,
                state.phase_mark,
                AnalysisProgressStage::Analyzing,
                boundary_ms,
            ) {
                eprintln_best_effort!("{line}");
            }
        }
        state.phase_mark = Some((AnalysisProgressStage::Analyzing, boundary_ms));
        if skip_sink {
            return;
        }
        let Some(sink) = state.sink else {
            return;
        };
        let event = AnalysisProgressEvent::boundary(
            AnalysisProgressStage::Analyzing,
            state.scope,
            boundary_ms,
        );
        let _ = catch_unwind(AssertUnwindSafe(|| sink.emit(event)));
    }

    /// Close in-app phases and record the handoff instant for CLI final timing.
    pub(crate) fn handoff_deferred_terminal_to_cli(&mut self) {
        let mut state = self.inner.borrow_mut();
        if !state.defer_terminal_to_cli || state.terminal || state.cli_owns_terminal {
            return;
        }
        let finished_ms = elapsed_ms(state.started);
        if crate::stderr_diagnostics()
            && let Some((previous_stage, started_ms)) = state.phase_mark
        {
            let duration_ms = finished_ms.saturating_sub(started_ms);
            eprintln_best_effort!(
                "{}",
                format_phase_duration_line(state.scope, previous_stage.as_str(), duration_ms)
            );
        }
        state.cli_owns_terminal = true;
        let scope = state.scope;
        if let Some(sink) = state.sink {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                sink.note_app_pipeline_finished_for_deferred_cli(finished_ms, scope);
            }));
        }
    }

    pub(crate) fn emit(&mut self, stage: AnalysisProgressStage) {
        let mut state = self.inner.borrow_mut();
        if state.terminal {
            return;
        }
        Self::emit_now(&mut state, stage);
    }

    /// Close the run as failed because of a user-fixable input problem
    /// (#9922). See [`AnalysisProgressSink::user_fixable_failure`].
    pub(crate) fn fail_user_fixable(&mut self) {
        let mut state = self.inner.borrow_mut();
        if state.terminal {
            return;
        }
        if let Some(sink) = state.sink {
            let _ = catch_unwind(AssertUnwindSafe(|| sink.user_fixable_failure()));
        }
        Self::finish(&mut state, AnalysisProgressStage::Failed);
    }

    pub(crate) fn complete(&mut self) {
        if self.defers_terminal_to_cli() {
            self.handoff_deferred_terminal_to_cli();
            return;
        }
        let mut state = self.inner.borrow_mut();
        Self::finish(&mut state, AnalysisProgressStage::Completed);
    }

    fn finish(state: &mut ProgressRunState<'a>, stage: AnalysisProgressStage) {
        Self::finish_with_total(state, stage, None);
    }

    fn finish_with_total(
        state: &mut ProgressRunState<'a>,
        stage: AnalysisProgressStage,
        total_override: Option<u64>,
    ) {
        if state.terminal {
            return;
        }
        state.terminal = true;
        Self::emit_now_with_total(state, stage, total_override);
    }

    fn emit_now(state: &mut ProgressRunState<'_>, stage: AnalysisProgressStage) {
        Self::emit_now_with_total(state, stage, None);
    }

    fn emit_now_with_total(
        state: &mut ProgressRunState<'_>,
        stage: AnalysisProgressStage,
        total_override: Option<u64>,
    ) {
        let boundary_ms = elapsed_ms(state.started);
        state.last_boundary_ms = boundary_ms;
        if crate::stderr_diagnostics()
            && !(state.defer_terminal_to_cli && stage.is_terminal_stage())
        {
            let report_ms = if stage.is_terminal_stage() {
                total_override.unwrap_or(boundary_ms)
            } else {
                boundary_ms
            };
            for line in phase_timing_lines(state.scope, state.phase_mark, stage, report_ms) {
                eprintln_best_effort!("{line}");
            }
        }
        state.phase_mark = Some((stage, boundary_ms));
        let Some(sink) = state.sink else {
            return;
        };
        let event = AnalysisProgressEvent::boundary(stage, state.scope, boundary_ms);
        let _ = catch_unwind(AssertUnwindSafe(|| sink.emit(event)));
    }
}

impl<'a> Drop for ProgressRun<'a> {
    fn drop(&mut self) {
        let mut state = self.inner.borrow_mut();
        if state.terminal || state.cli_owns_terminal {
            return;
        }
        let stage = match crate::analysis::cancellation::current_abort_kind() {
            Some(
                AnalysisAbortKind::Cancelled
                | AnalysisAbortKind::Superseded
                | AnalysisAbortKind::DeadlineExceeded,
            ) => AnalysisProgressStage::Cancelled,
            None => AnalysisProgressStage::Failed,
        };
        ProgressRun::finish(&mut state, stage);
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
        lines.push(format_phase_duration_line(
            scope,
            previous_stage.as_str(),
            now_ms.saturating_sub(started_ms),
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

fn format_phase_duration_line(
    scope: AnalysisProgressScope,
    phase: &str,
    duration_ms: u64,
) -> String {
    format!(
        "ripr: timing [{}] {phase} took {duration_ms} ms",
        scope.as_str()
    )
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Bracket one full-repo inventory walk and its artifact assembly with
/// repo-scope progress boundaries (#4945).
pub(crate) fn repo_inventory_with_progress<T, R>(
    sink: Option<&dyn AnalysisProgressSink>,
    inventory: impl FnOnce() -> Result<T, String>,
    assemble: impl FnOnce(T) -> Result<R, String>,
) -> Result<R, String> {
    let defer_terminal = sink.is_some_and(|sink| sink.defers_terminal_completion_to_outer_owner());
    let mut run = if defer_terminal {
        ProgressRun::new_deferring_terminal_to_cli(sink, AnalysisProgressScope::Repo)
    } else {
        ProgressRun::new(sink, AnalysisProgressScope::Repo)
    };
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
