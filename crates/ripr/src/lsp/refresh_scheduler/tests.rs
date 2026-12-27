#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::*;

fn config() -> LspAnalysisConfig {
    LspAnalysisConfig::default()
}

fn request(scheduler: &RefreshScheduler, revision: u64, scope: RefreshScope) -> RefreshDecision {
    scheduler.request(
        PathBuf::from("/workspace"),
        config(),
        revision,
        0,
        scope,
        RefreshReason::DidSave,
    )
}

#[test]
fn keeps_one_active_and_one_latest_pending_request() -> Result<(), String> {
    let scheduler = RefreshScheduler::default();
    let RefreshDecision::Start(active) = request(&scheduler, 1, RefreshScope::Interactive) else {
        return Err("first request should start".to_string());
    };
    let active = *active;
    for revision in 2..=10 {
        if !matches!(
            request(&scheduler, revision, RefreshScope::Interactive),
            RefreshDecision::Queued { .. }
        ) {
            return Err("new input should replace the pending request".to_string());
        }
    }

    let Some(next) = scheduler.finish(&active, false) else {
        return Err("pending request should become active".to_string());
    };
    if next.workspace_revision != 10 {
        return Err("pending request should be the newest input".to_string());
    }
    if scheduler.finish(&next, true).is_some() {
        return Err("no request should remain after the pending request".to_string());
    }
    Ok(())
}

#[test]
fn same_input_interactive_arriving_while_full_is_active_is_deduplicated() -> Result<(), String> {
    let scheduler = RefreshScheduler::default();
    let RefreshDecision::Start(full) = request(&scheduler, 2, RefreshScope::Full) else {
        return Err("full request should start".to_string());
    };
    let full = *full;
    // The save's debounced interactive request for the same input is
    // absorbed by the running full refresh (scope-covered identities
    // match): the full's evidence already covers that input.
    if request(&scheduler, 2, RefreshScope::Interactive) != RefreshDecision::Deduplicated {
        return Err("same-input interactive request should be absorbed".to_string());
    }

    // When the full refresh publishes, nothing superseded it: the
    // scheduler is idle with the full recorded as completed.
    if scheduler.finish(&full, true).is_some() {
        return Err("no request should remain after the absorbed request".to_string());
    }
    Ok(())
}

#[test]
fn same_revision_interactive_after_published_full_is_absorbed() -> Result<(), String> {
    // The reachable supersession case: the save's debounced interactive
    // request arrives after the explicit full published, and its identity
    // differs from the full's only in retained-layer bookkeeping (the
    // workspace/configuration pull moves the session settings from the
    // initialization layer into the pulled layer without changing the
    // effective values). Running it would supersede the fresh full-seam
    // snapshot with deferred evidence for the SAME saved-workspace input.
    let scheduler = RefreshScheduler::default();
    // Pre-pull configuration: the initialization layer retains the
    // session overrides.
    let mut pre_pull = config();
    pre_pull.session_options = Some(serde_json::json!({
        "baseRef": "",
        "checkMode": "draft",
        "includeUnchangedTests": true
    }));
    // Post-pull configuration: the pull absorbed every initialization
    // key, so the initialization layer empties and the pulled layer
    // retains the same effective values.
    let mut post_pull = config();
    post_pull.session_options = None;
    post_pull.pulled_options = Some(serde_json::json!({
        "baseRef": "",
        "checkMode": "draft",
        "includeUnchangedTests": true,
        "diagnosticProfile": "full"
    }));

    let root = PathBuf::from("/workspace");
    let RefreshDecision::Start(full) = scheduler.request(
        root.clone(),
        pre_pull.clone(),
        2,
        0,
        RefreshScope::Full,
        RefreshReason::ExplicitRefresh,
    ) else {
        return Err("full request should start".to_string());
    };
    let full = *full;
    if scheduler.finish(&full, true).is_some() {
        return Err("no request should remain after the full".to_string());
    }

    // The post-pull interactive request for the same revision is
    // absorbed: its effective analysis settings and resolved base match
    // the published full, so the full-seam evidence stays current.
    if scheduler.request(
        root,
        post_pull,
        2,
        0,
        RefreshScope::Interactive,
        RefreshReason::DidSave,
    ) != RefreshDecision::Deduplicated
    {
        return Err(
            "same-revision interactive after a published full should be absorbed".to_string(),
        );
    }
    Ok(())
}

