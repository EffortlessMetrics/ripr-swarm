//! Validate incoming commands and route them to the current session or saved evidence.

use super::super::{
    COLLECT_CONTEXT_ARGUMENT_SHAPES, COLLECT_CONTEXT_COMMAND,
    COLLECT_EVIDENCE_CONTEXT_ARGUMENT_SHAPES, COLLECT_EVIDENCE_CONTEXT_COMMAND,
    COLLECT_RECEIPT_STATUS_COMMAND, COLLECT_REPAIR_PACKET_ARGUMENT_SHAPES,
    COLLECT_REPAIR_PACKET_COMMAND, COLLECT_TOP_LIMITATION_COMMAND,
    COLLECT_WORKSPACE_STATUS_COMMAND, ClientFeatureProfile, DEFAULT_GAP_DECISION_LEDGER_OUT,
    EXPLICIT_REFRESH_SETTINGS_WAIT, ExecuteCommandParams, LSPAny, LspError, LspResult, Path,
    REFRESH_COMMAND, RefreshReason, RefreshScope, SHOW_RELATED_TEST_COMMAND, absolute_join,
    check_execute_command_arguments, context_command_target, context_target_not_found,
    display_path, optional_id_argument, root_authority_block_reason, root_authority_receipt_status,
    top_limitation_dto,
};
use super::{
    CommandHandler, DEFAULT_ACTIONABLE_GAPS_OUT, collect_receipt_status_fields,
    collect_repair_packet_from_actionable_gaps, collect_repair_packet_from_ledger,
    no_repair_packet_reason, read_latest_attempt_outcome, read_route_quality_summary,
    repair_packet_sentinel, workspace_receipt_status_report_paths,
};

