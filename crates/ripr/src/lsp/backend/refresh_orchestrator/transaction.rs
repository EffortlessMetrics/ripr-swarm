//! Prepare, commit and roll back the snapshot and document state for a refresh.

use super::super::{
    AnalysisSnapshot, CommittedDiagnostics, Diagnostic, DiagnosticRefreshPlan,
    DiagnosticResultIdCache, MessageType, RefreshRequest, WorkspaceDiagnostics,
    bind_seam_evidence_identity, compute_delivery_selection, diagnostics_by_uri_from_batches,
    quarantine_withdrawal_log_message, rollback_push_diagnostics, withdrawn_quarantine_diagnostics,
};
use super::RefreshExecution;
use crate::lsp::diagnostics::diagnostic_refresh_plan;
use std::collections::BTreeMap;
use std::sync::Arc;
use tower_lsp_server::ls_types::Uri;

pub(in crate::lsp) struct RefreshTransaction {
    pub(in crate::lsp) plan: DiagnosticRefreshPlan,
    pub(in crate::lsp) snapshot: AnalysisSnapshot,
    pub(in crate::lsp) previous_diagnostics: CommittedDiagnostics,
    /// The analyzed saved-content identity this transaction would record
    /// for each open document, computed at prepare time from the persisted
    /// bytes the analysis read (#1970). Applied to the document store only
    /// by `commit_refresh_snapshot`, so a superseded or failed transaction
    /// never advances document identities. Publication reads it to decide
    /// quarantine against the identity this snapshot will carry.
    pub(in crate::lsp) pending_analyzed: BTreeMap<Uri, Option<String>>,
    /// Documents that are currently clean but enter quarantine under the
    /// pending identity. They must be withdrawn during publication even when
    /// the plan considers their diagnostics unchanged.
    pub(in crate::lsp) pending_entered: Vec<Uri>,
}