#[test]
fn deduplicates_same_input_and_full_scope_covers_interactive_scope() -> Result<(), String> {
    let scheduler = RefreshScheduler::default();
    let RefreshDecision::Start(active) = request(&scheduler, 1, RefreshScope::Full) else {
        return Err("full request should start".to_string());
    };
    let active = *active;
    if request(&scheduler, 1, RefreshScope::Interactive) != RefreshDecision::Deduplicated {
        return Err("interactive request should be covered by active full request".to_string());
    }
    if scheduler.finish(&active, true).is_some() {
        return Err("no request should remain after the active request".to_string());
    }
    if request(&scheduler, 1, RefreshScope::Interactive) != RefreshDecision::Deduplicated {
        return Err("completed full request should cover interactive retry".to_string());
    }
    Ok(())
}

#[test]
fn watched_input_refresh_bypasses_dedup_of_an_unchanged_input_identity() -> Result<(), String> {
    // #4896: a rewritten gap ledger or a moved `.git/HEAD` leaves the
    // refresh input identity unchanged, so the watched-input refresh must
    // not be absorbed by the completed request for that same identity.
    let scheduler = RefreshScheduler::default();
    let RefreshDecision::Start(active) = request(&scheduler, 1, RefreshScope::Interactive) else {
        return Err("first request should start".to_string());
    };
    if scheduler.finish(&active, true).is_some() {
        return Err("no request should remain after the active request".to_string());
    }
    if request(&scheduler, 1, RefreshScope::Interactive) != RefreshDecision::Deduplicated {
        return Err("an unchanged saved input must stay deduplicated".to_string());
    }
    let watched = scheduler.request(
        PathBuf::from("/workspace"),
        config(),
        1,
        0,
        RefreshScope::Interactive,
        RefreshReason::WatchedInput,
    );
    let RefreshDecision::Start(watched) = watched else {
        return Err(format!(
            "watched input must start a refresh, got {watched:?}"
        ));
    };
    if watched.reason.as_str() != "watched_input" {
        return Err("watched-input request must carry its own reason".to_string());
    }
    if scheduler.telemetry().watched_input_requests != 1 {
        return Err("watched-input requests must be counted".to_string());
    }
    Ok(())
}

#[test]
fn full_request_is_not_downgraded_by_new_interactive_input() -> Result<(), String> {
    let scheduler = RefreshScheduler::default();
    let RefreshDecision::Start(active) = request(&scheduler, 1, RefreshScope::Full) else {
        return Err("full request should start".to_string());
    };
    let active = *active;
    let RefreshDecision::Queued { .. } = request(&scheduler, 2, RefreshScope::Interactive) else {
        return Err("new saved input should remain pending".to_string());
    };
    if active.cancellation.checkpoint().is_err() {
        return Err("interactive input must not cancel an explicit full refresh".to_string());
    }
    let Some(next) = scheduler.finish(&active, false) else {
        return Err("pending request should become active".to_string());
    };
    if next.scope != RefreshScope::Interactive || next.workspace_revision != 2 {
        return Err("newest saved input should retain its interactive scope".to_string());
    }
    Ok(())
}