impl CommandHandler<'_> {
    /// Inner `workspace/executeCommand` handler, wrapped by the trait
    /// method so redacted protocol tracing (#2035, RIPR-SPEC-0137)
    /// covers every exit point.
    pub(in crate::lsp::backend) async fn execute_command_inner(
        &self,
        params: ExecuteCommandParams,
    ) -> LspResult<Option<LSPAny>> {
        // Typed ingress bound (#2034): reject oversized argument payloads
        // before any command dispatch, refresh, or packet lookup.
        check_execute_command_arguments(&params.arguments)?;
        if params.command == REFRESH_COMMAND {
            if self.backend.configuration_failure().is_some() {
                // A retry must re-read the repository configuration. The
                // normal refresh guard intentionally refuses to run while a
                // config error is latched, so relying on a later file-watch
                // event would make the advertised retry route dishonest.
                self.backend.reload_repository_config().await;
                return Ok(None);
            }
            // #16548: a settings change the client announced just before
            // this command may still be awaiting its `workspace/configuration`
            // answer. Starting now would run the full inventory under the
            // previous settings, and the pull would then invalidate it and
            // replace it with a deferred-seam run, so the seam evidence this
            // command asks for would never be published. Wait for the pull,
            // bounded; an unanswered pull does not hold the command.
            self.backend
                .config_pull
                .wait_until_settled(EXPLICIT_REFRESH_SETTINGS_WAIT)
                .await;
            // Explicit refresh: run the full seam inventory (RIPR-SPEC-0105).
            // This is the demand path that transitions a seams_deferred snapshot
            // to full/limited with complete seam evidence.
            self.backend
                .refresh_diagnostics(RefreshScope::Full, RefreshReason::ExplicitRefresh)
                .await;
            return Ok(None);
        }
        // A context command that cannot answer returns a typed InvalidParams
        // error naming the accepted argument shapes, never a bare null: a
        // null gave editor and agent clients nothing to correct.
        if params.command == COLLECT_CONTEXT_COMMAND {
            let (key, id) = context_command_target(
                COLLECT_CONTEXT_COMMAND,
                &params.arguments,
                &["gap_id", "seam_id", "finding_id"],
                COLLECT_CONTEXT_ARGUMENT_SHAPES,
            )?;
            return match self.collect_context_packet(&params.arguments).await {
                Some(packet) => Ok(Some(packet)),
                None => Err(context_target_not_found(COLLECT_CONTEXT_COMMAND, key, &id)),
            };
        }
        if params.command == COLLECT_EVIDENCE_CONTEXT_COMMAND {
            let (key, id) = context_command_target(
                COLLECT_EVIDENCE_CONTEXT_COMMAND,
                &params.arguments,
                &["seam_id"],
                COLLECT_EVIDENCE_CONTEXT_ARGUMENT_SHAPES,
            )?;
            return match self.collect_evidence_context_packet(&params.arguments) {
                Some(packet) => Ok(Some(packet)),
                None => Err(context_target_not_found(
                    COLLECT_EVIDENCE_CONTEXT_COMMAND,
                    key,
                    &id,
                )),
            };
        }
        if params.command == COLLECT_WORKSPACE_STATUS_COMMAND {
            return Ok(self.collect_workspace_status());
        }
        if params.command == COLLECT_REPAIR_PACKET_COMMAND {
            let gap_id = match params.arguments.first() {
                None | Some(serde_json::Value::Null) => None,
                Some(serde_json::Value::Object(args)) => optional_id_argument(
                    COLLECT_REPAIR_PACKET_COMMAND,
                    args,
                    "gap_id",
                    COLLECT_REPAIR_PACKET_ARGUMENT_SHAPES,
                )?
                .map(str::trim),
                Some(_) => {
                    return Err(LspError::invalid_params(format!(
                        "`{COLLECT_REPAIR_PACKET_COMMAND}` expects \
{COLLECT_REPAIR_PACKET_ARGUMENT_SHAPES}"
                    )));
                }
            };
            return Ok(self.collect_repair_packet(gap_id));
        }
        if params.command == COLLECT_TOP_LIMITATION_COMMAND {
            return Ok(self.collect_top_limitation());
        }
        if params.command == COLLECT_RECEIPT_STATUS_COMMAND {
            return Ok(self.collect_receipt_status());
        }
        if params.command == SHOW_RELATED_TEST_COMMAND {
            // Generic-client related-test navigation: answer with
            // `window/showDocument`, guarded by the negotiated capability
            // and the current snapshot. Navigation only.
            let snapshot = if self
                .backend
                .analysis_health_for_currentness()
                .allows_current_repairs()
                && self.backend.workspace_root_authority().allows_analysis()
            {
                self.backend
                    .latest_analysis
                    .lock()
                    .ok()
                    .and_then(|value| value.clone())
            } else {
                None
            };
            let client_features = self
                .backend
                .client_features
                .lock()
                .map(|features| features.clone())
                .unwrap_or_else(|_| ClientFeatureProfile::unsupported());
            let show = crate::lsp::actions::show_related_test_params(
                &params.arguments,
                snapshot.as_ref().map(|snapshot| snapshot.as_ref()),
                &client_features,
            )
            .map_err(LspError::invalid_params)?;
            // Bounded by the shared client-request liveness bound (#5278): a
            // client that advertises showDocument but never answers must not
            // park the command handler. Any failure or timeout reports
            // `shown: false`.
            let shown = self
                .backend
                .bounded_client_request(self.backend.client.show_document(show))
                .await;
            return Ok(Some(
                serde_json::json!({ "shown": matches!(shown, Ok(true)) }),
            ));
        }
        // Stable unsupported-command response (#1628): a command the server
        // does not execute — including client-registered `ripr.copy*` and
        // `ripr.openRelatedTest` commands, which run client-side — is
        // rejected with a determinate protocol error instead of a silent
        // no-op, so a client that forwards an unadvertised command learns
        // about it.
        Err(LspError::invalid_params(format!(
            "unsupported command `{}`: not a server-executed ripr command",
            params.command
        )))
    }

    /// `gap_id` is already validated by `optional_id_argument`: `None` means
    /// the caller asked for the top packet, never that a malformed id was
    /// dropped.
    fn collect_repair_packet(&self, gap_id: Option<&str>) -> Option<LSPAny> {
        let health = self.backend.analysis_health_for_currentness();
        if !health.allows_current_repairs() {
            // The reason stays `analysis_snapshot_stale` and the packet stays
            // withheld; the added fields only tell a client whether to retry
            // or recover (#4427).
            let (refresh_state, recovery) =
                health.repair_block_guidance(self.backend.refresh.debounce_is_open());
            let mut sentinel = repair_packet_sentinel("analysis_snapshot_stale");
            sentinel["refresh_state"] = serde_json::json!(refresh_state);
            sentinel["attempt_state"] = serde_json::json!(health.state.as_str());
            sentinel["recovery"] = serde_json::json!(recovery);
            return Some(sentinel);
        }
        let authority = self.backend.workspace_root_authority();
        if !authority.allows_analysis() {
            return Some(repair_packet_sentinel(root_authority_block_reason(
                &authority.state,
            )));
        }
        let root = self.backend.root.lock().ok()?.clone();

        // Try actionable-gaps.json first (preferred: projection-validated).
        let config = self.backend.analysis_config()?;
        let actionable_path = absolute_join(&root, Path::new(DEFAULT_ACTIONABLE_GAPS_OUT));
        if let Some(result) = collect_repair_packet_from_actionable_gaps(
            &root,
            config.repo_config(),
            &actionable_path,
            gap_id,
        ) {
            return Some(result);
        }

        // Fallback: gap-decision-ledger.json using the existing GapRecord machinery.
        let ledger_path = absolute_join(&root, Path::new(DEFAULT_GAP_DECISION_LEDGER_OUT));
        collect_repair_packet_from_ledger(&root, config.repo_config(), &ledger_path, gap_id)
            // Neither source holds a packet: say so and name the route,
            // instead of a null the client can only render as "no response".
            .or_else(|| {
                Some(repair_packet_sentinel(&no_repair_packet_reason(
                    &root, gap_id,
                )))
            })
    }

    fn collect_top_limitation(&self) -> Option<LSPAny> {
        // Same save-currentness projection as workspace status (#13783).
        let health = self.backend.analysis_health_for_currentness();
        let snapshot = self.backend.latest_analysis.lock().ok()?.clone();
        let health = snapshot
            .as_ref()
            .map(|snapshot| {
                self.backend
                    .effective_health_for_snapshot(health.clone(), snapshot)
            })
            .unwrap_or(health);
        let authority = self.backend.workspace_root_authority();
        Some(top_limitation_dto(&health, snapshot.as_deref(), &authority).into_json())
    }

    fn collect_receipt_status(&self) -> Option<LSPAny> {
        let authority = self.backend.workspace_root_authority();
        if !authority.allows_analysis() {
            return Some(root_authority_receipt_status(
                &authority.state,
                self.backend.client_features_projection(),
            ));
        }
        let root = self.backend.root.lock().ok()?.clone();
        let snapshot = match self.backend.latest_analysis.lock().ok()? {
            guard if guard.is_none() => {
                // No snapshot yet — all fields not_available.
                return Some(serde_json::json!({
                    "schema_version": "0.1",
                    "tool": "ripr",
                    "kind": "receipt_status",
                    "status": "no_snapshot",
                    "receipt_status": "not_available",
                    "missing_receipt_reason": "not_available",
                    "copy_receipt_command": "not_available",
                    "open_attempt_ledger": "not_available",
                    "latest_attempt_outcome": "not_available",
                    "route_quality_summary": "not_available",
                    "client_features": self.backend.client_features_projection(),
                    "limits_note": "Static evidence only; advisory, not a gate decision.",
                }));
            }
            guard => guard.clone()?,
        };

        // Derive receipt_status fields from the gap-decision-ledger via the
        // top actionable gap artifact in the snapshot. All counts and outcomes
        // come from real artifact reads — never fabricated.
        let top_gap = snapshot
            .gap_artifacts
            .iter()
            .find(|a| a.is_safe_projection_input() && a.is_actionable_gap());

        // receipt_status: real movement from the top gap's receipt object
        // (sourced from GapRecord.receipt). movement is the only field
        // populated in production v0.1; state is best-effort.
        let (receipt_status_val, missing_receipt_reason_val, copy_receipt_cmd_val) =
            collect_receipt_status_fields(&root, top_gap, &snapshot);

        // open_attempt_ledger: path to swarm-attempt-ledger.json if it exists.
        let attempt_ledger_path = root.join("target/ripr/reports/swarm-attempt-ledger.json");
        let open_attempt_ledger_val = if attempt_ledger_path.is_file() {
            serde_json::Value::String(display_path(&attempt_ledger_path))
        } else {
            serde_json::Value::String("not_available".to_string())
        };

        // latest_attempt_outcome: read swarm-attempt-ledger.json and surface
        // the latest attempt's outcome for the top actionable gap. When the
        // artifact is absent → not_available (absence != no outcome).
        let latest_attempt_outcome_val = read_latest_attempt_outcome(&attempt_ledger_path, top_gap);

        // route_quality_summary: read route-quality.json (RIPR-SPEC-0080
        // output), surface compact summary. not_available when absent or
        // when status = "blocked".
        let route_quality_path = root.join("target/ripr/reports/route-quality.json");
        let route_quality_summary_val = read_route_quality_summary(&route_quality_path);

        Some(serde_json::json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "kind": "receipt_status",
            "receipt_status": receipt_status_val,
            "missing_receipt_reason": missing_receipt_reason_val,
            "copy_receipt_command": copy_receipt_cmd_val,
            "open_attempt_ledger": open_attempt_ledger_val,
            "latest_attempt_outcome": latest_attempt_outcome_val,
            "route_quality_summary": route_quality_summary_val,
            "report_paths": workspace_receipt_status_report_paths(),
            "client_features": self.backend.client_features_projection(),
            "limits_note": "Static evidence only; advisory, not a gate decision.",
        }))
    }
}
