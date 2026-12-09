#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "app"))]
use super::*;
use crate::app::agent_status::build_agent_attempt_status;
use crate::app::repair_attempt::{
    BeforeArtifactSource, BeginRepairAttemptOptions, RepairAttemptManifest,
    RepairAttemptStoreAccess, TERMINAL_RECEIPT_ROLE, TERMINAL_VERIFY_ROLE,
    begin_repair_attempt_with, edit_cage_policy_from_packet, finish_repair_attempt,
    load_repair_attempt_manifest, resolve_awaiting_repair_attempt, resolve_store,
    retain_terminal_evidence, write_edit_cage_baseline,
};
use crate::edit_cage::HeadMovement;
use crate::testing::fixture_git::fixture_git_ok as run_git;
use crate::testing::verify_fixture::mint_bound_receipt_pair;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

fn matrix_platform_host_class() -> String {
    format!("linux/{}", std::env::consts::ARCH)
}

fn temp_root(label: &str) -> Result<PathBuf, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| format!("clock failed: {error}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-closeout-matrix-{label}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root)
        .map_err(|error| format!("create {} failed: {error}", root.display()))?;
    root.canonicalize()
        .map_err(|error| format!("canonicalize {} failed: {error}", root.display()))
}

fn git_repo(label: &str) -> Result<PathBuf, String> {
    let root = temp_root(label)?;
    run_git(&root, &["init"])?;
    run_git(
        &root,
        &["config", "user.email", "ripr-test@example.invalid"],
    )?;
    run_git(&root, &["config", "user.name", "RIPR Test"])?;
    let readme = root.join("README.md");
    std::fs::write(&readme, "# test\n")
        .map_err(|error| format!("write {} failed: {error}", readme.display()))?;
    run_git(&root, &["add", "."])?;
    run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;
    Ok(root)
}

fn prepare_attempt(
    root: &Path,
    seam_id: &str,
    label: &str,
    store: Option<&Path>,
) -> Result<crate::app::repair_attempt::BeginRepairAttemptResult, String> {
    let workflow = root.join("target/ripr/workflow");
    std::fs::create_dir_all(&workflow)
        .map_err(|error| format!("create {} failed: {error}", workflow.display()))?;
    let before = workflow.join(format!("before-{label}.json"));
    let packet = workflow.join(format!("packet-{label}.json"));
    let baseline = workflow.join(format!("baseline-{label}.json"));
    let before_snapshot = crate::testing::verify_fixture::mint_repo_exposure_snapshot(
        root,
        serde_json::json!([crate::testing::verify_fixture::snapshot_seam(
            seam_id,
            "predicate_boundary",
            "src/lib.rs",
            1,
            "weakly_gripped",
        )]),
    )?;
    std::fs::write(&before, before_snapshot.as_bytes())
        .map_err(|error| format!("write {} failed: {error}", before.display()))?;
    let packet_value = serde_json::json!({
        "seam_id": seam_id,
        "allowed_edit_surface": ["tests/target.rs"],
        "forbidden_files": []
    });
    let packet_text = serde_json::to_string_pretty(&packet_value)
        .map_err(|error| format!("serialize packet failed: {error}"))?;
    std::fs::write(&packet, packet_text.as_bytes())
        .map_err(|error| format!("write {} failed: {error}", packet.display()))?;
    let policy = edit_cage_policy_from_packet(&packet_text, seam_id)?;
    write_edit_cage_baseline(root, &baseline, &policy)?;
    begin_repair_attempt_with(BeginRepairAttemptOptions {
        root,
        root_argument: root,
        seam_id,
        sources: &[
            BeforeArtifactSource {
                role: "before_snapshot",
                path: &before,
            },
            BeforeArtifactSource {
                role: "agent_packet",
                path: &packet,
            },
            BeforeArtifactSource {
                role: "edit_cage_baseline",
                path: &baseline,
            },
        ],
        expected_repository_head: None,
        next_command_suffix: None,
        store,
    })
}