#[test]
fn shutdown_invalidates_active_and_drops_pending_work() -> Result<(), String> {
    let scheduler = RefreshScheduler::default();
    let RefreshDecision::Start(active) = request(&scheduler, 1, RefreshScope::Interactive) else {
        return Err("request should start".to_string());
    };
    let active = *active;
    if !matches!(
        request(&scheduler, 2, RefreshScope::Full),
        RefreshDecision::Queued { .. }
    ) {
        return Err("new request should be pending".to_string());
    }
    scheduler.stop();
    if scheduler.is_current_generation(active.generation) {
        return Err("shutdown should invalidate active work".to_string());
    }
    if scheduler.finish(&active, true).is_some() {
        return Err("shutdown should drop pending work".to_string());
    }
    if request(&scheduler, 3, RefreshScope::Interactive) != RefreshDecision::Stopped {
        return Err("shutdown should reject new work".to_string());
    }
    Ok(())
}

#[test]
fn cancellation_clears_active_and_pending_work() -> Result<(), String> {
    let scheduler = RefreshScheduler::default();
    let RefreshDecision::Start(active) = request(&scheduler, 1, RefreshScope::Interactive) else {
        return Err("request should start".to_string());
    };
    let active = *active;
    if !matches!(
        request(&scheduler, 2, RefreshScope::Interactive),
        RefreshDecision::Queued { .. }
    ) {
        return Err("new request should be pending".to_string());
    }
    if !scheduler.cancel(&active) || !scheduler.is_idle() {
        return Err("cancellation should clear active and pending work".to_string());
    }
    if !matches!(
        request(&scheduler, 3, RefreshScope::Interactive),
        RefreshDecision::Start(_)
    ) {
        return Err("a later request should be able to start".to_string());
    }
    if !active.cancellation.checkpoint().is_err_and(|error| {
        matches!(
            error.kind,
            AnalysisAbortKind::Cancelled | AnalysisAbortKind::Superseded
        )
    }) {
        return Err("cancellation should signal the active token".to_string());
    }
    Ok(())
}

#[test]
fn cancelled_blocking_analysis_cannot_overlap_the_next_analysis() -> Result<(), String> {
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    let scheduler = RefreshScheduler::default();
    let gate = scheduler.execution_gate();
    let first_token = AnalysisCancellationToken::new();
    let second_token = AnalysisCancellationToken::new();
    let counters = Arc::new(Mutex::new((0usize, 0usize)));
    let (first_started_tx, first_started_rx) = mpsc::channel();
    let (first_release_tx, first_release_rx) = mpsc::channel();
    let (first_cancelled_tx, first_cancelled_rx) = mpsc::channel();
    let (second_started_tx, second_started_rx) = mpsc::channel();

    let first_counters = Arc::clone(&counters);
    let first_gate = Arc::clone(&gate);
    let first_thread_token = first_token.clone();
    let first_thread = thread::spawn(move || -> Result<(), String> {
        let _execution = first_gate
            .lock()
            .map_err(|error| format!("first execution gate poisoned: {error}"))?;
        {
            let mut counts = first_counters
                .lock()
                .map_err(|error| format!("first counter poisoned: {error}"))?;
            counts.0 += 1;
            counts.1 = counts.1.max(counts.0);
        }
        first_started_tx
            .send(())
            .map_err(|error| format!("first start signal failed: {error}"))?;
        first_release_rx
            .recv()
            .map_err(|error| format!("first release signal failed: {error}"))?;
        let cancelled = first_thread_token.checkpoint().is_err();
        first_cancelled_tx
            .send(cancelled)
            .map_err(|error| format!("first cancellation signal failed: {error}"))?;
        let mut counts = first_counters
            .lock()
            .map_err(|error| format!("first counter poisoned on exit: {error}"))?;
        counts.0 -= 1;
        Ok(())
    });

    first_started_rx
        .recv()
        .map_err(|error| format!("first analysis did not start: {error}"))?;
    if !first_token.cancel(AnalysisAbortKind::Superseded) {
        return Err("first analysis should accept supersession".to_string());
    }

    let second_counters = Arc::clone(&counters);
    let second_gate = Arc::clone(&gate);
    let second_thread = thread::spawn(move || -> Result<(), String> {
        let _execution = second_gate
            .lock()
            .map_err(|error| format!("second execution gate poisoned: {error}"))?;
        {
            let mut counts = second_counters
                .lock()
                .map_err(|error| format!("second counter poisoned: {error}"))?;
            counts.0 += 1;
            counts.1 = counts.1.max(counts.0);
        }
        second_started_tx
            .send(())
            .map_err(|error| format!("second start signal failed: {error}"))?;
        let mut counts = second_counters
            .lock()
            .map_err(|error| format!("second counter poisoned on exit: {error}"))?;
        counts.0 -= 1;
        let _ = second_token;
        Ok(())
    });

    if second_started_rx
        .recv_timeout(Duration::from_millis(50))
        .is_ok()
    {
        return Err("second analysis overlapped the cancelled analysis".to_string());
    }
    first_release_tx
        .send(())
        .map_err(|error| format!("failed to release first analysis: {error}"))?;
    if !first_cancelled_rx
        .recv_timeout(Duration::from_secs(1))
        .map_err(|error| format!("first analysis did not observe cancellation: {error}"))?
    {
        return Err("first analysis should observe supersession".to_string());
    }
    second_started_rx
        .recv_timeout(Duration::from_secs(1))
        .map_err(|error| format!("second analysis did not start after release: {error}"))?;
    first_thread
        .join()
        .map_err(|error| format!("first analysis thread panicked: {error:?}"))??;
    second_thread
        .join()
        .map_err(|error| format!("second analysis thread panicked: {error:?}"))??;

    let max_executing = counters
        .lock()
        .map_err(|error| format!("final counter poisoned: {error}"))?
        .1;
    if max_executing != 1 {
        return Err(format!(
            "expected one executing analysis, saw {max_executing}"
        ));
    }
    Ok(())
}