impl RefreshExecution<'_> {
    pub(in crate::lsp) fn prepare_refresh_transaction(
        &self,
        diagnostics: WorkspaceDiagnostics,
    ) -> Option<RefreshTransaction> {
        let backend = self.backend;
        let WorkspaceDiagnostics {
            mut snapshot,
            mut batches,
        } = diagnostics;
        if snapshot.refresh.snapshot_id.is_none() {
            snapshot.refresh.snapshot_id = Some("snapshot:legacy".to_string());
        }
        bind_seam_evidence_identity(&mut snapshot, &mut batches);
        snapshot.prepare_diagnostic_uri_index();
        let Ok(last_diagnostics) = backend.quarantine.last_diagnostics.lock() else {
            return None;
        };
        if snapshot.diagnostics_by_uri != diagnostics_by_uri_from_batches(&batches) {
            return None;
        }
        // Compute the one delivery selection before any publication (#1973):
        // push publication and both pull handlers read this stored outcome
        // instead of re-evaluating the budget per transport.
        if snapshot.delivery_selection.is_none() {
            snapshot.delivery_selection = Some(compute_delivery_selection(&snapshot));
        }
        let plan = diagnostic_refresh_plan(&last_diagnostics, batches);
        // Rust uses the raw-byte commitments carried by the completed producer,
        // never a reread after analysis. Other languages retain their existing
        // saved-content identity behavior. State advances only at commit.
        let Ok(documents) = backend.quarantine.documents.lock() else {
            return None;
        };
        let (pending_analyzed, pending_entered) = documents.pending_analyzed_digests(
            &snapshot.root,
            &snapshot.rust_consumed_sources,
            &snapshot.untracked_source_paths,
        );
        drop(documents);
        debug_assert!(snapshot.is_consistent());
        Some(RefreshTransaction {
            plan,
            snapshot,
            // Arc clone of the previous generation plus its sparse overlay.
            previous_diagnostics: last_diagnostics.clone(),
            pending_analyzed,
            pending_entered,
        })
    }

    /// Commit a completed snapshot as the analysis authority. Document
    /// identities advance here and only here (#1970): the pending analyzed
    /// digests computed at prepare time are applied to the document store
    /// atomically with the snapshot commit, so a transaction that is
    /// superseded or fails before this point never leaves document state
    /// ahead of `latest_analysis`. Returns the quarantine edges the
    /// committed identities produced so the caller can disclose lifts;
    /// `None` when the commit could not complete.
    pub(in crate::lsp) fn commit_refresh_snapshot(
        &self,
        mut snapshot: AnalysisSnapshot,
        plan: &DiagnosticRefreshPlan,
        pending_analyzed: &BTreeMap<Uri, Option<String>>,
        pending_entered: &[Uri],
    ) -> Option<crate::lsp::state::QuarantineEdges> {
        let backend = self.backend;
        snapshot.input_identity.as_ref()?;
        if !snapshot.diagnostic_uri_index_is_current() {
            snapshot.prepare_diagnostic_uri_index();
        }
        // Final authority guard: a committed snapshot always carries its
        // delivery selection (#1973). The refresh-transaction prepare step
        // already computed it on the real path; this fills snapshots that
        // bypassed prepare so pull never re-evaluates the budget.
        if snapshot.delivery_selection.is_none() {
            snapshot.delivery_selection = Some(compute_delivery_selection(&snapshot));
        }
        let input_identity = snapshot.input_identity_id();
        let snapshot = Arc::new(snapshot);
        let diagnostic_result_ids =
            Arc::new(DiagnosticResultIdCache::for_snapshot(Arc::clone(&snapshot)));
        let Ok(mut last_diagnostic_uris) = backend.last_diagnostic_uris.lock() else {
            return None;
        };
        let Ok(mut last_diagnostics) = backend.quarantine.last_diagnostics.lock() else {
            return None;
        };
        let Ok(mut latest_analysis) = backend.latest_analysis.lock() else {
            return None;
        };
        let Ok(mut stored_result_ids) = backend.diagnostic_result_ids.lock() else {
            return None;
        };
        let Ok(mut resolved_findings) = backend.resolved_findings.lock() else {
            return None;
        };
        let Ok(mut documents) = backend.quarantine.documents.lock() else {
            return None;
        };
        // Advance document identities atomically with the snapshot commit.
        // Entries disclosed during publication keep their disclosed marker
        // so the new episode does not disclose a second time.
        let transitions =
            documents.note_refresh_analyzed(input_identity, pending_analyzed, pending_entered);
        // Quarantined documents keep an empty committed baseline even though
        // the client receives a quarantine marker. When quarantine lifts, the
        // next plan re-publishes the full saved-state set instead of diffing
        // against findings the client was not shown as line-local diagnostics
        // (#1970/#7771). Overlay only the quarantined URIs; the generation
        // itself stays shared with the snapshot (#4998).
        let cleared = snapshot
            .diagnostics_by_uri
            .keys()
            .filter(|uri| {
                documents
                    .state_or_untracked(uri)
                    .is_some_and(|state| state.is_quarantined())
            })
            .cloned()
            .collect::<Vec<_>>();
        drop(documents);
        *last_diagnostics = CommittedDiagnostics::from_generation_with_cleared(
            snapshot.diagnostics_by_uri.clone(),
            cleared,
        );
        *last_diagnostic_uris = plan.current_uris.clone();
        // #13636: name the gaps a saved test now appears to expose, so the
        // editor does not just go quiet when their diagnostics stop.
        *resolved_findings = latest_analysis
            .as_deref()
            .map(|previous| crate::lsp::resolved_findings::resolved_since(previous, &snapshot))
            .unwrap_or_default();
        *latest_analysis = Some(snapshot);
        *stored_result_ids = Some(diagnostic_result_ids);
        Some(transitions)
    }

    pub(super) async fn rollback_refresh_transaction(
        &self,
        previous_diagnostics: &CommittedDiagnostics,
        plan: &DiagnosticRefreshPlan,
    ) {
        let backend = self.backend;
        if backend.pull_diagnostics_enabled() {
            return;
        }
        // A stopped scheduler is shutting down: shutdown publishes the
        // terminal empty state itself, so a cancelled refresh must not
        // resurrect the previous diagnostics after that clear (#5202). This
        // single choke point covers every rollback call site, including the
        // mid-clear-loop cancellation that bypasses the authority check.
        if backend.refresh.scheduler.is_stopping() {
            return;
        }
        let mut uris = previous_diagnostics.uris();
        uris.extend(plan.current_uris.iter().cloned());
        let previous_selection = backend
            .latest_analysis
            .lock()
            .ok()
            .and_then(|snapshot| snapshot.as_ref()?.delivery_selection.clone());
        let previous_omissions = previous_selection
            .as_ref()
            .map(|selection| selection.document_omissions())
            .unwrap_or_default();
        for uri in uris {
            let diagnostics = rollback_push_diagnostics(
                &uri,
                previous_diagnostics.get(&uri).unwrap_or(&[]),
                previous_selection.as_deref(),
                previous_omissions.get(uri.as_str()),
                backend.document_quarantine(&uri).is_some(),
            );
            // Rollback restores the pre-refresh client state, whose version
            // binding is unknown — the previous diagnostics predate this
            // transaction. Bind no version (fail-closed unknown) rather
            // than sampling a live version the restored content was never
            // analyzed against.
            backend.publish_diagnostics(uri, diagnostics, None).await;
        }
    }

    pub(super) async fn rollback_refresh_transaction_if_authority_is_current(
        &self,
        request: &RefreshRequest,
        previous_diagnostics: &CommittedDiagnostics,
        plan: &DiagnosticRefreshPlan,
    ) {
        if self.refresh_authority_is_unchanged(request) {
            self.rollback_refresh_transaction(previous_diagnostics, plan)
                .await;
        }
    }

    /// Publish one document's selection-filtered diagnostics during a
    /// refresh transaction, honoring the dirty-buffer quarantine against the
    /// transaction's pending analyzed identity (#1970/#7771): a document
    /// quarantined under the pending identity is published as the
    /// quarantine marker and its withdrawal disclosed, instead of receiving
    /// saved-state line-local diagnostics whose line identity no longer
    /// matches the client's buffer. Does not touch `last_diagnostics`; the
    /// refresh transaction commit owns that baseline.
    pub(super) async fn publish_served_diagnostics_for_transaction(
        &self,
        uri: &Uri,
        diagnostics: Vec<Diagnostic>,
        pending_analyzed: &BTreeMap<Uri, Option<String>>,
    ) {
        let backend = self.backend;
        // One projection couples the quarantine decision to the bound
        // version (#1747): both derive from one read, so a concurrent
        // edit cannot make analyzed diagnostics look current. Unknown
        // buffer authority binds no version (see the pending-entered
        // pass).
        let (pending_quarantine, raw_version, is_quarantined) =
            backend.transaction_publication_projection(uri, pending_analyzed);
        let version = backend.negotiated_version(raw_version);
        if pending_quarantine.is_some() {
            if !diagnostics.is_empty() {
                // When the quarantine episode is already registered the
                // once-per-episode marker applies; a pending-entered episode
                // is disclosed by the pending_entered publication pass (or
                // here directly when the batch covers it) and marked at
                // commit.
                if is_quarantined {
                    backend.disclose_withdrawal_once(uri).await;
                } else if let Some((path, reason)) = pending_quarantine.as_ref() {
                    backend
                        .client
                        .log_message(
                            MessageType::WARNING,
                            quarantine_withdrawal_log_message(path, *reason),
                        )
                        .await;
                }
            }
            let items = pending_quarantine
                .map(|(_, reason)| withdrawn_quarantine_diagnostics(reason))
                .unwrap_or_default();
            backend
                .publish_diagnostics(uri.clone(), items, version)
                .await;
            return;
        }
        backend
            .publish_diagnostics(uri.clone(), diagnostics, version)
            .await;
    }
}
