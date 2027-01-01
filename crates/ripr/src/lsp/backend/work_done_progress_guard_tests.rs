#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::refresh_orchestrator::RefreshCancellationGuard;
use super::*;
use crate::lsp::progress::ProgressEvent;
use tower_lsp_server::LspService;

/// Wrong-order control for #10033: the failure must be recorded (uncovered
/// save digests dropped) before the failure log is sent. The client
/// channel is bounded, so with an undrained socket the log send stays
/// pending; the digest must already be gone while it is pending. Under
/// the old order (log first) the digest would still match here.
#[test]
fn refresh_failure_drops_uncovered_save_digest_before_failure_log_is_sent() -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| format!("failed to start test runtime: {err}"))?;
    runtime.block_on(async {
        let (service, _socket) = LspService::new(|client| Backend::new(client, PathBuf::from(".")));
        let backend = service.inner();
        let uri = "file:///workspace/src/lib.rs"
            .parse::<Uri>()
            .map_err(|err| format!("uri: {err}"))?;
        RefreshOrchestrator::record_saved_content_digest_and_advance(
            backend,
            &uri,
            "d".to_string(),
        );
        if !backend.saved_content_digest_matches(&uri, "d") {
            return Err("precondition: digest recorded".to_string());
        }
        let decision = backend.refresh.scheduler.request(
            PathBuf::from("/workspace"),
            LspAnalysisConfig::default(),
            backend.workspace_revision(),
            0,
            RefreshScope::Interactive,
            RefreshReason::DidSave,
        );
        let RefreshDecision::Start(request) = &decision else {
            return Err(format!("expected Start decision, got {decision:?}"));
        };
        let request = request.as_ref().clone();

        // Saturate the bounded client channel without draining it, until
        // a send stays pending.
        let pending = Duration::from_millis(50);
        let mut saturated = false;
        for _ in 0..64 {
            let send = backend
                .client
                .log_message(tower_lsp_server::ls_types::MessageType::INFO, "fill");
            if tokio::time::timeout(pending, send).await.is_err() {
                saturated = true;
                break;
            }
        }
        if !saturated {
            return Err("precondition: client channel never backed up".to_string());
        }

        // The failure log now cannot complete. The report must have
        // dropped the digest before reaching it.
        let report = backend.report_refresh_failure_after(
            &request,
            "forced failure".to_string().into(),
            Duration::from_millis(1),
        );
        if tokio::time::timeout(pending, report).await.is_ok() {
            return Err("expected the failure log send to stay pending".to_string());
        }
        if backend.saved_content_digest_matches(&uri, "d") {
            return Err(
                "uncovered save digest remained while the failure log was pending".to_string(),
            );
        }
        Ok(())
    })
}

#[test]
fn dropped_refresh_guard_invalidates_only_uncovered_save_digests() -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| format!("failed to start test runtime: {err}"))?;
    runtime.block_on(async {
        let (service, _socket) = LspService::new(|client| Backend::new(client, PathBuf::from(".")));
        let backend = service.inner();
        let uri_of = |name: &str| {
            format!("file:///workspace/src/{name}.rs")
                .parse::<Uri>()
                .map_err(|err| format!("uri: {err}"))
        };
        let (covered_uri, uncovered_uri) = (uri_of("covered")?, uri_of("uncovered")?);

        // `covered` is saved and then covered by a published snapshot.
        RefreshOrchestrator::record_saved_content_digest_and_advance(
            backend,
            &covered_uri,
            "c".to_string(),
        );
        let first = backend.refresh.scheduler.request(
            PathBuf::from("/workspace"),
            LspAnalysisConfig::default(),
            backend.workspace_revision(),
            0,
            RefreshScope::Interactive,
            RefreshReason::DidSave,
        );
        let RefreshDecision::Start(first) = &first else {
            return Err(format!("expected Start decision, got {first:?}"));
        };
        let first = first.as_ref().clone();
        backend.record_health_outcome(&first, RefreshAttemptOutcome::Published);
        // `uncovered` is saved afterwards; the still-active refresh is aborted.
        RefreshOrchestrator::record_saved_content_digest_and_advance(
            backend,
            &uncovered_uri,
            "u".to_string(),
        );
        let held =
            |backend: &Backend| -> Vec<Uri> { backend.quarantine.saved_content_digest_uris() };
        if held(backend).len() != 2 {
            return Err("precondition: both digests recorded".to_string());
        }
        {
            let _guard = RefreshCancellationGuard::new(backend, first);
        }
        let remaining = held(backend);
        if remaining != vec![covered_uri] {
            return Err(format!(
                "aborted refresh must drop only the uncovered digest: {remaining:?}"
            ));
        }
        Ok(())
    })
}