#[test]
fn telemetry_keeps_request_and_attempt_denominators_separate() -> Result<(), String> {
    let scheduler = RefreshScheduler::default();
    let RefreshDecision::Start(active) = request(&scheduler, 1, RefreshScope::Interactive) else {
        return Err("first request should start".to_string());
    };
    let active = *active;
    let RefreshDecision::Queued { .. } = request(&scheduler, 2, RefreshScope::Interactive) else {
        return Err("second request should be coalesced".to_string());
    };
    scheduler.record_attempt_outcome(
        RefreshAttemptOutcome::Superseded,
        std::time::Duration::from_millis(7),
    );
    let Some(next) = scheduler.finish(&active, false) else {
        return Err("latest request should become active".to_string());
    };
    scheduler.record_attempt_outcome(
        RefreshAttemptOutcome::Published,
        std::time::Duration::from_millis(2),
    );
    if scheduler.finish(&next, true).is_some() {
        return Err("no request should remain after publication".to_string());
    }

    let telemetry = scheduler.telemetry();
    if telemetry.did_save_requests != 2
        || telemetry.analyses_started != 2
        || telemetry.requests_coalesced != 1
        || telemetry.completed_but_superseded != 1
        || telemetry.snapshots_published != 1
        || telemetry.pending_queue_high_water != 1
        || telemetry.latest_save_to_snapshot_ms.is_none()
        || telemetry.last_superseded_attempt_ms != Some(7)
    {
        return Err(format!("unexpected telemetry: {telemetry:?}"));
    }
    Ok(())
}

fn git_repo_root(tag: &str) -> Result<crate::lsp::tests::TempLspRoot, String> {
    let root = crate::lsp::tests::unique_lsp_test_root(tag)?;
    crate::lsp::tests::run_lsp_scope_git(root.path(), &["init"])?;
    crate::lsp::tests::run_lsp_scope_git(
        root.path(),
        &["config", "user.email", "ripr@example.invalid"],
    )?;
    crate::lsp::tests::run_lsp_scope_git(root.path(), &["config", "user.name", "RIPR Test"])?;
    std::fs::write(
        root.path().join("lib.rs"),
        "pub fn gate() -> bool {\n    true\n}\n",
    )
    .map_err(|error| format!("write fixture: {error}"))?;
    crate::lsp::tests::run_lsp_scope_git(root.path(), &["add", "lib.rs"])?;
    crate::lsp::tests::run_lsp_scope_git(root.path(), &["commit", "-m", "base"])?;
    Ok(root)
}