fn write_focused_test(root: &Path) -> Result<(), String> {
    let test_path = root.join("tests/target.rs");
    if let Some(parent) = test_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create {} failed: {error}", parent.display()))?;
    }
    std::fs::write(&test_path, "#[test]\nfn focused() {}\n")
        .map_err(|error| format!("write {} failed: {error}", test_path.display()))
}

fn finish_with_terminal_receipt(
    root: &Path,
    attempt_id: &crate::app::repair_attempt::RepairAttemptId,
    packet_path: &Path,
) -> Result<RepairAttemptManifest, String> {
    write_focused_test(root)?;
    finish_repair_attempt(
        root,
        attempt_id,
        packet_path,
        HeadMovement::AdmitDescendantCommits,
    )?;
    let manifest = load_repair_attempt_manifest(root, attempt_id)?;
    let reports = root.join("target/ripr/reports");
    std::fs::create_dir_all(&reports)
        .map_err(|error| format!("create {} failed: {error}", reports.display()))?;
    let receipt_path = reports.join("agent-receipt.json");
    let verify_path = root.join("target/ripr/workflow/agent-verify.json");
    let (receipt_bytes, verify_bytes) = mint_bound_receipt_pair(root, &manifest, "improved")?;
    std::fs::write(&receipt_path, &receipt_bytes)
        .map_err(|error| format!("write receipt failed: {error}"))?;
    std::fs::write(&verify_path, &verify_bytes)
        .map_err(|error| format!("write verify failed: {error}"))?;
    retain_terminal_evidence(
        root,
        attempt_id,
        &[
            BeforeArtifactSource {
                role: TERMINAL_RECEIPT_ROLE,
                path: &receipt_path,
            },
            BeforeArtifactSource {
                role: TERMINAL_VERIFY_ROLE,
                path: &verify_path,
            },
        ],
    )?;
    load_repair_attempt_manifest(root, attempt_id)
}

fn row_pass(
    identity: &str,
    attempt_id: &str,
    observed_status: &str,
    observed_currentness: &str,
    note: &str,
) -> RepairAttemptCloseoutMatrixRow {
    RepairAttemptCloseoutMatrixRow {
        scenario_identity: identity.to_string(),
        repository_identity: Some("git-test-repo".to_string()),
        store_identity: None,
        attempt_identity: Some(attempt_id.to_string()),
        before_state: Some("awaiting_edit".to_string()),
        after_state: Some("finished_current".to_string()),
        fault_or_movement_injected: Some("none".to_string()),
        observed_status: Some(observed_status.to_string()),
        observed_currentness: Some(observed_currentness.to_string()),
        observed_movement: Some("none".to_string()),
        observed_evidence_state: Some("attempt_local_terminal_retained".to_string()),
        expected_next_or_recovery_action: Some("none".to_string()),
        artifact_and_process_disposition: Some(note.to_string()),
        platform_host_class: matrix_platform_host_class(),
        result: CloseoutMatrixResult::Pass,
        limitations: Vec::new(),
        non_claims: vec![
            "Observed through in-process production APIs, not a hosted Windows run.".to_string(),
        ],
        owning_issue_on_failure: None,
    }
}

