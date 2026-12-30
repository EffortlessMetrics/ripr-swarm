//! Project the current diagnostic delivery as a read-only actionable-items response.

use super::super::{
    LIST_ACTIONABLE_HIDDEN_MAX, LIST_ACTIONABLE_OMITTED_MAX, LSPAny, LspDiagnosticProfile,
    LspResult, check_list_actionable_items_params, diagnostic_profile_full_recovery_route,
    empty_scope_disclosure, finding_is_withheld_unknown, omitted_diagnostic_reason_name,
};
use super::CommandHandler;

impl CommandHandler<'_> {
    /// `ripr/listActionableItems` custom request handler (#1603).
    ///
    /// Returns the diagnostic-budget selected/omitted items as a typed
    /// envelope. The budget result already carries every field the response
    /// needs — this is a pure transform, no new analysis.
    pub(in crate::lsp::backend) async fn ripr_list_actionable_items(
        &self,
        params: LSPAny,
    ) -> LspResult<Option<LSPAny>> {
        // Ingress payload bound (#2034) before any snapshot access or
        // early-return fast path; the handler reads no client-supplied
        // fields, so only the params blob size is enforced.
        check_list_actionable_items_params(&params)?;
        // Read before the snapshot, so a refresh that commits in between can
        // only make a current answer say it is stale, never the reverse.
        let stale = self.backend.stale_read_marker();
        // A poisoned lock and an empty slot both fail closed to `no_snapshot`;
        // `and_then` flattens the stored `Option<Arc<AnalysisSnapshot>>`.
        let snapshot = self
            .backend
            .latest_analysis
            .lock()
            .ok()
            .and_then(|guard| (*guard).clone());
        let Some(snapshot) = snapshot else {
            return Ok(Some(serde_json::json!({
                "error": {
                    "kind": "no_snapshot",
                    "message": "No analysis snapshot is available.",
                    "recovery_route": "refresh",
                }
            })));
        };
        let Some(delivery) = &snapshot.delivery_selection else {
            return Ok(Some(serde_json::json!({
                "error": {
                    "kind": "analysis_in_flight",
                    "message": "Analysis is in progress.",
                    "recovery_route": "refresh",
                }
            })));
        };
        let result = match &delivery.outcome {
            crate::lsp::diagnostic_budget::DiagnosticDeliveryOutcome::Applied {
                result, ..
            } => result,
            crate::lsp::diagnostic_budget::DiagnosticDeliveryOutcome::Unavailable { .. } => {
                return Ok(Some(serde_json::json!({
                    "error": {
                        "kind": "analysis_in_flight",
                        "message": "Diagnostic budget is unavailable for this snapshot.",
                        "recovery_route": "refresh",
                    }
                })));
            }
        };
        // The item lists make this route an answer rather than a loop: it
        // names itself as the continuation route, so counts alone left a
        // client with nothing new to inspect. `selected` is already bounded
        // by the workspace item budget; `omitted` is capped here.
        let selected = result
            .selected
            .iter()
            .map(|item| {
                serde_json::json!({
                    "canonical_id": item.canonical_id,
                    "document": item.document,
                })
            })
            .collect::<Vec<_>>();
        let omitted = result
            .omitted
            .iter()
            .take(LIST_ACTIONABLE_OMITTED_MAX)
            .map(|item| {
                serde_json::json!({
                    "canonical_id": item.canonical_id,
                    "reason": omitted_diagnostic_reason_name(item.reason),
                })
            })
            .collect::<Vec<_>>();
        // Gaps the actionable profile hides because they have no bounded repair
        // route (a new function no test calls is the common case). They are not
        // diagnostics by design (RIPR-SPEC-0069), so this list is the only
        // LSP surface that names them for an agent; each id is a valid
        // `ripr.collectContext` `finding_id`.
        // Filter canonical-group primaries, as publishing does, so a group
        // counts once and a published group's other members are not listed.
        // Only the three gap classes qualify: the `*_unknown` classes are
        // missing static evidence, not gaps, and must not be named as such.
        let hidden = if snapshot.diagnostic_profile == LspDiagnosticProfile::Actionable {
            crate::lsp::diagnostics::canonical_finding_groups(&snapshot.findings)
                .into_iter()
                .map(|(primary, _)| primary)
                .filter(|finding| {
                    finding.is_candidate_actionable()
                        && matches!(
                            finding.class,
                            crate::domain::ExposureClass::WeaklyExposed
                                | crate::domain::ExposureClass::ReachableUnrevealed
                                | crate::domain::ExposureClass::NoStaticPath
                        )
                        && !crate::lsp::diagnostics::finding_is_visible_in_profile(
                            LspDiagnosticProfile::Actionable,
                            finding,
                        )
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let hidden_gaps = hidden
            .iter()
            .take(LIST_ACTIONABLE_HIDDEN_MAX)
            .map(|finding| {
                serde_json::json!({
                    "finding_id": finding.id,
                    // The shared finding-location owner (#5996): the same
                    // workspace-relative string the check/context/MCP
                    // surfaces emit for this finding.
                    "file": crate::analysis::finding_location_text(
                        &snapshot.root,
                        &finding.probe.location.file,
                    ),
                    "line": finding.probe.location.line,
                    "class": finding.class.as_str(),
                })
            })
            .collect::<Vec<_>>();
        // The `*_unknown` findings the actionable profile withholds from
        // diagnostics AND from `hidden_gaps` (#4418) are disclosed as their
        // own additive list (#5276): `status: "ok"` with all-zero counts
        // must never be the only word about a live finding.
        // The `*_unknown` findings the actionable profile withholds from
        // diagnostics AND from `hidden_gaps` (#4418) are disclosed as their
        // own additive list (#5276): `status: "ok"` with all-zero counts
        // must never be the only word about a live finding. A member of a
        // mixed canonical group counts only when the group itself is not
        // published; a published group already represents its members.
        let withheld_unknown = if snapshot.diagnostic_profile == LspDiagnosticProfile::Actionable {
            crate::lsp::diagnostics::canonical_group_members(&snapshot.findings)
                .into_iter()
                .filter(|(primary, _)| {
                    !crate::lsp::diagnostics::finding_is_visible_in_profile(
                        LspDiagnosticProfile::Actionable,
                        primary,
                    )
                })
                .flat_map(|(_, members)| {
                    members
                        .into_iter()
                        .filter(|finding| finding_is_withheld_unknown(finding))
                        .cloned()
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let withheld_unknown_items = withheld_unknown
            .iter()
            .take(LIST_ACTIONABLE_HIDDEN_MAX)
            .map(|finding| {
                serde_json::json!({
                    "finding_id": finding.id,
                    // The shared finding-location owner (#5996): the same
                    // workspace-relative string the check/context/MCP
                    // surfaces emit for this finding.
                    "file": crate::analysis::finding_location_text(
                        &snapshot.root,
                        &finding.probe.location.file,
                    ),
                    "line": finding.probe.location.line,
                    "class": finding.class.as_str(),
                })
            })
            .collect::<Vec<_>>();
        let suppression_disclosure = (!withheld_unknown.is_empty()).then(|| {
            format!(
                "{} finding(s) withheld by the actionable diagnostic profile (RIPR-SPEC-0069: missing static evidence is not published as a diagnostic or a gap); {}",
                withheld_unknown.len(),
                diagnostic_profile_full_recovery_route()
            )
        });
        // #12416: an empty-scope committed snapshot must not read as an
        // all-clear through a clean zero-item envelope. The typed outcome
        // (the same Serialize the status payload emits) and the
        // not-all-clear scope sentence ride additive fields under exactly
        // the MCP `empty_scope_hint` gate; the suppression contract above is
        // a different fact about withheld live findings and stays separate.
        let analysis_outcome = snapshot.analysis_outcome.clone();
        let scope_disclosure = empty_scope_disclosure(
            snapshot.analysis_outcome.as_ref(),
            self.backend
                .analysis_config()
                .as_ref()
                .and_then(|config| config.base_ref.as_deref()),
            result.total_canonical_items != 0,
            &snapshot.untracked_routed_paths,
        );
        Ok(Some(serde_json::json!({
            "kind": "actionable_items",
            "status": "ok",
            // `null` while the snapshot is current (#20781).
            "stale": stale,
            // `snapshot_id` echoes the refresh-transaction generation
            // identity (`RefreshMetadata::snapshot_id`). This is an interim
            // compatibility state for the first #1603 slice — it is NOT
            // #1602's immutable snapshot-handle contract, and neither
            // responses nor docs may represent it as that contract. The
            // immutable handle binding lands with #1602.
            "snapshot_id": snapshot.refresh.snapshot_id,
            // The seam continuation identity (#6848 review): a listed seam
            // `canonical_id` resolves through `ripr.collectContext` /
            // `ripr.collectEvidenceContext` only together with this value as
            // `evidence_identity` (`seam_command_stale_reason` rejects a
            // seam id cited without one on a current snapshot).
            "seam_evidence_identity": snapshot.evidence_identity(),
            "selected_count": result.selected.len(),
            "omitted_count": result.omitted.len(),
            "total_count": result.total_canonical_items,
            "selected": selected,
            "omitted": omitted,
            "omitted_truncated": result.omitted.len() > LIST_ACTIONABLE_OMITTED_MAX,
            "hidden_gaps": hidden_gaps,
            "hidden_gap_count": hidden.len(),
            "withheld_unknown_count": withheld_unknown.len(),
            "withheld_unknown_findings": withheld_unknown_items,
            "withheld_unknown_truncated": withheld_unknown.len() > LIST_ACTIONABLE_HIDDEN_MAX,
            "suppression_disclosure": suppression_disclosure,
            // #12416: the typed producer outcome and, for an empty scope,
            // the not-all-clear sentence. Additive; `null` when the snapshot
            // carries no typed outcome or the scope is a real answer.
            "analysis_outcome": analysis_outcome,
            "scope_disclosure": scope_disclosure,
            "budget_identity": result.snapshot_profile_budget_identity,
            "complete_evidence_identity": result.complete_evidence_identity,
            "continuation_or_inspect_route": result.continuation_or_inspect_route,
            "allowed_edit_surface": "read_only",
            "must_not_change": ["source_edits", "workspace_edit", "autonomous_repair"],
        })))
    }
}
