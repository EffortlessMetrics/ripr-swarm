//! Apply a proposed root authority once, with the folder epoch that produced it.
//! Keep the guard around invalidation and publication, then release it before
//! contacting the client for watch changes, lens refresh or configuration.

use super::{
    AnalysisProgressEnd, Backend, ConfigPullState, ConfigurationMode, LensViewIdentity,
    WorkspaceRootAuthority, WorkspaceRootState,
};
use std::sync::atomic::Ordering;

pub(super) struct WorkspaceRootTransition {
    authority: WorkspaceRootAuthority,
    expected_folder_set_epoch: Option<u64>,
}

impl WorkspaceRootTransition {
    pub(super) fn new(authority: WorkspaceRootAuthority) -> Self {
        Self {
            authority,
            expected_folder_set_epoch: None,
        }
    }

    /// Bind a folder-derived authority to its source epoch (RIPR-SPEC-0139).
    /// If another event advances the set first, its handler owns the transition.
    pub(super) fn for_folder_set(authority: WorkspaceRootAuthority, epoch: u64) -> Self {
        Self {
            authority,
            expected_folder_set_epoch: Some(epoch),
        }
    }

    pub(super) async fn apply(self, backend: &Backend) {
        let (schedule_deferred_pull, lens_view_cleared) = self.apply_locked(backend).await;
        // After the transition guard is released, like the requests below:
        // the client round trip must not hold the guard. It reads the
        // effective root afresh, so a newer transition is never undone.
        backend.sync_diagnostics_input_watch().await;
        if lens_view_cleared {
            // Sent after the transition guard is released, same discipline as
            // the deferred configuration pull: a cleared analysis state means
            // every lens is stale (#2032, RIPR-SPEC-0138).
            backend.send_code_lens_refresh().await;
        }
        if schedule_deferred_pull {
            // Scheduled after the transition guard is released: a deferred
            // configuration pull (#2031) becomes runnable once a single
            // workspace root is selected, and its apply path can reach the
            // refresh path, which re-locks `workspace_root_transition`
            // (`run_refresh_request`). Scheduling inline while holding the
            // guard would deadlock.
            // Indirection via Box::pin: root transitions are reachable from
            // the refresh path that a pull can schedule, so the direct call
            // would be a recursive async fn.
            Box::pin(backend.schedule_configuration_pull()).await;
        }
    }

    async fn apply_locked(self, backend: &Backend) -> (bool, bool) {
        let Self {
            authority,
            expected_folder_set_epoch,
        } = self;
        let _transition = backend.workspace_root_transition.lock().await;
        // Folder-set epoch binding (#2036): an authority derived from the
        // stored workspace-folder set is applied only when the set has not
        // advanced since derivation. The set lock is always the inner lock
        // (transition guard first), matching the handler's ordering.
        if let Some(expected) = expected_folder_set_epoch {
            let current = backend
                .workspace_folders
                .lock()
                .ok()
                .map(|set| set.folder_set_epoch());
            if current != Some(expected) {
                return (false, false);
            }
        }
        let previous = backend.workspace_root_authority();
        let changed = previous.state != authority.state
            || previous.effective_root != authority.effective_root
            || previous.candidate_roots != authority.candidate_roots
            || previous.detail != authority.detail;
        if !changed {
            // A byte-identical authority is no transition (#2036): no epoch
            // bump, no invalidation, no status publish. An equivalent
            // workspace-folder set (any order) therefore produces no epoch
            // bump and no transition.
            return (false, false);
        }
        let authority_epoch = backend.workspace_root_epoch.fetch_add(1, Ordering::SeqCst) + 1;
        // Any change away from a selected root affects root-scoped pulled
        // settings: bump the pull epoch so an in-flight response scoped to
        // the old root is dropped. A re-pull is scheduled below whenever the
        // transition lands on an analysis-capable root — including
        // A -> unavailable -> B, where the intermediate transition has no
        // root but the retained layer is still A-scoped; the epoch bump at
        // the A -> unavailable step already dropped A's in-flight responses
        // (#2211 review). Initial selection (None -> Some) does not bump:
        // nothing was ever scoped to a prior root.
        let root_changed = previous.effective_root != authority.effective_root;
        if previous.effective_root.is_some()
            && root_changed
            && backend.configuration_mode() == ConfigurationMode::Pull
        {
            backend.config_pull.bump_epoch();
        }
        if changed {
            backend.refresh.scheduler.invalidate_input();
            backend
                .progress
                .end_queued(AnalysisProgressEnd::Superseded)
                .await;
            let uris = backend.clear_all_diagnostic_uris();
            if !backend.pull_diagnostics_enabled() {
                for uri in uris {
                    backend
                        .publish_diagnostics(uri, Vec::new(), Backend::clear_version())
                        .await;
                }
            }
            backend.reset_health_for_input_change();
        }

        if backend.workspace_root_epoch.load(Ordering::SeqCst) != authority_epoch {
            return (false, false);
        }

        let final_authority = if changed
            && matches!(authority.state, WorkspaceRootState::SelectedSingleRoot)
            && previous.effective_root != authority.effective_root
            && previous.effective_root.is_some()
        {
            WorkspaceRootAuthority::changed(
                previous.effective_root.clone(),
                authority.effective_root.clone(),
            )
        } else {
            authority
        };

        if let Some(root) = final_authority.effective_root.clone() {
            backend.set_root(root);
        }
        backend.set_workspace_root_authority(final_authority);
        backend.publish_analysis_status().await;
        // A deferred configuration pull (#2031) becomes runnable once a
        // single workspace root is selected, and a root change after the
        // pull lifecycle has started needs one re-pull scoped to the new
        // root. Staleness is decided by comparing the retained layer's scope
        // root against the final effective root — NOT by transition deltas —
        // so a direct A -> B switch (rewritten to a non-analyzable
        // `RootChanged` state and re-selected later with no further root
        // change) is still caught when B is re-selected. Applied/Failed or
        // an in-flight pull makes the lifecycle restartable; a
        // pre-`initialized` Pending state must NOT schedule here — the
        // client rejects server->client requests before `initialized`
        // (-32002), and `initialized` owns the first pull. The wrapper
        // schedules after the transition guard is released.
        let pull_scope_stale = {
            let restartable = {
                let in_flight = backend.config_pull.in_flight();
                in_flight
                    || matches!(
                        backend.config_pull_state(),
                        ConfigPullState::Applied | ConfigPullState::Failed(_)
                    )
            };
            restartable
                && backend.config_pull.scope_root()
                    != backend.workspace_root_authority().effective_root
        };
        let schedule_deferred_pull = backend.configuration_mode() == ConfigurationMode::Pull
            && (matches!(backend.config_pull_state(), ConfigPullState::Deferred)
                || pull_scope_stale)
            && backend.workspace_root_authority().allows_analysis();
        // Clearing analysis state (#2032): the visible lens view just became
        // empty. Record the cleared identity (coalesced — no-op when already
        // cleared or unsupported); the wrapper sends the refresh after the
        // guard is released.
        let lens_view_cleared =
            changed && backend.note_lens_view_for_refresh(LensViewIdentity::cleared());
        (schedule_deferred_pull, lens_view_cleared)
    }
}