fn git_config(base: Option<&str>) -> LspAnalysisConfig {
    let mut config = config();
    config.base_ref = base.map(str::to_string);
    config
}

fn commit_change(root: &std::path::Path, message: &str) -> Result<(), String> {
    std::fs::write(
        root.join("lib.rs"),
        "pub fn gate() -> bool {\n    false\n}\n",
    )
    .map_err(|error| format!("write change: {error}"))?;
    crate::lsp::tests::run_lsp_scope_git(root, &["add", "lib.rs"])?;
    crate::lsp::tests::run_lsp_scope_git(root, &["commit", "-m", message])
}

#[test]
fn accepted_refresh_resolves_git_inputs_once_and_shares_one_record() -> Result<(), String> {
    let root = git_repo_root("scheduler-git-once")?;
    let scheduler = RefreshScheduler::default();
    let RefreshDecision::Start(active) = scheduler.request(
        root.path().to_path_buf(),
        git_config(Some("HEAD")),
        1,
        0,
        RefreshScope::Interactive,
        RefreshReason::DidSave,
    ) else {
        return Err("first request should start".to_string());
    };
    if active.git_inputs.resolution() != super::super::git_inputs::GitInputResolution::Resolved {
        return Err("fixture base must resolve".to_string());
    }
    // The input identity consumes the same record: identical SHA, no
    // second resolution.
    if active.input_identity.resolved_base.as_deref() != active.git_inputs.resolved_base() {
        return Err("identity must consume the request's one resolved base".to_string());
    }
    if scheduler.telemetry().git_input_resolutions != 1 {
        return Err("one accepted refresh must resolve Git inputs once".to_string());
    }
    // An equivalent in-episode request deduplicates without a fresh probe.
    let deduplicated = scheduler.request(
        root.path().to_path_buf(),
        git_config(Some("HEAD")),
        1,
        0,
        RefreshScope::Interactive,
        RefreshReason::DidSave,
    );
    if deduplicated != RefreshDecision::Deduplicated {
        return Err("equivalent in-episode request should deduplicate".to_string());
    }
    if scheduler.telemetry().git_input_resolutions != 1 {
        return Err("deduplicated request must not re-resolve Git inputs".to_string());
    }
    Ok(())
}

#[test]
fn default_base_refresh_resolves_once_and_carries_the_loader_default_sha() -> Result<(), String> {
    // #2261 (RIPR-SPEC-0142 amendment): a default-base workspace
    // resolves the loader's default base exactly once per accepted
    // refresh, and the identity consumes that one record.
    let root = git_repo_root("scheduler-git-default-once")?;
    // Pin the default branch name so the loader's default-base fallback
    // resolves deterministically regardless of host git defaults.
    crate::lsp::tests::run_lsp_scope_git(root.path(), &["branch", "-M", "main"])?;
    let scheduler = RefreshScheduler::default();
    let RefreshDecision::Start(active) = scheduler.request(
        root.path().to_path_buf(),
        git_config(None),
        1,
        0,
        RefreshScope::Interactive,
        RefreshReason::DidSave,
    ) else {
        return Err("first request should start".to_string());
    };
    if active.git_inputs.resolution() != super::super::git_inputs::GitInputResolution::LoaderDefault
    {
        return Err("unrequested base must record the loader-default state".to_string());
    }
    let sha = active
        .git_inputs
        .resolved_base()
        .ok_or_else(|| "loader-default resolution must produce a SHA".to_string())?;
    let (_base, expected) = crate::analysis::resolve_default_base_commit(root.path(), None)
        .map_err(|error| format!("fixture default base must resolve: {error}"))?;
    if sha != expected {
        return Err(format!(
            "resolved base {sha} != loader default-base commit {expected}"
        ));
    }
    if active.input_identity.resolved_base.as_deref() != Some(sha) {
        return Err("identity must consume the request's one resolved base".to_string());
    }
    if scheduler.telemetry().git_input_resolutions != 1 {
        return Err("one accepted refresh must resolve Git inputs once".to_string());
    }
    Ok(())
}

