//! Select context packets and reject stale findings or seam evidence.

use super::super::{
    AnalysisAttemptState, AnalysisSnapshot, LSPAny, MessageType, REFRESH_COMMAND,
    context_arguments, mark_packet_stale,
};
use super::{CommandHandler, collect_gap_record_context_packet, evidence_context_packet};

impl CommandHandler<'_> {
    pub(in crate::lsp::backend) async fn collect_context_packet(
        &self,
        arguments: &[LSPAny],
    ) -> Option<LSPAny> {
        let args = context_arguments(arguments)?;
        let stale = self.backend.stale_read_marker();
        let snapshot = self.backend.latest_analysis.lock().ok()?.clone();
        if let Some(gap_id) = args.get("gap_id").and_then(|v| v.as_str()) {
            let snapshot = snapshot.as_ref()?;
            let config = self.backend.analysis_config()?;
            if let Some(packet) = collect_gap_record_context_packet(
                &snapshot.root,
                config.repo_config(),
                args,
                gap_id,
            ) {
                return Some(packet);
            }
            // #16984: a finding diagnostic publishes its canonical gap id as
            // `data.diagnostic_id`, and the LSP never writes a gap ledger, so
            // a client copying that id had no route but `finding_id`. Without
            // an explicitly named ledger, resolve the id through the current
            // snapshot's unique finding that carries it; an explicit
            // `gap_ledger` keeps the ledger as the only source.
            let explicit_ledger = args
                .get("gap_ledger")
                .and_then(|value| value.as_str())
                .is_some_and(|value| !value.trim().is_empty());
            if explicit_ledger {
                return None;
            }
            let finding = snapshot.finding_by_canonical_gap_id(gap_id.trim())?;
            return self
                .finding_context_packet(snapshot, finding)
                .map(|packet| mark_packet_stale(packet, stale));
        }
        if let Some(seam_id) = args.get("seam_id").and_then(|v| v.as_str()) {
            let Some(snapshot) = snapshot.as_ref() else {
                return Some(self.stale_seam_evidence_response(
                    args,
                    "the workspace input changed and no current analysis snapshot is available",
                ));
            };
            if let Some(reason) = self.seam_command_stale_reason(args, snapshot) {
                return Some(self.stale_seam_evidence_response(args, reason));
            }
            let seam = snapshot.classified_seam_by_id(seam_id)?;
            let (causal_projection, causal_projection_warning) =
                crate::app::causal_projection::CausalDeltaArtifact::load_optional(
                    &snapshot.root,
                    crate::app::causal_projection::CausalDeltaSubject::checkout_head(
                        &snapshot.root,
                    )
                    .as_ref(),
                );
            if let Some(warning) = causal_projection_warning {
                // Client-visible warning, not hidden stderr (#1997): the
                // bounded/redacted message goes to the standard log channel.
                self.backend
                    .client
                    .log_message(
                        MessageType::WARNING,
                        crate::lsp::component_outcome::bounded_message_with_recovery(
                            crate::app::causal_projection::CANONICAL_DELTA_RECOVERY,
                            &warning,
                        ),
                    )
                    .await;
            }
            let packet =
                crate::output::agent_seam_packets::render_agent_seam_packets_json_with_causal(
                    std::slice::from_ref(seam),
                    None,
                    causal_projection.as_ref(),
                    self.backend
                        .analysis_config()
                        .as_ref()
                        .map(|config| config.repo_config()),
                );
            return serde_json::from_str(&packet).ok();
        }
        let snapshot = snapshot?;
        let finding_id = args.get("finding_id").and_then(|v| v.as_str())?;
        let finding = snapshot.finding_by_id(finding_id)?;
        self.finding_context_packet(&snapshot, finding)
            .map(|packet| mark_packet_stale(packet, stale))
    }

    /// The context packet for one snapshot finding, shared by the
    /// `finding_id` route and the canonical-gap-id route of
    /// `ripr.collectContext`.
    fn finding_context_packet(
        &self,
        snapshot: &AnalysisSnapshot,
        finding: &crate::domain::Finding,
    ) -> Option<LSPAny> {
        let max_related_tests = self
            .backend
            .analysis_config()
            .map(|config| config.repo_config().reports().max_related_tests())
            .unwrap_or(crate::config::DEFAULT_CONTEXT_RELATED_TESTS);
        // #5994: this session's evidence came from the saved-worktree
        // analysis (staged and unstaged tracked edits), so the packet's
        // witness command must replay that diff source — the same override
        // the CLI context route applies (#4909). Without it the packet ships
        // a command that cannot see its own finding.
        let explain_command = self.backend.analysis_config().map(|config| {
            let input = config.check_input(&snapshot.root);
            crate::app::finding_navigation_with_worktree(&input, None, false, true)
                .explain_command(&finding.id)
        });
        // #8743: severity resolves through this session's repo config so the
        // packet stays wire-identical to the CLI route; without a loaded
        // config the class profile default applies, as in the DTO.
        let session_config = self.backend.analysis_config();
        let default_config;
        let config: &crate::config::RiprConfig = match session_config.as_ref() {
            Some(config) => config.repo_config(),
            None => {
                default_config = crate::config::RiprConfig::default();
                &default_config
            }
        };
        let rendered = crate::output::json::render_context_packet_with_explain_command(
            finding,
            max_related_tests,
            config,
            explain_command,
            &snapshot.root,
        );
        serde_json::from_str(&rendered).ok()
    }

    pub(super) fn collect_evidence_context_packet(&self, arguments: &[LSPAny]) -> Option<LSPAny> {
        let args = context_arguments(arguments)?;
        let snapshot = self.backend.latest_analysis.lock().ok()?.clone();
        let seam_id = args.get("seam_id").and_then(|v| v.as_str())?;
        let Some(snapshot) = snapshot.as_ref() else {
            return Some(self.stale_seam_evidence_response(
                args,
                "the workspace input changed and no current analysis snapshot is available",
            ));
        };
        if let Some(reason) = self.seam_command_stale_reason(args, snapshot) {
            return Some(self.stale_seam_evidence_response(args, reason));
        }
        let seam = snapshot.classified_seam_by_id(seam_id)?;
        let config = self.backend.analysis_config();
        Some(evidence_context_packet(
            snapshot,
            seam,
            config.as_ref().map(|config| config.repo_config()),
        ))
    }

    fn seam_command_stale_reason(
        &self,
        args: &serde_json::Map<String, serde_json::Value>,
        snapshot: &AnalysisSnapshot,
    ) -> Option<&'static str> {
        let health = self.backend.analysis_health_snapshot();
        let legacy_test_snapshot = health.snapshot_id.is_none()
            && health.attempt_id.is_none()
            && health.reason.is_none()
            && health.current_input_identity.is_none();
        // A same-input refresh that is merely queued or in flight does not
        // make the committed snapshot's evidence stale: the snapshot's
        // evidence describes exactly the input the running refresh is
        // re-deriving, so the copy serves current evidence instead of a
        // staleness disclosure (#7408 matrix — the save's debounced refresh
        // racing the context copy read the just-committed full-seam snapshot
        // as stale). Staleness stays for inputs that genuinely moved.
        let same_input_refresh_in_flight = matches!(
            health.state,
            AnalysisAttemptState::Queued | AnalysisAttemptState::Running
        ) && health.current_input_identity.is_some()
            && health.current_input_identity == snapshot.input_identity_id();
        if !same_input_refresh_in_flight
            && !legacy_test_snapshot
            && !health.allows_current_repairs()
        {
            return Some("analysis input is no longer current; refresh the workspace evidence");
        }
        if snapshot.seams_deferred {
            return Some(
                "the current deferred refresh does not retain the cited full spot evidence",
            );
        }
        let cited_identity = args
            .get("evidence_identity")
            .filter(|value| !value.is_null());
        if let Some(cited_identity) = cited_identity {
            if !AnalysisSnapshot::evidence_identities_match(
                Some(cited_identity),
                Some(&snapshot.evidence_identity()),
            ) {
                return Some("the cited spot evidence belongs to an older snapshot");
            }
        } else if !legacy_test_snapshot {
            return Some("the cited spot action has no evidence identity");
        }
        let seam_id = args.get("seam_id").and_then(|v| v.as_str());
        if seam_id.is_some_and(|id| snapshot.classified_seam_by_id(id).is_none()) {
            return Some("the cited spot is absent from the current full spot evidence");
        }
        None
    }

    fn stale_seam_evidence_response(
        &self,
        args: &serde_json::Map<String, serde_json::Value>,
        reason: &str,
    ) -> LSPAny {
        let snapshot = self
            .backend
            .latest_analysis
            .lock()
            .ok()
            .and_then(|value| value.clone());
        let health = self.backend.analysis_health_snapshot();
        let stale_evidence_identity = args
            .get("evidence_identity")
            .filter(|value| !value.is_null())
            .cloned()
            .unwrap_or_else(|| {
                serde_json::json!({
                    "seam_id": args.get("seam_id").and_then(|value| value.as_str()),
                })
            });
        serde_json::json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "kind": "lsp_seam_evidence",
            "status": "stale",
            "seam_id": args.get("seam_id").and_then(|value| value.as_str()),
            "stale_evidence_identity": stale_evidence_identity,
            "current_snapshot_id": snapshot
                .as_ref()
                .and_then(|value| value.refresh.snapshot_id.clone())
                .or(health.snapshot_id),
            "current_input_identity": snapshot
                .as_ref()
                .and_then(|value| value.input_identity_id())
                .or(health.current_input_identity),
            "invalidation_reason": reason,
            "recovery_route": REFRESH_COMMAND,
            "recovery_command": REFRESH_COMMAND,
            "limits_note": "Static editor evidence only; refresh before using gap context or repair guidance.",
        })
    }
}