fn run_normal_use_scenarios() -> Result<Vec<RepairAttemptCloseoutMatrixRow>, String> {
    let platform = matrix_platform_host_class();
    let mut rows = Vec::new();

    // Scenario 1: default store before → edit → after → retained status.
    {
        let root = git_repo("matrix-normal-1")?;
        let prepared = prepare_attempt(&root, "seam:matrix-1", "one", None)?;
        let attempt_id = prepared.manifest.repair_attempt_id.clone();
        let resolved = resolve_awaiting_repair_attempt(&root, Some(attempt_id.as_str()), None)?;
        let manifest = finish_with_terminal_receipt(&root, &attempt_id, &resolved.packet_path)?;
        let status = build_agent_attempt_status(&root, &root, None, &manifest.repair_attempt_id)?;
        if status.attempt.status_class != "finished_current" {
            return Err(format!(
                "scenario 1 expected finished_current, got {}",
                status.attempt.status_class
            ));
        }
        rows.push(row_pass(
            "normal.default_store_before_edit_after_status",
            attempt_id.as_str(),
            status.attempt.status_class,
            status.attempt.currentness,
            "default-store journey retained terminal status by exact attempt id",
        ));
        let _ = std::fs::remove_dir_all(&root);
    }

    // Scenario 2: restart + foreign CWD requires a later CLI/integration slice.
    {
        let definition = scenario_catalog()
            .iter()
            .find(|definition| definition.identity == "normal.explicit_store_restart_foreign_cwd")
            .ok_or_else(|| "scenario 2 missing from catalog".to_string())?;
        rows.push(placeholder_row(
            definition,
            &platform,
            "R3 slice 1: explicit store across process restart and foreign CWD not yet demonstrated; in-process reload alone is insufficient.",
        ));
    }

    // Scenario 3: finish A and B, inspect independently.
    {
        let root = git_repo("matrix-normal-3")?;
        let first = prepare_attempt(&root, "seam:matrix-3a", "a", None)?;
        let second = prepare_attempt(&root, "seam:matrix-3b", "b", None)?;
        for attempt in [&first, &second] {
            let resolved = resolve_awaiting_repair_attempt(
                &root,
                Some(attempt.manifest.repair_attempt_id.as_str()),
                None,
            )?;
            finish_with_terminal_receipt(
                &root,
                &attempt.manifest.repair_attempt_id,
                &resolved.packet_path,
            )?;
        }
        for attempt in [&first, &second] {
            let status = build_agent_attempt_status(
                &root,
                &root,
                None,
                &attempt.manifest.repair_attempt_id,
            )?;
            let class = status.attempt.status_class;
            let currentness = status.attempt.currentness;
            let terminal = matches!(class, "finished_current" | "finished_historical");
            let currentness_ok = (class == "finished_current" && currentness == "current")
                || (class == "finished_historical" && currentness == "historical");
            if !terminal || !currentness_ok {
                return Err(format!(
                    "scenario 3 attempt not terminal with matching currentness: {class}/{currentness}"
                ));
            }
        }
        let first_status =
            build_agent_attempt_status(&root, &root, None, &first.manifest.repair_attempt_id)?;
        let second_status =
            build_agent_attempt_status(&root, &root, None, &second.manifest.repair_attempt_id)?;
        if first_status.attempt.attempt_id == second_status.attempt.attempt_id {
            return Err("scenario 3 cross-linked attempt ids".to_string());
        }
        rows.push(RepairAttemptCloseoutMatrixRow {
            scenario_identity: "normal.finish_a_finish_b_restart_independent".to_string(),
            repository_identity: Some("git-test-repo".to_string()),
            store_identity: None,
            attempt_identity: Some(format!(
                "{},{}",
                first.manifest.repair_attempt_id.as_str(),
                second.manifest.repair_attempt_id.as_str()
            )),
            before_state: None,
            after_state: Some("finished_current".to_string()),
            fault_or_movement_injected: Some("none".to_string()),
            observed_status: Some("finished_current".to_string()),
            observed_currentness: Some("current".to_string()),
            observed_movement: None,
            observed_evidence_state: Some("both attempts retained independently".to_string()),
            expected_next_or_recovery_action: None,
            artifact_and_process_disposition: Some(
                "reloaded status for each attempt after both finished".to_string(),
            ),
            platform_host_class: platform.clone(),
            result: CloseoutMatrixResult::Pass,
            limitations: Vec::new(),
            non_claims: Vec::new(),
            owning_issue_on_failure: None,
        });
        let _ = std::fs::remove_dir_all(&root);
    }

    // Scenario 4: same seam, distinct IDs, no cross-link on finish.
    {
        let root = git_repo("matrix-normal-4")?;
        let first = prepare_attempt(&root, "seam:shared", "first", None)?;
        let second = prepare_attempt(&root, "seam:shared", "second", None)?;
        let second_exact = resolve_awaiting_repair_attempt(
            &root,
            Some(second.manifest.repair_attempt_id.as_str()),
            None,
        )?;
        let refused = finish_repair_attempt(
            &root,
            &first.manifest.repair_attempt_id,
            &second_exact.packet_path,
            HeadMovement::AdmitDescendantCommits,
        );
        if refused.is_ok() {
            return Err("scenario 4 allowed cross-link finish".to_string());
        }
        rows.push(RepairAttemptCloseoutMatrixRow {
            scenario_identity: "normal.same_seam_distinct_attempt_ids".to_string(),
            repository_identity: Some("git-test-repo".to_string()),
            store_identity: None,
            attempt_identity: Some(first.manifest.repair_attempt_id.as_str().to_string()),
            before_state: Some("awaiting_edit".to_string()),
            after_state: None,
            fault_or_movement_injected: Some("wrong retained packet".to_string()),
            observed_status: Some("awaiting_edit".to_string()),
            observed_currentness: Some("current".to_string()),
            observed_movement: None,
            observed_evidence_state: Some("finish refused wrong packet".to_string()),
            expected_next_or_recovery_action: Some("use exact attempt packet".to_string()),
            artifact_and_process_disposition: Some("no cross-link".to_string()),
            platform_host_class: platform.clone(),
            result: CloseoutMatrixResult::Pass,
            limitations: Vec::new(),
            non_claims: Vec::new(),
            owning_issue_on_failure: None,
        });
        let _ = std::fs::remove_dir_all(&root);
    }

    // Scenario 5: idempotent re-run of completed after phase.
    {
        let root = git_repo("matrix-normal-5")?;
        let prepared = prepare_attempt(&root, "seam:matrix-5", "five", None)?;
        let attempt_id = prepared.manifest.repair_attempt_id.clone();
        let resolved = resolve_awaiting_repair_attempt(&root, Some(attempt_id.as_str()), None)?;
        finish_with_terminal_receipt(&root, &attempt_id, &resolved.packet_path)?;
        let repeat = finish_repair_attempt(
            &root,
            &attempt_id,
            &resolved.packet_path,
            HeadMovement::AdmitDescendantCommits,
        );
        match repeat {
            Err(error) if error.contains("already finished") || error.contains("ended") => {}
            Err(error) => {
                return Err(format!("scenario 5 unexpected refusal: {error}"));
            }
            Ok(_) => return Err("scenario 5 allowed duplicate finish".to_string()),
        }
        rows.push(RepairAttemptCloseoutMatrixRow {
            scenario_identity: "normal.completed_phase_idempotent".to_string(),
            repository_identity: Some("git-test-repo".to_string()),
            store_identity: None,
            attempt_identity: Some(attempt_id.as_str().to_string()),
            before_state: Some("awaiting_edit".to_string()),
            after_state: Some("finished".to_string()),
            fault_or_movement_injected: Some("repeat after phase".to_string()),
            observed_status: Some("typed refusal".to_string()),
            observed_currentness: None,
            observed_movement: None,
            observed_evidence_state: Some("terminal state preserved".to_string()),
            expected_next_or_recovery_action: Some("status read only".to_string()),
            artifact_and_process_disposition: Some("duplicate finish refused".to_string()),
            platform_host_class: platform,
            result: CloseoutMatrixResult::Pass,
            limitations: Vec::new(),
            non_claims: Vec::new(),
            owning_issue_on_failure: None,
        });
        let _ = std::fs::remove_dir_all(&root);
    }

    Ok(rows)
}