#[test]
fn default_base_dedup_shares_one_resolution_and_a_moved_default_base_invalidates()
-> Result<(), String> {
    // #2261 (RIPR-SPEC-0142 amendment): two default-base refreshes over
    // the same commit share one in-episode resolution, and a moved
    // default base changes the resolved SHA, defeats dedup, and forces
    // a fresh resolution — the same authority as the explicit-base path.
    let root = git_repo_root("scheduler-git-default-move")?;
    crate::lsp::tests::run_lsp_scope_git(root.path(), &["branch", "-M", "main"])?;
    let scheduler = RefreshScheduler::default();
    let RefreshDecision::Start(active) = scheduler.request(
        root.path().to_path_buf(),
        git_config(None),
        1,
        0,
        RefreshScope::Interactive,
        RefreshReason::DidSave,
    ) else {
        return Err("first request should start".to_string());
    };
    let first_sha = active
        .git_inputs
        .resolved_base()
        .map(str::to_string)
        .ok_or_else(|| "first resolution must produce a SHA".to_string())?;
    // An equivalent in-episode request deduplicates without a fresh probe.
    let deduplicated = scheduler.request(
        root.path().to_path_buf(),
        git_config(None),
        1,
        0,
        RefreshScope::Interactive,
        RefreshReason::DidSave,
    );
    if deduplicated != RefreshDecision::Deduplicated {
        return Err("equivalent in-episode request should deduplicate".to_string());
    }
    if scheduler.telemetry().git_input_resolutions != 1 {
        return Err("deduplicated request must not re-resolve Git inputs".to_string());
    }
    if scheduler.finish(&active, true).is_some() {
        return Err("no request should remain".to_string());
    }
    // Same-SHA post-episode request: fresh resolution, identical
    // identity, deduplicated against the completed refresh.
    let repeat = scheduler.request(
        root.path().to_path_buf(),
        git_config(None),
        1,
        0,
        RefreshScope::Interactive,
        RefreshReason::DidSave,
    );
    if repeat != RefreshDecision::Deduplicated {
        return Err("unchanged post-episode request should deduplicate".to_string());
    }
    if scheduler.telemetry().git_input_resolutions != 2 {
        return Err("post-episode request must resolve fresh".to_string());
    }
    // Move the default base: the next post-episode request must observe
    // the new commit and must not deduplicate against the stale identity.
    commit_change(root.path(), "move default base")?;
    let after_move = scheduler.request(
        root.path().to_path_buf(),
        git_config(None),
        1,
        0,
        RefreshScope::Interactive,
        RefreshReason::DidSave,
    );
    let RefreshDecision::Start(moved) = after_move else {
        return Err("moved default base must invalidate reuse".to_string());
    };
    let moved_sha = moved
        .git_inputs
        .resolved_base()
        .map(str::to_string)
        .ok_or_else(|| "moved resolution must produce a SHA".to_string())?;
    if moved_sha == first_sha {
        return Err("moved default base must resolve to the new commit".to_string());
    }
    if scheduler.telemetry().git_input_resolutions != 3 {
        return Err("moved default base must force a fresh resolution".to_string());
    }
    Ok(())
}