#[test]
fn dropped_refresh_guard_ends_active_and_queued_progress_exactly_once() -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| format!("failed to start test runtime: {err}"))?;
    runtime.block_on(async {
        let (service, _socket) = LspService::new(|client| Backend::new(client, PathBuf::from(".")));
        let backend = service.inner();
        let sink = backend.install_progress_recorder();

        let first = backend.refresh.scheduler.request(
            PathBuf::from("/workspace"),
            LspAnalysisConfig::default(),
            1,
            0,
            RefreshScope::Interactive,
            RefreshReason::DidSave,
        );
        let RefreshDecision::Start(first) = &first else {
            return Err(format!("expected Start decision, got {first:?}"));
        };
        let first = first.as_ref().clone();
        backend
            .emit_recorded_progress_for_decision(&RefreshDecision::Start(Box::new(first.clone())))
            .await?;
        let second = backend.refresh.scheduler.request(
            PathBuf::from("/workspace"),
            LspAnalysisConfig::default(),
            2,
            0,
            RefreshScope::Interactive,
            RefreshReason::DidSave,
        );
        if !matches!(second, RefreshDecision::Queued { .. }) {
            return Err(format!("expected Queued decision, got {second:?}"));
        }
        backend.emit_recorded_progress_for_decision(&second).await?;

        // Dropping the armed guard simulates the refresh future being
        // cancelled mid-flight: it cancels the active and queued work and
        // must terminate both progress tokens.
        {
            let _guard = RefreshCancellationGuard::new(backend, first.clone());
        }
        // The end sends are spawned from Drop; let them run.
        for _ in 0..20 {
            tokio::task::yield_now().await;
            let ends = sink
                .events()
                .iter()
                .filter(|event| matches!(event, ProgressEvent::End { .. }))
                .count();
            if ends == 2 {
                break;
            }
        }

        let events = sink.events();
        let ends: Vec<(String, String)> = events
            .iter()
            .filter_map(|event| match event {
                ProgressEvent::End { token, message } => Some((token.clone(), message.clone())),
                _ => None,
            })
            .collect();
        let expected = vec![
            (
                "ripr-analysis-1".to_string(),
                "analysis cancelled".to_string(),
            ),
            (
                "ripr-analysis-2".to_string(),
                "analysis cancelled".to_string(),
            ),
        ];
        if ends != expected {
            return Err(format!(
                "guard drop must cancel both tokens exactly once: {ends:?} in {events:?}"
            ));
        }
        // The guard cancellation path is terminal: a later loop-style end
        // for the same generations must be a no-op.
        backend
            .end_progress_for_attempt(&first, RefreshAttemptOutcome::Cancelled)
            .await;
        let ends_after: usize = sink
            .events()
            .iter()
            .filter(|event| matches!(event, ProgressEvent::End { .. }))
            .count();
        if ends_after != 2 {
            return Err("terminal end must stay exactly-once after guard drop".to_string());
        }
        Ok(())
    })
}

