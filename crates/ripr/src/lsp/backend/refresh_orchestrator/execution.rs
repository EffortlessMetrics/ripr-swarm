//! Execute one admitted refresh against its session and publish only current work.

use super::super::{
    AnalysisAbortKind, AnalysisFailureKind, Backend, DiagnosticDeliveryOutcome, MessageType,
    RefreshAttemptOutcome, RefreshLogSummary, RefreshRequest, WorkspaceAnalysisFailure,
    analysis_error_was_cancellation, cancellation_outcome, compute_delivery_selection,
    delivered_diagnostics_for_uri, delivery_omission_diagnostic, empty_scope_marker_payload,
    file_uris_match, lens_view_identity, paused_document_diagnostics,
    push_budget_omission_disclosure, push_budget_unavailable_log_message,
    push_budget_zero_selection_log_message, quarantine_for_pending_from_state,
    quarantine_from_state, quarantine_restored_log_message, quarantine_withdrawal_log_message,
    snapshot_id_for_generation, workspace_diagnostics_are_root_contained,
    workspace_status_run_status,
};
use super::{RefreshExecution, RefreshTransaction};
use crate::lsp::progress_stages::{STAGE_DRAIN_BUDGET, StageReportBridge, drain_stage_reports};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;
use tower_lsp_server::ls_types::Uri;

