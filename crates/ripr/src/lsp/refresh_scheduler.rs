use super::config::LspAnalysisConfig;
use super::input_identity::LspAnalysisInputIdentity;
use crate::analysis::cancellation::{AnalysisAbortKind, AnalysisCancellationToken};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum RefreshScope {
    Interactive,
    Full,
}

impl RefreshScope {
    pub(super) fn defer_seam_inventory(self) -> bool {
        matches!(self, Self::Interactive)
    }

    fn covers(self, requested: Self) -> bool {
        matches!(self, Self::Full) || self == requested
    }

    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Interactive => "interactive",
            Self::Full => "full",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum RefreshReason {
    DidOpen,
    DidSave,
    DidClose,
    ConfigReload,
    ExplicitRefresh,
    /// A watched non-buffer diagnostics input changed on disk: the root gap
    /// decision ledger or the root `.git/HEAD` (#4896).
    WatchedInput,
}

impl RefreshReason {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::DidOpen => "did_open",
            Self::DidSave => "did_save",
            Self::DidClose => "did_close",
            Self::ConfigReload => "config_reload",
            Self::ExplicitRefresh => "explicit_refresh",
            Self::WatchedInput => "watched_input",
        }
    }

    /// Whether a request for this reason must resolve Git inputs against the
    /// live repository and bypass input-identity dedup. The refresh input
    /// identity carries neither the gap ledger contents nor the checked-out
    /// branch, so a watched-input refresh deduplicated against an equal
    /// identity would silently keep the diagnostics the event invalidated.
    fn resolves_fresh(self) -> bool {
        matches!(self, Self::ExplicitRefresh | Self::WatchedInput)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum RefreshAttemptOutcome {
    Published,
    Failed,
    Cancelled,
    DeadlineExceeded,
    Superseded,
    NotStarted,
}

impl RefreshAttemptOutcome {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Published => "published",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::DeadlineExceeded => "deadline_exceeded",
            Self::Superseded => "superseded",
            Self::NotStarted => "not_started",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct RefreshTelemetrySnapshot {
    pub(super) did_open_requests: u64,
    pub(super) did_save_requests: u64,
    pub(super) did_close_requests: u64,
    pub(super) config_reload_requests: u64,
    pub(super) explicit_refresh_requests: u64,
    pub(super) watched_input_requests: u64,
    pub(super) analyses_started: u64,
    pub(super) requests_coalesced: u64,
    pub(super) active_attempts_cooperatively_cancelled: u64,
    pub(super) completed_but_superseded: u64,
    pub(super) snapshots_published: u64,
    pub(super) failed_attempts: u64,
    pub(super) pending_queue_high_water: u64,
    pub(super) latest_save_to_snapshot_ms: Option<u128>,
    pub(super) last_superseded_attempt_ms: Option<u128>,
    /// Fresh Git input resolutions performed for refresh requests (#2000,
    /// RIPR-SPEC-0142). Every increment is one bounded resolution: a single
    /// `git rev-parse` probe for a requested base, or the loader's
    /// default-base candidate probe when no base was requested (#2261).
    /// Deduplicated in-episode requests and cache reuses do not increment
    /// this, which is the subprocess saving.
    pub(super) git_input_resolutions: u64,
}

#[derive(Clone, Debug)]
struct RefreshInputIdentity {
    root: PathBuf,
    config: LspAnalysisConfig,
    workspace_revision: u64,
    input_identity: LspAnalysisInputIdentity,
}

impl PartialEq for RefreshInputIdentity {
    /// Semantic equality: the same root at the same saved-workspace revision
    /// with the same EFFECTIVE analysis settings. The retained-layer
    /// bookkeeping (which layer supplied a setting — the initialization
    /// options or the workspace/configuration pull) is deliberately not
    /// compared: the pull rewrites that bookkeeping when it applies, and
    /// treating the rewritten bookkeeping as a new input made every request
    /// after the pull supersede the just-committed snapshot, withdrawing
    /// full-seam evidence the explicit refresh had published (#7408 matrix).
    fn eq(&self, other: &Self) -> bool {
        self.root == other.root
            && self.workspace_revision == other.workspace_revision
            && self.config.effective_settings_eq(&other.config)
            && self.input_identity == other.input_identity
    }
}

impl Eq for RefreshInputIdentity {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct RefreshRequest {
    pub(super) generation: u64,
    pub(super) authority_epoch: u64,
    pub(super) input_identity: LspAnalysisInputIdentity,
    /// The one typed Git-input record resolved for this request (#2000,
    /// RIPR-SPEC-0142). Carried per generation so concurrently queued
    /// requests can never mix Git input records.
    pub(super) git_inputs: super::git_inputs::ResolvedGitInputs,
    pub(super) root: PathBuf,
    pub(super) config: LspAnalysisConfig,
    pub(super) workspace_revision: u64,
    pub(super) scope: RefreshScope,
    pub(super) reason: RefreshReason,
    pub(super) cancellation: AnalysisCancellationToken,
}

impl RefreshRequest {
    fn identity(&self) -> RefreshInputIdentity {
        RefreshInputIdentity {
            root: self.root.clone(),
            config: self.config.clone(),
            workspace_revision: self.workspace_revision,
            input_identity: self.input_identity.clone(),
        }
    }

    pub(super) fn input_identity_id(&self) -> String {
        self.input_identity.stable_id()
    }
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum RefreshDecision {
    Start(Box<RefreshRequest>),
    Queued {
        generation: u64,
        /// The previously queued generation this request replaced, when one
        /// existed. The replaced request is cancelled and will never run, so
        /// the caller must terminate any per-generation resources (work-done
        /// progress token) it owns.
        superseded_pending: Option<u64>,
    },
    Deduplicated,
    Stopped,
}

/// Advance the scheduler generation counter. Saturates instead of wrapping so
/// a wrapped counter can never re-issue an old generation; proved in
/// `kani_proofs`.
fn bump_generation(generation: u64) -> u64 {
    generation.saturating_add(1)
}

/// Whether work stamped with `generation` may still publish: only the most
/// recently issued generation, and only while the scheduler is not stopping.
fn generation_is_current(stopping: bool, newest: u64, generation: u64) -> bool {
    !stopping && newest == generation
}

#[derive(Default)]
struct SchedulerState {
    next_generation: u64,
    active: Option<RefreshRequest>,
    pending_latest: Option<RefreshRequest>,
    last_completed: Option<(RefreshInputIdentity, RefreshScope)>,
    stopping: bool,
    telemetry: RefreshTelemetrySnapshot,
    latest_save_requested_at: Option<Instant>,
    /// Session cache for the refresh episode's Git input authority (#2000,
    /// RIPR-SPEC-0142): the last resolved record plus the workspace revision
    /// it was resolved for. Reused only while root, requested base, and
    /// revision all match and the request is not an explicit refresh.
    /// Cleared on input invalidation, stop, and when the scheduler returns
    /// to idle, so any post-episode request resolves against the live
    /// repository.
    episode_git_inputs: Option<(u64, super::git_inputs::ResolvedGitInputs)>,
}

pub(super) struct RefreshScheduler {
    state: Mutex<SchedulerState>,
    execution_gate: Arc<Mutex<()>>,
    analysis_thread: Arc<super::analysis_thread::AnalysisThread>,
}

impl Default for RefreshScheduler {
    fn default() -> Self {
        Self {
            state: Mutex::new(SchedulerState::default()),
            execution_gate: Arc::new(Mutex::new(())),
            analysis_thread: Arc::default(),
        }
    }
}

impl RefreshScheduler {
    pub(super) fn request(
        &self,
        root: PathBuf,
        config: LspAnalysisConfig,
        workspace_revision: u64,
        authority_epoch: u64,
        scope: RefreshScope,
        reason: RefreshReason,
    ) -> RefreshDecision {
        let Ok(mut state) = self.state.lock() else {
            return RefreshDecision::Stopped;
        };
        if state.stopping {
            return RefreshDecision::Stopped;
        }

        match reason {
            RefreshReason::DidOpen => state.telemetry.did_open_requests += 1,
            RefreshReason::DidSave => {
                state.telemetry.did_save_requests += 1;
                state.latest_save_requested_at = Some(Instant::now());
            }
            RefreshReason::DidClose => state.telemetry.did_close_requests += 1,
            RefreshReason::ConfigReload => state.telemetry.config_reload_requests += 1,
            RefreshReason::ExplicitRefresh => state.telemetry.explicit_refresh_requests += 1,
            RefreshReason::WatchedInput => state.telemetry.watched_input_requests += 1,
        }

        // Resolve the load-bearing Git inputs once for this request (#2000,
        // RIPR-SPEC-0142). The input identity, the dedup decision, the
        // committed snapshot, and the status projection all consume this one
        // record; no consumer re-resolves. A request that lands inside an
        // in-flight refresh episode with identical observable inputs (root,
        // requested base, saved revision) reuses the episode record instead
        // of spawning a redundant probe — this is the per-save `rev-parse`
        // saving from #1919. Ref movement inside an in-flight episode is
        // observed by the first post-episode request, which always resolves
        // against the live repository (the episode cache clears at idle), and
        // an explicit or watched-input refresh always resolves fresh.
        let episode_in_flight = state.active.is_some() || state.pending_latest.is_some();
        let git_inputs = match reason {
            _ if reason.resolves_fresh() => None,
            _ if episode_in_flight => state
                .episode_git_inputs
                .as_ref()
                .filter(|(revision, record)| {
                    *revision == workspace_revision
                        && record.governs(&root, config.base_ref.as_deref())
                })
                .map(|(_, record)| record.clone()),
            _ => None,
        }
        .unwrap_or_else(|| {
            let record = super::git_inputs::ResolvedGitInputs::resolve(
                &root,
                config.base_ref.as_deref(),
                Some(config.git_timeout),
            );
            state.telemetry.git_input_resolutions += 1;
            state.episode_git_inputs = Some((workspace_revision, record.clone()));
            record
        });
        let identity = RefreshInputIdentity {
            root: root.clone(),
            config: config.clone(),
            workspace_revision,
            input_identity: LspAnalysisInputIdentity::from_refresh_inputs_with_git(
                root.clone(),
                workspace_revision,
                &config,
                &git_inputs,
            ),
        };

        if !reason.resolves_fresh() {
            if let Some(active) = state.active.as_ref()
                && active.identity() == identity
                && active.scope.covers(scope)
            {
                return RefreshDecision::Deduplicated;
            }
            if let Some(pending) = state.pending_latest.as_ref()
                && pending.identity() == identity
                && pending.scope.covers(scope)
            {
                return RefreshDecision::Deduplicated;
            }
            if state.active.is_none()
                && state
                    .last_completed
                    .as_ref()
                    .is_some_and(|(completed, completed_scope)| {
                        *completed == identity && completed_scope.covers(scope)
                    })
            {
                return RefreshDecision::Deduplicated;
            }
            // A same-revision Interactive refresh after a published Full is
            // covered even when the identities disagree on pull-layer
            // session cosmetics (base_ref spelling moves between the init
            // and pulled layers without changing the resolved base): the
            // full already analyzed this saved-workspace state, and running
            // the deferred re-run would only supersede the full-seam
            // snapshot with deferred evidence (#7408 matrix — the save's
            // debounced refresh withdrawing the explicit refresh's seam
            // diagnostics). A NEWER revision is a real input change and
            // still schedules.
            if state.active.is_none()
                && scope == RefreshScope::Interactive
                && state
                    .last_completed
                    .as_ref()
                    .is_some_and(|(completed, completed_scope)| {
                        *completed_scope == RefreshScope::Full
                            && completed.workspace_revision == workspace_revision
                    })
            {
                return RefreshDecision::Deduplicated;
            }
        }

        state.next_generation = bump_generation(state.next_generation);
        let request = RefreshRequest {
            generation: state.next_generation,
            authority_epoch,
            input_identity: identity.input_identity.clone(),
            git_inputs,
            root,
            config,
            workspace_revision,
            scope,
            reason,
            cancellation: AnalysisCancellationToken::new(),
        };
        if state.active.is_none() {
            state.active = Some(request.clone());
            state.telemetry.analyses_started += 1;
            RefreshDecision::Start(Box::new(request))
        } else {
            if let Some(active) = state.active.as_ref()
                && !(active.scope == RefreshScope::Full && scope == RefreshScope::Interactive)
            {
                active.cancellation.cancel(AnalysisAbortKind::Superseded);
            }
            let superseded_pending = state
                .pending_latest
                .as_ref()
                .map(|pending| pending.generation);
            if let Some(pending) = state.pending_latest.as_ref() {
                pending.cancellation.cancel(AnalysisAbortKind::Superseded);
            }
            let generation = request.generation;
            state.telemetry.requests_coalesced += 1;
            state.pending_latest = Some(request);
            state.telemetry.pending_queue_high_water =
                state.telemetry.pending_queue_high_water.max(1);
            RefreshDecision::Queued {
                generation,
                superseded_pending,
            }
        }
    }

    pub(super) fn finish(
        &self,
        request: &RefreshRequest,
        completed_authoritatively: bool,
    ) -> Option<RefreshRequest> {
        let Ok(mut state) = self.state.lock() else {
            return None;
        };
        let request_is_active = state
            .active
            .as_ref()
            .is_some_and(|active| active.generation == request.generation);
        if !request_is_active {
            return None;
        }
        if state.stopping {
            request.cancellation.cancel(AnalysisAbortKind::Cancelled);
            state.active = None;
            state.pending_latest = None;
            return None;
        }
        if let Some(next) = state.pending_latest.take() {
            state.active = Some(next.clone());
            state.telemetry.analyses_started += 1;
            return Some(next);
        }
        if completed_authoritatively {
            state.last_completed = Some((request.identity(), request.scope));
        }
        state.active = None;
        // Episode boundary (#2000): the scheduler is idle, so the next
        // request must resolve Git inputs against the live repository rather
        // than reuse this episode's record.
        state.episode_git_inputs = None;
        None
    }

    pub(super) fn cancel(&self, request: &RefreshRequest) -> bool {
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        let request_is_active = state
            .active
            .as_ref()
            .is_some_and(|active| active.generation == request.generation);
        if !request_is_active {
            return false;
        }
        request.cancellation.cancel(AnalysisAbortKind::Cancelled);
        if let Some(pending) = state.pending_latest.as_ref() {
            pending.cancellation.cancel(AnalysisAbortKind::Cancelled);
        }
        state.active = None;
        state.pending_latest = None;
        state.episode_git_inputs = None;
        true
    }

    pub(super) fn stop(&self) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        state.stopping = true;
        state.next_generation = bump_generation(state.next_generation);
        if let Some(active) = state.active.as_ref() {
            active.cancellation.cancel(AnalysisAbortKind::Cancelled);
        }
        if let Some(pending) = state.pending_latest.as_ref() {
            pending.cancellation.cancel(AnalysisAbortKind::Cancelled);
        }
        state.pending_latest = None;
        state.episode_git_inputs = None;
    }

    /// Invalidate all work and completed-input identity without stopping the
    /// scheduler. Root/configuration changes use this boundary so an obsolete
    /// blocking analysis can observe cancellation and no queued request for
    /// the prior input can start or publish.
    pub(super) fn invalidate_input(&self) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        state.next_generation = bump_generation(state.next_generation);
        if let Some(active) = state.active.as_ref() {
            active.cancellation.cancel(AnalysisAbortKind::Superseded);
        }
        if let Some(pending) = state.pending_latest.as_ref() {
            pending.cancellation.cancel(AnalysisAbortKind::Superseded);
        }
        state.active = None;
        state.pending_latest = None;
        state.last_completed = None;
        // Input invalidation also drops the episode Git input authority
        // (#2000): the next request resolves against the live repository.
        state.episode_git_inputs = None;
    }

    pub(super) fn is_current_generation(&self, generation: u64) -> bool {
        let Ok(state) = self.state.lock() else {
            return false;
        };
        generation_is_current(state.stopping, state.next_generation, generation)
    }

    /// Test-only observation for the #8733 acceptance contract: production
    /// code no longer parks on the scheduler going idle, so the only
    /// remaining readers are tests asserting the return-early behavior.
    #[cfg(test)]
    pub(super) fn is_idle(&self) -> bool {
        let Ok(state) = self.state.lock() else {
            return true;
        };
        state.active.is_none() && state.pending_latest.is_none()
    }

    /// Whether a refresh is running or queued. A non-Rust document opened
    /// clean while one is in flight must not adopt the committed snapshot's
    /// basis: the in-flight refresh may read bytes the committed snapshot did
    /// not (#18070). An unreadable lock reads as busy, the conservative
    /// answer.
    pub(super) fn has_active_or_pending(&self) -> bool {
        let Ok(state) = self.state.lock() else {
            return true;
        };
        state.active.is_some() || state.pending_latest.is_some()
    }

    /// Whether the session already holds refresh state: an active, pending,
    /// or completed analysis. A didOpen whose buffer matches the persisted
    /// saved bytes adds no saved-workspace input, so when this is true its
    /// interactive refresh may skip instead of superseding the snapshot the
    /// evidence readers cite. A fresh session answers `false` — the first
    /// opened document must still establish the session's analysis (#7408
    /// matrix: full seam evidence must survive opening an unchanged file).
    /// An unreadable lock reads as `true` so the conservative route is the
    /// interactive refresh, never a silently skipped first analysis.
    pub(super) fn has_analysis_state(&self) -> bool {
        let Ok(state) = self.state.lock() else {
            return true;
        };
        state.active.is_some() || state.pending_latest.is_some() || state.last_completed.is_some()
    }

    /// Whether `stop()` shut the scheduler down. A stopped refresh must not
    /// roll back (republish previous diagnostics): shutdown owns the terminal
    /// empty publish and a rollback after it would resurrect stale client
    /// state (#5202). An unreadable lock reads as stopping so the failed-lock
    /// path stays silent instead of inventing a republish.
    pub(super) fn is_stopping(&self) -> bool {
        let Ok(state) = self.state.lock() else {
            return true;
        };
        state.stopping
    }

    pub(super) fn execution_gate(&self) -> Arc<Mutex<()>> {
        Arc::clone(&self.execution_gate)
    }

    pub(super) fn analysis_thread(&self) -> Arc<super::analysis_thread::AnalysisThread> {
        Arc::clone(&self.analysis_thread)
    }

    pub(super) fn pending_request(&self, generation: u64) -> Option<RefreshRequest> {
        let state = self.state.lock().ok()?;
        state
            .pending_latest
            .as_ref()
            .filter(|request| request.generation == generation)
            .cloned()
    }

    pub(super) fn record_attempt_outcome(
        &self,
        outcome: RefreshAttemptOutcome,
        duration: std::time::Duration,
    ) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        match outcome {
            RefreshAttemptOutcome::Published => {
                state.telemetry.snapshots_published += 1;
                if state.latest_save_requested_at.is_some() {
                    state.telemetry.latest_save_to_snapshot_ms = state
                        .latest_save_requested_at
                        .take()
                        .map(|started| started.elapsed().as_millis());
                }
            }
            RefreshAttemptOutcome::Cancelled => {
                state.telemetry.active_attempts_cooperatively_cancelled += 1;
            }
            RefreshAttemptOutcome::DeadlineExceeded => {
                // A deadline-expired attempt (#1972) is a cooperative,
                // fail-closed drop; count it with cooperative cancels — the
                // distinct name is carried by the outcome string in the
                // attempt log, not by a new telemetry field.
                state.telemetry.active_attempts_cooperatively_cancelled += 1;
            }
            RefreshAttemptOutcome::Superseded => {
                state.telemetry.completed_but_superseded += 1;
                state.telemetry.last_superseded_attempt_ms = Some(duration.as_millis());
            }
            RefreshAttemptOutcome::Failed => state.telemetry.failed_attempts += 1,
            RefreshAttemptOutcome::NotStarted => {}
        }
    }

    pub(super) fn telemetry(&self) -> RefreshTelemetrySnapshot {
        match self.state.lock() {
            Ok(state) => state.telemetry,
            Err(_) => RefreshTelemetrySnapshot::default(),
        }
    }

    #[cfg(test)]
    pub(super) fn next_generation_for_test(&self) -> Option<u64> {
        let Ok(mut state) = self.state.lock() else {
            return None;
        };
        state.next_generation = bump_generation(state.next_generation);
        Some(state.next_generation)
    }
}

#[cfg(kani)]
mod kani_proofs;

#[cfg(test)]
mod tests;