#[test]
fn dropped_refresh_guard_marks_retained_lenses_stale() -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| format!("failed to start test runtime: {err}"))?;
    runtime.block_on(async {
        use crate::lsp::lens::lens_view_identity;
        use crate::lsp::state::{AnalysisSnapshot, HarnessFactsOnSnapshot, RefreshMetadata};
        use std::collections::BTreeMap;
        use std::path::PathBuf;
        use std::sync::Arc;

        let (service, _socket) = LspService::new(|client| Backend::new(client, PathBuf::from(".")));
        let backend = service.inner();
        backend.initialize_test_workspace_root();
        *backend
            .code_lens_refresh_support
            .lock()
            .map_err(|error| format!("refresh support lock poisoned: {error}"))? = true;
        let snapshot_id = "snapshot:cancelled-guard-stale".to_string();
        let snapshot = AnalysisSnapshot {
            root: PathBuf::from("/workspace"),
            rust_consumed_sources: Default::default(),
            input_identity: None,
            base: Some("main".to_string()),
            mode: crate::app::Mode::Draft,
            refresh: RefreshMetadata {
                snapshot_id: Some(snapshot_id.clone()),
                ..RefreshMetadata::default()
            },
            findings: Vec::new(),
            analysis_outcome: None,
            diagnostic_profile: LspAnalysisConfig::default().diagnostic_profile,
            classified_seams: Vec::new(),
            repair_card_candidate_seams: None,
            gap_artifacts: Vec::new(),
            gap_artifact_rejections: Vec::new(),
            harness_facts: HarnessFactsOnSnapshot::NotRegistered,
            diagnostics_by_uri: BTreeMap::new().into(),
            diagnostic_uri_index: None,
            delivery_selection: None,
            seams_deferred: false,
            seam_inventory_on_full_refresh: false,
            partial_scope: None,
            component_outcomes: Vec::new(),
            out_of_scope_test_file_findings: 0,
            owner_opt_out_findings: 0,
            unavailable_adapter: crate::lsp::state::UnavailableAdapterCoverage::default(),
            untracked_routed_paths: Vec::new(),
            open_untracked_paths: Default::default(),
            language_view: None,
            rust_diagnostic_origins: Default::default(),
            start_here: None,
        };
        let retained = Arc::new(snapshot);
        *backend
            .latest_analysis
            .lock()
            .map_err(|error| format!("latest analysis lock poisoned: {error}"))? =
            Some(Arc::clone(&retained));
        let decision = backend.refresh.scheduler.request(
            PathBuf::from("/workspace"),
            LspAnalysisConfig::default(),
            1,
            0,
            RefreshScope::Interactive,
            RefreshReason::DidSave,
        );
        let RefreshDecision::Start(request) = &decision else {
            return Err(format!("expected Start decision, got {decision:?}"));
        };
        {
            let _guard = RefreshCancellationGuard::new(backend, request.as_ref().clone());
        }
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
        let marked = backend.retained_lens_stale_snapshot_id_for_test();
        if marked.as_deref() != Some(snapshot_id.as_str()) {
            return Err(format!(
                "cancelled refresh must mark retained lenses stale: expected {snapshot_id:?}, got {marked:?}"
            ));
        }
        let current = lens_view_identity(&retained);
        if backend.last_requested_lens_view_identity() != Some(current.clone().into_stale()) {
            return Err("the stale lens view must be the last one noted".to_string());
        }
        if !backend.note_lens_view_for_refresh(current) {
            return Err("a current view after the stale one must count as a change".to_string());
        }
        Ok(())
    })
}