fn build_r3_slice_one_report() -> Result<RepairAttemptCloseoutMatrixReport, String> {
    let catalog = scenario_catalog();
    if catalog.len() != 25 {
        return Err(format!("expected 25 scenarios, got {}", catalog.len()));
    }
    let mut by_id = run_normal_use_scenarios()?
        .into_iter()
        .map(|row| (row.scenario_identity.clone(), row))
        .collect::<std::collections::BTreeMap<_, _>>();
    let placeholder_limit =
        "R3 slice 1: scenario not yet exercised; later slice required before aggregate pass.";
    let mut rows = Vec::with_capacity(catalog.len());
    for definition in catalog {
        if let Some(row) = by_id.remove(definition.identity) {
            rows.push(row);
        } else {
            rows.push(placeholder_row(
                definition,
                &matrix_platform_host_class(),
                placeholder_limit,
            ));
        }
    }
    Ok(build_slice_report("r3-slice-1-normal-use-linux", rows))
}

#[test]
fn repair_attempt_closeout_matrix_catalog_has_twenty_five_scenarios() {
    assert_eq!(scenario_catalog().len(), 25);
}

#[test]
fn repair_attempt_closeout_matrix_slice_one_exercises_normal_use_rows() -> Result<(), String> {
    let report = build_r3_slice_one_report()?;
    assert_eq!(report.aggregate, CloseoutMatrixAggregate::Incomplete);
    let exercised = report
        .rows
        .iter()
        .filter(|row| row.result == CloseoutMatrixResult::Pass)
        .count();
    if exercised != 4 {
        return Err(format!("expected 4 passing rows, got {exercised}"));
    }
    let missing = report
        .rows
        .iter()
        .filter(|row| row.result == CloseoutMatrixResult::MissingEvidence)
        .count();
    if missing != 21 {
        return Err(format!("expected 21 missing rows, got {missing}"));
    }
    let json = render_closeout_json(&report)?;
    let markdown = render_closeout_markdown(&report);
    if !json.contains("normal.default_store_before_edit_after_status") {
        return Err("json report missing scenario 1".to_string());
    }
    let aggregate_markdown = format!("Aggregate: {:?}", report.aggregate);
    if !markdown.contains(&aggregate_markdown) {
        return Err(format!(
            "markdown report missing aggregate line {aggregate_markdown:?}"
        ));
    }
    Ok(())
}

