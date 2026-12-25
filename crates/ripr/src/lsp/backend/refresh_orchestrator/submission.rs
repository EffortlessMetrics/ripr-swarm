//! Admit a refresh with the configuration, root and revision current after debounce.

#[cfg(test)]
use super::super::LspAnalysisConfig;
use super::super::{
    Backend, RefreshReason, RefreshScope, WorkspaceRootAuthority, WorkspaceRootState,
};
use super::RefreshOrchestrator;
#[cfg(test)]
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// Debounce window for interactive refresh triggers (did_open, did_save,
/// did_close). Rapid saves within this window collapse into a single
/// analysis run instead of canceling and re-queuing on every keystroke.
/// Explicit refresh and config reload bypass the debounce (#1908).
pub(in crate::lsp::backend) const INTERACTIVE_REFRESH_DEBOUNCE: Duration =
    Duration::from_millis(200);

impl RefreshOrchestrator {
    /// Sample the request after interactive debounce, then drive the scheduler decision.
    /// Interactive scope defers the seam inventory; explicit refresh requests full scope.
    pub(in crate::lsp::backend) async fn submit(
        backend: &Backend,
        scope: RefreshScope,
        reason: RefreshReason,
    ) {
        let owner = &backend.refresh;
        // #8732: a push client that has never received diagnostics cannot
        // distinguish "not analyzed yet" or "analysis is paused" from a
        // clean run, so publish the typed pending marker for tracked
        // documents before any blocked/no-snapshot early return. Once a
        // snapshot commits (and no failure is latched) real payloads own
        // the client state and this is a no-op decision-wise.
        if backend.configuration_failure().is_some() || backend.latest_pull_snapshot().is_none() {
            // #14447: when nothing blocks this refresh, analysis is about to
            // start, so the marker must not tell the user to start it.
            let authority = backend.workspace_root_authority();
            let analysis_starting = backend.configuration_failure().is_none()
                && authority.effective_root.is_some()
                && authority.allows_analysis();
            backend
                .publish_analysis_pending_push_markers(analysis_starting)
                .await;
        }
        if backend.configuration_failure().is_some() {
            return;
        }
        let authority = backend.workspace_root_authority();
        let Some(mut root) = authority.effective_root.clone() else {
            return;
        };
        if !authority.allows_analysis() {
            if matches!(
                (&authority.state, scope),
                (WorkspaceRootState::RootChanged, RefreshScope::Full)
            ) {
                backend
                    .apply_workspace_root_authority(WorkspaceRootAuthority::selected(root.clone()))
                    .await;
            } else {
                return;
            }
        }
        // Debounce interactive triggers (did_open/did_save/did_close) so
        // rapid saves collapse into one analysis run. Explicit refresh,
        // config reload, and watched-input bypass the debounce (#1908).
        //
        // #8528: park at most one notification handler in this sleep.
        // tower-lsp-server runs four handlers at a time; sleeping in each
        // didOpen filled every slot, stopped stdin reads, and published one
        // status burst per open. A trigger that finds a window already open
        // has already advanced `workspace_revision` and returns immediately.
        // The owner drops the claim after waking, then reads the latest
        // revision so a folded trigger is not sampled into a request that
        // already chose its revision. The scheduler still deduplicates
        // matching active/pending work once a request is issued.
        //
        let is_interactive = matches!(
            reason,
            RefreshReason::DidOpen | RefreshReason::DidSave | RefreshReason::DidClose
        );
        if is_interactive {
            {
                let Some(_claim) = owner.claim_debounce() else {
                    return;
                };
                tokio::time::sleep(INTERACTIVE_REFRESH_DEBOUNCE).await;
                // Re-check preconditions after the debounce window — config or
                // authority may have changed during the wait.
                if backend.configuration_failure().is_some() {
                    return;
                }
                let post_authority = backend.workspace_root_authority();
                if !post_authority.allows_analysis() {
                    return;
                }
                // #17025: the root sampled before the sleep can be stale. An
                // A -> unavailable -> B change inside the window lands on a
                // selected, analysable B, so the check above passes; the
                // request must then name B, the root its late-sampled
                // authority epoch belongs to, not A. A request pairing A with
                // B's epoch never analyses (the execution guard drops it), but
                // it is the newer submission and can displace B's own refresh.
                let Some(post_root) = post_authority.effective_root else {
                    return;
                };
                root = post_root;
            }
        }
        // Read the session configuration only now, after every await above
        // (the pending-marker publication, the root-authority transition and
        // the interactive debounce). A `workspace/configuration` answer that
        // commits during the debounce schedules its own `config_reload`
        // refresh; a config sampled before the sleep would then reach the
        // scheduler as a newer request carrying the superseded settings and
        // replace that refresh, publishing e.g. the `actionable` profile while
        // status reports the pulled `full` one (#16982). No await separates
        // this read from `refresh_scheduler.request`, so the submitted request
        // carries the configuration current at submission.
        let Some(config) = backend.analysis_config() else {
            return;
        };
        let workspace_revision = owner.workspace_revision();
        #[cfg(test)]
        owner
            .last_requested_workspace_revision
            .store(workspace_revision, Ordering::Release);
        #[cfg(test)]
        if let Ok(mut last) = owner.last_requested_config.lock() {
            *last = Some(config.clone());
        }
        let authority_epoch = backend.workspace_root_epoch.load(Ordering::SeqCst);
        #[cfg(test)]
        if let Ok(mut last) = owner.last_requested_root.lock() {
            *last = Some((root.clone(), authority_epoch));
        }
        let decision = owner.scheduler.request(
            root,
            config,
            workspace_revision,
            authority_epoch,
            scope,
            reason,
        );
        owner.drive(backend, decision).await;
    }

