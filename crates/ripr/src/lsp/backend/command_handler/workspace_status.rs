//! Project workspace and document status from the same session as command dispatch.

use super::super::{
    AnalysisSnapshot, DiagnosticDeliveryOutcome, LSPAny, REFRESH_COMMAND,
    SAVED_WORKTREE_LIMITS_NOTE, diagnostic_budget_result_json, diagnostic_budget_unavailable_state,
    disclosed_staleness_reason, language_adapter_not_enabled_recovery, outside_partition_recovery,
    owner_opt_out_reason, top_limitation_dto, workspace_status_harness_summary,
    workspace_status_receipt_summary, workspace_status_report_paths,
    workspace_status_top_actionable_packet,
};
use super::CommandHandler;

impl CommandHandler<'_> {
    /// Per-document dirty/quarantine projection for the workspace status
    /// payload (#1970). Names each open document's buffer state and the
    /// saved/analyzed content identities so the status surface shows the
    /// saved-workspace authority explicitly instead of presenting
    /// saved-state diagnostics as current for a dirty buffer. Identities
    /// are SHA-256 digests of saved content only; unsaved buffer text is
    /// never included.
    ///
    /// #5998: a document whose changed lines sit outside the committed
    /// snapshot's analyzed partition is reported `not_analyzed` — never
    /// `clean`/`served` — with the budget raise and sidecar restart as the
    /// recovery, so "no diagnostics" can never read as "analyzed and clean".
    ///
    /// #7205: a changed document whose language is configured but not
    /// enabled has the same honesty gap when no budget stop exists (the
    /// selector skips disabled languages, so `partial_scope` is never
    /// recorded). Those rows use a distinct `language_adapter_not_enabled`
    /// reason so they cannot be mistaken for the #5998 partition case.
    fn open_document_statuses_json(
        &self,
        snapshot: Option<&AnalysisSnapshot>,
    ) -> serde_json::Value {
        // Read the root before the document lock so the status projection
        // discloses the same out-of-root reason as hover and pull (#15462).
        let effective_root = self.backend.effective_root();
        let Ok(documents) = self.backend.quarantine.documents.lock() else {
            return serde_json::json!([]);
        };
        let statuses = documents
            .documents
            .values()
            .map(|state| {
                let quarantined = state.is_quarantined();
                let relative = snapshot.and_then(|snapshot| {
                    crate::lsp::uri::file_uri_relative_to_root(&snapshot.root, &state.uri)
                });
                let outside_partition = relative.as_ref().is_some_and(|relative| {
                    snapshot
                        .and_then(|snapshot| snapshot.partial_scope.as_ref())
                        .is_some_and(|scope| scope.changed_outside_partition(relative))
                });
                // #5998 wins when both apply: a budget-bound partial run
                // already named the file `outside_analyzed_partition`.
                let adapter_language = (!outside_partition)
                    .then_some(relative.as_ref())
                    .flatten()
                    .and_then(|relative| {
                        snapshot.and_then(|snapshot| {
                            snapshot
                                .unavailable_adapter
                                .not_enabled_language(relative, snapshot.language_view.as_ref())
                        })
                    });
                let not_analyzed = outside_partition || adapter_language.is_some();
                serde_json::json!({
                    "uri": state.uri.as_str(),
                    "path": state.path.display().to_string(),
                    "version": state.version,
                    "state": if quarantined {
                        "quarantined"
                    } else if not_analyzed {
                        "not_analyzed"
                    } else {
                        "clean"
                    },
                    "diagnostics_authority": "saved_workspace",
                    "line_local_diagnostics": if quarantined {
                        "withdrawn"
                    } else if not_analyzed {
                        "not_analyzed"
                    } else {
                        "served"
                    },
                    // #5998 reason/recovery stay on a quarantined document:
                    // `state`/`line_local_diagnostics` already say
                    // quarantined/withdrawn. The new #7205 reason is gated
                    // off while dirty so it cannot overwrite that disclosure.
                    "not_analyzed_reason": if outside_partition {
                        serde_json::Value::String("outside_analyzed_partition".to_string())
                    } else if !quarantined && adapter_language.is_some() {
                        serde_json::Value::String("language_adapter_not_enabled".to_string())
                    } else {
                        serde_json::Value::Null
                    },
                    "not_analyzed_recovery": if outside_partition {
                        snapshot
                            .map(|snapshot| {
                                serde_json::Value::String(outside_partition_recovery(
                                    snapshot.partial_scope.as_ref(),
                                ))
                            })
                            .unwrap_or(serde_json::Value::Null)
                    } else if let (false, Some(language)) = (quarantined, adapter_language) {
                        let config = self.backend.analysis_config();
                        serde_json::Value::String(language_adapter_not_enabled_recovery(
                            language,
                            config.as_ref(),
                            1,
                        ))
                    } else {
                        serde_json::Value::Null
                    },
                    "staleness_reason": state.quarantine.as_ref().map(|quarantine| {
                        disclosed_staleness_reason(
                            effective_root.as_deref(),
                            &state.path,
                            quarantine.reason,
                        )
                        .as_str()
                    }),
                    "last_saved_content_identity": state.saved_digest,
                    "analyzed_saved_content_identity": state.analyzed_saved_digest,
                    "analyzed_input_identity": state.analyzed_input_identity,
                })
            })
            .collect::<Vec<_>>();
        serde_json::Value::Array(statuses)
    }

    pub(in crate::lsp::backend) fn collect_workspace_status(&self) -> Option<LSPAny> {
        // Same currentness projection as hover, code actions and the repair
        // packet (#13680): a snapshot older than the saved revision, or one
        // inside the interactive debounce window, is not current, so status
        // must not report it as current or hand out its top packet (#13783).
        let health = self.backend.analysis_health_for_currentness();
        let authority = self.backend.workspace_root_authority();
        let latest_analysis = self.backend.latest_analysis.lock().ok()?.clone();
        let open_documents = self.open_document_statuses_json(latest_analysis.as_deref());
        let snapshot = match latest_analysis {
            None => {
                let top_limitation = top_limitation_dto(&health, None, &authority).into_json();
                return Some(serde_json::json!({
                    "schema_version": "0.1",
                    "tool": "ripr",
                    "kind": "workspace_status",
                    "run_status": health.run_status(),
                    "analysis_status": self.backend.analysis_status_payload_for_health(&health),
                    "snapshot_age_ms": serde_json::Value::Null,
                    "snapshot_duration_ms": serde_json::Value::Null,
                    "diagnostics": serde_json::Value::Null,
                    "diagnostic_budget": serde_json::Value::Null,
                    "diagnostic_budget_state": {
                        "status": "unavailable",
                        "reason": "no_snapshot",
                    },
                    "top_actionable_packet": serde_json::Value::Null,
                    "gap_artifact_currentness": [],
                    "top_limitation": top_limitation,
                    "open_documents": open_documents,
                    "report_paths": workspace_status_report_paths(),
                    "refresh_command": REFRESH_COMMAND,
                    "limits_note": "Static evidence only; advisory, not a gate decision.",
                }));
            }
            Some(snapshot) => snapshot,
        };
        let health = self
            .backend
            .effective_health_for_snapshot(health, &snapshot);
        let analysis_status = self.backend.analysis_status_payload_for_health(&health);

        let age_ms = snapshot
            .refresh
            .age()
            .map(|d| serde_json::Value::from(d.as_millis() as u64))
            .unwrap_or(serde_json::Value::Null);
        let duration_ms = snapshot
            .refresh
            .duration
            .map(|d| serde_json::Value::from(d.as_millis() as u64))
            .unwrap_or(serde_json::Value::Null);

        let total_diagnostics = snapshot.diagnostic_count();
        let files = snapshot.diagnostic_uri_count();
        let raw_signals = snapshot.finding_count();
        let canonical_items = snapshot.canonical_finding_count();
        let actionable_diagnostics = snapshot.actionable_diagnostic_count();
        let seam_diagnostics = snapshot.seam_diagnostic_count();
        let gap_artifacts = snapshot.gap_artifacts.len();
        let actionable_gap_artifacts = snapshot
            .gap_artifacts
            .iter()
            .filter(|a| a.is_actionable_gap())
            .count();
        let gap_artifact_rejections = snapshot.gap_artifact_rejections.len();
        let gap_artifact_currentness = snapshot
            .gap_artifacts
            .iter()
            .filter_map(|artifact| artifact.corpus_currentness_json())
            .collect::<Vec<_>>();

        // Project the stored delivery selection (#1973): the same outcome
        // push publication and both pull handlers serve, not a re-evaluated
        // budget. A snapshot without a committed selection (unit-test
        // fixture) reports the selection state honestly as not committed.
        let (diagnostic_budget_json, diagnostic_budget_state) = match &snapshot.delivery_selection {
            Some(selection) => match &selection.outcome {
                DiagnosticDeliveryOutcome::Applied { result, .. } => (
                    diagnostic_budget_result_json(result),
                    serde_json::json!({
                        "status": "available",
                        "inline_detail_measurement": "not_available",
                    }),
                ),
                DiagnosticDeliveryOutcome::Unavailable { reason, detail } => (
                    serde_json::Value::Null,
                    diagnostic_budget_unavailable_state(reason.as_status_reason(), detail),
                ),
            },
            None => (
                serde_json::Value::Null,
                serde_json::json!({
                    "status": "unavailable",
                    "reason": "selection_not_committed",
                }),
            ),
        };

        let top_actionable_packet =
            if health.allows_current_repairs() && authority.allows_analysis() {
                workspace_status_top_actionable_packet(&snapshot)
            } else {
                serde_json::Value::Null
            };
        let top_limitation = top_limitation_dto(&health, Some(&snapshot), &authority).into_json();

        let run_status = health.run_status();

        // Compact receipt/outcome summary — reuses the same artifact readers
        // as collect_receipt_status so the cockpit's single status call
        // surfaces receipt state without a second round-trip.
        let root = match self.backend.root.lock().ok() {
            Some(r) => r.clone(),
            None => {
                return Some(serde_json::json!({
                    "schema_version": "0.1",
                    "tool": "ripr",
                    "kind": "workspace_status",
                    "run_status": run_status,
                    "analysis_status": analysis_status,
                    "snapshot_age_ms": age_ms,
                    "snapshot_duration_ms": duration_ms,
                    "diagnostics": {
                        "total": total_diagnostics,
                        "files": files,
                        "findings": raw_signals,
                        "raw_signals": raw_signals,
                        "canonical_items": canonical_items,
                        "actionable_diagnostics": actionable_diagnostics,
                        "seam_diagnostics": seam_diagnostics,
                        "gap_artifacts": gap_artifacts,
                        "actionable_gap_artifacts": actionable_gap_artifacts,
                        "gap_artifact_rejections": gap_artifact_rejections,
                        "out_of_scope_test_file_findings": snapshot.out_of_scope_test_file_findings,
                        "owner_opt_out_findings": snapshot.owner_opt_out_findings,
                        "owner_opt_out_reason": owner_opt_out_reason(snapshot.owner_opt_out_findings),
                    },
                    "diagnostic_budget": diagnostic_budget_json.clone(),
                    "diagnostic_budget_state": diagnostic_budget_state.clone(),
                    "top_actionable_packet": top_actionable_packet,
                    "gap_artifact_currentness": gap_artifact_currentness,
                    "top_limitation": top_limitation,
                    "receipt_status_summary": serde_json::Value::Null,
                    "open_documents": open_documents,
                    "report_paths": workspace_status_report_paths(),
                    "refresh_command": REFRESH_COMMAND,
                    "limits_note": SAVED_WORKTREE_LIMITS_NOTE,
                }));
            }
        };
        let receipt_status_summary = workspace_status_receipt_summary(&root, &snapshot);

        let mut status_json = serde_json::json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "kind": "workspace_status",
            "run_status": run_status,
            "analysis_status": analysis_status,
            "snapshot_age_ms": age_ms,
            "snapshot_duration_ms": duration_ms,
            "diagnostics": {
                "total": total_diagnostics,
                "files": files,
                "findings": raw_signals,
                "raw_signals": raw_signals,
                "canonical_items": canonical_items,
                "actionable_diagnostics": actionable_diagnostics,
                "seam_diagnostics": seam_diagnostics,
                "gap_artifacts": gap_artifacts,
                "actionable_gap_artifacts": actionable_gap_artifacts,
                "gap_artifact_rejections": gap_artifact_rejections,
                "out_of_scope_test_file_findings": snapshot.out_of_scope_test_file_findings,
                        "owner_opt_out_findings": snapshot.owner_opt_out_findings,
                        "owner_opt_out_reason": owner_opt_out_reason(snapshot.owner_opt_out_findings),
            },
            "diagnostic_budget": diagnostic_budget_json,
            "diagnostic_budget_state": diagnostic_budget_state,
            "top_actionable_packet": top_actionable_packet,
            "gap_artifact_currentness": gap_artifact_currentness,
            "top_limitation": top_limitation,
            "receipt_status_summary": receipt_status_summary,
            "harness_registry": workspace_status_harness_summary(&snapshot),
            "open_documents": open_documents,
            "report_paths": workspace_status_report_paths(),
            "refresh_command": REFRESH_COMMAND,
            "limits_note": SAVED_WORKTREE_LIMITS_NOTE,
        });
        // Repositories without registrations keep the documented absent-field
        // contract: the key is removed rather than serialized as null.
        if matches!(
            snapshot.harness_facts,
            crate::lsp::state::HarnessFactsOnSnapshot::NotRegistered
        ) && let Some(object) = status_json.as_object_mut()
        {
            object.remove("harness_registry");
        }
        Some(status_json)
    }
}