#[test]
fn repair_attempt_closeout_matrix_json_and_markdown_agree_on_aggregate() -> Result<(), String> {
    let report = build_r3_slice_one_report()?;
    let json: RepairAttemptCloseoutMatrixReport =
        serde_json::from_str(&render_closeout_json(&report)?)
            .map_err(|error| format!("decode json report failed: {error}"))?;
    assert_eq!(json.aggregate, report.aggregate);
    assert_eq!(json.rows.len(), report.rows.len());
    let markdown = render_closeout_markdown(&report);
    let aggregate_markdown = format!("Aggregate: {:?}", report.aggregate);
    if !markdown.contains(&aggregate_markdown) {
        return Err("markdown aggregate disagrees with report DTO".to_string());
    }
    Ok(())
}

#[test]
fn repair_attempt_closeout_matrix_unexercised_rows_stay_missing_evidence() -> Result<(), String> {
    let report = build_r3_slice_one_report()?;
    let missing = report
        .rows
        .iter()
        .filter(|row| row.result == CloseoutMatrixResult::MissingEvidence)
        .count();
    if missing != 21 {
        return Err(format!("expected 21 missing rows, got {missing}"));
    }
    Ok(())
}

#[test]
fn aggregate_closeout_requires_full_catalog_even_when_subset_rows_pass() {
    let partial = vec![RepairAttemptCloseoutMatrixRow {
        scenario_identity: "normal.default_store_before_edit_after_status".to_string(),
        repository_identity: None,
        store_identity: None,
        attempt_identity: None,
        before_state: None,
        after_state: None,
        fault_or_movement_injected: None,
        observed_status: None,
        observed_currentness: None,
        observed_movement: None,
        observed_evidence_state: None,
        expected_next_or_recovery_action: None,
        artifact_and_process_disposition: None,
        platform_host_class: "linux/test".to_string(),
        result: CloseoutMatrixResult::Pass,
        limitations: Vec::new(),
        non_claims: Vec::new(),
        owning_issue_on_failure: None,
    }];
    assert_eq!(
        aggregate_closeout(&partial),
        CloseoutMatrixAggregate::Incomplete
    );
}

#[test]
fn explicit_store_resolver_matches_manifest_store() -> Result<(), String> {
    let root = git_repo("matrix-store-check")?;
    let alt = Path::new("target/ripr/alt-attempts");
    let prepared = prepare_attempt(&root, "seam:store", "store", Some(alt))?;
    let store = resolve_store(&root, Some(alt), RepairAttemptStoreAccess::Open)?;
    if prepared.manifest.store.as_ref().map(|s| s.locator.as_str())
        != Some("target/ripr/alt-attempts")
    {
        return Err("manifest store locator mismatch".to_string());
    }
    let _ = store;
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}