#[test]
fn deadline_expiry_drops_refresh_with_named_outcome_and_one_progress_end() -> Result<(), String> {
    // #1972: a test-armed token stands in for the physical deadline timer
    // (a real millisecond-overrun through the full loop needs a selected
    // workspace-root authority, which no backend test drives today). The
    // terminal chain is pinned end to end: named outcome, distinct
    // progress-end message, exactly-once end, idle scheduler.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| format!("failed to start test runtime: {err}"))?;
    runtime.block_on(async {
        let (service, _socket) = LspService::new(|client| Backend::new(client, PathBuf::from(".")));
        let backend = service.inner();
        let sink = backend.install_progress_recorder();

        let decision = backend.refresh.scheduler.request(
            PathBuf::from("/workspace"),
            LspAnalysisConfig::default(),
            1,
            0,
            RefreshScope::Interactive,
            RefreshReason::DidSave,
        );
        let RefreshDecision::Start(request) = &decision else {
            return Err(format!("expected Start decision, got {decision:?}"));
        };
        let request = request.as_ref().clone();
        backend
            .emit_recorded_progress_for_decision(&decision)
            .await?;

        // The deadline timer fired: the attempt token carries the named
        // DeadlineExceeded kind.
        if !request
            .cancellation
            .cancel(AnalysisAbortKind::DeadlineExceeded)
        {
            return Err("deadline cancel must win on a fresh attempt token".to_string());
        }
        let outcome = cancellation_outcome(&request);
        if outcome != RefreshAttemptOutcome::DeadlineExceeded {
            return Err(format!(
                "expiry must produce the named DeadlineExceeded outcome, got {outcome:?}"
            ));
        }
        if outcome.as_str() != "deadline_exceeded" {
            return Err(format!(
                "the outcome must be named deadline_exceeded, got {}",
                outcome.as_str()
            ));
        }

        backend.end_progress_for_attempt(&request, outcome).await;
        for _ in 0..20 {
            tokio::task::yield_now().await;
            if sink
                .events()
                .iter()
                .any(|event| matches!(event, ProgressEvent::End { .. }))
            {
                break;
            }
        }
        let ends: Vec<String> = sink
            .events()
            .iter()
            .filter_map(|event| match event {
                ProgressEvent::End { message, .. } => Some(message.clone()),
                _ => None,
            })
            .collect();
        if ends != vec!["analysis deadline exceeded".to_string()] {
            return Err(format!(
                "expiry must end progress exactly once with the deadline message: {ends:?}"
            ));
        }
        // Exactly-once: a repeated terminal end for the same attempt is a no-op.
        backend.end_progress_for_attempt(&request, outcome).await;
        let ends_after = sink
            .events()
            .iter()
            .filter(|event| matches!(event, ProgressEvent::End { .. }))
            .count();
        if ends_after != 1 {
            return Err("deadline end must stay exactly-once".to_string());
        }

        // Fail-closed drop: finishing the attempt frees the scheduler, so
        // the next request starts instead of queueing behind the corpse.
        if backend.refresh.scheduler.finish(&request, false).is_some() {
            return Err("no pending request should follow the dropped attempt".to_string());
        }
        let next = backend.refresh.scheduler.request(
            PathBuf::from("/workspace"),
            LspAnalysisConfig::default(),
            2,
            0,
            RefreshScope::Interactive,
            RefreshReason::DidSave,
        );
        if !matches!(next, RefreshDecision::Start(_)) {
            return Err(format!(
                "scheduler must be idle after the dropped attempt, got {next:?}"
            ));
        }
        Ok(())
    })
}

/// A client can cancel `ripr.refresh` while its first status is still being
/// sent. The scheduler must be free afterwards, or every later refresh waits
/// behind an attempt that never runs.
#[test]
fn a_refresh_dropped_before_its_first_status_is_sent_frees_the_scheduler() -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| format!("failed to start test runtime: {err}"))?;
    runtime.block_on(async {
        let (service, _socket) = LspService::new(|client| Backend::new(client, PathBuf::from(".")));
        let backend = service.inner();
        let request = |revision| {
            backend.refresh.scheduler.request(
                PathBuf::from("/workspace"),
                LspAnalysisConfig::default(),
                revision,
                0,
                RefreshScope::Interactive,
                RefreshReason::DidSave,
            )
        };
        let decision = request(1);
        if !matches!(decision, RefreshDecision::Start(_)) {
            return Err(format!("expected Start decision, got {decision:?}"));
        }

        // Fill the client channel without draining it, so the status send
        // stays pending.
        let pending = Duration::from_millis(50);
        let mut saturated = false;
        for _ in 0..64 {
            let send = backend
                .client
                .log_message(tower_lsp_server::ls_types::MessageType::INFO, "fill");
            if tokio::time::timeout(pending, send).await.is_err() {
                saturated = true;
                break;
            }
        }
        if !saturated {
            return Err("precondition: client channel never backed up".to_string());
        }
        // The timeout drops the refresh, as `$/cancelRequest` does.
        let drive = backend.refresh.drive(backend, decision);
        if tokio::time::timeout(pending, drive).await.is_ok() {
            return Err("precondition: the refresh must still be waiting".to_string());
        }

        let next = request(2);
        if !matches!(next, RefreshDecision::Start(_)) {
            return Err(format!("the next refresh must start, got {next:?}"));
        }
        Ok(())
    })
}