#[test]
fn post_episode_request_resolves_fresh_and_observes_base_ref_movement() -> Result<(), String> {
    let root = git_repo_root("scheduler-git-move")?;
    let scheduler = RefreshScheduler::default();
    let RefreshDecision::Start(active) = scheduler.request(
        root.path().to_path_buf(),
        git_config(Some("HEAD")),
        1,
        0,
        RefreshScope::Interactive,
        RefreshReason::DidSave,
    ) else {
        return Err("first request should start".to_string());
    };
    let first_sha = active
        .git_inputs
        .resolved_base()
        .map(str::to_string)
        .ok_or_else(|| "first resolution must produce a SHA".to_string())?;
    if scheduler.finish(&active, true).is_some() {
        return Err("no request should remain".to_string());
    }
    // Equivalent post-episode request: fresh resolution, same identity,
    // deduplicated against the completed refresh.
    let repeat = scheduler.request(
        root.path().to_path_buf(),
        git_config(Some("HEAD")),
        1,
        0,
        RefreshScope::Interactive,
        RefreshReason::DidSave,
    );
    if repeat != RefreshDecision::Deduplicated {
        return Err("unchanged post-episode request should deduplicate".to_string());
    }
    if scheduler.telemetry().git_input_resolutions != 2 {
        return Err("post-episode request must resolve fresh".to_string());
    }
    // Move the base ref: the next post-episode request must observe the
    // new commit and must not deduplicate against the stale identity.
    commit_change(root.path(), "move base")?;
    let after_move = scheduler.request(
        root.path().to_path_buf(),
        git_config(Some("HEAD")),
        1,
        0,
        RefreshScope::Interactive,
        RefreshReason::DidSave,
    );
    let RefreshDecision::Start(moved) = after_move else {
        return Err("moved base ref must invalidate reuse".to_string());
    };
    let moved_sha = moved
        .git_inputs
        .resolved_base()
        .map(str::to_string)
        .ok_or_else(|| "moved resolution must produce a SHA".to_string())?;
    if moved_sha == first_sha {
        return Err("moved base ref must resolve to the new commit".to_string());
    }
    Ok(())
}

#[test]
fn explicit_refresh_always_resolves_against_the_live_repository() -> Result<(), String> {
    let root = git_repo_root("scheduler-git-explicit")?;
    let scheduler = RefreshScheduler::default();
    let RefreshDecision::Start(_) = scheduler.request(
        root.path().to_path_buf(),
        git_config(Some("HEAD")),
        1,
        0,
        RefreshScope::Full,
        RefreshReason::ExplicitRefresh,
    ) else {
        return Err("explicit refresh should start".to_string());
    };
    let queued = scheduler.request(
        root.path().to_path_buf(),
        git_config(Some("HEAD")),
        1,
        0,
        RefreshScope::Full,
        RefreshReason::ExplicitRefresh,
    );
    if !matches!(queued, RefreshDecision::Queued { .. }) {
        return Err("explicit refresh bypasses dedup and queues".to_string());
    }
    if scheduler.telemetry().git_input_resolutions != 2 {
        return Err("every explicit refresh resolves fresh".to_string());
    }
    Ok(())
}

#[test]
fn base_configuration_change_is_not_governed_by_the_episode_record() -> Result<(), String> {
    let root = git_repo_root("scheduler-git-base-change")?;
    commit_change(root.path(), "second commit")?;
    let scheduler = RefreshScheduler::default();
    let RefreshDecision::Start(active) = scheduler.request(
        root.path().to_path_buf(),
        git_config(Some("HEAD")),
        1,
        0,
        RefreshScope::Interactive,
        RefreshReason::DidSave,
    ) else {
        return Err("first request should start".to_string());
    };
    let queued = scheduler.request(
        root.path().to_path_buf(),
        git_config(Some("HEAD~1")),
        1,
        0,
        RefreshScope::Interactive,
        RefreshReason::ConfigReload,
    );
    let RefreshDecision::Queued { generation, .. } = queued else {
        return Err("changed base configuration should queue new work".to_string());
    };
    if scheduler.telemetry().git_input_resolutions != 2 {
        return Err("changed requested base must resolve fresh".to_string());
    }
    let Some(pending) = scheduler.pending_request(generation) else {
        return Err("queued request should be inspectable".to_string());
    };
    // Concurrent queued requests cannot mix Git input records: each
    // request carries the record resolved for its own inputs.
    if pending.git_inputs.requested_base() != Some("HEAD~1")
        || active.git_inputs.requested_base() != Some("HEAD")
    {
        return Err("each request must carry its own Git input record".to_string());
    }
    if pending.git_inputs.resolved_base() == active.git_inputs.resolved_base() {
        return Err("distinct requested bases must resolve distinct commits".to_string());
    }
    Ok(())
}