/// Aborts a spawned deadline timer on drop (#1972): the explicit `drop` after
/// the blocking await is the normal path, but if the refresh-worker future is
/// itself dropped mid-await (shutdown, supersede-adjacent paths), the timer
/// task must not outlive the attempt and fire into a dead token later.
struct AbortTimerOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for AbortTimerOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl RefreshExecution<'_> {
    pub(super) async fn run_refresh_request(
        &self,
        request: &RefreshRequest,
    ) -> RefreshAttemptOutcome {
        let backend = self.backend;
        let generation = request.generation;
        backend.mark_attempt_running(request);
        backend.publish_analysis_status().await;
        backend.log_refresh_queued(generation).await;
        if !self.refresh_request_is_current(request) {
            return RefreshAttemptOutcome::NotStarted;
        }
        // An ordinary analysis attempt can recover an inconclusive startup probe.
        // Synchronize before analysis so a subsequent checkout is observable.
        backend.sync_diagnostics_input_watch().await;
        let enabled_languages = request.config.repo_config().languages().enabled().to_vec();
        let started = Instant::now();
        backend.log_refresh_started(request).await;
        let root = request.root.clone();
        let config = request.config.clone();
        // Snapshot only admitted open paths before the blocking analysis.
        // The Rust adapter still discovers and reads the saved bytes itself;
        // a later document change cannot add paths to this invocation.
        let open_rust_index_paths = backend.open_rust_index_paths_for_root(&root);
        let defer_seam_inventory = request.scope.defer_seam_inventory();
        let cancellation = request.cancellation.clone();
        let execution_gate = backend.refresh.scheduler.execution_gate();
        let analysis_root = root.clone();
        // Physical deadline (#1972): arm a timer for this attempt. On expiry
        // the attempt's token is cancelled with the named `DeadlineExceeded`
        // kind; the blocking closure exits cooperatively at its checkpoints
        // and the refresh is dropped fail-closed. First-cancel-wins means a
        // deadline cancel loses to an earlier supersede/client cancel. The
        // timer is aborted as soon as the blocking await returns, either way.
        let deadline = request.config.refresh_deadline;
        let deadline_token = request.cancellation.clone();
        let deadline_timer = AbortTimerOnDrop(tokio::spawn(async move {
            tokio::time::sleep(deadline).await;
            deadline_token.cancel(AnalysisAbortKind::DeadlineExceeded);
        }));
        // #4811: bridge the producer-owned stage boundaries onto this
        // attempt's work-done token while the blocking analysis runs. The
        // sink side only queues events; a drain task on the async runtime
        // forwards them as bounded `$/progress` reports. Best-effort: the
        // bridge can never change the analysis result, and the drain budget
        // bounds how long a stalled client may delay result handling.
        let stage_bridge = Arc::new(StageReportBridge::new());
        let stage_drain = {
            let bridge = Arc::clone(&stage_bridge);
            let tracker = Arc::clone(&backend.progress);
            tokio::spawn(async move { drain_stage_reports(&bridge, &tracker, generation).await })
        };
        let bridge_for_blocking = Arc::clone(&stage_bridge);
        // One long-lived thread runs every refresh so its allocations stay
        // in one malloc arena (see `analysis_thread`).
        let analysis_thread = backend.refresh.scheduler.analysis_thread();
        let diagnostics_result = analysis_thread
            .run(move || {
                let _execution = match execution_gate.lock() {
                    Ok(guard) => guard,
                    Err(poisoned) => poisoned.into_inner(),
                };
                cancellation
                    .checkpoint()
                    .map_err(|error| error.to_string())?;
                crate::lsp::diagnostics::workspace_diagnostics_with_config_and_cancellation(
                    &analysis_root,
                    &config,
                    defer_seam_inventory,
                    &cancellation,
                    &open_rust_index_paths,
                    Some(bridge_for_blocking.as_ref() as &dyn crate::app::AnalysisProgressSink),
                )
            })
            .await;
        drop(deadline_timer);
        // The producer has returned: finish the bridge and let the drain
        // task forward everything queued. The drain is bounded: a stalled
        // client may delay, never block, diagnostics handling or the next
        // refresh. Stage reports always precede the outcome-derived end
        // emitted by the refresh loop after this request resolves.
        stage_bridge.finish();
        let _ = stage_drain.await;
        // Defensive final forward under the same budget (the tracker
        // suppresses consecutive duplicates, so a double forward is a
        // no-op). Only runs when the drain task could not cover the queue.
        let progress = &backend.progress;
        let _ = tokio::time::timeout(STAGE_DRAIN_BUDGET, async {
            while let Some(event) = stage_bridge.pop() {
                progress.report_stage(generation, event.stage).await;
            }
        })
        .await;
        let diagnostics =
            match diagnostics_result {
                Ok(Ok(mut diagnostics)) => {
                    diagnostics.snapshot.input_identity = Some(request.input_identity.clone());
                    diagnostics.snapshot.refresh.snapshot_id =
                        Some(snapshot_id_for_generation(generation));
                    diagnostics
                        .snapshot
                        .refresh
                        .record_duration(started.elapsed());
                    diagnostics
                }
                Ok(Err(err)) => {
                    let cancelled = analysis_error_was_cancellation(&request.cancellation);
                    if self.refresh_request_is_current(request) && !cancelled {
                        backend
                            .report_refresh_failure_after(request, err, started.elapsed())
                            .await;
                        return RefreshAttemptOutcome::Failed;
                    }
                    if !cancelled {
                        backend.client
                        .log_message(
                            MessageType::WARNING,
                            format!(
                                "ripr analysis error on superseded generation {generation}: {err}"
                            ),
                        )
                        .await;
                    }
                    return cancellation_outcome(request);
                }
                Err(err) => {
                    if self.refresh_request_is_current(request) {
                        backend
                            .report_refresh_failure_after(
                                request,
                                WorkspaceAnalysisFailure::new(
                                    AnalysisFailureKind::TaskFailure,
                                    format!("analysis task failed: {err}"),
                                ),
                                started.elapsed(),
                            )
                            .await;
                        return RefreshAttemptOutcome::Failed;
                    }
                    backend.client
                    .log_message(
                        MessageType::WARNING,
                        format!(
                            "ripr analysis task failed on superseded generation {generation}: {err}"
                        ),
                    )
                    .await;
                    return cancellation_outcome(request);
                }
            };
        if !self.refresh_request_is_current(request) {
            return cancellation_outcome(request);
        }
        let mut diagnostics = diagnostics;
        diagnostics.snapshot.open_untracked_paths = backend
            .open_untracked_paths(&root, &request.config, None)
            .await
            .unwrap_or_default();
        if !workspace_diagnostics_are_root_contained(&root, &diagnostics) {
            backend
                .report_refresh_failure_after(
                    request,
                    WorkspaceAnalysisFailure::new(
                        AnalysisFailureKind::RootProjection,
                        "diagnostic projection escaped the selected workspace root",
                    ),
                    started.elapsed(),
                )
                .await;
            return RefreshAttemptOutcome::Failed;
        }
        #[cfg(test)]
        backend
            .wait_consumed_source_barrier(generation, &diagnostics.snapshot)
            .await;
        let summary = RefreshLogSummary::from_snapshot(
            generation,
            &diagnostics.snapshot,
            backend
                .analysis_config()
                .as_ref()
                .and_then(|config| config.base_ref.as_deref()),
        )
        .with_enabled_languages(&enabled_languages);
        let Some(transaction) = self.prepare_refresh_transaction(diagnostics) else {
            backend
                .report_refresh_failure_after(
                    request,
                    WorkspaceAnalysisFailure::new(
                        AnalysisFailureKind::AnalysisError,
                        "diagnostic snapshot was inconsistent with publish batches",
                    ),
                    started.elapsed(),
                )
                .await;
            return RefreshAttemptOutcome::Failed;
        };
        let RefreshTransaction {
            plan,
            snapshot,
            previous_diagnostics,
            pending_analyzed,
            pending_entered,
        } = transaction;
        // Bounded report at a real phase boundary: analysis produced a
        // consistent snapshot and diagnostic publication is next.
        backend.progress.report_publishing(request.generation).await;
        let push_delivery = !backend.pull_diagnostics_enabled();
        let published_uri_count = if push_delivery {
            plan.publish_batches.len()
        } else {
            0
        };
        let cleared_uri_count = if push_delivery {
            plan.clear_uris.len()
        } else {
            0
        };
        let unchanged_uri_count = plan.unchanged_uri_count;
        let published_payload_bytes = if push_delivery {
            plan.published_payload_bytes
        } else {
            0
        };
        let suppressed_payload_bytes = if push_delivery {
            plan.suppressed_payload_bytes
        } else {
            plan.published_payload_bytes
                .saturating_add(plan.suppressed_payload_bytes)
        };
        // Serialize the final authority check with root transitions and the
        // diagnostic publication/commit sequence.  An epoch check alone can
        // still race between the check and the first publish; holding this
        // guard makes a transition either complete before this block or wait
        // until the current snapshot has committed.
        let _root_transition = backend.workspace_root_transition.lock().await;
        if !self.refresh_request_is_current(request) {
            self.rollback_refresh_transaction_if_authority_is_current(
                request,
                &previous_diagnostics,
                &plan,
            )
            .await;
            return cancellation_outcome(request);
        }
        #[cfg(test)]
        backend
            .wait_refresh_publication_barrier(request.generation)
            .await;
        if !backend.pull_diagnostics_enabled() {
            // Read the stored delivery selection computed at refresh-transaction
            // prepare time (#1973). The push path no longer evaluates the
            // budget at publish time; it applies the same stored outcome the
            // pull handlers serve. The full budget result is retained: when
            // the budget trims diagnostics, the client is told the
            // publication is partial (bounded omission summary); when the
            // budget itself failed, the unfiltered fallback is named as a
            // partial state instead of passing silently.
            let selection = match &snapshot.delivery_selection {
                Some(selection) => Arc::clone(selection),
                // Defensive only: prepare always computes the selection
                // before publication. Never publish without one.
                None => backend.selection_for_client(compute_delivery_selection(&snapshot)),
            };
            // Distinguish "budget computation failed" (None → publish
            // everything, no honest budget to apply) from "computation
            // succeeded with an empty selection" (Some(empty) → publish
            // nothing: the budget legitimately dropped every item).
            match &selection.outcome {
                DiagnosticDeliveryOutcome::Applied {
                    result,
                    document_by_canonical_id,
                    ..
                } => {
                    if let Some(disclosure) = push_budget_omission_disclosure(
                        result,
                        &selection.budget,
                        document_by_canonical_id,
                    ) {
                        backend
                            .client
                            .log_message(MessageType::WARNING, disclosure)
                            .await;
                    }
                    if result.selected.is_empty() && result.total_canonical_items > 0 {
                        // The publish-everything fallback rule fires when the
                        // selection collapses; name it instead of silently
                        // presenting an unenforced delivery as budgeted.
                        backend
                            .client
                            .log_message(
                                MessageType::WARNING,
                                push_budget_zero_selection_log_message(result),
                            )
                            .await;
                    }
                }
                DiagnosticDeliveryOutcome::Unavailable { detail, .. } => {
                    backend
                        .client
                        .log_message(
                            MessageType::WARNING,
                            push_budget_unavailable_log_message(detail),
                        )
                        .await;
                }
            }

            let document_omissions = selection.document_omissions();
            for batch in &plan.publish_batches {
                if !self.refresh_request_is_current(request) {
                    self.rollback_refresh_transaction_if_authority_is_current(
                        request,
                        &previous_diagnostics,
                        &plan,
                    )
                    .await;
                    return cancellation_outcome(request);
                }
                // The stored selection is the membership authority: an
                // unavailable budget publishes the batch unfiltered (named by
                // the fallback disclosure); a computed selection is applied
                // strictly, so zero selected means zero published. A
                // document quarantined under this transaction's pending
                // analyzed identity is withdrawn instead (#1970): its
                // saved-state line identity no longer matches the client's
                // buffer.
                let mut diagnostics_to_publish =
                    selection.diagnostics_for_document(batch.uri.as_str(), &batch.diagnostics);
                if let Some(omission) = document_omissions.get(batch.uri.as_str()) {
                    diagnostics_to_publish.push(delivery_omission_diagnostic(omission));
                }
                self.publish_served_diagnostics_for_transaction(
                    &batch.uri,
                    diagnostics_to_publish,
                    &pending_analyzed,
                )
                .await;
            }
            for uri in &plan.clear_uris {
                if !self.refresh_request_is_current(request) {
                    self.rollback_refresh_transaction(&previous_diagnostics, &plan)
                        .await;
                    return cancellation_outcome(request);
                }
                backend
                    .publish_diagnostics(uri.clone(), Vec::new(), Backend::clear_version())
                    .await;
            }
            // Documents that enter quarantine under this transaction's
            // pending identity are withdrawn even when the plan considers
            // their diagnostics unchanged: the analyzed saved content moved
            // under them. Their withdrawal is disclosed directly — the
            // quarantine episode only exists once the snapshot commits, and
            // the commit marks these URIs as already disclosed.
            for uri in &pending_entered {
                if plan
                    .publish_batches
                    .iter()
                    .any(|batch| file_uris_match(&batch.uri, uri))
                {
                    continue;
                }
                if !self.refresh_request_is_current(request) {
                    self.rollback_refresh_transaction_if_authority_is_current(
                        request,
                        &previous_diagnostics,
                        &plan,
                    )
                    .await;
                    return cancellation_outcome(request);
                }
                // One projection couples the disclosure decision to the
                // bound version (#1747). Unknown buffer authority binds no
                // version: the recorded version tags text the server
                // cannot trust (#1746 rejection).
                let (pending_quarantine, raw_version) = backend
                    .with_document_state(uri, |state| {
                        let pending = quarantine_for_pending_from_state(state, &pending_analyzed);
                        let version = if state.buffer_authority_unknown {
                            None
                        } else {
                            state.version
                        };
                        (pending, version)
                    })
                    .unwrap_or((None, None));
                let pending_quarantine = backend.disclosed_quarantine(pending_quarantine);
                if !snapshot.served_diagnostics_for_uri(uri).is_empty()
                    && let Some((path, reason)) = pending_quarantine.as_ref()
                {
                    backend
                        .client
                        .log_message(
                            MessageType::WARNING,
                            quarantine_withdrawal_log_message(path, *reason),
                        )
                        .await;
                }
                let version = backend.negotiated_version(raw_version);
                let items = pending_quarantine
                    .as_ref()
                    .map(|(_, reason)| paused_document_diagnostics(Some(&snapshot), uri, *reason))
                    .unwrap_or_default();
                backend
                    .publish_diagnostics(uri.clone(), items, version)
                    .await;
            }
        }
        if !self.refresh_request_is_current(request) {
            self.rollback_refresh_transaction_if_authority_is_current(
                request,
                &previous_diagnostics,
                &plan,
            )
            .await;
            return cancellation_outcome(request);
        }
        // Compute the lens-view identity from the completed snapshot before
        // the commit consumes it; the refresh request below compares it
        // against the last requested view (#2032, RIPR-SPEC-0138).
        let lens_view = lens_view_identity(&snapshot);
        // Retain the typed component outcomes for the deduplicated
        // degradation warning emitted after a successful commit (#1997).
        let component_outcomes = snapshot.component_outcomes.clone();
        // Retain the profile-filtered disclosure inputs for after the commit:
        // how many canonical findings the diagnostic profile withholds, on a
        // run whose status is otherwise complete.
        let profile_filtered = (
            snapshot.diagnostic_profile,
            crate::lsp::diagnostics::profile_filtered_finding_count(
                &snapshot.findings,
                snapshot.diagnostic_profile,
            ),
            workspace_status_run_status(&snapshot),
        );
        // #13441: the empty-scope marker payload of the snapshot being
        // replaced, compared with the new one after commit. A payload change
        // (different base or empty-scope cause) is a marker-state change too.
        let previous = backend.latest_pull_snapshot().map(|(previous, _)| previous);
        let previous_marker = previous.as_deref().and_then(empty_scope_marker_payload);
        // #20388: documents whose untracked marker appears or goes away, and
        // the ones that keep it: the plan below can clear such a document.
        let marked_untracked = snapshot.open_untracked_paths.clone();
        let untracked_changes = previous
            .as_deref()
            .map(|previous| &previous.open_untracked_paths)
            .unwrap_or(&BTreeSet::new())
            .symmetric_difference(&snapshot.open_untracked_paths)
            .cloned()
            .collect::<BTreeSet<_>>();
        let previous_marked = previous_marker.is_some();
        let new_marker = empty_scope_marker_payload(&snapshot);
        let marker_state_changed = previous_marker != new_marker;
        let Some(quarantine_edges) =
            self.commit_refresh_snapshot(snapshot, &plan, &pending_analyzed, &pending_entered)
        else {
            self.rollback_refresh_transaction_if_authority_is_current(
                request,
                &previous_diagnostics,
                &plan,
            )
            .await;
            backend
                .report_refresh_failure_after(
                    request,
                    WorkspaceAnalysisFailure::new(
                        AnalysisFailureKind::SnapshotCommitFailure,
                        "could not commit the completed diagnostic snapshot",
                    ),
                    started.elapsed(),
                )
                .await;
            return RefreshAttemptOutcome::Failed;
        };
        // #8732: retract every analysis-pending marker published to a push
        // client while no snapshot existed (or a blocking failure was
        // latched). A URI the commit just published real payloads for is
        // already reconciled, and a URI the plan cleared is already emptied;
        // every other tracked marker URI is re-served from the committed
        // baseline — the established empty-clear retraction when the
        // document has no findings, so the pending state never outlives the
        // first real snapshot.
        let mut retracted = BTreeSet::<Uri>::new();
        if !backend.pull_diagnostics_enabled() {
            let published: BTreeSet<&Uri> = plan
                .publish_batches
                .iter()
                .map(|batch| &batch.uri)
                .collect();
            let cleared: BTreeSet<&Uri> = plan.clear_uris.iter().collect();
            for uri in backend.take_pending_push_marker_uris() {
                if published.contains(&&uri) || cleared.contains(&&uri) {
                    continue;
                }
                retracted.insert(uri.clone());
                // Mirror the transaction publisher's quarantine projection
                // (#1970, review of #8732): a quarantined document's buffer
                // moved under the saved-state line identity, so it receives
                // the quarantine marker, never the committed findings — the
                // plan above compared raw batches against the committed
                // baseline and cannot know the client's view was a pending
                // marker all along.
                let (quarantine, raw_version) = backend
                    .with_document_state(&uri, |state| {
                        let quarantine = quarantine_from_state(state);
                        let version = if state.buffer_authority_unknown {
                            None
                        } else {
                            state.version
                        };
                        (quarantine, version)
                    })
                    .unwrap_or((None, None));
                if let Some((_, reason)) = backend.disclosed_quarantine(quarantine) {
                    let version = backend.negotiated_version(raw_version);
                    let items = backend.paused_diagnostics_for_uri(&uri, reason);
                    backend.publish_diagnostics(uri, items, version).await;
                    continue;
                }
                let diagnostics = backend.committed_served_diagnostics_for_uri(&uri);
                let version = if diagnostics.is_empty() {
                    Backend::clear_version()
                } else {
                    backend.negotiated_version(raw_version)
                };
                backend.publish_diagnostics(uri, diagnostics, version).await;
            }
        }
        // #13441: the empty-scope marker is served, not stored, so the plan
        // above never touches an open document that gained or lost it. When
        // the marker state changed, re-serve every other open document from
        // the committed snapshot (a cleared URI gets its unversioned clear
        // first, then the marker): the marker appears on a clean tree and is
        // withdrawn when real rows appear. An unchanged state publishes
        // nothing, so refreshes stay de-duplicated.
        if marker_state_changed
            && !backend.pull_diagnostics_enabled()
            && let Some(committed) = backend.latest_analysis.lock().ok().and_then(|g| g.clone())
        {
            let omissions = committed
                .delivery_selection
                .as_ref()
                .map(|selection| selection.document_omissions())
                .unwrap_or_default();
            let uris = backend
                .quarantine
                .documents
                .lock()
                .map(|documents| documents.documents.keys().cloned().collect::<Vec<_>>())
                .unwrap_or_default();
            for uri in uris {
                if plan
                    .publish_batches
                    .iter()
                    .any(|batch| file_uris_match(&batch.uri, &uri))
                    || retracted.contains(&uri)
                {
                    continue;
                }
                // One projection of the document state, as in the retraction
                // loop above: the quarantine decision and the bound version
                // come from the same lock hold.
                let (quarantined, raw_version) = backend
                    .with_document_state(&uri, |state| {
                        let version = if state.buffer_authority_unknown {
                            None
                        } else {
                            state.version
                        };
                        (quarantine_from_state(state).is_some(), version)
                    })
                    .unwrap_or((false, None));
                if quarantined {
                    // A quarantined document holds no served rows, but it may
                    // still show the earlier snapshot's marker: clear it when
                    // the marker is withdrawn so it is not a stale all-clear,
                    // and refresh its text when the marker payload changed.
                    if previous_marked {
                        let items = delivered_diagnostics_for_uri(&committed, &uri, &omissions);
                        let version = if items.is_empty() {
                            Backend::clear_version()
                        } else {
                            backend.negotiated_version(raw_version)
                        };
                        backend
                            .publish_diagnostics(uri.clone(), items, version)
                            .await;
                    }
                    continue;
                }
                let items = delivered_diagnostics_for_uri(&committed, &uri, &omissions);
                let version = if items.is_empty() {
                    Backend::clear_version()
                } else {
                    backend.negotiated_version(raw_version)
                };
                backend
                    .publish_diagnostics(uri.clone(), items.clone(), version)
                    .await;
                backend.set_last_diagnostics_for_uri(&uri, items);
            }
        }
        // #20388: the untracked marker is served, not stored, like the scope
        // marker, so a push client is told when a document gained or lost it,
        // or when the plan above cleared a document that still has it.
        if !(untracked_changes.is_empty() && marked_untracked.is_empty())
            && !backend.pull_diagnostics_enabled()
        {
            for uri in backend.open_document_uris() {
                let cleared = plan
                    .clear_uris
                    .iter()
                    .any(|cleared| file_uris_match(cleared, &uri));
                let changed =
                    crate::lsp::diagnostics::git_path_for_uri(&root, &uri).is_some_and(|path| {
                        untracked_changes.contains(&path)
                            || (cleared && marked_untracked.contains(&path))
                    });
                // The scope-marker pass above re-served every unpaused document.
                let already_served = marker_state_changed
                    && !backend
                        .with_document_state(&uri, |state| quarantine_from_state(state).is_some())
                        .unwrap_or(false);
                if !changed
                    || already_served
                    || retracted.contains(&uri)
                    || plan
                        .publish_batches
                        .iter()
                        .any(|batch| file_uris_match(&batch.uri, &uri))
                {
                    continue;
                }
                backend.publish_untracked_marker_state(&uri).await;
            }
        }
        // Release the transition guard now that the terminal check, publish,
        // and commit are done. Everything below is post-commit disclosure:
        // log notifications plus `workspace/diagnostic/refresh` and code-lens
        // refresh client round-trips that wait for a client response. Holding
        // the guard across those round-trips would let an unresponsive client
        // stall shutdown (which must acquire this guard to reach
        // `refresh_scheduler.stop()` and the terminal clear) (#5202).
        drop(_root_transition);
        // Disclose lifted quarantines symmetrically (#1970): the fresh
        // publication (push) or the next pull re-serves the document against
        // the newly analyzed saved content.
        for (uri, was_disclosed) in &quarantine_edges.exited {
            if *was_disclosed && let Some(path) = backend.document_path_for_uri(uri) {
                backend
                    .client
                    .log_message(MessageType::INFO, quarantine_restored_log_message(&path))
                    .await;
            }
        }
        if backend.pull_diagnostics_enabled()
            && backend.diagnostic_refresh_support_enabled()
            && let Err(error) = backend
                .bounded_client_request(backend.client.workspace_diagnostic_refresh())
                .await
        {
            backend
                .client
                .log_message(
                    MessageType::WARNING,
                    format!("pull diagnostic refresh request failed: {error}"),
                )
                .await;
        }
        backend
            .request_code_lens_refresh_if_view_changed(lens_view)
            .await;
        backend
            .log_component_degradations(&component_outcomes)
            .await;
        backend
            .log_profile_filtered_findings(profile_filtered)
            .await;
        backend
            .disclose_unavailable_languages_to_generic_client()
            .await;
        backend
            .log_refresh_completed(
                &summary,
                published_uri_count,
                unchanged_uri_count,
                cleared_uri_count,
                published_payload_bytes,
                suppressed_payload_bytes,
            )
            .await;
        // #12416: the not-all-clear empty-scope sentence rides after the
        // counter line it explains, deduplicated per distinct scope sentence.
        backend.log_scope_outcome_disclosure(&summary).await;
        RefreshAttemptOutcome::Published
    }

    pub(super) fn refresh_request_is_current(&self, request: &RefreshRequest) -> bool {
        let backend = self.backend;
        if !backend
            .refresh
            .scheduler
            .is_current_generation(request.generation)
        {
            return false;
        }
        if backend.workspace_root_epoch.load(Ordering::SeqCst) != request.authority_epoch {
            return false;
        }
        let authority = backend.workspace_root_authority();
        authority.allows_analysis() && authority.effective_root.as_ref() == Some(&request.root)
    }

    pub(in crate::lsp) fn refresh_authority_is_unchanged(&self, request: &RefreshRequest) -> bool {
        let backend = self.backend;
        backend.workspace_root_epoch.load(Ordering::SeqCst) == request.authority_epoch
    }
}