    pub(in crate::lsp::backend) fn workspace_revision(&self) -> u64 {
        self.workspace_revision
            .lock()
            .map(|revision| *revision)
            .unwrap_or(0)
    }

    pub(in crate::lsp::backend) fn advance_workspace_revision(&self) {
        if let Ok(mut revision) = self.workspace_revision.lock() {
            *revision = revision.saturating_add(1);
        }
    }

    /// Record a save digest and advance the workspace revision as one step,
    /// stamping the digest with the exact revision this advance produces. The
    /// record lands before any refresh for the revision can be scheduled, so a
    /// fast failure cannot precede it, and a concurrent advance cannot make
    /// the stamp an under-estimate.
    pub(in crate::lsp::backend) fn record_saved_content_digest_and_advance(
        backend: &Backend,
        uri: &tower_lsp_server::ls_types::Uri,
        digest: String,
    ) {
        let Ok(mut revision) = backend.refresh.workspace_revision.lock() else {
            return;
        };
        let next = revision.saturating_add(1);
        backend
            .quarantine
            .record_saved_content_digest(uri, digest, next);
        *revision = next;
    }

    pub(in crate::lsp::backend) fn record_published_revision(&self, revision: u64) {
        self.last_published_workspace_revision
            .fetch_max(revision, Ordering::AcqRel);
    }

    pub(in crate::lsp::backend) fn last_published_revision(&self) -> u64 {
        self.last_published_workspace_revision
            .load(Ordering::Acquire)
    }
}

#[cfg(test)]
impl Backend {
    pub(in crate::lsp) fn last_requested_config_for_test(&self) -> Option<LspAnalysisConfig> {
        self.refresh
            .last_requested_config
            .lock()
            .ok()
            .and_then(|last| last.clone())
    }

    pub(in crate::lsp) fn last_requested_root_for_test(&self) -> Option<(PathBuf, u64)> {
        self.refresh
            .last_requested_root
            .lock()
            .ok()
            .and_then(|last| last.clone())
    }

    pub(in crate::lsp) fn last_requested_workspace_revision_for_test(&self) -> u64 {
        self.refresh
            .last_requested_workspace_revision
            .load(Ordering::Acquire)
    }
}