#[test]
fn invalidate_input_drops_the_episode_git_record() -> Result<(), String> {
    let root = git_repo_root("scheduler-git-invalidate")?;
    let scheduler = RefreshScheduler::default();
    let RefreshDecision::Start(active) = scheduler.request(
        root.path().to_path_buf(),
        git_config(Some("HEAD")),
        1,
        0,
        RefreshScope::Interactive,
        RefreshReason::DidSave,
    ) else {
        return Err("first request should start".to_string());
    };
    scheduler.invalidate_input();
    let RefreshDecision::Start(_) = scheduler.request(
        root.path().to_path_buf(),
        git_config(Some("HEAD")),
        1,
        0,
        RefreshScope::Interactive,
        RefreshReason::DidSave,
    ) else {
        return Err("post-invalidation request should start".to_string());
    };
    let _ = active;
    if scheduler.telemetry().git_input_resolutions != 2 {
        return Err("input invalidation must force a fresh resolution".to_string());
    }
    Ok(())
}

#[test]
fn unresolved_requested_base_is_typed_once_and_shared_with_identity() -> Result<(), String> {
    let root = git_repo_root("scheduler-git-unresolved")?;
    let scheduler = RefreshScheduler::default();
    let RefreshDecision::Start(active) = scheduler.request(
        root.path().to_path_buf(),
        git_config(Some("missing-ref")),
        1,
        0,
        RefreshScope::Interactive,
        RefreshReason::DidSave,
    ) else {
        return Err("request should start even when the base is unresolvable".to_string());
    };
    if active.git_inputs.resolution() != super::super::git_inputs::GitInputResolution::Unresolved {
        return Err("missing base ref must record the unresolved state".to_string());
    }
    if active.input_identity.resolved_base.is_some() {
        return Err("unresolved base must not fabricate an identity SHA".to_string());
    }
    // The analysis path reports the named base failure through the
    // unchanged load_diff error surface; the scheduler does not retry or
    // synthesize a conflicting error.
    let analysis_error = crate::analysis::load_diff(root.path(), Some("missing-ref"), None, None)
        .err()
        .ok_or_else(|| "analysis must fail closed on a missing base".to_string())?;
    if !analysis_error.contains("missing-ref") {
        return Err(format!(
            "analysis error must name the ref: {analysis_error}"
        ));
    }
    Ok(())
}

/// #18070: a non-Rust clean open adopts the committed snapshot's basis only
/// while no refresh is running or queued.
#[test]
fn has_active_or_pending_tracks_running_and_queued_work() -> Result<(), String> {
    let scheduler = RefreshScheduler::default();
    if scheduler.has_active_or_pending() {
        return Err("an idle scheduler has no active or pending work".to_string());
    }
    let RefreshDecision::Start(active) = request(&scheduler, 1, RefreshScope::Interactive) else {
        return Err("request should start".to_string());
    };
    let active = *active;
    if !scheduler.has_active_or_pending() {
        return Err("a running refresh is active".to_string());
    }
    if !matches!(
        request(&scheduler, 2, RefreshScope::Interactive),
        RefreshDecision::Queued { .. }
    ) || !scheduler.has_active_or_pending()
    {
        return Err("a queued refresh is pending".to_string());
    }
    if !scheduler.cancel(&active) || scheduler.has_active_or_pending() {
        return Err("cancellation clears active and pending work".to_string());
    }
    Ok(())
}
